use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 8;
const MAX_ENTRIES: usize = 2000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub children: Vec<FolderEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTreeResult {
    pub root_path: String,
    pub root_name: String,
    pub entries: Vec<FolderEntry>,
    pub truncated: bool,
}

pub(super) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers directory junctions.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

pub(super) fn is_ignored_directory(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "node_modules" | "target" | "dist" | "build" | "__pycache__"
        )
}

pub(crate) fn folder_root(root: &Path) -> Result<PathBuf, String> {
    if !root.is_absolute() {
        return Err("Expected an absolute folder path".into());
    }
    let meta = root.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_dir() || is_link(&meta) {
        return Err(format!("Not a regular directory: {}", root.display()));
    }
    root.canonicalize().map_err(|e| e.to_string())
}

pub fn scan_folder_tree(root: &Path) -> Result<FolderTreeResult, String> {
    scan_folder_tree_cancellable(root, &|| false)
}

pub fn scan_folder_tree_cancellable<F: Fn() -> bool>(
    root: &Path,
    is_cancelled: &F,
) -> Result<FolderTreeResult, String> {
    scan_canonical_folder(&folder_root(root)?, is_cancelled)
}

pub(super) fn scan_canonical_folder(
    root: &Path,
    is_cancelled: &impl Fn() -> bool,
) -> Result<FolderTreeResult, String> {
    let display_root = super::model::strip_windows_verbatim_prefix(root.to_owned());
    let root_path = display_root.to_str().ok_or("Invalid folder encoding")?.to_owned();
    let mut scan = Scan::default();
    let entries = scan.visit(root, "", 1, is_cancelled).map_err(|e| e.to_string())?;
    Ok(FolderTreeResult {
        root_name: root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&root_path)
            .to_owned(),
        root_path,
        entries,
        truncated: scan.truncated,
    })
}

#[derive(Default)]
struct Scan {
    count: usize,
    truncated: bool,
}

impl Scan {
    fn visit(
        &mut self,
        dir: &Path,
        prefix: &str,
        depth: usize,
        is_cancelled: &impl Fn() -> bool,
    ) -> std::io::Result<Vec<FolderEntry>> {
        if is_cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let mut entries = Vec::new();
        for item in fs::read_dir(dir)? {
            if is_cancelled() {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            let path = item.path();
            let meta = path.symlink_metadata()?;
            if is_link(&meta) {
                continue;
            }
            let is_dir = meta.is_dir();
            if is_dir {
                if is_ignored_directory(&name) {
                    continue;
                }
            } else {
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                if !meta.is_file()
                    || !matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "md" | "markdown"
                            | "mdown"
                            | "mkd"
                            | "txt"
                            | "mdx"
                            | "json"
                            | "yaml"
                            | "yml"
                            | "toml"
                    )
                {
                    continue;
                }
            }
            if depth > MAX_DEPTH || self.count == MAX_ENTRIES {
                self.truncated = true;
                break;
            }
            self.count += 1;
            let rel_path = format!("{prefix}{name}");
            let children = if is_dir {
                self.visit(&path, &format!("{rel_path}/"), depth + 1, is_cancelled)?
            } else {
                Vec::new()
            };
            entries.push(FolderEntry {
                name,
                path: super::model::strip_windows_verbatim_prefix(path)
                    .to_string_lossy()
                    .into_owned(),
                rel_path,
                is_dir,
                children,
            });
        }
        entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
        Ok(entries)
    }
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
    {
        return Err("Invalid filename".into());
    }
    Ok(())
}

fn validate_existing_component(name: &str) -> Result<(), String> {
    if matches!(name, "" | "." | "..") || name.contains(['\0', '/']) {
        return Err("Invalid filename".into());
    }
    #[cfg(windows)]
    validate_name(name)?;
    Ok(())
}

fn resolve_inside_folder(root: &Path, target: &Path) -> Result<PathBuf, String> {
    let raw = target.to_str().ok_or("Invalid path encoding")?;
    if raw.is_empty() {
        return folder_root(root);
    }
    resolve_components(&folder_root(root)?, raw)
}

