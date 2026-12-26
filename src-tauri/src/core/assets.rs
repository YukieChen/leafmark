//! Local image asset storage, magic-byte validation, safe relative path resolution,
//! and base64 inlining for sanitized Markdown preview / print / PDF export.
//! Pure Rust `std` implementation — zero extra crate dependencies.

use crate::core::storage::atomic_write_bytes;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_IMAGE_BYTES: usize = 15 * 1024 * 1024;
pub const MAX_IMAGE_BASE64_LEN: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;
pub const MAX_TOTAL_INLINE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_GLOBAL_IMAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;
pub const PREVIEW_ASSET_SCHEME: &str = "leafmark-asset";
pub const MAX_PREVIEW_ASSET_ENTRIES: usize = 2048;
const MAX_STEM_CHARS: usize = 48;
const ASSETS_DIR_NAME: &str = "assets";

/// Build the cross-platform custom protocol URL for a registered preview image token.
/// Tauri v2 maps custom schemes to `http://<scheme>.localhost/` on Windows WebView2
/// and `<scheme>://localhost/` on Linux WebKitGTK.
pub fn preview_asset_url(token: u64, version_ns: Option<u128>) -> String {
    let base = if cfg!(windows) {
        format!("http://{PREVIEW_ASSET_SCHEME}.localhost/{token}")
    } else {
        format!("{PREVIEW_ASSET_SCHEME}://localhost/{token}")
    };
    match version_ns {
        Some(v) => format!("{base}?v={v}"),
        None => base,
    }
}

/// Strictly parse a positive numeric token from a custom protocol URI path (e.g. `"/42"`).
/// Rejects zero, traversal segments, nested paths, and non-digit characters.
pub fn parse_preview_asset_token(uri_path: &str) -> Option<u64> {
    let trimmed = uri_path.strip_prefix('/').unwrap_or(uri_path);
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let token = trimmed.parse::<u64>().ok()?;
    if token == 0 {
        return None;
    }
    Some(token)
}

#[derive(Debug, Clone)]
pub struct PreviewAssetEntry {
    pub path: PathBuf,
    pub mime: &'static str,
    pub len: u64,
    pub modified_ns: Option<u128>,
}

/// Bounded LRU token-to-canonical-image registry for the custom preview URI protocol.
/// Only paths validated by `resolve_safe_local_image` and `detect_image_format` can be
/// registered, completely eliminating arbitrary file reads and URL encoding issues.
pub struct PreviewAssetRegistry {
    next_token: u64,
    max_entries: usize,
    entries: HashMap<u64, PreviewAssetEntry>,
    path_to_token: HashMap<PathBuf, u64>,
    order: VecDeque<u64>,
}

impl Default for PreviewAssetRegistry {
    fn default() -> Self {
        Self::new(MAX_PREVIEW_ASSET_ENTRIES)
    }
}

impl PreviewAssetRegistry {
    pub fn new(max_entries: usize) -> Self {
        Self {
            next_token: 1,
            max_entries: max_entries.max(1),
            entries: HashMap::new(),
            path_to_token: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.path_to_token.clear();
        self.order.clear();
    }

    fn touch(&mut self, token: u64) {
        if let Some(pos) = self.order.iter().position(|&t| t == token) {
            self.order.remove(pos);
        }
        self.order.push_back(token);
    }

    fn read_header_mime(path: &Path) -> Option<&'static str> {
        let mut file = fs::File::open(path).ok()?;
        let mut header = [0u8; 16];
        let n = file.read(&mut header).ok()?;
        let (_ext, mime) = detect_image_format(&header[..n])?;
        Some(mime)
    }

    /// Validate a relative image reference inside `base_dir` and register its canonical path.
    /// Reads only the first 16 bytes for magic-byte verification during preview rendering.
    pub fn register(&mut self, base_dir: &Path, raw_src: &str) -> Option<(u64, Option<u128>)> {
        let canon_path = resolve_safe_local_image(base_dir, raw_src)?;
        let meta = fs::metadata(&canon_path).ok()?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_BYTES as u64 {
            return None;
        }
        let mime = Self::read_header_mime(&canon_path)?;
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos());
        let len = meta.len();

        if let Some(&existing_token) = self.path_to_token.get(&canon_path) {
            if let Some(entry) = self.entries.get_mut(&existing_token) {
                entry.mime = mime;
                entry.len = len;
                entry.modified_ns = modified_ns;
                self.touch(existing_token);
                return Some((existing_token, modified_ns));
            }
            self.path_to_token.remove(&canon_path);
        }

        while self.entries.len() >= self.max_entries {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.path_to_token.remove(&removed.path);
            }
        }

        let token = self.next_token;
        self.next_token = self.next_token.checked_add(1).unwrap_or(1);
        self.entries.insert(
            token,
            PreviewAssetEntry {
                path: canon_path.clone(),
                mime,
                len,
                modified_ns,
            },
        );
        self.path_to_token.insert(canon_path, token);
        self.order.push_back(token);
        Some((token, modified_ns))
    }

    /// Look up a registered token, re-validate the backing file on disk (size + magic bytes),
    /// and return `(mime, bytes)`. Returns `None` for unknown, evicted, or invalidated tokens.
    pub fn read_asset_bytes(&mut self, token: u64) -> Option<(&'static str, Vec<u8>)> {
        let path = self.entries.get(&token)?.path.clone();
        self.touch(token);

        let meta = fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_BYTES as u64 {
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
        let (_ext, mime) = detect_image_format(&bytes)?;
        Some((mime, bytes))
    }
}

static FALLBACK_IMAGE_SEQ: AtomicU64 = AtomicU64::new(0);
static GLOBAL_IMAGE_CACHE: OnceLock<Mutex<ImageDataUriCache>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ImageCacheKey {
    pub(crate) path: PathBuf,
    pub(crate) modified_ns: Option<u128>,
    pub(crate) len: u64,
}

