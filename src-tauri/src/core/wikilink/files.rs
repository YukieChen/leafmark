use super::directory::{reject_link, verify_opened_path, Directory, OpenedDir};
use super::{WikiLinkBases, WikiLinkError, WikiTarget};
use crate::core::{
    folder,
    model::{strip_windows_verbatim_prefix, WorkspaceState},
    storage::{read_opened_snapshot, LoadedFile},
};
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
#[cfg(windows)]
use std::io::Seek;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct ResolvedWikiLink {
    path: PathBuf,
    file: File,
    metadata: Metadata,
    pub created: bool,
}

impl ResolvedWikiLink {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn display_path(&self) -> String {
        strip_windows_verbatim_prefix(self.path.clone())
            .to_string_lossy()
            .into_owned()
    }

    pub fn load(self) -> LoadedWikiLink {
        let path = strip_windows_verbatim_prefix(self.path);
        let snapshot = read_opened_snapshot(path.clone(), self.file, self.metadata, None)
            .map_err(|_| WikiLinkError::IO);
        LoadedWikiLink { path, snapshot }
    }
}

pub struct LoadedWikiLink {
    path: PathBuf,
    snapshot: Result<LoadedFile, WikiLinkError>,
}

impl LoadedWikiLink {
    pub fn open(self, workspace: &mut WorkspaceState) -> Result<u64, WikiLinkError> {
        if let Some(id) = workspace.find_tab_by_normalized_path(&self.path) {
            workspace.set_active_tab(id).map_err(|_| WikiLinkError::InvalidTabId)?;
            return Ok(id);
        }
        Ok(workspace.open_verified_document(self.snapshot?))
    }
}

pub fn resolve_or_create(
    bases: WikiLinkBases<'_>,
    raw_target: &str,
) -> Result<ResolvedWikiLink, WikiLinkError> {
    let target = WikiTarget::parse(raw_target)?;
    let relative = &target.relative;
    let active = bases
        .active_file
        .and_then(Path::parent)
        .map(Directory::base)
        .transpose()?;
    if let Some(dir) = &active {
        if let Some(found) = visit_target(dir, relative, false)? {
            return Ok(found);
        }
    }
    let workspace = bases.workspace_root.map(Directory::base).transpose()?;
    if let Some(dir) = &workspace {
        if let Some(found) = visit_target(dir, relative, false)? {
            return Ok(found);
        }
        if let Some(name) = relative
            .file_name()
            .filter(|_| relative.components().count() == 1)
        {
            if let Some(nested) = find_by_name(dir, name)? {
                return visit_target(dir, &nested, false)?
                    .ok_or(WikiLinkError::IO);
            }
        }
    }
    let base = active
        .as_ref()
        .or(workspace.as_ref())
        .ok_or(WikiLinkError::NoBaseDirectory)?;
    visit_target(base, relative, true)?
        .ok_or(WikiLinkError::IO)
}

fn visit_target(
    base: &OpenedDir,
    relative: &Path,
    create: bool,
) -> Result<Option<ResolvedWikiLink>, WikiLinkError> {
    let (Some(parent), Some(name)) = (relative.parent(), relative.file_name()) else {
        return Err(WikiLinkError::InvalidTarget);
    };
    let mut created_dirs = Vec::new();
    let result = (|| {
        let Some(ancestors) = base.descend(parent, create, &mut created_dirs)? else {
            return Ok(None);
        };
        let dir = ancestors.last().unwrap_or(base);
        dir.verify()?;
        let access = dir.access_path().join(name);
        match open_existing(base.path(), &access)? {
            Some(file) => {
                dir.verify()?;
                Ok(Some(file))
            }
            None if create => create_file(base.path(), dir, name).map(Some),
            None => Ok(None),
        }
    })();
    if !matches!(result, Ok(Some(_))) {
        let mut cleanup = Ok(());
        for entry in created_dirs.into_iter().rev() {
            // Always try every recorded parent, even if one deletion fails.
            cleanup = entry.rollback().and(cleanup);
        }
        if !matches!(result, Err(WikiLinkError::SymlinkEscape)) {
            cleanup?;
        }
    }
    result
}

fn open_existing(root: &Path, access: &Path) -> Result<Option<ResolvedWikiLink>, WikiLinkError> {
    let meta = match access.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    reject_link(&meta)?;
    if !meta.is_file() {
        return Err(WikiLinkError::IO);
    }
    let canonical = access.canonicalize()?;
    require_descendant(root, &canonical)?;
    let (path, file, metadata) =
        folder::open_checked(root, access, &meta).map_err(|_| WikiLinkError::IO)?;
    require_descendant(root, &path)?;
    Ok(Some(ResolvedWikiLink {
        path,
        file,
        metadata,
        created: false,
    }))
}

