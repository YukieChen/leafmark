//! Export styles stored as standalone JSON/JSONC profiles in `export-styles/*.json`,
//! print-isolated CSS/HTML generation, and headless Chromium/Edge PDF export.
//! Never inherits the screen dark editor theme; all colors come strictly from validated `ExportStyle`.

use crate::core::assets::inline_local_images_in_html;
use crate::core::markdown::render_markdown_for_export;
use crate::core::model::{CommitAccess, CommitError, DocumentCommitGuard, DocumentTab};
use crate::core::paths::resolve_app_data_dir;
use crate::core::storage;
use crate::core::syntax::escape_html;
use crate::core::theme::{strip_jsonc, validate_css_hex};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, LazyLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const DEFAULT_STYLE_ID: &str = "default";
pub const PRINT_BW_STYLE_ID: &str = "print-bw";
pub const LATEX_SERIF_12PT_STYLE_ID: &str = "latex-serif-12pt";
pub const LATEX_SERIF_SMALL_STYLE_ID: &str = "latex-serif-small";
pub const LATEX_SANS_12PT_STYLE_ID: &str = "latex-sans-12pt";
pub const LATEX_SANS_SMALL_STYLE_ID: &str = "latex-sans-small";
pub const EXPORT_STYLES_SUBDIR: &str = "export-styles";
pub const EXPORT_STATE_FILE: &str = "export-state.json";

#[derive(Serialize)]
pub struct DiagramSnapshot {
    pub revision: u64,
    pub blocks: Vec<String>,
}

pub fn diagram_snapshot(tab: &DocumentTab) -> DiagramSnapshot {
    DiagramSnapshot {
        revision: tab.revision,
        blocks: crate::core::markdown::extract_mermaid_blocks(&tab.content),
    }
}

pub fn export_markdown(
    tab: &DocumentTab,
    expected_revision: Option<u64>,
    has_diagram_assets: bool,
) -> Result<String, String> {
    if has_diagram_assets && expected_revision.is_none() {
        return Err("STALE_EXPORT_REVISION: Missing diagram revision".into());
    }
    let guard = DocumentCommitGuard {
        tab_id: tab.id,
        expected_revision,
        access: CommitAccess::Export,
        ..Default::default()
    };
    guard.validate_tab(tab).map_err(|err| match err {
        CommitError::RevisionChanged { .. } => {
            "STALE_EXPORT_REVISION: Document changed during export".to_owned()
        }
        other => other.into(),
    })?;
    Ok(tab.content.to_string())
}

pub(crate) fn ensure_export_extension_safe(
    path: &Path,
    ext: &str,
) -> Result<(PathBuf, bool), String> {
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
    {
        return Ok((path.to_path_buf(), false));
    }
    let mut name = path
        .file_name()
        .ok_or_else(|| "Missing export file name".to_string())?
        .to_os_string();
    name.push(".");
    name.push(ext);
    let target = path.with_file_name(name);
    match target.symlink_metadata() {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok((target, true)),
        Err(err) => Err(format!("Cannot check {}: {err}", target.display())),
        Ok(_) => Err(format!(
            "{} already exists. Select that file explicitly to confirm overwrite.",
            target.display()
        )),
    }
}

pub const MIN_HEADING_SIZE_PT: f32 = 8.0;
pub const MAX_HEADING_SIZE_PT: f32 = 48.0;
pub const MIN_FONT_SIZE_PT: f32 = 8.0;
pub const MAX_FONT_SIZE_PT: f32 = 24.0;
pub const MIN_LINE_HEIGHT: f32 = 1.1;
pub const MAX_LINE_HEIGHT: f32 = 2.5;
pub const MIN_MARGIN_MM: f32 = 5.0;
pub const MAX_MARGIN_MM: f32 = 40.0;
pub const DEFAULT_FONT_FAMILY: &str =
    r#""Microsoft JhengHei", "Noto Sans TC", "PingFang TC", sans-serif"#;
pub const DEFAULT_CODE_FONT_FAMILY: &str =
    r#""Cascadia Mono", "Consolas", "Noto Sans Mono", monospace"#;
const MAX_FONT_FAMILY_LEN: usize = 256;
const MAX_STYLE_ID_LEN: usize = 64;

fn default_font_family() -> String {
    DEFAULT_FONT_FAMILY.to_string()
}

fn default_code_font_family() -> String {
    DEFAULT_CODE_FONT_FAMILY.to_string()
}

const PDF_EXPORT_TIMEOUT: Duration = Duration::from_secs(30);
const PDF_POLL_INTERVAL: Duration = Duration::from_millis(50);
const MAX_STDERR_CAPTURE_BYTES: usize = 16 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn atomic_write_bytes(target_path: &Path, content: &[u8]) -> Result<(), String> {
    atomic_write_bytes_with_replace(target_path, content, true)
}

struct TempFileGuard<'a>(&'a Path);

impl Drop for TempFileGuard<'_> {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_file(self.0) {
            eprintln!("Failed to remove '{}': {err}", self.0.display());
        }
    }
}

