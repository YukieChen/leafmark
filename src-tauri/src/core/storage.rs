pub use crate::core::model::{read_disk_fingerprint, DiskFingerprint};
use crate::core::model::{
    canonical_path_key, fingerprint_from_metadata, normalize_path, strip_windows_verbatim_prefix, LineEnding,
    WorkspaceState, READONLY_CHUNK_BYTES,
    READONLY_FILE_THRESHOLD_BYTES, READ_ONLY_ERROR_MSG,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct FileChunk {
    pub content: String,
    pub line_ending: LineEnding,
    pub file_size_bytes: u64,
    pub chunk_index: u64,
    pub chunk_count: u64,
}

#[derive(Debug, Clone)]
pub struct LoadedFile {
    pub path: PathBuf,
    pub content: String,
    pub line_ending: LineEnding,
    pub fingerprint: DiskFingerprint,
    /// (index, count) only for the read-only viewer.
    pub chunk: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTabEntry {
    pub tab_id: u64,
    pub title: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UntitledTabEntry {
    pub tab_id: u64,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedSaveEntry {
    pub tab_id: u64,
    pub title: String,
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAllSummary {
    pub saved: Vec<SavedTabEntry>,
    pub needs_save_as: Vec<UntitledTabEntry>,
    pub failed: Vec<FailedSaveEntry>,
}

/// Detect the dominant/first line ending in a UTF-8 string.
pub fn detect_line_ending(raw: &str) -> LineEnding {
    let bytes = raw.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            if idx > 0 && bytes[idx - 1] == b'\r' {
                return LineEnding::Crlf;
            }
            return LineEnding::Lf;
        }
    }
    LineEnding::Lf
}

/// Strip optional UTF-8 BOM, detect original line ending, and normalize to `\n`.
pub fn normalize_line_endings(raw: &str) -> (String, LineEnding) {
    let without_bom = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let line_ending = detect_line_ending(without_bom);
    let normalized = without_bom.replace("\r\n", "\n").replace('\r', "\n");
    (normalized, line_ending)
}

/// Convert editor content (`\n`) to the target line ending before writing to disk.
pub fn apply_line_ending(content: &str, line_ending: LineEnding) -> String {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    match line_ending {
        LineEnding::Lf => normalized,
        LineEnding::Crlf => normalized.replace('\n', "\r\n"),
    }
}

/// Read normalized UTF-8, returning only the first chunk above the viewer threshold.
pub fn read_utf8_file(path: &Path) -> Result<LoadedFile, String> {
    read_snapshot(normalize_path(path), None)
}

pub fn read_snapshot(path: PathBuf, chunk_index: Option<u64>) -> Result<LoadedFile, String> {
    let file = fs::File::open(&path)
        .map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    read_opened_snapshot(path, file, meta, chunk_index)
}

fn read_opened_snapshot(
    path: PathBuf,
    mut file: fs::File,
    meta: fs::Metadata,
    chunk_index: Option<u64>,
) -> Result<LoadedFile, String> {
    let (content, line_ending, chunk) = if chunk_index.is_some() || meta.len() > READONLY_FILE_THRESHOLD_BYTES {
        let part = read_opened_chunk(
            &mut file, &path, meta.len(), chunk_index.unwrap_or(0), READONLY_CHUNK_BYTES,
        )?;
        (part.content, part.line_ending, Some((part.chunk_index, part.chunk_count)))
    } else {
        let mut raw = String::new();
        file.read_to_string(&mut raw)
            .map_err(|e| format!("Failed to read '{}' as UTF-8: {e}", path.display()))?;
        let (content, ending) = normalize_line_endings(&raw);
        (content, ending, None)
    };
    let after = file.metadata().map_err(|e| e.to_string())?;
    if meta.len() != after.len() || meta.modified().ok() != after.modified().ok() {
        return Err(format!("File changed while reading '{}'", path.display()));
    }
    Ok(LoadedFile {
        path,
        content,
        line_ending,
        fingerprint: fingerprint_from_metadata(&meta),
        chunk,
    })
}

fn create_unique_temp_file(parent: &Path, options: &OpenOptions) -> Result<(PathBuf, fs::File), String> {
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".leafmark-tmp-{pid}-{seq}"));
        match options.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "Failed to create temporary file in '{}': {e}",
                    parent.display()
                ));
            }
        }
    }
    Err(format!(
        "Failed to allocate unique temporary file in '{}'",
        parent.display()
    ))
}

