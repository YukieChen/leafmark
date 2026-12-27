use crate::core::storage::LoadedFile;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// File size threshold above which an editable file enters large-file mode (2 MiB).
pub const LARGE_FILE_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;

/// File size threshold above which a file opens in read-only chunked mode (20 MiB).
pub const READONLY_FILE_THRESHOLD_BYTES: u64 = 20 * 1024 * 1024;

/// Chunk size used when reading files in read-only chunked mode (2 MiB).
pub const READONLY_CHUNK_BYTES: u64 = 2 * 1024 * 1024;

/// Standard error message returned when a write operation targets a read-only large file.
pub const READ_ONLY_ERROR_MSG: &str =
    "READ_ONLY_LARGE_FILE: This file exceeds 20 MB and is open in read-only chunk viewer mode (editing and saving are disabled)";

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
pub(super) fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    match strip_windows_verbatim_str(&s) {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

#[cfg(not(windows))]
pub(super) fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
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
    normalized_path_key(&normalize_path(path))
}

pub(super) fn normalized_path_key(normalized: &Path) -> String {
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
    Some(fingerprint_from_metadata(&meta))
}

pub(super) fn fingerprint_from_metadata(meta: &std::fs::Metadata) -> DiskFingerprint {
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis());
    DiskFingerprint {
        modified_ms,
        len: meta.len(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalChange {
    pub fingerprint: Option<DiskFingerprint>,
    pub tab_id: u64,
    pub title: String,
    pub path: String,
    pub status: String, // "modified" | "deleted"
    pub is_dirty: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskBaseline {
    Untitled,
    Known(DiskFingerprint),
    UnknownAfterWrite,
    UnverifiedRecovery,
}

/// Immutable LF text. Snapshots share the buffer; its dirty-check hash cannot drift.
#[derive(Debug, Clone)]
pub struct DocumentText {
    text: Arc<String>,
    hash: u64,
}

impl From<String> for DocumentText {
    fn from(text: String) -> Self {
        Self { hash: hash_content(&text), text: Arc::new(text) }
    }
}

impl std::ops::Deref for DocumentText {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl PartialEq<&str> for DocumentText {
    fn eq(&self, other: &&str) -> bool {
        self.text.as_str() == *other
    }
}

#[derive(Debug, Clone)]
pub struct DocumentTab {
    pub id: u64,
    pub recovery_id: String,
    pub path: Option<PathBuf>,
    pub title: String,
    pub content: DocumentText,
    pub saved_content_hash: u64,
    pub line_ending: LineEnding,
    pub saved_line_ending: LineEnding,
    pub disk_baseline: DiskBaseline,
    pub dismissed_external_fingerprint: Option<DiskFingerprint>,
    pub disk_deleted_dismissed: bool,
    pub read_only: bool,
    pub file_size_bytes: u64,
    pub chunk_index: u64,
    pub chunk_count: u64,
    pub revision: u64,
}

fn new_recovery_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{}-{nanos}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

impl DocumentTab {
    pub fn new_untitled(id: u64, untitled_index: u64) -> Self {
        let content = DocumentText::from(String::new());
        let saved_content_hash = content.hash;
        Self {
            id,
            recovery_id: new_recovery_id(),
            path: None,
            title: format!("Untitled-{untitled_index}"),
            content,
            saved_content_hash,
            line_ending: LineEnding::Lf,
            saved_line_ending: LineEnding::Lf,
            disk_baseline: DiskBaseline::Untitled,
            dismissed_external_fingerprint: None,
            disk_deleted_dismissed: false,
            read_only: false,
            file_size_bytes: 0,
            chunk_index: 0,
            chunk_count: 1,
            revision: 0,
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
        let disk_fingerprint = read_disk_fingerprint(&clean_path);
        Self::from_normalized(id, clean_path, normalized_content, line_ending, disk_fingerprint)
    }

    fn from_normalized(
        id: u64,
        clean_path: PathBuf,
        normalized_content: String,
        line_ending: LineEnding,
        disk_fingerprint: Option<DiskFingerprint>,
    ) -> Self {
        let content = DocumentText::from(normalized_content);
        let saved_content_hash = content.hash;
        let title = extract_title(&clean_path);
        let file_size_bytes = disk_fingerprint
            .map(|fp| fp.len)
            .unwrap_or(content.len() as u64);
        Self {
            id,
            recovery_id: new_recovery_id(),
            path: Some(clean_path),
            title,
            content,
            saved_content_hash,
            line_ending,
            saved_line_ending: line_ending,
            disk_baseline: disk_fingerprint.map_or(DiskBaseline::UnverifiedRecovery, DiskBaseline::Known),
            dismissed_external_fingerprint: None,
            disk_deleted_dismissed: false,
            read_only: false,
            file_size_bytes,
            chunk_index: 0,
            chunk_count: 1,
            revision: 0,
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
        Self {
            read_only: true,
            file_size_bytes,
            chunk_index,
            chunk_count: chunk_count.max(1),
            ..Self::from_loaded(id, path, content, line_ending)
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
        self.content.hash != self.saved_content_hash
            || self.line_ending != self.saved_line_ending
    }

    pub fn is_pristine_untitled(&self) -> bool {
        self.path.is_none()
            && self.content.is_empty()
            && !self.is_dirty()
            && self.revision == 0
    }

    /// Commit already LF-normalized content and advance `revision` only when it actually changed.
    pub(crate) fn commit_normalized_content(&mut self, new_content: String) -> bool {
        if self.content == new_content.as_str() {
            return false;
        }
        self.install_changed_text(new_content.into());
        true
    }

    pub(super) fn install_changed_text(&mut self, content: DocumentText) {
        self.content = content;
        self.revision += 1;
    }

    pub fn set_content(&mut self, content: String) -> bool {
        let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        self.commit_normalized_content(normalized)
    }

    pub fn disk_fingerprint(&self) -> Option<DiskFingerprint> {
        match self.disk_baseline {
            DiskBaseline::Known(fp) => Some(fp),
            DiskBaseline::Untitled | DiskBaseline::UnknownAfterWrite | DiskBaseline::UnverifiedRecovery => None,
        }
    }

    pub fn mark_saved(&mut self, new_path: Option<PathBuf>) {
        if let Some(path) = new_path {
            let clean = normalize_path(&path);
            self.title = extract_title(&clean);
            self.path = Some(clean);
        }
        self.recovery_id = new_recovery_id();
        self.saved_content_hash = self.content.hash;
        self.saved_line_ending = self.line_ending;
        self.disk_baseline = match self.path.as_deref() {
            None => DiskBaseline::Untitled,
            Some(path) => read_disk_fingerprint(path)
                .map_or(DiskBaseline::UnknownAfterWrite, DiskBaseline::Known),
        };
        self.file_size_bytes = self
            .disk_fingerprint()
            .map(|fp| fp.len)
            .unwrap_or(self.content.len() as u64);
        self.disk_deleted_dismissed = false;
        self.dismissed_external_fingerprint = None;
    }

    /// Returns true if the file on disk diverged from the recorded fingerprint,
    /// or reappeared after the user dismissed a deletion warning.
    pub fn has_external_conflict(&self) -> bool {
        let Some(ref path) = self.path else {
            return false;
        };
        // Dismissing the notification never authorizes a write.
        self.disk_deleted_dismissed || self.disk_fingerprint().is_none()
            || self.disk_fingerprint() != read_disk_fingerprint(path)
    }

    pub fn to_summary(&self) -> TabSummary {
        TabSummary {
            id: self.id,
            path: self.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            title: self.title.clone(),
            dirty: self.is_dirty(),
            line_ending: self.line_ending,
            revision: self.revision,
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
            content: self.content.to_string(),
            dirty: self.is_dirty(),
            line_ending: self.line_ending,
            revision: self.revision,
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
    pub read_only: bool,
    pub is_large_file: bool,
    pub file_size_bytes: u64,
    pub chunk_index: u64,
    pub chunk_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub state_version: u64,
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
    state_version: u64,
    pub tabs: Vec<DocumentTab>,
    pub active_tab_id: Option<u64>,
    pub next_id: u64,
    untitled_counter: u64,
}

const STALE_CHUNK: &str = "STALE_CHUNK: File changed; reload before navigating";
const STALE_RELOAD: &str = "STALE_RELOAD: Document revision or path changed";

#[derive(Clone, Copy, Default)]
pub enum CommitAccess {
    #[default]
    Any,
    Writable,
    ChunkViewer,
    Export,
}

/// Preconditions captured before an operation releases the workspace lock.
#[derive(Clone, Copy, Default)]
pub struct DocumentCommitGuard<'a> {
    pub tab_id: u64,
    pub expected_revision: Option<u64>,
    pub expected_path: Option<&'a Path>,
    pub access: CommitAccess,
    pub require_active: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CommitError {
    Missing(u64),
    Inactive,
    ReadOnly,
    NotChunkViewer,
    NoPath,
    PathChanged,
    RevisionChanged { expected: u64, actual: u64 },
}

impl From<CommitError> for String {
    fn from(error: CommitError) -> Self {
        match error {
            CommitError::Missing(id) => format!("Tab {id} not found"),
            CommitError::Inactive => "STALE_SEARCH_SCOPE: Active tab changed".into(),
            CommitError::ReadOnly => READ_ONLY_ERROR_MSG.into(),
            CommitError::NotChunkViewer => "This tab is not in read-only chunk viewer mode".into(),
            CommitError::NoPath | CommitError::PathChanged | CommitError::RevisionChanged { .. } => STALE_RELOAD.into(),
        }
    }
}

impl<'a> DocumentCommitGuard<'a> {
    pub fn writable(tab_id: u64) -> Self {
        Self { tab_id, access: CommitAccess::Writable, ..Self::default() }
    }

    pub fn reload(tab_id: u64, revision: u64, path: &'a Path) -> Self {
        Self {
            tab_id,
            expected_revision: Some(revision),
            expected_path: Some(path),
            ..Self::default()
        }
    }

    pub fn chunk(tab_id: u64, path: Option<&'a Path>) -> Self {
        Self { tab_id, expected_path: path, access: CommitAccess::ChunkViewer, ..Self::default() }
    }

    pub(crate) fn validate_tab(self, tab: &DocumentTab) -> Result<(), CommitError> {
        if tab.id != self.tab_id {
            return Err(CommitError::Missing(self.tab_id));
        }
        match self.access {
            CommitAccess::Writable if tab.read_only => return Err(CommitError::ReadOnly),
            CommitAccess::ChunkViewer if !tab.read_only => return Err(CommitError::NotChunkViewer),
            CommitAccess::Any | CommitAccess::Writable | CommitAccess::ChunkViewer | CommitAccess::Export => {}
        }
        if let Some(expected) = self.expected_path {
            if tab.path.as_deref().ok_or(CommitError::NoPath)? != expected {
                return Err(CommitError::PathChanged);
            }
        }
        if let Some(expected) = self.expected_revision {
            if tab.revision != expected {
                return Err(CommitError::RevisionChanged { expected, actual: tab.revision });
            }
        }
        // Export must report stale diagram data before read-only mode.
        if matches!(self.access, CommitAccess::Export) && tab.read_only {
            return Err(CommitError::ReadOnly);
        }
        Ok(())
    }
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceState {
    fn commit_index(&self, guard: DocumentCommitGuard<'_>) -> Result<usize, CommitError> {
        if guard.require_active && self.active_tab_id != Some(guard.tab_id) {
            return Err(CommitError::Inactive);
        }
        let index = self.tabs.iter().position(|tab| tab.id == guard.tab_id)
            .ok_or(CommitError::Missing(guard.tab_id))?;
        guard.validate_tab(&self.tabs[index])?;
        Ok(index)
    }

    pub fn validate_commit_guard(&self, guard: DocumentCommitGuard<'_>) -> Result<&DocumentTab, CommitError> {
        Ok(&self.tabs[self.commit_index(guard)?])
    }

    pub fn validate_commit_guard_mut(&mut self, guard: DocumentCommitGuard<'_>) -> Result<&mut DocumentTab, CommitError> {
        let index = self.commit_index(guard)?;
        Ok(&mut self.tabs[index])
    }

    /// Create a workspace initialized with one blank untitled tab (`Untitled-1`).
    pub fn new() -> Self {
        let mut ws = Self::empty();
        ws.new_tab();
        ws
    }

    /// Create an empty workspace with no open tabs.
    pub fn empty() -> Self {
        Self {
            state_version: 0,
            tabs: Vec::new(),
            active_tab_id: None,
            next_id: 1,
            untitled_counter: 1,
        }
    }

    /// Order commits under the workspace lock, not requests or snapshot reads.
    pub(crate) fn record_change(&mut self) {
        self.state_version = self.state_version.saturating_add(1);
    }

    fn activate_existing(&mut self, id: u64) {
        if self.active_tab_id != Some(id) {
            self.active_tab_id = Some(id);
            self.record_change();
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
        self.record_change();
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

    pub(super) fn find_tab_by_normalized_path(&self, path: &Path) -> Option<u64> {
        let key = normalized_path_key(path);
        self.tabs.iter().find_map(|tab| {
            tab.path.as_ref().filter(|p| normalized_path_key(p) == key).map(|_| tab.id)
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
            self.activate_existing(existing_id);
            return existing_id;
        }

        let id = self.alloc_id();
        let loaded_tab = DocumentTab::from_loaded(id, path, content, line_ending);
        self.activate_loaded(loaded_tab)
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
            self.activate_existing(existing_id);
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
        self.activate_loaded(loaded_tab)
    }

    /// The path and fingerprint belong to the opened handle, not a fresh path lookup.
    pub(super) fn open_verified_document(&mut self, loaded: LoadedFile) -> u64 {
        let mut tab = DocumentTab::from_normalized(
            self.alloc_id(), loaded.path, loaded.content, loaded.line_ending, Some(loaded.fingerprint),
        );
        if let Some((index, count)) = loaded.chunk {
            tab.read_only = true;
            tab.chunk_index = index;
            tab.chunk_count = count;
        }
        self.activate_loaded(tab)
    }

    fn activate_loaded(&mut self, loaded_tab: DocumentTab) -> u64 {
        let id = loaded_tab.id;
        if self.tabs.len() == 1 && self.tabs[0].is_pristine_untitled() {
            self.tabs[0] = loaded_tab;
        } else {
            self.tabs.push(loaded_tab);
        }

        self.active_tab_id = Some(id);
        self.record_change();
        id
    }

    fn restore_as_untitled_draft(
        &mut self,
        content: String,
        entry: &crate::core::recovery::RecoveryEntry,
    ) -> u64 {
        let target_id = if self.tabs.len() == 1 && self.tabs[0].is_pristine_untitled() {
            self.tabs[0].id
        } else {
            self.new_tab().id
        };

        if let Some(tab) = self.tab_mut(target_id) {
            if let Some(id) = &entry.recovery_id {
                tab.recovery_id.clone_from(id);
            }
            tab.content = content.into();
            tab.line_ending = entry.line_ending;
            tab.revision += 1;
        }
        self.active_tab_id = Some(target_id);
        self.record_change();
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
        let restore_baseline = |tab: &mut DocumentTab| {
            if let Some(id) = &entry.recovery_id {
                tab.recovery_id.clone_from(id);
            }
            if let Some(original) = entry.disk_fingerprint {
                tab.disk_baseline = DiskBaseline::Known(original);
            } else if tab.disk_fingerprint().is_some()
                && (tab.saved_content_hash != hash_content(&normalized_content)
                    || tab.saved_line_ending != entry.line_ending)
            {
                // Legacy snapshots cannot prove the differing disk copy is safe to replace.
                tab.disk_baseline = DiskBaseline::UnverifiedRecovery;
            }
        };

        if let Some(ref raw_path) = entry.path {
            let target_path = PathBuf::from(raw_path);
            if let Some(existing_id) = self.find_tab_by_path(&target_path) {
                let is_read_only = self
                    .tab(existing_id)
                    .map(|t| t.read_only)
                    .unwrap_or(false);
                if is_read_only {
                    let draft_id = self.restore_as_untitled_draft(normalized_content, entry);
                    return (draft_id, true);
                }
                if let Some(tab) = self.tab_mut(existing_id) {
                    restore_baseline(tab);
                    let changed =
                        tab.content != normalized_content.as_str() || tab.line_ending != entry.line_ending;
                    tab.content = normalized_content.into();
                    tab.line_ending = entry.line_ending;
                    if changed {
                        tab.revision += 1;
                    }
                }
                self.active_tab_id = Some(existing_id);
                self.record_change();
                return (existing_id, true);
            }

            let clean_path = normalize_path(&target_path);
            let id = self.alloc_id();
            // Skip special files and oversized drafts before opening them during startup.
            let loaded_from_disk = std::fs::metadata(&clean_path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= READONLY_FILE_THRESHOLD_BYTES)
                .and_then(|_| crate::core::storage::read_utf8_file(&clean_path).ok())
                .filter(|loaded| loaded.chunk.is_none());

            let mut restored_tab = match loaded_from_disk {
                Some(loaded) => DocumentTab::from_normalized(
                    id,
                    loaded.path,
                    loaded.content,
                    loaded.line_ending,
                    Some(loaded.fingerprint),
                ),
                None => {
                    DocumentTab {
                        id,
                        recovery_id: new_recovery_id(),
                        path: Some(clean_path.clone()),
                        title: extract_title(&clean_path),
                        content: String::new().into(),
                        saved_content_hash: hash_content(""),
                        line_ending: LineEnding::Lf,
                        saved_line_ending: LineEnding::Lf,
                        disk_baseline: DiskBaseline::UnverifiedRecovery,
                        dismissed_external_fingerprint: None,
                        disk_deleted_dismissed: false,
                        read_only: false,
                        file_size_bytes: normalized_content.len() as u64,
                        chunk_index: 0,
                        chunk_count: 1,
                        revision: 0,
                    }
                }
            };
            restore_baseline(&mut restored_tab);
            restored_tab.content = normalized_content.into();
            restored_tab.line_ending = entry.line_ending;
            restored_tab.revision += 1;

            return (self.activate_loaded(restored_tab), true);
        }

        let target_id = self.restore_as_untitled_draft(normalized_content, entry);
        (target_id, true)
    }

    /// `to_index` is the final position, not a gap in the original order.
    pub fn reorder_tab(&mut self, tab_id: u64, to_index: usize) -> Result<bool, String> {
        let from = self
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        let to = to_index.min(self.tabs.len() - 1);
        if from == to {
            return Ok(false);
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.record_change();
        Ok(true)
    }

    pub fn set_active_tab(&mut self, tab_id: u64) -> Result<(), String> {
        if self.tabs.iter().any(|t| t.id == tab_id) {
            self.activate_existing(tab_id);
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
        let tab = self.validate_commit_guard_mut(DocumentCommitGuard::writable(tab_id))?;
        let changed = tab.set_content(content);
        let dirty = tab.is_dirty();
        if changed {
            self.record_change();
        }
        Ok(dirty)
    }

    pub fn set_tab_line_ending(
        &mut self,
        tab_id: u64,
        line_ending: LineEnding,
    ) -> Result<WorkspaceSnapshot, String> {
        let tab = self.validate_commit_guard_mut(DocumentCommitGuard::writable(tab_id))?;
        if tab.line_ending != line_ending {
            tab.line_ending = line_ending;
            tab.revision += 1;
            self.record_change();
        }
        Ok(self.snapshot())
    }

    pub fn set_tab_chunk(
        &mut self,
        tab_id: u64,
        baseline: Option<DiskFingerprint>,
        loaded: LoadedFile,
    ) -> Result<WorkspaceSnapshot, String> {
        let tab = self
            .validate_commit_guard_mut(DocumentCommitGuard::chunk(tab_id, Some(&loaded.path)))
            .map_err(|err| match err {
                CommitError::NoPath | CommitError::PathChanged => STALE_CHUNK.to_owned(),
                other => other.into(),
            })?;
        if tab.disk_fingerprint() != baseline || baseline != Some(loaded.fingerprint) {
            return Err(STALE_CHUNK.into());
        }
        let (chunk_index, chunk_count) = loaded.chunk.ok_or("Expected a read-only chunk")?;
        let file_size_bytes = loaded.fingerprint.len;
        let line_ending = loaded.line_ending;
        let changed = tab.content != loaded.content.as_str()
            || line_ending != tab.line_ending
            || chunk_index != tab.chunk_index
            || chunk_count != tab.chunk_count
            || file_size_bytes != tab.file_size_bytes;
        tab.content = loaded.content.into();
        tab.saved_content_hash = tab.content.hash;
        tab.line_ending = line_ending;
        tab.saved_line_ending = line_ending;
        tab.file_size_bytes = file_size_bytes;
        tab.chunk_index = chunk_index;
        tab.chunk_count = chunk_count.max(1);
        if changed {
            tab.revision += 1;
            self.record_change();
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
        self.record_change();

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
            let fingerprint = read_disk_fingerprint(path);
            let status = match fingerprint {
                None if !tab.disk_deleted_dismissed => "deleted",
                Some(current) if tab.disk_deleted_dismissed
                    || (tab.disk_fingerprint() != Some(current)
                        && fingerprint != tab.dismissed_external_fingerprint) => "modified",
                _ => continue,
            };
            changes.push(ExternalChange {
                fingerprint,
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
        expected_revision: u64,
        loaded: LoadedFile,
    ) -> Result<WorkspaceSnapshot, String> {
        let guard = DocumentCommitGuard::reload(tab_id, expected_revision, &loaded.path);
        let tab = self.validate_commit_guard_mut(guard)?;
        let (index, count) = loaded.chunk.unwrap_or((0, 1));
        let changed = tab.content != loaded.content.as_str() || loaded.line_ending != tab.line_ending
            || loaded.chunk.is_some() != tab.read_only || index != tab.chunk_index
            || count != tab.chunk_count || loaded.fingerprint.len != tab.file_size_bytes;
        tab.content = loaded.content.into();
        tab.saved_content_hash = tab.content.hash;
        tab.line_ending = loaded.line_ending;
        tab.saved_line_ending = loaded.line_ending;
        tab.read_only = loaded.chunk.is_some();
        tab.chunk_index = index;
        tab.chunk_count = count;
        tab.disk_baseline = DiskBaseline::Known(loaded.fingerprint);
        tab.dismissed_external_fingerprint = None;
        tab.file_size_bytes = loaded.fingerprint.len;
        tab.disk_deleted_dismissed = false;
        if changed {
            tab.revision += 1;
        }
        self.record_change();
        Ok(self.snapshot())
    }

    pub fn dismiss_external_change(&mut self, tab_id: u64, fp: Option<DiskFingerprint>) {
        if let Some(tab) = self.tab_mut(tab_id) {
            tab.dismissed_external_fingerprint = fp;
            tab.disk_deleted_dismissed = fp.is_none();
            self.record_change();
        }
    }

    pub fn snapshot(&self) -> WorkspaceSnapshot {
        let tabs = self.tabs.iter().map(DocumentTab::to_summary).collect();
        let active_tab = self.active_tab().map(DocumentTab::to_detail);
        WorkspaceSnapshot {
            state_version: self.state_version,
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
    fn commit_guard_rejects_each_stale_precondition_before_mutation() {
        let mut ws = WorkspaceState::empty();
        let id = ws.new_tab().id;
        let path = Path::new("document.md");
        ws.tab_mut(id).unwrap().path = Some(path.into());
        let guard = DocumentCommitGuard {
            require_active: true,
            access: CommitAccess::Writable,
            ..DocumentCommitGuard::reload(id, 0, path)
        };
        assert_eq!(ws.validate_commit_guard(guard).unwrap().id, id);
        ws.validate_commit_guard_mut(guard).unwrap().set_content("draft".into());
        assert_eq!(
            ws.validate_commit_guard(guard).err(),
            Some(CommitError::RevisionChanged { expected: 0, actual: 1 })
        );
        let current = DocumentCommitGuard { expected_revision: Some(1), ..guard };
        let moved = DocumentCommitGuard { expected_path: Some(Path::new("other.md")), ..current };
        assert_eq!(ws.validate_commit_guard_mut(moved).err(), Some(CommitError::PathChanged));
        ws.tab_mut(id).unwrap().read_only = true;
        assert_eq!(ws.validate_commit_guard_mut(current).err(), Some(CommitError::ReadOnly));
        ws.tab_mut(id).unwrap().read_only = false;
        ws.new_tab();
        assert_eq!(ws.validate_commit_guard(current).err(), Some(CommitError::Inactive));
        assert_eq!(ws.tab(id).unwrap().content, "draft");
    }

    fn three_tabs() -> (WorkspaceState, [u64; 3]) {
        let mut ws = WorkspaceState::empty();
        let ids = [ws.new_tab().id, ws.new_tab().id, ws.new_tab().id];
        (ws, ids)
    }

    fn tab_ids(ws: &WorkspaceState) -> Vec<u64> {
        ws.tabs.iter().map(|tab| tab.id).collect()
    }

    #[test]
    fn reorder_tab_moves_left() {
        let (mut ws, [a, b, c]) = three_tabs();
        assert_eq!(ws.reorder_tab(c, 0), Ok(true));
        assert_eq!(tab_ids(&ws), [c, a, b]);
    }

    #[test]
    fn reorder_tab_moves_right_to_final_index() {
        let (mut ws, [a, b, c]) = three_tabs();
        assert_eq!(ws.reorder_tab(a, 1), Ok(true));
        assert_eq!(tab_ids(&ws), [b, a, c]);
    }

    #[test]
    fn reorder_tab_same_position_is_noop() {
        let (mut ws, ids) = three_tabs();
        assert_eq!(ws.reorder_tab(ids[1], 1), Ok(false));
        assert_eq!(tab_ids(&ws), ids);
    }

    #[test]
    fn reorder_tab_clamps_to_last_index() {
        let (mut ws, [a, b, c]) = three_tabs();
        assert_eq!(ws.reorder_tab(b, usize::MAX), Ok(true));
        assert_eq!(tab_ids(&ws), [a, c, b]);
        assert_eq!(ws.reorder_tab(b, 3), Ok(false));
    }

    #[test]
    fn reorder_tab_rejects_missing_id() {
        let (mut ws, ids) = three_tabs();
        assert!(ws.reorder_tab(ws.next_id, 0).is_err());
        assert_eq!(tab_ids(&ws), ids);
        assert!(WorkspaceState::empty().reorder_tab(1, 0).is_err());
    }

    #[test]
    fn reorder_tab_preserves_active_id() -> Result<(), String> {
        let (mut ws, [a, _, c]) = three_tabs();
        ws.reorder_tab(a, 2)?;
        assert_eq!(ws.active_tab_id, Some(c));
        ws.reorder_tab(c, 0)?;
        assert_eq!(ws.active_tab_id, Some(c));
        Ok(())
    }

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
    fn update_tab_content_tracks_revisions_and_dirty_without_undo_snapshots() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("history.md"),
            "v0".to_string(),
            LineEnding::Lf,
        );

        let t = ws.tab(id).unwrap();
        assert_eq!(t.revision, 0);
        assert!(!t.is_dirty());

        // Edit 1
        ws.update_tab_content(id, "v1".to_string()).unwrap();
        let t = ws.tab(id).unwrap();
        assert_eq!(t.revision, 1);
        assert!(t.is_dirty());

        // No-op edit does not advance revision
        ws.update_tab_content(id, "v1".to_string()).unwrap();
        assert_eq!(ws.tab(id).unwrap().revision, 1);

        // Edit 2 with CRLF normalizes to LF
        ws.update_tab_content(id, "v2\r\nline".to_string()).unwrap();
        let t = ws.tab(id).unwrap();
        assert_eq!(t.content, "v2\nline");
        assert_eq!(t.revision, 2);
        assert!(t.is_dirty());

        // Revert to saved content clears dirty automatically
        ws.update_tab_content(id, "v0".to_string()).unwrap();
        let t = ws.tab(id).unwrap();
        assert_eq!(t.revision, 3);
        assert!(!t.is_dirty());

        // Large-file threshold is detected without holding duplicate history buffers
        let big = "a".repeat(LARGE_FILE_THRESHOLD_BYTES as usize + 16);
        ws.update_tab_content(id, big.clone()).unwrap();
        let t = ws.tab(id).unwrap();
        assert!(t.is_large_file());
        assert!(t.is_dirty());
        assert_eq!(t.content.len(), big.len());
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
    fn dto_serialization_exposes_revision_without_undo_redo_flags() {
        let mut ws = WorkspaceState::new();
        let id = ws.tabs[0].id;
        ws.update_tab_content(id, "hello".to_string()).unwrap();

        let snap = ws.snapshot();
        let json = serde_json::to_value(&snap).unwrap();
        assert_eq!(json["tabs"][0]["revision"], 1);
        assert!(json["tabs"][0].get("canUndo").is_none());
        assert!(json["tabs"][0].get("canRedo").is_none());
        assert_eq!(json["activeTab"]["revision"], 1);
        assert!(json["activeTab"].get("canUndo").is_none());
        assert!(json["activeTab"].get("canRedo").is_none());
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
        assert!(ws.tab(del_id).unwrap().has_external_conflict());

        // Local edit marks dirty; reload replaces content and clears dirty.
        ws.update_tab_content(mod_id, "local draft".to_string()).unwrap();
        assert!(ws.tab(mod_id).unwrap().is_dirty());
        let new_fp = read_disk_fingerprint(&mod_path);
        let expected_size = new_fp.map(|f| f.len).unwrap();
        let mut loaded = crate::core::storage::read_utf8_file(&mod_path).unwrap();
        loaded.line_ending = LineEnding::Crlf;
        let snap = ws.reload_tab_from_disk(mod_id, 1, loaded).unwrap();
        let reloaded = snap.tabs.iter().find(|t| t.id == mod_id).unwrap();
        assert!(!reloaded.dirty);
        assert_eq!(reloaded.line_ending, LineEnding::Crlf);
        assert_eq!(ws.tab(mod_id).unwrap().content, "v2 external longer");
        assert_eq!(ws.tab(mod_id).unwrap().file_size_bytes, expected_size);

        // Dismiss clears external change until modified again.
        ws.dismiss_external_change(del_id, None);
        assert!(ws.tab(del_id).unwrap().disk_deleted_dismissed);
        assert!(ws.tab(del_id).unwrap().disk_fingerprint().is_some());
        let remaining = ws.check_external_changes();
        assert!(remaining.is_empty());
        assert!(ws.tab(del_id).unwrap().has_external_conflict());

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
    fn document_tab_has_no_redundant_snapshot_memory_on_large_edits() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("big-edit.md"),
            "initial".to_string(),
            LineEnding::Lf,
        );

        let chunk = "a".repeat(256 * 1024);
        ws.update_tab_content(id, chunk.clone()).unwrap();
        let tab = ws.tab(id).unwrap();
        assert_eq!(tab.content.len(), chunk.len());
        assert_eq!(tab.revision, 1);
        assert!(tab.is_dirty());

        // Replacing with shorter content drops previous allocation; no undo stack retained.
        ws.update_tab_content(id, "short".to_string()).unwrap();
        let tab_after = ws.tab(id).unwrap();
        assert_eq!(tab_after.content, "short");
        assert_eq!(tab_after.revision, 2);
        assert!(tab_after.is_dirty());
        // DocumentTab holds no VecDeque<String> history buffers.
        assert!(std::mem::size_of::<DocumentTab>() < 384);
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