pub(crate) fn atomic_write_bytes_with_replace(
    target_path: &Path,
    content: &[u8],
    allow_replace: bool,
) -> Result<(), String> {
    if allow_replace {
        return storage::atomic_write_bytes(target_path, content);
    }

    let parent = target_path.parent().ok_or("Missing export file name")?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("Failed to create directory '{}': {err}", parent.display()))?;
    for _ in 0..64 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_path = parent.join(format!(".leafmark-export-{}-{seq}", std::process::id()));
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("Cannot create '{}': {err}", temp_path.display())),
        };
        let _guard = TempFileGuard(&temp_path);
        let result = file.write_all(content).and_then(|()| file.sync_all());
        drop(file);
        result.map_err(|err| format!("Cannot write '{}': {err}", temp_path.display()))?;

        // The inferred name must still be vacant when the complete file becomes visible.
        return fs::hard_link(&temp_path, target_path).map_err(|err| {
            if err.kind() == ErrorKind::AlreadyExists {
                format!(
                    "AlreadyExists: {} already exists. Select that file explicitly to confirm overwrite.",
                    target_path.display()
                )
            } else {
                format!("Cannot publish '{}': {err}", target_path.display())
            }
        });
    }
    Err(format!(
        "Cannot allocate temporary file in '{}'",
        parent.display()
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HeadingStyle {
    pub size_pt: f32,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct HeadingLevels {
    pub h1: HeadingStyle,
    pub h2: HeadingStyle,
    pub h3: HeadingStyle,
    pub h4: HeadingStyle,
    pub h5: HeadingStyle,
    pub h6: HeadingStyle,
}

impl Default for HeadingLevels {
    fn default() -> Self {
        Self {
            h1: HeadingStyle {
                size_pt: 20.0,
                color: "#1d4ed8".to_string(),
            },
            h2: HeadingStyle {
                size_pt: 16.0,
                color: "#2563eb".to_string(),
            },
            h3: HeadingStyle {
                size_pt: 13.5,
                color: "#0369a1".to_string(),
            },
            h4: HeadingStyle {
                size_pt: 12.0,
                color: "#334155".to_string(),
            },
            h5: HeadingStyle {
                size_pt: 11.0,
                color: "#475569".to_string(),
            },
            h6: HeadingStyle {
                size_pt: 10.5,
                color: "#64748b".to_string(),
            },
        }
    }
}

/// Clean, human-editable JSON schema stored on disk at `export-styles/<id>.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportStyleFile {
    pub name: String,
    pub page_background: String,
    pub text_color: String,
    pub headings: HeadingLevels,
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
    pub font_family: String,
    pub code_font_family: String,
}

impl Default for ExportStyleFile {
    fn default() -> Self {
        Self {
            name: "Default (螢幕閱讀彩色)".to_string(),
            page_background: "#ffffff".to_string(),
            text_color: "#1f2937".to_string(),
            headings: HeadingLevels::default(),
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
            font_family: default_font_family(),
            code_font_family: default_code_font_family(),
        }
    }
}

/// Runtime export style DTO exchanged between Rust and the frontend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExportStyle {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub is_default_preset: bool,
    pub name: String,
    pub page_background: String,
    pub text_color: String,
    #[serde(default)]
    pub headings: HeadingLevels,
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
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_code_font_family")]
    pub code_font_family: String,
}

impl ExportStyle {
    fn from_file(id: String, file_path: &Path, file: ExportStyleFile) -> Self {
        let file_name = format!("{id}.json");
        let is_default_preset = is_default_preset_id(&id);
        Self {
            id,
            file_name,
            file_path: file_path.to_string_lossy().into_owned(),
            is_default_preset,
            name: file.name,
            page_background: file.page_background,
            text_color: file.text_color,
            headings: file.headings,
            link_color: file.link_color,
            code_bg: file.code_bg,
            code_text: file.code_text,
            code_border: file.code_border,
            blockquote_border: file.blockquote_border,
            blockquote_text: file.blockquote_text,
            font_size_pt: file.font_size_pt,
            line_height: file.line_height,
            margin_mm: file.margin_mm,
            grayscale_print: file.grayscale_print,
            font_family: file.font_family,
            code_font_family: file.code_font_family,
        }
    }

    fn to_file(&self) -> ExportStyleFile {
        ExportStyleFile {
            name: self.name.clone(),
            page_background: self.page_background.clone(),
            text_color: self.text_color.clone(),
            headings: self.headings.clone(),
            link_color: self.link_color.clone(),
            code_bg: self.code_bg.clone(),
            code_text: self.code_text.clone(),
            code_border: self.code_border.clone(),
            blockquote_border: self.blockquote_border.clone(),
            blockquote_text: self.blockquote_text.clone(),
            font_size_pt: self.font_size_pt,
            line_height: self.line_height,
            margin_mm: self.margin_mm,
            grayscale_print: self.grayscale_print,
            font_family: self.font_family.clone(),
            code_font_family: self.code_font_family.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportStylesSnapshot {
    pub styles: Vec<ExportStyle>,
    pub active_style_id: String,
    pub print_style_id: String,
    pub styles_dir: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintDocument {
    pub html: String,
    pub css: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportStateFile {
    last_export_style_id: Option<String>,
    print_style_id: Option<String>,
}

/// Default preset: `default.json` (screen reading with color headings).
pub fn default_screen_color_style_file() -> ExportStyleFile {
    ExportStyleFile::default()
}

/// Default preset: `print-bw.json` (toner-saving black-and-white print style).
pub fn default_print_bw_style_file() -> ExportStyleFile {
    ExportStyleFile {
        name: "黑白列印 (省碳粉)".to_string(),
        page_background: "#ffffff".to_string(),
        text_color: "#000000".to_string(),
        headings: HeadingLevels {
            h1: HeadingStyle {
                size_pt: 20.0,
                color: "#000000".to_string(),
            },
            h2: HeadingStyle {
                size_pt: 16.0,
                color: "#111111".to_string(),
            },
            h3: HeadingStyle {
                size_pt: 13.5,
                color: "#111111".to_string(),
            },
            h4: HeadingStyle {
                size_pt: 12.0,
                color: "#222222".to_string(),
            },
            h5: HeadingStyle {
                size_pt: 11.0,
                color: "#222222".to_string(),
            },
            h6: HeadingStyle {
                size_pt: 10.5,
                color: "#333333".to_string(),
            },
        },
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
        font_family: default_font_family(),
        code_font_family: default_code_font_family(),
    }
}

const LATEX_SERIF: &str = r#""Latin Modern Roman", "Times New Roman", "Noto Serif TC", "Noto Serif CJK TC", "Source Han Serif TC", "PMingLiU", serif"#;
const LATEX_SANS: &str = r#""Inter", "Segoe UI", "Noto Sans TC", "Noto Sans CJK TC", "Source Han Sans TC", "Microsoft JhengHei", sans-serif"#;

enum LatexSize {
    Regular,
    Small,
}

fn latex_style_file(name: &str, family: &str, size: LatexSize) -> ExportStyleFile {
    let (font_size_pt, line_height, [h1, h2, h3, h4, h5, h6]) = match size {
        LatexSize::Regular => (12.0, 1.5, [20.0, 17.0, 14.5, 12.5, 12.0, 11.0]),
        LatexSize::Small => (10.5, 1.45, [17.5, 14.5, 12.0, 11.0, 10.5, 10.0]),
    };
    let heading = |size_pt, color: &str| HeadingStyle {
        size_pt,
        color: color.to_owned(),
    };
    ExportStyleFile {
        name: name.to_owned(),
        page_background: "#ffffff".into(),
        text_color: "#000000".into(),
        headings: HeadingLevels {
            h1: heading(h1, "#000000"),
            h2: heading(h2, "#000000"),
            h3: heading(h3, "#111111"),
            h4: heading(h4, "#111111"),
            h5: heading(h5, "#222222"),
            h6: heading(h6, "#333333"),
        },
        link_color: "#1a365d".into(),
        code_bg: "#f8f9fa".into(),
        code_text: "#111111".into(),
        code_border: "#d1d5db".into(),
        blockquote_border: "#666666".into(),
        blockquote_text: "#333333".into(),
        font_size_pt,
        line_height,
        margin_mm: 25.0,
        grayscale_print: false,
        font_family: family.to_owned(),
        code_font_family: r#""Latin Modern Mono", "Cascadia Mono", "Consolas", monospace"#.into(),
    }
}

fn latex_serif_12pt_style_file() -> ExportStyleFile {
    latex_style_file(
        "LaTeX 學術 — 思源宋體 (12pt)",
        LATEX_SERIF,
        LatexSize::Regular,
    )
}

fn latex_serif_small_style_file() -> ExportStyleFile {
    latex_style_file(
        "LaTeX 學術 — 思源宋體 (小字 10.5pt)",
        LATEX_SERIF,
        LatexSize::Small,
    )
}

fn latex_sans_12pt_style_file() -> ExportStyleFile {
    latex_style_file(
        "LaTeX 學術 — 思源黑體 (12pt)",
        LATEX_SANS,
        LatexSize::Regular,
    )
}

fn latex_sans_small_style_file() -> ExportStyleFile {
    latex_style_file(
        "LaTeX 學術 — 思源黑體 (小字 10.5pt)",
        LATEX_SANS,
        LatexSize::Small,
    )
}

pub fn default_screen_color_style() -> ExportStyle {
    ExportStyle::from_file(
        DEFAULT_STYLE_ID.to_string(),
        Path::new("default.json"),
        default_screen_color_style_file(),
    )
}

pub fn default_print_bw_style() -> ExportStyle {
    ExportStyle::from_file(
        PRINT_BW_STYLE_ID.to_string(),
        Path::new("print-bw.json"),
        default_print_bw_style_file(),
    )
}

type PresetBuilder = fn() -> ExportStyleFile;
const DEFAULT_PRESETS: &[(&str, PresetBuilder)] = &[
    (DEFAULT_STYLE_ID, default_screen_color_style_file),
    (PRINT_BW_STYLE_ID, default_print_bw_style_file),
    (LATEX_SANS_12PT_STYLE_ID, latex_sans_12pt_style_file),
    (LATEX_SANS_SMALL_STYLE_ID, latex_sans_small_style_file),
    (LATEX_SERIF_12PT_STYLE_ID, latex_serif_12pt_style_file),
    (LATEX_SERIF_SMALL_STYLE_ID, latex_serif_small_style_file),
];

pub fn is_default_preset_id(id: &str) -> bool {
    DEFAULT_PRESETS
        .iter()
        .any(|(key, _)| id.eq_ignore_ascii_case(key))
}

fn is_windows_reserved_name(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Strictly validates a style profile ID (filename without `.json`).
/// Blocks leading/trailing whitespace, path traversal (`..`, `/`, `\`), control chars, spaces,
/// and Windows reserved device names.
pub fn validate_style_id(raw: &str) -> Result<String, String> {
    if raw != raw.trim() {
        return Err(format!(
            "Style profile ID must not have leading or trailing whitespace: {raw:?}"
        ));
    }
    if raw.is_empty() {
        return Err("Style profile ID cannot be empty".to_string());
    }
    if raw.len() > MAX_STYLE_ID_LEN {
        return Err(format!(
            "Style profile ID must not exceed {MAX_STYLE_ID_LEN} characters"
        ));
    }
    if raw.contains("..")
        || raw.contains('/')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control())
    {
        return Err(format!(
            "Style profile ID contains unsafe path characters: {raw}"
        ));
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "Style profile ID may only contain ASCII letters, digits, hyphens (-), and underscores (_): {raw}"
        ));
    }
    if is_windows_reserved_name(raw) {
        return Err(format!(
            "Style profile ID cannot use a reserved system name: {raw}"
        ));
    }
    Ok(raw.to_string())
}

fn require_hex(field: &str, raw: &str) -> Result<String, String> {
    validate_css_hex(raw)
        .ok_or_else(|| format!("Export style field '{field}' is not a valid CSS hex color: {raw}"))
}

fn require_range(field: &str, value: f32, min: f32, max: f32) -> Result<f32, String> {
    if !value.is_finite() || value < min || value > max {
        return Err(format!(
            "Export style field '{field}' is out of safe range ({min}..={max}): {value}"
        ));
    }
    Ok(value)
}

fn validate_heading_style(field: &str, hs: &HeadingStyle) -> Result<HeadingStyle, String> {
    let size_pt = require_range(
        &format!("{field}.sizePt"),
        hs.size_pt,
        MIN_HEADING_SIZE_PT,
        MAX_HEADING_SIZE_PT,
    )?;
    let color = require_hex(&format!("{field}.color"), &hs.color)?;
    Ok(HeadingStyle { size_pt, color })
}

fn validate_heading_levels(levels: &HeadingLevels) -> Result<HeadingLevels, String> {
    Ok(HeadingLevels {
        h1: validate_heading_style("headings.h1", &levels.h1)?,
        h2: validate_heading_style("headings.h2", &levels.h2)?,
        h3: validate_heading_style("headings.h3", &levels.h3)?,
        h4: validate_heading_style("headings.h4", &levels.h4)?,
        h5: validate_heading_style("headings.h5", &levels.h5)?,
        h6: validate_heading_style("headings.h6", &levels.h6)?,
    })
}

/// Strictly validates a CSS `font-family` declaration value to block CSS injection.
/// Rejects `\`, `/*`, `*/`, `(`, `)`, `@`, `!`, `;`, `{`, `}`, `<`, `>`, control chars,
/// and unclosed or nested quotes.
pub fn validate_css_font_family(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Font family field cannot be empty".to_string());
    }
    if trimmed.len() > MAX_FONT_FAMILY_LEN {
        return Err(format!(
            "Font family field must not exceed {MAX_FONT_FAMILY_LEN} characters"
        ));
    }
    let mut open_quote: Option<char> = None;
    for ch in trimmed.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '\\' | '(' | ')' | '@' | '!' | ';' | '{' | '}' | '<' | '>'
            )
        {
            return Err(format!(
                "Font family field contains unsafe CSS characters: {trimmed}"
            ));
        }
        if ch == '\'' || ch == '"' {
            match open_quote {
                None => open_quote = Some(ch),
                Some(q) if q == ch => open_quote = None,
                Some(_) => {
                    return Err(format!(
                        "Font family field must not nest different quote types: {trimmed}"
                    ));
                }
            }
        }
    }
    if open_quote.is_some() {
        return Err(format!("Font family field has unclosed quotes: {trimmed}"));
    }
    if trimmed.contains("/*") || trimmed.contains("*/") {
        return Err(format!(
            "Font family field must not contain CSS comments: {trimmed}"
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates and normalizes an `ExportStyle`, rejecting CSS injection payloads and out-of-range metrics.
pub fn validate_export_style(style: &ExportStyle) -> Result<ExportStyle, String> {
    let name = style.name.trim();
    if name.is_empty() {
        return Err("Export style name cannot be empty".to_string());
    }
    let id = style.id.trim().to_string();
    let font_family = if style.font_family.trim().is_empty() {
        default_font_family()
    } else {
        validate_css_font_family(&style.font_family)?
    };
    let code_font_family = if style.code_font_family.trim().is_empty() {
        default_code_font_family()
    } else {
        validate_css_font_family(&style.code_font_family)?
    };

    Ok(ExportStyle {
        id,
        file_name: style.file_name.clone(),
        file_path: style.file_path.clone(),
        is_default_preset: style.is_default_preset,
        name: name.to_string(),
        page_background: require_hex("pageBackground", &style.page_background)?,
        text_color: require_hex("textColor", &style.text_color)?,
        headings: validate_heading_levels(&style.headings)?,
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
        font_family,
        code_font_family,
    })
}

/// Persistent directory-backed store for `export-styles/*.json` and `export-state.json`.
pub struct ExportStyleStore {
    styles_dir: PathBuf,
    state_path: PathBuf,
    styles: Vec<ExportStyle>,
    active_style_id: String,
    print_style_id: String,
    warnings: Vec<String>,
}

impl ExportStyleStore {
    pub fn default_dir() -> PathBuf {
        resolve_app_data_dir()
    }

    pub fn load_default() -> Self {
        Self::load_in_dir(Self::default_dir())
    }

    pub fn load_in_dir(base_dir: PathBuf) -> Self {
        let styles_dir = base_dir.join(EXPORT_STYLES_SUBDIR);
        let state_path = base_dir.join(EXPORT_STATE_FILE);
        let mut store = Self {
            styles_dir,
            state_path,
            styles: Vec::new(),
            active_style_id: DEFAULT_STYLE_ID.to_string(),
            print_style_id: PRINT_BW_STYLE_ID.to_string(),
            warnings: Vec::new(),
        };
        store.reload_from_disk();
        store
    }

    pub fn load_from_dir(base_dir: PathBuf) -> Self {
        Self::load_in_dir(base_dir)
    }

    pub fn styles_dir(&self) -> &Path {
        &self.styles_dir
    }

    fn ensure_default_presets(&mut self) {
        if let Err(e) = fs::create_dir_all(&self.styles_dir) {
            self.warnings.push(format!(
                "Failed to create export styles directory '{}': {e}",
                self.styles_dir.display()
            ));
            return;
        }

        for &(id, build) in DEFAULT_PRESETS {
            let path = self.styles_dir.join(format!("{id}.json"));
            // Never overwrite an existing user-edited preset file.
            if path.exists() {
                continue;
            }
            match serde_json::to_vec_pretty(&build()) {
                Ok(bytes) => {
                    if let Err(e) = atomic_write_bytes_with_replace(&path, &bytes, false) {
                        self.warnings.push(format!(
                            "Failed to write default style file '{id}.json': {e}"
                        ));
                    }
                }
                Err(e) => {
                    self.warnings.push(format!(
                        "Failed to serialize default style '{id}.json': {e}"
                    ));
                }
            }
        }
    }

    /// Re-scans `export-styles/*.json` from disk and reloads `export-state.json`.
    pub fn reload_from_disk(&mut self) {
        self.warnings.clear();
        self.ensure_default_presets();

        let mut loaded: Vec<ExportStyle> = Vec::new();
        let entries = match fs::read_dir(&self.styles_dir) {
            Ok(rd) => rd,
            Err(e) => {
                self.warnings.push(format!(
                    "Failed to read export styles directory '{}': {e}",
                    self.styles_dir.display()
                ));
                self.apply_missing_preset_fallbacks(&mut loaded);
                self.styles = loaded;
                self.reconcile_selected_ids();
                return;
            }
        };

        for entry_res in entries {
            let entry = match entry_res {
                Ok(e) => e,
                Err(e) => {
                    self.warnings
                        .push(format!("Failed to read directory entry: {e}"));
                    continue;
                }
            };
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let is_json = path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("json"))
                .unwrap_or(false);
            if !is_json {
                continue;
            }

            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("<unknown>")
                .to_string();
            let raw_id = match path.file_stem().and_then(|s| s.to_str()) {
                Some(stem) => stem,
                None => {
                    self.warnings
                        .push(format!("Skipped invalid filename: '{file_name}'"));
                    continue;
                }
            };

            let id = match validate_style_id(raw_id) {
                Ok(valid) => valid,
                Err(reason) => {
                    self.warnings
                        .push(format!("Skipped style file '{file_name}': {reason}"));
                    continue;
                }
            };

            if let Some(existing) = loaded.iter().find(|s| s.id.eq_ignore_ascii_case(&id)) {
                self.warnings.push(format!(
                    "Skipped style file '{file_name}': case-insensitive name conflict with already loaded style '{}'",
                    existing.file_name
                ));
                continue;
            }

            let raw_content = match fs::read_to_string(&path) {
                Ok(c) => c,
                Err(e) => {
                    self.warnings
                        .push(format!("Failed to read style file '{file_name}': {e}"));
                    continue;
                }
            };

            let raw_no_bom = raw_content.strip_prefix('\u{feff}').unwrap_or(&raw_content);
            let stripped = strip_jsonc(raw_no_bom);
            let parsed: ExportStyleFile = match serde_json::from_str(&stripped) {
                Ok(p) => p,
                Err(e) => {
                    self.warnings.push(format!(
                        "Failed to parse JSON in style file '{file_name}': {e}"
                    ));
                    continue;
                }
            };

            let candidate = ExportStyle::from_file(id, &path, parsed);
            match validate_export_style(&candidate) {
                Ok(valid) => loaded.push(valid),
                Err(reason) => {
                    self.warnings.push(format!(
                        "Validation failed for style file '{file_name}': {reason}"
                    ));
                }
            }
        }

        self.apply_missing_preset_fallbacks(&mut loaded);
        sort_styles(&mut loaded);
        self.styles = loaded;
        self.reconcile_selected_ids();
    }

    fn apply_missing_preset_fallbacks(&mut self, loaded: &mut Vec<ExportStyle>) {
        if loaded.is_empty() {
            self.warnings.push(
                "No valid style files were loaded; using built-in defaults temporarily (existing files left untouched)".to_string(),
            );
        }
        for &(id, build) in DEFAULT_PRESETS {
            if loaded.iter().any(|style| style.id.eq_ignore_ascii_case(id)) {
                continue;
            }
            loaded.push(ExportStyle::from_file(
                id.to_owned(),
                &self.styles_dir.join(format!("{id}.json")),
                build(),
            ));
        }
    }

    fn reconcile_selected_ids(&mut self) {
        let persisted = fs::read_to_string(&self.state_path)
            .ok()
            .and_then(|s| serde_json::from_str::<ExportStateFile>(&s).ok())
            .unwrap_or_default();

        if let Some(last_id) = persisted.last_export_style_id {
            if let Some(found) = self
                .styles
                .iter()
                .find(|s| s.id.eq_ignore_ascii_case(&last_id))
            {
                self.active_style_id = found.id.clone();
            } else {
                self.active_style_id = self.fallback_style_id(DEFAULT_STYLE_ID);
            }
        } else if !self
            .styles
            .iter()
            .any(|s| s.id.eq_ignore_ascii_case(&self.active_style_id))
        {
            self.active_style_id = self.fallback_style_id(DEFAULT_STYLE_ID);
        }

        if let Some(print_id) = persisted.print_style_id {
            if let Some(found) = self
                .styles
                .iter()
                .find(|s| s.id.eq_ignore_ascii_case(&print_id))
            {
                self.print_style_id = found.id.clone();
            } else {
                self.print_style_id = self.fallback_style_id(PRINT_BW_STYLE_ID);
            }
        } else if !self
            .styles
            .iter()
            .any(|s| s.id.eq_ignore_ascii_case(&self.print_style_id))
        {
            self.print_style_id = self.fallback_style_id(PRINT_BW_STYLE_ID);
        }
    }

    fn fallback_style_id(&self, preferred: &str) -> String {
        if let Some(found) = self
            .styles
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(preferred))
        {
            return found.id.clone();
        }
        if let Some(found) = self
            .styles
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(DEFAULT_STYLE_ID))
        {
            return found.id.clone();
        }
        self.styles
            .first()
            .map(|s| s.id.clone())
            .unwrap_or_else(|| DEFAULT_STYLE_ID.to_string())
    }

    fn persist_state(&self) -> Result<(), String> {
        let state = ExportStateFile {
            last_export_style_id: Some(self.active_style_id.clone()),
            print_style_id: Some(self.print_style_id.clone()),
        };
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|e| format!("Failed to serialize export state: {e}"))?;
        atomic_write_bytes(&self.state_path, &bytes)
    }

    pub fn list_styles(&self) -> ExportStylesSnapshot {
        ExportStylesSnapshot {
            styles: self.styles.clone(),
            active_style_id: self.active_style_id.clone(),
            print_style_id: self.print_style_id.clone(),
            styles_dir: self.styles_dir.to_string_lossy().into_owned(),
            warnings: self.warnings.clone(),
        }
    }

    pub fn get_style(&self, id: &str) -> Option<ExportStyle> {
        self.styles
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(id))
            .cloned()
    }

    pub fn active_style(&self) -> ExportStyle {
        self.get_style(&self.active_style_id)
            .or_else(|| self.styles.first().cloned())
            .unwrap_or_else(default_screen_color_style)
    }

    pub fn print_style(&self) -> ExportStyle {
        self.get_style(&self.print_style_id)
            .or_else(|| self.get_style(PRINT_BW_STYLE_ID))
            .or_else(|| self.styles.first().cloned())
            .unwrap_or_else(default_print_bw_style)
    }

    fn allocate_custom_id(&self) -> String {
        let pid = std::process::id();
        loop {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = format!("custom-{pid}-{seq}");
            if !self
                .styles
                .iter()
                .any(|s| s.id.eq_ignore_ascii_case(&candidate))
                && !self.styles_dir.join(format!("{candidate}.json")).exists()
            {
                return candidate;
            }
        }
    }

    /// Saves a style profile as prettified `export-styles/<id>.json`.
    /// When `allow_overwrite` is `false`, rejects any case-insensitive ID collision.
    /// When `allow_overwrite` is `true`, overwrites the canonical existing entry in place
    /// (preserving original ID casing and `is_default_preset`) without creating duplicates.
    pub fn save_style_file(
        &mut self,
        style: ExportStyle,
        allow_overwrite: bool,
    ) -> Result<ExportStyle, String> {
        let requested_id = if style.id.is_empty() {
            self.allocate_custom_id()
        } else {
            validate_style_id(&style.id)?
        };

        let existing_idx = self
            .styles
            .iter()
            .position(|s| s.id.eq_ignore_ascii_case(&requested_id));

        if !allow_overwrite && existing_idx.is_some() {
            let existing_id = &self.styles[existing_idx.unwrap()].id;
            return Err(format!(
                "Profile '{existing_id}.json' already exists; please choose a different file ID"
            ));
        }

        let canonical_id = match existing_idx {
            Some(idx) => self.styles[idx].id.clone(),
            None => requested_id,
        };

        let mut validated = validate_export_style(&style)?;
        validated.id = canonical_id.clone();
        let target_path = self.styles_dir.join(format!("{canonical_id}.json"));
        let saved = ExportStyle::from_file(canonical_id.clone(), &target_path, validated.to_file());

        let bytes = serde_json::to_vec_pretty(&saved.to_file())
            .map_err(|e| format!("Failed to serialize export style: {e}"))?;
        atomic_write_bytes(&target_path, &bytes)?;

        if let Some(idx) = existing_idx {
            self.styles[idx] = saved.clone();
        } else {
            self.styles.push(saved.clone());
            sort_styles(&mut self.styles);
        }

        Ok(saved)
    }

    /// Deletes a custom style file `export-styles/<id>.json`.
    /// Protects all built-in presets case-insensitively.
    pub fn delete_style_file(&mut self, id: &str) -> Result<ExportStylesSnapshot, String> {
        let valid_id = validate_style_id(id)?;
        if is_default_preset_id(&valid_id) {
            return Err(format!(
                "Built-in profile '{valid_id}.json' cannot be deleted, but can be edited directly"
            ));
        }

        let canonical_id = self
            .styles
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(&valid_id))
            .map(|s| s.id.clone())
            .unwrap_or_else(|| valid_id.clone());

        let target_path = self.styles_dir.join(format!("{canonical_id}.json"));
        let existed_in_mem = self
            .styles
            .iter()
            .any(|s| s.id.eq_ignore_ascii_case(&canonical_id));
        let existed_on_disk = target_path.exists();
        if !existed_in_mem && !existed_on_disk {
            return Err(format!("Export style not found for deletion: {valid_id}"));
        }

        if existed_on_disk {
            fs::remove_file(&target_path)
                .map_err(|e| format!("Failed to delete style file '{canonical_id}.json': {e}"))?;
        }
        self.styles
            .retain(|s| !s.id.eq_ignore_ascii_case(&canonical_id));

        let mut state_dirty = false;
        if self.active_style_id.eq_ignore_ascii_case(&canonical_id) {
            self.active_style_id = self.fallback_style_id(DEFAULT_STYLE_ID);
            state_dirty = true;
        }
        if self.print_style_id.eq_ignore_ascii_case(&canonical_id) {
            self.print_style_id = self.fallback_style_id(PRINT_BW_STYLE_ID);
            state_dirty = true;
        }
        if state_dirty {
            self.persist_state()?;
        }

        Ok(self.list_styles())
    }

    /// Updates and persists `lastExportStyleId` in `export-state.json`.
    pub fn set_active_style(&mut self, id: &str) -> Result<ExportStyle, String> {
        let style = self
            .get_style(id)
            .ok_or_else(|| format!("Export style not found: {id}"))?;
        self.active_style_id = style.id.clone();
        self.persist_state()?;
        Ok(style)
    }
}