fn rename_atomic(
    tmp_path: &Path,
    target_path: &Path,
    checked: Option<&crate::core::model::DocumentTab>,
) -> Result<(), String> {
    let mut retries = if cfg!(windows) { 3 } else { 0 };
    loop {
        // Revalidate after sync and before each rename. This narrows the TOCTOU
        // window; filesystems don't provide a portable atomic compare-and-swap rename.
        if checked.is_some_and(|tab| tab.has_external_conflict()) {
            return Err("EXTERNAL_CONFLICT: File was modified or deleted externally".into());
        }
        match fs::rename(tmp_path, target_path) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    let _ = fs::File::open(parent_dir(target_path)).and_then(|dir| dir.sync_all());
                }
                return Ok(());
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && retries > 0 => {
                retries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(e) => return Err(format!("Failed to atomically replace '{}': {e}", target_path.display())),
        }
    }
}

/// Atomically write UTF-8 content with the specified line ending.
/// Writes to a unique temp file in the same directory, flushes + `sync_all()`,
/// closes the handle, and atomically replaces the target file.
/// On any error, cleans up the temp file and leaves the original file untouched.
pub fn atomic_write_utf8(
    path: &Path,
    content: &str,
    line_ending: LineEnding,
) -> Result<(), String> {
    let tmp_path = prepare_utf8(path, content, line_ending)?;
    publish_replace(&tmp_path, path, None)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    Checked,
    Overwrite,
    RecreateDeleted,
}

fn prepare_utf8(
    path: &Path,
    content: &str,
    line_ending: LineEnding,
) -> Result<PathBuf, String> {
    prepare_bytes(path, apply_line_ending(content, line_ending).as_bytes())
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn prepare_bytes(path: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    let permissions = match fs::metadata(path) {
        Ok(meta) => {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
            Some(meta.permissions())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("Failed to stat '{}': {err}", path.display())),
    };
    let (tmp_path, mut tmp_file) = create_unique_temp_file(parent_dir(path), &options)?;

    let write_res = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        if let Some(permissions) = permissions {
            tmp_file.set_permissions(permissions)?;
        }
        tmp_file.write_all(bytes)?;
        tmp_file.flush()?;
        tmp_file.sync_all()?;
        Ok(())
    })();

    // Ensure the file handle is closed before renaming (required on Windows).
    drop(tmp_file);

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to write temporary file for '{}': {e}",
            path.display()
        ));
    }

    Ok(tmp_path)
}

fn publish_document(
    tmp_path: &Path,
    path: &Path,
    tab: &crate::core::model::DocumentTab,
    mode: SaveMode,
) -> Result<(), String> {
    if mode == SaveMode::RecreateDeleted {
        // Publish complete bytes only if the name is still vacant at commit time.
        let published = fs::hard_link(tmp_path, path);
        if let Err(error) = fs::remove_file(tmp_path) {
            eprintln!("Failed to remove '{}': {error}", tmp_path.display());
        }
        return published.map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists || path.symlink_metadata().is_ok() {
                "EXTERNAL_CONFLICT: File already exists".to_string()
            } else {
                format!("Failed to recreate '{}': {e}", path.display())
            }
        });
    }

    publish_replace(tmp_path, path, (mode == SaveMode::Checked).then_some(tab))
}

fn publish_replace(
    tmp_path: &Path,
    path: &Path,
    checked: Option<&crate::core::model::DocumentTab>,
) -> Result<(), String> {
    let result = rename_atomic(tmp_path, path, checked);
    if result.is_err() {
        if let Err(error) = fs::remove_file(tmp_path) {
            eprintln!("Failed to remove '{}': {error}", tmp_path.display());
        }
    }
    result
}

/// Atomically write raw bytes to `path`, creating parent directories if needed.
/// Writes to a unique temp file in the same directory, flushes + `sync_all()`,
/// closes the handle, and atomically replaces the target file.
pub(crate) fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create directory '{}': {e}", parent.display()))?;

    let tmp_path = prepare_bytes(path, bytes)?;
    publish_replace(&tmp_path, path, None)
}

