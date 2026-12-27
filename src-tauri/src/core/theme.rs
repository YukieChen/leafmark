//! VS Code Color Theme parser, JSONC stripper, safe `.vsix` (ZIP) loader,
//! TextMate `tokenColors` resolver, Leafmark built-in themes, and persistent `ThemeStore`.

use crate::core::paths::resolve_app_data_dir;
use crate::core::storage::atomic_write_bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use zip::ZipArchive;

/// Maximum uncompressed size allowed for a single entry inside a `.vsix` archive.
pub const MAX_VSIX_ENTRY_BYTES: u64 = 10 * 1024 * 1024;
/// Maximum total uncompressed size allowed across all extracted entries of a `.vsix`.
pub const MAX_VSIX_TOTAL_BYTES: u64 = 10 * 1024 * 1024;
/// Maximum size allowed when importing a local `.vsix` / `.json` theme file.
const MAX_THEME_FILE_BYTES: u64 = 15 * 1024 * 1024;
/// Legacy Marketplace Bear Theme ID migrated seamlessly to `"builtin-bear"`.
const LEGACY_BEAR_THEME_ID: &str = "dahong.theme-bear:bear-theme";
/// Maximum `include` inheritance depth to guard against pathological chains.
const MAX_INCLUDE_DEPTH: usize = 8;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokenStyle {
    pub foreground: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl TokenStyle {
    pub fn fg(color: &str) -> Self {
        Self {
            foreground: Some(color.to_string()),
            bold: false,
            italic: false,
            underline: false,
        }
    }

    pub fn styled(color: &str, bold: bool, italic: bool, underline: bool) -> Self {
        Self {
            foreground: Some(color.to_string()),
            bold,
            italic,
            underline,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyntaxPalette {
    // Markdown tokens
    pub heading: TokenStyle,
    pub bold: TokenStyle,
    pub italic: TokenStyle,
    pub inline_code: TokenStyle,
    pub code_block: TokenStyle,
    pub quote: TokenStyle,
    pub list_marker: TokenStyle,
    pub link: TokenStyle,
    pub link_url: TokenStyle,
    pub punctuation: TokenStyle,
    pub strikethrough: TokenStyle,
    // Code tokens
    pub comment: TokenStyle,
    pub string: TokenStyle,
    pub keyword: TokenStyle,
    pub function: TokenStyle,
    pub number: TokenStyle,
    pub type_name: TokenStyle,
    pub variable: TokenStyle,
    pub operator: TokenStyle,
    pub tag: TokenStyle,
    pub attribute: TokenStyle,
    pub property: TokenStyle,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiPalette {
    pub bg: String,
    pub bg_elevated: String,
    pub bg_tab_bar: String,
    pub bg_tab_active: String,
    pub bg_hover: String,
    pub border: String,
    pub fg: String,
    pub fg_muted: String,
    pub fg_gutter: String,
    pub accent: String,
    pub accent_fg: String,
    pub selection: String,
    pub match_bg: String,
    pub match_active_bg: String,
    pub code_bg: String,
    pub is_dark: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LeafmarkTheme {
    pub id: String,
    pub label: String,
    /// `"builtin"` | `"file"`
    pub source: String,
    pub extension_id: Option<String>,
    pub is_dark: bool,
    pub ui: UiPalette,
    pub syntax: SyntaxPalette,
}

/// Validates that a color string is strictly a CSS hex color
/// (`#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA`) to prevent CSS injection.
pub fn validate_css_hex(raw: &str) -> Option<String> {
    let s = raw.trim();
    let hex = s.strip_prefix('#')?;
    if !matches!(hex.len(), 3 | 4 | 6 | 8) {
        return None;
    }
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(s.to_ascii_lowercase())
}

const MIN_ACCENT_ALPHA: f64 = 0.85;

fn parse_hex_rgba(raw: &str) -> Option<(u8, u8, u8, f64)> {
    let valid = validate_css_hex(raw)?;
    let hex = &valid[1..];
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some((r, g, b, 1.0))
        }
        4 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            let a = f64::from(u8::from_str_radix(&hex[3..4], 16).ok()? * 17) / 255.0;
            Some((r, g, b, a))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b, 1.0))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = f64::from(u8::from_str_radix(&hex[6..8], 16).ok()?) / 255.0;
            Some((r, g, b, a))
        }
        _ => None,
    }
}

fn composite_rgba_over(fg: (u8, u8, u8, f64), bg: (u8, u8, u8)) -> (u8, u8, u8) {
    let a = fg.3.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let r = (f64::from(fg.0) * a + f64::from(bg.0) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    let g = (f64::from(fg.1) * a + f64::from(bg.1) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    let b = (f64::from(fg.2) * a + f64::from(bg.2) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    (r, g, b)
}

fn is_solid_accent_hex(hex: &str) -> bool {
    parse_hex_rgba(hex).is_some_and(|(_, _, _, a)| a >= MIN_ACCENT_ALPHA)
}

fn srgb_to_linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(rgb: (u8, u8, u8)) -> f64 {
    0.2126 * srgb_to_linear(rgb.0) + 0.7152 * srgb_to_linear(rgb.1) + 0.0722 * srgb_to_linear(rgb.2)
}

/// Computes the WCAG 2.1 contrast ratio between two CSS hex colors (`1.0..=21.0`).
/// When `hex1` includes an alpha channel (`#RGBA` / `#RRGGBBAA`), it is alpha-composited
/// over `hex2`'s RGB channels before computing relative luminance.
pub fn contrast_ratio(hex1: &str, hex2: &str) -> Option<f64> {
    let bg_rgba = parse_hex_rgba(hex2)?;
    let bg_rgb = (bg_rgba.0, bg_rgba.1, bg_rgba.2);
    let fg_rgb = composite_rgba_over(parse_hex_rgba(hex1)?, bg_rgb);
    let l1 = relative_luminance(fg_rgb);
    let l2 = relative_luminance(bg_rgb);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    Some((hi + 0.05) / (lo + 0.05))
}

fn ensure_accent_contrast(
    colors: &Map<String, Value>,
    bg_elevated: &str,
    initial_accent: &str,
    initial_accent_fg: &str,
    fallback_accent: &str,
) -> (String, String) {
    let mut accent = initial_accent.to_string();
    if !is_solid_accent_hex(&accent) || contrast_ratio(&accent, bg_elevated).unwrap_or(0.0) < 1.8 {
        let mut chosen = None;
        for key in [
            "focusBorder",
            "textLink.foreground",
            "statusBar.background",
            "activityBar.activeBorder",
        ] {
            if let Some(val) = colors.get(key).and_then(Value::as_str) {
                if let Some(valid) = validate_css_hex(val) {
                    if is_solid_accent_hex(&valid)
                        && contrast_ratio(&valid, bg_elevated).unwrap_or(0.0) >= 1.8
                    {
                        chosen = Some(valid);
                        break;
                    }
                }
            }
        }
        accent = chosen.unwrap_or_else(|| {
            if is_solid_accent_hex(fallback_accent)
                && contrast_ratio(fallback_accent, bg_elevated).unwrap_or(0.0) >= 1.8
            {
                fallback_accent.to_string()
            } else {
                "#3b82f6".to_string()
            }
        });
    }

    let mut accent_fg = initial_accent_fg.to_string();
    if contrast_ratio(&accent_fg, &accent).unwrap_or(0.0) < 4.5 {
        let white_ratio = contrast_ratio("#ffffff", &accent).unwrap_or(0.0);
        let dark_ratio = contrast_ratio("#111827", &accent).unwrap_or(0.0);
        accent_fg = if white_ratio >= dark_ratio {
            "#ffffff".to_string()
        } else {
            "#111827".to_string()
        };
    }

    (accent, accent_fg)
}

fn pick_hex(colors: &Map<String, Value>, keys: &[&str], fallback: &str) -> String {
    for key in keys {
        if let Some(val) = colors.get(*key).and_then(Value::as_str) {
            if let Some(valid) = validate_css_hex(val) {
                return valid;
            }
        }
    }
    fallback.to_string()
}

/// Strips JSONC comments (`// ...`, `/* ... */`) and trailing commas outside string literals.
pub fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut no_comments = String::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' && i + 1 < bytes.len() {
                let ch1 = input[i..].chars().next().unwrap();
                let next1 = i + ch1.len_utf8();
                let ch2 = input[next1..].chars().next().unwrap();
                let next2 = next1 + ch2.len_utf8();
                no_comments.push_str(&input[i..next2]);
                i = next2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            let ch = input[i..].chars().next().unwrap();
            no_comments.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_string = true;
            no_comments.push('"');
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    no_comments.push('\n');
                }
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
            }
            continue;
        }

        let ch = input[i..].chars().next().unwrap();
        no_comments.push(ch);
        i += ch.len_utf8();
    }

    strip_trailing_commas(&no_comments)
}

fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' && i + 1 < bytes.len() {
                let ch1 = input[i..].chars().next().unwrap();
                let next1 = i + ch1.len_utf8();
                let ch2 = input[next1..].chars().next().unwrap();
                let next2 = next1 + ch2.len_utf8();
                out.push_str(&input[i..next2]);
                i = next2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if b == b',' {
            let mut look = i + 1;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < bytes.len() && (bytes[look] == b'}' || bytes[look] == b']') {
                i += 1;
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

pub fn parse_jsonc(input: &str) -> Result<Value, String> {
    let trimmed = input.strip_prefix('\u{feff}').unwrap_or(input);
    let cleaned = strip_jsonc(trimmed);
    serde_json::from_str(&cleaned).map_err(|e| format!("Invalid theme JSON/JSONC: {e}"))
}

/// Validates and normalizes an archive entry path, blocking ZIP Slip (`..`, absolute paths,
/// Windows drive prefixes).
fn normalize_safe_zip_path(raw: &str) -> Result<String, String> {
    let slash_norm = raw.replace('\\', "/");
    if slash_norm.starts_with('/') {
        return Err(format!("Unsafe absolute path in archive: {raw}"));
    }
    let path = Path::new(&slash_norm);
    let mut parts: Vec<&str> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(os) => {
                let s = os
                    .to_str()
                    .ok_or_else(|| format!("Non-UTF-8 path in archive: {raw}"))?;
                if s.contains(':') {
                    return Err(format!("Unsafe drive prefix in archive path: {raw}"));
                }
                parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Unsafe path traversal in archive: {raw}"));
            }
        }
    }
    if parts.is_empty() {
        return Err(format!("Empty path in archive: {raw}"));
    }
    Ok(parts.join("/"))
}

