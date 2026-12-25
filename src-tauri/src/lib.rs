pub mod core;

use crate::core::markdown::render_markdown_safe;
use crate::core::model::{CloseTabOutcome, WorkspaceSnapshot, WorkspaceState};
use crate::core::search::{
    replace_all, replace_one, search_workspace, SearchMatch, SearchOptions,
};
use crate::core::storage::{
    open_file_into_workspace, save_all_tabs as storage_save_all_tabs, save_tab as storage_save_tab,
    save_tab_as as storage_save_tab_as, FailedSaveEntry, SavedTabEntry, UntitledTabEntry,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{Emitter, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::DialogExt;

pub struct AppState {
    pub workspace: Mutex<WorkspaceState>,
    pub allow_close: AtomicBool,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            workspace: Mutex::new(WorkspaceState::new()),
            allow_close: AtomicBool::new(false),
        }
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
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoRedoResult {
    pub tab_id: u64,
    pub changed: bool,
    pub workspace: WorkspaceSnapshot,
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
fn open_files(
    paths: Vec<String>,
    state: State<'_, AppState>,
) -> Result<OpenFilesResult, String> {
    let mut ws = lock_workspace(&state)?;
    let mut opened_tab_ids = Vec::new();
    let mut errors = Vec::new();

    for raw_path in paths {
        let p = Path::new(&raw_path);
        match open_file_into_workspace(&mut ws, p) {
            Ok(id) => opened_tab_ids.push(id),
            Err(message) => errors.push(FileError {
                path: raw_path,
                message,
            }),
        }
    }

    Ok(OpenFilesResult {
        workspace: ws.snapshot(),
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
fn update_tab_content(
    tab_id: u64,
    content: String,
    state: State<'_, AppState>,
) -> Result<UpdateContentResult, String> {
    let mut ws = lock_workspace(&state)?;
    let dirty = ws.update_tab_content(tab_id, content)?;
    let tab = ws
        .tab(tab_id)
        .ok_or_else(|| format!("Tab {tab_id} not found"))?;
    Ok(UpdateContentResult {
        tab_id,
        dirty,
        revision: tab.revision,
        can_undo: tab.can_undo(),
        can_redo: tab.can_redo(),
    })
}

#[tauri::command]
fn undo_tab(tab_id: u64, state: State<'_, AppState>) -> Result<UndoRedoResult, String> {
    let mut ws = lock_workspace(&state)?;
    let changed = ws.undo_tab(tab_id)?;
    Ok(UndoRedoResult {
        tab_id,
        changed,
        workspace: ws.snapshot(),
    })
}

#[tauri::command]
fn redo_tab(tab_id: u64, state: State<'_, AppState>) -> Result<UndoRedoResult, String> {
    let mut ws = lock_workspace(&state)?;
    let changed = ws.redo_tab(tab_id)?;
    Ok(UndoRedoResult {
        tab_id,
        changed,
        workspace: ws.snapshot(),
    })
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
fn save_tab(tab_id: u64, state: State<'_, AppState>) -> Result<SaveTabResult, String> {
    let mut ws = lock_workspace(&state)?;
    let saved_path = storage_save_tab(&mut ws, tab_id)?;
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
    let mut ws = lock_workspace(&state)?;
    let saved_path = storage_save_tab_as(&mut ws, tab_id, PathBuf::from(path))?;
    Ok(SaveTabResult {
        tab_id,
        path: saved_path.to_string_lossy().into_owned(),
        workspace: ws.snapshot(),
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
fn search_documents(
    options: SearchOptions,
    state: State<'_, AppState>,
) -> Result<Vec<SearchMatch>, String> {
    let ws = lock_workspace(&state)?;
    search_workspace(&ws, &options)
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
fn replace_all_documents(
    options: SearchOptions,
    replacement: String,
    state: State<'_, AppState>,
) -> Result<ReplaceAllResult, String> {
    let mut ws = lock_workspace(&state)?;
    let summary = replace_all(&mut ws, &options, &replacement)?;
    Ok(ReplaceAllResult {
        affected_tabs: summary.affected_tabs,
        total_replacements: summary.total_replacements,
        updated_tabs: summary.updated_tabs,
        workspace: ws.snapshot(),
    })
}

#[tauri::command]
fn render_markdown(markdown: String) -> String {
    render_markdown_safe(&markdown)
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
    state.allow_close.store(true, Ordering::SeqCst);
    window.close().map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new())
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if state.allow_close.load(Ordering::SeqCst) {
                    return;
                }
                let dirty_titles = state
                    .workspace
                    .lock()
                    .map(|ws| ws.dirty_tab_titles())
                    .unwrap_or_default();
                if !dirty_titles.is_empty() {
                    api.prevent_close();
                    let _ = window.emit("leafmark://close-requested", dirty_titles);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_workspace,
            new_tab,
            open_files,
            set_active_tab,
            update_tab_content,
            undo_tab,
            redo_tab,
            close_tab,
            save_tab,
            save_tab_as,
            save_all_tabs,
            search_documents,
            replace_single,
            replace_all_documents,
            render_markdown,
            pick_open_files,
            pick_save_path,
            confirm_close_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running leafmark");
}
