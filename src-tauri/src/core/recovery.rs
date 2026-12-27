use crate::core::model::{normalized_path_key, DiskFingerprint, LineEnding, WorkspaceState};
use crate::core::storage::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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
    #[serde(default)]
    pub recovery_id: Option<String>,
    pub title: String,
    pub path: Option<String>,
    #[serde(default)]
    pub disk_fingerprint: Option<DiskFingerprint>,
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

#[derive(Debug, Default)]
pub struct RecoveryCollection {
    pub entries: Vec<RecoveryEntry>,
    pub skipped_count: usize,
    // A path-backed tab never matches an untitled tab with the same title.
    skipped_paths: std::collections::HashSet<String>,
    skipped_ids: std::collections::HashSet<String>,
    skipped_untitled_ids: std::collections::HashSet<String>,
    skipped_titles: std::collections::HashSet<String>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverySaveResult {
    pub saved_count: usize,
    pub skipped_count: usize,
    pub paused: bool,
}

pub enum RecoveryCheckpoint {
    Ready(u64, RecoveryCollection),
    Skipped(RecoverySaveResult),
}

#[derive(Debug, Clone, Copy)]
enum RecoveryState {
    Running(u64),
    Paused(u64),
    Destroyed,
}

#[derive(Debug)]
struct RecoveryInner {
    dir: PathBuf,
    io_lock: Mutex<()>,
    state: Mutex<RecoveryState>,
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
                state: Mutex::new(RecoveryState::Running(0)),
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
    /// Never wait for disk I/O while the caller holds the workspace lock.
    pub fn next_generation(&self) -> Option<u64> {
        match self.reserve_generation().ok()? {
            RecoveryState::Running(seq) => Some(seq),
            RecoveryState::Paused(_) | RecoveryState::Destroyed => None,
        }
    }

    fn reserve_generation(&self) -> Result<RecoveryState, String> {
        let mut state = self.inner.state.lock().map_err(|_| "Recovery state poisoned")?;
        if let RecoveryState::Running(seq) = &mut *state {
            *seq += 1;
        }
        Ok(*state)
    }

    pub fn prepare_snapshot(&self, ws: &WorkspaceState) -> Result<RecoveryCheckpoint, String> {
        Ok(match self.reserve_generation()? {
            RecoveryState::Running(seq) => RecoveryCheckpoint::Ready(seq, Self::collect_entries(ws)),
            state => RecoveryCheckpoint::Skipped(RecoverySaveResult {
                paused: matches!(state, RecoveryState::Paused(_)),
                ..Default::default()
            }),
        })
    }

    /// Collect dirty, writable tabs within per-tab and total byte budgets.
    /// Pure helper so the workspace mutex can be released immediately before disk I/O.
    pub fn collect_entries(ws: &WorkspaceState) -> RecoveryCollection {
        Self::collect_entries_with_budget(ws, MAX_RECOVERY_TAB_BYTES, MAX_RECOVERY_TOTAL_BYTES)
    }

    fn collect_entries_with_budget(
        ws: &WorkspaceState,
        max_tab_bytes: usize,
        max_total_bytes: usize,
    ) -> RecoveryCollection {
        let now_ms = current_epoch_ms();
        let mut total_bytes: usize = 0;
        let mut collection = RecoveryCollection::default();

        for tab in &ws.tabs {
            if !tab.is_dirty() || tab.read_only {
                continue;
            }
            let size = tab.content.len();
            if size > max_tab_bytes || total_bytes.saturating_add(size) > max_total_bytes {
                collection.skipped_count += 1;
                collection.skipped_ids.insert(tab.recovery_id.clone());
                if let Some(path) = &tab.path {
                    collection.skipped_paths.insert(normalized_path_key(path));
                } else {
                    collection.skipped_untitled_ids.insert(tab.recovery_id.clone());
                    collection.skipped_titles.insert(tab.title.clone());
                }
                continue;
            }
            total_bytes = total_bytes.saturating_add(size);
            collection.entries.push(RecoveryEntry {
                recovery_id: Some(tab.recovery_id.clone()),
                title: tab.title.clone(),
                path: tab
                    .path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                content: tab.content.to_string(),
                disk_fingerprint: tab.disk_fingerprint(),
                line_ending: tab.line_ending,
                saved_at_ms: now_ms,
            });
        }

        collection
    }