fn walk_components(root: &Path, raw: &str) -> Result<(PathBuf, fs::Metadata), String> {
    let mut current = root.to_owned();
    let mut names = raw.split(['/', std::path::MAIN_SEPARATOR]).peekable();
    while let Some(name) = names.next() {
        validate_existing_component(name)?;
        current.push(name);
        let meta = current.symlink_metadata().map_err(|e| e.to_string())?;
        if is_link(&meta) {
            return Err("Links are not allowed".into());
        }
        if names.peek().is_none() {
            return Ok((current, meta));
        }
        if !meta.is_dir() {
            return Err("Expected a directory".into());
        }
    }
    Err("Expected a relative path".into())
}

pub(super) fn regular_file(
    canonical_root: &Path,
    target: &Path,
) -> Result<(PathBuf, fs::Metadata), String> {
    let relative = if target.is_absolute() {
        target
            .strip_prefix(canonical_root)
            .or_else(|_| {
                target.strip_prefix(super::model::strip_windows_verbatim_prefix(
                    canonical_root.to_owned(),
                ))
            })
            .map_err(|_| "Path outside folder")?
    } else {
        target
    };
    let raw = relative.to_str().ok_or("Invalid path encoding")?;
    let (path, meta) = walk_components(canonical_root, raw)?;
    if !meta.is_file() {
        return Err("Expected a regular file".into());
    }
    Ok((path, meta))
}

#[cfg(target_os = "linux")]
pub(super) fn opened_path(file: &fs::File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

#[cfg(windows)]
pub(super) fn opened_path(file: &fs::File) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(
            file: *mut std::ffi::c_void,
            path: *mut u16,
            capacity: u32,
            flags: u32,
        ) -> u32;
    }

    let mut wide = vec![0u16; 32_768];
    // SAFETY: the borrowed file keeps the handle live and the buffer is writable
    // for exactly the supplied number of UTF-16 units. Zero requests a normalized DOS path.
    let len = unsafe {
        GetFinalPathNameByHandleW(file.as_raw_handle(), wide.as_mut_ptr(), wide.len() as u32, 0)
    } as usize;
    if len == 0 || len >= wide.len() {
        return None;
    }
    Some(PathBuf::from(OsString::from_wide(&wide[..len])))
}

/// Keep the authorized root fixed and return the very handle checked for containment.
pub(crate) fn open_regular_file_inside_root(
    canonical_root: &Path,
    target: &Path,
) -> Result<(PathBuf, fs::File, fs::Metadata), String> {
    let (path, before) = regular_file(canonical_root, target)?;
    open_checked(canonical_root, &path, &before)
}

pub(super) fn open_checked(
    root: &Path,
    path: &Path,
    _before: &fs::Metadata,
) -> Result<(PathBuf, fs::File, fs::Metadata), String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        const O_NOFOLLOW: i32 = if cfg!(any(
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        )) {
            0x0100
        } else if cfg!(any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )) {
            0x8000
        } else {
            0x20000
        };
        const O_NONBLOCK: i32 = if cfg!(any(
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        )) {
            0x0004
        } else if cfg!(any(target_arch = "mips", target_arch = "mips64", target_arch = "mips32r6", target_arch = "mips64r6")) {
            0x0080
        } else if cfg!(target_arch = "sparc64") {
            0x4000
        } else {
            0x0800
        };
        options.custom_flags(O_NOFOLLOW | O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || is_link(&meta) {
        return Err("Expected a regular file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (meta.dev(), meta.ino()) != (_before.dev(), _before.ino()) {
            return Err("File changed while opening".into());
        }
    }
    #[cfg(any(target_os = "linux", windows))]
    let resolved = opened_path(&file).ok_or("Cannot verify opened file path")?;
    #[cfg(not(any(target_os = "linux", windows)))]
    let resolved = path.canonicalize().map_err(|e| e.to_string())?;
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        use std::os::unix::fs::MetadataExt;
        let current = resolved.symlink_metadata().map_err(|e| e.to_string())?;
        if (meta.dev(), meta.ino()) != (current.dev(), current.ino()) {
            return Err("File changed while opening".into());
        }
    }
    if !resolved.starts_with(root) {
        return Err("Path outside folder".into());
    }
    Ok((resolved, file, meta))
}