impl ImageCacheKey {
    fn from_metadata(path: PathBuf, meta: &fs::Metadata) -> Self {
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos());
        Self {
            path,
            modified_ns,
            len: meta.len(),
        }
    }
}

/// Bounded FIFO cross-call cache for base64-encoded local image `data:` URIs.
pub(crate) struct ImageDataUriCache {
    entries: HashMap<ImageCacheKey, String>,
    order: VecDeque<ImageCacheKey>,
    total_bytes: usize,
    max_bytes: usize,
}

impl ImageDataUriCache {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            max_bytes,
        }
    }

    pub(crate) fn get(&self, key: &ImageCacheKey) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    pub(crate) fn insert(&mut self, key: ImageCacheKey, data_uri: String) {
        let entry_len = data_uri.len();
        if entry_len > self.max_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.len());
            self.order.retain(|existing| existing != &key);
        }
        while self.total_bytes.saturating_add(entry_len) > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.len());
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(entry_len);
        self.order.push_back(key.clone());
        self.entries.insert(key, data_uri);
    }

    #[cfg(test)]
    fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

fn global_image_cache() -> &'static Mutex<ImageDataUriCache> {
    GLOBAL_IMAGE_CACHE.get_or_init(|| Mutex::new(ImageDataUriCache::new(MAX_GLOBAL_IMAGE_CACHE_BYTES)))
}

fn cache_lookup(key: &ImageCacheKey) -> Option<String> {
    let cache = global_image_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache.get(key).map(str::to_owned)
}

fn cache_store(key: ImageCacheKey, data_uri: String) {
    let mut cache = global_image_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache.insert(key, data_uri);
}

/// Detect image format strictly from magic bytes (never trusts extension or MIME).
/// Explicitly rejects SVG and all unknown formats to prevent SVG XSS.
pub fn detect_image_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(b"\xFF\xD8\xFF") {
        Some(("jpg", "image/jpeg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else {
        None
    }
}

fn unix_millis_now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn fallback_image_stem() -> String {
    let seq = FALLBACK_IMAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("image-{}-{seq}", unix_millis_now())
}

fn is_windows_reserved_device_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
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

fn sanitize_image_stem(original_name: Option<&str>) -> String {
    let raw = match original_name {
        Some(name) => {
            let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
            // Take stem before the last '.' (if '.' is not at position 0).
            match base.rfind('.') {
                Some(idx) if idx > 0 => &base[..idx],
                _ => base,
            }
        }
        None => "",
    };

    let mut cleaned = String::with_capacity(raw.len().min(MAX_STEM_CHARS));
    let mut char_count = 0usize;
    let mut last_was_dash = false;

    for ch in raw.chars() {
        if char_count >= MAX_STEM_CHARS {
            break;
        }
        if ch.is_whitespace() {
            if !cleaned.is_empty() && !last_was_dash {
                cleaned.push('-');
                char_count += 1;
                last_was_dash = true;
            }
        } else if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            cleaned.push(ch);
            char_count += 1;
            last_was_dash = ch == '-';
        }
    }

    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        fallback_image_stem()
    } else if is_windows_reserved_device_name(trimmed) {
        format!("img-{trimmed}")
    } else {
        trimmed.to_string()
    }
}

fn allocate_unique_asset_path(assets_dir: &Path, stem: &str, ext: &str) -> (String, PathBuf) {
    let first_name = format!("{stem}.{ext}");
    let first_path = assets_dir.join(&first_name);
    if !first_path.exists() {
        return (first_name, first_path);
    }

    let mut idx = 1usize;
    loop {
        let candidate_name = format!("{stem}-{idx}.{ext}");
        let candidate_path = assets_dir.join(&candidate_name);
        if !candidate_path.exists() {
            return (candidate_name, candidate_path);
        }
        idx += 1;
    }
}

fn doc_parent_dir(doc_path: &Path) -> Result<&Path, String> {
    doc_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Unable to determine document directory".to_string())
}

/// Validate and atomically save image bytes into `<doc_dir>/assets/`.
/// Returns the relative Markdown path `"assets/<filename>"`.
pub fn save_image_bytes_to_assets(
    doc_path: &Path,
    bytes: &[u8],
    original_name: Option<&str>,
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("Image data is empty".to_string());
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "Image size exceeds limit (max {} MB)",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }

    let (ext, _mime) = detect_image_format(bytes).ok_or_else(|| {
        "Unsupported image format (only PNG, JPEG, GIF, and WebP are allowed; SVG is rejected)"
            .to_string()
    })?;

    let doc_dir = doc_parent_dir(doc_path)?;
    let assets_dir = doc_dir.join(ASSETS_DIR_NAME);
    fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("Failed to create assets directory '{}': {e}", assets_dir.display()))?;

    let stem = sanitize_image_stem(original_name);
    let (file_name, target_path) = allocate_unique_asset_path(&assets_dir, &stem, ext);
    atomic_write_bytes(&target_path, bytes)?;

    Ok(format!("{ASSETS_DIR_NAME}/{file_name}"))
}