    /// Atomically write recovery entries for a specific snapshot generation.
    /// Drops stale writes if the store is closed or a newer generation has been issued.
    pub fn write_entries_for_generation(
        &self,
        generation: u64,
        collection: RecoveryCollection,
    ) -> Result<usize, String> {
        Ok(self.write_snapshot(generation, collection)?.saved_count)
    }

    pub fn write_snapshot(
        &self,
        generation: u64,
        collection: RecoveryCollection,
    ) -> Result<RecoverySaveResult, String> {
        let _guard = self
            .inner
            .io_lock
            .lock()
            .map_err(|_| "Recovery lock poisoned".to_string())?;
        let state = self.inner.state.lock().map_err(|_| "Recovery state poisoned")?;
        if !matches!(*state, RecoveryState::Running(seq) if seq == generation) {
            return Ok(RecoverySaveResult {
                paused: matches!(*state, RecoveryState::Paused(_)),
                ..Default::default()
            });
        }
        drop(state);

        let mut entries = collection.entries;
        // Only newly checkpointed drafts count as saved. Merge under the I/O lock
        // so the previous generation cannot change between reading and replacing it.
        let count = entries.len();
        let result = RecoverySaveResult {
            saved_count: count,
            skipped_count: collection.skipped_count,
            paused: false,
        };
        if collection.skipped_count > 0 && self.file_path().try_exists().map_err(|e| e.to_string())? {
            let mut prior = self.load().ok_or("Cannot safely merge previous recovery snapshot")?;
            prior.entries.retain_mut(|entry| {
                if let Some(id) = &entry.recovery_id {
                    if collection.skipped_untitled_ids.contains(id) {
                        entry.path = None;
                        entry.disk_fingerprint = None;
                    }
                    return collection.skipped_ids.contains(id);
                }
                match &entry.path {
                    Some(path) => collection.skipped_paths.contains(&normalized_path_key(Path::new(path))),
                    None => collection.skipped_titles.contains(&entry.title),
                }
            });
            let mut merged_bytes: usize = entries.iter().map(|e| e.content.len()).sum();
            for retained in prior.entries {
                if merged_bytes.saturating_add(retained.content.len()) <= MAX_RECOVERY_TOTAL_BYTES {
                    merged_bytes += retained.content.len();
                    entries.push(retained);
                }
            }
        }
        if entries.is_empty() {
            self.clear_unlocked()?;
            return Ok(result);
        }

        fs::create_dir_all(&self.inner.dir).map_err(|e| {
            format!(
                "Failed to create recovery dir '{}': {e}",
                self.inner.dir.display()
            )
        })?;

        let snapshot = RecoverySnapshot {
            version: RECOVERY_FORMAT_VERSION,
            entries,
        };
        let bytes = serde_json::to_vec(&snapshot)
            .map_err(|e| format!("Failed to serialize recovery snapshot: {e}"))?;
        if bytes.len() as u64 > MAX_RECOVERY_FILE_BYTES {
            return Err("Recovery snapshot exceeds file limit; previous checkpoint retained".into());
        }

        atomic_write_bytes(&self.file_path(), &bytes)?;
        Ok(result)
    }

