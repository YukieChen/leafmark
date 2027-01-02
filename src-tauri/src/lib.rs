pub mod core;

use crate::core::assets::{
    base64_decode, import_image_file_to_assets, parse_preview_asset_token,
    rewrite_local_images_to_protocol, save_image_bytes_to_assets, PreviewAssetRegistry,
    MAX_IMAGE_BASE64_LEN, MAX_IMAGE_BYTES, PREVIEW_ASSET_SCHEME,
};
use crate::core::docx::export_markdown_to_docx_with_mermaid;
use crate::core::folder;
use crate::core::export::{
    build_print_document_with_base_dir, ensure_export_extension_safe,
    export_markdown_to_html_with_mermaid, export_markdown_to_pdf_with_mermaid,
    inject_rendered_mermaid_svgs, ExportStyle, ExportStyleStore, ExportStylesSnapshot,
    diagram_snapshot, export_markdown, DiagramSnapshot, PrintDocument,
};
use crate::core::markdown::{
    extract_outline, render_markdown_preview_safe, OutlineHeading,
};
use crate::core::theme::{InstallThemeResult, LeafmarkTheme, ThemeStore};
use crate::core::model::{
    CloseTabOutcome, DiskFingerprint, ExternalChange, LineEnding, WorkspaceSnapshot,
    CommitError, DocumentCommitGuard, WorkspaceState,
};
use crate::core::paths::{parse_cli_file_args, resolve_app_data_dir};
use crate::core::prefs::{
    resolve_window_placement, DisplayPrefs, DisplayPrefsResponse, DisplayPrefsStore, MonitorRect,
    SessionState, WindowState,
};
use crate::core::recovery::{RecoveryCheckpoint, RecoverySaveResult, RecoveryStore};
use crate::core::search::{
    commit_replacements, plan_replacements, replace_one, search_snapshot, snapshot_tabs,
    DocumentSearchResult, FolderSearchResult, SearchOptions,
    SearchQuery,
};
use crate::core::storage::{
    self, open_file_into_workspace, save_all_tabs as storage_save_all_tabs,
    save_tab_as as storage_save_tab_as, save_tab_with_mode, FailedSaveEntry, SaveMode, SavedTabEntry,
    UntitledTabEntry,
};
use crate::core::wikilink::{self, WikiLinkBases, WikiLinkError};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::DialogExt;

pub struct AppState {
    pub workspace: Mutex<WorkspaceState>,
    pub themes: Mutex<ThemeStore>,
    pub export_styles: Mutex<ExportStyleStore>,
    pub display_prefs: Mutex<DisplayPrefsStore>,
    authorized_folder_root: Mutex<Option<PathBuf>>,
    folder_search_gen: Arc<AtomicU64>,
    pub preview_assets: Mutex<PreviewAssetRegistry>,
    pub recovery: RecoveryStore,
    pub recovered_count: AtomicUsize,
    pub window_state: Mutex<Option<WindowState>>,
    pub allow_close: AtomicBool,
    pub restoring_window: AtomicBool,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        let data_dir = resolve_app_data_dir();
        let display_prefs = DisplayPrefsStore::load_in_dir(data_dir.clone());
        let initial_window_state = display_prefs.get_window_state();
        let authorized_folder_root = display_prefs
            .get()
            .prefs
            .last_folder_path
            .as_deref()
            .and_then(|path| folder::folder_root(Path::new(path)).ok());
        let recovery = RecoveryStore::new(data_dir.clone());
        Self {
            workspace: Mutex::new(WorkspaceState::new()),
            themes: Mutex::new(ThemeStore::load_in_dir(data_dir.join("themes"))),
            export_styles: Mutex::new(ExportStyleStore::load_in_dir(data_dir)),
            display_prefs: Mutex::new(display_prefs),
            authorized_folder_root: Mutex::new(authorized_folder_root),
            folder_search_gen: Arc::new(AtomicU64::new(0)),
            preview_assets: Mutex::new(PreviewAssetRegistry::default()),
            recovery,
            recovered_count: AtomicUsize::new(0),
            window_state: Mutex::new(initial_window_state),
            allow_close: AtomicBool::new(false),
            restoring_window: AtomicBool::new(false),
        }
    }

    fn folder_root(&self) -> Result<PathBuf, String> {
        let root = self
            .authorized_folder_root
            .lock()
            .map_err(|_| "Folder authorization lock poisoned")?
            .clone()
            .ok_or("No folder authorized. Please open a folder first.")?;
        if folder::folder_root(&root)? != root {
            return Err("Authorized folder changed. Please open it again.".into());
        }
        Ok(root)
    }
}

struct RestoreWindowGuard<'a>(&'a AtomicBool);

impl Drop for RestoreWindowGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn capture_window_state(window: &tauri::Window, state: &AppState) {
    if state.restoring_window.load(Ordering::Acquire) {
        return;
    }
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    if window.is_maximized().unwrap_or(false) {
        if let Ok(mut guard) = state.window_state.lock() {
            if let Some(ref mut ws) = *guard {
                ws.maximized = true;
            }
        }
        return;
    }
    let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) else {
        return;
    };
    let pos: tauri::PhysicalPosition<i32> = pos;
    let size: tauri::PhysicalSize<u32> = size;
    if size.width == 0 || size.height == 0 {
        return;
    }
    let next = WindowState {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        maximized: false,
    }
    .sanitize();
    if let Ok(mut guard) = state.window_state.lock() {
        *guard = Some(next);
    }
}

fn persist_window_state(state: &AppState) {
    let snapshot = state
        .window_state
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    let Some(ws) = snapshot else {
        return;
    };
    if let Ok(mut store) = state.display_prefs.lock() {
        if let Err(err) = store.save_window_state(ws) {
            eprintln!("[leafmark] 無法儲存視窗狀態：{err}");
        }
    }
}

