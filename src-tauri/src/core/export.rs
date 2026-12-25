//! Export styles, print-isolated CSS/HTML generation, and headless Chromium/Edge PDF export.
//! Never inherits the screen dark editor theme; all colors come strictly from validated `ExportStyle`.

use crate::core::markdown::render_markdown_safe;
use crate::core::syntax::escape_html;
use crate::core::theme::validate_css_hex;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const BUILTIN_SCREEN_COLOR_ID: &str = "builtin-screen-color";
pub const BUILTIN_PRINT_BW_ID: &str = "builtin-print-bw";

pub const MIN_FONT_SIZE_PT: f32 = 8.0;
pub const MAX_FONT_SIZE_PT: f32 = 24.0;
pub const MIN_LINE_HEIGHT: f32 = 1.1;
pub const MAX_LINE_HEIGHT: f32 = 2.5;
pub const MIN_MARGIN_MM: f32 = 5.0;
pub const MAX_MARGIN_MM: f32 = 40.0;

const PDF_EXPORT_TIMEOUT: Duration = Duration::from_secs(30);
const PDF_POLL_INTERVAL: Duration = Duration::from_millis(50);
const MAX_STDERR_CAPTURE_BYTES: usize = 16 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExportStyle {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub page_background: String,
    pub text_color: String,
    pub h1_color: String,
    pub h2_color: String,
    pub h3_color: String,
    pub link_color: String,
    pub code_bg: String,
    pub code_text: String,
    pub code_border: String,
    pub blockquote_border: String,
    pub blockquote_text: String,
    pub font_size_pt: f32,
    pub line_height: f32,
    pub margin_mm: f32,
    pub grayscale_print: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportStylesSnapshot {
    pub styles: Vec<ExportStyle>,
    pub active_style_id: String,
    pub print_style_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintDocument {
    pub html: String,
    pub css: String,
}

/// Built-in style: white paper, vivid blue H1, clean color headings & code background.
pub fn builtin_screen_color_style() -> ExportStyle {
    ExportStyle {
        id: BUILTIN_SCREEN_COLOR_ID.to_string(),
        name: "螢幕閱讀（彩色標題）".to_string(),
        builtin: true,
        page_background: "#ffffff".to_string(),
        text_color: "#1f2937".to_string(),
        h1_color: "#1d4ed8".to_string(),
        h2_color: "#2563eb".to_string(),
        h3_color: "#0369a1".to_string(),
        link_color: "#1d4ed8".to_string(),
        code_bg: "#f3f4f6".to_string(),
        code_text: "#111827".to_string(),
        code_border: "#d1d5db".to_string(),
        blockquote_border: "#93c5fd".to_string(),
        blockquote_text: "#374151".to_string(),
        font_size_pt: 11.0,
        line_height: 1.65,
        margin_mm: 16.0,
        grayscale_print: false,
    }
}

/// Built-in style: pure white background, pure black text, zero fill backgrounds (toner-saving).
pub fn builtin_print_bw_style() -> ExportStyle {
    ExportStyle {
        id: BUILTIN_PRINT_BW_ID.to_string(),
        name: "黑白列印（省碳粉）".to_string(),
        builtin: true,
        page_background: "#ffffff".to_string(),
        text_color: "#000000".to_string(),
        h1_color: "#000000".to_string(),
        h2_color: "#000000".to_string(),
        h3_color: "#000000".to_string(),
        link_color: "#000000".to_string(),
        code_bg: "#ffffff".to_string(),
        code_text: "#000000".to_string(),
        code_border: "#444444".to_string(),
        blockquote_border: "#444444".to_string(),
        blockquote_text: "#000000".to_string(),
        font_size_pt: 11.0,
        line_height: 1.65,
        margin_mm: 16.0,
        grayscale_print: true,
    }
}

pub fn is_builtin_style_id(id: &str) -> bool {
    id == BUILTIN_SCREEN_COLOR_ID || id == BUILTIN_PRINT_BW_ID
}

fn require_hex(field: &str, raw: &str) -> Result<String, String> {
    validate_css_hex(raw)
        .ok_or_else(|| format!("匯出樣式欄位 '{field}' 不是合法的 CSS hex 顏色：{raw}"))
}

fn require_range(field: &str, value: f32, min: f32, max: f32) -> Result<f32, String> {
    if !value.is_finite() || value < min || value > max {
        return Err(format!(
            "匯出樣式欄位 '{field}' 超出安全範圍（{min}..={max}）：{value}"
        ));
    }
    Ok(value)
}

/// Validates and normalizes an `ExportStyle`, rejecting CSS injection payloads and out-of-range metrics.
pub fn validate_export_style(style: &ExportStyle) -> Result<ExportStyle, String> {
    let name = style.name.trim();
    if name.is_empty() {
        return Err("匯出樣式名稱不可為空白".to_string());
    }

    Ok(ExportStyle {
        id: style.id.trim().to_string(),
        name: name.to_string(),
        builtin: style.builtin,
        page_background: require_hex("pageBackground", &style.page_background)?,
        text_color: require_hex("textColor", &style.text_color)?,
        h1_color: require_hex("h1Color", &style.h1_color)?,
        h2_color: require_hex("h2Color", &style.h2_color)?,
        h3_color: require_hex("h3Color", &style.h3_color)?,
        link_color: require_hex("linkColor", &style.link_color)?,
        code_bg: require_hex("codeBg", &style.code_bg)?,
        code_text: require_hex("codeText", &style.code_text)?,
        code_border: require_hex("codeBorder", &style.code_border)?,
        blockquote_border: require_hex("blockquoteBorder", &style.blockquote_border)?,
        blockquote_text: require_hex("blockquoteText", &style.blockquote_text)?,
        font_size_pt: require_range(
            "fontSizePt",
            style.font_size_pt,
            MIN_FONT_SIZE_PT,
            MAX_FONT_SIZE_PT,
        )?,
        line_height: require_range(
            "lineHeight",
            style.line_height,
            MIN_LINE_HEIGHT,
            MAX_LINE_HEIGHT,
        )?,
        margin_mm: require_range("marginMm", style.margin_mm, MIN_MARGIN_MM, MAX_MARGIN_MM)?,
        grayscale_print: style.grayscale_print,
    })
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedExportStyles {
    active_style_id: Option<String>,
    print_style_id: Option<String>,
    custom_styles: Vec<ExportStyle>,
}

/// Persistent store for built-in and user-defined PDF/print export styles.
pub struct ExportStyleStore {
    path: PathBuf,
    active_style_id: String,
    print_style_id: String,
    custom_styles: Vec<ExportStyle>,
}

impl ExportStyleStore {
    pub fn default_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("leafmark")
    }

    pub fn load_default() -> Self {
        Self::load_from_dir(Self::default_dir())
    }

    pub fn load_from_dir(dir: PathBuf) -> Self {
        let path = dir.join("export_styles.json");
        let persisted = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedExportStyles>(&s).ok())
            .unwrap_or_default();

        let custom_styles: Vec<ExportStyle> = persisted
            .custom_styles
            .into_iter()
            .filter(|s| !is_builtin_style_id(&s.id))
            .filter_map(|mut s| {
                s.builtin = false;
                validate_export_style(&s).ok()
            })
            .collect();

        let mut store = Self {
            path,
            active_style_id: persisted
                .active_style_id
                .unwrap_or_else(|| BUILTIN_SCREEN_COLOR_ID.to_string()),
            print_style_id: persisted
                .print_style_id
                .unwrap_or_else(|| BUILTIN_PRINT_BW_ID.to_string()),
            custom_styles,
        };

        if store.get_style(&store.active_style_id).is_none() {
            store.active_style_id = BUILTIN_SCREEN_COLOR_ID.to_string();
        }
        if store.get_style(&store.print_style_id).is_none() {
            store.print_style_id = BUILTIN_PRINT_BW_ID.to_string();
        }
        store
    }

    fn persist(&self) -> Result<(), String> {
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create export styles dir '{}': {e}",
                parent.display()
            )
        })?;

        let state = PersistedExportStyles {
            active_style_id: Some(self.active_style_id.clone()),
            print_style_id: Some(self.print_style_id.clone()),
            custom_styles: self.custom_styles.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|e| format!("Failed to serialize export styles: {e}"))?;

        atomic_write_bytes(&self.path, &bytes)
    }

    pub fn list_styles(&self) -> ExportStylesSnapshot {
        let mut styles = Vec::with_capacity(2 + self.custom_styles.len());
        styles.push(builtin_screen_color_style());
        styles.push(builtin_print_bw_style());
        styles.extend(self.custom_styles.iter().cloned());
        ExportStylesSnapshot {
            styles,
            active_style_id: self.active_style_id.clone(),
            print_style_id: self.print_style_id.clone(),
        }
    }

    pub fn get_style(&self, id: &str) -> Option<ExportStyle> {
        match id {
            BUILTIN_SCREEN_COLOR_ID => Some(builtin_screen_color_style()),
            BUILTIN_PRINT_BW_ID => Some(builtin_print_bw_style()),
            _ => self.custom_styles.iter().find(|s| s.id == id).cloned(),
        }
    }

    pub fn active_style(&self) -> ExportStyle {
        self.get_style(&self.active_style_id)
            .unwrap_or_else(builtin_screen_color_style)
    }

    pub fn print_style(&self) -> ExportStyle {
        self.get_style(&self.print_style_id)
            .unwrap_or_else(builtin_print_bw_style)
    }

    fn allocate_custom_id(&self) -> String {
        let pid = std::process::id();
        loop {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = format!("custom-{pid}-{seq}");
            if !self.custom_styles.iter().any(|s| s.id == candidate) {
                return candidate;
            }
        }
    }

    /// Creates or updates a custom export style. Built-in IDs cannot be overwritten.
    pub fn save_custom_style(&mut self, style: ExportStyle) -> Result<ExportStyle, String> {
        let mut validated = validate_export_style(&style)?;
        if is_builtin_style_id(&validated.id) {
            return Err("內建匯出樣式不可覆寫，請另存為自訂樣式".to_string());
        }
        validated.builtin = false;
        if validated.id.is_empty() {
            validated.id = self.allocate_custom_id();
        } else if !validated
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("自訂樣式 ID 僅允許英數字、連字號與底線".to_string());
        }

        if let Some(existing) = self.custom_styles.iter_mut().find(|s| s.id == validated.id) {
            *existing = validated.clone();
        } else {
            self.custom_styles.push(validated.clone());
        }

        self.persist()?;
        Ok(validated)
    }

    /// Deletes a custom export style. Falls back to built-in defaults if the deleted style was active.
    pub fn delete_custom_style(&mut self, id: &str) -> Result<ExportStylesSnapshot, String> {
        if is_builtin_style_id(id) {
            return Err("內建匯出樣式無法刪除".to_string());
        }
        let before = self.custom_styles.len();
        self.custom_styles.retain(|s| s.id != id);
        if self.custom_styles.len() == before {
            return Err(format!("找不到要刪除的匯出樣式：{id}"));
        }

        if self.active_style_id == id {
            self.active_style_id = BUILTIN_SCREEN_COLOR_ID.to_string();
        }
        if self.print_style_id == id {
            self.print_style_id = BUILTIN_PRINT_BW_ID.to_string();
        }
        self.persist()?;
        Ok(self.list_styles())
    }

    pub fn set_active_style(&mut self, id: &str) -> Result<ExportStyle, String> {
        let style = self
            .get_style(id)
            .ok_or_else(|| format!("找不到匯出樣式：{id}"))?;
        self.active_style_id = style.id.clone();
        self.persist()?;
        Ok(style)
    }
}