    /// Atomically write recovery entries to `recovery/recovery.json`.
    /// Clear when no new or retained checkpoints remain.
    pub fn write_entries(&self, entries: RecoveryCollection) -> Result<usize, String> {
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

    pub fn try_close(
        &self,
        allow_close: &AtomicBool,
        close: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        {
            let mut state = self.inner.state.lock().map_err(|_| "Recovery state poisoned")?;
            let RecoveryState::Running(seq) = *state else {
                return Err("Window is already closing".into());
            };
            *state = RecoveryState::Paused(seq);
            allow_close.store(true, Ordering::SeqCst);
        }
        // The native close may synchronously deliver Destroyed. Hold no locks here.
        if let Err(err) = close() {
            allow_close.store(false, Ordering::SeqCst);
            let mut state = self.inner.state.lock().map_err(|_| "Recovery state poisoned")?;
            if let RecoveryState::Paused(seq) = *state {
                *state = RecoveryState::Running(seq);
            }
            return Err(err);
        }
        Ok(())
    }

    pub fn finalize_and_clear(&self) -> Result<(), String> {
        *self.inner.state.lock().map_err(|_| "Recovery state poisoned")? = RecoveryState::Destroyed;
        self.clear()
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

        let collection = RecoveryStore::collect_entries(&ws);
        let entries = &collection.entries;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].content, "unsaved edit");
        assert_eq!(entries[1].content, "untitled draft");
        assert!(entries[1].path.is_none());

        // Budget enforcement skips tabs exceeding per-tab or total limit
        let budgeted = RecoveryStore::collect_entries_with_budget(&ws, 13, 20);
        assert_eq!(budgeted.entries.len(), 1);
        assert_eq!(budgeted.entries[0].content, "unsaved edit");
        assert_eq!(budgeted.skipped_count, 1);

        let written = store.write_entries(collection).unwrap();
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
    fn recovery_preserves_original_disk_baseline() {
        use crate::core::storage::{save_tab_with_mode, SaveMode};

        let dir = TestDir::new("baseline");
        let path = dir.path.join("draft.md");
        fs::write(&path, "A").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(path.clone(), "A".into(), LineEnding::Lf);
        let baseline = ws.tab(id).unwrap().disk_fingerprint().unwrap();
        ws.update_tab_content(id, "B".into()).unwrap();
        let store = RecoveryStore::new(dir.path.clone());
        store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap();
        fs::write(&path, "C (external)").unwrap();
        let entry = store.load().unwrap().entries.remove(0);
        assert_eq!(entry.disk_fingerprint, Some(baseline));
        let mut legacy = serde_json::to_value(&entry).unwrap();
        legacy.as_object_mut().unwrap().remove("diskFingerprint");

        for draft in [entry, serde_json::from_value(legacy).unwrap()] {
            for reopen in [false, true] {
                let mut restored = WorkspaceState::empty();
                if reopen {
                    restored.open_loaded_document(path.clone(), "C (external)".into(), LineEnding::Lf);
                }
                let (id, _) = restored.restore_recovery_entry(&draft);
                let tab = restored.tab(id).unwrap();
                assert_eq!(tab.content, "B");
                assert!(tab.has_external_conflict());
                let err = save_tab_with_mode(&mut restored, id, SaveMode::Checked).unwrap_err();
                assert!(err.starts_with("EXTERNAL_CONFLICT:"));
                assert_eq!(fs::read_to_string(&path).unwrap(), "C (external)");
            }
        }
    }

