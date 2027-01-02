use super::*;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct Sandbox(pub(super) PathBuf);

impl Sandbox {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "leafmark-wikilink-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    pub(super) fn file(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn normalizes_markdown_names_without_replacing_extensions() {
    for (raw, expected) in [
        (" 我的筆記", "我的筆記.md"),
        ("notes/meeting", "notes/meeting.md"),
        (r"notes\meeting", "notes/meeting.md"),
        ("note.MD", "note.MD"),
        ("notes/archive.markdown", "notes/archive.markdown"),
    ] {
        assert_eq!(
            WikiTarget::parse(raw).unwrap().relative,
            Path::new(expected)
        );
    }
    for raw in ["run.exe", "notes/run.ps1", "run.sh", "run.bat"] {
        assert_eq!(
            WikiTarget::parse(raw),
            Err(WikiLinkError::UnsupportedExtension),
            "{raw}"
        );
    }
}

#[test]
fn rejects_invalid_cross_platform_components() {
    for raw in [
        "",
        " \t ",
        ".",
        "..",
        "./a",
        "a/../b",
        "a/./b",
        "/foo",
        r"\foo",
        "a/",
        "a//b",
        r"a\\b",
        "C:foo",
        r"\\server\share",
        "//server/share",
        r"\??\x",
        r"\\?\x",
        r"\\.\x",
        "a\0b",
        "a\tb",
        "a\nb",
        "foo ",
        "\tfoo",
        "foo\n",
        "foo\r",
        "foo\u{a0}/bar",
        "a<b",
        "a>b",
        "a:b",
        "a\"b",
        "a|b",
        "a?b",
        "a*b",
        "a./b",
        "a /b",
        "note.",
        "CON",
        "prn.md",
        "aux/x",
        "NUL .md",
        "com0",
        "COM9.md",
        "LPT0",
        "lpt9.md",
        "com¹",
        "LPT².md",
        "notes/lpt³/archive",
    ] {
        assert_eq!(
            WikiTarget::parse(raw),
            Err(WikiLinkError::InvalidTarget),
            "{raw:?}"
        );
    }
}

#[test]
fn resolves_in_priority_order_and_only_recurses_for_basenames() {
    let root = Sandbox::new();
    let active = root.file("active/current.md", "# current");
    root.file("active/here.md", "active wins");
    root.file("here.md", "root loses");
    root.file("root.md", "root wins");
    root.file("deep/root.md", "nested loses");
    root.file("deep/a/b/c/d/e/f/g/h/unique.md", "unique");
    root.file(".git/unique.md", "ignored");
    root.file("node_modules/unique.md", "ignored");
    root.file("target/unique.md", "ignored");
    root.file("deep/elsewhere/sub/note.md", "not a basename search");
    let base = WikiLinkBases {
        active_file: Some(&active),
        workspace_root: Some(&root.0),
    };
    for (target, expected, created) in [
        ("here", "active/here.md", false),
        ("root", "root.md", false),
        ("unique", "deep/a/b/c/d/e/f/g/h/unique.md", false),
        ("sub/note", "active/sub/note.md", true),
    ] {
        let result = resolve_or_create(base, target).unwrap();
        assert_eq!(result.path(), root.0.join(expected));
        assert_eq!(result.created, created);
    }
}

#[test]
fn ambiguity_is_sorted_and_does_not_create_a_file() {
    let root = Sandbox::new();
    root.file("z/same.md", "z");
    root.file("a/nested/same.md", "a");
    let base = WikiLinkBases {
        active_file: None,
        workspace_root: Some(&root.0),
    };
    assert_eq!(
        resolve_or_create(base, "same").unwrap_err(),
        WikiLinkError::Ambiguous {
            candidates: vec!["a/nested/same.md".into(), "z/same.md".into()]
        }
    );
    assert!(!root.0.join("same.md").exists());
}

#[test]
fn creates_utf8_note_and_never_overwrites_an_existing_file() {
    let root = Sandbox::new();
    let base = WikiLinkBases {
        active_file: None,
        workspace_root: Some(&root.0),
    };
    let first = resolve_or_create(base, "sub/筆記.markdown").unwrap();
    assert!(first.created);
    assert_eq!(fs::read_to_string(first.path()).unwrap(), "# 筆記\n");
    fs::write(first.path(), "keep me\n").unwrap();
    let second = resolve_or_create(base, "sub/筆記.markdown").unwrap();
    assert!(!second.created);
    assert_eq!(fs::read_to_string(second.path()).unwrap(), "keep me\n");
}

