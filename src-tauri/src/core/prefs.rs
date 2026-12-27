//! Persistent display preferences stored in `<app_data_dir>/preferences.json`.

use crate::core::export::validate_css_font_family;
use crate::core::model::canonical_path_key;
use crate::core::storage::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const PREFERENCES_FILE: &str = "preferences.json";
pub const MAX_RECENT_FILES: usize = 15;
pub const DEFAULT_FONT_VALUE: &str = "system";
pub const DEFAULT_LANGUAGE: &str = "en";
pub const SUPPORTED_LANGUAGES: &[&str] = &["en", "zh-TW", "zh-CN", "ja"];
pub const MIN_ZOOM: u16 = 70;
pub const MAX_ZOOM: u16 = 220;
pub const MIN_FONT_SIZE_PX: u16 = 11;
pub const MAX_FONT_SIZE_PX: u16 = 28;
pub const MIN_LINE_HEIGHT: f64 = 1.1;
pub const MAX_LINE_HEIGHT: f64 = 2.5;
pub const DEFAULT_EDITOR_LINE_HEIGHT: f64 = 1.65;
pub const DEFAULT_PREVIEW_LINE_HEIGHT: f64 = 1.7;
pub const MIN_PARAGRAPH_SPACING_EM: f64 = 0.2;
pub const MAX_PARAGRAPH_SPACING_EM: f64 = 2.5;
pub const DEFAULT_PREVIEW_PARAGRAPH_SPACING_EM: f64 = 0.7;
pub const MIN_WINDOW_WIDTH: u32 = 640;
pub const MIN_WINDOW_HEIGHT: u32 = 420;
pub const MAX_WINDOW_SIZE: u32 = 16384;
const TITLEBAR_PROBE_HEIGHT: i64 = 48;
const MIN_VISIBLE_WIDTH: i64 = 80;
const MIN_VISIBLE_HEIGHT: i64 = 32;
const DISPLAY_PREF_KEYS: &[&str] = &[
    "language",
    "wordWrap",
    "spellcheck",
    "scrollSync",
    "outlineOpen",
    "lastFolderPath",
    "showFolderSidebar",
    "showToolbar",
    "restoreSession",
    "zoom",
    "editorFont",
    "editorFontSizePx",
    "editorLineHeight",
    "previewFont",
    "previewFontSizePx",
    "previewLineHeight",
    "previewParagraphSpacingEm",
];

fn default_language() -> String {
    DEFAULT_LANGUAGE.to_string()
}

pub fn sanitize_language(raw: &str) -> String {
    let trimmed = raw.trim();
    if SUPPORTED_LANGUAGES.contains(&trimmed) {
        trimmed.to_string()
    } else {
        default_language()
    }
}

fn default_word_wrap() -> bool {
    true
}

fn default_scroll_sync() -> bool {
    true
}

fn default_outline_open() -> bool {
    false
}

fn default_show_toolbar() -> bool {
    true
}

fn default_restore_session() -> bool {
    true
}

fn default_zoom() -> u16 {
    100
}

fn default_font() -> String {
    DEFAULT_FONT_VALUE.to_string()
}

fn default_editor_font_size_px() -> u16 {
    14
}

fn default_preview_font_size_px() -> u16 {
    15
}

fn default_editor_line_height() -> f64 {
    DEFAULT_EDITOR_LINE_HEIGHT
}

fn default_preview_line_height() -> f64 {
    DEFAULT_PREVIEW_LINE_HEIGHT
}

fn default_preview_paragraph_spacing_em() -> f64 {
    DEFAULT_PREVIEW_PARAGRAPH_SPACING_EM
}

fn deserialize_f64_or_default<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
    fallback: f64,
) -> Result<f64, D::Error> {
    Ok(serde_json::Value::deserialize(deserializer)?
        .as_f64()
        .filter(|value| value.is_finite())
        .unwrap_or(fallback))
}

fn editor_line_height<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    deserialize_f64_or_default(d, DEFAULT_EDITOR_LINE_HEIGHT)
}

fn preview_line_height<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    deserialize_f64_or_default(d, DEFAULT_PREVIEW_LINE_HEIGHT)
}

fn preview_paragraph_spacing_em<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    deserialize_f64_or_default(d, DEFAULT_PREVIEW_PARAGRAPH_SPACING_EM)
}

fn clamp_finite(value: f64, min: f64, max: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Sanitizes a font preference string by reusing `export::validate_css_font_family`.
/// Empty strings or `"system"` return `"system"`; valid values return trimmed text;
/// invalid values fall back to `"system"`.
pub fn sanitize_font_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == DEFAULT_FONT_VALUE {
        return default_font();
    }
    validate_css_font_family(trimmed).unwrap_or_else(|_| default_font())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplayPrefs {
    #[serde(default = "default_language")]
    pub language: String,
    pub word_wrap: bool,
    #[serde(default)]
    pub spellcheck: bool,
    #[serde(default = "default_scroll_sync")]
    pub scroll_sync: bool,
    #[serde(default = "default_outline_open")]
    pub outline_open: bool,
    pub last_folder_path: Option<String>,
    pub show_folder_sidebar: bool,
    #[serde(default = "default_show_toolbar")]
    pub show_toolbar: bool,
    #[serde(default = "default_restore_session")]
    pub restore_session: bool,
    pub zoom: u16,
    pub editor_font: String,
    pub editor_font_size_px: u16,
    #[serde(default = "default_editor_line_height", deserialize_with = "editor_line_height")]
    pub editor_line_height: f64,
    pub preview_font: String,
    pub preview_font_size_px: u16,
    #[serde(default = "default_preview_line_height", deserialize_with = "preview_line_height")]
    pub preview_line_height: f64,
    #[serde(
        default = "default_preview_paragraph_spacing_em",
        deserialize_with = "preview_paragraph_spacing_em"
    )]
    pub preview_paragraph_spacing_em: f64,
}