/// Resolves a relative `include` path against `base_dir` without allowing escapes above archive root.
fn resolve_relative_path(base_dir: &str, rel: &str) -> Result<String, String> {
    let rel_norm = rel.replace('\\', "/");
    if rel_norm.starts_with('/') {
        return Err(format!("Absolute include path not allowed: {rel}"));
    }
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').collect()
    };
    for comp in Path::new(&rel_norm).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(os) => {
                let s = os
                    .to_str()
                    .ok_or_else(|| format!("Non-UTF-8 include path: {rel}"))?;
                if s.contains(':') {
                    return Err(format!("Unsafe include path: {rel}"));
                }
                parts.push(s);
            }
            Component::ParentDir => {
                if parts.pop().is_none() {
                    return Err(format!("Include path escapes root: {rel}"));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Unsafe include path: {rel}"));
            }
        }
    }
    if parts.is_empty() {
        return Err(format!("Empty resolved include path: {rel}"));
    }
    Ok(parts.join("/"))
}

fn parent_dir(norm_path: &str) -> &str {
    match norm_path.rfind('/') {
        Some(idx) => &norm_path[..idx],
        None => "",
    }
}

pub fn builtin_light_theme() -> LeafmarkTheme {
    LeafmarkTheme {
        id: "builtin-light".to_string(),
        label: "Leafmark Light".to_string(),
        source: "builtin".to_string(),
        extension_id: None,
        is_dark: false,
        ui: UiPalette {
            bg: "#ffffff".to_string(),
            bg_elevated: "#f6f8fa".to_string(),
            bg_tab_bar: "#f6f8fa".to_string(),
            bg_tab_active: "#ffffff".to_string(),
            bg_hover: "#eaeef2".to_string(),
            border: "#d0d7de".to_string(),
            fg: "#1f2328".to_string(),
            fg_muted: "#59636e".to_string(),
            fg_gutter: "#818b98".to_string(),
            accent: "#0f766e".to_string(),
            accent_fg: "#ffffff".to_string(),
            selection: "#0f766e47".to_string(),
            match_bg: "#fff3b0".to_string(),
            match_active_bg: "#f59e0b".to_string(),
            code_bg: "#f3f5f8".to_string(),
            is_dark: false,
        },
        syntax: SyntaxPalette {
            heading: TokenStyle::styled("#0f766e", true, false, false),
            bold: TokenStyle::styled("#1f2328", true, false, false),
            italic: TokenStyle::styled("#374151", false, true, false),
            inline_code: TokenStyle::fg("#b42318"),
            code_block: TokenStyle::fg("#1f2328"),
            quote: TokenStyle::styled("#59636e", false, true, false),
            list_marker: TokenStyle::fg("#0f766e"),
            link: TokenStyle::styled("#0969da", false, false, true),
            link_url: TokenStyle::fg("#6e7781"),
            punctuation: TokenStyle::fg("#8c959f"),
            strikethrough: TokenStyle::fg("#6e7781"),
            comment: TokenStyle::styled("#6e7781", false, true, false),
            string: TokenStyle::fg("#0a3069"),
            keyword: TokenStyle::styled("#cf222e", false, false, false),
            function: TokenStyle::fg("#8250df"),
            number: TokenStyle::fg("#0550ae"),
            type_name: TokenStyle::fg("#953800"),
            variable: TokenStyle::fg("#1f2328"),
            operator: TokenStyle::fg("#cf222e"),
            tag: TokenStyle::fg("#116329"),
            attribute: TokenStyle::fg("#0550ae"),
            property: TokenStyle::fg("#0550ae"),
        },
    }
}

pub fn builtin_dark_theme() -> LeafmarkTheme {
    LeafmarkTheme {
        id: "builtin-dark".to_string(),
        label: "Leafmark Dark".to_string(),
        source: "builtin".to_string(),
        extension_id: None,
        is_dark: true,
        ui: UiPalette {
            bg: "#15191f".to_string(),
            bg_elevated: "#1c222b".to_string(),
            bg_tab_bar: "#1c222b".to_string(),
            bg_tab_active: "#15191f".to_string(),
            bg_hover: "#262e3a".to_string(),
            border: "#303946".to_string(),
            fg: "#e6edf3".to_string(),
            fg_muted: "#9aa7b4".to_string(),
            fg_gutter: "#6e7b89".to_string(),
            accent: "#2dd4bf".to_string(),
            accent_fg: "#0b1414".to_string(),
            selection: "#2dd4bf52".to_string(),
            match_bg: "#5f4b08".to_string(),
            match_active_bg: "#d97706".to_string(),
            code_bg: "#1f2630".to_string(),
            is_dark: true,
        },
        syntax: SyntaxPalette {
            heading: TokenStyle::styled("#5eead4", true, false, false),
            bold: TokenStyle::styled("#f0f6fc", true, false, false),
            italic: TokenStyle::styled("#d0d7de", false, true, false),
            inline_code: TokenStyle::fg("#ffa198"),
            code_block: TokenStyle::fg("#e6edf3"),
            quote: TokenStyle::styled("#9aa7b4", false, true, false),
            list_marker: TokenStyle::fg("#2dd4bf"),
            link: TokenStyle::styled("#58a6ff", false, false, true),
            link_url: TokenStyle::fg("#7d8590"),
            punctuation: TokenStyle::fg("#6e7681"),
            strikethrough: TokenStyle::fg("#8b949e"),
            comment: TokenStyle::styled("#8b949e", false, true, false),
            string: TokenStyle::fg("#a5d6ff"),
            keyword: TokenStyle::fg("#ff7b72"),
            function: TokenStyle::fg("#d2a8ff"),
            number: TokenStyle::fg("#79c0ff"),
            type_name: TokenStyle::fg("#ffa657"),
            variable: TokenStyle::fg("#e6edf3"),
            operator: TokenStyle::fg("#ff7b72"),
            tag: TokenStyle::fg("#7ee787"),
            attribute: TokenStyle::fg("#79c0ff"),
            property: TokenStyle::fg("#79c0ff"),
        },
    }
}

pub fn builtin_bear_theme() -> LeafmarkTheme {
    LeafmarkTheme {
        id: "builtin-bear".to_string(),
        label: "Bear Theme".to_string(),
        source: "builtin".to_string(),
        extension_id: None,
        is_dark: true,
        ui: UiPalette {
            bg: "#1f2023".to_string(),
            bg_elevated: "#26282d".to_string(),
            bg_tab_bar: "#212121".to_string(),
            bg_tab_active: "#1f2023".to_string(),
            bg_hover: "#3a3e47".to_string(),
            border: "#3a3e47".to_string(),
            fg: "#bcb28d".to_string(),
            fg_muted: "#bcb28d".to_string(),
            fg_gutter: "#43474c".to_string(),
            accent: "#dda52d".to_string(),
            accent_fg: "#0b1414".to_string(),
            selection: "#2c5a65".to_string(),
            match_bg: "#2c5a65".to_string(),
            match_active_bg: "#dda52d".to_string(),
            code_bg: "#282b31".to_string(),
            is_dark: true,
        },
        syntax: SyntaxPalette {
            heading: TokenStyle::styled("#e03c8a", true, false, false),
            bold: TokenStyle::styled("#58b2dc", true, false, false),
            italic: TokenStyle::styled("#d0d7de", false, true, false),
            inline_code: TokenStyle::fg("#e6844f"),
            code_block: TokenStyle::fg("#bcb28d"),
            quote: TokenStyle::styled("#707c74", false, true, false),
            list_marker: TokenStyle::fg("#dda52d"),
            link: TokenStyle::styled("#58b2dc", false, false, true),
            link_url: TokenStyle::styled("#58b2dc", false, false, true),
            punctuation: TokenStyle::fg("#6e7681"),
            strikethrough: TokenStyle::styled("#707c74", false, true, false),
            comment: TokenStyle::styled("#707c74", false, true, false),
            string: TokenStyle::fg("#66a866"),
            keyword: TokenStyle::fg("#58b2dc"),
            function: TokenStyle::fg("#58b2dc"),
            number: TokenStyle::fg("#58b2dc"),
            type_name: TokenStyle::fg("#58b2dc"),
            variable: TokenStyle::fg("#e6844f"),
            operator: TokenStyle::fg("#66a866"),
            tag: TokenStyle::fg("#e03c8a"),
            attribute: TokenStyle::fg("#e6844f"),
            property: TokenStyle::fg("#e6844f"),
        },
    }
}

pub const BUILTIN_ONE_MONOKAI_CLASSIC_ID: &str = "builtin-one-monokai-classic";
pub const BUILTIN_ONE_DARK_PRO_ID: &str = "builtin-one-dark-pro";
pub const BUILTIN_BLULOCO_LIGHT_ID: &str = "builtin-bluloco-light";