fn sort_styles(styles: &mut [ExportStyle]) {
    styles.sort_by(|a, b| {
        let rank = |id: &str| match id {
            DEFAULT_STYLE_ID => 0,
            PRINT_BW_STYLE_ID => 1,
            _ => 2,
        };
        rank(&a.id).cmp(&rank(&b.id)).then_with(|| a.id.cmp(&b.id))
    });
}

/// Generates print-ready CSS from a validated `ExportStyle`.
/// Explicitly emits `font-size` (pt) and `color` for H1–H6.
/// When `scope` is `Some("#print-sheet")`, rules are scoped to that container for WebView `@media print`.
pub fn build_export_css(style: &ExportStyle, scope: Option<&str>) -> Result<String, String> {
    let s = validate_export_style(style)?;
    let root = scope.unwrap_or("body");
    let sel = |sub: &str| format!("{root} {sub}");

    let (
        page_bg,
        text_color,
        link_color,
        h1_color,
        h2_color,
        h3_color,
        h4_color,
        h5_color,
        h6_color,
    ) = if s.grayscale_print {
        (
            "#ffffff", "#000000", "#000000", "#000000", "#111111", "#111111", "#222222", "#222222",
            "#333333",
        )
    } else {
        (
            s.page_background.as_str(),
            s.text_color.as_str(),
            s.link_color.as_str(),
            s.headings.h1.color.as_str(),
            s.headings.h2.color.as_str(),
            s.headings.h3.color.as_str(),
            s.headings.h4.color.as_str(),
            s.headings.h5.color.as_str(),
            s.headings.h6.color.as_str(),
        )
    };

    let (code_bg, code_text, code_border, bq_border, bq_text, table_head_bg) = if s.grayscale_print
    {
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
            sel(".tok-keyword"),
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
  font-family: {font_family};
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
  font-size: {h1_size:.2}pt;
  color: {h1_color};
  padding-bottom: 0.25em;
  border-bottom: 1.5px solid {h1_color};
}}
{h2} {{
  font-size: {h2_size:.2}pt;
  color: {h2_color};
  padding-bottom: 0.15em;
  border-bottom: 1px solid {code_border};
}}
{h3} {{
  font-size: {h3_size:.2}pt;
  color: {h3_color};
}}
{h4} {{
  font-size: {h4_size:.2}pt;
  color: {h4_color};
}}
{h5} {{
  font-size: {h5_size:.2}pt;
  color: {h5_color};
}}
{h6} {{
  font-size: {h6_size:.2}pt;
  color: {h6_color};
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
  font-family: {code_font_family};
  font-size: 0.9em;
  background: {code_bg};
  color: {code_text};
  padding: 0.1em 0.3em;
  border: 1px solid {code_border};
  border-radius: 3px;
}}
{pre} {{
  font-family: {code_font_family};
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
{mermaid} {{
  margin: 1em auto;
  break-inside: avoid;
  page-break-inside: avoid;
}}
{mermaid} svg {{
  display: block;
  max-width: 100%;
  height: auto;
  margin: 0 auto;
}}
{fm} {{
  margin: 0 0 1em;
  border: 1px solid {code_border};
  border-radius: 5px;
  background: {code_bg};
  padding: 0.45em 0.75em;
  font-size: 0.9em;
  break-inside: avoid;
  page-break-inside: avoid;
}}
{fm_summary} {{
  cursor: pointer;
  font-weight: 600;
  color: {bq_text};
}}
{fm_body} {{
  margin: 0.45em 0 0;
  padding: 0.4em 0.55em;
  border: none;
  background: transparent;
  font-size: 0.88em;
  white-space: pre-wrap;
}}
{fn_ref} a {{
  text-decoration: none;
  font-weight: 600;
  padding: 0 0.1em;
}}
{fn_def} {{
  display: flex;
  gap: 0.5em;
  align-items: baseline;
  margin: 0.35em 0;
  padding-top: 0.3em;
  border-top: 1px dashed {code_border};
  font-size: 0.9em;
  color: {bq_text};
}}
{fn_def_p} {{
  margin: 0;
}}
{fn_def_label} {{
  font-weight: 700;
  flex-shrink: 0;
}}
{alert_rules}
{tok_rules}
"#,
        margin_mm = s.margin_mm,
        font_family = s.font_family,
        code_font_family = s.code_font_family,
        font_size_pt = s.font_size_pt,
        line_height = s.line_height,
        h1_size = s.headings.h1.size_pt,
        h2_size = s.headings.h2.size_pt,
        h3_size = s.headings.h3.size_pt,
        h4_size = s.headings.h4.size_pt,
        h5_size = s.headings.h5.size_pt,
        h6_size = s.headings.h6.size_pt,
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
        mermaid = sel(".md-mermaid-rendered"),
        fm = sel(".md-frontmatter"),
        fm_summary = sel(".md-frontmatter > summary"),
        fm_body = sel(".md-frontmatter-body"),
        fn_ref = sel(".footnote-reference"),
        fn_def = sel(".footnote-definition"),
        fn_def_p = sel(".footnote-definition p"),
        fn_def_label = sel(".footnote-definition-label"),
        alert_rules = if s.grayscale_print {
            format!(
                r#"{alert} {{
  border-left: 3px solid #444444;
  background: transparent;
  color: #000000;
  padding: 0.45em 0.9em;
}}
{alert_title} {{
  font-weight: 700;
  margin: 0 0 0.25em;
  color: #000000;
}}
{alert_note} {{ border-left-color: #444444; }}
{alert_tip} {{ border-left-color: #444444; }}
{alert_important} {{ border-left-color: #444444; }}
{alert_warning} {{ border-left-color: #444444; }}
{alert_caution} {{ border-left-color: #444444; }}"#,
                alert = sel(".md-alert"),
                alert_title = sel(".md-alert-title"),
                alert_note = sel(".md-alert-note"),
                alert_tip = sel(".md-alert-tip"),
                alert_important = sel(".md-alert-important"),
                alert_warning = sel(".md-alert-warning"),
                alert_caution = sel(".md-alert-caution"),
            )
        } else {
            format!(
                r#"{alert} {{
  border-left: 4px solid {bq_border};
  border-radius: 0 4px 4px 0;
  padding: 0.5em 0.95em;
}}
{alert_title} {{
  font-weight: 700;
  margin: 0 0 0.25em;
}}
{alert_note} {{ border-left-color: #0969da; background: #f0f6fc; }}
{alert_note_t} {{ color: #0969da; }}
{alert_tip} {{ border-left-color: #1a7f37; background: #f0fdf4; }}
{alert_tip_t} {{ color: #1a7f37; }}
{alert_important} {{ border-left-color: #8250df; background: #f5f3ff; }}
{alert_important_t} {{ color: #8250df; }}
{alert_warning} {{ border-left-color: #9a6700; background: #fffbeb; }}
{alert_warning_t} {{ color: #9a6700; }}
{alert_caution} {{ border-left-color: #cf222e; background: #fef2f2; }}
{alert_caution_t} {{ color: #cf222e; }}"#,
                alert = sel(".md-alert"),
                alert_title = sel(".md-alert-title"),
                alert_note = sel(".md-alert-note"),
                alert_note_t = sel(".md-alert-note .md-alert-title"),
                alert_tip = sel(".md-alert-tip"),
                alert_tip_t = sel(".md-alert-tip .md-alert-title"),
                alert_important = sel(".md-alert-important"),
                alert_important_t = sel(".md-alert-important .md-alert-title"),
                alert_warning = sel(".md-alert-warning"),
                alert_warning_t = sel(".md-alert-warning .md-alert-title"),
                alert_caution = sel(".md-alert-caution"),
                alert_caution_t = sel(".md-alert-caution .md-alert-title"),
            )
        },
    );

    Ok(css)
}

const MAX_EXPORT_SVG_BYTES: usize = 2 * 1024 * 1024;
const MAX_EXPORT_TOTAL_SVG_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn sanitize_export_svg(raw: &str) -> Option<String> {
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)</?script|javascript:|vbscript:|data:text/html|<iframe|<object|<embed|",
            r"\bon[a-z]+\s*=|</svg\b|<animate|<set\b|<meta\b|<base\b|<link\b|",
            r#"\b(?:href|src)\s*=\s*["']?\s*[^#\s"']"#,
        ))
        .expect("constant SVG rejection pattern")
    });
    let svg = raw.trim();
    let bytes = svg.as_bytes();
    if !(11..=MAX_EXPORT_SVG_BYTES).contains(&bytes.len())
        || !bytes[..4].eq_ignore_ascii_case(b"<svg")
        || !(bytes[4] == b'>' || bytes[4].is_ascii_whitespace())
        || !bytes[bytes.len() - 6..].eq_ignore_ascii_case(b"</svg>")
        || UNSAFE.is_match(&svg[..bytes.len() - 6])
    {
        return None;
    }
    Some(svg.to_owned())
}

pub(crate) fn inject_rendered_mermaid_svgs(html: &str, svgs: &[Option<String>]) -> String {
    // The renderer escapes all code text, so a literal '<' must start the closing tags.
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"<div class="md-mermaid"(?: data-source-line="[0-9]+")?><pre><code>[^<]*</code></pre></div>"#,
        )
        .expect("constant Mermaid block pattern")
    });
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    let mut remaining = MAX_EXPORT_TOTAL_SVG_BYTES;
    for (block, raw) in BLOCK.find_iter(html).zip(svgs) {
        let Some(svg) = raw.as_deref().and_then(sanitize_export_svg) else {
            continue;
        };
        if svg.len() > remaining {
            continue;
        }
        remaining -= svg.len();
        out.push_str(&html[cursor..block.start()]);
        out.push_str(r#"<div class="md-mermaid md-mermaid-rendered">"#);
        out.push_str(&svg);
        out.push_str("</div>");
        cursor = block.end();
    }
    out.push_str(&html[cursor..]);
    out
}

/// Builds a standalone, XSS-safe, print-ready HTML document for headless PDF rendering.
pub fn build_export_html(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
) -> Result<String, String> {
    build_export_html_with_base_dir(title, markdown, style, None)
}

/// Builds a standalone, XSS-safe, print-ready HTML document, optionally inlining safe local
/// relative images from `base_dir` as `data:` URIs.
pub fn build_export_html_with_base_dir(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
) -> Result<String, String> {
    build_export_html_with_mermaid(title, markdown, style, base_dir, None)
}

fn build_export_html_with_mermaid(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
    mermaid_svgs: Option<&[Option<String>]>,
) -> Result<String, String> {
    let css = build_export_css(style, None)?;
    let safe_title = escape_html(title);
    let safe_body = render_markdown_with_base_dir(markdown, base_dir);
    let safe_body = match mermaid_svgs {
        Some(svgs) => inject_rendered_mermaid_svgs(&safe_body, svgs),
        None => safe_body,
    };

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

/// Renders Markdown into a self-contained single-file UTF-8 HTML document (with embedded CSS and
/// base64-inlined local images) and atomically writes it to `output_path`.
pub fn export_markdown_to_html_with_base_dir(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
    output_path: &Path,
    allow_replace: bool,
) -> Result<(), String> {
    export_markdown_to_html_with_mermaid(
        title,
        markdown,
        style,
        base_dir,
        output_path,
        allow_replace,
        None,
    )
}

pub(crate) fn export_markdown_to_html_with_mermaid(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
    output_path: &Path,
    allow_replace: bool,
    mermaid_svgs: Option<&[Option<String>]>,
) -> Result<(), String> {
    let html = build_export_html_with_mermaid(title, markdown, style, base_dir, mermaid_svgs)?;
    atomic_write_bytes_with_replace(output_path, html.as_bytes(), allow_replace)
}

fn render_markdown_with_base_dir(markdown: &str, base_dir: Option<&Path>) -> String {
    let html = render_markdown_for_export(markdown);
    match base_dir {
        Some(dir) => inline_local_images_in_html(&html, dir),
        None => html,
    }
}

/// Builds scoped HTML & CSS for in-app `@media print` isolated printing.
pub fn build_print_document(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
) -> Result<PrintDocument, String> {
    build_print_document_with_base_dir(title, markdown, style, None)
}

/// Builds scoped HTML & CSS for in-app `@media print`, optionally inlining safe local
/// relative images from `base_dir` as `data:` URIs.
pub fn build_print_document_with_base_dir(
    _title: &str,
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
) -> Result<PrintDocument, String> {
    let css = build_export_css(style, Some("#print-sheet"))?;
    let html = render_markdown_with_base_dir(markdown, base_dir);
    Ok(PrintDocument { html, css })
}

struct TempExportGuard {
    deadline: Option<Instant>,
    html_path: PathBuf,
    pdf_path: PathBuf,
    profile_dir: PathBuf,
}

impl TempExportGuard {
    fn new(html: &str, deadline: Option<Instant>) -> Result<Self, String> {
        let pid = std::process::id();
        let tmp_root = std::env::temp_dir();
        // Never reuse a profile left by a previous process with the same PID.
        let profile_dir = loop {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = tmp_root.join(format!("leafmark-pdf-profile-{pid}-{seq}"));
            match fs::create_dir(&dir) {
                Ok(()) => break dir,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Failed to create temp browser profile dir: {e}")),
            }
        };
        let guard = Self {
            deadline,
            html_path: profile_dir.join("input.html"),
            pdf_path: profile_dir.join("output.pdf"),
            profile_dir,
        };
        fs::write(&guard.html_path, html.as_bytes())
            .map_err(|e| format!("Failed to write temp export HTML: {e}"))?;
        Ok(guard)
    }
}

impl Drop for TempExportGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.html_path);
        let _ = fs::remove_file(&self.pdf_path);
        for attempt in 0..5 {
            if fs::remove_dir_all(&self.profile_dir).is_ok() || !self.profile_dir.exists() {
                break;
            }
            let delay = Duration::from_millis(50);
            if attempt == 4
                || self
                    .deadline
                    .is_some_and(|end| end.saturating_duration_since(Instant::now()) <= delay)
            {
                break;
            }
            std::thread::sleep(delay);
        }
    }
}

fn find_in_path(names: &[&str]) -> Vec<PathBuf> {
    let Some(path) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let dirs: Vec<_> = std::env::split_paths(&path).collect();
    names
        .iter()
        .flat_map(|name| dirs.iter().map(move |dir| dir.join(name)))
        .filter(|path| path.is_file())
        .collect()
}

/// Discovers an installed Chromium/Edge executable for headless PDF generation.
pub fn discover_browser_binary() -> Option<PathBuf> {
    discover_browser_binaries().into_iter().next()
}

fn discover_browser_binaries() -> Vec<PathBuf> {
    #[cfg(windows)]
    let mut candidates = {
        let fixed = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ];
        fixed
            .into_iter()
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .chain(find_in_path(&["msedge.exe", "chrome.exe"]))
            .collect::<Vec<_>>()
    };

    #[cfg(not(windows))]
    let mut candidates = find_in_path(&[
        "chromium",
        "chromium-browser",
        "google-chrome",
        "microsoft-edge",
    ]);

    // Resolve aliases for comparison only; launch the original path.
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|path| {
        let key = path.canonicalize().unwrap_or_else(|_| path.clone());
        #[cfg(windows)]
        let key = key.to_string_lossy().to_lowercase();
        seen.insert(key)
    });
    candidates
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

const PDF_TIMEOUT_ERROR: &str = "PDF export timed out";

fn pdf_remaining(deadline: Instant) -> Result<Duration, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(PDF_TIMEOUT_ERROR.into());
    }
    Ok(remaining)
}

fn collect_stderr(stderr: ChildStderr) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(drain_stderr_capped(stderr, MAX_STDERR_CAPTURE_BYTES));
    });
    rx
}

fn receive_stderr(rx: mpsc::Receiver<String>, deadline: Instant) -> Result<String, String> {
    rx.recv_timeout(pdf_remaining(deadline)?)
        .map_err(|err| match err {
            mpsc::RecvTimeoutError::Timeout => PDF_TIMEOUT_ERROR.into(),
            mpsc::RecvTimeoutError::Disconnected => "PDF stderr reader disconnected".into(),
        })
}

fn wait_for_valid_pdf(pdf_path: &Path, deadline: Instant) -> Result<Vec<u8>, String> {
    let mut previous_len = None;
    loop {
        let mut interval = PDF_POLL_INTERVAL;
        let err = match fs::read(pdf_path) {
            Ok(bytes) if bytes.starts_with(b"%PDF-") => {
                let tail = &bytes[bytes.len().saturating_sub(1024)..];
                if !tail.windows(5).any(|w| w == b"%%EOF") {
                    previous_len = None;
                    std::io::Error::new(ErrorKind::WouldBlock, "PDF missing %%EOF marker")
                } else {
                    if previous_len == Some(bytes.len()) {
                        return Ok(bytes);
                    }
                    // A delayed file may still be growing after the browser exits.
                    previous_len = Some(bytes.len());
                    interval = Duration::from_millis(100);
                    std::io::Error::new(ErrorKind::WouldBlock, "PDF size not stable")
                }
            }
            Ok(_) => {
                previous_len = None;
                std::io::Error::new(ErrorKind::InvalidData, "empty PDF or invalid PDF header")
            }
            Err(err) => {
                previous_len = None;
                err
            }
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || (previous_len.is_some() && remaining < interval) {
            return Err(format!(
                "Failed to read PDF '{}': {err}",
                pdf_path.display()
            ));
        }
        std::thread::sleep(interval.min(remaining));
    }
}

/// Renders Markdown to a PDF file using an installed headless Chromium/Edge binary.
/// All temporary HTML/PDF/profile artifacts are guaranteed to be deleted via RAII guard.
pub fn export_markdown_to_pdf(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    output_path: &Path,
) -> Result<(), String> {
    export_markdown_to_pdf_with_base_dir(title, markdown, style, None, output_path)
}

/// Exports Markdown to PDF using headless Chromium/Edge, optionally inlining safe local
/// relative images from `base_dir` as `data:` URIs.
pub fn export_markdown_to_pdf_with_base_dir(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
    output_path: &Path,
) -> Result<(), String> {
    export_markdown_to_pdf_with_mermaid(title, markdown, style, base_dir, output_path, None)
}

pub(crate) fn export_markdown_to_pdf_with_mermaid(
    title: &str,
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
    output_path: &Path,
    mermaid_svgs: Option<&[Option<String>]>,
) -> Result<(), String> {
    let deadline = Instant::now() + PDF_EXPORT_TIMEOUT;
    let browsers = discover_browser_binaries();
    if browsers.is_empty() {
        return Err("BROWSER_NOT_FOUND: Microsoft Edge or Chrome/Chromium was not found. Use Print (Ctrl+P) and choose Save as PDF instead (white-background export style is applied).".to_string());
    }
    let html = build_export_html_with_mermaid(title, markdown, style, base_dir, mermaid_svgs)?;
    let mut attempt_errors = Vec::new();
    for browser in browsers {
        for flag in ["--headless=new", "--headless"] {
            pdf_remaining(deadline)?;
            let guard = TempExportGuard::new(&html, Some(deadline))?;
            let file_url = path_to_file_url(&guard.html_path);
            match run_headless_pdf_export(&browser, flag, &guard, &file_url, deadline) {
                Ok(bytes) => {
                    pdf_remaining(deadline)?;
                    return atomic_write_bytes(output_path, &bytes);
                }
                Err(err) => attempt_errors.push(format!("{} {flag}: {err}", browser.display())),
            }
        }
    }
    Err(attempt_errors.join("; "))
}

fn run_headless_pdf_export(
    browser: &Path,
    headless_flag: &str,
    guard: &TempExportGuard,
    file_url: &str,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(browser);
    cmd.arg(headless_flag)
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-background-networking")
        .arg("--disable-sync")
        .arg("--disable-default-apps")
        .arg("--disable-component-update")
        .arg("--metrics-recording-only")
        .arg("--mute-audio")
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

    pdf_remaining(deadline)?;
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch headless browser: {e}"))?;

    let stderr = child.stderr.take().map(collect_stderr);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => match pdf_remaining(deadline) {
                Ok(remaining) => std::thread::sleep(PDF_POLL_INTERVAL.min(remaining)),
                Err(err) => break Err(err),
            },
            Err(e) => break Err(format!("Error waiting for headless browser: {e}")),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        // Reap off the deadline path even if the OS delays termination.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }

    let stderr_msg = stderr
        .map(|rx| receive_stderr(rx, deadline))
        .transpose()?
        .unwrap_or_default();
    status
        .and_then(|status| {
            if !status.success() {
                return Err(format!("PDF export failed (browser exit status: {status})"));
            }
            wait_for_valid_pdf(
                &guard.pdf_path,
                deadline.min(Instant::now() + Duration::from_secs(5)),
            )
        })
        .map_err(|err| {
            if stderr_msg.is_empty() {
                err
            } else {
                format!("{err}: {stderr_msg}")
            }
        })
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
    fn diagram_assets_require_revision_but_source_does_not() {
        let mut tab = DocumentTab::new_untitled(1, 1);
        tab.set_content("source".into());
        assert_eq!(
            export_markdown(&tab, None, true).unwrap_err(),
            "STALE_EXPORT_REVISION: Missing diagram revision"
        );
        assert_eq!(export_markdown(&tab, None, false).unwrap(), "source");
    }

    #[test]
    fn export_rejects_edits_after_diagram_extraction() {
        let mut tab = crate::core::model::DocumentTab::new_untitled(1, 1);
        tab.set_content("```mermaid\ngraph TD\n```".into());
        let extracted = diagram_snapshot(&tab);
        assert_eq!(extracted.blocks, ["graph TD\n"]);
        assert_eq!(
            export_markdown(&tab, Some(extracted.revision), true).unwrap(),
            &*tab.content
        );
        tab.set_content("new body".into());
        assert!(export_markdown(&tab, Some(extracted.revision), true)
            .unwrap_err()
            .starts_with("STALE_EXPORT_REVISION"));
        assert_eq!(export_markdown(&tab, None, false).unwrap(), "new body");
    }

    #[test]
    fn expired_pdf_cleanup_attempts_removal_without_retry_delay() {
        let mut guard = TempExportGuard::new("html", Some(Instant::now())).unwrap();
        let dir = guard.profile_dir.clone();
        let html = guard.html_path.clone();
        // A regular file cannot be removed by remove_dir_all, even as root.
        guard.profile_dir = dir.join("locked");
        fs::write(&guard.profile_dir, "locked").unwrap();
        let start = Instant::now();
        drop(guard);
        let elapsed = start.elapsed();
        let removed = !html.exists();
        fs::remove_dir_all(dir).unwrap();
        assert!(removed);
        assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
    }

    #[test]
    fn expired_pdf_deadline_prevents_launch() {
        let guard = TempExportGuard::new("html", None).unwrap();
        let err = run_headless_pdf_export(
            Path::new("nonexistent-browser"),
            "--headless",
            &guard,
            "",
            Instant::now(),
        )
        .unwrap_err();
        assert!(err.contains("timed out"), "{err}");
    }

    #[test]
    fn stderr_open_past_deadline_is_bounded() {
        let (_sender, receiver) = std::sync::mpsc::channel();
        let start = Instant::now();
        assert!(receive_stderr(receiver, start + Duration::from_millis(15)).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn wait_for_valid_pdf_waits_for_body_after_preexisting_header() {
        let dir = temp_dir("partial_pdf");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("output.pdf");
        fs::write(&path, b"%PDF-1.4\n").unwrap();
        let writer_path = path.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            let mut file = fs::OpenOptions::new()
                .append(true)
                .open(writer_path)
                .unwrap();
            file.write_all(b"sample\n%%EOF\n").unwrap();
        });
        let result = wait_for_valid_pdf(&path, Instant::now() + Duration::from_secs(5));
        writer.join().unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap(), b"%PDF-1.4\nsample\n%%EOF\n");
    }

    #[test]
    fn wait_for_valid_pdf_reads_delayed_pdf_and_rejects_invalid_header() {
        const PDF: &[u8] = b"%PDF-1.4\nsample\n%%EOF\n";
        let dir = temp_dir("delayed_pdf");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("output.pdf");
        let writer_path = path.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            fs::write(writer_path, PDF).unwrap();
        });
        let result = wait_for_valid_pdf(&path, Instant::now() + Duration::from_secs(5));
        writer.join().unwrap();
        assert_eq!(result.unwrap(), PDF);

        fs::write(&path, b"not a PDF").unwrap();
        let err =
            wait_for_valid_pdf(&path, Instant::now() + Duration::from_millis(150)).unwrap_err();
        assert!(err.contains("invalid PDF header"), "{err}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn inferred_export_preserves_file_created_after_resolution() {
        let dir = temp_dir("publish");
        fs::create_dir(&dir).unwrap();
        let (existing, inferred) =
            ensure_export_extension_safe(&dir.join("report"), "html").unwrap();
        assert!(inferred);
        fs::write(&existing, b"original").unwrap();

        let err = atomic_write_bytes_with_replace(&existing, b"new", false).unwrap_err();
        assert!(err.contains("AlreadyExists"), "{err}");
        assert_eq!(fs::read(&existing).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        atomic_write_bytes(&existing, b"confirmed").unwrap();
        assert_eq!(fs::read(&existing).unwrap(), b"confirmed");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_refuses_unconfirmed_extension_collision() {
        let dir = temp_dir("extension");
        fs::create_dir(&dir).unwrap();
        for (name, ext) in [("report", "html"), ("report.v2", "docx")] {
            let picked = dir.join(name);
            let target = dir.join(format!("{name}.{ext}"));
            assert_eq!(
                ensure_export_extension_safe(&picked, ext).unwrap(),
                (target.clone(), true)
            );
            fs::write(&target, "original").unwrap();
            assert!(ensure_export_extension_safe(&picked, ext).is_err());
            assert_eq!(
                ensure_export_extension_safe(&target, &ext.to_ascii_uppercase()).unwrap(),
                (target.clone(), false)
            );
            assert_eq!(fs::read_to_string(target).unwrap(), "original");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn default_presets_have_expected_h1_to_h6_values() {
        let color = default_screen_color_style();
        assert_eq!(color.id, DEFAULT_STYLE_ID);
        assert!(color.is_default_preset);
        assert_eq!(color.file_name, "default.json");
        assert_eq!(color.name, "Default (螢幕閱讀彩色)");
        assert_eq!(color.page_background, "#ffffff");
        assert_eq!(color.text_color, "#1f2937");
        assert!(!color.grayscale_print);
        assert_eq!(
            color.headings.h1,
            HeadingStyle {
                size_pt: 20.0,
                color: "#1d4ed8".to_string()
            }
        );
        assert_eq!(
            color.headings.h2,
            HeadingStyle {
                size_pt: 16.0,
                color: "#2563eb".to_string()
            }
        );
        assert_eq!(
            color.headings.h3,
            HeadingStyle {
                size_pt: 13.5,
                color: "#0369a1".to_string()
            }
        );
        assert_eq!(
            color.headings.h4,
            HeadingStyle {
                size_pt: 12.0,
                color: "#334155".to_string()
            }
        );
        assert_eq!(
            color.headings.h5,
            HeadingStyle {
                size_pt: 11.0,
                color: "#475569".to_string()
            }
        );
        assert_eq!(
            color.headings.h6,
            HeadingStyle {
                size_pt: 10.5,
                color: "#64748b".to_string()
            }
        );
        assert!(validate_export_style(&color).is_ok());

        let bw = default_print_bw_style();
        assert_eq!(bw.id, PRINT_BW_STYLE_ID);
        assert!(bw.is_default_preset);
        assert_eq!(bw.file_name, "print-bw.json");
        assert_eq!(bw.name, "黑白列印 (省碳粉)");
        assert_eq!(bw.page_background, "#ffffff");
        assert_eq!(bw.text_color, "#000000");
        assert!(bw.grayscale_print);
        assert_eq!(
            bw.headings.h1,
            HeadingStyle {
                size_pt: 20.0,
                color: "#000000".to_string()
            }
        );
        assert_eq!(
            bw.headings.h2,
            HeadingStyle {
                size_pt: 16.0,
                color: "#111111".to_string()
            }
        );
        assert_eq!(
            bw.headings.h3,
            HeadingStyle {
                size_pt: 13.5,
                color: "#111111".to_string()
            }
        );
        assert_eq!(
            bw.headings.h4,
            HeadingStyle {
                size_pt: 12.0,
                color: "#222222".to_string()
            }
        );
        assert_eq!(
            bw.headings.h5,
            HeadingStyle {
                size_pt: 11.0,
                color: "#222222".to_string()
            }
        );
        assert_eq!(
            bw.headings.h6,
            HeadingStyle {
                size_pt: 10.5,
                color: "#333333".to_string()
            }
        );
        assert!(validate_export_style(&bw).is_ok());
    }

    #[test]
    fn rejects_unsafe_style_ids() {
        for bad in [
            "",
            "   ",
            "../evil",
            "..\\evil",
            "a/b",
            "a\\b",
            "foo.bar",
            "con",
            "CON",
            "nul",
            "com1",
            "lpt9",
            "bad\nid",
            "has space",
        ] {
            assert!(
                validate_style_id(bad).is_err(),
                "expected unsafe style id to be rejected: {bad:?}"
            );
        }
        for good in ["default", "print-bw", "screen-blue", "report_2026"] {
            assert!(
                validate_style_id(good).is_ok(),
                "expected valid style id to pass: {good:?}"
            );
        }
    }

    #[test]
    fn rejects_css_injection_and_out_of_range_values() {
        let mut bad_color = default_screen_color_style();
        bad_color.headings.h1.color = "#1d4ed8; } body { display: none".to_string();
        assert!(validate_export_style(&bad_color).is_err());

        let mut bad_h6_size = default_screen_color_style();
        bad_h6_size.headings.h6.size_pt = 60.0;
        assert!(validate_export_style(&bad_h6_size).is_err());

        let mut low_h1_size = default_screen_color_style();
        low_h1_size.headings.h1.size_pt = 4.0;
        assert!(validate_export_style(&low_h1_size).is_err());

        let mut bad_url = default_screen_color_style();
        bad_url.page_background = "url(javascript:alert(1))".to_string();
        assert!(validate_export_style(&bad_url).is_err());

        let mut bad_font = default_screen_color_style();
        bad_font.font_size_pt = 40.0;
        assert!(validate_export_style(&bad_font).is_err());

        let mut nan_line = default_screen_color_style();
        nan_line.line_height = f32::NAN;
        assert!(validate_export_style(&nan_line).is_err());

        let mut bad_margin = default_screen_color_style();
        bad_margin.margin_mm = 2.0;
        assert!(validate_export_style(&bad_margin).is_err());

        let mut empty_name = default_screen_color_style();
        empty_name.name = "   ".to_string();
        assert!(validate_export_style(&empty_name).is_err());
    }

    #[test]
    fn latex_presets_validate_and_export_academic_typography() {
        let dir = temp_dir("latex");
        let store = ExportStyleStore::load_from_dir(dir.clone());
        let serif = r#""Latin Modern Roman", "Times New Roman", "Noto Serif TC", "Noto Serif CJK TC", "Source Han Serif TC", "PMingLiU", serif"#;
        let sans = r#""Inter", "Segoe UI", "Noto Sans TC", "Noto Sans CJK TC", "Source Han Sans TC", "Microsoft JhengHei", sans-serif"#;
        let mono = r#""Latin Modern Mono", "Cascadia Mono", "Consolas", monospace"#;
        let regular = (12.0, 1.5, [20.0, 17.0, 14.5, 12.5, 12.0, 11.0]);
        let small = (10.5, 1.45, [17.5, 14.5, 12.0, 11.0, 10.5, 10.0]);
        for (id, name, family, (size, height, sizes)) in [
            (
                "latex-serif-12pt",
                "LaTeX 學術 — 思源宋體 (12pt)",
                serif,
                regular,
            ),
            (
                "latex-serif-small",
                "LaTeX 學術 — 思源宋體 (小字 10.5pt)",
                serif,
                small,
            ),
            (
                "latex-sans-12pt",
                "LaTeX 學術 — 思源黑體 (12pt)",
                sans,
                regular,
            ),
            (
                "latex-sans-small",
                "LaTeX 學術 — 思源黑體 (小字 10.5pt)",
                sans,
                small,
            ),
        ] {
            assert_eq!(validate_style_id(id).unwrap(), id);
            assert!(is_default_preset_id(id), "{id}");
            let style = store.get_style(id).unwrap();
            assert_eq!(validate_export_style(&style).unwrap(), style);
            assert_eq!(style.name, name);
            assert_eq!(style.font_family, family);
            assert_eq!(style.code_font_family, mono);
            assert_eq!(style.font_size_pt, size);
            assert_eq!(style.line_height, height);
            assert_eq!(style.margin_mm, 25.0);
            assert!(!style.grayscale_print);
            assert_eq!(style.page_background, "#ffffff");
            assert_eq!(style.text_color, "#000000");
            assert_eq!(style.link_color, "#1a365d");
            assert_eq!(style.code_bg, "#f8f9fa");
            assert_eq!(style.code_text, "#111111");
            assert_eq!(style.code_border, "#d1d5db");
            assert_eq!(style.blockquote_border, "#666666");
            assert_eq!(style.blockquote_text, "#333333");
            let h = &style.headings;
            let headings = [&h.h1, &h.h2, &h.h3, &h.h4, &h.h5, &h.h6];
            assert_eq!(headings.map(|level| level.size_pt), sizes);
            assert_eq!(
                headings.map(|level| level.color.as_str()),
                ["#000000", "#000000", "#111111", "#111111", "#222222", "#333333"]
            );

            let html = build_export_html(name, "# 摘要\n\n`code`", &style).unwrap();
            assert!(html.contains(&format!(
                "font-family: {family};\n  font-size: {size:.2}pt;\n  line-height: {height:.2};"
            )));
            assert!(html.contains(&format!("font-family: {mono};")));
            assert!(html.contains("margin: 25.00mm;"));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_launch_creates_presets_and_never_overwrites_user_edits() {
        let dir = temp_dir("presets");
        let _ = fs::remove_dir_all(&dir);

        let mut store = ExportStyleStore::load_from_dir(dir.clone());
        let styles_dir = dir.join(EXPORT_STYLES_SUBDIR);
        let snap = store.list_styles();
        assert_eq!(snap.active_style_id, DEFAULT_STYLE_ID);
        assert_eq!(snap.print_style_id, PRINT_BW_STYLE_ID);
        assert!(snap.warnings.is_empty());
        assert_eq!(
            snap.styles
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            [
                "default",
                "print-bw",
                "latex-sans-12pt",
                "latex-sans-small",
                "latex-serif-12pt",
                "latex-serif-small"
            ]
        );
        for style in &snap.styles {
            assert!(style.is_default_preset);
            assert_eq!(validate_export_style(style).unwrap(), *style);
            assert!(build_export_html("Test", "# Title", style).is_ok());
            assert!(store.delete_style_file(&style.id).is_err());
            assert!(store
                .delete_style_file(&style.id.to_ascii_uppercase())
                .is_err());
            let path = styles_dir.join(format!("{}.json", style.id));
            assert!(path.is_file());
            let mut edited = style.to_file();
            edited.name = format!("使用者自訂 {}", style.id);
            edited.headings.h1 = HeadingStyle {
                size_pt: 24.0,
                color: "#7c3aed".to_string(),
            };
            fs::write(path, serde_json::to_vec_pretty(&edited).unwrap()).unwrap();
        }
        let reloaded = ExportStyleStore::load_from_dir(dir.clone());
        for style in snap.styles {
            let edited = reloaded.get_style(&style.id).unwrap();
            assert_eq!(edited.name, format!("使用者自訂 {}", style.id));
            assert_eq!(edited.headings.h1.size_pt, 24.0);
            assert_eq!(edited.headings.h1.color, "#7c3aed");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn failed_latex_writes_keep_edited_presets_and_fill_missing_styles_in_memory() {
        let dir = temp_dir("partial-fallback");
        let styles = dir.join(EXPORT_STYLES_SUBDIR);
        fs::create_dir_all(&styles).unwrap();
        for &(id, build) in DEFAULT_PRESETS {
            let path = styles.join(format!("{id}.json"));
            if id.starts_with("latex-") {
                // Dangling links block atomic publication even when running as root.
                std::os::unix::fs::symlink("missing", path).unwrap();
            } else {
                let mut edited = build();
                edited.name = format!("Edited {id}");
                fs::write(path, serde_json::to_vec_pretty(&edited).unwrap()).unwrap();
            }
        }

        let snap = ExportStyleStore::load_from_dir(dir.clone()).list_styles();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(snap.warnings.len(), 4);
        assert_eq!(snap.styles.len(), 6);
        for (style, &(id, build)) in snap.styles.iter().zip(DEFAULT_PRESETS) {
            assert_eq!(style.id, id);
            if id.starts_with("latex-") {
                assert!(snap.warnings.iter().any(|warning| warning.contains(id)));
                assert_eq!(style.to_file(), build());
            } else {
                assert_eq!(style.name, format!("Edited {id}"));
            }
        }
    }

    #[test]
    fn unavailable_styles_directory_keeps_all_presets_in_memory() {
        let dir = temp_dir("fallback");
        fs::create_dir_all(&dir).unwrap();
        let blocked = dir.join(EXPORT_STYLES_SUBDIR);
        fs::write(&blocked, "existing file").unwrap();
        let snap = ExportStyleStore::load_from_dir(dir.clone()).list_styles();
        assert!(!snap.warnings.is_empty());
        assert_eq!(snap.styles.len(), 6);
        assert!(snap.styles.iter().all(|style| style.is_default_preset));
        assert_eq!(fs::read_to_string(blocked).unwrap(), "existing file");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loads_multiple_custom_jsonc_profiles_and_emits_heading_css() {
        let dir = temp_dir("jsonc");
        let _ = fs::remove_dir_all(&dir);

        let styles_dir = dir.join(EXPORT_STYLES_SUBDIR);
        fs::create_dir_all(&styles_dir).unwrap();

        // Hand-written JSONC with comments, trailing commas, and omitted h4-h6
        let custom_jsonc = r##"{
  // Custom blue report profile
  "name": "Blue Screen",
  "pageBackground": "#ffffff",
  "textColor": "#111827",
  "headings": {
    "h1": { "sizePt": 22, "color": "#0f766e" },
    "h2": { "sizePt": 17, "color": "#0d9488" },
    "h3": { "sizePt": 14, "color": "#14b8a6" },
  },
  "grayscalePrint": false,
}"##;
        fs::write(styles_dir.join("screen-blue.json"), custom_jsonc).unwrap();

        let store = ExportStyleStore::load_from_dir(dir.clone());
        let snap = store.list_styles();
        assert!(
            snap.warnings.is_empty(),
            "unexpected warnings: {:?}",
            snap.warnings
        );
        assert_eq!(snap.styles.len(), 7);

        let blue = store.get_style("screen-blue").unwrap();
        assert_eq!(blue.file_name, "screen-blue.json");
        assert!(!blue.is_default_preset);
        assert_eq!(blue.headings.h1.size_pt, 22.0);
        assert_eq!(blue.headings.h1.color, "#0f766e");
        // Omitted h4-h6 receive defaults
        assert_eq!(blue.headings.h4.size_pt, 12.0);
        assert_eq!(blue.headings.h6.size_pt, 10.5);

        let css = build_export_css(&blue, None).unwrap();
        assert!(css.contains("font-size: 22.00pt;"));
        assert!(css.contains("color: #0f766e;"));
        assert!(css.contains("font-size: 17.00pt;"));
        assert!(css.contains("color: #0d9488;"));
        assert!(css.contains("font-size: 14.00pt;"));
        assert!(css.contains("color: #14b8a6;"));
        assert!(css.contains("font-size: 12.00pt;"));
        assert!(css.contains("font-size: 10.50pt;"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_single_file_produces_warning_without_breaking_list() {
        let dir = temp_dir("corrupt");
        let _ = fs::remove_dir_all(&dir);

        let styles_dir = dir.join(EXPORT_STYLES_SUBDIR);
        fs::create_dir_all(&styles_dir).unwrap();
        fs::write(styles_dir.join("broken.json"), "{ not valid json").unwrap();
        fs::write(
            styles_dir.join("bad-color.json"),
            r#"{"name":"Bad","headings":{"h1":{"sizePt":20,"color":"javascript:alert(1)"}}}"#,
        )
        .unwrap();

        let store = ExportStyleStore::load_from_dir(dir.clone());
        let snap = store.list_styles();
        assert_eq!(snap.styles.len(), 6);
        assert!(
            snap.warnings.iter().any(|w| w.contains("broken.json")),
            "expected warning for broken.json, got {:?}",
            snap.warnings
        );
        assert!(
            snap.warnings.iter().any(|w| w.contains("bad-color.json")),
            "expected warning for bad-color.json, got {:?}",
            snap.warnings
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_style_store_crud_and_last_style_persistence() {
        let dir = temp_dir("store");
        let _ = fs::remove_dir_all(&dir);

        let mut store = ExportStyleStore::load_from_dir(dir.clone());
        let snap = store.list_styles();
        assert_eq!(snap.styles.len(), 6);
        assert_eq!(snap.active_style_id, DEFAULT_STYLE_ID);
        assert_eq!(snap.print_style_id, PRINT_BW_STYLE_ID);

        // Cannot delete default presets
        assert!(store.delete_style_file(DEFAULT_STYLE_ID).is_err());
        assert!(store.delete_style_file(PRINT_BW_STYLE_ID).is_err());

        // Create custom style with explicit ID
        let mut custom = default_screen_color_style();
        custom.id = "report-blue".to_string();
        custom.name = "報告專用藍".to_string();
        custom.headings.h1 = HeadingStyle {
            size_pt: 23.0,
            color: "#0f766e".to_string(),
        };
        let saved = store.save_style_file(custom, true).unwrap();
        assert_eq!(saved.id, "report-blue");
        assert_eq!(saved.file_name, "report-blue.json");
        assert!(!saved.is_default_preset);
        assert!(dir
            .join(EXPORT_STYLES_SUBDIR)
            .join("report-blue.json")
            .is_file());

        // Persist last used style
        store.set_active_style(&saved.id).unwrap();
        let mut reloaded = ExportStyleStore::load_from_dir(dir.clone());
        assert_eq!(reloaded.list_styles().styles.len(), 7);
        assert_eq!(reloaded.active_style().id, "report-blue");
        assert_eq!(reloaded.active_style().headings.h1.color, "#0f766e");
        assert_eq!(reloaded.print_style().id, PRINT_BW_STYLE_ID);

        // Deleting active custom style falls back to default
        let after_del = reloaded.delete_style_file("report-blue").unwrap();
        assert_eq!(after_del.styles.len(), 6);
        assert_eq!(after_del.active_style_id, DEFAULT_STYLE_ID);

        // Simulate deleted lastExportStyleId in export-state.json -> safe fallback
        fs::write(
            dir.join(EXPORT_STATE_FILE),
            r#"{"lastExportStyleId":"missing-file","printStyleId":"print-bw"}"#,
        )
        .unwrap();
        let after_missing = ExportStyleStore::load_from_dir(dir.clone());
        assert_eq!(after_missing.active_style().id, DEFAULT_STYLE_ID);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn inject_rendered_mermaid_svgs_replaces_valid_and_rejects_xss_svg() {
        let html = render_markdown_for_export(
            "```mermaid\nfirst\n```\n\n```mermaid\nA --> B\n```\n\n```mermaid\nthird\n```",
        );
        let last =
            r#"<div class="md-mermaid" data-source-line="15"><pre><code>last</code></pre></div>"#;
        let svgs = [
            Some(r#"<svg onload="alert(1)"></svg>"#.into()),
            Some("<svg><ScRiPt>alert(1)</ScRiPt></svg>".into()),
            None,
            Some("  <svg><path/></svg>\n".into()),
        ];
        let result = inject_rendered_mermaid_svgs(&format!("{html}{last}"), &svgs);
        assert!(html.contains("<pre><code>A --&gt; B\n</code></pre>"));
        assert_eq!(
            result,
            format!(
                r#"{html}<div class="md-mermaid md-mermaid-rendered"><svg><path/></svg></div>"#
            )
        );
    }

    #[test]
    fn export_svg_rejects_unsafe_content_and_limits_injected_bytes() {
        for unsafe_content in [
            "ONCLICK \n= 'bad'",
            "javascript:",
            "VbScript:",
            "data:text/html",
            "<iframe",
            "<object",
            "<embed",
            "<script",
            "</script",
        ] {
            assert!(sanitize_export_svg(&format!("<svg>{unsafe_content}</svg>")).is_none());
        }
        let full = format!("<svg>{}</svg>", "x".repeat(MAX_EXPORT_SVG_BYTES - 11));
        assert!(sanitize_export_svg(&full.replacen('x', "xx", 1)).is_none());
        let block = r#"<div class="md-mermaid"><pre><code>source</code></pre></div>"#;
        let svgs = vec![Some(full); 9];
        let result = inject_rendered_mermaid_svgs(&block.repeat(9), &svgs);
        assert_eq!(result.matches("md-mermaid-rendered").count(), 8);
        assert!(result.ends_with(block));
    }

    #[test]
    fn build_export_html_preserves_color_and_grayscale_and_blocks_xss() {
        let md = "# 標題\n\n<script>alert('xss')</script>\n\n```rust\nfn main() {}\n```\n";

        let color_html = build_export_html("<Title>", md, &default_screen_color_style()).unwrap();
        assert!(color_html.contains("<title>&lt;Title&gt;</title>"));
        assert!(color_html.contains("color: #1d4ed8;"));
        assert!(color_html.contains("font-size: 20.00pt;"));
        assert!(color_html.contains("print-color-adjust: exact;"));
        assert!(color_html.contains("<h1>標題</h1>"));
        assert!(!color_html.contains("<script>"));
        assert!(color_html.contains("break-after: avoid;"));
        assert!(color_html.contains("thead"));

        let bw_html = build_export_html("Doc", md, &default_print_bw_style()).unwrap();
        assert!(bw_html.contains("print-color-adjust: economy;"));
        assert!(bw_html.contains("color: #000000 !important;"));
        assert!(bw_html.contains("background: #ffffff;"));
        assert!(bw_html.contains("font-size: 20.00pt;"));
        assert!(!bw_html.contains("#1d4ed8"));
        assert!(!bw_html.contains("<script>"));
    }

    #[test]
    fn build_print_document_scopes_css_to_print_sheet() {
        let doc = build_print_document("Test", "# Hello", &default_print_bw_style()).unwrap();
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
        let style = default_screen_color_style();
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
        let receiver = collect_stderr(stderr);
        let status = child.wait().expect("wait sh");
        let captured = receive_stderr(receiver, Instant::now() + Duration::from_secs(5)).unwrap();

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
                deadline: None,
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

    #[test]
    fn rejects_whitespace_padded_style_ids_and_case_insensitive_preset_delete() {
        for padded in [" foo", "foo ", " default ", "\tbar", "baz\n"] {
            assert!(
                validate_style_id(padded).is_err(),
                "expected whitespace-padded style id to be rejected: {padded:?}"
            );
        }

        assert!(is_default_preset_id("DEFAULT"));
        assert!(is_default_preset_id("Default"));
        assert!(is_default_preset_id("PRINT-BW"));
        assert!(is_default_preset_id("Print-Bw"));
        assert!(!is_default_preset_id("custom-default"));

        let dir = temp_dir("case_delete");
        let _ = fs::remove_dir_all(&dir);
        let mut store = ExportStyleStore::load_from_dir(dir.clone());

        assert!(store.delete_style_file("DEFAULT").is_err());
        assert!(store.delete_style_file("Default").is_err());
        assert!(store.delete_style_file("PRINT-BW").is_err());
        assert!(store.delete_style_file(" default ").is_err());
        assert_eq!(store.list_styles().styles.len(), 6);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_style_file_prevents_overwrite_and_avoids_case_duplicates() {
        let dir = temp_dir("case_save");
        let _ = fs::remove_dir_all(&dir);
        let mut store = ExportStyleStore::load_from_dir(dir.clone());

        // allow_overwrite=false rejects existing preset with different casing
        let mut dup_default = default_screen_color_style();
        dup_default.id = "Default".to_string();
        dup_default.name = "Should Fail".to_string();
        assert!(store.save_style_file(dup_default, false).is_err());
        assert_eq!(store.list_styles().styles.len(), 6);

        // allow_overwrite=true updates canonical "default" in place without creating duplicates
        let mut edit_default = default_screen_color_style();
        edit_default.id = "DEFAULT".to_string();
        edit_default.name = "Edited Default".to_string();
        let saved_default = store.save_style_file(edit_default, true).unwrap();
        assert_eq!(saved_default.id, DEFAULT_STYLE_ID);
        assert!(saved_default.is_default_preset);
        assert_eq!(store.list_styles().styles.len(), 6);
        assert_eq!(
            store.get_style(DEFAULT_STYLE_ID).unwrap().name,
            "Edited Default"
        );

        // Whitespace-padded ID is rejected even when saving with allow_overwrite=true
        let mut padded = default_screen_color_style();
        padded.id = " my-style ".to_string();
        assert!(store.save_style_file(padded, true).is_err());

        // Creating a new custom profile succeeds with allow_overwrite=false,
        // and re-saving with different casing and allow_overwrite=false fails.
        let mut custom = default_screen_color_style();
        custom.id = "report-blue".to_string();
        custom.name = "Report Blue".to_string();
        let saved_custom = store.save_style_file(custom, false).unwrap();
        assert_eq!(saved_custom.id, "report-blue");
        let before_duplicate = store.list_styles().styles;
        assert_eq!(before_duplicate.len(), 7);

        let mut dup_custom = default_screen_color_style();
        dup_custom.id = "REPORT-BLUE".to_string();
        dup_custom.name = "Duplicate".to_string();
        assert!(store.save_style_file(dup_custom, false).is_err());
        assert_eq!(store.list_styles().styles, before_duplicate);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_from_disk_handles_utf8_bom_and_skips_case_collisions() {
        let dir = temp_dir("bom_collision");
        let _ = fs::remove_dir_all(&dir);
        let styles_dir = dir.join(EXPORT_STYLES_SUBDIR);
        fs::create_dir_all(&styles_dir).unwrap();

        // UTF-8 BOM JSON file (e.g., saved by Windows Notepad/PowerShell)
        let bom_json = "\u{feff}{\"name\":\"BOM Profile\",\"pageBackground\":\"#ffffff\"}";
        fs::write(styles_dir.join("bom-style.json"), bom_json.as_bytes()).unwrap();

        // Whitespace-padded filename should be skipped with a warning
        fs::write(styles_dir.join(" bad-name .json"), r#"{"name":"Padded"}"#).unwrap();

        // Case-insensitive collision with default.json (on case-sensitive filesystems)
        fs::write(
            styles_dir.join("DEFAULT.json"),
            r#"{"name":"Duplicate Default"}"#,
        )
        .unwrap();

        let store = ExportStyleStore::load_from_dir(dir.clone());
        let snap = store.list_styles();
        assert!(store.get_style("bom-style").is_some());
        assert_eq!(store.get_style("bom-style").unwrap().name, "BOM Profile");
        assert!(
            snap.styles
                .iter()
                .filter(|s| s.id.eq_ignore_ascii_case("default"))
                .count()
                == 1,
            "expected exactly one default style, got {:?}",
            snap.styles.iter().map(|s| &s.id).collect::<Vec<_>>()
        );
        assert!(
            snap.warnings.iter().any(|w| w.contains("bad-name")),
            "expected warning for whitespace-padded filename, got {:?}",
            snap.warnings
        );
        #[cfg(not(windows))]
        assert!(
            snap.warnings
                .iter()
                .any(|w| w.contains("case-insensitive name conflict")),
            "expected warning for case collision, got {:?}",
            snap.warnings
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn grayscale_print_css_omits_dead_tok_heading_rule() {
        let css = build_export_css(&default_print_bw_style(), None).unwrap();
        assert!(!css.contains(".tok-heading"));
        assert!(css.contains(".tok-keyword"));
    }

    #[test]
    fn custom_print_fonts_emit_to_css_and_block_injection() {
        let mut style = default_screen_color_style();
        style.font_family = r#""DFKai-SB", "Noto Sans TC", serif"#.to_string();
        style.code_font_family = r#""Cascadia Mono", "Consolas", monospace"#.to_string();

        let css = build_export_css(&style, None).unwrap();
        assert!(css.contains(r#"font-family: "DFKai-SB", "Noto Sans TC", serif;"#));
        assert!(css.contains(r#"font-family: "Cascadia Mono", "Consolas", monospace;"#));

        for bad in [
            "Arial; background: red",
            "Arial} body { display: none",
            "Arial <script>",
            "Arial\ncolor: red",
            "url(https://evil.example/font.woff2)",
            "URL(javascript:alert(1))",
            r"u\72 l(x)",
            "Arial /*",
            "Arial */",
            "\"Arial",
            "'Arial\"",
            "font(x)",
            "@import",
            "Arial !important",
        ] {
            let mut injected = default_screen_color_style();
            injected.font_family = bad.to_string();
            assert!(
                validate_export_style(&injected).is_err(),
                "expected injection payload to be rejected for font_family: {bad:?}"
            );
            assert!(
                build_export_css(&injected, None).is_err(),
                "expected build_export_css to reject font_family: {bad:?}"
            );

            let mut injected_code = default_screen_color_style();
            injected_code.code_font_family = bad.to_string();
            assert!(
                validate_export_style(&injected_code).is_err(),
                "expected injection payload to be rejected for code_font_family: {bad:?}"
            );
        }

        // Legacy JSON without font fields still parses with defaults
        let legacy: ExportStyleFile = serde_json::from_str(r#"{"name":"Legacy"}"#).unwrap();
        assert_eq!(legacy.font_family, DEFAULT_FONT_FAMILY);
        assert_eq!(legacy.code_font_family, DEFAULT_CODE_FONT_FAMILY);
    }

    #[test]
    fn exports_standalone_html_with_inlined_images_and_style() {
        let dir = temp_dir("html_export");
        let assets = dir.join("assets");
        fs::create_dir_all(&assets).unwrap();
        let png_1x1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE,
        ];
        fs::write(assets.join("pic.png"), png_1x1).unwrap();

        let out_path = dir.join("nested").join("report.html");
        let md = concat!(
            "# Hello <World>\n\n",
            "![pic](assets/pic.png)\n\n",
            "```rust\n",
            "fn main() { let MAX_SIZE = 1; }\n",
            "```\n\n",
            "<script>alert(1)</script>\n",
        );
        let style = default_screen_color_style();
        export_markdown_to_html_with_base_dir(
            "Doc <Title>",
            md,
            &style,
            Some(&dir),
            &out_path,
            false,
        )
        .expect("export standalone html");

        assert!(out_path.is_file());
        let html = fs::read_to_string(&out_path).unwrap();
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("<title>Doc &lt;Title&gt;</title>"));
        assert!(html.contains("data:image/png;base64,"));
        assert!(html.contains(r#"<span class="tok-keyword">fn</span>"#));
        assert!(!html.contains("<script>"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_html_and_css_include_footnotes_frontmatter_and_alerts_styles() {
        let md = concat!(
            "---\n",
            "title: Spec\n",
            "---\n\n",
            "> [!NOTE]\n",
            "> Remember this[^1].\n\n",
            "[^1]: Details here.\n",
        );

        let color_html = build_export_html("Spec", md, &default_screen_color_style()).unwrap();
        assert!(color_html.contains(".footnote-definition"));
        assert!(color_html.contains(".footnote-reference"));
        assert!(color_html.contains(".md-frontmatter"));
        assert!(color_html.contains(".md-alert-note"));
        assert!(color_html.contains(".md-alert-tip"));
        assert!(color_html.contains(".md-alert-important"));
        assert!(color_html.contains(".md-alert-warning"));
        assert!(color_html.contains(".md-alert-caution"));
        let print = build_print_document("Spec", md, &default_print_bw_style()).unwrap();
        for html in [&color_html, &print.html] {
            assert!(html.contains(r#"<details class="md-frontmatter" open="">"#));
            assert!(html.contains(r#"class="md-frontmatter-body">title: Spec</pre>"#));
        }
        assert!(color_html.contains(r#"class="md-alert md-alert-note""#));
        assert!(color_html.contains(r#"class="footnote-reference""#));
        assert!(color_html.contains(r#"class="footnote-definition""#));

        let bw_css = build_export_css(&default_print_bw_style(), Some("#print-sheet")).unwrap();
        assert!(bw_css.contains("#print-sheet .md-frontmatter"));
        assert!(bw_css.contains("#print-sheet .md-alert"));
        assert!(bw_css.contains("#print-sheet .footnote-definition"));
    }
}