    #[test]
    fn oversized_draft_preserves_last_checkpoint() {
        let dir = TestDir::new("oversized");
        let store = RecoveryStore::new(dir.path.clone());
        let mut ws = WorkspaceState::new();
        let id = ws.tabs[0].id;
        ws.update_tab_content(id, "before".into()).unwrap();
        store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap();
        let previous = store.load().unwrap().entries.remove(0);

        ws.update_tab_content(id, "too large".into()).unwrap();
        let skipped = RecoveryStore::collect_entries_with_budget(&ws, 6, 10);
        assert_eq!(skipped.skipped_count, 1);
        assert_eq!(store.write_entries(skipped).unwrap(), 0);
        assert_eq!(store.load().unwrap().entries, [previous.clone()]);

        let other = ws.new_tab().id;
        ws.update_tab_content(other, "new".into()).unwrap();
        let mixed = RecoveryStore::collect_entries_with_budget(&ws, 6, 10);
        assert_eq!(mixed.skipped_count, 1);
        assert_eq!(store.write_entries(mixed).unwrap(), 1);
        let saved = store.load().unwrap().entries;
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].content, "new");
        assert_eq!(saved[1], previous);
    }

    #[test]
    fn retained_checkpoints_share_the_total_budget_with_new_drafts() {
        let dir = TestDir::new("bounded-merge");
        let store = RecoveryStore::new(dir.path.clone());
        let mut ws = WorkspaceState::empty();
        let first = ws.new_tab().id;
        let second = ws.new_tab().id;
        let keep = ws.new_tab().id;
        let skip = ws.new_tab().id;
        let remaining = MAX_RECOVERY_TOTAL_BYTES - 2 * MAX_RECOVERY_TAB_BYTES;
        ws.update_tab_content(keep, "k".repeat(remaining)).unwrap();
        // JSON escapes each control byte as six bytes: an unbounded merge exceeds 101 MiB.
        ws.update_tab_content(skip, "\x01".repeat(remaining)).unwrap();
        store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap();

        ws.update_tab_content(first, "a".repeat(MAX_RECOVERY_TAB_BYTES)).unwrap();
        ws.update_tab_content(second, "b".repeat(MAX_RECOVERY_TAB_BYTES)).unwrap();
        for id in [keep, skip] {
            ws.update_tab_content(id, "x".repeat(remaining + 1)).unwrap();
        }
        let next = RecoveryStore::collect_entries(&ws);
        assert_eq!(next.skipped_count, 2);
        assert_eq!(store.write_entries(next).unwrap(), 2);
        let entries = store.load().unwrap().entries;
        assert_eq!(entries.len(), 3);
        assert_eq!(entries.iter().map(|e| e.content.len()).sum::<usize>(), MAX_RECOVERY_TOTAL_BYTES);
        assert!(entries[2].content.starts_with('k'));
    }

    #[test]
    fn oversized_save_as_keeps_only_the_reopened_original_draft() {
        let dir = TestDir::new("save-as-oversized");
        let store = RecoveryStore::new(dir.path.clone());
        let a_path = dir.path.join("A.md");
        let b_path = dir.path.join("B.md");
        fs::write(&a_path, "disk").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(a_path.clone(), "disk".into(), LineEnding::Lf);
        ws.update_tab_content(id, "old".into()).unwrap();
        store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap();

        fs::write(&b_path, "old").unwrap();
        ws.tab_mut(id).unwrap().mark_saved(Some(b_path));
        ws.update_tab_content(id, "oversized".into()).unwrap();
        let reopened = ws.open_loaded_document(a_path.clone(), "disk".into(), LineEnding::Lf);
        ws.update_tab_content(reopened, "new".into()).unwrap();
        let mixed = RecoveryStore::collect_entries_with_budget(&ws, 4, 10);
        assert_eq!(mixed.skipped_count, 1);
        store.write_entries(mixed).unwrap();

        let entries = store.load().unwrap().entries;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "new");
        assert_eq!(
            fs::canonicalize(entries[0].path.as_deref().unwrap()).unwrap(),
            fs::canonicalize(a_path).unwrap()
        );
    }

    fn oversized_readonly_restore(store: &RecoveryStore, path: &Path) -> WorkspaceState {
        fs::write(path, "disk").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(path.to_owned(), "disk".into(), LineEnding::Lf);
        ws.update_tab_content(id, "edit".into()).unwrap();
        store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap();
        let previous = store.load().unwrap();
        let entry = &previous.entries[0];
        assert!(entry.path.is_some());

        let mut restarted = WorkspaceState::empty();
        restarted.open_loaded_document_chunk(
            path.to_owned(),
            "disk".into(),
            LineEnding::Lf,
            READONLY_FILE_THRESHOLD_BYTES + 1,
            0,
            11,
        );
        let (draft_id, _) = restarted.restore_recovery_entry(entry);
        let draft = restarted.tab(draft_id).unwrap();
        assert!(draft.path.is_none());
        assert_eq!(entry.recovery_id.as_ref(), Some(&draft.recovery_id));

        restarted.update_tab_content(draft_id, "oversized".into()).unwrap();
        restarted
    }

    #[test]
    fn oversized_untitled_draft_detaches_path_checkpoint_after_readonly_restore() {
        let dir = TestDir::new("readonly-oversized");
        let store = RecoveryStore::new(dir.path.clone());
        let restarted = oversized_readonly_restore(&store, &dir.path.join("note.md"));
        let mut previous = store.load().unwrap();
        previous.entries[0].path = None;
        previous.entries[0].disk_fingerprint = None;
        let skipped = RecoveryStore::collect_entries_with_budget(&restarted, 4, 10);
        assert_eq!(skipped.skipped_count, 1);
        assert_eq!(store.write_entries(skipped).unwrap(), 0);
        assert_eq!(store.load(), Some(previous));
    }

    #[test]
    fn oversized_readonly_checkpoint_restores_separately_from_reopened_writable_draft() {
        let dir = TestDir::new("readonly-reopen");
        let store = RecoveryStore::new(dir.path.clone());
        let path = dir.path.join("note.md");
        let mut ws = oversized_readonly_restore(&store, &path);
        let readonly = ws.find_tab_by_path(&path).unwrap();
        ws.close_tab(readonly, false).unwrap();
        let id = ws.open_loaded_document(path.clone(), "disk".into(), LineEnding::Lf);
        ws.update_tab_content(id, "new".into()).unwrap();
        let mixed = RecoveryStore::collect_entries_with_budget(&ws, 4, 10);
        assert_eq!(mixed.skipped_count, 1);
        assert_eq!(store.write_entries(mixed).unwrap(), 1);

        let entries = store.load().unwrap().entries;
        assert_eq!(entries.len(), 2);
        let mut restarted = WorkspaceState::empty();
        for entry in &entries {
            restarted.restore_recovery_entry(entry);
        }
        assert_eq!(restarted.tabs.len(), 2);
        let writable = restarted.tab(restarted.find_tab_by_path(&path).unwrap()).unwrap();
        assert_eq!(writable.content, "new");
        assert_eq!(writable.recovery_id, ws.tab(id).unwrap().recovery_id);
        let detached = restarted.tabs.iter().find(|tab| tab.path.is_none()).unwrap();
        assert_eq!(detached.content, "edit");
        assert!(detached.is_dirty());
    }

    #[test]
    fn oversized_restored_draft_survives_renumbering_without_reviving_closed_drafts() {
        let dir = TestDir::new("restart");
        let store = RecoveryStore::new(dir.path.clone());
        let mut ws = WorkspaceState::new();
        ws.update_tab_content(ws.tabs[0].id, "discard".into()).unwrap();
        let second = ws.new_tab().id;
        ws.update_tab_content(second, "keep".into()).unwrap();
        store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap();

        let store = RecoveryStore::new(dir.path.clone());
        let entry = store.load().unwrap().entries.remove(1);
        assert_eq!(entry.title, "Untitled-2");
        let mut restarted = WorkspaceState::new();
        let (id, _) = restarted.restore_recovery_entry(&entry);
        assert_eq!(restarted.tab(id).unwrap().title, "Untitled-1");
        restarted.update_tab_content(id, "oversized".into()).unwrap();
        let skipped = RecoveryStore::collect_entries_with_budget(&restarted, 4, 4);
        assert_eq!(store.write_entries(skipped).unwrap(), 0);
        assert_eq!(store.load().unwrap().entries, [entry]);

        let mut unrelated = WorkspaceState::new();
        unrelated.update_tab_content(unrelated.tabs[0].id, "oversized".into()).unwrap();
        store.write_entries(RecoveryStore::collect_entries_with_budget(&unrelated, 4, 4)).unwrap();
        assert!(!store.file_path().exists());
    }

    fn single(entry: RecoveryEntry) -> RecoveryCollection {
        RecoveryCollection {
            entries: vec![entry],
            ..Default::default()
        }
    }

    #[test]
    fn writing_empty_entries_clears_existing_recovery_file() {
        let dir = TestDir::new("clear-empty");
        let store = RecoveryStore::new(dir.path.clone());

        let entry = RecoveryEntry {
            recovery_id: None,
            title: "Untitled-1".to_string(),
            path: None,
            content: "draft".to_string(),
            disk_fingerprint: None,
            line_ending: LineEnding::Lf,
            saved_at_ms: 123,
        };
        assert_eq!(store.write_entries(single(entry)).unwrap(), 1);
        assert!(store.file_path().is_file());

        assert_eq!(store.write_entries(RecoveryCollection::default()).unwrap(), 0);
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
            recovery_id: None,
            title: "Untitled-1".to_string(),
            path: None,
            content: "recovered untitled".to_string(),
            disk_fingerprint: None,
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
            recovery_id: None,
            title: "note.md".to_string(),
            path: Some(file_path.to_string_lossy().into_owned()),
            content: "recovered draft".to_string(),
            disk_fingerprint: None,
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
        assert_eq!(disk_tab.disk_baseline, crate::core::model::DiskBaseline::UnverifiedRecovery);
        assert!(disk_tab.has_external_conflict());
        assert!(disk_tab.is_dirty());

        // 3. Merge into already open tab preserves original hash & fingerprint
        let open_path_id = ws.find_tab_by_path(&file_path).unwrap();
        let original_hash = ws.tab(open_path_id).unwrap().saved_content_hash;
        let original_fp = ws.tab(open_path_id).unwrap().disk_baseline;
        let updated_entry = RecoveryEntry {
            recovery_id: None,
            title: "note.md".to_string(),
            path: Some(file_path.to_string_lossy().into_owned()),
            content: "newer recovered draft".to_string(),
            disk_fingerprint: None,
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
        assert_eq!(merged_tab.disk_baseline, original_fp);
        assert!(merged_tab.is_dirty());

        // 4. Restore file whose disk copy no longer exists uses empty saved hash and stays dirty
        let gone_entry = RecoveryEntry {
            recovery_id: None,
            title: "gone.md".to_string(),
            path: Some(missing_path.to_string_lossy().into_owned()),
            content: "orphan draft".to_string(),
            disk_fingerprint: None,
            line_ending: LineEnding::Lf,
            saved_at_ms: 4,
        };
        let (gone_id, restored) = ws.restore_recovery_entry(&gone_entry);
        assert!(restored);
        let gone_tab = ws.tab(gone_id).unwrap();
        assert_eq!(gone_tab.content, "orphan draft");
        assert_eq!(gone_tab.saved_content_hash, hash_content(""));
        assert!(gone_tab.disk_fingerprint().is_none());
        assert!(gone_tab.is_dirty());
    }

    #[test]
    fn restoring_two_untitled_drafts_keeps_both_dirty_tabs() {
        let mut ws = WorkspaceState::new();
        let e1 = RecoveryEntry {
            recovery_id: None,
            title: "Untitled-1".to_string(),
            path: None,
            content: "first draft".to_string(),
            disk_fingerprint: None,
            line_ending: LineEnding::Lf,
            saved_at_ms: 1,
        };
        let e2 = RecoveryEntry {
            recovery_id: None,
            title: "Untitled-2".to_string(),
            path: None,
            content: "second draft".to_string(),
            disk_fingerprint: None,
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
    fn failed_close_retries_paused_checkpoint_without_new_input() {
        let dir = TestDir::new("paused-checkpoint");
        let store = RecoveryStore::new(dir.path.clone());
        let mut ws = WorkspaceState::empty();
        let id = ws.new_tab().id;
        ws.update_tab_content(id, "last edit".into()).unwrap();
        let allow = AtomicBool::new(false);
        let generation = store.next_generation().unwrap();
        let result = store.try_close(&allow, || {
            let RecoveryCheckpoint::Skipped(skipped) = store.prepare_snapshot(&ws).unwrap() else {
                panic!("paused checkpoint was accepted");
            };
            assert_eq!(serde_json::to_value(skipped).unwrap()["paused"], true);
            let queued = store
                .write_snapshot(generation, RecoveryStore::collect_entries(&ws))
                .unwrap();
            assert_eq!(serde_json::to_value(queued).unwrap()["paused"], true);
            assert!(!store.file_path().exists());
            Err("close failed".into())
        });
        assert!(result.is_err());
        let RecoveryCheckpoint::Ready(seq, entries) = store.prepare_snapshot(&ws).unwrap() else {
            panic!("checkpoint still paused after failed close");
        };
        let saved = store.write_snapshot(seq, entries).unwrap();
        assert!(!saved.paused);
        assert_eq!(saved.saved_count, 1);
        assert_eq!(store.load().unwrap().entries[0].content, "last edit");
    }

    #[test]
    fn failed_window_close_keeps_recovery_enabled() {
        let dir = TestDir::new("close-retry");
        let store = RecoveryStore::new(dir.path.clone());
        let mut ws = WorkspaceState::empty();
        let id = ws.new_tab().id;
        let allow = AtomicBool::new(false);
        ws.update_tab_content(id, "before".into()).unwrap();
        store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap();
        let result = store.try_close(&allow, || {
            assert!(allow.load(Ordering::SeqCst));
            assert!(store.next_generation().is_none());
            assert_eq!(store.load().unwrap().entries[0].content, "before");
            Err("close failed".into())
        });
        assert!(result.is_err());
        assert!(!allow.load(Ordering::SeqCst));
        ws.update_tab_content(id, "after".into()).unwrap();
        assert_eq!(store.write_entries(RecoveryStore::collect_entries(&ws)).unwrap(), 1);
        store.try_close(&allow, || Ok(())).unwrap();
        assert_eq!(store.load().unwrap().entries[0].content, "after");
        store.finalize_and_clear().unwrap();
        assert!(!store.file_path().exists());
        assert!(store.next_generation().is_none());
    }

    #[test]
    fn finalize_and_clear_blocks_new_generations_and_drops_stale_writes() {
        let dir = TestDir::new("shutdown-stale");
        let store = RecoveryStore::new(dir.path.clone());
        let gen1 = store.next_generation().expect("gen1");
        let gen2 = store.next_generation().expect("gen2");

        let entry = RecoveryEntry {
            recovery_id: None,
            title: "Untitled-1".to_string(),
            path: None,
            content: "stale".to_string(),
            disk_fingerprint: None,
            line_ending: LineEnding::Lf,
            saved_at_ms: 1,
        };
        // Older generation is silently dropped when a newer generation exists
        assert_eq!(
            store
                .write_entries_for_generation(gen1, single(entry.clone()))
                .unwrap(),
            0
        );
        assert!(!store.file_path().exists());

        store.finalize_and_clear().unwrap();
        assert!(store.next_generation().is_none());
        // Even gen2 is dropped after shutdown
        assert_eq!(
            store
                .write_entries_for_generation(gen2, single(entry))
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
            recovery_id: None,
            title: "huge.md".to_string(),
            path: Some(ro_path.to_string_lossy().into_owned()),
            content: "recovered user draft".to_string(),
            disk_fingerprint: None,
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