fn builtin_one_monokai_classic_theme() -> LeafmarkTheme {
    LeafmarkTheme {
        id: BUILTIN_ONE_MONOKAI_CLASSIC_ID.into(),
        label: "One Monokai Classic".into(),
        source: "builtin".into(),
        extension_id: None,
        is_dark: true,
        ui: UiPalette {
            bg: "#282c34".into(),
            bg_elevated: "#21252b".into(),
            bg_tab_bar: "#21252b".into(),
            bg_tab_active: "#383e4a".into(),
            bg_hover: "#292d35".into(),
            border: "#181a1f".into(),
            fg: "#e6edf3".into(),
            fg_muted: "#9aa7b4".into(),
            fg_gutter: "#495162".into(),
            accent: "#528bff".into(),
            accent_fg: "#0b1414".into(),
            selection: "#3e4451".into(),
            match_bg: "#314365".into(),
            match_active_bg: "#42557b".into(),
            code_bg: "#21252b".into(),
            is_dark: true,
        },
        syntax: SyntaxPalette {
            heading: TokenStyle::styled("#e06c75", true, false, false),
            bold: TokenStyle::styled("#f0f6fc", true, false, false),
            italic: TokenStyle::styled("#d0d7de", false, true, false),
            inline_code: TokenStyle::fg("#56b6c2"),
            code_block: TokenStyle::fg("#e6edf3"),
            quote: TokenStyle::styled("#98c379", false, true, false),
            list_marker: TokenStyle::fg("#2dd4bf"),
            link: TokenStyle::styled("#61afef", false, false, true),
            link_url: TokenStyle::fg("#61afef"),
            punctuation: TokenStyle::fg("#676f7d"),
            strikethrough: TokenStyle::fg("#676f7d"),
            comment: TokenStyle::styled("#676f7d", false, true, false),
            string: TokenStyle::fg("#e5c07b"),
            keyword: TokenStyle::fg("#56b6c2"),
            function: TokenStyle::fg("#98c379"),
            number: TokenStyle::fg("#56b6c2"),
            type_name: TokenStyle::fg("#61afef"),
            variable: TokenStyle::styled("#d19a66", false, true, false),
            operator: TokenStyle::fg("#abb2bf"),
            tag: TokenStyle::fg("#e06c75"),
            attribute: TokenStyle::fg("#98c379"),
            property: TokenStyle::fg("#56b6c2"),
        },
    }
}

fn builtin_one_dark_pro_theme() -> LeafmarkTheme {
    LeafmarkTheme {
        id: BUILTIN_ONE_DARK_PRO_ID.into(),
        label: "One Dark Pro".into(),
        source: "builtin".into(),
        extension_id: None,
        is_dark: true,
        ui: UiPalette {
            bg: "#282c34".into(),
            bg_elevated: "#21252b".into(),
            bg_tab_bar: "#21252b".into(),
            bg_tab_active: "#282c34".into(),
            bg_hover: "#2c313a".into(),
            border: "#3e4452".into(),
            fg: "#abb2bf".into(),
            fg_muted: "#abb2bf".into(),
            fg_gutter: "#495162".into(),
            accent: "#61afef".into(),
            accent_fg: "#0b1414".into(),
            selection: "#67769660".into(),
            match_bg: "#ffffff22".into(),
            match_active_bg: "#d19a6644".into(),
            code_bg: "#21252b".into(),
            is_dark: true,
        },
        syntax: SyntaxPalette {
            heading: TokenStyle::styled("#e06c75", true, false, false),
            bold: TokenStyle::styled("#d19a66", true, false, false),
            italic: TokenStyle::styled("#c678dd", false, true, false),
            inline_code: TokenStyle::fg("#98c379"),
            code_block: TokenStyle::fg("#abb2bf"),
            quote: TokenStyle::styled("#5c6370", false, true, false),
            list_marker: TokenStyle::fg("#e5c07b"),
            link: TokenStyle::styled("#61afef", false, false, true),
            link_url: TokenStyle::styled("#c678dd", false, false, true),
            punctuation: TokenStyle::fg("#e06c75"),
            strikethrough: TokenStyle::styled("#7f848e", false, true, false),
            comment: TokenStyle::styled("#7f848e", false, true, false),
            string: TokenStyle::fg("#98c379"),
            keyword: TokenStyle::fg("#c678dd"),
            function: TokenStyle::fg("#61afef"),
            number: TokenStyle::fg("#d19a66"),
            type_name: TokenStyle::fg("#e5c07b"),
            variable: TokenStyle::styled("#e06c75", false, true, false),
            operator: TokenStyle::fg("#abb2bf"),
            tag: TokenStyle::fg("#e06c75"),
            attribute: TokenStyle::fg("#d19a66"),
            property: TokenStyle::fg("#e06c75"),
        },
    }
}

fn builtin_bluloco_light_theme() -> LeafmarkTheme {
    LeafmarkTheme {
        id: BUILTIN_BLULOCO_LIGHT_ID.into(),
        label: "Bluloco Light".into(),
        source: "builtin".into(),
        extension_id: None,
        is_dark: false,
        ui: UiPalette {
            bg: "#f9f9f9".into(),
            bg_elevated: "#e8e8e8".into(),
            bg_tab_bar: "#e8e8e8".into(),
            bg_tab_active: "#f9f9f9".into(),
            bg_hover: "#f1f1f1".into(),
            border: "#d5d7d8".into(),
            fg: "#383a42".into(),
            fg_muted: "#a0a1a7".into(),
            fg_gutter: "#a0a1a7".into(),
            accent: "#0083c0".into(),
            accent_fg: "#111827".into(),
            selection: "#d2ecff".into(),
            match_bg: "#99e5c2c5".into(),
            match_active_bg: "#99e5c2c5".into(),
            code_bg: "#d5d7d8".into(),
            is_dark: false,
        },
        syntax: SyntaxPalette {
            heading: TokenStyle::fg("#c5a332"),
            bold: TokenStyle::styled("#d52753", true, false, false),
            italic: TokenStyle::styled("#df631c", false, true, false),
            inline_code: TokenStyle::fg("#a05a48"),
            code_block: TokenStyle::fg("#a05a48"),
            quote: TokenStyle::styled("#823ff1", false, true, false),
            list_marker: TokenStyle::fg("#7a82da"),
            link: TokenStyle::styled("#275fe4", false, false, true),
            link_url: TokenStyle::fg("#0098dd"),
            punctuation: TokenStyle::fg("#7a82da"),
            strikethrough: TokenStyle::fg("#a0a1a7"),
            comment: TokenStyle::styled("#a0a1a7", false, true, false),
            string: TokenStyle::fg("#c5a332"),
            keyword: TokenStyle::fg("#0098dd"),
            function: TokenStyle::fg("#23974a"),
            number: TokenStyle::fg("#0098dd"),
            type_name: TokenStyle::fg("#d52753"),
            variable: TokenStyle::fg("#40b8c5"),
            operator: TokenStyle::fg("#7a82da"),
            tag: TokenStyle::fg("#275fe4"),
            attribute: TokenStyle::fg("#df631c"),
            property: TokenStyle::fg("#a05a48"),
        },
    }
}

static BUILTIN_THEMES: std::sync::LazyLock<[LeafmarkTheme; 6]> = std::sync::LazyLock::new(|| {
    [
        builtin_light_theme(),
        builtin_dark_theme(),
        builtin_bear_theme(),
        builtin_one_monokai_classic_theme(),
        builtin_one_dark_pro_theme(),
        builtin_bluloco_light_theme(),
    ]
});

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallThemeResult {
    pub installed: Vec<LeafmarkTheme>,
    pub active_theme: LeafmarkTheme,
    pub themes: Vec<LeafmarkTheme>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedThemeState {
    active_theme_id: Option<String>,
    installed: Vec<LeafmarkTheme>,
}

/// Persistent manager for built-in and locally imported Leafmark themes.
pub struct ThemeStore {
    dir: PathBuf,
    active_theme_id: String,
    installed: Vec<LeafmarkTheme>,
}

impl ThemeStore {
    pub fn default_dir() -> PathBuf {
        resolve_app_data_dir().join("themes")
    }

    pub fn load_default() -> Self {
        Self::load_in_dir(Self::default_dir())
    }

    pub fn load_in_dir(dir: PathBuf) -> Self {
        let state_path = dir.join("themes.json");
        let persisted = fs::read_to_string(&state_path)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedThemeState>(&s).ok())
            .unwrap_or_default();

        let mut migrated = false;
        let mut active_theme_id = persisted
            .active_theme_id
            .unwrap_or_else(|| "builtin-light".to_string());
        if active_theme_id == LEGACY_BEAR_THEME_ID {
            active_theme_id = "builtin-bear".to_string();
            migrated = true;
        }

        let orig_installed_len = persisted.installed.len();
        let installed: Vec<LeafmarkTheme> = persisted
            .installed
            .into_iter()
            .filter(|t| t.source != "builtin" && t.id != LEGACY_BEAR_THEME_ID)
            .collect();
        if installed.len() != orig_installed_len {
            migrated = true;
        }

        let mut store = Self {
            dir,
            active_theme_id,
            installed,
        };

        // Ensure active_theme_id always resolves to an existing theme
        if store.find_theme(&store.active_theme_id).is_none() {
            store.active_theme_id = "builtin-light".to_string();
        }
        if migrated {
            let _ = store.persist();
        }
        store
    }

    pub fn load_from_dir(dir: PathBuf) -> Self {
        Self::load_in_dir(dir)
    }

    fn persist(&self) -> Result<(), String> {
        let state = PersistedThemeState {
            active_theme_id: Some(self.active_theme_id.clone()),
            installed: self.installed.clone(),
        };
        let json = serde_json::to_vec_pretty(&state)
            .map_err(|e| format!("Failed to serialize theme state: {e}"))?;

        let target_path = self.dir.join("themes.json");
        atomic_write_bytes(&target_path, &json)
    }

    fn find_theme(&self, theme_id: &str) -> Option<LeafmarkTheme> {
        BUILTIN_THEMES
            .iter()
            .chain(&self.installed)
            .find(|t| t.id == theme_id)
            .cloned()
    }

    pub fn list_themes(&self) -> Vec<LeafmarkTheme> {
        BUILTIN_THEMES
            .iter()
            .chain(&self.installed)
            .cloned()
            .collect()
    }

    pub fn active_theme(&self) -> LeafmarkTheme {
        self.find_theme(&self.active_theme_id)
            .unwrap_or_else(builtin_light_theme)
    }

    pub fn set_active_theme(&mut self, theme_id: &str) -> Result<LeafmarkTheme, String> {
        let theme = self
            .find_theme(theme_id)
            .ok_or_else(|| format!("Theme not found: {theme_id}"))?;
        self.active_theme_id = theme.id.clone();
        self.persist()?;
        Ok(theme)
    }

    pub fn install_themes(
        &mut self,
        themes: Vec<LeafmarkTheme>,
        activate_first: bool,
    ) -> Result<InstallThemeResult, String> {
        if themes.is_empty() {
            return Err("No themes available to install".to_string());
        }
        let first_id = themes[0].id.clone();
        for theme in &themes {
            if let Some(existing) = self.installed.iter_mut().find(|t| t.id == theme.id) {
                *existing = theme.clone();
            } else {
                self.installed.push(theme.clone());
            }
        }
        if activate_first {
            self.active_theme_id = first_id;
        }
        self.persist()?;

        Ok(InstallThemeResult {
            installed: themes,
            active_theme: self.active_theme(),
            themes: self.list_themes(),
        })
    }

    pub fn install_theme_from_file(&mut self, path: &Path) -> Result<InstallThemeResult, String> {
        let meta = fs::metadata(path)
            .map_err(|e| format!("Failed to inspect file '{}': {e}", path.display()))?;
        if meta.len() > MAX_THEME_FILE_BYTES {
            return Err("Theme file exceeds limit (15 MB)".to_string());
        }
        let bytes = fs::read(path)
            .map_err(|e| format!("Failed to read theme file '{}': {e}", path.display()))?;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let themes = if ext == "vsix" || ext == "zip" {
            load_themes_from_vsix_bytes(&bytes, "file", None)?
        } else if ext == "json" || ext == "jsonc" {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported Theme");
            vec![load_theme_from_json_bytes(&bytes, stem, "file", None)?]
        } else {
            return Err(
                "Unsupported theme format; please select a .vsix or .json file".to_string(),
            );
        };

        self.install_themes(themes, true)
    }

    pub fn delete_theme(&mut self, theme_id: &str) -> Result<LeafmarkTheme, String> {
        if BUILTIN_THEMES.iter().any(|t| t.id == theme_id) {
            return Err("Built-in themes cannot be deleted".to_string());
        }
        let before = self.installed.len();
        self.installed.retain(|t| t.id != theme_id);
        if self.installed.len() == before {
            return Err(format!("Theme not found for deletion: {theme_id}"));
        }
        if self.active_theme_id == theme_id {
            self.active_theme_id = "builtin-light".to_string();
        }
        self.persist()?;
        Ok(self.active_theme())
    }
}

