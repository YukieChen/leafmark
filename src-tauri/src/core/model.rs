use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};

/// Maximum number of snapshots retained per tab in the undo/redo stacks.
pub const MAX_UNDO_HISTORY: usize = 100;

/// Maximum total byte size retained per tab in the undo stack (50 MiB).
pub const MAX_UNDO_BYTES: usize = 50 * 1024 * 1024;

/// File size threshold above which an editable file enters large-file mode (2 MiB).
pub const LARGE_FILE_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;

/// File size threshold above which a file opens in read-only chunked mode (20 MiB).
pub const READONLY_FILE_THRESHOLD_BYTES: u64 = 20 * 1024 * 1024;

/// Chunk size used when reading files in read-only chunked mode (2 MiB).
pub const READONLY_CHUNK_BYTES: u64 = 2 * 1024 * 1024;

/// Standard error message returned when a write operation targets a read-only large file.
pub const READ_ONLY_ERROR_MSG: &str =
    "READ_ONLY_LARGE_FILE: 此檔案超過 20 MB，僅供唯讀分段檢視，不可編輯或存檔";

/// Deterministic 64-bit FNV-1a hash (mixed with byte length) for exact dirty detection.
pub fn hash_content(content: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in content.as_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= content.len() as u64;
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    hash
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum LineEnding {
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::Crlf => "CRLF",
        }
    }
}

#[cfg(any(windows, test))]
fn strip_windows_verbatim_str(s: &str) -> Option<String> {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return Some(rest.to_string());
    }
    None
}

#[cfg(windows)]
fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match strip_windows_verbatim_str(&s) {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

#[cfg(not(windows))]
fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {
                    // Ignore `..` above filesystem root
                }
                _ => parts.push(comp),
            },
            other => parts.push(other),
        }
    }
    let mut out = PathBuf::new();
    for part in parts {
        out.push(part.as_os_str());
    }
    out
}

/// Normalize a file path for clean display and consistent cross-platform comparison.
pub fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return strip_windows_verbatim_prefix(canon);
    }

    let stripped_input = strip_windows_verbatim_prefix(path.to_path_buf());
    let abs = if stripped_input.is_absolute() {
        stripped_input
    } else if let Ok(cwd) = std::env::current_dir() {
        strip_windows_verbatim_prefix(cwd).join(&stripped_input)
    } else {
        stripped_input
    };

    let stripped = strip_windows_verbatim_prefix(abs);
    lexical_normalize(&stripped)
}

/// Produce a canonical comparison key for path deduplication.
/// Case-insensitive on Windows, case-sensitive on Unix-like systems.
pub fn canonical_path_key(path: &Path) -> String {
    let normalized = normalize_path(path);
    let raw = normalized.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        raw.replace('/', r"\").to_lowercase()
    }
    #[cfg(not(windows))]
    {
        raw
    }
}