#[test]
fn missing_base_is_a_structured_error() {
    let base = WikiLinkBases {
        active_file: None,
        workspace_root: None,
    };
    let error = resolve_or_create(base, "note").unwrap_err();
    assert_eq!(
        serde_json::to_value(error).unwrap(),
        serde_json::json!({"code":"no_base_directory"})
    );
}

#[test]
fn failed_file_read_does_not_expose_its_path_in_ipc() {
    let root = Sandbox::new();
    let path = root.file("invalid.md", "");
    fs::write(&path, [0xff]).unwrap();
    let base = WikiLinkBases {
        active_file: None,
        workspace_root: Some(&root.0),
    };
    let error = resolve_or_create(base, "invalid")
        .unwrap()
        .load()
        .open(&mut crate::core::model::WorkspaceState::new())
        .unwrap_err();
    let json = serde_json::to_string(&error).unwrap();
    assert!(!json.replace(r"\\", r"\").contains(root.0.to_str().unwrap()));
    assert_eq!(
        serde_json::to_value(error).unwrap(),
        serde_json::json!({"code":"io","message":"WikiLink file operation failed."})
    );
}

#[cfg(target_os = "linux")]
#[test]
fn cleans_up_creation_when_parent_moves_after_validation() {
    use super::directory::BEFORE_CREATE;
    use std::os::unix::fs::symlink;
    for (target, entry) in [("parent/new", "new.md"), ("parent/sub/new", "sub")] {
        let root = Sandbox::new();
        let outside = Sandbox::new();
        let parent = root.0.join("parent");
        fs::create_dir(&parent).unwrap();
        let moved = outside.0.join("moved");
        let old_path = parent.clone();
        let new_path = moved.clone();
        BEFORE_CREATE.with(|slot| {
            slot.replace(Some(Box::new(move || {
                fs::rename(&old_path, &new_path).unwrap();
                symlink(&new_path, &old_path).unwrap();
            })));
        });
        let result = resolve_or_create(
            WikiLinkBases { active_file: None, workspace_root: Some(&root.0) },
            target,
        );
        assert_eq!(result.unwrap_err(), WikiLinkError::SymlinkEscape);
        assert!(!moved.join(entry).exists(), "{target} left {entry} outside the root");
        assert_eq!(fs::read_dir(&moved).unwrap().count(), 0);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn rolls_back_new_ancestors_when_a_later_component_fails() {
    let root = Sandbox::new();
    root.file("keep/original.md", "keep");
    let base = WikiLinkBases {
        active_file: None,
        workspace_root: Some(&root.0),
    };
    let too_long = "x".repeat(256);
    for target in [
        format!("keep/a/b/{too_long}/note.md"),
        format!("keep/a/b/{too_long}.md"),
    ] {
        assert_eq!(resolve_or_create(base, &target).unwrap_err(), WikiLinkError::IO);
        assert!(!root.0.join("keep/a").exists(), "{target}");
        assert_eq!(fs::read_to_string(root.0.join("keep/original.md")).unwrap(), "keep");
    }
}

#[cfg(unix)]
#[test]
fn rollback_preserves_replacement_when_open_after_mkdir_fails() {
    use super::directory::{Directory, FAIL_CREATED_DIR_OPEN};
    use std::ffi::OsStr;

    let root = Sandbox::new();
    let original = root.file("keep/original.md", "keep");
    let parent = Directory::base(&root.0.join("keep")).unwrap();
    let mut created = Vec::new();
    FAIL_CREATED_DIR_OPEN.with(|slot| slot.set(Some("inner")));

    let result = parent.child(OsStr::new("inner"), true, &mut created);
    assert!(matches!(result, Err(WikiLinkError::SymlinkEscape)));

    let replacement = root.0.join("keep/inner");
    fs::rename(&replacement, root.0.join("keep/moved")).unwrap();
    // An empty directory can be removed by unlinkat; a sentinel file would mask the bug.
    fs::create_dir(&replacement).unwrap();
    let rollback = created.pop().unwrap().rollback();

    assert!(replacement.is_dir(), "rollback deleted the replacement");
    assert!(rollback.is_err(), "rollback falsely reported complete cleanup");
    assert_eq!(fs::read_to_string(original).unwrap(), "keep");
}

#[cfg(unix)]
#[test]
fn rolls_back_child_of_new_ancestor_moved_out_before_child_creation() {
    for replacement in [false, true] {
        check_new_ancestor_moved_out(replacement);
    }
}

#[cfg(unix)]
fn check_new_ancestor_moved_out(replacement: bool) {
    use super::directory::BEFORE_CREATE;

    let root = Sandbox::new();
    let outside = Sandbox::new();
    let original = root.0.join("a");
    let moved = outside.0.join("a");
    let destination = moved.clone();
    BEFORE_CREATE.with(|slot| {
        slot.replace(Some(Box::new(move || {
            assert!(!original.exists());
            BEFORE_CREATE.with(|slot| {
                slot.replace(Some(Box::new(move || {
                    assert!(original.is_dir());
                    assert!(!original.join("b").exists());
                    fs::rename(&original, destination).unwrap();
                    if replacement {
                        fs::create_dir(original).unwrap();
                    }
                })));
            });
        })));
    });

    let base = WikiLinkBases {
        active_file: None,
        workspace_root: Some(&root.0),
    };
    let error = resolve_or_create(base, "a/b/note.md").unwrap_err();
    assert_eq!(serde_json::to_value(error).unwrap(), serde_json::json!({"code":"symlink_escape"}));
    assert_eq!(root.0.join("a").is_dir(), replacement);
    // The rename unlinked `a` from its recorded parent. Only its children
    // can still be removed using the descriptors held by this operation.
    assert_eq!(fs::read_dir(moved).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn checked_open_rejects_a_fifo_swapped_in_after_metadata() {
    let root = Sandbox::new();
    let path = root.file("note.md", "");
    let before = path.symlink_metadata().unwrap();
    fs::remove_file(&path).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());

    let (tx, rx) = std::sync::mpsc::channel();
    let parent = root.0.clone();
    let worker = std::thread::spawn(move || {
        tx.send(crate::core::folder::open_checked(&parent, &path, &before)).unwrap();
    });
    let result = rx.recv_timeout(std::time::Duration::from_secs(2)).expect("open blocked on a FIFO");
    assert_eq!(result.unwrap_err(), "Expected a regular file");
    worker.join().unwrap();
}

#[test]
fn opens_created_content_and_reactivates_the_existing_dirty_tab() {
    use crate::core::model::WorkspaceState;
    let root = Sandbox::new();
    let base = WikiLinkBases {
        active_file: None,
        workspace_root: Some(&root.0),
    };
    let mut workspace = WorkspaceState::new();
    let id = resolve_or_create(base, "note")
        .unwrap()
        .load()
        .open(&mut workspace)
        .unwrap();
    assert_eq!(workspace.active_tab().unwrap().content, "# note\n");
    workspace.update_tab_content(id, "unsaved".into()).unwrap();
    workspace.new_tab();

    // The disk read now happens before the commit. A failed read must not
    // prevent activation of an already-open buffer or replace its dirty text.
    fs::write(root.0.join("note.md"), [0xff]).unwrap();
    let reopened = resolve_or_create(base, "note.md").unwrap().load().open(&mut workspace).unwrap();
    assert_eq!(reopened, id);
    assert_eq!(workspace.active_tab_id, Some(id));
    assert_eq!(workspace.active_tab().unwrap().content, "unsaved");
    assert!(workspace.active_tab().unwrap().is_dirty());
    assert_eq!(workspace.tabs.len(), 2);
}

#[cfg(unix)]
#[test]
fn rejects_links_at_every_direct_component_and_does_not_search_linked_trees() {
    use std::os::unix::fs::symlink;
    let root = Sandbox::new();
    let outside = Sandbox::new();
    let note = outside.file("note.md", "outside");
    symlink(&outside.0, root.0.join("directory")).unwrap();
    symlink(&note, root.0.join("file.md")).unwrap();
    symlink(outside.0.join("missing.md"), root.0.join("dangling.md")).unwrap();
    let base = WikiLinkBases {
        active_file: None,
        workspace_root: Some(&root.0),
    };
    for target in ["directory/note", "directory/new/sub", "file", "dangling"] {
        assert_eq!(
            resolve_or_create(base, target).unwrap_err(),
            WikiLinkError::SymlinkEscape
        );
    }
    assert!(!outside.0.join("new").exists());
    assert!(!outside.0.join("missing.md").exists());
    assert!(resolve_or_create(base, "note").unwrap().created);
    assert_eq!(fs::read_to_string(note).unwrap(), "outside");
}
