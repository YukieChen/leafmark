//! Persistent display preferences stored in `<app_data_dir>/preferences.json`.

use crate::core::export::validate_css_font_family;
use crate::core::storage::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const PREFERENCES_FILE: &str = "preferences.json";
pub const DEFAULT_FONT_VALUE: &str = "system";
pub const MIN_ZOOM: u16 = 70;
pub const MAX_ZOOM: u16 = 220;
pub const MIN_FONT_SIZE_PX: u16 = 11;
pub const MAX_FONT_SIZE_PX: u16 = 28;

fn default_word_wrap() -> bool {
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplayPrefs {
    pub word_wrap: bool,
    pub zoom: u16,
    pub editor_font: String,
    pub editor_font_size_px: u16,
    pub preview_font: String,
    pub preview_font_size_px: u16,
}

impl Default for DisplayPrefs {
    fn default() -> Self {
        Self {
            word_wrap: default_word_wrap(),
            zoom: default_zoom(),
            editor_font: default_font(),
            editor_font_size_px: default_editor_font_size_px(),
            preview_font: default_font(),
            preview_font_size_px: default_preview_font_size_px(),
        }
    }
}

impl DisplayPrefs {
    pub fn sanitize(mut self) -> Self {
        self.zoom = self.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.editor_font = sanitize_font_name(&self.editor_font);
        self.editor_font_size_px = self
            .editor_font_size_px
            .clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        self.preview_font = sanitize_font_name(&self.preview_font);
        self.preview_font_size_px = self
            .preview_font_size_px
            .clamp(MIN_FONT_SIZE_PX, MAX_FONT_SIZE_PX);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DisplayPrefsResponse {
    pub exists: bool,
    pub prefs: DisplayPrefs,
}

pub struct DisplayPrefsStore {
    path: PathBuf,
    exists: bool,
    prefs: DisplayPrefs,
}

impl DisplayPrefsStore {
    pub fn load_in_dir(dir: PathBuf) -> Self {
        let path = dir.join(PREFERENCES_FILE);
        if !path.exists() {
            return Self {
                path,
                exists: false,
                prefs: DisplayPrefs::default(),
            };
        }

        match fs::read_to_string(&path)
            .map_err(|e| format!("{e}"))
            .and_then(|raw| serde_json::from_str::<DisplayPrefs>(&raw).map_err(|e| format!("{e}")))
        {
            Ok(parsed) => Self {
                path,
                exists: true,
                prefs: parsed.sanitize(),
            },
            Err(err) => {
                // Keep exists = true so frontend does not silently overwrite a corrupt file on boot.
                eprintln!(
                    "[leafmark] 無法載入顯示偏好 '{}'，暫時使用預設值（保留原檔不覆蓋）：{err}",
                    path.display()
                );
                Self {
                    path,
                    exists: true,
                    prefs: DisplayPrefs::default(),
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

    pub fn save(&mut self, incoming: DisplayPrefs) -> Result<DisplayPrefs, String> {
        let sanitized = incoming.sanitize();
        let bytes = serde_json::to_vec_pretty(&sanitized)
            .map_err(|e| format!("Failed to serialize display preferences: {e}"))?;
        atomic_write_bytes(&self.path, &bytes)?;
        self.prefs = sanitized.clone();
        self.exists = true;
        Ok(sanitized)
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
    fn saves_and_reloads_display_prefs_in_dir() {
        let dir = TestDir::new("roundtrip");

        let mut store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let initial = store.get();
        assert!(!initial.exists);
        assert_eq!(initial.prefs, DisplayPrefs::default());

        let saved = store
            .save(DisplayPrefs {
                word_wrap: false,
                zoom: 130,
                editor_font: "Cascadia Mono, monospace".to_string(),
                editor_font_size_px: 18,
                preview_font:
                    r#""Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif"#
                        .to_string(),
                preview_font_size_px: 20,
            })
            .unwrap();
        assert!(!saved.word_wrap);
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
                word_wrap: true,
                zoom: 10,
                editor_font: "JetBrains Mono; background: red".to_string(),
                editor_font_size_px: 4,
                preview_font: "url(https://evil.example/a.woff2)".to_string(),
                preview_font_size_px: 8,
            })
            .unwrap();
        assert_eq!(saved_low.zoom, MIN_ZOOM);
        assert_eq!(saved_low.editor_font, "system");
        assert_eq!(saved_low.editor_font_size_px, MIN_FONT_SIZE_PX);
        assert_eq!(saved_low.preview_font, "system");
        assert_eq!(saved_low.preview_font_size_px, MIN_FONT_SIZE_PX);

        let saved_high = store
            .save(DisplayPrefs {
                word_wrap: false,
                zoom: 999,
                editor_font: r#""Noto Sans TC", "PingFang TC", sans-serif"#.to_string(),
                editor_font_size_px: 99,
                preview_font: "a".repeat(257),
                preview_font_size_px: 50,
            })
            .unwrap();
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
        assert!(!res.prefs.word_wrap);
        assert_eq!(res.prefs.zoom, 120);
        assert_eq!(res.prefs.editor_font_size_px, 14);
        assert_eq!(res.prefs.preview_font_size_px, 15);
    }

    #[test]
    fn handles_corrupt_preferences_json_without_panicking_or_overwriting() {
        let dir = TestDir::new("corrupt");
        let prefs_path = dir.path.join(PREFERENCES_FILE);
        fs::write(&prefs_path, b"{ not valid json").unwrap();

        let store = DisplayPrefsStore::load_in_dir(dir.path.clone());
        let res = store.get();
        assert!(res.exists);
        assert_eq!(res.prefs, DisplayPrefs::default());
        assert_eq!(fs::read_to_string(&prefs_path).unwrap(), "{ not valid json");
    }
}