fn create_file(
    root: &Path,
    parent: &Directory,
    name: &OsStr,
) -> Result<ResolvedWikiLink, WikiLinkError> {
    parent.verify()?;
    let access = parent.access_path().join(name);
    let path = parent.path().join(name);
    require_descendant(root, &path)?;
    #[cfg(all(test, unix))]
    super::directory::before_create();
    let mut file = match parent.create_file(name) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            parent.verify()?;
            let existing = open_existing(root, &access)?.ok_or(WikiLinkError::IO)?;
            parent.verify()?;
            return Ok(existing);
        }
        Err(e) => return Err(e.into()),
    };
    let result = (|| {
        verify_opened_path(&file, &path)?;
        parent.verify()?;
        let stem = path
            .file_stem()
            .and_then(OsStr::to_str)
            .ok_or(WikiLinkError::InvalidTarget)?;
        writeln!(&mut file, "# {stem}")?;
        file.sync_all()?;
        #[cfg(unix)]
        let file = parent.reopen_file(name, &file)?;
        #[cfg(windows)]
        file.rewind()?;
        verify_opened_path(&file, &path)?;
        parent.verify()?;
        let metadata = file.metadata()?;
        Ok(ResolvedWikiLink {
            path,
            file,
            metadata,
            created: true,
        })
    })();
    if result.is_err() {
        #[cfg(unix)]
        let cleanup = parent.remove_if_same(name, false, &file);
        #[cfg(windows)]
        let cleanup = parent.remove(name, false);
        if !matches!(result, Err(WikiLinkError::SymlinkEscape)) {
            cleanup?;
        }
    }
    result
}

fn require_descendant(root: &Path, path: &Path) -> Result<(), WikiLinkError> {
    if path == root || !path.starts_with(root) {
        return Err(WikiLinkError::SymlinkEscape);
    }
    Ok(())
}

fn find_by_name(root: &OpenedDir, name: &OsStr) -> Result<Option<PathBuf>, WikiLinkError> {
    // The folder tree UI caps its listing. An incomplete search cannot tell
    // whether a basename is unique, so reuse its ignore rules, not its caps.
    let mut pending = vec![PathBuf::new()];
    let mut matches = Vec::new();
    while let Some(relative) = pending.pop() {
        let ancestors = root
            .descend(&relative, false, &mut Vec::new())?
            .ok_or(WikiLinkError::IO)?;
        let dir = ancestors.last().unwrap_or(root);
        dir.verify()?;
        for entry in fs::read_dir(dir.access_path())? {
            let entry = entry?;
            let filename = entry.file_name();
            let Some(text) = filename.to_str() else {
                continue;
            };
            let meta = entry.path().symlink_metadata()?;
            if folder::is_link(&meta) {
                continue;
            }
            if meta.is_dir() && !folder::is_ignored_directory(text) {
                pending.push(relative.join(&filename));
            } else if meta.is_file() && same_filename(&filename, name) {
                matches.push(relative.join(&filename));
            }
        }
    }
    if matches.len() <= 1 {
        return Ok(matches.pop());
    }
    let mut candidates: Vec<_> = matches
        .iter()
        .map(|path| {
            path.iter()
                .map(OsStr::to_string_lossy)
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    candidates.sort_unstable();
    Err(WikiLinkError::Ambiguous { candidates })
}

fn same_filename(left: &OsStr, right: &OsStr) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::wikilink::tests::Sandbox;

    #[test]
    fn a_file_created_after_lookup_is_opened_without_overwriting() {
        let root = Sandbox::new();
        let dir = Directory::base(&root.0).unwrap();
        let path = root.file("shared.md", "other writer");

        let result = create_file(dir.path(), &dir, OsStr::new("shared.md")).unwrap();

        assert!(!result.created);
        assert_eq!(result.path(), path);
        assert_eq!(fs::read_to_string(path).unwrap(), "other writer");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_creation_when_the_checked_parent_is_replaced_by_a_link() {
        use std::os::unix::fs::symlink;
        let root = Sandbox::new();
        let outside = Sandbox::new();
        root.file("child/original.md", "");
        let base = Directory::base(&root.0).unwrap();
        let dir = base
            .child(OsStr::new("child"), false, &mut Vec::new())
            .unwrap()
            .unwrap();
        fs::rename(root.0.join("child"), root.0.join("old")).unwrap();
        symlink(&outside.0, root.0.join("child")).unwrap();

        let result = create_file(base.path(), &dir, OsStr::new("new.md"));

        assert_eq!(result.unwrap_err(), WikiLinkError::SymlinkEscape);
        assert!(!outside.0.join("new.md").exists());
        assert!(!root.0.join("old/new.md").exists());
    }
}