fn resolve_components(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let (current, _) = walk_components(root, raw)?;
    let resolved = current.canonicalize().map_err(|e| e.to_string())?;
    if !resolved.starts_with(root) {
        return Err("Path outside folder".into());
    }
    Ok(resolved)
}

pub fn resolve_regular_file_inside_root(root: &Path, target: &Path) -> Result<PathBuf, String> {
    // Strip the scan's display prefix before canonicalizing: following a link
    // first would hide it, even when it points back into the same folder.
    let file = if target.is_absolute() {
        let canonical = folder_root(root)?;
        let relative = target
            .strip_prefix(root)
            .or_else(|_| target.strip_prefix(&canonical))
            .or_else(|_| target.strip_prefix(super::model::strip_windows_verbatim_prefix(canonical.clone())))
            .map_err(|_| "Path outside folder")?;
        let raw = relative.to_str().ok_or("Invalid path encoding")?;
        resolve_components(&canonical, raw)?
    } else {
        resolve_inside_folder(root, target)?
    };
    let meta = file.symlink_metadata().map_err(|e| e.to_string())?;
    if is_link(&meta) || !meta.is_file() {
        return Err("Expected a regular file".into());
    }
    Ok(file)
}

pub fn create_file_in_folder(
    root: &Path,
    parent_rel: &str,
    file_name: &str,
) -> Result<PathBuf, String> {
    validate_name(file_name)?;
    let parent = resolve_inside_folder(root, Path::new(parent_rel))?;
    let meta = parent.symlink_metadata().map_err(|e| e.to_string())?;
    if is_link(&meta) || !meta.is_dir() {
        return Err("Expected a directory".into());
    }
    let mut file = parent.join(file_name);
    if file.extension().is_none() {
        file.set_extension("md");
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .map_err(|e| e.to_string())?;
    Ok(file)
}

fn mutation_file(root: &Path, target: &Path) -> Result<PathBuf, String> {
    if target.is_absolute() {
        return Err("Expected a relative file path".into());
    }
    resolve_regular_file_inside_root(root, target)
}

fn case_only_rename(file: &Path, new_name: &str) -> bool {
    file.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name != new_name && name.eq_ignore_ascii_case(new_name))
}