/// Import a dropped local image file into `<doc_dir>/assets/`.
/// If `source_path` is already a direct child of `<doc_dir>/assets/`, verifies its magic bytes
/// and returns `"assets/<filename>"` without duplicating the file.
pub fn import_image_file_to_assets(doc_path: &Path, source_path: &Path) -> Result<String, String> {
    let doc_dir = doc_parent_dir(doc_path)?;
    let assets_dir = doc_dir.join(ASSETS_DIR_NAME);

    let meta = fs::metadata(source_path)
        .map_err(|e| format!("Failed to inspect image file '{}': {e}", source_path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "Source path is not a regular file: '{}'",
            source_path.display()
        ));
    }
    if meta.len() == 0 {
        return Err("Image file is empty".to_string());
    }
    if meta.len() > MAX_IMAGE_BYTES as u64 {
        return Err(format!(
            "Image size exceeds limit (max {} MB)",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }

    let bytes = fs::read(source_path)
        .map_err(|e| format!("Failed to read image file '{}': {e}", source_path.display()))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "Image size exceeds limit (max {} MB)",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }

    if let (Ok(canon_assets), Ok(canon_src)) =
        (fs::canonicalize(&assets_dir), fs::canonicalize(source_path))
    {
        if canon_src.parent() == Some(canon_assets.as_path()) {
            detect_image_format(&bytes).ok_or_else(|| {
                "Unsupported image format (only PNG, JPEG, GIF, and WebP are allowed; SVG is rejected)"
                    .to_string()
            })?;
            let file_name = canon_src
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| "Unable to determine image filename".to_string())?;
            let encoded_name = encode_asset_filename_for_markdown(file_name);
            return Ok(format!("{ASSETS_DIR_NAME}/{encoded_name}"));
        }
    }

    let original_name = source_path.file_name().and_then(|n| n.to_str());
    save_image_bytes_to_assets(doc_path, &bytes, original_name)
}