/// Read a single chunk from a file without loading the entire file into memory.
/// Adjusts chunk boundaries across UTF-8 continuation bytes so neighboring chunks
/// do not split multi-byte characters into replacement characters (`\u{FFFD}`).
pub fn read_file_chunk(
    path: &Path,
    chunk_index: u64,
    chunk_bytes: u64,
) -> Result<FileChunk, String> {
    let clean_path = normalize_path(path);
    let mut file = fs::File::open(&clean_path)
        .map_err(|e| format!("Failed to open '{}': {e}", clean_path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("Failed to stat '{}': {e}", clean_path.display()))?;
    read_opened_chunk(&mut file, &clean_path, meta.len(), chunk_index, chunk_bytes)
}

fn read_opened_chunk(
    file: &mut fs::File,
    clean_path: &Path,
    file_size_bytes: u64,
    chunk_index: u64,
    chunk_bytes: u64,
) -> Result<FileChunk, String> {
    let effective_chunk_bytes = chunk_bytes.max(1);
    let chunk_count = file_size_bytes.max(1).div_ceil(effective_chunk_bytes);
    let clamped_index = chunk_index.min(chunk_count - 1);

    if file_size_bytes == 0 {
        return Ok(FileChunk {
            content: String::new(),
            line_ending: LineEnding::Lf,
            file_size_bytes: 0,
            chunk_index: 0,
            chunk_count: 1,
        });
    }

    let raw_start = clamped_index * effective_chunk_bytes;
    let raw_end = raw_start
        .saturating_add(effective_chunk_bytes)
        .min(file_size_bytes);
    let read_start = if raw_start > 0 { raw_start - 1 } else { 0 };
    let read_end = if raw_end < file_size_bytes {
        raw_end.saturating_add(3).min(file_size_bytes)
    } else {
        raw_end
    };
    let read_len = (read_end - read_start) as usize;

    file.seek(SeekFrom::Start(read_start))
        .map_err(|e| format!("Failed to seek '{}': {e}", clean_path.display()))?;

    let mut buf = vec![0u8; read_len];
    file.read_exact(&mut buf)
        .map_err(|e| format!("Failed to read chunk from '{}': {e}", clean_path.display()))?;

    let rel_start = (raw_start - read_start) as usize;
    let mut start_off = rel_start;
    if raw_start > 0 {
        while start_off < buf.len() && start_off < rel_start + 3 && (buf[start_off] & 0xC0) == 0x80
        {
            start_off += 1;
        }
        // If a CRLF sequence was split right at raw_start, its `\r` belongs to the previous chunk.
        if start_off == rel_start && buf[0] == b'\r' && buf.get(start_off) == Some(&b'\n') {
            start_off += 1;
        }
    }

    let rel_end = (raw_end - read_start) as usize;
    let mut end_off = rel_end.min(buf.len());
    if raw_end < file_size_bytes {
        let max_end = rel_end.saturating_add(3).min(buf.len());
        while end_off < max_end && (buf[end_off] & 0xC0) == 0x80 {
            end_off += 1;
        }
        // Keep a CRLF sequence together in the chunk that owns `\r`.
        if end_off == rel_end
            && end_off > start_off
            && buf[end_off - 1] == b'\r'
            && buf.get(end_off) == Some(&b'\n')
        {
            end_off += 1;
        }
    }

    let slice = if start_off <= end_off {
        &buf[start_off..end_off]
    } else {
        &[]
    };

    let raw_text = String::from_utf8_lossy(slice);
    let (content, line_ending) = if clamped_index == 0 {
        normalize_line_endings(&raw_text)
    } else {
        let le = detect_line_ending(&raw_text);
        let normalized = raw_text.replace("\r\n", "\n").replace('\r', "\n");
        (normalized, le)
    };

    Ok(FileChunk {
        content,
        line_ending,
        file_size_bytes,
        chunk_index: clamped_index,
        chunk_count,
    })
}

/// Open a file into the workspace, deduplicating by normalized path before reading disk.
/// Files strictly larger than `READONLY_FILE_THRESHOLD_BYTES` (20 MiB) open directly
/// in read-only chunked viewer mode without reading the entire file into memory.
pub fn open_file_into_workspace(ws: &mut WorkspaceState, path: &Path) -> Result<u64, String> {
    if let Some(existing_id) = ws.find_tab_by_path(path) {
        ws.set_active_tab(existing_id)?;
        return Ok(existing_id);
    }

    Ok(ws.open_verified_document(read_utf8_file(path)?))
}

pub(crate) fn open_opened_file_into_workspace(
    workspace: &mut WorkspaceState,
    canonical_path: PathBuf,
    file: fs::File,
    meta: fs::Metadata,
) -> Result<u64, String> {
    let path = strip_windows_verbatim_prefix(canonical_path);
    if let Some(id) = workspace.find_tab_by_normalized_path(&path) {
        workspace.set_active_tab(id)?;
        return Ok(id);
    }
    Ok(workspace.open_verified_document(read_opened_snapshot(path, file, meta, None)?))
}

/// Save an existing tab that already has a file path.
pub fn save_tab(ws: &mut WorkspaceState, tab_id: u64) -> Result<PathBuf, String> {
    save_tab_with_mode(ws, tab_id, SaveMode::Checked)
}

pub fn save_tab_with_mode(
    ws: &mut WorkspaceState,
    tab_id: u64,
    mode: SaveMode,
) -> Result<PathBuf, String> {
    let tab = ws
        .tab_mut(tab_id)
        .ok_or_else(|| format!("Tab {tab_id} not found"))?;
    if tab.read_only {
        return Err(READ_ONLY_ERROR_MSG.to_string());
    }
    let path = tab
        .path
        .clone()
        .ok_or_else(|| format!("Tab '{}' has no file path yet; use Save As", tab.title))?;
    save_document(tab, &path, mode)?;
    ws.record_change();
    Ok(path)
}

fn save_document(
    tab: &mut crate::core::model::DocumentTab,
    path: &Path,
    mode: SaveMode,
) -> Result<(), String> {
    let tmp_path = prepare_utf8(path, &tab.content, tab.line_ending)?;
    publish_document(&tmp_path, path, tab, mode)?;
    tab.mark_saved(None);
    Ok(())
}

/// Save a tab to a specified path (`Save As`).
pub fn save_tab_as(
    ws: &mut WorkspaceState,
    tab_id: u64,
    target_path: PathBuf,
) -> Result<PathBuf, String> {
    let clean_path = normalize_path(&target_path);

    if let Some(conflict_id) = ws.check_path_conflict(tab_id, &clean_path) {
        return Err(format!(
            "Path '{}' is already open in tab #{conflict_id}",
            clean_path.display()
        ));
    }

    let tab = ws.tab_mut(tab_id).ok_or_else(|| format!("Tab {tab_id} not found"))?;
    if tab.read_only {
        return Err(READ_ONLY_ERROR_MSG.to_string());
    }
    if tab.path.as_deref().is_some_and(|p| canonical_path_key(p) == canonical_path_key(&clean_path)) {
        return save_tab(ws, tab_id);
    }
    atomic_write_utf8(&clean_path, &tab.content, tab.line_ending)?;
    tab.mark_saved(Some(clean_path.clone()));
    ws.record_change();

    Ok(clean_path)
}

/// Save all dirty tabs in the workspace.
/// - Dirty tabs with a path are atomically saved and reported in `saved` or `failed`.
/// - Dirty untitled tabs (without a path) are explicitly reported in `needs_save_as`.
/// - Read-only chunked tabs are safely skipped.
pub fn save_all_tabs(ws: &mut WorkspaceState) -> SaveAllSummary {
    let mut summary = SaveAllSummary::default();

    for tab in ws
        .tabs
        .iter_mut()
        .filter(|tab| tab.is_dirty() && !tab.read_only)
    {
        let tab_id = tab.id;
        let title = tab.title.clone();
        match tab.path.clone() {
            None => {
                summary
                    .needs_save_as
                    .push(UntitledTabEntry { tab_id, title });
            }
            Some(path) => match save_document(tab, &path, SaveMode::Checked) {
                Ok(()) => {
                    summary.saved.push(SavedTabEntry {
                        tab_id,
                        title,
                        path: path.to_string_lossy().into_owned(),
                    });
                }
                Err(error) => {
                    summary.failed.push(FailedSaveEntry {
                        tab_id,
                        title,
                        path: path.to_string_lossy().into_owned(),
                        error,
                    });
                }
            },
        }
    }

    if !summary.saved.is_empty() {
        ws.record_change();
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let path = std::env::temp_dir().join(format!("leafmark-test-{label}-{pid}-{seq}"));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn count_temp_files(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".leafmark-tmp-")
            })
            .count()
    }

    #[test]
    fn same_path_save_as_checks_external_edits() {
        let dir = TestDir::new("same-save");
        let path = dir.path.join("doc.md");
        fs::write(&path, "old").unwrap();
        let mut ws = WorkspaceState::new();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        ws.update_tab_content(id, "local".into()).unwrap();
        fs::write(&path, "external").unwrap();
        let err = save_tab_as(&mut ws, id, dir.path.join("./doc.md")).unwrap_err();
        assert!(err.starts_with("EXTERNAL_CONFLICT"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        assert!(ws.tab(id).unwrap().is_dirty());
        save_tab_as(&mut ws, id, dir.path.join("copy.md")).unwrap();
        assert_eq!(fs::read_to_string(dir.path.join("copy.md")).unwrap(), "local");
    }

    #[test]
    fn missing_metadata_after_write_requires_confirmation() {
        let dir = TestDir::new("unknown");
        let path = dir.path.join("doc.md");
        fs::write(&path, "old").unwrap();
        let mut ws = WorkspaceState::new();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        fs::remove_file(&path).unwrap();
        ws.tab_mut(id).unwrap().mark_saved(None);
        assert_eq!(ws.tab(id).unwrap().disk_baseline, crate::core::model::DiskBaseline::UnknownAfterWrite);
        fs::write(&path, "external").unwrap();
        assert!(save_tab(&mut ws, id).unwrap_err().starts_with("EXTERNAL_CONFLICT"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        assert_eq!(ws.check_external_changes()[0].status, "modified");
        save_tab_with_mode(&mut ws, id, SaveMode::Overwrite).unwrap();
        assert!(!ws.tab(id).unwrap().has_external_conflict());
    }

    #[cfg(unix)]
    #[test]
    fn atomic_writes_preserve_unix_modes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("mode");
        let path = dir.path.join("doc.md");
        fs::write(&path, "old").unwrap();
        for mode in [0o600, 0o751] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            atomic_write_utf8(&path, "text", LineEnding::Lf).unwrap();
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, mode);
            atomic_write_bytes(&path, b"bytes").unwrap();
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, mode);
        }
    }

    #[test]
    fn preserves_lf_and_crlf_line_endings_and_utf8_traditional_chinese() {
        let dir = TestDir::new("line-endings");
        let lf_path = dir.path.join("lf.md");
        let crlf_path = dir.path.join("crlf.md");

        // Write UTF-8 with BOM + CRLF + Traditional Chinese
        fs::write(&crlf_path, "\u{feff}# 標題\r\n第二行繁體中文\r\n").unwrap();
        fs::write(&lf_path, "# 標題\n第二行\n").unwrap();

        let mut ws = WorkspaceState::new();
        let crlf_id = open_file_into_workspace(&mut ws, &crlf_path).unwrap();
        let lf_id = open_file_into_workspace(&mut ws, &lf_path).unwrap();

        let crlf_tab = ws.tab(crlf_id).unwrap();
        assert_eq!(crlf_tab.line_ending, LineEnding::Crlf);
        assert_eq!(crlf_tab.content, "# 標題\n第二行繁體中文\n");
        assert!(!crlf_tab.is_dirty());

        let lf_tab = ws.tab(lf_id).unwrap();
        assert_eq!(lf_tab.line_ending, LineEnding::Lf);
        assert_eq!(lf_tab.content, "# 標題\n第二行\n");

        // Edit and save both
        ws.update_tab_content(crlf_id, "# 標題\n已更新內容\n第三行".to_string())
            .unwrap();
        ws.update_tab_content(lf_id, "# 標題\n已更新\n".to_string())
            .unwrap();

        save_tab(&mut ws, crlf_id).unwrap();
        save_tab(&mut ws, lf_id).unwrap();

        let crlf_disk = fs::read_to_string(&crlf_path).unwrap();
        assert_eq!(crlf_disk, "# 標題\r\n已更新內容\r\n第三行");
        assert!(!crlf_disk.contains("\r\r\n"));

        let lf_disk = fs::read_to_string(&lf_path).unwrap();
        assert_eq!(lf_disk, "# 標題\n已更新\n");
        assert!(!lf_disk.contains("\r\n"));

        assert_eq!(count_temp_files(&dir.path), 0);
        assert!(!ws.tab(crlf_id).unwrap().is_dirty());
        assert!(!ws.tab(lf_id).unwrap().is_dirty());
    }

    #[test]
    fn atomic_write_failure_preserves_existing_file_and_cleans_temp() {
        let dir = TestDir::new("atomic-fail");
        let existing_file = dir.path.join("important.md");
        fs::write(&existing_file, "original safe content\n").unwrap();

        // Attempt to write to a path that is an existing directory (triggers rename failure)
        let target_is_dir = dir.path.join("blocking_dir");
        fs::create_dir(&target_is_dir).unwrap();

        let err = atomic_write_utf8(&target_is_dir, "new content", LineEnding::Lf);
        assert!(err.is_err());

        // Temp file must have been cleaned up and sibling files untouched
        assert_eq!(count_temp_files(&dir.path), 0);
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "original safe content\n"
        );

        // Attempt to write into non-existent directory
        let missing_dir_target = dir.path.join("does-not-exist").join("doc.md");
        let err2 = atomic_write_utf8(&missing_dir_target, "abc", LineEnding::Lf);
        assert!(err2.is_err());
        assert_eq!(
            fs::read_to_string(&existing_file).unwrap(),
            "original safe content\n"
        );
    }

    #[test]
    fn save_all_handles_saved_untitled_and_failed_tabs() {
        let dir = TestDir::new("save-all");
        let ok_file = dir.path.join("ok.md");
        fs::write(&ok_file, "old").unwrap();

        let missing_dir_file = dir.path.join("vanished").join("fail.md");

        let mut ws = WorkspaceState::new();
        let untitled_id = ws.tabs[0].id;
        ws.update_tab_content(untitled_id, "unsaved draft".to_string())
            .unwrap();

        let ok_id = open_file_into_workspace(&mut ws, &ok_file).unwrap();
        ws.update_tab_content(ok_id, "new saved text".to_string())
            .unwrap();

        // Add a tab whose parent directory does not exist so save will fail
        let fail_id = ws.open_loaded_document(
            missing_dir_file.clone(),
            "initial".to_string(),
            LineEnding::Lf,
        );
        ws.update_tab_content(fail_id, "changed".to_string())
            .unwrap();

        let report = save_all_tabs(&mut ws);

        assert_eq!(report.saved.len(), 1);
        assert_eq!(report.saved[0].tab_id, ok_id);
        assert_eq!(fs::read_to_string(&ok_file).unwrap(), "new saved text");
        assert!(!ws.tab(ok_id).unwrap().is_dirty());

        assert_eq!(report.needs_save_as.len(), 1);
        assert_eq!(report.needs_save_as[0].tab_id, untitled_id);
        assert!(ws.tab(untitled_id).unwrap().is_dirty());

        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].tab_id, fail_id);
        assert!(ws.tab(fail_id).unwrap().is_dirty());
    }

    #[test]
    fn checked_save_detects_change_during_preparation() {
        let dir = TestDir::new("publish");
        let path = dir.path.join("note.md");
        fs::write(&path, "old").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        ws.update_tab_content(id, "draft".into()).unwrap();
        let tab = ws.tab(id).unwrap();
        let tmp = prepare_utf8(&path, &tab.content, tab.line_ending).unwrap();
        fs::write(&path, "external edit").unwrap();

        let err = publish_document(&tmp, &path, tab, SaveMode::Checked).unwrap_err();
        assert!(err.starts_with("EXTERNAL_CONFLICT:"));
        assert_eq!(fs::read_to_string(path).unwrap(), "external edit");
        assert!(!tmp.exists());
        assert!(tab.is_dirty());
    }

    #[test]
    fn recreate_deleted_only_publishes_to_a_vacant_name() {
        let dir = TestDir::new("recreate");
        let path = dir.path.join("note.md");
        fs::write(&path, "old\r\n").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        ws.update_tab_content(id, "draft\n".into()).unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, "other").unwrap();

        let err = save_tab_with_mode(&mut ws, id, SaveMode::RecreateDeleted).unwrap_err();
        assert!(err.starts_with("EXTERNAL_CONFLICT:"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "other");
        assert!(ws.tab(id).unwrap().is_dirty());

        fs::remove_file(&path).unwrap();
        save_tab_with_mode(&mut ws, id, SaveMode::RecreateDeleted).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "draft\r\n");
        assert!(!ws.tab(id).unwrap().is_dirty());
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 1);
    }

    #[test]
    fn reload_content_and_metadata_share_one_snapshot() {
        let dir = TestDir::new("reload-handle");
        let path = dir.path.join("note.md");
        fs::write(&path, "old\r\n").unwrap();
        let file = fs::File::open(&path).unwrap();
        let chunk_file = fs::File::open(&path).unwrap();
        let original = read_disk_fingerprint(&path).unwrap();
        fs::rename(&path, dir.path.join("old.md")).unwrap();
        fs::write(&path, "replacement").unwrap();
        for (handle, chunk) in [(file, None), (chunk_file, Some(0))] {
            let meta = handle.metadata().unwrap();
            let loaded = read_opened_snapshot(path.clone(), handle, meta, chunk).unwrap();
            assert_eq!(loaded.content, "old\n");
            assert_eq!(loaded.line_ending, LineEnding::Crlf);
            assert_eq!(loaded.fingerprint, original);
            assert_eq!(loaded.chunk.is_some(), chunk.is_some());
        }
        let handle = fs::File::open(&path).unwrap();
        let meta = handle.metadata().unwrap();
        fs::write(&path, "changed during read").unwrap();
        assert!(read_opened_snapshot(path, handle, meta, None).is_err());
    }

    #[test]
    fn chunk_navigation_rejects_changed_file_during_read() {
        let dir = TestDir::new("chunk-version");
        let path = dir.path.join("viewer.txt");
        let mut writer = fs::File::create(&path).unwrap();
        writer.seek(SeekFrom::Start(READONLY_FILE_THRESHOLD_BYTES)).unwrap();
        writer.write_all(b"old").unwrap();
        drop(writer);
        let mut ws = WorkspaceState::empty();
        let file = fs::File::open(&path).unwrap();
        let meta = file.metadata().unwrap();
        let id = open_opened_file_into_workspace(&mut ws, path.clone(), file, meta).unwrap();
        let baseline = ws.tab(id).unwrap().disk_fingerprint();
        let last = READONLY_FILE_THRESHOLD_BYTES / READONLY_CHUNK_BYTES;
        let page = read_snapshot(path.clone(), Some(last)).unwrap();
        ws.set_tab_chunk(id, baseline, page).unwrap();
        assert_eq!(ws.tab(id).unwrap().content, "old");

        let handle = fs::File::open(&path).unwrap();
        let before = handle.metadata().unwrap();
        OpenOptions::new().append(true).open(&path).unwrap().write_all(b"!").unwrap();
        let err = read_opened_snapshot(path.clone(), handle, before, Some(1)).unwrap_err();
        assert!(err.contains("changed while reading"));

        atomic_write_utf8(&path, "replacement", LineEnding::Lf).unwrap();
        let loaded = read_snapshot(path, Some(1)).unwrap();
        let err = ws.set_tab_chunk(id, baseline, loaded).unwrap_err();
        assert!(err.contains("reload"));
        let tab = ws.tab(id).unwrap();
        assert_eq!(tab.content, "old");
        assert_eq!(tab.chunk_index, last);
        assert_eq!(tab.revision, 1);
        assert_eq!(tab.disk_fingerprint(), baseline);
    }

    #[test]
    fn reload_rejects_changed_document_revision() {
        let dir = TestDir::new("reload-revision");
        let path = dir.path.join("note.md");
        fs::write(&path, "original").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        let baseline = ws.tab(id).unwrap().disk_fingerprint();
        fs::write(&path, "external change").unwrap();
        let loaded = read_utf8_file(&path).unwrap();
        ws.update_tab_content(id, "draft".into()).unwrap();
        assert!(ws.reload_tab_from_disk(id, 0, loaded.clone()).is_err());
        assert_eq!(ws.tab(id).unwrap().disk_fingerprint(), baseline);
        ws.tab_mut(id).unwrap().path = Some(dir.path.join("save-as.md"));
        assert!(ws.reload_tab_from_disk(id, 1, loaded).is_err());
        assert_eq!(ws.tab(id).unwrap().content, "draft");
        assert_eq!(ws.tab(id).unwrap().revision, 1);
        assert!(ws.tab(id).unwrap().is_dirty());
    }

    #[test]
    fn dismiss_notification_does_not_advance_disk_baseline() {
        let dir = TestDir::new("dismiss");
        let path = dir.path.join("note.md");
        fs::write(&path, "v1").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        let baseline = ws.tab(id).unwrap().disk_fingerprint();
        ws.update_tab_content(id, "local".into()).unwrap();
        fs::write(&path, "external").unwrap();
        let changes = ws.check_external_changes();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].fingerprint, read_disk_fingerprint(&path));
        ws.dismiss_external_change(id, changes[0].fingerprint);
        assert!(ws.check_external_changes().is_empty());
        assert!(save_tab(&mut ws, id).unwrap_err().starts_with("EXTERNAL_CONFLICT:"));
        assert_eq!(ws.tab(id).unwrap().disk_fingerprint(), baseline);
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        fs::write(&path, "another version").unwrap();
        assert_eq!(ws.check_external_changes()[0].tab_id, id);
        save_tab_with_mode(&mut ws, id, SaveMode::Overwrite).unwrap();
        let saved = ws.tab(id).unwrap();
        assert_eq!(saved.disk_fingerprint(), read_disk_fingerprint(&path));
        assert_eq!(saved.dismissed_external_fingerprint, None);
        fs::write(&path, "updated again").unwrap();
        ws.dismiss_external_change(id, read_disk_fingerprint(&path));
        ws.reload_tab_from_disk(id, 1, read_utf8_file(&path).unwrap()).unwrap();
        let reloaded = ws.tab(id).unwrap();
        assert_eq!(reloaded.disk_fingerprint(), read_disk_fingerprint(&path));
        assert_eq!(reloaded.dismissed_external_fingerprint, None);
    }

    #[test]
    fn save_all_never_recreates_deleted_dirty_files() {
        let dir = TestDir::new("deleted");
        let path = dir.path.join("deleted.md");
        fs::write(&path, "original").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        ws.update_tab_content(id, "draft".into()).unwrap();
        fs::remove_file(&path).unwrap();

        for dismissed in [false, true] {
            if dismissed {
                ws.dismiss_external_change(id, None);
            }
            let report = save_all_tabs(&mut ws);
            assert!(report.saved.is_empty());
            assert_eq!(report.failed[0].tab_id, id);
            assert!(report.failed[0].error.starts_with("EXTERNAL_CONFLICT:"));
            assert!(!path.exists());
            assert!(ws.tab(id).unwrap().is_dirty());
        }
    }

    #[test]
    fn save_all_refuses_external_conflict_and_saves_other_tabs() {
        let dir = TestDir::new("save-all-conflict");
        let ok_file = dir.path.join("ok.md");
        let mod_file = dir.path.join("conflict.md");
        let recreated_file = dir.path.join("recreated.md");

        fs::write(&ok_file, "ok v1").unwrap();
        fs::write(&mod_file, "mod v1").unwrap();
        fs::write(&recreated_file, "rec v1").unwrap();

        let mut ws = WorkspaceState::empty();
        let ok_id = open_file_into_workspace(&mut ws, &ok_file).unwrap();
        let mod_id = open_file_into_workspace(&mut ws, &mod_file).unwrap();
        let rec_id = open_file_into_workspace(&mut ws, &recreated_file).unwrap();

        ws.update_tab_content(ok_id, "ok local".to_string()).unwrap();
        ws.update_tab_content(mod_id, "mod local".to_string()).unwrap();
        ws.update_tab_content(rec_id, "rec local".to_string()).unwrap();

        // Externally modify `mod_file` and delete+dismiss+recreate `recreated_file`.
        fs::write(&mod_file, "mod external longer").unwrap();
        fs::remove_file(&recreated_file).unwrap();
        ws.dismiss_external_change(rec_id, None);
        fs::write(&recreated_file, "rec external").unwrap();

        let report = save_all_tabs(&mut ws);

        assert_eq!(report.saved.len(), 1);
        assert_eq!(report.saved[0].tab_id, ok_id);
        assert_eq!(fs::read_to_string(&ok_file).unwrap(), "ok local");
        assert!(!ws.tab(ok_id).unwrap().is_dirty());

        assert_eq!(report.failed.len(), 2);
        let mod_fail = report.failed.iter().find(|f| f.tab_id == mod_id).unwrap();
        assert!(mod_fail.error.starts_with("EXTERNAL_CONFLICT:"));
        assert_eq!(fs::read_to_string(&mod_file).unwrap(), "mod external longer");
        assert!(ws.tab(mod_id).unwrap().is_dirty());

        let rec_fail = report.failed.iter().find(|f| f.tab_id == rec_id).unwrap();
        assert!(rec_fail.error.starts_with("EXTERNAL_CONFLICT:"));
        assert_eq!(fs::read_to_string(&recreated_file).unwrap(), "rec external");
        assert!(ws.tab(rec_id).unwrap().is_dirty());
    }

    #[test]
    fn read_file_chunk_reads_utf8_boundaries_cleanly() {
        let dir = TestDir::new("utf8-chunk");
        let path = dir.path.join("traditional_chinese.md");
        // Each Traditional Chinese character is 3 UTF-8 bytes; use a small chunk size
        // that cuts right through multi-byte character boundaries.
        let original = "繁體中文測試內容😀邊界保護\r\n第二行資料繼續測試一二三四五六七八九十\r\n";
        fs::write(&path, original).unwrap();

        let chunk_bytes = 10u64;
        let first = read_file_chunk(&path, 0, chunk_bytes).unwrap();
        let expected_count = (original.len() as u64).div_ceil(chunk_bytes);
        assert_eq!(first.file_size_bytes, original.len() as u64);
        assert_eq!(first.chunk_count, expected_count);
        assert_eq!(first.chunk_index, 0);

        let mut combined = String::new();
        for idx in 0..expected_count {
            let chunk = read_file_chunk(&path, idx, chunk_bytes).unwrap();
            assert_eq!(chunk.chunk_index, idx);
            assert!(
                !chunk.content.contains('\u{FFFD}'),
                "chunk {idx} contained replacement character: {:?}",
                chunk.content
            );
            combined.push_str(&chunk.content);
        }

        assert_eq!(combined, original.replace("\r\n", "\n"));

        // Out-of-bounds chunk_index clamps to the last chunk.
        let clamped = read_file_chunk(&path, expected_count + 50, chunk_bytes).unwrap();
        assert_eq!(clamped.chunk_index, expected_count - 1);
    }

    #[test]
    fn save_all_skips_read_only_tabs_and_save_rejects_them() {
        let dir = TestDir::new("readonly-save");
        let ro_path = dir.path.join("huge.log");
        let ok_path = dir.path.join("ok.md");
        fs::write(&ro_path, "original huge log").unwrap();
        fs::write(&ok_path, "old ok").unwrap();

        let mut ws = WorkspaceState::empty();
        let ro_id = ws.open_loaded_document_chunk(
            ro_path.clone(),
            "chunk preview".to_string(),
            LineEnding::Lf,
            READONLY_FILE_THRESHOLD_BYTES + 1,
            0,
            11,
        );
        let ok_id = open_file_into_workspace(&mut ws, &ok_path).unwrap();
        ws.update_tab_content(ok_id, "new ok".to_string()).unwrap();

        assert!(save_tab(&mut ws, ro_id)
            .unwrap_err()
            .starts_with("READ_ONLY_LARGE_FILE:"));
        assert!(save_tab_as(&mut ws, ro_id, dir.path.join("copy.log"))
            .unwrap_err()
            .starts_with("READ_ONLY_LARGE_FILE:"));

        let summary = save_all_tabs(&mut ws);
        assert_eq!(summary.saved.len(), 1);
        assert_eq!(summary.saved[0].tab_id, ok_id);
        assert!(summary.failed.is_empty());
        assert_eq!(fs::read_to_string(&ro_path).unwrap(), "original huge log");
        assert_eq!(fs::read_to_string(&ok_path).unwrap(), "new ok");
    }
}