pub(crate) fn rename_paths(
    root: &Path,
    target_path: &Path,
    new_name: &str,
) -> Result<(PathBuf, PathBuf), String> {
    validate_name(new_name)?;
    let file = mutation_file(root, target_path)?;
    let destination = file.with_file_name(new_name);
    let case_only = case_only_rename(&file, new_name);
    match destination.symlink_metadata() {
        // Case-insensitive volumes resolve both spellings to the same entry.
        Ok(meta) if case_only && !is_link(&meta) => {
            if destination.canonicalize().map_err(|e| e.to_string())? != file {
                return Err("Destination already exists".into());
            }
        }
        Ok(_) => return Err("Destination already exists".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    Ok((file, destination))
}

pub fn rename_file_in_folder(
    root: &Path,
    target_path: &Path,
    new_name: &str,
) -> Result<PathBuf, String> {
    let (file, destination) = rename_paths(root, target_path, new_name)?;
    if case_only_rename(&file, new_name) {
        // Reserve a private staging name without replacing another directory entry.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = file.with_file_name(format!(".leafmark-rename-{}-{id}", std::process::id()));
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let staged = dir.join("original");
        let result = fs::rename(&file, &staged).and_then(|()| {
            fs::rename(&staged, &destination).map_err(|err| {
                if let Err(rollback) = fs::rename(&staged, &file) {
                    return std::io::Error::other(format!(
                        "{err}; rollback failed: {rollback}; original at {}",
                        staged.display()
                    ));
                }
                err
            })
        });
        let _ = fs::remove_dir(&dir);
        result.map_err(|e| e.to_string())?;
    } else {
        // Linking cannot replace a destination created after rename_paths checked it.
        fs::hard_link(&file, &destination).map_err(|e| e.to_string())?;
        fs::remove_file(&file).map_err(|e| rollback_rename(&destination, e))?;
    }
    Ok(destination)
}

fn rollback_rename(destination: &Path, e: std::io::Error) -> String {
    match fs::remove_file(destination) {
        Ok(()) => format!("Failed to remove original file: {e}"),
        Err(rb) => format!(
            "Failed to remove original file ({e}) and failed to rollback destination ({rb}); both names may remain"
        ),
    }
}

pub fn delete_file_in_folder(root: &Path, target_path: &Path) -> Result<(), String> {
    let file = mutation_file(root, target_path)?;
    fs::remove_file(file).map_err(|e| e.to_string())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(crate) struct Temp(pub(crate) PathBuf);

    impl Temp {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "leafmark-tree-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn opened_path_tracks_file_moved_outside_root() {
        let temp = Temp::new();
        let root = temp.0.join("root");
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let path = root.join("note.md");
        fs::write(&path, "leaf").unwrap();
        let file = fs::File::open(&path).unwrap();
        assert!(opened_path(&file).unwrap().starts_with(&root));
        fs::rename(&path, temp.0.join("outside.md")).unwrap();
        fs::write(&path, "replacement").unwrap();
        assert!(!opened_path(&file).unwrap().starts_with(&root));
    }

    #[test]
    #[cfg(unix)]
    fn folder_rejects_file_replaced_between_walk_and_open() {
        let temp = Temp::new();
        let root = temp.0.canonicalize().unwrap();
        fs::write(root.join("note.md"), "original").unwrap();
        let (path, before) = regular_file(&root, Path::new("note.md")).unwrap();
        let moved = root.join("moved.md");
        fs::rename(&path, &moved).unwrap();
        fs::write(&path, "replacement").unwrap();
        assert!(open_checked(&root, &path, &before).is_err());
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(moved, &path).unwrap();
        assert!(open_checked(&root, &path, &before).is_err());
    }

    #[test]
    fn scan_cancellation_stops_mid_directory() {
        let root = Temp::new();
        for name in ["a.md", "b.md", "c.md"] {
            fs::write(root.0.join(name), "").unwrap();
        }
        let checks = std::cell::Cell::new(0);
        let result = scan_folder_tree_cancellable(&root.0, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 3
        });
        assert!(result.is_err());
        assert_eq!(checks.get(), 3);
    }

    #[test]
    fn scan_filters_and_sorts_directories_before_text_files() {
        let root = Temp::new();
        for dir in [
            ".git",
            ".hidden",
            "node_modules",
            "target",
            "dist",
            "build",
            ".venv",
            "__pycache__",
            "Zoo",
            "abc",
        ] {
            fs::create_dir(root.0.join(dir)).unwrap();
            fs::write(root.0.join(dir).join("note.md"), "").unwrap();
        }
        for file in ["A.txt", "b.MD", "x.png", "ignore.rs"] {
            fs::write(root.0.join(file), "").unwrap();
        }
        let tree = scan_folder_tree(&root.0).unwrap();
        assert!(!tree.truncated);
        assert_eq!(
            tree.entries
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["abc", "Zoo", "A.txt", "b.MD"]
        );
        assert_eq!(tree.entries[0].children[0].rel_path, "abc/note.md");
        assert!(scan_folder_tree(&root.0.join("missing")).is_err());
        assert!(scan_folder_tree(&root.0.join("A.txt")).is_err());
    }

    #[test]
    fn scan_limits_depth_and_total_entries() {
        let root = Temp::new();
        let deep = root.0.join("a/b/c/d/e/f/g/h");
        fs::create_dir_all(&deep).unwrap();
        assert!(!scan_folder_tree(&root.0).unwrap().truncated);
        fs::write(deep.join("hidden.md"), "").unwrap();
        let tree = scan_folder_tree(&root.0).unwrap();
        assert!(tree.truncated);
        let mut level = &tree.entries;
        for _ in 0..8 {
            level = &level[0].children;
        }
        assert!(level.is_empty());
        fs::remove_file(deep.join("hidden.md")).unwrap();
        for i in 0..1992 {
            fs::write(root.0.join(format!("{i}.md")), "").unwrap();
        }
        assert!(!scan_folder_tree(&root.0).unwrap().truncated);
        fs::write(root.0.join("extra.md"), "").unwrap();
        let tree = scan_folder_tree(&root.0).unwrap();
        assert!(tree.truncated);
        fn count(entries: &[FolderEntry]) -> usize {
            entries.iter().map(|e| 1 + count(&e.children)).sum()
        }
        assert_eq!(count(&tree.entries), 2000);
    }

    #[test]
    fn case_only_rename_leaves_one_entry_with_requested_spelling() {
        let root = Temp::new();
        fs::write(root.0.join("foo.md"), "original").unwrap();
        let renamed = rename_file_in_folder(&root.0, Path::new("foo.md"), "Foo.md").unwrap();
        assert_eq!(fs::read_to_string(renamed).unwrap(), "original");
        let names: Vec<_> = fs::read_dir(&root.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from("Foo.md")]);
    }

    #[test]
    fn case_only_rename_rejects_a_distinct_existing_file() {
        let root = Temp::new();
        fs::write(root.0.join("foo.md"), "original").unwrap();
        let other = root.0.join("Foo.md");
        if other.exists() {
            return; // This volume cannot hold both spellings.
        }
        fs::write(&other, "other").unwrap();
        assert!(rename_file_in_folder(&root.0, Path::new("foo.md"), "Foo.md").is_err());
        assert_eq!(fs::read_to_string(other).unwrap(), "other");
        assert_eq!(
            fs::read_to_string(root.0.join("foo.md")).unwrap(),
            "original"
        );
    }

    #[test]
    fn rename_rollback_reports_whether_destination_was_removed() {
        let root = Temp::new();
        let destination = root.0.join("new.md");
        fs::write(&destination, "original").unwrap();
        let error = || std::io::Error::other("original locked");
        assert_eq!(
            rollback_rename(&destination, error()),
            "Failed to remove original file: original locked"
        );
        assert!(!destination.exists());

        fs::create_dir(&destination).unwrap();
        let rb = fs::remove_file(&destination).unwrap_err();
        assert_eq!(
            rollback_rename(&destination, error()),
            format!("Failed to remove original file (original locked) and failed to rollback destination ({rb}); both names may remain")
        );
        assert!(destination.is_dir());
    }

    #[test]
    fn create_rename_delete_preserve_contents_and_never_clobber() {
        let root = Temp::new();
        fs::create_dir(root.0.join("sub")).unwrap();
        let note = create_file_in_folder(&root.0, "sub", "draft").unwrap();
        assert!(note.ends_with("sub/draft.md"));
        fs::write(&note, "original").unwrap();
        assert!(create_file_in_folder(&root.0, "sub", "draft").is_err());
        let other = create_file_in_folder(&root.0, "sub", "keep.txt").unwrap();
        let rel = Path::new("sub/draft.md");
        assert!(rename_file_in_folder(&root.0, rel, "keep.txt").is_err());
        assert_eq!(fs::read_to_string(other).unwrap(), "");
        let renamed = rename_file_in_folder(&root.0, rel, "final.md").unwrap();
        assert!(!note.exists());
        assert_eq!(fs::read_to_string(&renamed).unwrap(), "original");
        delete_file_in_folder(&root.0, Path::new("sub/final.md")).unwrap();
        assert!(!renamed.exists());
    }

    #[test]
    fn mutations_reject_traversal_absolute_paths_directories_and_invalid_names() {
        let temp = Temp::new();
        let root = temp.0.join("root");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(temp.0.join("outside.md"), "keep").unwrap();
        let file = create_file_in_folder(&root, "", "valid").unwrap();
        for bad in [
            "", ".", "..", "../x", "sub/x", "sub\\x", "x\0y", "C:x", "x:stream",
        ] {
            assert!(create_file_in_folder(&root, "", bad).is_err());
            assert!(rename_file_in_folder(&root, Path::new("valid.md"), bad).is_err());
        }
        for bad in ["..", "sub/..", "../root", root.to_str().unwrap()] {
            assert!(create_file_in_folder(&root, bad, "new").is_err());
        }
        for bad in [
            Path::new("../outside.md"),
            Path::new("sub/../valid.md"),
            &file,
            Path::new("sub"),
            Path::new(""),
        ] {
            assert!(delete_file_in_folder(&root, bad).is_err());
            assert!(rename_file_in_folder(&root, bad, "new.md").is_err());
        }
        assert!(file.exists());
        assert_eq!(
            fs::read_to_string(temp.0.join("outside.md")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn resolve_accepts_scanned_files_but_rejects_outside_paths_and_directories() {
        let temp = Temp::new();
        let root = temp.0.join("root");
        fs::create_dir_all(root.join("sub")).unwrap();
        let note = create_file_in_folder(&root, "sub", "note").unwrap();
        let tree = scan_folder_tree(&root).unwrap();
        let cached = &tree.entries[0].children[0].path;
        assert_eq!(resolve_regular_file_inside_root(&root, &note).unwrap(), note);
        assert_eq!(
            resolve_regular_file_inside_root(&root, Path::new(cached)).unwrap(),
            note
        );
        let outside = temp.0.join("outside.md");
        fs::write(&outside, "keep").unwrap();
        for path in [outside, root.join("../outside.md"), root.join("sub")] {
            assert!(resolve_regular_file_inside_root(&root, &path).is_err());
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn symlinks_are_neither_listed_nor_followed() {
        #[cfg(unix)]
        use std::os::unix::fs::{symlink as link_dir, symlink as link_file};
        #[cfg(windows)]
        use std::os::windows::fs::{symlink_dir as link_dir, symlink_file as link_file};
        let root = Temp::new();
        let outside = Temp::new();
        let note = outside.0.join("note.md");
        fs::write(&note, "keep").unwrap();
        if let Err(err) = link_dir(&outside.0, root.0.join("link")) {
            // Windows without Developer Mode may lack SeCreateSymbolicLinkPrivilege.
            if cfg!(windows) && err.raw_os_error() == Some(1314) {
                return;
            }
            panic!("{err}");
        }
        link_file(&note, root.0.join("alias.md")).unwrap();
        assert!(scan_folder_tree(&root.0).unwrap().entries.is_empty());
        assert!(create_file_in_folder(&root.0, "link", "new").is_err());
        for path in ["link/note.md", "alias.md"] {
            assert!(resolve_regular_file_inside_root(&root.0, &root.0.join(path)).is_err());
            assert!(rename_file_in_folder(&root.0, Path::new(path), "new").is_err());
            assert!(delete_file_in_folder(&root.0, Path::new(path)).is_err());
        }
        assert_eq!(fs::read_to_string(note).unwrap(), "keep");

        // A cached directory swapped for a link must fail even if its new
        // destination is still inside the root (canonical containment alone passes).
        let sub = root.0.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("note.md"), "original").unwrap();
        let cached = scan_folder_tree(&root.0).unwrap().entries[0].children[0]
            .path
            .clone();
        let moved = root.0.join("moved");
        fs::rename(&sub, &moved).unwrap();
        link_dir(&moved, &sub).unwrap();
        let rel = Path::new("sub/note.md");
        assert!(resolve_regular_file_inside_root(&root.0, Path::new(&cached)).is_err());
        assert!(create_file_in_folder(&root.0, "sub", "new").is_err());
        assert!(rename_file_in_folder(&root.0, rel, "new.md").is_err());
        assert!(delete_file_in_folder(&root.0, rel).is_err());
        assert!(!moved.join("new.md").exists());
        assert_eq!(
            fs::read_to_string(moved.join("note.md")).unwrap(),
            "original"
        );
    }
}