impl Default for DisplayPrefs {
    fn default() -> Self {
        Self {
            language: default_language(),
            word_wrap: default_word_wrap(),
            spellcheck: false,
            scroll_sync: default_scroll_sync(),
            outline_open: default_outline_open(),
            last_folder_path: None,
            show_folder_sidebar: false,
            show_toolbar: default_show_toolbar(),
            restore_session: default_restore_session(),
            zoom: default_zoom(),
            editor_font: default_font(),
            editor_font_size_px: default_editor_font_size_px(),
            editor_line_height: default_editor_line_height(),
            preview_font: default_font(),
            preview_font_size_px: default_preview_font_size_px(),
            preview_line_height: default_preview_line_height(),
            preview_paragraph_spacing_em: default_preview_paragraph_spacing_em(),
        }
    }
}

impl DisplayPrefs {
    pub fn sanitize(mut self) -> Self {
        self.language = sanitize_language(&self.language);
        self.zoom = self.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.editor_font = sanitize_font_name(&self.editor_font);
        self.editor_font_size_px = self
            .editor_font_size_px
            .clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        self.editor_line_height = clamp_finite(
            self.editor_line_height,
            MIN_LINE_HEIGHT,
            MAX_LINE_HEIGHT,
            DEFAULT_EDITOR_LINE_HEIGHT,
        );
        self.preview_font = sanitize_font_name(&self.preview_font);
        self.preview_font_size_px = self
            .preview_font_size_px
            .clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        self.preview_line_height = clamp_finite(
            self.preview_line_height,
            MIN_LINE_HEIGHT,
            MAX_LINE_HEIGHT,
            DEFAULT_PREVIEW_LINE_HEIGHT,
        );
        self.preview_paragraph_spacing_em = clamp_finite(
            self.preview_paragraph_spacing_em,
            MIN_PARAGRAPH_SPACING_EM,
            MAX_PARAGRAPH_SPACING_EM,
            DEFAULT_PREVIEW_PARAGRAPH_SPACING_EM,
        );
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowState {
    pub fn sanitize(mut self) -> Self {
        self.width = self.width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_SIZE);
        self.height = self.height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_SIZE);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowPlacement {
    pub position: Option<(i32, i32)>,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// Resolves a saved window state against currently attached monitors using physical pixels.
/// If the saved title bar area (top 48px) overlaps any monitor by at least 80x32px,
/// keep the saved position; otherwise return `position: None` so the caller can center.
pub fn resolve_window_placement(saved: &WindowState, monitors: &[MonitorRect]) -> WindowPlacement {
    let sanitized = saved.clone().sanitize();
    let title_left = i64::from(sanitized.x);
    let title_top = i64::from(sanitized.y);
    let title_right = title_left + i64::from(sanitized.width);
    let title_bottom = title_top + TITLEBAR_PROBE_HEIGHT;

    let matched_monitor = monitors.iter().find(|m| {
        let mon_left = i64::from(m.x);
        let mon_top = i64::from(m.y);
        let mon_right = mon_left + i64::from(m.width);
        let mon_bottom = mon_top + i64::from(m.height);

        let overlap_w = title_right.min(mon_right) - title_left.max(mon_left);
        let overlap_h = title_bottom.min(mon_bottom) - title_top.max(mon_top);
        overlap_w >= MIN_VISIBLE_WIDTH && overlap_h >= MIN_VISIBLE_HEIGHT
    });

    if let Some(mon) = matched_monitor {
        WindowPlacement {
            position: Some((sanitized.x, sanitized.y)),
            width: sanitized.width.min(mon.width.max(1)),
            height: sanitized.height.min(mon.height.max(1)),
            maximized: sanitized.maximized,
        }
    } else {
        let (width, height) = if let Some(primary) = monitors.first() {
            (
                sanitized.width.min(primary.width.max(1)),
                sanitized.height.min(primary.height.max(1)),
            )
        } else {
            (sanitized.width, sanitized.height)
        };
        WindowPlacement {
            position: None,
            width,
            height,
            maximized: sanitized.maximized,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    #[serde(default)]
    pub open_files: Vec<String>,
    #[serde(default)]
    pub active_file: Option<String>,
}

fn recent_file_key(raw: &str) -> String {
    canonical_path_key(Path::new(raw.trim()))
}

fn sanitize_recent_files(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in items {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = recent_file_key(trimmed);
        if seen.insert(key) {
            out.push(trimmed.to_string());
            if out.len() >= MAX_RECENT_FILES {
                break;
            }
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrefsFile {
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    display: Option<DisplayPrefs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<WindowState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recent_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<SessionState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DisplayPrefsResponse {
    pub exists: bool,
    pub prefs: DisplayPrefs,
}

pub struct DisplayPrefsStore {
    path: PathBuf,
    exists: bool,
    corrupt: bool,
    prefs: DisplayPrefs,
    window: Option<WindowState>,
    recent_files: Vec<String>,
    session: Option<SessionState>,
}

impl DisplayPrefsStore {
    pub fn load_in_dir(dir: PathBuf) -> Self {
        let path = dir.join(PREFERENCES_FILE);
        if !path.exists() {
            return Self {
                path,
                exists: false,
                corrupt: false,
                prefs: DisplayPrefs::default(),
                window: None,
                recent_files: Vec::new(),
                session: None,
            };
        }

        match fs::read_to_string(&path)
            .map_err(|e| format!("{e}"))
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).map_err(|e| format!("{e}")))
            .and_then(|value| {
                let obj = value
                    .as_object()
                    .ok_or_else(|| "preferences.json root must be an object".to_string())?;
                let has_display = DISPLAY_PREF_KEYS.iter().any(|k| obj.contains_key(*k));
                let prefs = if has_display {
                    serde_json::from_value::<DisplayPrefs>(value.clone())
                        .map_err(|e| format!("{e}"))?
                        .sanitize()
                } else {
                    DisplayPrefs::default()
                };
                let window = match obj.get("window") {
                    Some(v) if !v.is_null() => match serde_json::from_value::<WindowState>(v.clone()) {
                        Ok(ws) => Some(ws.sanitize()),
                        Err(err) => {
                            eprintln!(
                                "[leafmark] 無法載入視窗狀態 '{}'，已略過：{err}",
                                path.display()
                            );
                            None
                        }
                    },
                    _ => None,
                };
                let recent_files = match obj.get("recentFiles") {
                    Some(v) if !v.is_null() => {
                        match serde_json::from_value::<Vec<String>>(v.clone()) {
                            Ok(items) => sanitize_recent_files(items),
                            Err(err) => {
                                eprintln!(
                                    "[leafmark] 無法載入近期檔案清單 '{}'，已略過：{err}",
                                    path.display()
                                );
                                Vec::new()
                            }
                        }
                    }
                    _ => Vec::new(),
                };
                let session = match obj.get("session") {
                    Some(v) if !v.is_null() => {
                        match serde_json::from_value::<SessionState>(v.clone()) {
                            Ok(s) => Some(s),
                            Err(err) => {
                                eprintln!(
                                    "[leafmark] 無法載入上次頁籤狀態 '{}'，已略過：{err}",
                                    path.display()
                                );
                                None
                            }
                        }
                    }
                    _ => None,
                };
                Ok((has_display, prefs, window, recent_files, session))
            }) {
            Ok((has_display, prefs, window, recent_files, session)) => Self {
                path,
                exists: has_display,
                corrupt: false,
                prefs,
                window,
                recent_files,
                session,
            },
            Err(err) => {
                // Keep exists = true so frontend does not silently overwrite a corrupt file on boot,
                // and corrupt = true so background saves leave the damaged file untouched.
                eprintln!(
                    "[leafmark] 無法載入顯示偏好 '{}'，暫時使用預設值（保留原檔不覆蓋）：{err}",
                    path.display()
                );
                Self {
                    path,
                    exists: true,
                    corrupt: true,
                    prefs: DisplayPrefs::default(),
                    window: None,
                    recent_files: Vec::new(),
                    session: None,
                }
            }
        }
    }

    pub fn get(&self) -> DisplayPrefsResponse {
        DisplayPrefsResponse {
            exists: self.exists,
            prefs: self.prefs.clone(),
        }
    }

    pub fn get_window_state(&self) -> Option<WindowState> {
        self.window.clone()
    }

    pub fn get_recent_files(&self) -> Vec<String> {
        self.recent_files.clone()
    }

    pub fn get_session(&self) -> Option<SessionState> {
        self.session.clone()
    }

    fn write_file(
        &self,
        display: Option<&DisplayPrefs>,
        window: Option<&WindowState>,
        recent_files: &[String],
        session: Option<&SessionState>,
    ) -> Result<(), String> {
        let payload = PrefsFile {
            display: display.cloned(),
            window: window.cloned(),
            recent_files: recent_files.to_vec(),
            session: session.cloned(),
        };
        let bytes = serde_json::to_vec_pretty(&payload)
            .map_err(|e| format!("Failed to serialize display preferences: {e}"))?;
        atomic_write_bytes(&self.path, &bytes)
    }

    pub fn save(&mut self, incoming: DisplayPrefs) -> Result<DisplayPrefs, String> {
        let sanitized = incoming.sanitize();
        self.write_file(
            Some(&sanitized),
            self.window.as_ref(),
            &self.recent_files,
            self.session.as_ref(),
        )?;
        self.prefs = sanitized.clone();
        self.exists = true;
        self.corrupt = false;
        Ok(sanitized)
    }

    pub fn save_window_state(&mut self, ws: WindowState) -> Result<WindowState, String> {
        let sanitized = ws.sanitize();
        if self.corrupt {
            self.window = Some(sanitized.clone());
            return Ok(sanitized);
        }
        if self.window.as_ref() == Some(&sanitized) && self.path.exists() {
            return Ok(sanitized);
        }
        let display = if self.exists { Some(&self.prefs) } else { None };
        self.write_file(
            display,
            Some(&sanitized),
            &self.recent_files,
            self.session.as_ref(),
        )?;
        self.window = Some(sanitized.clone());
        Ok(sanitized)
    }

    pub fn record_recent_file(&mut self, path: &str) -> Result<Vec<String>, String> {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return Ok(self.recent_files.clone());
        }
        let target_key = recent_file_key(trimmed);
        let mut next = self.recent_files.clone();
        next.retain(|item| recent_file_key(item) != target_key);
        next.insert(0, trimmed.to_string());
        next.truncate(MAX_RECENT_FILES);

        if self.corrupt {
            self.recent_files = next.clone();
            return Ok(next);
        }
        let display = if self.exists { Some(&self.prefs) } else { None };
        self.write_file(display, self.window.as_ref(), &next, self.session.as_ref())?;
        self.recent_files = next.clone();
        Ok(next)
    }

    pub fn clear_recent_files(&mut self) -> Result<(), String> {
        if self.corrupt {
            self.recent_files.clear();
            return Ok(());
        }
        if self.recent_files.is_empty() && self.path.exists() {
            return Ok(());
        }
        let empty: Vec<String> = Vec::new();
        let display = if self.exists { Some(&self.prefs) } else { None };
        self.write_file(display, self.window.as_ref(), &empty, self.session.as_ref())?;
        self.recent_files = empty;
        Ok(())
    }

    pub fn save_session(&mut self, session: SessionState) -> Result<(), String> {
        let next = if session.open_files.is_empty() {
            None
        } else {
            Some(session)
        };
        if self.corrupt {
            self.session = next;
            return Ok(());
        }
        if self.session == next && self.path.exists() {
            return Ok(());
        }
        let display = if self.exists { Some(&self.prefs) } else { None };
        self.write_file(
            display,
            self.window.as_ref(),
            &self.recent_files,
            next.as_ref(),
        )?;
        self.session = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let path = std::env::temp_dir().join(format!("leafmark-prefs-{label}-{pid}-{seq}"));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn invalid_spacing_fields_do_not_discard_other_preferences() {
        let dir = TestDir::new("invalid-spacing");
        let path = dir.path.join(PREFERENCES_FILE);
        for invalid in ["null", r#""""#, r#""2""#, "true", "[]", "{}"] {
            let raw = format!(
                r#"{{
                    "editorLineHeight":{invalid}, "previewLineHeight":{invalid},
                    "previewParagraphSpacingEm":{invalid}, "zoom":130,
                    "recentFiles":["draft.md"],
                    "window":{{"x":1,"y":2,"width":1000,"height":720}},
                    "session":{{"openFiles":["draft.md"],"activeFile":"draft.md"}}
                }}"#
            );
            fs::write(&path, raw).unwrap();
            let store = DisplayPrefsStore::load_in_dir(dir.path.clone());
            assert!(!store.corrupt, "invalid spacing: {invalid}");
            assert_eq!(store.prefs, DisplayPrefs { zoom: 130, ..Default::default() });
            assert_eq!(store.recent_files, ["draft.md"]);
            assert_eq!(store.window.unwrap().width, 1000);
            assert_eq!(store.session.unwrap().active_file.as_deref(), Some("draft.md"));
        }
    }

    #[test]
    fn saves_and_reloads_display_prefs_in_dir() {
        let dir = TestDir::new("roundtrip");

        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let initial = store.get();
        assert!(!initial.exists);
        assert_eq!(initial.prefs, DisplayPrefs::default());

        let saved = store
            .save(DisplayPrefs {
                language: "ja".to_string(),
                word_wrap: false,
                scroll_sync: true,
                outline_open: true,
                show_toolbar: false,
                restore_session: false,
                zoom: 130,
                editor_font: "Cascadia Mono, monospace".to_string(),
                editor_font_size_px: 18,
                preview_font:
                    r#""Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif"#
                        .to_string(),
                preview_font_size_px: 20,
                ..DisplayPrefs::default()
            })
            .unwrap();
        assert_eq!(saved.language, "ja");
        assert!(!saved.word_wrap);
        assert!(saved.scroll_sync);
        assert!(saved.outline_open);
        assert!(!saved.show_toolbar);
        assert!(!saved.restore_session);
        assert_eq!(saved.zoom, 130);
        assert_eq!(saved.editor_font_size_px, 18);
        assert_eq!(
            saved.preview_font,
            r#""Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif"#
        );
        assert_eq!(saved.preview_font_size_px, 20);

        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let res = reloaded.get();
        assert!(res.exists);
        assert_eq!(res.prefs, saved);
    }

    #[test]
    fn sanitizes_zoom_font_sizes_and_rejects_css_injection_in_fonts() {
        let mut store = DisplayPrefsStore::load_in_dir(TestDir::new("sanitize").path.clone());

        let saved_low = store
            .save(DisplayPrefs {
                language: "fr".to_string(),
                word_wrap: true,
                scroll_sync: false,
                outline_open: false,
                show_toolbar: true,
                restore_session: true,
                zoom: 10,
                editor_font: "JetBrains Mono; background: red".to_string(),
                editor_font_size_px: 4,
                preview_font: "url(https://evil.example/a.woff2)".to_string(),
                preview_font_size_px: 8,
                ..DisplayPrefs::default()
            })
            .unwrap();
        assert_eq!(saved_low.language, DEFAULT_LANGUAGE);
        assert_eq!(saved_low.zoom, MIN_ZOOM);
        assert_eq!(saved_low.editor_font, "system");
        assert_eq!(saved_low.editor_font_size_px, MIN_FONT_SIZE_PX);
        assert_eq!(saved_low.preview_font, "system");
        assert_eq!(saved_low.preview_font_size_px, MIN_FONT_SIZE_PX);

        let saved_high = store
            .save(DisplayPrefs {
                language: "zh-CN".to_string(),
                word_wrap: false,
                scroll_sync: true,
                outline_open: false,
                show_toolbar: false,
                restore_session: true,
                zoom: 999,
                editor_font: r#""Noto Sans TC", "PingFang TC", sans-serif"#.to_string(),
                editor_font_size_px: 99,
                preview_font: "a".repeat(257),
                preview_font_size_px: 50,
                ..DisplayPrefs::default()
            })
            .unwrap();
        assert_eq!(saved_high.language, "zh-CN");
        assert_eq!(saved_high.zoom, MAX_ZOOM);
        assert_eq!(
            saved_high.editor_font,
            r#""Noto Sans TC", "PingFang TC", sans-serif"#
        );
        assert_eq!(saved_high.editor_font_size_px, MAX_FONT_SIZE_PX);
        assert_eq!(saved_high.preview_font, "system");
        assert_eq!(saved_high.preview_font_size_px, MAX_FONT_SIZE_PX);

        for bad in [
            "",
            "   ",
            "Arial { color: red }",
            "<script>alert(1)</script>",
            "Noto\nSans",
            "Noto\rSans",
            "O'Reilly",
            "\"unclosed",
            "\"nested 'quote'\"",
            "Arial /* comment */",
            "@import url(x)",
            "Arial !important",
            "C:\\Windows\\Fonts\\a.ttf",
            "URL(javascript:1)",
        ] {
            assert_eq!(sanitize_font_name(bad), "system", "input: {bad:?}");
        }
    }

    #[test]
    fn loads_legacy_preferences_without_font_size_fields() {
        let dir = TestDir::new("legacy");
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        fs::write(
            &prefs_path,
            br#"{"wordWrap":false,"zoom":120,"editorFont":"system","previewFont":"system"}"#,
        )
        .unwrap();

        let store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let res = store.get();
        assert!(res.exists);
        assert_eq!(res.prefs.language, DEFAULT_LANGUAGE);
        assert!(!res.prefs.word_wrap);
        assert!(res.prefs.scroll_sync);
        assert!(!res.prefs.outline_open);
        assert!(res.prefs.show_toolbar);
        assert!(res.prefs.restore_session);
        assert_eq!(res.prefs.zoom, 120);
        assert_eq!(res.prefs.editor_font_size_px, 14);
        assert_eq!(res.prefs.preview_font_size_px, 15);
    }

    #[test]
    fn default_scroll_sync_is_true_and_explicit_false_is_preserved() {
        assert!(DisplayPrefs::default().scroll_sync);

        let dir = TestDir::new("scroll-sync-explicit-false");
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        fs::write(&prefs_path, br#"{"scrollSync":false}"#).unwrap();

        let store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let res = store.get();
        assert!(res.exists);
        assert!(!res.prefs.scroll_sync);
    }

    #[test]
    fn handles_corrupt_preferences_json_without_panicking_or_overwriting() {
        let dir = TestDir::new("corrupt");
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        fs::write(&prefs_path, b"{ not valid json").unwrap();

        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let res = store.get();
        assert!(res.exists);
        assert_eq!(res.prefs, DisplayPrefs::default());
        assert_eq!(fs::read_to_string(&prefs_path).unwrap(), "{ not valid json");

        // Saving window state while corrupt must only update in-memory state.
        let ws = WindowState {
            x: 120,
            y: 80,
            width: 1280,
            height: 800,
            maximized: true,
        };
        let saved_ws = store.save_window_state(ws.clone()).unwrap();
        assert_eq!(saved_ws, ws);
        assert_eq!(store.get_window_state(), Some(ws.clone()));
        assert_eq!(fs::read_to_string(&prefs_path).unwrap(), "{ not valid json");

        // Explicit user save() replaces the corrupt file and clears corrupt mode.
        let prefs = DisplayPrefs {
            language: "zh-TW".to_string(),
            word_wrap: false,
            scroll_sync: false,
            outline_open: false,
            show_toolbar: false,
            restore_session: true,
            zoom: 115,
            editor_font: "system".to_string(),
            editor_font_size_px: 15,
            preview_font: "system".to_string(),
            preview_font_size_px: 16,
            ..DisplayPrefs::default()
        };
        store.save(prefs.clone()).unwrap();
        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded.get().exists);
        assert_eq!(reloaded.get().prefs, prefs);
        assert_eq!(reloaded.get_window_state(), Some(ws));
    }

    #[test]
    fn saves_and_reloads_window_state_with_size_clamp() {
        let dir = TestDir::new("winstate-roundtrip");

        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert_eq!(store.get_window_state(), None);

        let saved = store
            .save_window_state(WindowState {
                x: 120,
                y: 80,
                width: 300,
                height: 200,
                maximized: true,
            })
            .unwrap();
        assert_eq!(saved.width, MIN_WINDOW_WIDTH);
        assert_eq!(saved.height, MIN_WINDOW_HEIGHT);
        assert!(saved.maximized);

        // Display prefs must stay uninitialized so first-run localStorage migration is not blocked.
        assert!(!store.get().exists);

        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(!reloaded.get().exists);
        assert_eq!(reloaded.get_window_state(), Some(saved));

        // Upper clamp bound.
        let mut store = reloaded;
        let clamped_high = store
            .save_window_state(WindowState {
                x: -1920,
                y: 0,
                width: 99999,
                height: 50000,
                maximized: false,
            })
            .unwrap();
        assert_eq!(clamped_high.width, MAX_WINDOW_SIZE);
        assert_eq!(clamped_high.height, MAX_WINDOW_SIZE);
        assert_eq!(clamped_high.x, -1920);
        assert!(!clamped_high.maximized);
    }

    #[test]
    fn save_display_prefs_and_save_window_state_do_not_clobber_each_other() {
        let dir = TestDir::new("coexist");
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());

        let ws = WindowState {
            x: 200,
            y: 150,
            width: 1400,
            height: 900,
            maximized: false,
        };
        store.save_window_state(ws.clone()).unwrap();

        let prefs = DisplayPrefs {
            language: "en".to_string(),
            word_wrap: false,
            scroll_sync: true,
            outline_open: true,
            show_toolbar: true,
            restore_session: true,
            zoom: 125,
            editor_font: "Cascadia Mono, monospace".to_string(),
            editor_font_size_px: 16,
            preview_font: "system".to_string(),
            preview_font_size_px: 17,
            ..DisplayPrefs::default()
        };
        store.save(prefs.clone()).unwrap();

        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded.get().exists);
        assert_eq!(reloaded.get().prefs, prefs);
        assert_eq!(reloaded.get_window_state(), Some(ws));

        let updated_ws = WindowState {
            x: 240,
            y: 160,
            width: 1500,
            height: 920,
            maximized: true,
        };
        let mut store = reloaded;
        store.save_window_state(updated_ws.clone()).unwrap();

        let reloaded2 = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded2.get().exists);
        assert_eq!(reloaded2.get().prefs, prefs);
        assert_eq!(reloaded2.get_window_state(), Some(updated_ws));
    }

    #[test]
    fn saves_window_state_skips_redundant_write_when_unchanged() {
        let dir = TestDir::new("winstate-dedup");
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let ws = WindowState {
            x: 100,
            y: 100,
            width: 1280,
            height: 800,
            maximized: false,
        };
        store.save_window_state(ws.clone()).unwrap();
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        let original_bytes = fs::read(&prefs_path).unwrap();
        // Sentinel: write a trailing space; if save_window_state skips, file stays untouched.
        let mut marked = original_bytes.clone();
        marked.push(b' ');
        fs::write(&prefs_path, &marked).unwrap();

        store.save_window_state(ws).unwrap();
        assert_eq!(fs::read(&prefs_path).unwrap(), marked);
    }

    #[test]
    fn resolve_window_placement_handles_visible_offscreen_and_maximized() {
        let primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let secondary = MonitorRect {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        };

        // Visible on primary monitor keeps exact position, size, and maximized flag.
        let inside = WindowState {
            x: 120,
            y: 80,
            width: 1280,
            height: 800,
            maximized: true,
        };
        assert_eq!(
            resolve_window_placement(&inside, &[primary]),
            WindowPlacement {
                position: Some((120, 80)),
                width: 1280,
                height: 800,
                maximized: true,
            }
        );

        // Visible on secondary monitor keeps secondary coordinates.
        let on_secondary = WindowState {
            x: 2000,
            y: 100,
            width: 1200,
            height: 760,
            maximized: false,
        };
        assert_eq!(
            resolve_window_placement(&on_secondary, &[primary, secondary]),
            WindowPlacement {
                position: Some((2000, 100)),
                width: 1200,
                height: 760,
                maximized: false,
            }
        );

        // Secondary monitor unplugged + smaller primary screen: center (position: None) and clamp size.
        let small_primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1024,
            height: 720,
        };
        let unplugged = WindowState {
            x: 2000,
            y: 100,
            width: 1600,
            height: 900,
            maximized: true,
        };
        assert_eq!(
            resolve_window_placement(&unplugged, &[small_primary]),
            WindowPlacement {
                position: None,
                width: 1024,
                height: 720,
                maximized: true,
            }
        );

        // Windows minimized sentinel coordinates (-32000, -32000) fall back to centered.
        let minimized_sentinel = WindowState {
            x: -32000,
            y: -32000,
            width: 1280,
            height: 800,
            maximized: false,
        };
        assert_eq!(
            resolve_window_placement(&minimized_sentinel, &[primary]),
            WindowPlacement {
                position: None,
                width: 1280,
                height: 800,
                maximized: false,
            }
        );

        // Barely visible titlebar overlap below 80x32 threshold centers instead.
        let barely_visible = WindowState {
            x: 1850,
            y: 10,
            width: 1280,
            height: 800,
            maximized: false,
        };
        assert_eq!(
            resolve_window_placement(&barely_visible, &[primary]),
            WindowPlacement {
                position: None,
                width: 1280,
                height: 800,
                maximized: false,
            }
        );
    }

    #[test]
    fn recent_files_dedup_move_to_front_cap_and_clear() {
        let dir = TestDir::new("recent-files");
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(store.get_recent_files().is_empty());

        for i in 0..20 {
            let p = dir.path.join(format!("doc-{i}.md"));
            store.record_recent_file(&p.to_string_lossy()).unwrap();
        }
        let recent = store.get_recent_files();
        assert_eq!(recent.len(), MAX_RECENT_FILES);
        assert!(recent[0].ends_with("doc-19.md"));
        assert!(recent[14].ends_with("doc-5.md"));

        // Re-recording an existing entry moves it to front without duplicating.
        let existing = dir.path.join("doc-10.md").to_string_lossy().into_owned();
        let after = store.record_recent_file(&existing).unwrap();
        assert_eq!(after.len(), MAX_RECENT_FILES);
        assert_eq!(after[0], existing);
        assert_eq!(
            after.iter().filter(|p| p.ends_with("doc-10.md")).count(),
            1
        );

        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert_eq!(reloaded.get_recent_files(), after);

        let mut store = reloaded;
        store.clear_recent_files().unwrap();
        assert!(store.get_recent_files().is_empty());
        let reloaded2 = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded2.get_recent_files().is_empty());
    }