/// Generates print-ready CSS from a validated `ExportStyle`.
/// When `scope` is `Some("#print-sheet")`, rules are scoped to that container for WebView `@media print`.
pub fn build_export_css(style: &ExportStyle, scope: Option<&str>) -> Result<String, String> {
    let s = validate_export_style(style)?;
    let root = scope.unwrap_or("body");
    let sel = |sub: &str| format!("{root} {sub}");

    let (page_bg, text_color, h1_color, h2_color, h3_color, link_color) = if s.grayscale_print {
        (
            "#ffffff",
            "#000000",
            "#000000",
            "#000000",
            "#000000",
            "#000000",
        )
    } else {
        (
            s.page_background.as_str(),
            s.text_color.as_str(),
            s.h1_color.as_str(),
            s.h2_color.as_str(),
            s.h3_color.as_str(),
            s.link_color.as_str(),
        )
    };

    let (code_bg, code_text, code_border, bq_border, bq_text, table_head_bg) =
        if s.grayscale_print {
            (
                "#ffffff",
                "#000000",
                "#444444",
                "#444444",
                "#000000",
                "transparent",
            )
        } else {
            (
                s.code_bg.as_str(),
                s.code_text.as_str(),
                s.code_border.as_str(),
                s.blockquote_border.as_str(),
                s.blockquote_text.as_str(),
                s.code_bg.as_str(),
            )
        };

    let color_adjust = if s.grayscale_print {
        "economy"
    } else {
        "exact"
    };

    let tok_rules = if s.grayscale_print {
        format!(
            r#"{} {{
  color: #000000 !important;
  background: transparent !important;
  font-style: normal;
}}
{} {{
  font-weight: 700;
}}"#,
            sel("[class^=\"tok-\"]"),
            format!("{}, {}", sel(".tok-keyword"), sel(".tok-heading")),
        )
    } else {
        format!(
            r#"{comment} {{ color: #6b7280; font-style: italic; }}
{string} {{ color: #065f46; }}
{keyword} {{ color: #b91c1c; font-weight: 600; }}
{func} {{ color: #6d28d9; }}
{num} {{ color: #1d4ed8; }}
{typ} {{ color: #b45309; }}
{var} {{ color: {code_text}; }}
{op} {{ color: #b91c1c; }}
{tag} {{ color: #047857; }}
{attr} {{ color: #1d4ed8; }}
{prop} {{ color: #0369a1; }}"#,
            comment = sel(".tok-comment"),
            string = sel(".tok-string"),
            keyword = sel(".tok-keyword"),
            func = sel(".tok-function"),
            num = sel(".tok-number"),
            typ = sel(".tok-type"),
            var = sel(".tok-variable"),
            code_text = code_text,
            op = sel(".tok-operator"),
            tag = sel(".tok-tag"),
            attr = sel(".tok-attr"),
            prop = sel(".tok-prop"),
        )
    };

    let standalone_reset = if scope.is_none() {
        format!(
            r#"html, body {{
  margin: 0;
  padding: 0;
  background: {page_bg};
  color: {text_color};
}}
* {{
  box-sizing: border-box;
}}
"#
        )
    } else {
        String::new()
    };

    let css = format!(
        r#"@page {{
  size: A4;
  margin: {margin_mm:.2}mm;
}}
{standalone_reset}{root} {{
  background: {page_bg};
  color: {text_color};
  font-family: "Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif;
  font-size: {font_size_pt:.2}pt;
  line-height: {line_height:.2};
  word-wrap: break-word;
  print-color-adjust: {color_adjust};
  -webkit-print-color-adjust: {color_adjust};
}}
{h1}, {h2}, {h3}, {h4}, {h5}, {h6} {{
  font-weight: 700;
  line-height: 1.3;
  margin: 1.2em 0 0.5em;
  break-after: avoid;
  page-break-after: avoid;
}}
{h1} {{
  font-size: 1.85em;
  color: {h1_color};
  padding-bottom: 0.25em;
  border-bottom: 1.5px solid {h1_color};
}}
{h2} {{
  font-size: 1.45em;
  color: {h2_color};
  padding-bottom: 0.15em;
  border-bottom: 1px solid {code_border};
}}
{h3} {{
  font-size: 1.2em;
  color: {h3_color};
}}
{h4}, {h5}, {h6} {{
  font-size: 1.05em;
  color: {h3_color};
}}
{p} {{
  margin: 0.6em 0;
}}
{a} {{
  color: {link_color};
  text-decoration: underline;
}}
{ul}, {ol} {{
  margin: 0.5em 0;
  padding-left: 1.6em;
}}
{li} {{
  margin: 0.2em 0;
}}
{blockquote} {{
  margin: 0.8em 0;
  padding: 0.4em 0.9em;
  border-left: 3px solid {bq_border};
  background: transparent;
  color: {bq_text};
  break-inside: avoid;
  page-break-inside: avoid;
}}
{code} {{
  font-family: "Cascadia Code", "Consolas", "JetBrains Mono", "SFMono-Regular", Menlo, monospace;
  font-size: 0.9em;
  background: {code_bg};
  color: {code_text};
  padding: 0.1em 0.3em;
  border: 1px solid {code_border};
  border-radius: 3px;
}}
{pre} {{
  background: {code_bg};
  color: {code_text};
  border: 1px solid {code_border};
  border-radius: 4px;
  padding: 0.75em 0.9em;
  overflow-x: auto;
  white-space: pre-wrap;
  word-break: break-word;
  break-inside: avoid;
  page-break-inside: avoid;
}}
{pre_code} {{
  border: none;
  padding: 0;
  background: transparent;
}}
{table} {{
  width: 100%;
  border-collapse: collapse;
  margin: 0.9em 0;
  font-size: 0.95em;
}}
{thead} {{
  display: table-header-group;
}}
{tr} {{
  break-inside: avoid;
  page-break-inside: avoid;
}}
{th}, {td} {{
  border: 1px solid {code_border};
  padding: 0.45em 0.65em;
  text-align: left;
  background: transparent;
}}
{th} {{
  background: {table_head_bg};
  font-weight: 700;
}}
{hr} {{
  border: none;
  border-top: 1px solid {code_border};
  margin: 1.2em 0;
}}
{img} {{
  max-width: 100%;
  height: auto;
}}
{tok_rules}
"#,
        margin_mm = s.margin_mm,
        font_size_pt = s.font_size_pt,
        line_height = s.line_height,
        h1 = sel("h1"),
        h2 = sel("h2"),
        h3 = sel("h3"),
        h4 = sel("h4"),
        h5 = sel("h5"),
        h6 = sel("h6"),
        p = sel("p"),
        a = sel("a"),
        ul = sel("ul"),
        ol = sel("ol"),
        li = sel("li"),
        blockquote = sel("blockquote"),
        code = sel("code"),
        pre = sel("pre"),
        pre_code = sel("pre code"),
        table = sel("table"),
        thead = sel("thead"),
        tr = sel("tr"),
        th = sel("th"),
        td = sel("td"),
        hr = sel("hr"),
        img = sel("img"),
    );

    Ok(css)
}

/// Builds a standalone, XSS-safe, print-ready HTML document for headless PDF rendering.
pub fn build_export_html(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
) -> Result<String, String> {
    let css = build_export_css(style, None)?;
    let safe_title = escape_html(title);
    let safe_body = render_markdown_safe(markdown);

    Ok(format!(
        r#"<!DOCTYPE html>
<html lang="zh-Hant">
<head>
  <meta charset="UTF-8" />
  <title>{safe_title}</title>
  <style>
{css}
  </style>
</head>
<body>
  <article class="export-document">
{safe_body}
  </article>
</body>
</html>
"#
    ))
}

/// Builds scoped HTML & CSS for in-app `@media print` isolated printing.
pub fn build_print_document(
    _title: &str,
    markdown: &str,
    style: &ExportStyle,
) -> Result<PrintDocument, String> {
    let css = build_export_css(style, Some("#print-sheet"))?;
    let html = render_markdown_safe(markdown);
    Ok(PrintDocument { html, css })
}

struct TempExportGuard {
    html_path: PathBuf,
    pdf_path: PathBuf,
    profile_dir: PathBuf,
}

impl Drop for TempExportGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.html_path);
        let _ = fs::remove_file(&self.pdf_path);
        for attempt in 0..5 {
            if fs::remove_dir_all(&self.profile_dir).is_ok() || !self.profile_dir.exists() {
                break;
            }
            if attempt < 4 {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn find_in_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Discovers an installed Chromium/Edge executable for headless PDF generation.
pub fn discover_browser_binary() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let fixed_candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        for path in fixed_candidates {
            let p = PathBuf::from(path);
            if p.is_file() {
                return Some(p);
            }
        }
        return find_in_path(&["msedge.exe", "msedge", "chrome.exe", "chrome"]);
    }

    #[cfg(not(windows))]
    {
        find_in_path(&[
            "chromium",
            "chromium-browser",
            "google-chrome",
            "microsoft-edge",
        ])
    }
}

fn path_to_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 16);
    if raw.starts_with('/') {
        encoded.push_str("file://");
    } else {
        encoded.push_str("file:///");
    }
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                encoded.push(b as char);
            }
            _ => {
                encoded.push_str(&format!("%{b:02X}"));
            }
        }
    }
    encoded
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create directory '{}': {e}", parent.display()))?;

    let pid = std::process::id();
    let (tmp_path, mut tmp_file) = (|| -> Result<(PathBuf, fs::File), String> {
        for _ in 0..64 {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!(".leafmark-export-{pid}-{seq}.tmp"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => return Ok((candidate, file)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "Failed to create temp file in '{}': {e}",
                        parent.display()
                    ));
                }
            }
        }
        Err("Failed to allocate unique temporary file".to_string())
    })()?;

    let write_res = (|| -> std::io::Result<()> {
        tmp_file.write_all(bytes)?;
        tmp_file.flush()?;
        tmp_file.sync_all()?;
        Ok(())
    })();
    drop(tmp_file);

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to write output file '{}': {e}",
            path.display()
        ));
    }

    if let Err(e) = crate::core::storage::rename_atomic(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to atomically replace '{}': {e}",
            path.display()
        ));
    }

    Ok(())
}