#[derive(Debug, Clone)]
struct TokenRule {
    scopes: Vec<String>,
    foreground: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
}

fn parse_token_rules(raw: Option<&Value>) -> Vec<TokenRule> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut rules = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(settings) = item.get("settings").and_then(Value::as_object) else {
            continue;
        };
        let foreground = settings
            .get("foreground")
            .and_then(Value::as_str)
            .and_then(validate_css_hex);

        let (bold, italic, underline) = match settings.get("fontStyle").and_then(Value::as_str) {
            Some(fs) => {
                let lower = fs.to_ascii_lowercase();
                if lower.trim().is_empty() {
                    (Some(false), Some(false), Some(false))
                } else {
                    (
                        Some(lower.contains("bold")),
                        Some(lower.contains("italic")),
                        Some(lower.contains("underline")),
                    )
                }
            }
            None => (None, None, None),
        };

        if foreground.is_none() && bold.is_none() && italic.is_none() && underline.is_none() {
            continue;
        }

        let scopes: Vec<String> = match item.get("scope") {
            Some(Value::String(s)) => s
                .split(',')
                .map(|part| part.trim().to_ascii_lowercase())
                .filter(|part| !part.is_empty())
                .collect(),
            Some(Value::Array(list)) => list
                .iter()
                .filter_map(Value::as_str)
                .flat_map(|s| s.split(','))
                .map(|part| part.trim().to_ascii_lowercase())
                .filter(|part| !part.is_empty())
                .collect(),
            _ => continue,
        };

        if !scopes.is_empty() {
            rules.push(TokenRule {
                scopes,
                foreground,
                bold,
                italic,
                underline,
            });
        }
    }
    rules
}

/// Computes TextMate match specificity between a rule scope and a target scope.
/// Exact match wins over prefix match; longer rule scope wins over shorter.
fn scope_specificity(rule_scope: &str, target: &str) -> Option<usize> {
    if rule_scope == target {
        return Some(1000 + rule_scope.len());
    }
    if target.len() > rule_scope.len()
        && target.starts_with(rule_scope)
        && target.as_bytes()[rule_scope.len()] == b'.'
    {
        return Some(rule_scope.len());
    }
    None
}

fn resolve_token_style(rules: &[TokenRule], targets: &[&str], fallback: &TokenStyle) -> TokenStyle {
    let mut best_fg: Option<(usize, usize, &str)> = None;
    let mut best_bold: Option<(usize, usize, bool)> = None;
    let mut best_italic: Option<(usize, usize, bool)> = None;
    let mut best_underline: Option<(usize, usize, bool)> = None;

    for (rule_idx, rule) in rules.iter().enumerate() {
        let mut best_score_for_rule: Option<usize> = None;
        for (target_idx, target) in targets.iter().enumerate() {
            // Slight bonus for earlier (more specific) candidate target
            let target_bonus = (targets.len().saturating_sub(target_idx)) * 10;
            for scope in &rule.scopes {
                if let Some(spec) = scope_specificity(scope, target) {
                    let score = spec * 100 + target_bonus;
                    best_score_for_rule = Some(match best_score_for_rule {
                        Some(prev) if prev > score => prev,
                        _ => score,
                    });
                }
            }
        }

        let Some(score) = best_score_for_rule else {
            continue;
        };

        if let Some(ref fg) = rule.foreground {
            if best_fg.is_none_or(|(s, idx, _)| (score, rule_idx) >= (s, idx)) {
                best_fg = Some((score, rule_idx, fg.as_str()));
            }
        }
        if let Some(b) = rule.bold {
            if best_bold.is_none_or(|(s, idx, _)| (score, rule_idx) >= (s, idx)) {
                best_bold = Some((score, rule_idx, b));
            }
        }
        if let Some(it) = rule.italic {
            if best_italic.is_none_or(|(s, idx, _)| (score, rule_idx) >= (s, idx)) {
                best_italic = Some((score, rule_idx, it));
            }
        }
        if let Some(ul) = rule.underline {
            if best_underline.is_none_or(|(s, idx, _)| (score, rule_idx) >= (s, idx)) {
                best_underline = Some((score, rule_idx, ul));
            }
        }
    }

    TokenStyle {
        foreground: best_fg
            .map(|(_, _, fg)| fg.to_string())
            .or_else(|| fallback.foreground.clone()),
        bold: best_bold.map(|(_, _, v)| v).unwrap_or(fallback.bold),
        italic: best_italic.map(|(_, _, v)| v).unwrap_or(fallback.italic),
        underline: best_underline
            .map(|(_, _, v)| v)
            .unwrap_or(fallback.underline),
    }
}

