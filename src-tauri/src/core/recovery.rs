use crate::core::model::{LineEnding, WorkspaceState};
use crate::core::storage::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const RECOVERY_SUBDIR: &str = "recovery";
pub const RECOVERY_FILE_NAME: &str = "recovery.json";
pub const MAX_RECOVERY_TAB_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_RECOVERY_TOTAL_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_RECOVERY_FILE_BYTES: u64 = (MAX_RECOVERY_TOTAL_BYTES as u64) * 2 + 1024 * 1024;
pub const RECOVERY_FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryEntry {
    pub title: String,
    pub path: Option<String>,
    pub content: String,
    pub line_ending: LineEnding,
    pub saved_at_ms: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoverySnapshot {
    pub version: u32,
    pub entries: Vec<RecoveryEntry>,
}

#[derive(Debug)]
struct RecoveryInner {
    dir: PathBuf,
    io_lock: Mutex<()>,
    seq: AtomicU64,
    closed: AtomicBool,
}

#[derive(Debug, Clone)]
pub struct RecoveryStore {
    inner: Arc<RecoveryInner>,
}

fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl RecoveryStore {
    pub fn new(app_data_dir: PathBuf) -> Self {
        Self {
            inner: Arc::new(RecoveryInner {
                dir: app_data_dir.join(RECOVERY_SUBDIR),
                io_lock: Mutex::new(()),
                seq: AtomicU64::new(0),
                closed: AtomicBool::new(false),
            }),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn file_path(&self) -> PathBuf {
        self.inner.dir.join(RECOVERY_FILE_NAME)
    }

    /// Allocate the next monotonic snapshot generation number.
    /// Returns `None` if the store has already been shut down.
    pub fn next_generation(&self) -> Option<u64> {
        if self.inner.closed.load(Ordering::SeqCst) {
            return None;
        }
        Some(self.inner.seq.fetch_add(1, Ordering::SeqCst) + 1)
    }

    /// Collect dirty, writable tabs within per-tab and total byte budgets.
    /// Pure helper so the workspace mutex can be released immediately before disk I/O.
    pub fn collect_entries(ws: &WorkspaceState) -> Vec<RecoveryEntry> {
        Self::collect_entries_with_budget(ws, MAX_RECOVERY_TAB_BYTES, MAX_RECOVERY_TOTAL_BYTES)
    }

    fn collect_entries_with_budget(
        ws: &WorkspaceState,
        max_tab_bytes: usize,
        max_total_bytes: usize,
    ) -> Vec<RecoveryEntry> {
        let now_ms = current_epoch_ms();
        let mut total_bytes: usize = 0;
        let mut entries = Vec::new();

        for tab in &ws.tabs {
            if !tab.is_dirty() || tab.read_only {
                continue;
            }
            let size = tab.content.len();
            if size > max_tab_bytes {
                continue;
            }
            if total_bytes.saturating_add(size) > max_total_bytes {
                continue;
            }
            total_bytes = total_bytes.saturating_add(size);
            entries.push(RecoveryEntry {
                title: tab.title.clone(),
                path: tab
                    .path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                content: tab.content.clone(),
                line_ending: tab.line_ending,
                saved_at_ms: now_ms,
            });
        }

        entries
    }

    /// Atomically write recovery entries for a specific snapshot generation.
    /// Drops stale writes if the store is closed or a newer generation has been issued.
    pub fn write_entries_for_generation(
        &self,
        generation: u64,
        entries: Vec<RecoveryEntry>,
    ) -> Result<usize, String> {
        let _guard = self
            .inner
            .io_lock
            .lock()
            .map_err(|_| "Recovery lock poisoned".to_string())?;
        if self.inner.closed.load(Ordering::SeqCst)
            || self.inner.seq.load(Ordering::SeqCst) != generation
        {
            return Ok(0);
        }

        if entries.is_empty() {
            self.clear_unlocked()?;
            return Ok(0);
        }

        fs::create_dir_all(&self.inner.dir).map_err(|e| {
            format!(
                "Failed to create recovery dir '{}': {e}",
                self.inner.dir.display()
            )
        })?;

        let count = entries.len();
        let snapshot = RecoverySnapshot {
            version: RECOVERY_FORMAT_VERSION,
            entries,
        };
        let bytes = serde_json::to_vec(&snapshot)
            .map_err(|e| format!("Failed to serialize recovery snapshot: {e}"))?;

        atomic_write_bytes(&self.file_path(), &bytes)?;
        Ok(count)
    }

    /// Atomically write recovery entries to `recovery/recovery.json`.
    /// When `entries` is empty, removes any existing recovery file and returns `Ok(0)`.
    pub fn write_entries(&self, entries: Vec<RecoveryEntry>) -> Result<usize, String> {
        let Some(generation) = self.next_generation() else {
            return Ok(0);
        };
        self.write_entries_for_generation(generation, entries)
    }

    /// Load a previously saved recovery snapshot.
    /// Returns `None` if missing, oversized, wrong version, empty, or corrupted.
    pub fn load(&self) -> Option<RecoverySnapshot> {
        let path = self.file_path();
        let meta = fs::metadata(&path).ok()?;
        if !meta.is_file() {
            return None;
        }
        if meta.len() > MAX_RECOVERY_FILE_BYTES {
            eprintln!(
                "[leafmark] 崩潰復原檔超過大小上限 '{}'：{} bytes",
                path.display(),
                meta.len()
            );
            return None;
        }
        let raw = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                eprintln!("[leafmark] 無法讀取崩潰復原檔 '{}'：{err}", path.display());
                return None;
            }
        };
        let snapshot: RecoverySnapshot = match serde_json::from_slice(&raw) {
            Ok(parsed) => parsed,
            Err(err) => {
                eprintln!("[leafmark] 崩潰復原檔 JSON 損毀 '{}'：{err}", path.display());
                return None;
            }
        };
        if snapshot.version != RECOVERY_FORMAT_VERSION {
            eprintln!(
                "[leafmark] 崩潰復原檔版本不符 '{}'：got {}, expected {}",
                path.display(),
                snapshot.version,
                RECOVERY_FORMAT_VERSION
            );
            return None;
        }
        if snapshot.entries.is_empty() {
            return None;
        }
        Some(snapshot)
    }

    fn clear_unlocked(&self) -> Result<(), String> {
        let path = self.file_path();
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "Failed to remove recovery file '{}': {e}",
                path.display()
            )),
        }
    }

    /// Remove `recovery.json` if it exists.
    pub fn clear(&self) -> Result<(), String> {
        let _guard = self
            .inner
            .io_lock
            .lock()
            .map_err(|_| "Recovery lock poisoned".to_string())?;
        self.clear_unlocked()
    }

    /// Mark the store as closed, wait for any in-flight write to finish, and remove `recovery.json`.
    pub fn shutdown_and_clear(&self) -> Result<(), String> {
        self.inner.closed.store(true, Ordering::SeqCst);
        let _guard = self
            .inner
            .io_lock
            .lock()
            .map_err(|_| "Recovery lock poisoned".to_string())?;
        self.clear_unlocked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::{hash_content, WorkspaceState, READONLY_FILE_THRESHOLD_BYTES};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let path = std::env::temp_dir().join(format!("leafmark-recovery-{label}-{pid}-{seq}"));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn collects_only_dirty_writable_tabs_within_budget_and_writes_atomically() {
        let dir = TestDir::new("collect-write");
        let store = RecoveryStore::new(dir.path.clone());

        let clean_path = dir.path.join("clean.md");
        let dirty_path = dir.path.join("dirty.md");
        let ro_path = dir.path.join("huge.md");
        fs::write(&clean_path, "clean").unwrap();
        fs::write(&dirty_path, "disk v1").unwrap();
        fs::write(&ro_path, "huge").unwrap();

        let mut ws = WorkspaceState::empty();
        // Clean tab -> skipped
        ws.open_loaded_document(clean_path, "clean".to_string(), LineEnding::Lf);
        // Read-only chunk tab -> skipped
        ws.open_loaded_document_chunk(
            ro_path,
            "chunk".to_string(),
            LineEnding::Lf,
            READONLY_FILE_THRESHOLD_BYTES + 1,
            0,
            11,
        );
        // Dirty saved-path tab -> included
        let dirty_id = ws.open_loaded_document(dirty_path.clone(), "disk v1".to_string(), LineEnding::Lf);
        ws.update_tab_content(dirty_id, "unsaved edit".to_string())
            .unwrap();
        // Dirty untitled tab -> included
        let untitled_id = ws.new_tab().id;
        ws.update_tab_content(untitled_id, "untitled draft".to_string())
            .unwrap();

        let entries = RecoveryStore::collect_entries(&ws);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].content, "unsaved edit");
        assert_eq!(entries[1].content, "untitled draft");
        assert!(entries[1].path.is_none());

        // Budget enforcement skips tabs exceeding per-tab or total limit
        let budgeted = RecoveryStore::collect_entries_with_budget(&ws, 13, 20);
        assert_eq!(budgeted.len(), 1);
        assert_eq!(budgeted[0].content, "unsaved edit");

        let written = store.write_entries(entries).unwrap();
        assert_eq!(written, 2);
        assert!(store.file_path().is_file());

        let loaded = store.load().expect("should load snapshot");
        assert_eq!(loaded.version, RECOVERY_FORMAT_VERSION);
        assert_eq!(loaded.entries.len(), 2);
        let loaded_path = loaded.entries[0].path.as_deref().expect("saved tab path");
        assert_eq!(
            fs::canonicalize(loaded_path).expect("canonicalize recovered path"),
            fs::canonicalize(&dirty_path).expect("canonicalize fixture path")
        );
    }

    #[test]
    fn writing_empty_entries_clears_existing_recovery_file() {
        let dir = TestDir::new("clear-empty");
        let store = RecoveryStore::new(dir.path.clone());

        let entry = RecoveryEntry {
            title: "Untitled-1".to_string(),
            path: None,
            content: "draft".to_string(),
            line_ending: LineEnding::Lf,
            saved_at_ms: 123,
        };
        assert_eq!(store.write_entries(vec![entry]).unwrap(), 1);
        assert!(store.file_path().is_file());

        assert_eq!(store.write_entries(Vec::new()).unwrap(), 0);
        assert!(!store.file_path().exists());
        assert!(store.load().is_none());
        // Calling clear again when missing is a no-op Ok(())
        assert!(store.clear().is_ok());
    }

    #[test]
    fn corrupted_recovery_json_returns_none_without_panic() {
        let dir = TestDir::new("corrupt");
        let store = RecoveryStore::new(dir.path.clone());
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.file_path(), b"{ this is not valid json").unwrap();

        assert!(store.load().is_none());
    }

    #[test]
    fn restore_recovery_entry_handles_untitled_disk_file_and_already_open_tab() {
        let dir = TestDir::new("restore");
        let file_path = dir.path.join("note.md");
        let missing_path = dir.path.join("gone.md");
        fs::write(&file_path, "original disk\r\n").unwrap();

        // 1. Restore untitled draft reuses single pristine Untitled-1
        let mut ws = WorkspaceState::new();
        let initial_id = ws.tabs[0].id;
        let untitled_entry = RecoveryEntry {
            title: "Untitled-1".to_string(),
            path: None,
            content: "recovered untitled".to_string(),
            line_ending: LineEnding::Crlf,
            saved_at_ms: 1,
        };
        let (restored_untitled_id, restored) = ws.restore_recovery_entry(&untitled_entry);
        assert!(restored);
        assert_eq!(restored_untitled_id, initial_id);
        let untitled_tab = ws.tab(restored_untitled_id).unwrap();
        assert_eq!(untitled_tab.content, "recovered untitled");
        assert_eq!(untitled_tab.line_ending, LineEnding::Crlf);
        assert!(untitled_tab.is_dirty());

        // 2. Restore existing disk file keeps original saved hash & fingerprint and stays dirty
        let disk_entry = RecoveryEntry {
            title: "note.md".to_string(),
            path: Some(file_path.to_string_lossy().into_owned()),
            content: "recovered draft".to_string(),
            line_ending: LineEnding::Lf,
            saved_at_ms: 2,
        };
        let (disk_tab_id, restored) = ws.restore_recovery_entry(&disk_entry);
        assert!(restored);
        assert_ne!(disk_tab_id, restored_untitled_id);
        let disk_tab = ws.tab(disk_tab_id).unwrap();
        assert_eq!(disk_tab.content, "recovered draft");
        assert_eq!(disk_tab.line_ending, LineEnding::Lf);
        assert_eq!(disk_tab.saved_content_hash, hash_content("original disk\n"));
        assert_eq!(disk_tab.saved_line_ending, LineEnding::Crlf);
        assert!(disk_tab.disk_fingerprint.is_some());
        assert!(disk_tab.is_dirty());

        // 3. Merge into already open tab preserves original hash & fingerprint
        let open_path_id = ws.find_tab_by_path(&file_path).unwrap();
        let original_hash = ws.tab(open_path_id).unwrap().saved_content_hash;
        let original_fp = ws.tab(open_path_id).unwrap().disk_fingerprint;
        let updated_entry = RecoveryEntry {
            title: "note.md".to_string(),
            path: Some(file_path.to_string_lossy().into_owned()),
            content: "newer recovered draft".to_string(),
            line_ending: LineEnding::Crlf,
            saved_at_ms: 3,
        };
        let (merged_id, restored) = ws.restore_recovery_entry(&updated_entry);
        assert!(restored);
        assert_eq!(merged_id, open_path_id);
        let merged_tab = ws.tab(merged_id).unwrap();
        assert_eq!(merged_tab.content, "newer recovered draft");
        assert_eq!(merged_tab.line_ending, LineEnding::Crlf);
        assert_eq!(merged_tab.saved_content_hash, original_hash);
        assert_eq!(merged_tab.disk_fingerprint, original_fp);
        assert!(merged_tab.is_dirty());

        // 4. Restore file whose disk copy no longer exists uses empty saved hash and stays dirty
        let gone_entry = RecoveryEntry {
            title: "gone.md".to_string(),
            path: Some(missing_path.to_string_lossy().into_owned()),
            content: "orphan draft".to_string(),
            line_ending: LineEnding::Lf,
            saved_at_ms: 4,
        };
        let (gone_id, restored) = ws.restore_recovery_entry(&gone_entry);
        assert!(restored);
        let gone_tab = ws.tab(gone_id).unwrap();
        assert_eq!(gone_tab.content, "orphan draft");
        assert_eq!(gone_tab.saved_content_hash, hash_content(""));
        assert!(gone_tab.disk_fingerprint.is_none());
        assert!(gone_tab.is_dirty());
    }

    #[test]
    fn restoring_two_untitled_drafts_keeps_both_dirty_tabs() {
        let mut ws = WorkspaceState::new();
        let e1 = RecoveryEntry {
            title: "Untitled-1".to_string(),
            path: None,
            content: "first draft".to_string(),
            line_ending: LineEnding::Lf,
            saved_at_ms: 1,
        };
        let e2 = RecoveryEntry {
            title: "Untitled-2".to_string(),
            path: None,
            content: "second draft".to_string(),
            line_ending: LineEnding::Crlf,
            saved_at_ms: 2,
        };
        let (id1, r1) = ws.restore_recovery_entry(&e1);
        let (id2, r2) = ws.restore_recovery_entry(&e2);
        assert!(r1 && r2);
        assert_ne!(id1, id2);
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.tab(id1).unwrap().content, "first draft");
        assert!(ws.tab(id1).unwrap().is_dirty());
        assert_eq!(ws.tab(id2).unwrap().content, "second draft");
        assert!(ws.tab(id2).unwrap().is_dirty());
    }

    #[test]
    fn shutdown_and_clear_blocks_new_generations_and_drops_stale_writes() {
        let dir = TestDir::new("shutdown-stale");
        let store = RecoveryStore::new(dir.path.clone());
        let gen1 = store.next_generation().expect("gen1");
        let gen2 = store.next_generation().expect("gen2");

        let entry = RecoveryEntry {
            title: "Untitled-1".to_string(),
            path: None,
            content: "stale".to_string(),
            line_ending: LineEnding::Lf,
            saved_at_ms: 1,
        };
        // Older generation is silently dropped when a newer generation exists
        assert_eq!(
            store
                .write_entries_for_generation(gen1, vec![entry.clone()])
                .unwrap(),
            0
        );
        assert!(!store.file_path().exists());

        store.shutdown_and_clear().unwrap();
        assert!(store.next_generation().is_none());
        // Even gen2 is dropped after shutdown
        assert_eq!(
            store
                .write_entries_for_generation(gen2, vec![entry])
                .unwrap(),
            0
        );
        assert!(!store.file_path().exists());
    }

    #[test]
    fn load_rejects_mismatched_recovery_format_version() {
        let dir = TestDir::new("wrong-version");
        let store = RecoveryStore::new(dir.path.clone());
        fs::create_dir_all(store.dir()).unwrap();
        let bad_json = serde_json::json!({
            "version": 999,
            "entries": [{
                "title": "Untitled-1",
                "path": null,
                "content": "hello",
                "lineEnding": "LF",
                "savedAtMs": 1
            }]
        });
        fs::write(store.file_path(), serde_json::to_vec(&bad_json).unwrap()).unwrap();
        assert!(store.load().is_none());
    }

    #[test]
    fn restore_recovery_entry_for_readonly_open_tab_creates_untitled_draft() {
        let dir = TestDir::new("readonly-restore");
        let ro_path = dir.path.join("huge.md");
        fs::write(&ro_path, "huge").unwrap();

        let mut ws = WorkspaceState::empty();
        let ro_id = ws.open_loaded_document_chunk(
            ro_path.clone(),
            "chunk".to_string(),
            LineEnding::Lf,
            READONLY_FILE_THRESHOLD_BYTES + 1,
            0,
            11,
        );
        let entry = RecoveryEntry {
            title: "huge.md".to_string(),
            path: Some(ro_path.to_string_lossy().into_owned()),
            content: "recovered user draft".to_string(),
            line_ending: LineEnding::Lf,
            saved_at_ms: 1,
        };
        let (draft_id, restored) = ws.restore_recovery_entry(&entry);
        assert!(restored);
        assert_ne!(draft_id, ro_id);
        assert_eq!(ws.tab(ro_id).unwrap().content, "chunk");
        let draft = ws.tab(draft_id).unwrap();
        assert!(draft.path.is_none());
        assert_eq!(draft.content, "recovered user draft");
        assert!(draft.is_dirty());
    }
}