pub fn extract_title(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskFingerprint {
    pub modified_ms: Option<u128>,
    pub len: u64,
}

/// Read the disk fingerprint (modification timestamp in ms and byte length) for a regular file.
/// Returns `None` if the path does not exist, is not a file, or cannot be read.
pub fn read_disk_fingerprint(path: &Path) -> Option<DiskFingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis());
    Some(DiskFingerprint {
        modified_ms,
        len: meta.len(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalChange {
    pub tab_id: u64,
    pub title: String,
    pub path: String,
    pub status: String, // "modified" | "deleted"
    pub is_dirty: bool,
}

#[derive(Debug, Clone)]
pub struct DocumentTab {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub content: String,
    pub saved_content_hash: u64,
    pub line_ending: LineEnding,
    pub saved_line_ending: LineEnding,
    pub disk_fingerprint: Option<DiskFingerprint>,
    pub disk_deleted_dismissed: bool,
    pub read_only: bool,
    pub file_size_bytes: u64,
    pub chunk_index: u64,
    pub chunk_count: u64,
    pub revision: u64,
    undo_stack: VecDeque<String>,
    undo_bytes: usize,
    redo_stack: VecDeque<String>,
}

impl DocumentTab {
    pub fn new_untitled(id: u64, untitled_index: u64) -> Self {
        let content = String::new();
        let saved_content_hash = hash_content(&content);
        Self {
            id,
            path: None,
            title: format!("Untitled-{untitled_index}"),
            content,
            saved_content_hash,
            line_ending: LineEnding::Lf,
            saved_line_ending: LineEnding::Lf,
            disk_fingerprint: None,
            disk_deleted_dismissed: false,
            read_only: false,
            file_size_bytes: 0,
            chunk_index: 0,
            chunk_count: 1,
            revision: 0,
            undo_stack: VecDeque::new(),
            undo_bytes: 0,
            redo_stack: VecDeque::new(),
        }
    }

    pub fn from_loaded(
        id: u64,
        path: PathBuf,
        content: String,
        line_ending: LineEnding,
    ) -> Self {
        let clean_path = normalize_path(&path);
        let normalized_content = content.replace("\r\n", "\n").replace('\r', "\n");
        let saved_content_hash = hash_content(&normalized_content);
        let title = extract_title(&clean_path);
        let disk_fingerprint = read_disk_fingerprint(&clean_path);
        let file_size_bytes = disk_fingerprint
            .map(|fp| fp.len)
            .unwrap_or(normalized_content.len() as u64);
        Self {
            id,
            path: Some(clean_path),
            title,
            content: normalized_content,
            saved_content_hash,
            line_ending,
            saved_line_ending: line_ending,
            disk_fingerprint,
            disk_deleted_dismissed: false,
            read_only: false,
            file_size_bytes,
            chunk_index: 0,
            chunk_count: 1,
            revision: 0,
            undo_stack: VecDeque::new(),
            undo_bytes: 0,
            redo_stack: VecDeque::new(),
        }
    }

    pub fn from_loaded_chunk(
        id: u64,
        path: PathBuf,
        content: String,
        line_ending: LineEnding,
        file_size_bytes: u64,
        chunk_index: u64,
        chunk_count: u64,
    ) -> Self {
        let clean_path = normalize_path(&path);
        let normalized_content = content.replace("\r\n", "\n").replace('\r', "\n");
        let saved_content_hash = hash_content(&normalized_content);
        let title = extract_title(&clean_path);
        let disk_fingerprint = read_disk_fingerprint(&clean_path);
        Self {
            id,
            path: Some(clean_path),
            title,
            content: normalized_content,
            saved_content_hash,
            line_ending,
            saved_line_ending: line_ending,
            disk_fingerprint,
            disk_deleted_dismissed: false,
            read_only: true,
            file_size_bytes,
            chunk_index,
            chunk_count: chunk_count.max(1),
            revision: 0,
            undo_stack: VecDeque::new(),
            undo_bytes: 0,
            redo_stack: VecDeque::new(),
        }
    }

    pub fn is_large_file(&self) -> bool {
        !self.read_only
            && (self.file_size_bytes > LARGE_FILE_THRESHOLD_BYTES
                || self.content.len() as u64 > LARGE_FILE_THRESHOLD_BYTES)
    }

    pub fn is_dirty(&self) -> bool {
        if self.read_only {
            return false;
        }
        hash_content(&self.content) != self.saved_content_hash
            || self.line_ending != self.saved_line_ending
    }

    pub fn is_pristine_untitled(&self) -> bool {
        self.path.is_none()
            && self.content.is_empty()
            && !self.is_dirty()
            && self.revision == 0
    }

    pub fn can_undo(&self) -> bool {
        !self.read_only && !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.read_only && !self.redo_stack.is_empty()
    }

    fn push_undo_entry(&mut self, snapshot: String) {
        self.undo_bytes = self.undo_bytes.saturating_add(snapshot.len());
        self.undo_stack.push_back(snapshot);
        while self.undo_stack.len() > MAX_UNDO_HISTORY
            || (self.undo_bytes > MAX_UNDO_BYTES && self.undo_stack.len() > 1)
        {
            if let Some(evicted) = self.undo_stack.pop_front() {
                self.undo_bytes = self.undo_bytes.saturating_sub(evicted.len());
            } else {
                break;
            }
        }
    }

    fn push_undo_snapshot(&mut self, snapshot: String) {
        self.push_undo_entry(snapshot);
        self.redo_stack.clear();
    }

    fn push_redo_snapshot(&mut self, snapshot: String) {
        if self.redo_stack.len() >= MAX_UNDO_HISTORY {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(snapshot);
    }

    /// Commit already LF-normalized content, recording an undo snapshot and advancing `revision`
    /// only when the content actually changed.
    pub(crate) fn commit_normalized_content(&mut self, new_content: String) -> bool {
        if new_content == self.content {
            return false;
        }
        let prev = std::mem::replace(&mut self.content, new_content);
        self.push_undo_snapshot(prev);
        self.revision += 1;
        true
    }

    pub fn set_content(&mut self, content: String) -> bool {
        let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        self.commit_normalized_content(normalized)
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };
        self.undo_bytes = self.undo_bytes.saturating_sub(prev.len());
        let current = std::mem::replace(&mut self.content, prev);
        self.push_redo_snapshot(current);
        self.revision += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop_back() else {
            return false;
        };
        let current = std::mem::replace(&mut self.content, next);
        self.push_undo_entry(current);
        self.revision += 1;
        true
    }

    pub fn mark_saved(&mut self, new_path: Option<PathBuf>) {
        if let Some(path) = new_path {
            let clean = normalize_path(&path);
            self.title = extract_title(&clean);
            self.path = Some(clean);
        }
        self.saved_content_hash = hash_content(&self.content);
        self.saved_line_ending = self.line_ending;
        self.disk_fingerprint = self.path.as_deref().and_then(read_disk_fingerprint);
        self.file_size_bytes = self
            .disk_fingerprint
            .map(|fp| fp.len)
            .unwrap_or(self.content.len() as u64);
        self.disk_deleted_dismissed = false;
    }

    /// Returns true if the file on disk diverged from the recorded fingerprint,
    /// or reappeared after the user dismissed a deletion warning.
    pub fn has_external_conflict(&self) -> bool {
        let Some(ref path) = self.path else {
            return false;
        };
        let current_fp = read_disk_fingerprint(path);
        if self.disk_deleted_dismissed {
            return current_fp.is_some();
        }
        match (self.disk_fingerprint, current_fp) {
            (Some(recorded_fp), Some(current)) => current != recorded_fp,
            _ => false,
        }
    }

    pub fn to_summary(&self) -> TabSummary {
        TabSummary {
            id: self.id,
            path: self.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            title: self.title.clone(),
            dirty: self.is_dirty(),
            line_ending: self.line_ending,
            revision: self.revision,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            read_only: self.read_only,
            is_large_file: self.is_large_file(),
            file_size_bytes: self.file_size_bytes,
            chunk_index: self.chunk_index,
            chunk_count: self.chunk_count,
        }
    }

    pub fn to_detail(&self) -> TabDetail {
        TabDetail {
            id: self.id,
            path: self.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            title: self.title.clone(),
            content: self.content.clone(),
            dirty: self.is_dirty(),
            line_ending: self.line_ending,
            revision: self.revision,
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            read_only: self.read_only,
            is_large_file: self.is_large_file(),
            file_size_bytes: self.file_size_bytes,
            chunk_index: self.chunk_index,
            chunk_count: self.chunk_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSummary {
    pub id: u64,
    pub path: Option<String>,
    pub title: String,
    pub dirty: bool,
    pub line_ending: LineEnding,
    pub revision: u64,
    pub can_undo: bool,
    pub can_redo: bool,
    pub read_only: bool,
    pub is_large_file: bool,
    pub file_size_bytes: u64,
    pub chunk_index: u64,
    pub chunk_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabDetail {
    pub id: u64,
    pub path: Option<String>,
    pub title: String,
    pub content: String,
    pub dirty: bool,
    pub line_ending: LineEnding,
    pub revision: u64,
    pub can_undo: bool,
    pub can_redo: bool,
    pub read_only: bool,
    pub is_large_file: bool,
    pub file_size_bytes: u64,
    pub chunk_index: u64,
    pub chunk_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub tabs: Vec<TabSummary>,
    pub active_tab_id: Option<u64>,
    pub active_tab: Option<TabDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseTabOutcome {
    Closed {
        tab_id: u64,
        title: String,
        active_tab_id: Option<u64>,
    },
    NeedsConfirmation {
        tab_id: u64,
        title: String,
    },
}

#[derive(Debug)]
pub struct WorkspaceState {
    pub tabs: Vec<DocumentTab>,
    pub active_tab_id: Option<u64>,
    pub next_id: u64,
    untitled_counter: u64,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceState {
    /// Create a workspace initialized with one blank untitled tab (`Untitled-1`).
    pub fn new() -> Self {
        let mut ws = Self::empty();
        ws.new_tab();
        ws
    }

    /// Create an empty workspace with no open tabs.
    pub fn empty() -> Self {
        Self {
            tabs: Vec::new(),
            active_tab_id: None,
            next_id: 1,
            untitled_counter: 1,
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn new_tab(&mut self) -> &DocumentTab {
        let id = self.alloc_id();
        let untitled_idx = self.untitled_counter;
        self.untitled_counter += 1;
        let tab = DocumentTab::new_untitled(id, untitled_idx);
        self.tabs.push(tab);
        self.active_tab_id = Some(id);
        self.tabs.last().expect("tab was just pushed")
    }

    pub fn find_tab_by_path(&self, path: &Path) -> Option<u64> {
        let target_key = canonical_path_key(path);
        self.tabs.iter().find_map(|tab| {
            tab.path
                .as_ref()
                .filter(|p| canonical_path_key(p) == target_key)
                .map(|_| tab.id)
        })
    }

    pub fn check_path_conflict(&self, tab_id: u64, target_path: &Path) -> Option<u64> {
        let target_key = canonical_path_key(target_path);
        self.tabs.iter().find_map(|tab| {
            if tab.id == tab_id {
                return None;
            }
            tab.path
                .as_ref()
                .filter(|p| canonical_path_key(p) == target_key)
                .map(|_| tab.id)
        })
    }

    /// Open a loaded document into the workspace.
    /// - Deduplicates by normalized path (activates existing tab instead of duplicating).
    /// - Replaces a single pristine untitled tab if it is the only open tab.
    pub fn open_loaded_document(
        &mut self,
        path: PathBuf,
        content: String,
        line_ending: LineEnding,
    ) -> u64 {
        if let Some(existing_id) = self.find_tab_by_path(&path) {
            self.active_tab_id = Some(existing_id);
            return existing_id;
        }

        let id = self.alloc_id();
        let loaded_tab = DocumentTab::from_loaded(id, path, content, line_ending);

        if self.tabs.len() == 1 && self.tabs[0].is_pristine_untitled() {
            self.tabs[0] = loaded_tab;
        } else {
            self.tabs.push(loaded_tab);
        }

        self.active_tab_id = Some(id);
        id
    }

    pub fn open_loaded_document_chunk(
        &mut self,
        path: PathBuf,
        content: String,
        line_ending: LineEnding,
        file_size_bytes: u64,
        chunk_index: u64,
        chunk_count: u64,
    ) -> u64 {
        if let Some(existing_id) = self.find_tab_by_path(&path) {
            self.active_tab_id = Some(existing_id);
            return existing_id;
        }

        let id = self.alloc_id();
        let loaded_tab = DocumentTab::from_loaded_chunk(
            id,
            path,
            content,
            line_ending,
            file_size_bytes,
            chunk_index,
            chunk_count,
        );

        if self.tabs.len() == 1 && self.tabs[0].is_pristine_untitled() {
            self.tabs[0] = loaded_tab;
        } else {
            self.tabs.push(loaded_tab);
        }

        self.active_tab_id = Some(id);
        id
    }

    fn restore_as_untitled_draft(&mut self, content: String, line_ending: LineEnding) -> u64 {
        let target_id = if self.tabs.len() == 1 && self.tabs[0].is_pristine_untitled() {
            self.tabs[0].id
        } else {
            self.new_tab().id
        };

        if let Some(tab) = self.tab_mut(target_id) {
            tab.content = content;
            tab.line_ending = line_ending;
            tab.revision += 1;
        }
        self.active_tab_id = Some(target_id);
        target_id
    }

    /// Restore a crash-recovery draft entry into the workspace while preserving
    /// original saved hashes and disk fingerprints so the tab stays dirty and safe to save.
    /// Returns `(tab_id, restored)`.
    pub fn restore_recovery_entry(
        &mut self,
        entry: &crate::core::recovery::RecoveryEntry,
    ) -> (u64, bool) {
        let normalized_content = entry.content.replace("\r\n", "\n").replace('\r', "\n");

        if let Some(ref raw_path) = entry.path {
            let target_path = PathBuf::from(raw_path);
            if let Some(existing_id) = self.find_tab_by_path(&target_path) {
                let is_read_only = self
                    .tab(existing_id)
                    .map(|t| t.read_only)
                    .unwrap_or(false);
                if is_read_only {
                    let draft_id =
                        self.restore_as_untitled_draft(normalized_content, entry.line_ending);
                    return (draft_id, true);
                }
                if let Some(tab) = self.tab_mut(existing_id) {
                    let changed =
                        tab.content != normalized_content || tab.line_ending != entry.line_ending;
                    tab.content = normalized_content;
                    tab.line_ending = entry.line_ending;
                    if changed {
                        tab.revision += 1;
                    }
                }
                self.active_tab_id = Some(existing_id);
                return (existing_id, true);
            }

            let clean_path = normalize_path(&target_path);
            let id = self.alloc_id();
            let loaded_from_disk = std::fs::metadata(&clean_path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= READONLY_FILE_THRESHOLD_BYTES)
                .and_then(|_| crate::core::storage::read_utf8_file(&clean_path).ok());

            let mut restored_tab = match loaded_from_disk {
                Some(loaded) => DocumentTab::from_loaded(
                    id,
                    loaded.path,
                    loaded.content,
                    loaded.line_ending,
                ),
                None => {
                    // If a file still exists on disk (e.g. > 20 MiB or non-UTF-8),
                    // set a sentinel fingerprint so saving forces external conflict confirmation.
                    let sentinel_fp = read_disk_fingerprint(&clean_path).map(|_| DiskFingerprint {
                        modified_ms: Some(0),
                        len: u64::MAX,
                    });
                    DocumentTab {
                        id,
                        path: Some(clean_path.clone()),
                        title: extract_title(&clean_path),
                        content: String::new(),
                        saved_content_hash: hash_content(""),
                        line_ending: LineEnding::Lf,
                        saved_line_ending: LineEnding::Lf,
                        disk_fingerprint: sentinel_fp,
                        disk_deleted_dismissed: false,
                        read_only: false,
                        file_size_bytes: normalized_content.len() as u64,
                        chunk_index: 0,
                        chunk_count: 1,
                        revision: 0,
                        undo_stack: VecDeque::new(),
                        undo_bytes: 0,
                        redo_stack: VecDeque::new(),
                    }
                }
            };
            restored_tab.content = normalized_content;
            restored_tab.line_ending = entry.line_ending;
            restored_tab.revision += 1;

            if self.tabs.len() == 1 && self.tabs[0].is_pristine_untitled() {
                self.tabs[0] = restored_tab;
            } else {
                self.tabs.push(restored_tab);
            }
            self.active_tab_id = Some(id);
            return (id, true);
        }

        let target_id = self.restore_as_untitled_draft(normalized_content, entry.line_ending);
        (target_id, true)
    }

    pub fn set_active_tab(&mut self, tab_id: u64) -> Result<(), String> {
        if self.tabs.iter().any(|t| t.id == tab_id) {
            self.active_tab_id = Some(tab_id);
            Ok(())
        } else {
            Err(format!("Tab {tab_id} not found"))
        }
    }

    pub fn tab(&self, tab_id: u64) -> Option<&DocumentTab> {
        self.tabs.iter().find(|t| t.id == tab_id)
    }

    pub fn tab_mut(&mut self, tab_id: u64) -> Option<&mut DocumentTab> {
        self.tabs.iter_mut().find(|t| t.id == tab_id)
    }

    pub fn active_tab(&self) -> Option<&DocumentTab> {
        let id = self.active_tab_id?;
        self.tab(id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut DocumentTab> {
        let id = self.active_tab_id?;
        self.tab_mut(id)
    }

    pub fn update_tab_content(&mut self, tab_id: u64, content: String) -> Result<bool, String> {
        let tab = self
            .tab_mut(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        if tab.read_only {
            return Err(READ_ONLY_ERROR_MSG.to_string());
        }
        tab.set_content(content);
        Ok(tab.is_dirty())
    }

    pub fn set_tab_line_ending(
        &mut self,
        tab_id: u64,
        line_ending: LineEnding,
    ) -> Result<WorkspaceSnapshot, String> {
        let tab = self
            .tab_mut(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        if tab.read_only {
            return Err(READ_ONLY_ERROR_MSG.to_string());
        }
        if tab.line_ending != line_ending {
            tab.line_ending = line_ending;
            tab.revision += 1;
        }
        Ok(self.snapshot())
    }

    pub fn undo_tab(&mut self, tab_id: u64) -> Result<bool, String> {
        let tab = self
            .tab_mut(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        if tab.read_only {
            return Err(READ_ONLY_ERROR_MSG.to_string());
        }
        Ok(tab.undo())
    }

    pub fn redo_tab(&mut self, tab_id: u64) -> Result<bool, String> {
        let tab = self
            .tab_mut(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        if tab.read_only {
            return Err(READ_ONLY_ERROR_MSG.to_string());
        }
        Ok(tab.redo())
    }

    pub fn set_tab_chunk(
        &mut self,
        tab_id: u64,
        content: String,
        line_ending: LineEnding,
        file_size_bytes: u64,
        chunk_index: u64,
        chunk_count: u64,
    ) -> Result<WorkspaceSnapshot, String> {
        let tab = self
            .tab_mut(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        if !tab.read_only {
            return Err("此頁籤並非唯讀分段檢視模式".to_string());
        }
        let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        let changed = normalized != tab.content
            || line_ending != tab.line_ending
            || chunk_index != tab.chunk_index
            || chunk_count != tab.chunk_count
            || file_size_bytes != tab.file_size_bytes;
        tab.content = normalized;
        tab.saved_content_hash = hash_content(&tab.content);
        tab.line_ending = line_ending;
        tab.saved_line_ending = line_ending;
        tab.file_size_bytes = file_size_bytes;
        tab.chunk_index = chunk_index;
        tab.chunk_count = chunk_count.max(1);
        if changed {
            tab.revision += 1;
        }
        Ok(self.snapshot())
    }

    pub fn reload_tab_chunk(
        &mut self,
        tab_id: u64,
        content: String,
        line_ending: LineEnding,
        file_size_bytes: u64,
        chunk_index: u64,
        chunk_count: u64,
        fp: Option<DiskFingerprint>,
    ) -> Result<WorkspaceSnapshot, String> {
        let tab = self
            .tab_mut(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        let changed = normalized != tab.content
            || line_ending != tab.line_ending
            || !tab.read_only
            || chunk_index != tab.chunk_index
            || chunk_count != tab.chunk_count
            || file_size_bytes != tab.file_size_bytes;
        tab.content = normalized;
        tab.saved_content_hash = hash_content(&tab.content);
        tab.line_ending = line_ending;
        tab.saved_line_ending = line_ending;
        tab.read_only = true;
        tab.file_size_bytes = file_size_bytes;
        tab.chunk_index = chunk_index;
        tab.chunk_count = chunk_count.max(1);
        tab.disk_fingerprint = fp;
        tab.disk_deleted_dismissed = false;
        tab.undo_stack.clear();
        tab.undo_bytes = 0;
        tab.redo_stack.clear();
        if changed {
            tab.revision += 1;
        }
        Ok(self.snapshot())
    }

    pub fn close_tab(&mut self, tab_id: u64, force: bool) -> Result<CloseTabOutcome, String> {
        let idx = self
            .tabs
            .iter()
            .position(|t| t.id == tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;

        if self.tabs[idx].is_dirty() && !force {
            return Ok(CloseTabOutcome::NeedsConfirmation {
                tab_id,
                title: self.tabs[idx].title.clone(),
            });
        }

        let removed = self.tabs.remove(idx);

        if self.active_tab_id == Some(tab_id) {
            self.active_tab_id = if self.tabs.is_empty() {
                None
            } else if idx < self.tabs.len() {
                Some(self.tabs[idx].id)
            } else {
                Some(self.tabs[self.tabs.len() - 1].id)
            };
        }

        Ok(CloseTabOutcome::Closed {
            tab_id: removed.id,
            title: removed.title,
            active_tab_id: self.active_tab_id,
        })
    }

    pub fn dirty_tab_titles(&self) -> Vec<String> {
        self.tabs
            .iter()
            .filter(|t| t.is_dirty())
            .map(|t| t.title.clone())
            .collect()
    }

    pub fn check_external_changes(&self) -> Vec<ExternalChange> {
        let mut changes = Vec::new();
        for tab in &self.tabs {
            if tab.read_only {
                continue;
            }
            let Some(ref path) = tab.path else {
                continue;
            };
            let status = if tab.disk_deleted_dismissed {
                if read_disk_fingerprint(path).is_some() {
                    "modified"
                } else {
                    continue;
                }
            } else {
                let Some(recorded_fp) = tab.disk_fingerprint else {
                    continue;
                };
                match read_disk_fingerprint(path) {
                    None => "deleted",
                    Some(current_fp) if current_fp != recorded_fp => "modified",
                    Some(_) => continue,
                }
            };
            changes.push(ExternalChange {
                tab_id: tab.id,
                title: tab.title.clone(),
                path: path.to_string_lossy().into_owned(),
                status: status.to_string(),
                is_dirty: tab.is_dirty(),
            });
        }
        changes
    }

    pub fn reload_tab_from_disk(
        &mut self,
        tab_id: u64,
        content: String,
        line_ending: LineEnding,
        fp: Option<DiskFingerprint>,
    ) -> Result<WorkspaceSnapshot, String> {
        let tab = self
            .tab_mut(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        let changed = normalized != tab.content || line_ending != tab.line_ending;
        if normalized != tab.content {
            let prev = std::mem::replace(&mut tab.content, normalized);
            tab.push_undo_snapshot(prev);
        }
        tab.saved_content_hash = hash_content(&tab.content);
        tab.line_ending = line_ending;
        tab.saved_line_ending = line_ending;
        tab.disk_fingerprint = fp;
        tab.file_size_bytes = fp.map(|f| f.len).unwrap_or(tab.content.len() as u64);
        tab.disk_deleted_dismissed = false;
        if changed {
            tab.revision += 1;
        }
        Ok(self.snapshot())
    }

    pub fn dismiss_external_change(&mut self, tab_id: u64, fp: Option<DiskFingerprint>) {
        if let Some(tab) = self.tab_mut(tab_id) {
            if fp.is_some() {
                tab.disk_fingerprint = fp;
                tab.disk_deleted_dismissed = false;
            } else {
                tab.disk_deleted_dismissed = true;
            }
        }
    }

    pub fn snapshot(&self) -> WorkspaceSnapshot {
        let tabs = self.tabs.iter().map(DocumentTab::to_summary).collect();
        let active_tab = self.active_tab().map(DocumentTab::to_detail);
        WorkspaceSnapshot {
            tabs,
            active_tab_id: self.active_tab_id,
            active_tab,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_workspace_has_pristine_untitled_tab_and_increments_titles() {
        let mut ws = WorkspaceState::new();
        assert_eq!(ws.tabs.len(), 1);
        assert_eq!(ws.tabs[0].title, "Untitled-1");
        assert!(!ws.tabs[0].is_dirty());
        assert!(ws.tabs[0].is_pristine_untitled());

        let t2_id = ws.new_tab().id;
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.tab(t2_id).unwrap().title, "Untitled-2");
        assert_eq!(ws.active_tab_id, Some(t2_id));
    }

    #[test]
    fn opening_file_replaces_single_pristine_untitled_tab() {
        let mut ws = WorkspaceState::new();
        assert_eq!(ws.tabs.len(), 1);

        let opened_id = ws.open_loaded_document(
            PathBuf::from("notes/demo.md"),
            "# Hello".to_string(),
            LineEnding::Lf,
        );
        assert_eq!(ws.tabs.len(), 1);
        assert_eq!(ws.active_tab_id, Some(opened_id));
        assert_eq!(ws.tabs[0].title, "demo.md");
        assert!(!ws.tabs[0].is_dirty());
    }

    #[test]
    fn opening_file_does_not_replace_dirty_untitled_tab() {
        let mut ws = WorkspaceState::new();
        let untitled_id = ws.tabs[0].id;
        ws.update_tab_content(untitled_id, "draft".to_string())
            .unwrap();

        let opened_id = ws.open_loaded_document(
            PathBuf::from("notes/demo.md"),
            "# Hello".to_string(),
            LineEnding::Lf,
        );
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.active_tab_id, Some(opened_id));
        assert_eq!(ws.tabs[0].title, "Untitled-1");
        assert_eq!(ws.tabs[1].title, "demo.md");
    }

    #[test]
    fn same_path_deduplication_activates_existing_tab() {
        let mut ws = WorkspaceState::new();
        let first_id = ws.open_loaded_document(
            PathBuf::from("folder/sub/../readme.md"),
            "hello".to_string(),
            LineEnding::Lf,
        );
        let second_id = ws.open_loaded_document(
            PathBuf::from("folder/other.md"),
            "world".to_string(),
            LineEnding::Lf,
        );
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.active_tab_id, Some(second_id));

        // Re-opening normalized equivalent path switches back without duplicating
        let dedup_id = ws.open_loaded_document(
            PathBuf::from("folder/./readme.md"),
            "should not overwrite".to_string(),
            LineEnding::Crlf,
        );
        assert_eq!(dedup_id, first_id);
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.active_tab_id, Some(first_id));
        assert_eq!(ws.tab(first_id).unwrap().content, "hello");
    }

    #[test]
    fn dirty_state_sets_on_edit_and_clears_when_reverted() {
        let mut ws = WorkspaceState::new();
        let id = ws.open_loaded_document(
            PathBuf::from("doc.md"),
            "initial content".to_string(),
            LineEnding::Lf,
        );
        assert!(!ws.tab(id).unwrap().is_dirty());

        let dirty_after_edit = ws
            .update_tab_content(id, "modified content".to_string())
            .unwrap();
        assert!(dirty_after_edit);
        assert!(ws.tab(id).unwrap().is_dirty());

        // Reverting back to original text clears dirty automatically
        let dirty_after_revert = ws
            .update_tab_content(id, "initial content".to_string())
            .unwrap();
        assert!(!dirty_after_revert);
        assert!(!ws.tab(id).unwrap().is_dirty());
    }

    #[test]
    fn close_dirty_tab_requires_confirmation_unless_forced() {
        let mut ws = WorkspaceState::new();
        let t1 = ws.tabs[0].id;
        let t2 = ws.new_tab().id;
        ws.update_tab_content(t2, "unsaved".to_string()).unwrap();

        let outcome = ws.close_tab(t2, false).unwrap();
        assert_eq!(
            outcome,
            CloseTabOutcome::NeedsConfirmation {
                tab_id: t2,
                title: "Untitled-2".to_string(),
            }
        );
        assert_eq!(ws.tabs.len(), 2);

        let forced = ws.close_tab(t2, true).unwrap();
        assert_eq!(
            forced,
            CloseTabOutcome::Closed {
                tab_id: t2,
                title: "Untitled-2".to_string(),
                active_tab_id: Some(t1),
            }
        );
        assert_eq!(ws.tabs.len(), 1);
        assert_eq!(ws.active_tab_id, Some(t1));
    }

    #[test]
    fn undo_redo_tracks_edits_revisions_and_clears_dirty_when_reverted_to_saved() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("history.md"),
            "v0".to_string(),
            LineEnding::Lf,
        );

        let t = ws.tab(id).unwrap();
        assert_eq!(t.revision, 0);
        assert!(!t.is_dirty());
        assert!(!t.can_undo());
        assert!(!t.can_redo());

        // Edit 1
        ws.update_tab_content(id, "v1".to_string()).unwrap();
        let t = ws.tab(id).unwrap();
        assert_eq!(t.revision, 1);
        assert!(t.is_dirty());
        assert!(t.can_undo());
        assert!(!t.can_redo());

        // No-op edit does not advance revision or push duplicate undo entry
        ws.update_tab_content(id, "v1".to_string()).unwrap();
        assert_eq!(ws.tab(id).unwrap().revision, 1);

        // Edit 2
        ws.update_tab_content(id, "v2".to_string()).unwrap();
        assert_eq!(ws.tab(id).unwrap().revision, 2);

        // Undo back to v1
        assert!(ws.undo_tab(id).unwrap());
        let t = ws.tab(id).unwrap();
        assert_eq!(t.content, "v1");
        assert_eq!(t.revision, 3);
        assert!(t.is_dirty());
        assert!(t.can_undo());
        assert!(t.can_redo());

        // Undo back to v0 (saved content) -> dirty automatically clears
        assert!(ws.undo_tab(id).unwrap());
        let t = ws.tab(id).unwrap();
        assert_eq!(t.content, "v0");
        assert_eq!(t.revision, 4);
        assert!(!t.is_dirty());
        assert!(!t.can_undo());
        assert!(t.can_redo());

        // Further undo is a no-op
        assert!(!ws.undo_tab(id).unwrap());
        assert_eq!(ws.tab(id).unwrap().revision, 4);

        // Redo to v1
        assert!(ws.redo_tab(id).unwrap());
        let t = ws.tab(id).unwrap();
        assert_eq!(t.content, "v1");
        assert_eq!(t.revision, 5);
        assert!(t.is_dirty());

        // New edit clears redo stack
        ws.update_tab_content(id, "v1-branch".to_string()).unwrap();
        let t = ws.tab(id).unwrap();
        assert_eq!(t.revision, 6);
        assert!(!t.can_redo());
        assert!(!ws.redo_tab(id).unwrap());

        // Save at v1-branch, edit again, undo -> dirty clears automatically
        ws.tab_mut(id).unwrap().mark_saved(None);
        assert!(!ws.tab(id).unwrap().is_dirty());
        ws.update_tab_content(id, "v2-unsaved".to_string()).unwrap();
        assert!(ws.tab(id).unwrap().is_dirty());
        assert!(ws.undo_tab(id).unwrap());
        assert_eq!(ws.tab(id).unwrap().content, "v1-branch");
        assert!(!ws.tab(id).unwrap().is_dirty());
    }

    #[test]
    fn undo_history_is_bounded_by_max_undo_history() {
        let mut ws = WorkspaceState::new();
        let id = ws.tabs[0].id;

        let total_edits = MAX_UNDO_HISTORY + 25;
        for i in 1..=total_edits {
            ws.update_tab_content(id, format!("rev-{i}")).unwrap();
        }
        assert_eq!(ws.tab(id).unwrap().revision, total_edits as u64);

        let mut undo_count = 0;
        while ws.undo_tab(id).unwrap() {
            undo_count += 1;
        }
        assert_eq!(undo_count, MAX_UNDO_HISTORY);
        assert_eq!(ws.tab(id).unwrap().content, "rev-25");
        assert!(!ws.tab(id).unwrap().can_undo());
    }

    #[test]
    fn strip_windows_verbatim_prefix_allows_parent_dir_folding() {
        let stripped_drive =
            strip_windows_verbatim_str(r"\\?\C:\a\..\b.md").expect("strip drive verbatim");
        assert_eq!(stripped_drive, r"C:\a\..\b.md");

        let stripped_unc = strip_windows_verbatim_str(r"\\?\UNC\server\share\a\..\b.md")
            .expect("strip UNC verbatim");
        assert_eq!(stripped_unc, r"\\server\share\a\..\b.md");

        assert_eq!(strip_windows_verbatim_str("/normal/path.md"), None);

        // Verify lexical_normalize folds parent directories on normalized paths
        assert_eq!(
            lexical_normalize(Path::new("/a/sub/../b.md")),
            PathBuf::from("/a/b.md")
        );
    }

    #[test]
    fn dto_serialization_exposes_revision_and_undo_redo_flags() {
        let mut ws = WorkspaceState::new();
        let id = ws.tabs[0].id;
        ws.update_tab_content(id, "hello".to_string()).unwrap();

        let snap = ws.snapshot();
        let json = serde_json::to_value(&snap).unwrap();
        assert_eq!(json["tabs"][0]["revision"], 1);
        assert_eq!(json["tabs"][0]["canUndo"], true);
        assert_eq!(json["tabs"][0]["canRedo"], false);
        assert_eq!(json["activeTab"]["revision"], 1);
        assert_eq!(json["activeTab"]["canUndo"], true);
        assert_eq!(json["activeTab"]["canRedo"], false);
    }

    #[test]
    fn set_tab_line_ending_toggles_dirty_and_restores_on_revert_or_save() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("eol.md"),
            "line1\nline2".to_string(),
            LineEnding::Lf,
        );
        assert!(!ws.tab(id).unwrap().is_dirty());
        assert_eq!(ws.tab(id).unwrap().line_ending, LineEnding::Lf);
        assert_eq!(ws.tab(id).unwrap().saved_line_ending, LineEnding::Lf);

        // No-op switch keeps clean state.
        let snap_noop = ws.set_tab_line_ending(id, LineEnding::Lf).unwrap();
        assert!(!snap_noop.active_tab.as_ref().unwrap().dirty);

        // Switching LF -> CRLF marks dirty.
        let snap_crlf = ws.set_tab_line_ending(id, LineEnding::Crlf).unwrap();
        let active = snap_crlf.active_tab.as_ref().unwrap();
        assert_eq!(active.line_ending, LineEnding::Crlf);
        assert!(active.dirty);

        // Switching back CRLF -> LF clears dirty automatically.
        let snap_revert = ws.set_tab_line_ending(id, LineEnding::Lf).unwrap();
        let active = snap_revert.active_tab.as_ref().unwrap();
        assert_eq!(active.line_ending, LineEnding::Lf);
        assert!(!active.dirty);

        // Switch to CRLF and mark saved -> saved_line_ending updates, dirty clears.
        ws.set_tab_line_ending(id, LineEnding::Crlf).unwrap();
        assert!(ws.tab(id).unwrap().is_dirty());
        ws.tab_mut(id).unwrap().mark_saved(None);
        assert!(!ws.tab(id).unwrap().is_dirty());
        assert_eq!(ws.tab(id).unwrap().saved_line_ending, LineEnding::Crlf);

        // Now switching to LF becomes dirty.
        ws.set_tab_line_ending(id, LineEnding::Lf).unwrap();
        assert!(ws.tab(id).unwrap().is_dirty());

        // Missing tab returns Err.
        assert!(ws.set_tab_line_ending(999, LineEnding::Lf).is_err());
    }

    #[test]
    fn external_changes_detect_modified_deleted_reload_and_dismiss() {
        let seq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "leafmark-ext-{}-{}",
            std::process::id(),
            seq
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mod_path = dir.join("mod.md");
        let del_path = dir.join("del.md");
        std::fs::write(&mod_path, "v1").unwrap();
        std::fs::write(&del_path, "keep").unwrap();

        let mut ws = WorkspaceState::empty();
        let mod_id = ws.open_loaded_document(mod_path.clone(), "v1".to_string(), LineEnding::Lf);
        let del_id = ws.open_loaded_document(del_path.clone(), "keep".to_string(), LineEnding::Lf);
        assert!(ws.check_external_changes().is_empty());

        // Modify one file (different length guarantees fingerprint change) and delete the other.
        std::fs::write(&mod_path, "v2 external longer").unwrap();
        std::fs::remove_file(&del_path).unwrap();

        let changes = ws.check_external_changes();
        assert_eq!(changes.len(), 2);
        let mod_change = changes.iter().find(|c| c.tab_id == mod_id).unwrap();
        assert_eq!(mod_change.status, "modified");
        assert!(!mod_change.is_dirty);

        let del_change = changes.iter().find(|c| c.tab_id == del_id).unwrap();
        assert_eq!(del_change.status, "deleted");
        assert!(!del_change.is_dirty);

        // Local edit marks dirty; reload clears dirty AND preserves undo snapshot.
        ws.update_tab_content(mod_id, "local draft".to_string()).unwrap();
        assert!(ws.tab(mod_id).unwrap().is_dirty());
        let new_fp = read_disk_fingerprint(&mod_path);
        let expected_size = new_fp.map(|f| f.len).unwrap();
        let snap = ws
            .reload_tab_from_disk(mod_id, "v2 external longer".to_string(), LineEnding::Crlf, new_fp)
            .unwrap();
        let reloaded = snap.tabs.iter().find(|t| t.id == mod_id).unwrap();
        assert!(!reloaded.dirty);
        assert_eq!(reloaded.line_ending, LineEnding::Crlf);
        assert!(reloaded.can_undo);
        assert_eq!(ws.tab(mod_id).unwrap().content, "v2 external longer");
        assert_eq!(ws.tab(mod_id).unwrap().file_size_bytes, expected_size);

        // Undo restores the pre-reload local draft!
        assert!(ws.undo_tab(mod_id).unwrap());
        assert_eq!(ws.tab(mod_id).unwrap().content, "local draft");
        assert!(ws.tab(mod_id).unwrap().is_dirty());

        // Dismiss clears external change until modified again.
        ws.dismiss_external_change(del_id, None);
        assert!(ws.tab(del_id).unwrap().disk_deleted_dismissed);
        assert!(ws.tab(del_id).unwrap().disk_fingerprint.is_some());
        let remaining = ws.check_external_changes();
        assert!(remaining.is_empty());
        assert!(!ws.tab(del_id).unwrap().has_external_conflict());

        // Recreating the dismissed deleted file must report `modified` and trigger conflict protection.
        std::fs::write(&del_path, "recreated externally").unwrap();
        let recreated_changes = ws.check_external_changes();
        assert_eq!(recreated_changes.len(), 1);
        assert_eq!(recreated_changes[0].tab_id, del_id);
        assert_eq!(recreated_changes[0].status, "modified");
        assert!(ws.tab(del_id).unwrap().has_external_conflict());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_history_is_bounded_by_max_undo_bytes() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("big-undo.md"),
            "initial".to_string(),
            LineEnding::Lf,
        );

        // Each snapshot is 18 MiB; 4 edits push snapshots totaling > 50 MiB.
        let chunk_size = 18 * 1024 * 1024;
        let s1 = "a".repeat(chunk_size);
        let s2 = "b".repeat(chunk_size);
        let s3 = "c".repeat(chunk_size);
        let s4 = "d".repeat(chunk_size);

        ws.update_tab_content(id, s1).unwrap();
        ws.update_tab_content(id, s2).unwrap();
        ws.update_tab_content(id, s3).unwrap();
        ws.update_tab_content(id, s4).unwrap();

        let tab = ws.tab(id).unwrap();
        assert!(tab.undo_bytes <= MAX_UNDO_BYTES);
        assert!(tab.undo_stack.len() >= 1);
        assert_eq!(tab.undo_bytes, tab.undo_stack.iter().map(String::len).sum::<usize>());

        // Eviction drops oldest snapshots while keeping the most recent ones within 50 MiB.
        assert_eq!(tab.undo_stack.len(), 2);

        // Even a single snapshot larger than MAX_UNDO_BYTES is still retained (at least 1 step).
        let huge = "z".repeat(MAX_UNDO_BYTES + 1024);
        ws.update_tab_content(id, huge).unwrap();
        ws.update_tab_content(id, "after-huge".to_string()).unwrap();
        let tab_after = ws.tab(id).unwrap();
        assert_eq!(tab_after.undo_stack.len(), 1);
        assert_eq!(tab_after.undo_bytes, MAX_UNDO_BYTES + 1024);
        assert!(ws.undo_tab(id).unwrap());
        assert_eq!(ws.tab(id).unwrap().content.len(), MAX_UNDO_BYTES + 1024);
    }

    #[test]
    fn readonly_tab_rejects_mutations_and_exposes_dto_flags() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document_chunk(
            PathBuf::from("huge.log"),
            "chunk 0 content".to_string(),
            LineEnding::Lf,
            READONLY_FILE_THRESHOLD_BYTES + 1024,
            0,
            11,
        );

        assert!(ws.tab(id).unwrap().read_only);
        assert!(!ws.tab(id).unwrap().is_dirty());
        assert!(!ws.tab(id).unwrap().is_large_file());

        assert!(ws
            .update_tab_content(id, "hack".to_string())
            .unwrap_err()
            .starts_with("READ_ONLY_LARGE_FILE:"));
        assert!(ws
            .undo_tab(id)
            .unwrap_err()
            .starts_with("READ_ONLY_LARGE_FILE:"));
        assert!(ws
            .redo_tab(id)
            .unwrap_err()
            .starts_with("READ_ONLY_LARGE_FILE:"));
        assert!(ws
            .set_tab_line_ending(id, LineEnding::Crlf)
            .unwrap_err()
            .starts_with("READ_ONLY_LARGE_FILE:"));

        let json = serde_json::to_value(ws.snapshot()).unwrap();
        assert_eq!(json["activeTab"]["readOnly"], true);
        assert_eq!(json["activeTab"]["isLargeFile"], false);
        assert_eq!(
            json["activeTab"]["fileSizeBytes"],
            READONLY_FILE_THRESHOLD_BYTES + 1024
        );
        assert_eq!(json["activeTab"]["chunkIndex"], 0);
        assert_eq!(json["activeTab"]["chunkCount"], 11);
    }
}