fn determine_is_dark(ui_theme: Option<&str>, theme_type: Option<&str>) -> bool {
    if let Some(t) = ui_theme.or(theme_type) {
        let lower = t.to_ascii_lowercase();
        if lower == "vs" || lower == "hc-light" || lower == "light" {
            return false;
        }
        if lower == "vs-dark" || lower == "hc-black" || lower == "dark" {
            return true;
        }
    }
    true
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Allocates a unique slug within a single `.vsix` package, falling back to `"theme"`
/// when the raw label yields an empty slug and appending `-2`, `-3`, ... on collisions.
fn allocate_unique_slug(raw: &str, used_slugs: &mut HashSet<String>) -> String {
    let base = slugify_id(raw);
    let base = if base.is_empty() {
        "theme".to_string()
    } else {
        base
    };
    if used_slugs.insert(base.clone()) {
        return base;
    }
    let mut counter = 2usize;
    loop {
        let candidate = format!("{base}-{counter}");
        if used_slugs.insert(candidate.clone()) {
            return candidate;
        }
        counter += 1;
    }
}

/// Converts a merged VS Code color theme JSON value into a sanitized `LeafmarkTheme`.
pub fn build_leafmark_theme(
    id: String,
    label: String,
    source: &str,
    extension_id: Option<String>,
    ui_theme_hint: Option<&str>,
    merged_json: &Value,
) -> LeafmarkTheme {
    let theme_type = merged_json.get("type").and_then(Value::as_str);
    let is_dark = determine_is_dark(ui_theme_hint, theme_type);
    let base = if is_dark {
        builtin_dark_theme()
    } else {
        builtin_light_theme()
    };

    let empty_map = Map::new();
    let colors = merged_json
        .get("colors")
        .and_then(Value::as_object)
        .unwrap_or(&empty_map);

    let bg = pick_hex(colors, &["editor.background"], &base.ui.bg);
    let bg_elevated = pick_hex(
        colors,
        &[
            "sideBar.background",
            "editorWidget.background",
            "panel.background",
        ],
        &base.ui.bg_elevated,
    );
    let bg_tab_bar = pick_hex(
        colors,
        &[
            "editorGroupHeader.tabsBackground",
            "titleBar.activeBackground",
            "sideBar.background",
        ],
        &base.ui.bg_tab_bar,
    );
    let bg_tab_active = pick_hex(colors, &["tab.activeBackground", "editor.background"], &bg);
    let bg_hover = pick_hex(
        colors,
        &[
            "list.hoverBackground",
            "toolbar.hoverBackground",
            "tab.hoverBackground",
        ],
        &base.ui.bg_hover,
    );
    let border = pick_hex(
        colors,
        &[
            "panel.border",
            "sideBar.border",
            "tab.border",
            "editorGroup.border",
        ],
        &base.ui.border,
    );
    let fg = pick_hex(colors, &["editor.foreground", "foreground"], &base.ui.fg);
    let fg_muted = pick_hex(
        colors,
        &[
            "descriptionForeground",
            "tab.inactiveForeground",
            "sideBar.foreground",
        ],
        &base.ui.fg_muted,
    );
    let fg_gutter = pick_hex(
        colors,
        &["editorLineNumber.foreground", "descriptionForeground"],
        &base.ui.fg_gutter,
    );
    let raw_accent = pick_hex(
        colors,
        &[
            "button.background",
            "focusBorder",
            "textLink.foreground",
            "activityBar.activeBorder",
        ],
        &base.ui.accent,
    );
    let raw_accent_fg = pick_hex(colors, &["button.foreground"], &base.ui.accent_fg);
    let (accent, accent_fg) = ensure_accent_contrast(
        colors,
        &bg_elevated,
        &raw_accent,
        &raw_accent_fg,
        &base.ui.accent,
    );
    let selection = pick_hex(
        colors,
        &[
            "editor.selectionBackground",
            "list.activeSelectionBackground",
        ],
        &base.ui.selection,
    );
    let match_bg = pick_hex(
        colors,
        &[
            "editor.findMatchHighlightBackground",
            "editor.findMatchBackground",
        ],
        &base.ui.match_bg,
    );
    let match_active_bg = pick_hex(
        colors,
        &["editor.findMatchBackground", "focusBorder"],
        &base.ui.match_active_bg,
    );
    let code_bg = pick_hex(
        colors,
        &[
            "textCodeBlock.background",
            "editorWidget.background",
            "sideBar.background",
        ],
        &base.ui.code_bg,
    );

    let rules = parse_token_rules(merged_json.get("tokenColors"));
    let bs = &base.syntax;

    let syntax = SyntaxPalette {
        heading: resolve_token_style(
            &rules,
            &[
                "markup.heading.markdown",
                "markup.heading",
                "entity.name.section.markdown",
                "entity.name.section",
            ],
            &bs.heading,
        ),
        bold: resolve_token_style(&rules, &["markup.bold.markdown", "markup.bold"], &bs.bold),
        italic: resolve_token_style(
            &rules,
            &["markup.italic.markdown", "markup.italic"],
            &bs.italic,
        ),
        inline_code: resolve_token_style(
            &rules,
            &[
                "markup.inline.raw.string.markdown",
                "markup.inline.raw.markdown",
                "markup.inline.raw",
            ],
            &bs.inline_code,
        ),
        code_block: resolve_token_style(
            &rules,
            &[
                "markup.fenced_code.block.markdown",
                "markup.raw.block",
                "markup.raw",
            ],
            &TokenStyle::fg(&fg),
        ),
        quote: resolve_token_style(
            &rules,
            &["markup.quote.markdown", "markup.quote", "comment"],
            &bs.quote,
        ),
        list_marker: resolve_token_style(
            &rules,
            &[
                "punctuation.definition.list.begin.markdown",
                "markup.list.numbered.markdown",
                "markup.list.unnumbered.markdown",
                "markup.list",
            ],
            &bs.list_marker,
        ),
        link: resolve_token_style(
            &rules,
            &[
                "string.other.link.title.markdown",
                "markup.underline.link.markdown",
                "markup.underline.link",
            ],
            &bs.link,
        ),
        link_url: resolve_token_style(
            &rules,
            &[
                "markup.underline.link.markdown",
                "markup.underline.link",
                "meta.link",
            ],
            &bs.link_url,
        ),
        punctuation: resolve_token_style(
            &rules,
            &[
                "punctuation.definition.markdown",
                "punctuation.definition.heading.markdown",
                "punctuation",
            ],
            &bs.punctuation,
        ),
        strikethrough: resolve_token_style(
            &rules,
            &[
                "markup.strikethrough.markdown",
                "markup.strikethrough",
                "comment",
            ],
            &bs.strikethrough,
        ),
        comment: resolve_token_style(
            &rules,
            &["comment.line", "comment.block", "comment"],
            &bs.comment,
        ),
        string: resolve_token_style(
            &rules,
            &["string.quoted.double", "string.quoted", "string"],
            &bs.string,
        ),
        keyword: resolve_token_style(
            &rules,
            &["keyword.control", "storage.type", "keyword"],
            &bs.keyword,
        ),
        function: resolve_token_style(
            &rules,
            &["entity.name.function", "support.function"],
            &bs.function,
        ),
        number: resolve_token_style(
            &rules,
            &["constant.numeric", "constant.language"],
            &bs.number,
        ),
        type_name: resolve_token_style(
            &rules,
            &[
                "entity.name.type",
                "entity.name.class",
                "support.type",
                "support.class",
            ],
            &bs.type_name,
        ),
        variable: resolve_token_style(
            &rules,
            &["variable.other.readwrite", "variable.parameter", "variable"],
            &TokenStyle::fg(&fg),
        ),
        operator: resolve_token_style(
            &rules,
            &["keyword.operator", "punctuation.separator"],
            &bs.operator,
        ),
        tag: resolve_token_style(&rules, &["entity.name.tag"], &bs.tag),
        attribute: resolve_token_style(&rules, &["entity.other.attribute-name"], &bs.attribute),
        property: resolve_token_style(
            &rules,
            &[
                "support.type.property-name.json",
                "support.type.property-name",
                "variable.other.property",
            ],
            &bs.property,
        ),
    };

    LeafmarkTheme {
        id,
        label,
        source: source.to_string(),
        extension_id,
        is_dark,
        ui: UiPalette {
            bg,
            bg_elevated,
            bg_tab_bar,
            bg_tab_active,
            bg_hover,
            border,
            fg,
            fg_muted,
            fg_gutter,
            accent,
            accent_fg,
            selection,
            match_bg,
            match_active_bg,
            code_bg,
            is_dark,
        },
        syntax,
    }
}

fn merge_theme_json_recursive(
    norm_path: &str,
    files: &HashMap<String, Vec<u8>>,
    visited: &mut HashSet<String>,
    depth: usize,
) -> Result<Value, String> {
    if depth > MAX_INCLUDE_DEPTH {
        return Err(format!(
            "Theme include nesting exceeds limit ({MAX_INCLUDE_DEPTH})"
        ));
    }
    let lookup_key = norm_path.to_ascii_lowercase();
    if !visited.insert(lookup_key.clone()) {
        return Err(format!("Circular theme include detected: {norm_path}"));
    }

    let bytes = files
        .get(&lookup_key)
        .ok_or_else(|| format!("Theme file not found in archive: {norm_path}"))?;
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("Theme file is not valid UTF-8: {norm_path}"))?;
    let mut current = parse_jsonc(text)?;

    let include_rel = current
        .get("include")
        .and_then(Value::as_str)
        .map(|s| s.to_string());

    if let Some(rel) = include_rel {
        let base_dir = parent_dir(norm_path);
        let inc_path = resolve_relative_path(base_dir, &rel)?;
        let parent_val = merge_theme_json_recursive(&inc_path, files, visited, depth + 1)?;
        current = merge_theme_values(parent_val, current);
    }

    visited.remove(&lookup_key);
    Ok(current)
}