fn persist_session_state(state: &AppState) {
    let restore_enabled = state
        .display_prefs
        .lock()
        .ok()
        .map(|store| store.get().prefs.restore_session)
        .unwrap_or(true);
    if !restore_enabled {
        if let Ok(mut store) = state.display_prefs.lock() {
            if let Err(err) = store.save_session(SessionState::default()) {
                eprintln!("[leafmark] 無法清空上次頁籤狀態：{err}");
            }
        }
        return;
    }
    let session = state.workspace.lock().ok().map(|ws| {
        let open_files = ws
            .tabs
            .iter()
            .filter_map(|t| t.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
            .collect();
        let active_file = ws
            .active_tab()
            .and_then(|t| t.path.as_ref().map(|p| p.to_string_lossy().into_owned()));
        SessionState {
            open_files,
            active_file,
        }
    });
    let Some(session) = session else {
        return;
    };
    if let Ok(mut store) = state.display_prefs.lock() {
        if let Err(err) = store.save_session(session) {
            eprintln!("[leafmark] 無法儲存上次頁籤狀態：{err}");
        }
    }
}

fn record_recent_paths(state: &AppState, paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    if let Ok(mut store) = state.display_prefs.lock() {
        for path in paths {
            if let Err(err) = store.record_recent_file(path) {
                eprintln!("[leafmark] 無法更新近期檔案紀錄：{err}");
            }
        }
    }
}

fn open_paths_and_record_recent(state: &AppState, paths: &[PathBuf]) -> Option<WorkspaceSnapshot> {
    if paths.is_empty() {
        return None;
    }
    let mut opened_paths = Vec::new();
    let snapshot = {
        let Ok(mut ws) = state.workspace.lock() else {
            return None;
        };
        for p in paths {
            match open_file_into_workspace(&mut ws, p) {
                Ok(id) => {
                    if let Some(tab_path) = ws
                        .tab(id)
                        .and_then(|t| t.path.as_ref().map(|tp| tp.to_string_lossy().into_owned()))
                    {
                        opened_paths.push(tab_path);
                    }
                }
                Err(err) => {
                    eprintln!("[leafmark] 無法開啟檔案 '{}'：{err}", p.display());
                }
            }
        }
        if opened_paths.is_empty() {
            return None;
        }
        ws.snapshot()
    };
    record_recent_paths(state, &opened_paths);
    Some(snapshot)
}

fn restore_session_tabs(state: &AppState) {
    let (enabled, session) = {
        let Ok(store) = state.display_prefs.lock() else {
            return;
        };
        (store.get().prefs.restore_session, store.get_session())
    };
    if !enabled {
        return;
    }
    let Some(session) = session else {
        return;
    };
    let existing_paths: Vec<PathBuf> = session
        .open_files
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect();
    if existing_paths.is_empty() {
        return;
    }
    let Ok(mut ws) = state.workspace.lock() else {
        return;
    };
    for p in &existing_paths {
        if let Err(err) = open_file_into_workspace(&mut ws, p) {
            eprintln!("[leafmark] 還原頁籤失敗 '{}'：{err}", p.display());
        }
    }
    if let Some(active_raw) = session.active_file {
        let active_path = Path::new(&active_raw);
        if let Some(id) = ws.find_tab_by_path(active_path) {
            let _ = ws.set_active_tab(id);
        }
    }
}

fn restore_window_state(window: &WebviewWindow, state: &AppState) {
    let saved = state
        .display_prefs
        .lock()
        .ok()
        .and_then(|store| store.get_window_state());
    let Some(saved) = saved else {
        capture_window_state(&window.as_ref().window(), state);
        return;
    };

    let monitors: Vec<MonitorRect> = window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let pos = m.position();
            let size = m.size();
            MonitorRect {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect();

    let placement = resolve_window_placement(&saved, &monitors);
    state.restoring_window.store(true, Ordering::Release);
    let _restore_guard = RestoreWindowGuard(&state.restoring_window);
    if let Some((x, y)) = placement.position {
        let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    } else {
        let _ = window.center();
    }
    let _ = window.set_size(tauri::PhysicalSize::new(placement.width, placement.height));
    if placement.maximized {
        let _ = window.maximize();
    }
}

fn lock_workspace<'a>(
    state: &'a State<'_, AppState>,
) -> Result<std::sync::MutexGuard<'a, WorkspaceState>, String> {
    state
        .workspace
        .lock()
        .map_err(|_| "Workspace lock poisoned".to_string())
}

fn lock_themes<'a>(
    state: &'a State<'_, AppState>,
) -> Result<std::sync::MutexGuard<'a, ThemeStore>, String> {
    state
        .themes
        .lock()
        .map_err(|_| "Theme store lock poisoned".to_string())
}

fn lock_export_styles<'a>(
    state: &'a State<'_, AppState>,
) -> Result<std::sync::MutexGuard<'a, ExportStyleStore>, String> {
    state
        .export_styles
        .lock()
        .map_err(|_| "Export style store lock poisoned".to_string())
}

fn lock_display_prefs<'a>(
    state: &'a State<'_, AppState>,
) -> Result<std::sync::MutexGuard<'a, DisplayPrefsStore>, String> {
    state
        .display_prefs
        .lock()
        .map_err(|_| "Display prefs store lock poisoned".to_string())
}

#[tauri::command]
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn get_display_prefs(state: State<'_, AppState>) -> Result<DisplayPrefsResponse, String> {
    let store = lock_display_prefs(&state)?;
    Ok(store.get())
}