fn drain_stderr_capped(mut stderr: ChildStderr, max_bytes: usize) -> String {
    let mut captured = Vec::with_capacity(max_bytes.min(4096));
    let mut buf = [0u8; 4096];
    loop {
        match stderr.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if captured.len() < max_bytes {
                    let keep = n.min(max_bytes - captured.len());
                    captured.extend_from_slice(&buf[..keep]);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&captured).trim().to_string()
}

fn join_stderr(handle: Option<std::thread::JoinHandle<String>>) -> String {
    handle.and_then(|h| h.join().ok()).unwrap_or_default()
}

/// Renders Markdown to a PDF file using an installed headless Chromium/Edge binary.
/// All temporary HTML/PDF/profile artifacts are guaranteed to be deleted via RAII guard.
pub fn export_markdown_to_pdf(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    output_path: &Path,
) -> Result<(), String> {
    let browser = discover_browser_binary().ok_or_else(|| {
        "BROWSER_NOT_FOUND: 找不到系統內建的 Microsoft Edge 或 Chrome/Chromium。請改用「列印 (Ctrl+P)」並選擇「另存為 PDF」（已套用白底匯出樣式）。".to_string()
    })?;

    let html = build_export_html(title, markdown, style)?;

    let pid = std::process::id();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_root = std::env::temp_dir();
    let guard = TempExportGuard {
        html_path: tmp_root.join(format!("leafmark-pdf-{pid}-{seq}.html")),
        pdf_path: tmp_root.join(format!("leafmark-pdf-{pid}-{seq}.pdf")),
        profile_dir: tmp_root.join(format!("leafmark-pdf-profile-{pid}-{seq}")),
    };

    fs::create_dir_all(&guard.profile_dir)
        .map_err(|e| format!("Failed to create temp browser profile dir: {e}"))?;
    fs::write(&guard.html_path, html.as_bytes())
        .map_err(|e| format!("Failed to write temp export HTML: {e}"))?;

    let file_url = path_to_file_url(&guard.html_path);

    let mut cmd = Command::new(&browser);
    cmd.arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--disable-extensions")
        .arg("--disable-crash-reporter")
        .arg("--no-pdf-header-footer")
        .arg("--allow-file-access-from-files")
        .arg(format!("--user-data-dir={}", guard.profile_dir.display()))
        .arg(format!("--print-to-pdf={}", guard.pdf_path.display()))
        .arg(file_url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("啟動無頭瀏覽器失敗（{}）：{e}", browser.display()))?;

    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || drain_stderr_capped(stderr, MAX_STDERR_CAPTURE_BYTES))
    });

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stderr_msg = join_stderr(stderr_handle);
                if !status.success() {
                    if stderr_msg.is_empty() {
                        return Err(format!("匯出 PDF 失敗（瀏覽器結束代碼：{status}）"));
                    }
                    return Err(format!(
                        "匯出 PDF 失敗（瀏覽器結束代碼：{status}）：{stderr_msg}"
                    ));
                }
                break;
            }
            Ok(None) => {
                if start.elapsed() >= PDF_EXPORT_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = join_stderr(stderr_handle);
                    return Err("匯出 PDF 逾時（超過 30 秒），已終止子程序".to_string());
                }
                std::thread::sleep(PDF_POLL_INTERVAL);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = join_stderr(stderr_handle);
                return Err(format!("等候無頭瀏覽器時發生錯誤：{e}"));
            }
        }
    }

    let pdf_bytes = fs::read(&guard.pdf_path)
        .map_err(|e| format!("讀取產生的暫存 PDF 失敗：{e}"))?;
    if pdf_bytes.is_empty() || !pdf_bytes.starts_with(b"%PDF-") {
        return Err("產生的 PDF 檔案無效或為空白".to_string());
    }

    atomic_write_bytes(output_path, &pdf_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("leafmark_export_test_{tag}_{nanos}"))
    }

    #[test]
    fn builtin_styles_have_expected_defaults() {
        let color = builtin_screen_color_style();
        assert_eq!(color.id, BUILTIN_SCREEN_COLOR_ID);
        assert!(color.builtin);
        assert_eq!(color.page_background, "#ffffff");
        assert_eq!(color.h1_color, "#1d4ed8");
        assert!(!color.grayscale_print);
        assert!(validate_export_style(&color).is_ok());

        let bw = builtin_print_bw_style();
        assert_eq!(bw.id, BUILTIN_PRINT_BW_ID);
        assert!(bw.builtin);
        assert_eq!(bw.page_background, "#ffffff");
        assert_eq!(bw.text_color, "#000000");
        assert_eq!(bw.h1_color, "#000000");
        assert!(bw.grayscale_print);
        assert!(validate_export_style(&bw).is_ok());
    }

    #[test]
    fn rejects_css_injection_and_out_of_range_values() {
        let mut bad_color = builtin_screen_color_style();
        bad_color.h1_color = "#1d4ed8; } body { display: none".to_string();
        assert!(validate_export_style(&bad_color).is_err());

        let mut bad_url = builtin_screen_color_style();
        bad_url.page_background = "url(javascript:alert(1))".to_string();
        assert!(validate_export_style(&bad_url).is_err());

        let mut bad_font = builtin_screen_color_style();
        bad_font.font_size_pt = 40.0;
        assert!(validate_export_style(&bad_font).is_err());

        let mut nan_line = builtin_screen_color_style();
        nan_line.line_height = f32::NAN;
        assert!(validate_export_style(&nan_line).is_err());

        let mut bad_margin = builtin_screen_color_style();
        bad_margin.margin_mm = 2.0;
        assert!(validate_export_style(&bad_margin).is_err());

        let mut empty_name = builtin_screen_color_style();
        empty_name.name = "   ".to_string();
        assert!(validate_export_style(&empty_name).is_err());
    }

    #[test]
    fn export_style_store_crud_persistence_and_guards() {
        let dir = temp_dir("store");
        let _ = fs::remove_dir_all(&dir);

        let mut store = ExportStyleStore::load_from_dir(dir.clone());
        let snap = store.list_styles();
        assert_eq!(snap.styles.len(), 2);
        assert_eq!(snap.active_style_id, BUILTIN_SCREEN_COLOR_ID);
        assert_eq!(snap.print_style_id, BUILTIN_PRINT_BW_ID);

        // Cannot overwrite or delete built-in styles
        let mut overwrite = builtin_screen_color_style();
        overwrite.name = "Hacked".to_string();
        assert!(store.save_custom_style(overwrite).is_err());
        assert!(store.delete_custom_style(BUILTIN_SCREEN_COLOR_ID).is_err());
        assert!(store.delete_custom_style(BUILTIN_PRINT_BW_ID).is_err());

        // Create custom style
        let mut custom = builtin_screen_color_style();
        custom.id = String::new();
        custom.name = "報告專用藍".to_string();
        custom.h1_color = "#0f766e".to_string();
        let saved = store.save_custom_style(custom).unwrap();
        assert!(!saved.builtin);
        assert!(!saved.id.is_empty());

        // Set active and reload
        store.set_active_style(&saved.id).unwrap();
        let mut reloaded = ExportStyleStore::load_from_dir(dir.clone());
        assert_eq!(reloaded.list_styles().styles.len(), 3);
        assert_eq!(reloaded.active_style().id, saved.id);
        assert_eq!(reloaded.active_style().h1_color, "#0f766e");
        // Print default remains toner-saving BW
        assert_eq!(reloaded.print_style().id, BUILTIN_PRINT_BW_ID);

        // Deleting active custom style falls back to builtin-screen-color
        let after_del = reloaded.delete_custom_style(&saved.id).unwrap();
        assert_eq!(after_del.styles.len(), 2);
        assert_eq!(after_del.active_style_id, BUILTIN_SCREEN_COLOR_ID);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_export_html_preserves_color_and_grayscale_and_blocks_xss() {
        let md = "# 標題\n\n<script>alert('xss')</script>\n\n```rust\nfn main() {}\n```\n";

        let color_html = build_export_html("<Title>", md, &builtin_screen_color_style()).unwrap();
        assert!(color_html.contains("<title>&lt;Title&gt;</title>"));
        assert!(color_html.contains("color: #1d4ed8;"));
        assert!(color_html.contains("print-color-adjust: exact;"));
        assert!(color_html.contains("<h1>標題</h1>"));
        assert!(!color_html.contains("<script>"));
        assert!(color_html.contains("break-after: avoid;"));
        assert!(color_html.contains("thead"));

        let bw_html = build_export_html("Doc", md, &builtin_print_bw_style()).unwrap();
        assert!(bw_html.contains("print-color-adjust: economy;"));
        assert!(bw_html.contains("color: #000000 !important;"));
        assert!(bw_html.contains("background: #ffffff;"));
        assert!(!bw_html.contains("#1d4ed8"));
        assert!(!bw_html.contains("<script>"));
    }

    #[test]
    fn build_print_document_scopes_css_to_print_sheet() {
        let doc = build_print_document("Test", "# Hello", &builtin_print_bw_style()).unwrap();
        assert!(doc.css.contains("#print-sheet h1"));
        assert!(doc.css.contains("print-color-adjust: economy;"));
        assert!(doc.html.contains("<h1>Hello</h1>"));
    }

    #[test]
    fn path_to_file_url_encodes_spaces_and_special_chars() {
        let url = path_to_file_url(Path::new("/tmp/my doc #1.html"));
        assert_eq!(url, "file:///tmp/my%20doc%20%231.html");
    }

    #[test]
    fn discover_browser_binary_does_not_panic() {
        let _ = discover_browser_binary();
    }

    #[test]
    fn color_export_css_covers_all_allowed_tok_classes() {
        let style = builtin_screen_color_style();
        let standalone_css = build_export_css(&style, None).unwrap();
        let scoped_css = build_export_css(&style, Some("#print-sheet")).unwrap();

        assert_eq!(crate::core::syntax::ALLOWED_TOK_CLASSES.len(), 11);
        for cls in crate::core::syntax::ALLOWED_TOK_CLASSES {
            let needle = format!(".{cls} {{");
            assert!(
                standalone_css.contains(&needle),
                "standalone export CSS missing syntax class rule: {needle}"
            );
            let scoped_needle = format!("#print-sheet .{cls} {{");
            assert!(
                scoped_css.contains(&scoped_needle),
                "scoped export CSS missing syntax class rule: {scoped_needle}"
            );
        }
        assert!(!standalone_css.contains(".tok-attribute"));
        assert!(!standalone_css.contains(".tok-property"));
    }

    #[test]
    fn drain_stderr_capped_drains_past_cap_without_deadlock() {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg("head -c 65536 /dev/zero | tr '\\0' 'E' >&2")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sh");

        let stderr = child.stderr.take().expect("stderr piped");
        let handle = std::thread::spawn(move || drain_stderr_capped(stderr, MAX_STDERR_CAPTURE_BYTES));
        let status = child.wait().expect("wait sh");
        let captured = join_stderr(Some(handle));

        assert!(status.success());
        assert_eq!(captured.len(), MAX_STDERR_CAPTURE_BYTES);
        assert!(captured.bytes().all(|b| b == b'E'));
    }

    #[test]
    fn atomic_write_bytes_and_temp_export_guard_cleanup() {
        let dir = temp_dir("guard");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let target = dir.join("out.pdf");
        atomic_write_bytes(&target, b"%PDF-1.7\n").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"%PDF-1.7\n");

        let html_path = dir.join("t.html");
        let pdf_path = dir.join("t.pdf");
        let profile_dir = dir.join("profile");
        fs::write(&html_path, b"<html></html>").unwrap();
        fs::write(&pdf_path, b"%PDF").unwrap();
        fs::create_dir_all(&profile_dir).unwrap();
        fs::write(profile_dir.join("lock"), b"x").unwrap();

        {
            let _guard = TempExportGuard {
                html_path: html_path.clone(),
                pdf_path: pdf_path.clone(),
                profile_dir: profile_dir.clone(),
            };
        }

        assert!(!html_path.exists());
        assert!(!pdf_path.exists());
        assert!(!profile_dir.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