fn merge_theme_values(parent: Value, child: Value) -> Value {
    let mut merged = match parent {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let child_map = match child {
        Value::Object(m) => m,
        _ => return Value::Object(merged),
    };

    // Merge colors object (child overrides parent)
    let mut merged_colors = merged
        .remove("colors")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    if let Some(Value::Object(child_colors)) = child_map.get("colors") {
        for (k, v) in child_colors {
            merged_colors.insert(k.clone(), v.clone());
        }
    }

    // Merge tokenColors array (parent first, child appended so child wins)
    let mut merged_tokens = merged
        .remove("tokenColors")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    if let Some(Value::Array(child_tokens)) = child_map.get("tokenColors") {
        merged_tokens.extend(child_tokens.iter().cloned());
    }

    for (k, v) in child_map {
        if k != "colors" && k != "tokenColors" && k != "include" {
            merged.insert(k, v);
        }
    }
    merged.insert("colors".to_string(), Value::Object(merged_colors));
    merged.insert("tokenColors".to_string(), Value::Array(merged_tokens));
    Value::Object(merged)
}

/// Loads a single standalone VS Code Color Theme `.json` / `.jsonc` file from raw bytes.
pub fn load_theme_from_json_bytes(
    bytes: &[u8],
    label_hint: &str,
    source: &str,
    extension_id: Option<String>,
) -> Result<LeafmarkTheme, String> {
    if bytes.len() as u64 > MAX_VSIX_ENTRY_BYTES {
        return Err("Theme JSON file exceeds maximum allowed size (10 MB)".to_string());
    }
    let text =
        std::str::from_utf8(bytes).map_err(|_| "Theme file is not valid UTF-8".to_string())?;
    let val = parse_jsonc(text)?;
    let label = val
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(label_hint)
        .to_string();
    let slug = slugify_id(&label);
    let id = match &extension_id {
        Some(ext) => format!(
            "{}:{}",
            ext.to_ascii_lowercase(),
            if slug.is_empty() { "theme" } else { &slug }
        ),
        None => format!("file-{}", if slug.is_empty() { "theme" } else { &slug }),
    };
    Ok(build_leafmark_theme(
        id,
        label,
        source,
        extension_id,
        None,
        &val,
    ))
}

/// Safely extracts and parses all contributed VS Code Color Themes from a `.vsix` ZIP archive.
/// Defends against ZIP Slip path traversal and ZIP bomb decompression inflation.
pub fn load_themes_from_vsix_bytes(
    vsix_bytes: &[u8],
    source: &str,
    extension_id_override: Option<String>,
) -> Result<Vec<LeafmarkTheme>, String> {
    let reader = Cursor::new(vsix_bytes);
    let mut archive =
        ZipArchive::new(reader).map_err(|e| format!("Invalid .vsix ZIP archive: {e}"))?;

    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut total_bytes: u64 = 0;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("Failed to read .vsix entry #{idx}: {e}"))?;
        let raw_name = entry.name().to_string();
        if entry.is_dir() {
            continue;
        }
        let norm_name = normalize_safe_zip_path(&raw_name)?;

        // Check declared size early, AND enforce hard read limit via take().
        if entry.size() > MAX_VSIX_ENTRY_BYTES {
            return Err(format!(
                "Entry '{norm_name}' exceeds single-file limit ({MAX_VSIX_ENTRY_BYTES} bytes)"
            ));
        }

        let lower = norm_name.to_ascii_lowercase();
        let is_needed = lower == "extension/package.json"
            || lower.ends_with(".json")
            || lower.ends_with(".jsonc");
        if !is_needed {
            continue;
        }

        let mut buf = Vec::new();
        entry
            .take(MAX_VSIX_ENTRY_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("Failed to extract '{norm_name}': {e}"))?;
        if buf.len() as u64 > MAX_VSIX_ENTRY_BYTES {
            return Err(format!(
                "Entry '{norm_name}' exceeded maximum decompressed size ({MAX_VSIX_ENTRY_BYTES} bytes)"
            ));
        }
        total_bytes = total_bytes
            .checked_add(buf.len() as u64)
            .ok_or_else(|| "Archive total size overflow".to_string())?;
        if total_bytes > MAX_VSIX_TOTAL_BYTES {
            return Err(format!(
                ".vsix archive exceeds total decompressed limit ({MAX_VSIX_TOTAL_BYTES} bytes)"
            ));
        }
        files.insert(lower, buf);
    }

    let pkg_bytes = files
        .get("extension/package.json")
        .ok_or_else(|| ".vsix missing extension/package.json".to_string())?;
    let pkg_text = std::str::from_utf8(pkg_bytes)
        .map_err(|_| "package.json is not valid UTF-8".to_string())?;
    let pkg: Value = parse_jsonc(pkg_text)?;

    let ext_id = extension_id_override.or_else(|| {
        let pub_name = pkg.get("publisher").and_then(Value::as_str)?;
        let pkg_name = pkg.get("name").and_then(Value::as_str)?;
        Some(format!("{pub_name}.{pkg_name}"))
    });

    let theme_entries = pkg
        .get("contributes")
        .and_then(|c| c.get("themes"))
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "This .vsix package does not contribute any VS Code color themes".to_string()
        })?;

    if theme_entries.is_empty() {
        return Err("No themes found in contributes.themes".to_string());
    }

    let mut themes = Vec::with_capacity(theme_entries.len());
    let mut used_slugs: HashSet<String> = HashSet::new();
    for (idx, entry) in theme_entries.iter().enumerate() {
        let Some(rel_path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let theme_zip_path = resolve_relative_path("extension", rel_path)?;
        let theme_zip_lower = theme_zip_path.to_ascii_lowercase();
        if !theme_zip_lower.ends_with(".json") && !theme_zip_lower.ends_with(".jsonc") {
            continue;
        }
        let mut visited = HashSet::new();
        let merged = merge_theme_json_recursive(&theme_zip_path, &files, &mut visited, 0)?;

        let label = entry
            .get("label")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| entry.get("id").and_then(Value::as_str))
            .or_else(|| merged.get("name").and_then(Value::as_str))
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("Theme {}", idx + 1));

        let ui_theme = entry.get("uiTheme").and_then(Value::as_str);
        let slug = allocate_unique_slug(&label, &mut used_slugs);
        let id = match &ext_id {
            Some(ext) => format!("{}:{}", ext.to_ascii_lowercase(), slug),
            None => format!("vsix-{slug}"),
        };

        themes.push(build_leafmark_theme(
            id,
            label,
            source,
            ext_id.clone(),
            ui_theme,
            &merged,
        ));
    }

    if themes.is_empty() {
        return Err("No valid themes could be loaded from .vsix".to_string());
    }

    Ok(themes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn make_vsix(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zw = ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf
    }

    #[test]
    fn jsonc_strips_comments_trailing_commas_and_preserves_strings() {
        let raw = r#"{
            // single-line comment
            "url": "https://example.com/a/*b*/c",
            "escaped": "quote \" // still string",
            /* multi-line
               comment */
            "arr": [1, 2, 3, ],
            "obj": { "a": true, },
        }"#;
        let val = parse_jsonc(raw).expect("valid JSONC should parse");
        assert_eq!(val["url"], "https://example.com/a/*b*/c");
        assert_eq!(val["escaped"], "quote \" // still string");
        assert_eq!(val["arr"].as_array().unwrap().len(), 3);
        assert_eq!(val["obj"]["a"], true);
    }

    #[test]
    fn rejects_invalid_css_hex_injection_values() {
        assert_eq!(validate_css_hex("#fff"), Some("#fff".to_string()));
        assert_eq!(validate_css_hex("#1234"), Some("#1234".to_string()));
        assert_eq!(validate_css_hex("#AABBCC"), Some("#aabbcc".to_string()));
        assert_eq!(validate_css_hex("#11223344"), Some("#11223344".to_string()));
        assert_eq!(validate_css_hex("red"), None);
        assert_eq!(
            validate_css_hex("#ff; background:url(javascript:alert(1))"),
            None
        );
        assert_eq!(validate_css_hex("#12345"), None);
        assert_eq!(validate_css_hex("#gggggg"), None);
    }

    #[test]
    fn token_colors_specificity_and_inheritance_work() {
        let json = parse_jsonc(
            r##"{
                "type": "dark",
                "colors": {
                    "editor.background": "#1f1d1a",
                    "editor.foreground": "#eae6df",
                    "badColor": "#111;color:red"
                },
                "tokenColors": [
                    { "scope": "markup", "settings": { "foreground": "#aaaaaa" } },
                    { "scope": "markup.heading", "settings": { "foreground": "#ff9e64", "fontStyle": "bold" } },
                    { "scope": ["comment", "punctuation.definition.comment"], "settings": { "foreground": "#777777", "fontStyle": "italic" } },
                    { "scope": "keyword, storage.type", "settings": { "foreground": "#c084fc" } },
                    { "scope": "markup.underline.link.markdown", "settings": { "foreground": "#60a5fa", "fontStyle": "underline" } }
                ]
            }"##,
        )
        .unwrap();

        let theme = build_leafmark_theme(
            "test:bear".into(),
            "Bear Test".into(),
            "marketplace",
            Some("dahong.theme-bear".into()),
            Some("vs-dark"),
            &json,
        );
        assert!(theme.is_dark);
        assert_eq!(theme.ui.bg, "#1f1d1a");
        assert_eq!(theme.syntax.heading.foreground.as_deref(), Some("#ff9e64"));
        assert!(theme.syntax.heading.bold);
        assert_eq!(theme.syntax.comment.foreground.as_deref(), Some("#777777"));
        assert!(theme.syntax.comment.italic);
        assert_eq!(theme.syntax.keyword.foreground.as_deref(), Some("#c084fc"));
        assert!(theme.syntax.link.underline);
    }

    #[test]
    fn loads_valid_vsix_with_include_inheritance() {
        let pkg = br#"{
            "publisher": "dahong",
            "name": "theme-bear",
            "contributes": {
                "themes": [
                    { "label": "Bear Warm", "uiTheme": "vs-dark", "path": "./themes/bear-warm.json" }
                ]
            }
        }"#;
        let base = br##"{
            "colors": { "editor.background": "#101010", "editor.foreground": "#eeeeee" },
            "tokenColors": [ { "scope": "keyword", "settings": { "foreground": "#ff0000" } } ]
        }"##;
        let child = br##"{
            "include": "./base.json",
            "colors": { "editor.background": "#221f1d" },
            "tokenColors": [ { "scope": "keyword", "settings": { "foreground": "#f59e0b" } } ]
        }"##;
        let vsix = make_vsix(&[
            ("extension/package.json", pkg),
            ("extension/themes/base.json", base),
            ("extension/themes/bear-warm.json", child),
        ]);

        let themes = load_themes_from_vsix_bytes(&vsix, "marketplace", None).unwrap();
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].id, "dahong.theme-bear:bear-warm");
        assert_eq!(themes[0].ui.bg, "#221f1d");
        assert_eq!(themes[0].ui.fg, "#eeeeee");
        assert_eq!(
            themes[0].syntax.keyword.foreground.as_deref(),
            Some("#f59e0b")
        );
    }

    #[test]
    fn rejects_zip_slip_traversal() {
        let vsix = make_vsix(&[("../evil.json", b"{}")]);
        let err = load_themes_from_vsix_bytes(&vsix, "file", None).unwrap_err();
        assert!(
            err.contains("Unsafe path traversal"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn rejects_oversized_vsix_entry() {
        let big = vec![b' '; (MAX_VSIX_ENTRY_BYTES as usize) + 16];
        let vsix = make_vsix(&[("extension/package.json", &big)]);
        let err = load_themes_from_vsix_bytes(&vsix, "file", None).unwrap_err();
        assert!(err.contains("limit"), "unexpected error: {err}");
    }

    #[test]
    fn vsix_dedupes_duplicate_and_empty_slugs() {
        let pkg = br#"{
            "publisher": "acme",
            "name": "multi-theme",
            "contributes": {
                "themes": [
                    { "label": "Night Owl", "uiTheme": "vs-dark", "path": "./themes/a.json" },
                    { "label": "Night Owl", "uiTheme": "vs-dark", "path": "./themes/b.json" },
                    { "label": "Night-Owl!", "uiTheme": "vs-dark", "path": "./themes/c.json" },
                    { "label": "!!!", "uiTheme": "vs-dark", "path": "./themes/d.json" },
                    { "label": "???", "uiTheme": "vs-dark", "path": "./themes/e.json" }
                ]
            }
        }"#;
        let theme_json = br##"{ "colors": { "editor.background": "#112233" } }"##;
        let vsix = make_vsix(&[
            ("extension/package.json", pkg),
            ("extension/themes/a.json", theme_json),
            ("extension/themes/b.json", theme_json),
            ("extension/themes/c.json", theme_json),
            ("extension/themes/d.json", theme_json),
            ("extension/themes/e.json", theme_json),
        ]);

        let themes = load_themes_from_vsix_bytes(&vsix, "file", None).unwrap();
        let ids: Vec<&str> = themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "acme.multi-theme:night-owl",
                "acme.multi-theme:night-owl-2",
                "acme.multi-theme:night-owl-3",
                "acme.multi-theme:theme",
                "acme.multi-theme:theme-2",
            ]
        );
    }

    #[test]
    fn vsix_lookup_is_case_insensitive_and_skips_tmtheme() {
        let pkg = br#"{
            "publisher": "acme",
            "name": "mixed-case",
            "contributes": {
                "themes": [
                    { "label": "Legacy XML", "uiTheme": "vs-dark", "path": "./Themes/Legacy.tmTheme" },
                    { "label": "Modern JSON", "uiTheme": "vs-dark", "path": "./themes/modern.json" }
                ]
            }
        }"#;
        let base = br##"{
            "colors": { "editor.background": "#101010", "editor.foreground": "#f0f0f0" }
        }"##;
        let child = br##"{
            "include": "./BASE.JSON",
            "colors": { "editor.background": "#202020" }
        }"##;
        let vsix = make_vsix(&[
            ("Extension/Package.JSON", pkg),
            ("Extension/Themes/Legacy.tmTheme", b"<plist></plist>"),
            ("Extension/Themes/Base.json", base),
            ("Extension/THEMES/Modern.JSON", child),
        ]);

        let themes = load_themes_from_vsix_bytes(&vsix, "file", None).unwrap();
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].id, "acme.mixed-case:modern-json");
        assert_eq!(themes[0].ui.bg, "#202020");
        assert_eq!(themes[0].ui.fg, "#f0f0f0");
    }

    #[test]
    fn wcag_contrast_ratio_matches_known_values() {
        let bw = contrast_ratio("#ffffff", "#000000").unwrap();
        assert!((bw - 21.0).abs() < 0.01, "expected 21.0, got {bw}");
        let same = contrast_ratio("#1f2328", "#1f2328").unwrap();
        assert!((same - 1.0).abs() < 0.001, "expected 1.0, got {same}");
        assert!(contrast_ratio("not-a-color", "#000000").is_none());
    }

    #[test]
    fn bear_like_dark_theme_gets_accessible_accent_and_fg() {
        let json = parse_jsonc(
            r##"{
                "type": "dark",
                "colors": {
                    "editor.background": "#1d1b18",
                    "sideBar.background": "#22201d",
                    "button.background": "#2a2724",
                    "button.foreground": "#363330",
                    "focusBorder": "#e07a5f"
                }
            }"##,
        )
        .unwrap();

        let theme = build_leafmark_theme(
            "test:bear-low-contrast".into(),
            "Bear Low Contrast".into(),
            "marketplace",
            Some("dahong.theme-bear".into()),
            Some("vs-dark"),
            &json,
        );

        let accent_vs_bg = contrast_ratio(&theme.ui.accent, &theme.ui.bg_elevated).unwrap();
        let fg_vs_accent = contrast_ratio(&theme.ui.accent_fg, &theme.ui.accent).unwrap();
        assert_eq!(theme.ui.accent, "#e07a5f");
        assert!(
            accent_vs_bg >= 1.8,
            "expected accent vs bg_elevated >= 1.8, got {accent_vs_bg}"
        );
        assert!(
            fg_vs_accent >= 4.5,
            "expected accent_fg vs accent >= 4.5, got {fg_vs_accent}"
        );
    }

    #[test]
    fn dark_theme_falls_back_to_default_accent_when_all_colors_too_dim() {
        let json = parse_jsonc(
            r##"{
                "type": "dark",
                "colors": {
                    "editor.background": "#121212",
                    "sideBar.background": "#181818",
                    "button.background": "#202020",
                    "button.foreground": "#252525",
                    "focusBorder": "#222222",
                    "textLink.foreground": "#242424"
                }
            }"##,
        )
        .unwrap();

        let theme = build_leafmark_theme(
            "test:all-dim".into(),
            "All Dim".into(),
            "file",
            None,
            Some("vs-dark"),
            &json,
        );

        assert!(contrast_ratio(&theme.ui.accent, &theme.ui.bg_elevated).unwrap() >= 1.8);
        assert!(contrast_ratio(&theme.ui.accent_fg, &theme.ui.accent).unwrap() >= 4.5);
        assert_eq!(theme.ui.accent, "#2dd4bf");
    }

    #[test]
    fn transparent_and_translucent_hex_colors_are_rejected_as_accent() {
        // Alpha-composited contrast check
        let transparent_ratio = contrast_ratio("#00000000", "#1f2328").unwrap();
        assert!(
            (transparent_ratio - 1.0).abs() < 0.001,
            "expected transparent #00000000 over bg to have 1.0 contrast, got {transparent_ratio}"
        );
        let translucent_ratio = contrast_ratio("#ffffff1a", "#111827").unwrap();
        assert!(
            translucent_ratio < 2.0,
            "expected #ffffff1a over #111827 to have low composited contrast, got {translucent_ratio}"
        );

        let json = parse_jsonc(
            r##"{
                "type": "dark",
                "colors": {
                    "editor.background": "#121212",
                    "sideBar.background": "#181818",
                    "button.background": "#00000000",
                    "button.foreground": "#ffffff1a",
                    "focusBorder": "#ffffff1a",
                    "textLink.foreground": "#38bdf8"
                }
            }"##,
        )
        .unwrap();

        let theme = build_leafmark_theme(
            "test:translucent-accent".into(),
            "Translucent Accent".into(),
            "file",
            None,
            Some("vs-dark"),
            &json,
        );

        assert_ne!(theme.ui.accent, "#00000000");
        assert_ne!(theme.ui.accent, "#ffffff1a");
        assert_eq!(theme.ui.accent, "#38bdf8");
        assert!(contrast_ratio(&theme.ui.accent_fg, &theme.ui.accent).unwrap() >= 4.5);
    }

    #[test]
    fn builtin_bear_theme_matches_exact_palette_and_accessible_accent() {
        let bear = builtin_bear_theme();
        assert_eq!(bear.id, "builtin-bear");
        assert_eq!(bear.label, "Bear Theme");
        assert_eq!(bear.source, "builtin");
        assert_eq!(bear.extension_id, None);
        assert!(bear.is_dark);
        assert!(bear.ui.is_dark);

        assert_eq!(bear.ui.bg, "#1f2023");
        assert_eq!(bear.ui.bg_elevated, "#26282d");
        assert_eq!(bear.ui.bg_tab_bar, "#212121");
        assert_eq!(bear.ui.bg_tab_active, "#1f2023");
        assert_eq!(bear.ui.bg_hover, "#3a3e47");
        assert_eq!(bear.ui.border, "#3a3e47");
        assert_eq!(bear.ui.fg, "#bcb28d");
        assert_eq!(bear.ui.fg_muted, "#bcb28d");
        assert_eq!(bear.ui.fg_gutter, "#43474c");
        assert_eq!(bear.ui.accent, "#dda52d");
        assert_eq!(bear.ui.accent_fg, "#0b1414");
        assert_eq!(bear.ui.selection, "#2c5a65");
        assert_eq!(bear.ui.match_bg, "#2c5a65");
        assert_eq!(bear.ui.match_active_bg, "#dda52d");
        assert_eq!(bear.ui.code_bg, "#282b31");

        // Ensure UI boundaries and active search match are visually distinct from bg
        assert_ne!(bear.ui.border, bear.ui.bg);
        assert_ne!(bear.ui.bg_elevated, bear.ui.bg);
        assert_ne!(bear.ui.match_active_bg, bear.ui.bg);

        // Ensure WCAG contrast thresholds
        assert!(
            contrast_ratio(&bear.ui.fg, &bear.ui.bg).unwrap() >= 4.5,
            "bear fg vs bg contrast too low"
        );
        assert!(
            contrast_ratio(&bear.ui.accent, &bear.ui.bg_elevated).unwrap() >= 4.5,
            "bear accent vs bg_elevated contrast too low"
        );
        assert!(
            contrast_ratio(&bear.ui.accent_fg, &bear.ui.accent).unwrap() >= 4.5,
            "bear accent_fg vs accent contrast too low"
        );
        assert!(
            contrast_ratio(&bear.ui.match_active_bg, &bear.ui.bg).unwrap() >= 3.0,
            "bear match_active_bg vs bg contrast too low"
        );

        // Exact syntax colors
        assert_eq!(
            bear.syntax.heading,
            TokenStyle::styled("#e03c8a", true, false, false)
        );
        assert_eq!(
            bear.syntax.bold,
            TokenStyle::styled("#58b2dc", true, false, false)
        );
        assert_eq!(
            bear.syntax.italic,
            TokenStyle::styled("#d0d7de", false, true, false)
        );
        assert_eq!(bear.syntax.inline_code, TokenStyle::fg("#e6844f"));
        assert_eq!(bear.syntax.code_block, TokenStyle::fg("#bcb28d"));
        assert_eq!(
            bear.syntax.quote,
            TokenStyle::styled("#707c74", false, true, false)
        );
        assert_eq!(bear.syntax.list_marker, TokenStyle::fg("#dda52d"));
        assert_eq!(
            bear.syntax.link,
            TokenStyle::styled("#58b2dc", false, false, true)
        );
        assert_eq!(
            bear.syntax.link_url,
            TokenStyle::styled("#58b2dc", false, false, true)
        );
        assert_eq!(bear.syntax.punctuation, TokenStyle::fg("#6e7681"));
        assert_eq!(
            bear.syntax.strikethrough,
            TokenStyle::styled("#707c74", false, true, false)
        );
        assert_eq!(
            bear.syntax.comment,
            TokenStyle::styled("#707c74", false, true, false)
        );
        assert_eq!(bear.syntax.string, TokenStyle::fg("#66a866"));
        assert_eq!(bear.syntax.keyword, TokenStyle::fg("#58b2dc"));
        assert_eq!(bear.syntax.function, TokenStyle::fg("#58b2dc"));
        assert_eq!(bear.syntax.number, TokenStyle::fg("#58b2dc"));
        assert_eq!(bear.syntax.type_name, TokenStyle::fg("#58b2dc"));
        assert_eq!(bear.syntax.variable, TokenStyle::fg("#e6844f"));
        assert_eq!(bear.syntax.operator, TokenStyle::fg("#66a866"));
        assert_eq!(bear.syntax.tag, TokenStyle::fg("#e03c8a"));
        assert_eq!(bear.syntax.attribute, TokenStyle::fg("#e6844f"));
        assert_eq!(bear.syntax.property, TokenStyle::fg("#e6844f"));
    }

    #[test]
    fn builtin_pack_matches_exported_ui_and_token_styles() {
        let store = ThemeStore {
            dir: PathBuf::new(),
            active_theme_id: "builtin-light".into(),
            installed: Vec::new(),
        };
        // Columns follow the three exported palettes, including alpha channels.
        let ui = [
            ("bg", ["#282c34", "#282c34", "#f9f9f9"]),
            ("bgElevated", ["#21252b", "#21252b", "#e8e8e8"]),
            ("bgTabBar", ["#21252b", "#21252b", "#e8e8e8"]),
            ("bgTabActive", ["#383e4a", "#282c34", "#f9f9f9"]),
            ("bgHover", ["#292d35", "#2c313a", "#f1f1f1"]),
            ("border", ["#181a1f", "#3e4452", "#d5d7d8"]),
            ("fg", ["#e6edf3", "#abb2bf", "#383a42"]),
            ("fgMuted", ["#9aa7b4", "#abb2bf", "#a0a1a7"]),
            ("fgGutter", ["#495162", "#495162", "#a0a1a7"]),
            ("accent", ["#528bff", "#61afef", "#0083c0"]),
            ("accentFg", ["#0b1414", "#0b1414", "#111827"]),
            ("selection", ["#3e4451", "#67769660", "#d2ecff"]),
            ("matchBg", ["#314365", "#ffffff22", "#99e5c2c5"]),
            ("matchActiveBg", ["#42557b", "#d19a6644", "#99e5c2c5"]),
            ("codeBg", ["#21252b", "#21252b", "#d5d7d8"]),
        ];
        let syntax = [
            ("heading", ["#e06c75", "#e06c75", "#c5a332"]),
            ("bold", ["#f0f6fc", "#d19a66", "#d52753"]),
            ("italic", ["#d0d7de", "#c678dd", "#df631c"]),
            ("inlineCode", ["#56b6c2", "#98c379", "#a05a48"]),
            ("codeBlock", ["#e6edf3", "#abb2bf", "#a05a48"]),
            ("quote", ["#98c379", "#5c6370", "#823ff1"]),
            ("listMarker", ["#2dd4bf", "#e5c07b", "#7a82da"]),
            ("link", ["#61afef", "#61afef", "#275fe4"]),
            ("linkUrl", ["#61afef", "#c678dd", "#0098dd"]),
            ("punctuation", ["#676f7d", "#e06c75", "#7a82da"]),
            ("strikethrough", ["#676f7d", "#7f848e", "#a0a1a7"]),
            ("comment", ["#676f7d", "#7f848e", "#a0a1a7"]),
            ("string", ["#e5c07b", "#98c379", "#c5a332"]),
            ("keyword", ["#56b6c2", "#c678dd", "#0098dd"]),
            ("function", ["#98c379", "#61afef", "#23974a"]),
            ("number", ["#56b6c2", "#d19a66", "#0098dd"]),
            ("typeName", ["#61afef", "#e5c07b", "#d52753"]),
            ("variable", ["#d19a66", "#e06c75", "#40b8c5"]),
            ("operator", ["#abb2bf", "#abb2bf", "#7a82da"]),
            ("tag", ["#e06c75", "#e06c75", "#275fe4"]),
            ("attribute", ["#98c379", "#d19a66", "#df631c"]),
            ("property", ["#56b6c2", "#e06c75", "#a05a48"]),
        ];
        for (i, (id, label, dark)) in [
            ("builtin-one-monokai-classic", "One Monokai Classic", true),
            ("builtin-one-dark-pro", "One Dark Pro", true),
            ("builtin-bluloco-light", "Bluloco Light", false),
        ]
        .into_iter()
        .enumerate()
        {
            let theme = store.find_theme(id).unwrap();
            assert_eq!(theme.label, label);
            assert_eq!(theme.extension_id, None);
            assert_eq!(theme.is_dark, dark);
            let palette = serde_json::to_value(theme.ui).unwrap();
            assert_eq!(palette["isDark"], dark);
            for (key, colors) in ui {
                let color = palette[key].as_str().unwrap();
                assert_eq!(color, colors[i], "{label}: {key}");
                assert!(validate_css_hex(color).is_some(), "{label}: {key}");
            }
            let tokens = serde_json::to_value(theme.syntax).unwrap();
            for (key, colors) in syntax {
                let token = &tokens[key];
                let color = token["foreground"].as_str().unwrap();
                assert_eq!(color, colors[i], "{label}: {key}");
                assert!(validate_css_hex(color).is_some(), "{label}: {key}");
                let pro = label == "One Dark Pro";
                let bold = key == "bold" || (dark && key == "heading");
                let italic = matches!(key, "italic" | "quote" | "comment")
                    || (dark && key == "variable")
                    || (pro && key == "strikethrough");
                let underline = key == "link" || (pro && key == "linkUrl");
                assert_eq!(token["bold"], bold, "{label}: {key}");
                assert_eq!(token["italic"], italic, "{label}: {key}");
                assert_eq!(token["underline"], underline, "{label}: {key}");
            }
        }
    }

    #[test]
    fn theme_store_lists_six_builtins_migrates_legacy_bear_and_imports_local_files() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("leafmark_theme_store_test_{nanos}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Built-ins appear first in a stable order.
        let mut store = ThemeStore::load_from_dir(dir.clone());
        let ids: Vec<String> = store.list_themes().into_iter().map(|t| t.id).collect();
        assert_eq!(
            ids,
            [
                "builtin-light",
                "builtin-dark",
                "builtin-bear",
                "builtin-one-monokai-classic",
                "builtin-one-dark-pro",
                "builtin-bluloco-light",
            ]
        );
        assert_eq!(store.active_theme().id, "builtin-light");
        for id in &ids {
            let active = store.set_active_theme(id).unwrap();
            assert_eq!(&active.id, id);
            assert_eq!(active.source, "builtin");
            assert_eq!(
                store.delete_theme(id).unwrap_err(),
                "Built-in themes cannot be deleted"
            );
            assert_eq!(store.active_theme(), active);
            assert_eq!(
                ThemeStore::load_from_dir(dir.clone()).active_theme(),
                active
            );
        }

        // 2. Migrate legacy active_theme_id when NOT in installed
        std::fs::write(
            dir.join("themes.json"),
            r#"{ "active_theme_id": "dahong.theme-bear:bear-theme", "installed": [] }"#,
        )
        .unwrap();
        let migrated_absent = ThemeStore::load_from_dir(dir.clone());
        assert_eq!(migrated_absent.active_theme().id, "builtin-bear");
        let persisted_absent: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("themes.json")).unwrap())
                .unwrap();
        assert_eq!(persisted_absent["active_theme_id"], "builtin-bear");

        // 3. Migrate legacy active_theme_id even when STILL in installed (and persist cleaned state)
        let mut legacy = builtin_bear_theme();
        legacy.id = "dahong.theme-bear:bear-theme".to_string();
        legacy.source = "marketplace".to_string();
        legacy.extension_id = Some("dahong.theme-bear".to_string());
        let state_json = serde_json::json!({
            "active_theme_id": "dahong.theme-bear:bear-theme",
            "installed": [legacy],
        });
        std::fs::write(
            dir.join("themes.json"),
            serde_json::to_vec_pretty(&state_json).unwrap(),
        )
        .unwrap();
        let migrated_present = ThemeStore::load_from_dir(dir.clone());
        assert_eq!(migrated_present.active_theme().id, "builtin-bear");
        let persisted_present: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("themes.json")).unwrap())
                .unwrap();
        assert_eq!(persisted_present["active_theme_id"], "builtin-bear");
        assert_eq!(persisted_present["installed"].as_array().unwrap().len(), 0);

        // 4. Local .json import works
        let json_path = dir.join("custom-local.json");
        std::fs::write(
            &json_path,
            r##"{ "name": "Custom Local", "type": "dark", "colors": { "editor.background": "#101018" } }"##,
        )
        .unwrap();
        let res = store.install_theme_from_file(&json_path).unwrap();
        assert_eq!(res.installed.len(), 1);
        assert_eq!(res.active_theme.label, "Custom Local");
        assert_eq!(res.active_theme.source, "file");
        assert_eq!(store.list_themes().len(), 7);

        // 5. Local .vsix import works
        let pkg = br#"{
            "publisher": "local",
            "name": "sample-pack",
            "contributes": {
                "themes": [
                    { "label": "Sample Dark", "uiTheme": "vs-dark", "path": "./themes/sample.json" }
                ]
            }
        }"#;
        let sample_theme = br##"{ "colors": { "editor.background": "#141414" } }"##;
        let vsix = make_vsix(&[
            ("extension/package.json", pkg),
            ("extension/themes/sample.json", sample_theme),
        ]);
        let vsix_path = dir.join("sample-pack.vsix");
        std::fs::write(&vsix_path, &vsix).unwrap();
        let vsix_res = store.install_theme_from_file(&vsix_path).unwrap();
        assert_eq!(vsix_res.installed.len(), 1);
        assert_eq!(vsix_res.active_theme.id, "local.sample-pack:sample-dark");
        assert_eq!(vsix_res.active_theme.source, "file");
        assert_eq!(store.list_themes().len(), 8);

        // 6. An imported namesake keeps its own colors, identity and deletion lifecycle.
        let jsonc_path = dir.join("custom.jsonc");
        fs::write(
            &jsonc_path,
            r##"{
                // Local override
                "name": "One Monokai Classic",
                "colors": { "editor.background": "#123456" },
            }"##,
        )
        .unwrap();
        let imported = store.install_theme_from_file(&jsonc_path).unwrap();
        assert_eq!(imported.active_theme.id, "file-one-monokai-classic");
        assert_eq!(imported.active_theme.ui.bg, "#123456");
        let mut restored = ThemeStore::load_from_dir(dir.clone());
        assert_eq!(restored.active_theme(), imported.active_theme);
        assert_eq!(restored.list_themes().len(), 9);
        let builtin = restored
            .set_active_theme("builtin-one-monokai-classic")
            .unwrap();
        assert_eq!(builtin.ui.bg, "#282c34");
        assert_eq!(
            restored.delete_theme(&imported.active_theme.id).unwrap(),
            builtin
        );
        assert_eq!(restored.list_themes(), vsix_res.themes);
        restored
            .set_active_theme(&vsix_res.active_theme.id)
            .unwrap();
        let fallback = restored.delete_theme(&vsix_res.active_theme.id).unwrap();
        assert_eq!(fallback.id, "builtin-light");
        restored.delete_theme(&res.active_theme.id).unwrap();
        assert_eq!(
            ThemeStore::load_from_dir(dir.clone()).list_themes().len(),
            6
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cargo_toml_has_no_reqwest_dependency() {
        let cargo_toml = include_str!("../../Cargo.toml");
        assert!(
            !cargo_toml.contains("reqwest"),
            "Cargo.toml must not depend on reqwest"
        );
    }
}