#[tauri::command]
fn save_display_prefs(
    prefs: DisplayPrefs,
    state: State<'_, AppState>,
) -> Result<DisplayPrefs, String> {
    let mut store = lock_display_prefs(&state)?;
    // The general preferences IPC must not grant access on the next launch.
    let last_folder_path = store.get().prefs.last_folder_path;
    store.save(DisplayPrefs {
        last_folder_path,
        ..prefs
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileError {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenFilesResult {
    pub workspace: WorkspaceSnapshot,
    pub opened_tab_ids: Vec<u64>,
    pub errors: Vec<FileError>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateContentResult {
    pub tab_id: u64,
    pub dirty: bool,
    pub revision: u64,
    pub is_large_file: bool,
    pub content_len: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseTabResult {
    pub closed: bool,
    pub needs_confirmation: bool,
    pub tab_id: u64,
    pub tab_title: String,
    pub workspace: WorkspaceSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTabResult {
    pub tab_id: u64,
    pub path: String,
    pub workspace: WorkspaceSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAllResult {
    pub saved: Vec<SavedTabEntry>,
    pub needs_save_as: Vec<UntitledTabEntry>,
    pub failed: Vec<FailedSaveEntry>,
    pub workspace: WorkspaceSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceSingleResult {
    pub tab_id: u64,
    pub workspace: WorkspaceSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceAllResult {
    pub affected_tabs: usize,
    pub total_replacements: usize,
    pub updated_tabs: Vec<u64>,
    pub skipped_tabs: Vec<u64>,
    pub workspace: WorkspaceSnapshot,
}

#[tauri::command]
fn get_workspace(state: State<'_, AppState>) -> Result<WorkspaceSnapshot, String> {
    let ws = lock_workspace(&state)?;
    Ok(ws.snapshot())
}

#[tauri::command]
fn new_tab(state: State<'_, AppState>) -> Result<WorkspaceSnapshot, String> {
    let mut ws = lock_workspace(&state)?;
    ws.new_tab();
    Ok(ws.snapshot())
}

#[tauri::command]
fn get_recent_files(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let store = lock_display_prefs(&state)?;
    Ok(store.get_recent_files())
}

#[tauri::command]
fn clear_recent_files(state: State<'_, AppState>) -> Result<(), String> {
    let mut store = lock_display_prefs(&state)?;
    store.clear_recent_files()
}

#[tauri::command]
fn check_external_changes(state: State<'_, AppState>) -> Result<Vec<ExternalChange>, String> {
    let ws = lock_workspace(&state)?;
    Ok(ws.check_external_changes())
}

#[tauri::command]
fn load_tab_chunk(
    tab_id: u64,
    chunk_index: u64,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let (path, baseline) = {
        let ws = lock_workspace(&state)?;
        let tab = ws.validate_commit_guard(DocumentCommitGuard::chunk(tab_id, None))?;
        let path = tab.path
            .clone()
            .ok_or_else(|| "This tab has no associated file on disk".to_string())?;
        (path, tab.disk_fingerprint())
    };

    let loaded = storage::read_snapshot(path, Some(chunk_index))?;
    let mut ws = lock_workspace(&state)?;
    ws.set_tab_chunk(tab_id, baseline, loaded)
}

#[tauri::command]
fn reload_tab_from_disk(
    tab_id: u64,
    expected_revision: u64,
    expected_path: PathBuf,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let (path, chunk_index) = {
        let ws = lock_workspace(&state)?;
        let guard = DocumentCommitGuard::reload(tab_id, expected_revision, &expected_path);
        let tab = ws.validate_commit_guard(guard).map_err(|err| match err {
            CommitError::NoPath =>
                "Untitled tab has no associated file on disk".to_owned(),
            other => other.into(),
        })?;
        let path = tab.path.clone().ok_or(CommitError::NoPath)?;
        (path, tab.read_only.then_some(tab.chunk_index))
    };
    let loaded = storage::read_snapshot(path, chunk_index)?;
    let mut ws = lock_workspace(&state)?;
    ws.reload_tab_from_disk(tab_id, expected_revision, loaded)
}

#[tauri::command]
fn dismiss_external_change(
    tab_id: u64,
    expected_path: PathBuf,
    fingerprint: Option<DiskFingerprint>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let mut ws = lock_workspace(&state)?;
    let guard = DocumentCommitGuard { tab_id, expected_path: Some(&expected_path), ..Default::default() };
    if ws.validate_commit_guard(guard).is_ok() {
        ws.dismiss_external_change(tab_id, fingerprint);
    }
    Ok(())
}

#[tauri::command]
fn open_files(
    paths: Vec<String>,
    state: State<'_, AppState>,
) -> Result<OpenFilesResult, String> {
    let mut opened_tab_ids = Vec::new();
    let mut opened_paths = Vec::new();
    let mut errors = Vec::new();

    let snapshot = {
        let mut ws = lock_workspace(&state)?;
        for raw_path in paths {
            let p = Path::new(&raw_path);
            match open_file_into_workspace(&mut ws, p) {
                Ok(id) => {
                    opened_tab_ids.push(id);
                    if let Some(tab_path) = ws
                        .tab(id)
                        .and_then(|t| t.path.as_ref().map(|tp| tp.to_string_lossy().into_owned()))
                    {
                        opened_paths.push(tab_path);
                    }
                }
                Err(message) => errors.push(FileError {
                    path: raw_path,
                    message,
                }),
            }
        }
        ws.snapshot()
    };

    record_recent_paths(&state, &opened_paths);

    Ok(OpenFilesResult {
        workspace: snapshot,
        opened_tab_ids,
        errors,
    })
}

#[tauri::command]
fn set_active_tab(
    tab_id: u64,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let mut ws = lock_workspace(&state)?;
    ws.set_active_tab(tab_id)?;
    Ok(ws.snapshot())
}

#[tauri::command]
fn reorder_tabs(
    tab_id: u64,
    to_index: usize,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let mut ws = lock_workspace(&state)?;
    let changed = ws.reorder_tab(tab_id, to_index)?;
    let snapshot = ws.snapshot();
    drop(ws); // persist_session_state takes the workspace lock itself.
    if changed {
        persist_session_state(&state);
    }
    Ok(snapshot)
}

#[tauri::command]
fn reveal_tab_in_file_manager(tab_id: u64, state: State<'_, AppState>) -> Result<(), String> {
    let path = lock_workspace(&state)?
        .tab(tab_id)
        .ok_or_else(|| format!("Tab {tab_id} not found"))?
        .path
        .clone()
        .ok_or_else(|| "Save the document before revealing it in the file manager.".to_string())?;
    let path = crate::core::model::normalize_path(&path);
    if !path.is_file() {
        return Err(format!(
            "File not found or inaccessible: {}",
            path.display()
        ));
    }

    #[cfg(windows)]
    let result = std::process::Command::new("explorer")
        .arg("/select,")
        .arg(&path)
        .spawn();
    #[cfg(not(windows))]
    let result = std::process::Command::new("xdg-open")
        .arg(path.parent().ok_or("File has no parent directory")?)
        .spawn();

    result
        .map(|_| ())
        .map_err(|err| format!("Failed to launch the file manager: {err}"))
}

#[tauri::command]
fn set_tab_line_ending(
    tab_id: u64,
    line_ending: String,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let parsed = match line_ending.trim().to_ascii_uppercase().as_str() {
        "LF" => LineEnding::Lf,
        "CRLF" => LineEnding::Crlf,
        other => return Err(format!("Unsupported line ending: {other}")),
    };
    let mut ws = lock_workspace(&state)?;
    ws.set_tab_line_ending(tab_id, parsed)
}

#[tauri::command]
fn update_tab_content(
    tab_id: u64,
    content: String,
    state: State<'_, AppState>,
) -> Result<UpdateContentResult, String> {
    let mut ws = lock_workspace(&state)?;
    apply_content_update(&mut ws, tab_id, content)
}

fn apply_content_update(
    ws: &mut WorkspaceState,
    tab_id: u64,
    content: String,
) -> Result<UpdateContentResult, String> {
    let dirty = ws.update_tab_content(tab_id, content)?;
    let tab = ws
        .tab(tab_id)
        .ok_or_else(|| format!("Tab {tab_id} not found"))?;
    Ok(UpdateContentResult {
        tab_id,
        dirty,
        revision: tab.revision,
        is_large_file: tab.is_large_file(),
        content_len: tab.content.len(),
    })
}

#[test]
fn update_reports_normalized_byte_length_and_large_file_transitions() {
    let mut ws = WorkspaceState::new();
    let id = ws.tabs[0].id;
    let limit = crate::core::model::LARGE_FILE_THRESHOLD_BYTES as usize;
    let large = apply_content_update(&mut ws, id, "x".repeat(limit + 1)).unwrap();
    assert!(large.is_large_file);
    assert_eq!(large.content_len, limit + 1);
    let small = apply_content_update(&mut ws, id, "葉\r\n".into()).unwrap();
    let json = serde_json::to_value(small).unwrap();
    assert_eq!(json["contentLen"], 4);
    assert_eq!(json["isLargeFile"], false);
}

#[tauri::command]
fn close_tab(
    tab_id: u64,
    force: bool,
    state: State<'_, AppState>,
) -> Result<CloseTabResult, String> {
    let mut ws = lock_workspace(&state)?;
    match ws.close_tab(tab_id, force)? {
        CloseTabOutcome::Closed { tab_id, title, .. } => Ok(CloseTabResult {
            closed: true,
            needs_confirmation: false,
            tab_id,
            tab_title: title,
            workspace: ws.snapshot(),
        }),
        CloseTabOutcome::NeedsConfirmation { tab_id, title } => Ok(CloseTabResult {
            closed: false,
            needs_confirmation: true,
            tab_id,
            tab_title: title,
            workspace: ws.snapshot(),
        }),
    }
}

#[tauri::command]
fn save_tab(
    tab_id: u64,
    force_overwrite: Option<bool>,
    allow_recreate_deleted: Option<bool>,
    state: State<'_, AppState>,
) -> Result<SaveTabResult, String> {
    let mut ws = lock_workspace(&state)?;
    let mode = if allow_recreate_deleted.unwrap_or(false) {
        SaveMode::RecreateDeleted
    } else if force_overwrite.unwrap_or(false) {
        SaveMode::Overwrite
    } else {
        SaveMode::Checked
    };
    let saved_path = save_tab_with_mode(&mut ws, tab_id, mode)?;
    Ok(SaveTabResult {
        tab_id,
        path: saved_path.to_string_lossy().into_owned(),
        workspace: ws.snapshot(),
    })
}

#[tauri::command]
fn save_tab_as(
    tab_id: u64,
    path: String,
    state: State<'_, AppState>,
) -> Result<SaveTabResult, String> {
    let (saved_path_str, snapshot) = {
        let mut ws = lock_workspace(&state)?;
        let saved_path = storage_save_tab_as(&mut ws, tab_id, PathBuf::from(path))?;
        (saved_path.to_string_lossy().into_owned(), ws.snapshot())
    };
    record_recent_paths(&state, std::slice::from_ref(&saved_path_str));
    Ok(SaveTabResult {
        tab_id,
        path: saved_path_str,
        workspace: snapshot,
    })
}

#[tauri::command]
fn save_all_tabs(state: State<'_, AppState>) -> Result<SaveAllResult, String> {
    let mut ws = lock_workspace(&state)?;
    let summary = storage_save_all_tabs(&mut ws);
    Ok(SaveAllResult {
        saved: summary.saved,
        needs_save_as: summary.needs_save_as,
        failed: summary.failed,
        workspace: ws.snapshot(),
    })
}

#[tauri::command]
fn cancel_folder_search(state: State<'_, AppState>) {
    state.folder_search_gen.fetch_add(1, Ordering::SeqCst);
}

#[tauri::command]
async fn search_in_folder(
    app: tauri::AppHandle,
    query: String,
    case_sensitive: bool,
    whole_word: bool,
    use_regex: bool,
) -> Result<FolderSearchResult, String> {
    let gen_arc = Arc::clone(&app.state::<AppState>().folder_search_gen);
    let gen = gen_arc.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn_blocking(move || {
        let cancelled = || gen_arc.load(Ordering::Relaxed) != gen;
        let state = app.state::<AppState>();
        let root = state.folder_root()?;
        let open_tabs = {
            let ws = lock_workspace(&state)?;
            if cancelled() {
                return Ok(FolderSearchResult::default());
            }
            core::search::folder_tab_snapshot(&root, &ws.tabs)
        };
        let options = SearchQuery {
            query,
            case_sensitive,
            whole_word,
            use_regex,
        };
        core::search::search_canonical_folder(&root, &open_tabs, &options, cancelled)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn search_documents(
    options: SearchOptions,
    state: State<'_, AppState>,
) -> Result<DocumentSearchResult, String> {
    let tabs = {
        let ws = lock_workspace(&state)?;
        snapshot_tabs(&ws, options.scope, false)
    };
    tauri::async_runtime::spawn_blocking(move || search_snapshot(&tabs, &options))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn replace_single(
    tab_id: u64,
    expected_revision: u64,
    byte_start: usize,
    byte_end: usize,
    options: SearchOptions,
    replacement: String,
    state: State<'_, AppState>,
) -> Result<ReplaceSingleResult, String> {
    let mut ws = lock_workspace(&state)?;
    replace_one(
        &mut ws,
        tab_id,
        expected_revision,
        byte_start,
        byte_end,
        &options,
        &replacement,
    )?;
    Ok(ReplaceSingleResult {
        tab_id,
        workspace: ws.snapshot(),
    })
}

#[tauri::command]
async fn replace_all_documents(
    options: SearchOptions,
    replacement: String,
    state: State<'_, AppState>,
) -> Result<ReplaceAllResult, String> {
    let tabs = {
        let ws = lock_workspace(&state)?;
        snapshot_tabs(&ws, options.scope, true)
    };
    let plan = tauri::async_runtime::spawn_blocking(move || {
        plan_replacements(&tabs, &options, &replacement)
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut ws = lock_workspace(&state)?;
    let summary = commit_replacements(&mut ws, plan);
    Ok(ReplaceAllResult {
        affected_tabs: summary.affected_tabs,
        total_replacements: summary.total_replacements,
        updated_tabs: summary.updated_tabs,
        skipped_tabs: summary.skipped_tabs,
        workspace: ws.snapshot(),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderMarkdownResult {
    pub html: String,
    pub outline: Vec<OutlineHeading>,
}

fn preview_images(state: &AppState, tab_id: Option<u64>, safe_html: String) -> String {
    let doc_dir = state.workspace.lock().ok().and_then(|ws| {
        let target_id = tab_id.or(ws.active_tab_id);
        target_id
            .and_then(|id| ws.tab(id))
            .and_then(|tab| tab.path.as_deref())
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
    });
    match doc_dir {
        Some(dir) => match state.preview_assets.lock() {
            Ok(mut registry) => rewrite_local_images_to_protocol(&safe_html, &dir, &mut registry),
            Err(_) => safe_html,
        },
        None => safe_html,
    }
}

#[tauri::command]
fn render_html_preview(
    html: String,
    tab_id: Option<u64>,
    state: State<'_, AppState>,
) -> core::html_preview::HtmlPreview {
    core::html_preview::render_html_preview(&html, |body| preview_images(&state, tab_id, body))
}

#[tauri::command]
fn render_markdown(
    markdown: String,
    tab_id: Option<u64>,
    state: State<'_, AppState>,
) -> RenderMarkdownResult {
    let html = preview_images(&state, tab_id, render_markdown_preview_safe(&markdown));
    let outline = extract_outline(&markdown);
    RenderMarkdownResult { html, outline }
}

#[tauri::command]
fn save_clipboard_image(
    tab_id: u64,
    data_base64: String,
    original_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if data_base64.is_empty() {
        return Err("Image data is empty".to_string());
    }
    if data_base64.len() > MAX_IMAGE_BASE64_LEN {
        return Err(format!(
            "Image size exceeds limit (max {} MB)",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    let doc_path = {
        let ws = lock_workspace(&state)?;
        let tab = ws.validate_commit_guard(DocumentCommitGuard::writable(tab_id))?;
        tab.path.clone().ok_or_else(|| {
            "UNTITLED_TAB: Please save the document before pasting images to resolve the assets/ directory"
                .to_string()
        })?
    };
    let bytes = base64_decode(&data_base64)?;
    save_image_bytes_to_assets(&doc_path, &bytes, original_name.as_deref())
}

#[tauri::command]
fn import_dropped_image(
    tab_id: u64,
    source_path: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let doc_path = {
        let ws = lock_workspace(&state)?;
        let tab = ws.validate_commit_guard(DocumentCommitGuard::writable(tab_id))?;
        tab.path.clone().ok_or_else(|| {
            "UNTITLED_TAB: Please save the document before dropping images to resolve the assets/ directory"
                .to_string()
        })?
    };
    import_image_file_to_assets(&doc_path, Path::new(&source_path))
}

#[tauri::command]
async fn pick_open_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(file) = app.dialog().file().blocking_pick_folder() else {
            return Ok(None);
        };
        let root = folder::folder_root(&file.into_path().map_err(|e| e.to_string())?)?;
        let path = core::model::normalize_path(&root)
            .into_os_string()
            .into_string()
            .map_err(|_| "Invalid folder encoding")?;
        let state = app.state::<AppState>();
        let mut authorized = state
            .authorized_folder_root
            .lock()
            .map_err(|_| "Folder authorization lock poisoned")?;
        let mut store = lock_display_prefs(&state)?;
        let mut prefs = store.get().prefs;
        prefs.last_folder_path = Some(path.clone());
        store.save(prefs)?;
        *authorized = Some(root);
        Ok(Some(path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn scan_folder(app: tauri::AppHandle) -> Result<folder::FolderTreeResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = app.state::<AppState>().folder_root()?;
        folder::scan_folder_tree(&root)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn open_folder_file(
    target_path: String,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let root = state.folder_root()?;
    let (opened_path, file, meta) =
        folder::open_regular_file_inside_root(&root, Path::new(&target_path))?;
    let snapshot = {
        let mut ws = lock_workspace(&state)?;
        storage::open_opened_file_into_workspace(&mut ws, opened_path, file, meta)?;
        ws.snapshot()
    };
    if let Some(path) = snapshot.active_tab.as_ref().and_then(|tab| tab.path.as_ref()) {
        record_recent_paths(&state, std::slice::from_ref(path));
    }
    Ok(snapshot)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolveWikiLinkResult {
    tab_id: u64,
    path: String,
    created: bool,
    workspace_snapshot: WorkspaceSnapshot,
}

#[tauri::command]
async fn resolve_or_create_wikilink(
    active_tab_id: Option<String>,
    raw_target: String,
    app: tauri::AppHandle,
) -> Result<ResolveWikiLinkResult, WikiLinkError> {
    let (active_file_path, workspace_root) = {
        let state = app.state::<AppState>();
        // Use the backend-authorized folder, never a root supplied by the caller.
        let workspace_root = state
            .authorized_folder_root
            .lock()
            .map_err(|_| WikiLinkError::IO)?
            .clone();
        let active_file_path = {
            let ws = lock_workspace(&state).map_err(|_| WikiLinkError::IO)?;
            let active_tab = match active_tab_id {
                Some(id) => {
                    let id = id.parse().map_err(|_| WikiLinkError::InvalidTabId)?;
                    Some(ws.tab(id).ok_or(WikiLinkError::InvalidTabId)?)
                }
                None => ws.active_tab(),
            };
            active_tab.and_then(|tab| tab.path.clone())
        };
        (active_file_path, workspace_root)
    };
    tauri::async_runtime::spawn_blocking(move || {
        let (path, created, loaded) = {
            let resolved = wikilink::resolve_or_create(
                WikiLinkBases {
                    active_file: active_file_path.as_deref(),
                    workspace_root: workspace_root.as_deref(),
                },
                &raw_target,
            )?;
            let created = resolved.created;
            let path = resolved.display_path();
            (path, created, resolved.load())
        };
        let state = app.state::<AppState>();
        let result = {
            let mut ws = lock_workspace(&state).map_err(|_| WikiLinkError::IO)?;
            let tab_id = loaded.open(&mut ws)?;
            ResolveWikiLinkResult {
                tab_id,
                path,
                created,
                workspace_snapshot: ws.snapshot(),
            }
        };
        record_recent_paths(&state, std::slice::from_ref(&result.path));
        Ok(result)
    })
    .await
    .map_err(|_| WikiLinkError::IO)?
}

#[tauri::command]
fn create_folder_file(
    parent_rel: String,
    file_name: String,
    state: State<'_, AppState>,
) -> Result<PathBuf, String> {
    folder::create_file_in_folder(&state.folder_root()?, &parent_rel, &file_name)
        .map(|path| core::model::normalize_path(&path))
}

#[tauri::command]
fn rename_folder_file(
    target_path: String,
    new_name: String,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let root = state.folder_root()?;
    let mut ws = lock_workspace(&state)?;
    let target = Path::new(&target_path);
    let (old, destination) = folder::rename_paths(&root, target, &new_name)?;
    let id = ws.find_tab_by_path(&old);
    if ws
        .find_tab_by_path(&destination)
        .is_some_and(|other| Some(other) != id)
    {
        return Err("Destination already open".into());
    }
    let path = folder::rename_file_in_folder(&root, target, &new_name)?;
    if let Some(tab) = id.and_then(|id| ws.tab_mut(id)) {
        // A rename is not a save: retain dirty content and the disk fingerprint.
        tab.title = core::model::extract_title(&path);
        tab.path = Some(core::model::normalize_path(&path));
        ws.record_change();
    }
    Ok(ws.snapshot())
}

#[tauri::command]
fn delete_folder_file(target_path: String, state: State<'_, AppState>) -> Result<(), String> {
    folder::delete_file_in_folder(&state.folder_root()?, Path::new(&target_path))
}

#[tauri::command]
async fn pick_open_files(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog()
        .file()
        .add_filter("Markdown", &["md", "markdown", "mkd", "mdown", "txt"])
        .add_filter("All Files", &["*"])
        .pick_files(move |files| {
            let _ = tx.send(files);
        });

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| format!("File dialog task failed: {e}"))?
        .map_err(|e| format!("File dialog channel closed: {e}"))?;

    let paths = picked
        .unwrap_or_default()
        .into_iter()
        .filter_map(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();

    Ok(paths)
}

#[tauri::command]
async fn pick_save_path(
    default_name: Option<String>,
    app: tauri::AppHandle,
) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut builder = app
        .dialog()
        .file()
        .add_filter("Markdown", &["md", "markdown", "txt"])
        .add_filter("All Files", &["*"]);

    if let Some(name) = default_name {
        if !name.is_empty() {
            builder = builder.set_file_name(name);
        }
    }

    builder.save_file(move |file| {
        let _ = tx.send(file);
    });

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| format!("Save dialog task failed: {e}"))?
        .map_err(|e| format!("Save dialog channel closed: {e}"))?;

    let path = picked
        .and_then(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned());

    Ok(path)
}

#[tauri::command]
fn confirm_close_window(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.recovery.try_close(&state.allow_close, || {
        window.close().map_err(|e| e.to_string())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteThemeResult {
    pub active_theme: LeafmarkTheme,
    pub themes: Vec<LeafmarkTheme>,
}

#[tauri::command]
fn list_themes(state: State<'_, AppState>) -> Result<Vec<LeafmarkTheme>, String> {
    let store = lock_themes(&state)?;
    Ok(store.list_themes())
}

#[tauri::command]
fn get_active_theme(state: State<'_, AppState>) -> Result<LeafmarkTheme, String> {
    let store = lock_themes(&state)?;
    Ok(store.active_theme())
}

#[tauri::command]
fn set_active_theme(
    theme_id: String,
    state: State<'_, AppState>,
) -> Result<LeafmarkTheme, String> {
    let mut store = lock_themes(&state)?;
    store.set_active_theme(&theme_id)
}

#[tauri::command]
fn import_theme_file(
    path: String,
    state: State<'_, AppState>,
) -> Result<InstallThemeResult, String> {
    let mut store = lock_themes(&state)?;
    store.install_theme_from_file(Path::new(&path))
}

#[tauri::command]
async fn pick_theme_file(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog()
        .file()
        .add_filter("VS Code Themes", &["vsix", "json", "jsonc"])
        .add_filter("All Files", &["*"])
        .pick_file(move |file| {
            let _ = tx.send(file);
        });

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| format!("Theme dialog task failed: {e}"))?
        .map_err(|e| format!("Theme dialog channel closed: {e}"))?;

    Ok(picked
        .and_then(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
fn delete_theme(
    theme_id: String,
    state: State<'_, AppState>,
) -> Result<DeleteThemeResult, String> {
    let mut store = lock_themes(&state)?;
    let active_theme = store.delete_theme(&theme_id)?;
    Ok(DeleteThemeResult {
        active_theme,
        themes: store.list_themes(),
    })
}

#[tauri::command]
fn list_export_styles(state: State<'_, AppState>) -> Result<ExportStylesSnapshot, String> {
    let store = lock_export_styles(&state)?;
    Ok(store.list_styles())
}

#[tauri::command]
fn reload_export_styles(state: State<'_, AppState>) -> Result<ExportStylesSnapshot, String> {
    let mut store = lock_export_styles(&state)?;
    store.reload_from_disk();
    Ok(store.list_styles())
}

#[tauri::command]
fn open_export_styles_dir(state: State<'_, AppState>) -> Result<String, String> {
    let dir = {
        let store = lock_export_styles(&state)?;
        store.styles_dir().to_path_buf()
    };
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create export styles directory '{}': {e}", dir.display()))?;

    #[cfg(target_os = "windows")]
    let spawn_res = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    #[cfg(target_os = "macos")]
    let spawn_res = std::process::Command::new("open").arg(&dir).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let spawn_res = std::process::Command::new("xdg-open").arg(&dir).spawn();

    spawn_res.map_err(|e| format!("Failed to open export styles directory '{}': {e}", dir.display()))?;
    Ok(dir.to_string_lossy().into_owned())
}

#[tauri::command]
fn save_export_style(
    style: ExportStyle,
    allow_overwrite: Option<bool>,
    state: State<'_, AppState>,
) -> Result<ExportStylesSnapshot, String> {
    let mut store = lock_export_styles(&state)?;
    store.save_style_file(style, allow_overwrite.unwrap_or(true))?;
    Ok(store.list_styles())
}

#[tauri::command]
fn delete_export_style(
    style_id: String,
    state: State<'_, AppState>,
) -> Result<ExportStylesSnapshot, String> {
    let mut store = lock_export_styles(&state)?;
    store.delete_style_file(&style_id)
}

#[tauri::command]
fn set_active_export_style(
    style_id: String,
    state: State<'_, AppState>,
) -> Result<ExportStyle, String> {
    let mut store = lock_export_styles(&state)?;
    store.set_active_style(&style_id)
}

#[tauri::command]
fn extract_tab_mermaid_blocks(
    tab_id: u64,
    state: State<'_, AppState>,
) -> Result<DiagramSnapshot, String> {
    let ws = lock_workspace(&state)?;
    let tab = ws
        .tab(tab_id)
        .ok_or_else(|| format!("Tab {tab_id} not found"))?;
    Ok(diagram_snapshot(tab))
}

#[tauri::command]
fn build_print_document(
    tab_id: Option<u64>,
    expected_revision: Option<u64>,
    style_id: Option<String>,
    mermaid_svgs: Option<Vec<Option<String>>>,
    state: State<'_, AppState>,
) -> Result<PrintDocument, String> {
    let (title, markdown, doc_dir) = {
        let ws = lock_workspace(&state)?;
        let target_id = tab_id.or(ws.active_tab_id);
        let tab = target_id
            .and_then(|id| ws.tab(id))
            .ok_or_else(|| "No document tab available for printing".to_string())?;
        let markdown = export_markdown(tab, expected_revision, mermaid_svgs.is_some())?;
        let doc_dir = tab
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        (tab.title.clone(), markdown, doc_dir)
    };
    let style = {
        let store = lock_export_styles(&state)?;
        match style_id.as_deref() {
            Some(id) if !id.trim().is_empty() => store
                .get_style(id)
                .ok_or_else(|| format!("Export style not found: {id}"))?,
            _ => store.print_style(),
        }
    };
    let mut doc =
        build_print_document_with_base_dir(&title, &markdown, &style, doc_dir.as_deref())?;
    if let Some(svgs) = mermaid_svgs {
        doc.html = inject_rendered_mermaid_svgs(&doc.html, &svgs);
    }
    Ok(doc)
}

#[tauri::command]
async fn pick_export_pdf_path(
    default_name: Option<String>,
    app: tauri::AppHandle,
) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut builder = app.dialog().file().add_filter("PDF Document", &["pdf"]);

    if let Some(name) = default_name {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            let pdf_name = if trimmed.to_ascii_lowercase().ends_with(".pdf") {
                trimmed.to_string()
            } else {
                let stem = Path::new(trimmed)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(trimmed);
                format!("{stem}.pdf")
            };
            builder = builder.set_file_name(pdf_name);
        }
    }

    builder.save_file(move |file| {
        let _ = tx.send(file);
    });

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| format!("PDF save dialog task failed: {e}"))?
        .map_err(|e| format!("PDF save dialog channel closed: {e}"))?;

    Ok(picked
        .and_then(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

fn export_default_name(name: Option<&str>, ext: &str) -> String {
    let stem = name
        .map(str::trim)
        .and_then(|s| Path::new(s).file_stem())
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("document");
    format!("{stem}.{ext}")
}

#[tauri::command]
async fn pick_export_docx_path(
    default_name: Option<String>,
    app: tauri::AppHandle,
) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let builder = app.dialog().file().add_filter("Word Document", &["docx"])
        .set_file_name(export_default_name(default_name.as_deref(), "docx"));

    builder.save_file(move |file| {
        let _ = tx.send(file);
    });

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| format!("DOCX save dialog task failed: {e}"))?
        .map_err(|e| format!("DOCX save dialog channel closed: {e}"))?;

    Ok(picked
        .and_then(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
async fn pick_export_html_path(
    default_name: Option<String>,
    app: tauri::AppHandle,
) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let builder = app.dialog().file().add_filter("HTML Document", &["html", "htm"])
        .set_file_name(export_default_name(default_name.as_deref(), "html"));

    builder.save_file(move |file| {
        let _ = tx.send(file);
    });

    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv())
        .await
        .map_err(|e| format!("HTML save dialog task failed: {e}"))?
        .map_err(|e| format!("HTML save dialog channel closed: {e}"))?;

    Ok(picked
        .and_then(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
async fn export_markdown_html(
    tab_id: u64,
    expected_revision: Option<u64>,
    style_id: String,
    output_path: String,
    mermaid_svgs: Option<Vec<Option<String>>>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (title, markdown, doc_dir) = {
        let ws = lock_workspace(&state)?;
        let tab = ws
            .tab(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        let markdown = export_markdown(tab, expected_revision, mermaid_svgs.is_some())?;
        let doc_dir = tab
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        (tab.title.clone(), markdown, doc_dir)
    };

    let trimmed = output_path.trim();
    if trimmed.is_empty() {
        return Err("Output file path cannot be empty".to_string());
    }
    let path = Path::new(trimmed);
    let ext = if path.extension().is_some_and(|s| s.eq_ignore_ascii_case("htm")) {
        "htm"
    } else {
        "html"
    };
    let (target_path, inferred) = ensure_export_extension_safe(path, ext)?;

    let style = {
        let store = lock_export_styles(&state)?;
        store
            .get_style(&style_id)
            .ok_or_else(|| format!("Export style not found: {style_id}"))?
    };

    let used_style_id = style.id.clone();
    let result_path = target_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        export_markdown_to_html_with_mermaid(
            &title,
            &markdown,
            &style,
            doc_dir.as_deref(),
            &target_path,
            !inferred,
            mermaid_svgs.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("HTML export task error: {e}"))??;

    if let Ok(mut store) = lock_export_styles(&state) {
        let _ = store.set_active_style(&used_style_id);
    }

    Ok(result_path.to_string_lossy().into_owned())
}

#[tauri::command]
async fn export_tab_to_docx(
    tab_id: u64,
    expected_revision: Option<u64>,
    style_id: String,
    output_path: String,
    mermaid_pngs: Option<Vec<Option<String>>>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (markdown, doc_dir) = {
        let ws = lock_workspace(&state)?;
        let tab = ws
            .tab(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        let markdown = export_markdown(tab, expected_revision, mermaid_pngs.is_some())?;
        let doc_dir = tab
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        (markdown, doc_dir)
    };

    let trimmed = output_path.trim();
    if trimmed.is_empty() {
        return Err("Output file path cannot be empty".to_string());
    }
    let (target_path, inferred) = ensure_export_extension_safe(Path::new(trimmed), "docx")?;

    let style = {
        let store = lock_export_styles(&state)?;
        store
            .get_style(&style_id)
            .ok_or_else(|| format!("Export style not found: {style_id}"))?
    };

    let used_style_id = style.id.clone();
    let result_path = target_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        export_markdown_to_docx_with_mermaid(
            &markdown,
            &style,
            &target_path,
            doc_dir.as_deref(),
            !inferred,
            mermaid_pngs,
        )
    })
    .await
    .map_err(|e| format!("DOCX export task error: {e}"))??;

    if let Ok(mut store) = lock_export_styles(&state) {
        let _ = store.set_active_style(&used_style_id);
    }

    Ok(result_path.to_string_lossy().into_owned())
}

#[tauri::command]
async fn export_tab_to_pdf(
    tab_id: u64,
    expected_revision: Option<u64>,
    style_id: String,
    output_path: String,
    mermaid_svgs: Option<Vec<Option<String>>>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (title, markdown, doc_dir) = {
        let ws = lock_workspace(&state)?;
        let tab = ws
            .tab(tab_id)
            .ok_or_else(|| format!("Tab {tab_id} not found"))?;
        let markdown = export_markdown(tab, expected_revision, mermaid_svgs.is_some())?;
        let doc_dir = tab
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        (tab.title.clone(), markdown, doc_dir)
    };
    let style = {
        let store = lock_export_styles(&state)?;
        store
            .get_style(&style_id)
            .ok_or_else(|| format!("Export style not found: {style_id}"))?
    };

    let used_style_id = style.id.clone();
    let target_path = PathBuf::from(output_path);
    let result_path = target_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        export_markdown_to_pdf_with_mermaid(
            &title,
            &markdown,
            &style,
            doc_dir.as_deref(),
            &target_path,
            mermaid_svgs.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("PDF export task error: {e}"))??;

    // Remember the last successfully exported style as the next default.
    if let Ok(mut store) = lock_export_styles(&state) {
        let _ = store.set_active_style(&used_style_id);
    }

    Ok(result_path.to_string_lossy().into_owned())
}

#[tauri::command]
async fn save_recovery_snapshot(state: State<'_, AppState>) -> Result<RecoverySaveResult, String> {
    let (generation, entries) = {
        let ws = lock_workspace(&state)?;
        match state.recovery.prepare_snapshot(&ws)? {
            RecoveryCheckpoint::Ready(generation, entries) => (generation, entries),
            RecoveryCheckpoint::Skipped(result) => return Ok(result),
        }
    };
    let recovery = state.recovery.clone();
    tauri::async_runtime::spawn_blocking(move || recovery.write_snapshot(generation, entries))
        .await
        .map_err(|e| format!("Recovery snapshot task failed: {e}"))?
}

#[tauri::command]
fn consume_recovered_count(state: State<'_, AppState>) -> usize {
    state.recovered_count.swap(0, Ordering::AcqRel)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let cli_paths = parse_cli_file_args(&argv, Some(Path::new(&cwd)));
            if !cli_paths.is_empty() {
                let state = app.state::<AppState>();
                if let Some(snapshot) = open_paths_and_record_recent(&state, &cli_paths) {
                    let _ = app.emit("leafmark://workspace-updated", snapshot);
                }
            }
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new())
        .register_uri_scheme_protocol(PREVIEW_ASSET_SCHEME, |ctx, request| {
            let not_found = || {
                tauri::http::Response::builder()
                    .status(404)
                    .header("Content-Type", "text/plain")
                    .header("X-Content-Type-Options", "nosniff")
                    .body(Vec::new())
                    .expect("build 404 response")
            };
            let Some(token) = parse_preview_asset_token(request.uri().path()) else {
                return not_found();
            };
            let state = ctx.app_handle().state::<AppState>();
            let asset = state
                .preview_assets
                .lock()
                .ok()
                .and_then(|mut registry| registry.read_asset_bytes(token));
            let Some((mime, bytes)) = asset else {
                return not_found();
            };
            tauri::http::Response::builder()
                .status(200)
                .header("Content-Type", mime)
                .header("Cache-Control", "no-cache")
                .header("X-Content-Type-Options", "nosniff")
                .body(bytes)
                .unwrap_or_else(|_| not_found())
        })
        .setup(|app| {
            let state = app.state::<AppState>();
            if let Some(window) = app.get_webview_window("main") {
                restore_window_state(&window, &state);
            }
            restore_session_tabs(&state);
            let args: Vec<String> = std::env::args().collect();
            let cwd = std::env::current_dir().ok();
            let cli_paths = parse_cli_file_args(&args, cwd.as_deref());
            if !cli_paths.is_empty() {
                let _ = open_paths_and_record_recent(&state, &cli_paths);
            }
            if let Some(snapshot) = state.recovery.load() {
                let mut restored_count = 0usize;
                if let Ok(mut ws) = state.workspace.lock() {
                    for entry in &snapshot.entries {
                        let (_tab_id, restored) = ws.restore_recovery_entry(entry);
                        if restored {
                            restored_count += 1;
                        }
                    }
                    state.recovered_count.store(restored_count, Ordering::Release);
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                let state = window.state::<AppState>();
                capture_window_state(window, &state);
            }
            WindowEvent::CloseRequested { api, .. } => {
                let state = window.state::<AppState>();
                if state.allow_close.load(Ordering::SeqCst) {
                    return;
                }
                // The editor may still have a pending edit not visible to Rust.
                api.prevent_close();
                if let Err(error) = window.emit("leafmark://close-requested", ()) {
                    eprintln!("Failed to request window close: {error}");
                }
            }
            WindowEvent::Destroyed => {
                let state = window.state::<AppState>();
                persist_window_state(&state);
                persist_session_state(&state);
                if let Err(err) = state.recovery.finalize_and_clear() {
                    eprintln!("Failed to clear recovery snapshot: {err}");
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            get_workspace,
            new_tab,
            open_files,
            pick_open_folder,
            scan_folder,
            open_folder_file,
            resolve_or_create_wikilink,
            create_folder_file,
            rename_folder_file,
            delete_folder_file,
            set_active_tab,
            reorder_tabs,
            reveal_tab_in_file_manager,
            set_tab_line_ending,
            update_tab_content,
            close_tab,
            save_tab,
            save_tab_as,
            save_all_tabs,
            check_external_changes,
            load_tab_chunk,
            reload_tab_from_disk,
            dismiss_external_change,
            get_recent_files,
            clear_recent_files,
            search_documents,
            search_in_folder,
            cancel_folder_search,
            replace_single,
            replace_all_documents,
            render_markdown,
            render_html_preview,
            save_clipboard_image,
            import_dropped_image,
            pick_open_files,
            pick_save_path,
            confirm_close_window,
            list_themes,
            get_active_theme,
            set_active_theme,
            import_theme_file,
            pick_theme_file,
            delete_theme,
            list_export_styles,
            reload_export_styles,
            open_export_styles_dir,
            save_export_style,
            delete_export_style,
            set_active_export_style,
            extract_tab_mermaid_blocks,
            build_print_document,
            pick_export_pdf_path,
            pick_export_docx_path,
            pick_export_html_path,
            export_tab_to_pdf,
            export_tab_to_docx,
            export_markdown_html,
            get_display_prefs,
            save_display_prefs,
            get_app_version,
            save_recovery_snapshot,
            consume_recovered_count,
        ])
        .run(tauri::generate_context!())
        .expect("error while running leafmark");
}

#[cfg(test)]
mod app_version_tests {
    use super::get_app_version;

    #[test]
    fn get_app_version_matches_cargo_pkg_version() {
        assert_eq!(get_app_version(), env!("CARGO_PKG_VERSION"));
        assert!(!get_app_version().trim().is_empty());
    }
}