fn encode_asset_filename_for_markdown(name: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if !ch.is_ascii()
            || ch.is_ascii_alphanumeric()
            || matches!(ch, '-' | '_' | '.' | '~')
        {
            out.push(ch);
        } else {
            let b = ch as u8;
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            if i + 2 >= raw.len() {
                return None;
            }
            let hi = hex_val(raw[i + 1])?;
            let lo = hex_val(raw[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn has_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn is_external_or_absolute_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("file:")
        || s.starts_with("//")
        || s.starts_with('/')
        || s.starts_with('\\')
        || has_windows_drive_prefix(s)
}

/// Resolve a relative local image path safely inside `base_dir`.
/// Blocks external URLs, absolute paths, Windows drive prefixes, `..` traversal,
/// and symlink escapes outside `base_dir`. Requires a regular file `<= MAX_IMAGE_BYTES`.
pub fn resolve_safe_local_image(base_dir: &Path, raw_src: &str) -> Option<PathBuf> {
    let trimmed = raw_src.trim();
    if trimmed.is_empty() || is_external_or_absolute_url(trimmed) {
        return None;
    }

    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    if without_query.is_empty() || is_external_or_absolute_url(without_query) {
        return None;
    }

    let decoded = percent_decode(without_query)?;
    if decoded.is_empty()
        || decoded.contains('\0')
        || decoded.contains('\\')
        || is_external_or_absolute_url(&decoded)
    {
        return None;
    }

    let rel_path = Path::new(&decoded);
    let mut has_normal = false;
    for comp in rel_path.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(_) => has_normal = true,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if !has_normal {
        return None;
    }

    let canon_base = fs::canonicalize(base_dir).ok()?;
    let candidate = canon_base.join(rel_path);
    let canon_img = fs::canonicalize(&candidate).ok()?;

    if !canon_img.starts_with(&canon_base) {
        return None;
    }

    let meta = fs::metadata(&canon_img).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }

    Some(canon_img)
}

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(bytes: &[u8]) -> String {
    let out_len = bytes.len().div_ceil(3) * 4;
    let mut out = String::with_capacity(out_len);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(BASE64_TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(BASE64_TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64_TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64_TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Pure-Rust strict Base64 decoder with size limit enforcement.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    if input.len() > MAX_IMAGE_BASE64_LEN {
        return Err(format!(
            "Image size exceeds limit (max {} MB)",
            MAX_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() % 4 != 0 {
        return Err("Invalid Base64 data length".to_string());
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let chunks_len = bytes.len() / 4;
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let is_last = idx + 1 == chunks_len;
        let v0 = base64_val(chunk[0])
            .ok_or_else(|| "Base64 data contains invalid characters".to_string())?;
        let v1 = base64_val(chunk[1])
            .ok_or_else(|| "Base64 data contains invalid characters".to_string())?;
        let p2 = chunk[2] == b'=';
        let p3 = chunk[3] == b'=';
        if (p2 || p3) && !is_last {
            return Err("Invalid Base64 padding position".to_string());
        }
        if p2 && !p3 {
            return Err("Invalid Base64 padding format".to_string());
        }
        out.push((v0 << 2) | (v1 >> 4));
        if !p2 {
            let v2 = base64_val(chunk[2])
                .ok_or_else(|| "Base64 data contains invalid characters".to_string())?;
            out.push((v1 << 4) | (v2 >> 2));
            if !p3 {
                let v3 = base64_val(chunk[3])
                    .ok_or_else(|| "Base64 data contains invalid characters".to_string())?;
                out.push((v2 << 6) | v3);
            }
        }
        if out.len() > MAX_IMAGE_BYTES {
            return Err(format!(
                "Image size exceeds limit (max {} MB)",
                MAX_IMAGE_BYTES / (1024 * 1024)
            ));
        }
    }
    Ok(out)
}

fn unescape_src_attr(raw: &str) -> String {
    raw.replace("&amp;", "&")
}

fn rewrite_img_tag_src<F>(tag: &str, mut rewrite_src: F) -> Option<String>
where
    F: FnMut(&str) -> Option<String>,
{
    let bytes = tag.as_bytes();
    let mut i = 4; // skip "<img"
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            break;
        }

        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let attr_name = &tag[name_start..i];

        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let (val_start, val_end, next_i) = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != quote {
                end += 1;
            }
            if end >= bytes.len() {
                return None;
            }
            (start, end, end + 1)
        } else {
            let start = i;
            let mut end = start;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() && bytes[end] != b'>' {
                end += 1;
            }
            if end > start && bytes[end - 1] == b'/' && end < bytes.len() && bytes[end] == b'>' {
                end -= 1;
            }
            (start, end, end)
        };

        if attr_name.eq_ignore_ascii_case("src") {
            let raw_src = unescape_src_attr(&tag[val_start..val_end]);
            let new_src = rewrite_src(&raw_src)?;
            let mut replaced = String::with_capacity(tag.len() + new_src.len());
            replaced.push_str(&tag[..val_start]);
            replaced.push_str(&new_src);
            replaced.push_str(&tag[val_end..]);
            return Some(replaced);
        }

        i = next_i;
    }

    None
}

fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn rewrite_img_tags<F>(html: &str, mut rewrite_src: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let mut out = String::with_capacity(html.len());
    let mut pos = 0;

    while let Some(rel_lt) = html[pos..].find('<') {
        let lt = pos + rel_lt;
        out.push_str(&html[pos..lt]);

        let rest = &html[lt..];
        let is_img = rest.len() >= 5
            && rest.as_bytes()[..4].eq_ignore_ascii_case(b"<img")
            && matches!(
                rest.as_bytes()[4],
                b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>'
            );

        if is_img {
            if let Some(gt) = find_tag_end(html, lt + 4) {
                let tag = &html[lt..=gt];
                if let Some(rewritten) = rewrite_img_tag_src(tag, &mut rewrite_src) {
                    out.push_str(&rewritten);
                } else {
                    out.push_str(tag);
                }
                pos = gt + 1;
                continue;
            }
        }

        out.push('<');
        pos = lt + 1;
    }

    out.push_str(&html[pos..]);
    out
}

/// Rewrite safe local `<img src="...">` tags in ammonia-sanitized HTML to short
/// custom-protocol URLs backed by `PreviewAssetRegistry`.
/// External URLs, invalid paths, fake/SVG images, and non-`<img>` tags are untouched.
pub fn rewrite_local_images_to_protocol(
    html: &str,
    base_dir: &Path,
    registry: &mut PreviewAssetRegistry,
) -> String {
    rewrite_img_tags(html, |raw_src| {
        let (token, version_ns) = registry.register(base_dir, raw_src)?;
        Some(preview_asset_url(token, version_ns))
    })
}

fn inline_local_images_in_html_with_limit(
    html: &str,
    base_dir: &Path,
    max_total_bytes: usize,
) -> String {
    let mut cache: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut total_inlined_bytes: usize = 0;

    rewrite_img_tags(html, |raw_src| {
        let img_path = resolve_safe_local_image(base_dir, raw_src)?;
        let data_uri = if let Some(cached) = cache.get(&img_path) {
            cached.as_ref()?
        } else {
            let encoded = (|| {
                let meta = fs::metadata(&img_path).ok()?;
                let key = ImageCacheKey::from_metadata(img_path.clone(), &meta);
                if let Some(hit) = cache_lookup(&key) {
                    return Some(hit);
                }
                let img_bytes = fs::read(&img_path).ok()?;
                if img_bytes.is_empty() || img_bytes.len() > MAX_IMAGE_BYTES {
                    return None;
                }
                let (_ext, mime) = detect_image_format(&img_bytes)?;
                let uri = format!("data:{mime};base64,{}", base64_encode(&img_bytes));
                if img_bytes.len() as u64 == key.len {
                    cache_store(key, uri.clone());
                }
                Some(uri)
            })();
            cache.insert(img_path.clone(), encoded);
            cache.get(&img_path)?.as_ref()?
        };

        if total_inlined_bytes.saturating_add(data_uri.len()) > max_total_bytes {
            return None;
        }
        total_inlined_bytes += data_uri.len();
        Some(data_uri.clone())
    })
}

/// Inline safe local `<img src="...">` tags in ammonia-sanitized HTML as `data:<mime>;base64,...`.
/// External URLs, invalid paths, and all non-`<img>` content are left untouched.
/// Caches encoded URIs per call and enforces `MAX_TOTAL_INLINE_BYTES`.
pub fn inline_local_images_in_html(html: &str, base_dir: &Path) -> String {
    inline_local_images_in_html_with_limit(html, base_dir, MAX_TOTAL_INLINE_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "leafmark-assets-test-{label}-{}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    const MIN_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01";
    const MIN_JPEG: &[u8] = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01";
    const MIN_GIF89: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
    const MIN_GIF87: &[u8] = b"GIF87a\x01\x00\x01\x00\x00\x00\x00;";
    const MIN_WEBP: &[u8] = b"RIFF\x1a\x00\x00\x00WEBPVP8 \x0e\x00\x00\x00";

    #[test]
    fn detects_supported_formats_and_rejects_svg_or_fake_png() {
        assert_eq!(detect_image_format(MIN_PNG), Some(("png", "image/png")));
        assert_eq!(detect_image_format(MIN_JPEG), Some(("jpg", "image/jpeg")));
        assert_eq!(detect_image_format(MIN_GIF89), Some(("gif", "image/gif")));
        assert_eq!(detect_image_format(MIN_GIF87), Some(("gif", "image/gif")));
        assert_eq!(detect_image_format(MIN_WEBP), Some(("webp", "image/webp")));

        assert_eq!(
            detect_image_format(br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#),
            None
        );
        assert_eq!(detect_image_format(b"not a real png"), None);
        assert_eq!(detect_image_format(b"RIFF\x00\x00\x00\x00AVI "), None);
        assert_eq!(detect_image_format(b""), None);
    }

    #[test]
    fn save_image_bytes_creates_assets_sanitizes_name_dedups_and_enforces_limit() {
        let dir = TempDir::new("save");
        let doc_path = dir.path.join("note.md");
        fs::write(&doc_path, "# note\n").unwrap();

        let rel1 =
            save_image_bytes_to_assets(&doc_path, MIN_PNG, Some("../截圖 測試!@#.bin")).unwrap();
        assert_eq!(rel1, "assets/截圖-測試.png");
        assert_eq!(fs::read(dir.path.join(&rel1)).unwrap(), MIN_PNG);

        // Collision protection: same stem + ext never overwrites existing file
        let rel2 =
            save_image_bytes_to_assets(&doc_path, MIN_PNG, Some("截圖 測試.png")).unwrap();
        assert_eq!(rel2, "assets/截圖-測試-1.png");
        assert_eq!(fs::read(dir.path.join(&rel1)).unwrap(), MIN_PNG);
        assert_eq!(fs::read(dir.path.join(&rel2)).unwrap(), MIN_PNG);

        // Different ext with same stem uses its own extension cleanly
        let rel3 =
            save_image_bytes_to_assets(&doc_path, MIN_JPEG, Some("截圖 測試.png")).unwrap();
        assert_eq!(rel3, "assets/截圖-測試.jpg");
        assert_eq!(fs::read(dir.path.join(&rel3)).unwrap(), MIN_JPEG);

        // Fallback name when original name is missing or invalid
        let rel_fallback = save_image_bytes_to_assets(&doc_path, MIN_PNG, Some("..")).unwrap();
        assert!(rel_fallback.starts_with("assets/image-"));
        assert!(rel_fallback.ends_with(".png"));

        // Stem length capped at 48 chars
        let long_name = format!("{}.png", "a".repeat(80));
        let rel_long = save_image_bytes_to_assets(&doc_path, MIN_PNG, Some(&long_name)).unwrap();
        let stem = Path::new(&rel_long).file_stem().unwrap().to_str().unwrap();
        assert_eq!(stem.len(), 48);

        // Empty rejected
        assert!(save_image_bytes_to_assets(&doc_path, &[], Some("empty.png")).is_err());

        // Over 15 MB rejected
        let mut oversized = vec![0u8; MAX_IMAGE_BYTES + 1];
        oversized[..MIN_PNG.len()].copy_from_slice(MIN_PNG);
        assert!(save_image_bytes_to_assets(&doc_path, &oversized, Some("big.png")).is_err());

        // SVG rejected
        assert!(save_image_bytes_to_assets(&doc_path, b"<svg></svg>", Some("x.png")).is_err());
    }

    #[test]
    fn import_image_file_copies_external_and_reuses_existing_asset() {
        let dir = TempDir::new("import");
        let outside = TempDir::new("outside");
        let doc_path = dir.path.join("doc.md");
        fs::write(&doc_path, "# doc\n").unwrap();

        let src = outside.path.join("photo.png");
        fs::write(&src, MIN_PNG).unwrap();

        let rel = import_image_file_to_assets(&doc_path, &src).unwrap();
        assert_eq!(rel, "assets/photo.png");
        let copied_path = dir.path.join(&rel);
        assert!(copied_path.is_file());

        // Importing the file already inside assets/ must NOT create photo-1.png
        let rel_same = import_image_file_to_assets(&doc_path, &copied_path).unwrap();
        assert_eq!(rel_same, "assets/photo.png");
        assert!(!dir.path.join("assets/photo-1.png").exists());

        // Fake image inside assets/ is still rejected
        let fake_asset = dir.path.join("assets/fake.png");
        fs::write(&fake_asset, b"not an image").unwrap();
        assert!(import_image_file_to_assets(&doc_path, &fake_asset).is_err());
    }

    #[test]
    fn resolve_safe_local_image_allows_valid_and_blocks_traversal_and_symlink() {
        let dir = TempDir::new("resolve");
        let outside = TempDir::new("resolve-outside");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();

        let ok_ascii = assets.join("pic.png");
        let ok_unicode = assets.join("我的 截圖.png");
        let secret = outside.path.join("secret.png");
        fs::write(&ok_ascii, MIN_PNG).unwrap();
        fs::write(&ok_unicode, MIN_PNG).unwrap();
        fs::write(&secret, MIN_PNG).unwrap();

        assert_eq!(
            resolve_safe_local_image(&dir.path, "assets/pic.png").unwrap(),
            fs::canonicalize(&ok_ascii).unwrap()
        );
        assert_eq!(
            resolve_safe_local_image(&dir.path, "assets/%E6%88%91%E7%9A%84%20%E6%88%AA%E5%9C%96.png")
                .unwrap(),
            fs::canonicalize(&ok_unicode).unwrap()
        );

        // Blocked: traversal, absolute, Windows drive, external URLs
        assert!(resolve_safe_local_image(&dir.path, "../secret.png").is_none());
        assert!(resolve_safe_local_image(&dir.path, "assets/../../secret.png").is_none());
        assert!(resolve_safe_local_image(&dir.path, "assets/%2e%2e/secret.png").is_none());
        assert!(resolve_safe_local_image(&dir.path, "/etc/passwd").is_none());
        assert!(resolve_safe_local_image(&dir.path, r"C:\Windows\win.ini").is_none());
        assert!(resolve_safe_local_image(&dir.path, r"assets\pic.png").is_none());
        assert!(resolve_safe_local_image(&dir.path, "https://example.com/a.png").is_none());
        assert!(resolve_safe_local_image(&dir.path, "http://example.com/a.png").is_none());
        assert!(resolve_safe_local_image(&dir.path, "data:image/png;base64,AA==").is_none());
        assert!(resolve_safe_local_image(&dir.path, "file:///tmp/a.png").is_none());
        assert!(resolve_safe_local_image(&dir.path, "//example.com/a.png").is_none());

        // Blocked: symlink escaping base_dir
        #[cfg(unix)]
        {
            let link_path = assets.join("escape.png");
            std::os::unix::fs::symlink(&secret, &link_path).unwrap();
            assert!(resolve_safe_local_image(&dir.path, "assets/escape.png").is_none());
        }
    }

    #[test]
    fn inline_local_images_replaces_safe_img_and_preserves_external_and_other_html() {
        let dir = TempDir::new("inline");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("a.png"), MIN_PNG).unwrap();
        fs::write(assets.join("fake.png"), b"<svg>bad</svg>").unwrap();

        let html = concat!(
            r#"<p>before</p>"#,
            r#"<img src="assets/a.png" alt="local" />"#,
            r#"<img src="https://example.com/ext.png" alt="ext" />"#,
            r#"<img src="assets/fake.png" alt="fake" />"#,
            r#"<img src="../secret.png" alt="bad" />"#,
            r#"<p>after</p>"#,
        );

        let result = inline_local_images_in_html(html, &dir.path);
        let expected_uri = format!("data:image/png;base64,{}", base64_encode(MIN_PNG));

        assert!(result.contains(&format!(r#"src="{expected_uri}""#)));
        assert!(result.contains(r#"src="https://example.com/ext.png""#));
        assert!(result.contains(r#"src="assets/fake.png""#));
        assert!(result.contains(r#"src="../secret.png""#));
        assert!(result.contains("<p>before</p>"));
        assert!(result.contains("<p>after</p>"));
    }

    #[test]
    fn inline_local_images_handles_multibyte_utf8_tags_without_panic() {
        let dir = TempDir::new("inline-utf8");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("a.png"), MIN_PNG).unwrap();

        let html = r#"<😀><a測><img src="assets/a.png">"#;
        let result = inline_local_images_in_html(html, &dir.path);
        let expected_uri = format!("data:image/png;base64,{}", base64_encode(MIN_PNG));

        assert!(result.starts_with("<😀><a測>"));
        assert!(result.contains(&format!(r#"src="{expected_uri}""#)));
    }

    #[test]
    fn inline_local_images_unquoted_self_closing_and_total_limit() {
        let dir = TempDir::new("inline-limit");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("a.png"), MIN_PNG).unwrap();

        let expected_uri = format!("data:image/png;base64,{}", base64_encode(MIN_PNG));
        let self_closing = r#"<img src=assets/a.png/>"#;
        let res_sc = inline_local_images_in_html(self_closing, &dir.path);
        assert_eq!(res_sc, format!(r#"<img src={expected_uri}/>"#));

        // Limit allows exactly 1 inline, keeps 2nd untouched
        let two_imgs = r#"<img src="assets/a.png"><img src="assets/a.png">"#;
        let res_lim =
            inline_local_images_in_html_with_limit(two_imgs, &dir.path, expected_uri.len());
        assert_eq!(res_lim.matches(&expected_uri).count(), 1);
        assert!(res_lim.contains(r#"<img src="assets/a.png">"#));
    }

    #[test]
    fn sanitize_image_stem_guards_windows_reserved_names_and_sequences_fallback() {
        assert_eq!(sanitize_image_stem(Some("CON.png")), "img-CON");
        assert_eq!(sanitize_image_stem(Some("prn")), "img-prn");
        assert_eq!(sanitize_image_stem(Some("Aux.jpg")), "img-Aux");
        assert_eq!(sanitize_image_stem(Some("nul.webp")), "img-nul");
        assert_eq!(sanitize_image_stem(Some("COM1.png")), "img-COM1");
        assert_eq!(sanitize_image_stem(Some("com9.png")), "img-com9");
        assert_eq!(sanitize_image_stem(Some("LPT1.png")), "img-LPT1");
        assert_eq!(sanitize_image_stem(Some("lpt9.png")), "img-lpt9");

        let f1 = sanitize_image_stem(None);
        let f2 = sanitize_image_stem(Some("..."));
        assert!(f1.starts_with("image-"));
        assert!(f2.starts_with("image-"));
        assert_ne!(f1, f2);
    }

    #[test]
    fn import_image_file_reuses_canonical_name_and_encodes_unsafe_chars() {
        let dir = TempDir::new("import-edge");
        let doc_path = dir.path.join("doc.md");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(&doc_path, "# doc\n").unwrap();

        let tricky = assets.join("100% real #1 (a).png");
        fs::write(&tricky, MIN_PNG).unwrap();
        let rel = import_image_file_to_assets(&doc_path, &tricky).unwrap();
        assert_eq!(rel, "assets/100%25%20real%20%231%20%28a%29.png");
        assert_eq!(
            resolve_safe_local_image(&dir.path, &rel).unwrap(),
            fs::canonicalize(&tricky).unwrap()
        );

        assert_eq!(
            encode_asset_filename_for_markdown("a?b<c>d.png"),
            "a%3Fb%3Cc%3Ed.png"
        );

        #[cfg(unix)]
        {
            let outside = TempDir::new("import-edge-outside");
            let real = assets.join("real.png");
            fs::write(&real, MIN_PNG).unwrap();
            let alias = outside.path.join("alias.png");
            std::os::unix::fs::symlink(&real, &alias).unwrap();
            let rel_alias = import_image_file_to_assets(&doc_path, &alias).unwrap();
            assert_eq!(rel_alias, "assets/real.png");
            assert!(dir.path.join(&rel_alias).is_file());
        }
    }

    #[test]
    fn base64_decode_round_trip_and_rejects_invalid_inputs() {
        let samples: &[&[u8]] = &[b"", b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", MIN_PNG];
        for sample in samples {
            let encoded = base64_encode(sample);
            let decoded = base64_decode(&encoded).unwrap();
            assert_eq!(&decoded, sample);
        }

        assert!(base64_decode("abc").is_err());
        assert!(base64_decode("ab$=").is_err());
        assert!(base64_decode("a=b=").is_err());
        assert!(base64_decode("AA==AAAA").is_err());
        assert!(base64_decode(&"A".repeat(MAX_IMAGE_BASE64_LEN + 4)).is_err());
    }

    #[test]
    fn image_cache_hits_and_invalidates_on_content_size_or_mtime_change() {
        let dir = TempDir::new("cache-invalidate");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        let img_path = assets.join("pic.png");

        fs::write(&img_path, MIN_PNG).unwrap();
        let html = r#"<img src="assets/pic.png">"#;

        let expected_v1 = format!("data:image/png;base64,{}", base64_encode(MIN_PNG));
        let res_v1 = inline_local_images_in_html(html, &dir.path);
        assert!(res_v1.contains(&expected_v1));

        // Second call hits GLOBAL_IMAGE_CACHE with identical key (path + mtime + len)
        let canon = fs::canonicalize(&img_path).unwrap();
        let meta_v1 = fs::metadata(&canon).unwrap();
        let key_v1 = ImageCacheKey::from_metadata(canon.clone(), &meta_v1);
        assert_eq!(cache_lookup(&key_v1).as_deref(), Some(expected_v1.as_str()));

        // Overwrite with different content and length -> cache must invalidate
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut png_v2 = MIN_PNG.to_vec();
        png_v2.extend_from_slice(b"EXTRA_BYTES_V2");
        fs::write(&img_path, &png_v2).unwrap();
        let meta_v2 = fs::metadata(&canon).unwrap();
        let key_v2 = ImageCacheKey::from_metadata(canon.clone(), &meta_v2);

        let expected_v2 = format!("data:image/png;base64,{}", base64_encode(&png_v2));
        let res_v2 = inline_local_images_in_html(html, &dir.path);
        assert!(res_v2.contains(&expected_v2));
        assert!(!res_v2.contains(&expected_v1));

        // Same length, different mtime -> cache key differs and misses until re-inserted
        let mut png_v3 = png_v2.clone();
        let last_idx = png_v3.len() - 1;
        png_v3[last_idx] = b'3';
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&img_path, &png_v3).unwrap();
        let meta_v3 = fs::metadata(&canon).unwrap();
        let key_v3 = ImageCacheKey::from_metadata(canon, &meta_v3);
        assert_eq!(key_v3.len, key_v2.len);
        assert_ne!(key_v1.modified_ns, key_v3.modified_ns);

        // Directly verify ImageDataUriCache distinguishes same-length entries by modified_ns
        // without relying on coarse filesystem mtime resolution.
        let mut unit_cache = ImageDataUriCache::new(1024);
        let unit_k1 = ImageCacheKey {
            path: PathBuf::from("/tmp/same-len.png"),
            modified_ns: Some(1_000_000_001),
            len: 32,
        };
        let unit_k2 = ImageCacheKey {
            path: PathBuf::from("/tmp/same-len.png"),
            modified_ns: Some(1_000_000_002),
            len: 32,
        };
        assert_ne!(unit_k1, unit_k2);
        unit_cache.insert(unit_k1.clone(), "data:image/png;base64,AAAA".to_string());
        assert_eq!(unit_cache.get(&unit_k1), Some("data:image/png;base64,AAAA"));
        assert_eq!(unit_cache.get(&unit_k2), None);
        unit_cache.insert(unit_k2.clone(), "data:image/png;base64,BBBB".to_string());
        assert_eq!(unit_cache.get(&unit_k2), Some("data:image/png;base64,BBBB"));

        let expected_v3 = format!("data:image/png;base64,{}", base64_encode(&png_v3));
        let res_v3 = inline_local_images_in_html(html, &dir.path);
        assert!(res_v3.contains(&expected_v3));

        // Global cache also respects per-render max_total_bytes even on cache hit
        let blocked = inline_local_images_in_html_with_limit(html, &dir.path, expected_v3.len() - 1);
        assert_eq!(blocked, html);
    }

    #[test]
    fn image_data_uri_cache_evicts_oldest_and_skips_oversized_entries() {
        let k1 = ImageCacheKey {
            path: PathBuf::from("/tmp/1.png"),
            modified_ns: Some(1),
            len: 10,
        };
        let k2 = ImageCacheKey {
            path: PathBuf::from("/tmp/2.png"),
            modified_ns: Some(2),
            len: 10,
        };
        let k3 = ImageCacheKey {
            path: PathBuf::from("/tmp/3.png"),
            modified_ns: Some(3),
            len: 10,
        };

        let mut cache = ImageDataUriCache::new(10);
        cache.insert(k1.clone(), "aaaa".to_string()); // 4 bytes
        cache.insert(k2.clone(), "bbbb".to_string()); // 4 bytes (total 8)
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 8);
        assert_eq!(cache.get(&k1), Some("aaaa"));
        assert_eq!(cache.get(&k2), Some("bbbb"));

        // Inserting 4 bytes exceeds 10 -> evicts k1 first (total becomes 8)
        cache.insert(k3.clone(), "cccc".to_string());
        assert_eq!(cache.get(&k1), None);
        assert_eq!(cache.get(&k2), Some("bbbb"));
        assert_eq!(cache.get(&k3), Some("cccc"));
        assert!(cache.total_bytes() <= 10);
        assert_eq!(cache.total_bytes(), 8);

        // Replacing an existing key updates total_bytes accurately
        cache.insert(k2.clone(), "bb".to_string()); // 2 bytes (total 6)
        assert_eq!(cache.get(&k2), Some("bb"));
        assert_eq!(cache.total_bytes(), 6);

        // Oversized single entry (> max_bytes) is skipped without evicting existing entries
        cache.insert(
            ImageCacheKey {
                path: PathBuf::from("/tmp/huge.png"),
                modified_ns: Some(4),
                len: 99,
            },
            "x".repeat(11),
        );
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 6);
        assert_eq!(cache.get(&k2), Some("bb"));
        assert_eq!(cache.get(&k3), Some("cccc"));
    }

    #[test]
    fn preview_asset_url_and_token_parsing() {
        let url = preview_asset_url(42, Some(12345));
        #[cfg(windows)]
        assert_eq!(url, "http://leafmark-asset.localhost/42?v=12345");
        #[cfg(not(windows))]
        assert_eq!(url, "leafmark-asset://localhost/42?v=12345");

        let url_no_v = preview_asset_url(7, None);
        #[cfg(windows)]
        assert_eq!(url_no_v, "http://leafmark-asset.localhost/7");
        #[cfg(not(windows))]
        assert_eq!(url_no_v, "leafmark-asset://localhost/7");

        assert_eq!(parse_preview_asset_token("/42"), Some(42));
        assert_eq!(parse_preview_asset_token("42"), Some(42));
        assert_eq!(parse_preview_asset_token("/0"), None);
        assert_eq!(parse_preview_asset_token("/"), None);
        assert_eq!(parse_preview_asset_token("/../etc/passwd"), None);
        assert_eq!(parse_preview_asset_token("/42/extra"), None);
        assert_eq!(parse_preview_asset_token("/abc"), None);
    }

    #[test]
    fn preview_asset_registry_registers_reuses_and_rejects_unknown_tokens() {
        let dir = TempDir::new("registry-basic");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("a.png"), MIN_PNG).unwrap();
        fs::write(assets.join("fake.png"), b"<svg>bad</svg>").unwrap();

        let mut reg = PreviewAssetRegistry::new(4);
        assert_eq!(reg.len(), 0);
        assert!(reg.read_asset_bytes(999).is_none());

        let (tok1, _v1) = reg.register(&dir.path, "assets/a.png").unwrap();
        let (tok2, _v2) = reg.register(&dir.path, "assets/a.png").unwrap();
        assert_eq!(tok1, tok2, "re-registering same path reuses token");
        assert_eq!(reg.len(), 1);

        let (mime, bytes) = reg.read_asset_bytes(tok1).unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(bytes, MIN_PNG);

        // Traversal, SVG/fake image, external URLs are rejected
        assert!(reg.register(&dir.path, "../secret.png").is_none());
        assert!(reg.register(&dir.path, "assets/fake.png").is_none());
        assert!(reg.register(&dir.path, "https://example.com/x.png").is_none());
        assert_eq!(reg.len(), 1);

        reg.clear();
        assert_eq!(reg.len(), 0);
        assert!(reg.read_asset_bytes(tok1).is_none());
    }

    #[test]
    fn preview_asset_registry_enforces_capacity_limit_lru() {
        let dir = TempDir::new("registry-lru");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        for name in ["1.png", "2.png", "3.png"] {
            fs::write(assets.join(name), MIN_PNG).unwrap();
        }

        let mut reg = PreviewAssetRegistry::new(2);
        let (t1, _) = reg.register(&dir.path, "assets/1.png").unwrap();
        let (t2, _) = reg.register(&dir.path, "assets/2.png").unwrap();
        assert_eq!(reg.len(), 2);

        // Touch t1 so t2 becomes least-recently-used
        assert!(reg.read_asset_bytes(t1).is_some());

        let (t3, _) = reg.register(&dir.path, "assets/3.png").unwrap();
        assert_eq!(reg.len(), 2);
        assert!(reg.read_asset_bytes(t1).is_some());
        assert!(reg.read_asset_bytes(t3).is_some());
        assert!(reg.read_asset_bytes(t2).is_none(), "LRU entry should be evicted");
    }

    #[test]
    fn one_render_keeps_all_520_local_images_readable() {
        let dir = TempDir::new("large-preview");
        let mut html = String::new();
        for i in 0..520 {
            fs::write(dir.path.join(format!("{i}.png")), MIN_PNG).unwrap();
            html.push_str(&format!(r#"<img src="{i}.png">"#));
        }

        let mut reg = PreviewAssetRegistry::default();
        let out = rewrite_local_images_to_protocol(&html, &dir.path, &mut reg);
        let urls: Vec<_> = out.split('"').skip(1).step_by(2).collect();
        assert_eq!(urls.len(), 520);
        assert_eq!(reg.len(), 520);
        for (i, url) in urls.iter().enumerate() {
            let path = url.split('?').next().unwrap();
            let token = parse_preview_asset_token(path.rsplit('/').next().unwrap()).unwrap();
            let (_, bytes) = reg.read_asset_bytes(token).unwrap();
            assert_eq!(bytes, MIN_PNG);
            assert!(reg.entries[&token].path.ends_with(format!("{i}.png")));
        }
    }

    #[test]
    fn rewrite_local_images_to_protocol_rewrites_safe_imgs_without_base64() {
        let dir = TempDir::new("rewrite-proto");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("pic.png"), MIN_PNG).unwrap();
        fs::write(assets.join("fake.png"), b"<svg></svg>").unwrap();

        let html = concat!(
            r#"<img src="assets/pic.png" alt="local" />"#,
            r#"<img src="https://example.com/ext.png" alt="ext" />"#,
            r#"<img src="assets/fake.png" alt="fake" />"#,
            r#"<img src="../secret.png" alt="bad" />"#,
        );

        let mut reg = PreviewAssetRegistry::default();
        let out = rewrite_local_images_to_protocol(html, &dir.path, &mut reg);
        assert!(!out.contains("data:image/"), "must not inline base64 in preview");
        #[cfg(windows)]
        assert!(out.contains(r#"src="http://leafmark-asset.localhost/1"#), "out: {out}");
        #[cfg(not(windows))]
        assert!(out.contains(r#"src="leafmark-asset://localhost/1"#), "out: {out}");
        assert!(out.contains(r#"src="https://example.com/ext.png""#));
        assert!(out.contains(r#"src="assets/fake.png""#));
        assert!(out.contains(r#"src="../secret.png""#));
    }
}