    #[test]
    fn session_and_recent_coexist_with_display_and_window_and_respect_corrupt() {
        let dir = TestDir::new("session-coexist");
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());

        let ws = WindowState {
            x: 50,
            y: 60,
            width: 1200,
            height: 780,
            maximized: false,
        };
        store.save_window_state(ws.clone()).unwrap();

        let prefs = DisplayPrefs {
            restore_session: false,
            zoom: 110,
            ..DisplayPrefs::default()
        };
        store.save(prefs.clone()).unwrap();

        let recent_path = dir.path.join("note.md").to_string_lossy().into_owned();
        store.record_recent_file(&recent_path).unwrap();

        let session = SessionState {
            open_files: vec![recent_path.clone()],
            active_file: Some(recent_path.clone()),
        };
        store.save_session(session.clone()).unwrap();

        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded.get().exists);
        assert_eq!(reloaded.get().prefs, prefs);
        assert_eq!(reloaded.get_window_state(), Some(ws.clone()));
        assert_eq!(reloaded.get_recent_files(), vec![recent_path.clone()]);
        assert_eq!(reloaded.get_session(), Some(session));

        // Corrupt file must NOT be overwritten by record_recent_file, clear_recent_files, or save_session.
        let corrupt_dir = TestDir::new("session-corrupt");
        let prefs_path = corrupt_dir.path.join(PREFERENCES_FILE);
        fs::write(&prefs_path, b"{{broken").unwrap();
        let mut cstore = DisplayPrefsStore::load_in_dir(corrupt_dir.path.clone());
        cstore.record_recent_file("/tmp/a.md").unwrap();
        cstore.save_session(SessionState {
            open_files: vec!["/tmp/a.md".to_string()],
            active_file: Some("/tmp/a.md".to_string()),
        }).unwrap();
        cstore.clear_recent_files().unwrap();
        assert_eq!(fs::read_to_string(&prefs_path).unwrap(), "{{broken");
    }

    #[test]
    fn save_empty_session_removes_session_field_from_preferences_json() {
        let dir = TestDir::new("session-clear");
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let file_path = dir.path.join("doc.md").to_string_lossy().into_owned();

        store
            .save_session(SessionState {
                open_files: vec![file_path.clone()],
                active_file: Some(file_path),
            })
            .unwrap();
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        assert!(fs::read_to_string(&prefs_path).unwrap().contains("\"session\""));

        store.save_session(SessionState::default()).unwrap();
        assert_eq!(store.get_session(), None);
        let raw = fs::read_to_string(&prefs_path).unwrap();
        assert!(!raw.contains("\"session\""), "unexpected session field: {raw}");

        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert_eq!(reloaded.get_session(), None);
    }

    #[test]
    fn language_roundtrip_legacy_default_and_invalid_fallback() {
        for lang in SUPPORTED_LANGUAGES {
            assert_eq!(sanitize_language(lang), *lang);
        }
        assert_eq!(sanitize_language("  zh-TW  "), "zh-TW");
        for bad in ["", "   ", "zh", "zh-tw", "en-US", "fr", "jp", "../en"] {
            assert_eq!(sanitize_language(bad), DEFAULT_LANGUAGE, "input: {bad:?}");
        }

        let dir = TestDir::new("lang-roundtrip");
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        for lang in SUPPORTED_LANGUAGES {
            let saved = store
                .save(DisplayPrefs {
                    language: (*lang).to_string(),
                    ..DisplayPrefs::default()
                })
                .unwrap();
            assert_eq!(saved.language, *lang);
            let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
            assert_eq!(reloaded.get().prefs.language, *lang);
        }

        // Invalid value in preferences.json falls back to "en".
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        fs::write(
            &prefs_path,
            br#"{"language":"klingon","wordWrap":true,"zoom":100}"#,
        )
        .unwrap();
        let reloaded_invalid = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded_invalid.get().exists);
        assert_eq!(reloaded_invalid.get().prefs.language, DEFAULT_LANGUAGE);
        assert_eq!(reloaded_invalid.get().prefs.zoom, 100);

        // File containing only language is recognized as having display prefs.
        fs::write(&prefs_path, br#"{"language":"ja"}"#).unwrap();
        let reloaded_only_lang = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded_only_lang.get().exists);
        assert_eq!(reloaded_only_lang.get().prefs.language, "ja");
    }

    #[test]
    fn folder_preferences_default_hidden_and_roundtrip() {
        let dir = TestDir::new("folder");
        let path = dir.path.join(PREFERENCES_FILE);
        fs::write(&path, br#"{"zoom":120}"#).unwrap();
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let mut prefs = store.get().prefs;
        assert!(!prefs.show_folder_sidebar);
        assert_eq!(prefs.last_folder_path, None);
        prefs.show_folder_sidebar = true;
        prefs.last_folder_path = Some("C:\\筆記".into());
        store.save(prefs.clone()).unwrap();
        assert_eq!(DisplayPrefsStore::load_in_dir(dir.path.clone()).get().prefs, prefs);
        fs::write(&path, br#"{"showFolderSidebar":true}"#).unwrap();
        assert!(DisplayPrefsStore::load_in_dir(dir.path.clone()).get().prefs.show_folder_sidebar);
    }

    #[test]
    fn spellcheck_defaults_off_and_loads_legacy_preferences() {
        assert!(!DisplayPrefs::default().spellcheck);
        let legacy: DisplayPrefs = serde_json::from_str(r#"{"wordWrap":false}"#).unwrap();
        assert!(!legacy.spellcheck);
        assert!(!legacy.word_wrap);
    }

    #[test]
    fn spellcheck_roundtrip_and_standalone_key() {
        let dir = TestDir::new("spellcheck");
        let path = dir.path.join(PREFERENCES_FILE);
        fs::write(&path, br#"{"spellcheck":true}"#).unwrap();
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(store.get().exists);
        assert!(store.get().prefs.spellcheck);
        for enabled in [false, true] {
            let mut prefs = store.get().prefs;
            prefs.spellcheck = enabled;
            store.save(prefs).unwrap();
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(json["spellcheck"], enabled);
            store = DisplayPrefsStore::load_in_dir(dir.path.clone());
            assert_eq!(store.get().prefs.spellcheck, enabled);
        }
    }

    #[test]
    fn show_toolbar_roundtrip_and_legacy_default() {
        let dir = TestDir::new("show-toolbar");
        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(store.get().prefs.show_toolbar);

        let saved = store
            .save(DisplayPrefs {
                show_toolbar: false,
                ..DisplayPrefs::default()
            })
            .unwrap();
        assert!(!saved.show_toolbar);

        let reloaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded.get().exists);
        assert!(!reloaded.get().prefs.show_toolbar);

        // File containing only showToolbar is recognized as having display prefs.
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        fs::write(&prefs_path, br#"{"showToolbar":false}"#).unwrap();
        let reloaded_only_tb = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded_only_tb.get().exists);
        assert!(!reloaded_only_tb.get().prefs.show_toolbar);

        // Legacy file without showToolbar defaults to true.
        fs::write(&prefs_path, br#"{"wordWrap":true,"zoom":100}"#).unwrap();
        let reloaded_legacy = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(reloaded_legacy.get().exists);
        assert!(reloaded_legacy.get().prefs.show_toolbar);
    }

    #[test]
    fn spacing_prefs_defaults_clamp_non_finite_and_legacy_json() {
        let defaults = DisplayPrefs::default();
        assert!((defaults.editor_line_height - 1.65).abs() < f64::EPSILON);
        assert!((defaults.preview_line_height - 1.7).abs() < f64::EPSILON);
        assert!((defaults.preview_paragraph_spacing_em - 0.7).abs() < f64::EPSILON);

        let clamped_low = DisplayPrefs {
            editor_line_height: 0.2,
            preview_line_height: -3.0,
            preview_paragraph_spacing_em: 0.0,
            ..DisplayPrefs::default()
        }
        .sanitize();
        assert!((clamped_low.editor_line_height - 1.1).abs() < f64::EPSILON);
        assert!((clamped_low.preview_line_height - 1.1).abs() < f64::EPSILON);
        assert!((clamped_low.preview_paragraph_spacing_em - 0.2).abs() < f64::EPSILON);

        let clamped_high = DisplayPrefs {
            editor_line_height: 9.9,
            preview_line_height: 5.0,
            preview_paragraph_spacing_em: 10.0,
            ..DisplayPrefs::default()
        }
        .sanitize();
        assert!((clamped_high.editor_line_height - 2.5).abs() < f64::EPSILON);
        assert!((clamped_high.preview_line_height - 2.5).abs() < f64::EPSILON);
        assert!((clamped_high.preview_paragraph_spacing_em - 2.5).abs() < f64::EPSILON);

        let non_finite = DisplayPrefs {
            editor_line_height: f64::NAN,
            preview_line_height: f64::INFINITY,
            preview_paragraph_spacing_em: f64::NEG_INFINITY,
            ..DisplayPrefs::default()
        }
        .sanitize();
        assert!((non_finite.editor_line_height - 1.65).abs() < f64::EPSILON);
        assert!((non_finite.preview_line_height - 1.7).abs() < f64::EPSILON);
        assert!((non_finite.preview_paragraph_spacing_em - 0.7).abs() < f64::EPSILON);

        let legacy: DisplayPrefs = serde_json::from_str(r#"{"wordWrap":true,"zoom":100}"#).unwrap();
        assert!((legacy.editor_line_height - 1.65).abs() < f64::EPSILON);
        assert!((legacy.preview_line_height - 1.7).abs() < f64::EPSILON);
        assert!((legacy.preview_paragraph_spacing_em - 0.7).abs() < f64::EPSILON);

        let dir = TestDir::new("spacing-roundtrip");
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        fs::write(&prefs_path, br#"{"editorLineHeight":2.0}"#).unwrap();
        let loaded = DisplayPrefsStore::load_in_dir(dir.path.clone());
        assert!(loaded.get().exists);
        assert!((loaded.get().prefs.editor_line_height - 2.0).abs() < f64::EPSILON);
        assert!((loaded.get().prefs.preview_line_height - 1.7).abs() < f64::EPSILON);
        assert!((loaded.get().prefs.preview_paragraph_spacing_em - 0.7).abs() < f64::EPSILON);
    }
}
