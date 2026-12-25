//! VS Code Marketplace Gallery API client and persistent `ThemeStore`.

use crate::core::theme::{
    builtin_dark_theme, builtin_light_theme, load_theme_from_json_bytes,
    load_themes_from_vsix_bytes, LeafmarkTheme,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GALLERY_QUERY_URL: &str =
    "https://marketplace.visualstudio.com/_apis/public/gallery/extensionquery";
const GALLERY_ACCEPT: &str = "application/json;api-version=3.0-preview.1";
const MAX_VSIX_DOWNLOAD_BYTES: usize = 15 * 1024 * 1024;
const REQUEST_TIMEOUT_SECS: u64 = 25;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceThemeSummary {
    pub extension_id: String,
    pub display_name: String,
    pub publisher: String,
    pub version: String,
    pub short_description: String,
    pub install_count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallThemeResult {
    pub installed: Vec<LeafmarkTheme>,
    pub active_theme: LeafmarkTheme,
    pub themes: Vec<LeafmarkTheme>,
}

fn is_valid_id_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 128
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Parses either a raw extension ID (`dahong.theme-bear`) or a VS Code Marketplace URL
/// (`https://marketplace.visualstudio.com/items?itemName=dahong.theme-bear`).
pub fn parse_extension_id(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("請輸入擴充套件 ID 或 VS Code Marketplace 網址".to_string());
    }

    let candidate = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let query = trimmed
            .split_once('?')
            .map(|(_, q)| q)
            .ok_or_else(|| "Marketplace 網址缺少 itemName 參數".to_string())?;
        let mut found: Option<&str> = None;
        for pair in query.split('&') {
            let pair = pair.split('#').next().unwrap_or(pair);
            if let Some((k, v)) = pair.split_once('=') {
                if k.eq_ignore_ascii_case("itemName") {
                    found = Some(v);
                    break;
                }
            }
        }
        found.ok_or_else(|| "Marketplace 網址缺少 itemName 參數".to_string())?
    } else {
        trimmed
    };

    let candidate = candidate.split('#').next().unwrap_or(candidate).trim();
    let (publisher, name) = candidate
        .split_once('.')
        .ok_or_else(|| "擴充套件 ID 格式錯誤，應為 publisher.extension".to_string())?;

    if name.contains('.') || !is_valid_id_segment(publisher) || !is_valid_id_segment(name) {
        return Err("擴充套件 ID 包含非法字元，應為 publisher.extension".to_string());
    }

    Ok(format!(
        "{}.{}",
        publisher.to_ascii_lowercase(),
        name.to_ascii_lowercase()
    ))
}

fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .user_agent("leafmark/0.1")
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))
}

fn extract_install_count(ext: &Value) -> u64 {
    ext.get("statistics")
        .and_then(Value::as_array)
        .and_then(|stats| {
            stats.iter().find_map(|s| {
                let name = s.get("statisticName").and_then(Value::as_str)?;
                if name == "install" {
                    s.get("value").and_then(Value::as_f64).map(|v| v.max(0.0) as u64)
                } else {
                    None
                }
            })
        })
        .unwrap_or(0)
}

/// Searches the VS Code Marketplace Gallery API for Themes matching `query`.
pub async fn search_marketplace_themes(query: &str) -> Result<Vec<MarketplaceThemeSummary>, String> {
    let client = build_http_client()?;
    let trimmed = query.trim();

    let mut criteria = vec![
        json!({ "filterType": 8, "value": "Microsoft.VisualStudio.Code" }),
        json!({ "filterType": 5, "value": "Themes" }),
    ];
    if !trimmed.is_empty() {
        criteria.push(json!({ "filterType": 10, "value": trimmed }));
    }

    let body = json!({
        "filters": [{
            "criteria": criteria,
            "pageNumber": 1,
            "pageSize": 20,
            "sortBy": if trimmed.is_empty() { 4 } else { 0 },
            "sortOrder": 0
        }],
        "assetTypes": [],
        // Include versions + statistics + latest version only
        "flags": 0x1 | 0x2 | 0x100 | 0x200
    });

    let resp = client
        .post(GALLERY_QUERY_URL)
        .header("Accept", GALLERY_ACCEPT)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("無法連線 VS Code Marketplace：{e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Marketplace API 回應錯誤（HTTP {}）",
            resp.status().as_u16()
        ));
    }

    let payload: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析 Marketplace 回應失敗：{e}"))?;

    let extensions = payload
        .pointer("/results/0/extensions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut results = Vec::with_capacity(extensions.len());
    for ext in extensions {
        let Some(pub_name) = ext
            .pointer("/publisher/publisherName")
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(ext_name) = ext.get("extensionName").and_then(Value::as_str) else {
            continue;
        };
        let display_name = ext
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or(ext_name)
            .to_string();
        let publisher = ext
            .pointer("/publisher/displayName")
            .and_then(Value::as_str)
            .unwrap_or(pub_name)
            .to_string();
        let version = ext
            .pointer("/versions/0/version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let short_description = ext
            .get("shortDescription")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        results.push(MarketplaceThemeSummary {
            extension_id: format!("{pub_name}.{ext_name}"),
            display_name,
            publisher,
            version,
            short_description,
            install_count: extract_install_count(&ext),
        });
    }

    Ok(results)
}

fn validate_https_url(raw: &str) -> Result<(), String> {
    if !raw.starts_with("https://") {
        return Err(format!("拒絕非 HTTPS 下載網址：{raw}"));
    }
    Ok(())
}

/// Downloads a `.vsix` package from VS Code Marketplace for the given extension ID or URL.
/// Enforces HTTPS and a strict maximum download size of 15 MB.
pub async fn download_vsix(input: &str) -> Result<(String, Vec<u8>), String> {
    let ext_id = parse_extension_id(input)?;
    let (publisher, name) = ext_id.split_once('.').unwrap();
    let client = build_http_client()?;

    // Query Gallery API to resolve the latest version & VSIXPackage asset URL.
    let body = json!({
        "filters": [{
            "criteria": [
                { "filterType": 7, "value": ext_id },
                { "filterType": 8, "value": "Microsoft.VisualStudio.Code" }
            ],
            "pageNumber": 1,
            "pageSize": 1
        }],
        "assetTypes": ["Microsoft.VisualStudio.Services.VSIXPackage"],
        "flags": 0x1 | 0x2 | 0x200
    });

    let query_resp = client
        .post(GALLERY_QUERY_URL)
        .header("Accept", GALLERY_ACCEPT)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("查詢套件資訊失敗：{e}"))?;

    if !query_resp.status().is_success() {
        return Err(format!(
            "查詢套件資訊失敗（HTTP {}）",
            query_resp.status().as_u16()
        ));
    }

    let payload: Value = query_resp
        .json()
        .await
        .map_err(|e| format!("解析套件資訊失敗：{e}"))?;

    let ext = payload
        .pointer("/results/0/extensions/0")
        .ok_or_else(|| format!("在 VS Code Marketplace 找不到主題套件：{ext_id}"))?;

    let version_obj = ext
        .pointer("/versions/0")
        .ok_or_else(|| format!("套件 {ext_id} 沒有可用版本"))?;

    let version = version_obj
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("套件 {ext_id} 缺少版本號"))?;

    let asset_url = version_obj
        .get("files")
        .and_then(Value::as_array)
        .and_then(|files| {
            files.iter().find_map(|f| {
                let kind = f.get("assetType").and_then(Value::as_str)?;
                if kind == "Microsoft.VisualStudio.Services.VSIXPackage" {
                    f.get("source").and_then(Value::as_str).map(String::from)
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| {
            format!(
                "https://marketplace.visualstudio.com/_apis/public/gallery/publishers/{publisher}/vsextensions/{name}/{version}/vspackage"
            )
        });

    validate_https_url(&asset_url)?;

    let mut dl_resp = client
        .get(&asset_url)
        .send()
        .await
        .map_err(|e| format!("下載 .vsix 失敗：{e}"))?;

    if !dl_resp.status().is_success() {
        return Err(format!(
            "下載 .vsix 失敗（HTTP {}）",
            dl_resp.status().as_u16()
        ));
    }

    if let Some(len) = dl_resp.content_length() {
        if len > MAX_VSIX_DOWNLOAD_BYTES as u64 {
            return Err("下載的 .vsix 超過上限（15 MB）".to_string());
        }
    }

    let mut data = Vec::new();
    while let Some(chunk) = dl_resp
        .chunk()
        .await
        .map_err(|e| format!("讀取 .vsix 串流失敗：{e}"))?
    {
        if data.len().saturating_add(chunk.len()) > MAX_VSIX_DOWNLOAD_BYTES {
            return Err("下載的 .vsix 超過上限（15 MB）".to_string());
        }
        data.extend_from_slice(&chunk);
    }

    Ok((ext_id, data))
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedThemeState {
    active_theme_id: Option<String>,
    installed: Vec<LeafmarkTheme>,
}

/// Persistent manager for built-in and user-installed Leafmark themes.
pub struct ThemeStore {
    dir: PathBuf,
    active_theme_id: String,
    installed: Vec<LeafmarkTheme>,
}

impl ThemeStore {
    pub fn default_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("leafmark")
            .join("themes")
    }

    pub fn load_default() -> Self {
        Self::load_from_dir(Self::default_dir())
    }

    pub fn load_from_dir(dir: PathBuf) -> Self {
        let state_path = dir.join("themes.json");
        let persisted = fs::read_to_string(&state_path)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedThemeState>(&s).ok())
            .unwrap_or_default();

        let mut store = Self {
            dir,
            active_theme_id: persisted
                .active_theme_id
                .unwrap_or_else(|| "builtin-light".to_string()),
            installed: persisted
                .installed
                .into_iter()
                .filter(|t| t.source != "builtin")
                .collect(),
        };

        // Ensure active_theme_id always resolves to an existing theme
        if store.find_theme(&store.active_theme_id).is_none() {
            store.active_theme_id = "builtin-light".to_string();
        }
        store
    }

    fn persist(&self) -> Result<(), String> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Failed to create themes dir {}: {e}", self.dir.display()))?;

        let state = PersistedThemeState {
            active_theme_id: Some(self.active_theme_id.clone()),
            installed: self.installed.clone(),
        };
        let json = serde_json::to_vec_pretty(&state)
            .map_err(|e| format!("Failed to serialize theme state: {e}"))?;

        let tmp_path = self.dir.join("themes.json.tmp");
        let target_path = self.dir.join("themes.json");
        {
            let mut f = fs::File::create(&tmp_path)
                .map_err(|e| format!("Failed to write temp theme file: {e}"))?;
            f.write_all(&json)
                .and_then(|_| f.sync_all())
                .map_err(|e| format!("Failed to flush temp theme file: {e}"))?;
        }
        fs::rename(&tmp_path, &target_path)
            .map_err(|e| format!("Failed to replace theme state file: {e}"))?;
        Ok(())
    }

    fn find_theme(&self, theme_id: &str) -> Option<LeafmarkTheme> {
        if theme_id == "builtin-light" {
            return Some(builtin_light_theme());
        }
        if theme_id == "builtin-dark" {
            return Some(builtin_dark_theme());
        }
        self.installed.iter().find(|t| t.id == theme_id).cloned()
    }

    pub fn list_themes(&self) -> Vec<LeafmarkTheme> {
        let mut all = Vec::with_capacity(2 + self.installed.len());
        all.push(builtin_light_theme());
        all.push(builtin_dark_theme());
        all.extend(self.installed.iter().cloned());
        all
    }

    pub fn active_theme(&self) -> LeafmarkTheme {
        self.find_theme(&self.active_theme_id)
            .unwrap_or_else(builtin_light_theme)
    }

    pub fn set_active_theme(&mut self, theme_id: &str) -> Result<LeafmarkTheme, String> {
        let theme = self
            .find_theme(theme_id)
            .ok_or_else(|| format!("找不到主題：{theme_id}"))?;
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
            return Err("沒有可安裝的主題".to_string());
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
            .map_err(|e| format!("無法讀取檔案資訊（{}）：{e}", path.display()))?;
        if meta.len() > MAX_VSIX_DOWNLOAD_BYTES as u64 {
            return Err("主題檔案超過上限（15 MB）".to_string());
        }
        let bytes = fs::read(path)
            .map_err(|e| format!("無法讀取主題檔案（{}）：{e}", path.display()))?;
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
            return Err("不支援的主題格式，請選擇 .vsix 或 .json 檔案".to_string());
        };

        self.install_themes(themes, true)
    }

    pub fn delete_theme(&mut self, theme_id: &str) -> Result<LeafmarkTheme, String> {
        if theme_id == "builtin-light" || theme_id == "builtin-dark" {
            return Err("內建主題無法刪除".to_string());
        }
        let before = self.installed.len();
        self.installed.retain(|t| t.id != theme_id);
        if self.installed.len() == before {
            return Err(format!("找不到要刪除的主題：{theme_id}"));
        }
        if self.active_theme_id == theme_id {
            self.active_theme_id = "builtin-light".to_string();
        }
        self.persist()?;
        Ok(self.active_theme())
    }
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
        std::env::temp_dir().join(format!("leafmark_theme_test_{tag}_{nanos}"))
    }

    #[test]
    fn parses_extension_id_and_marketplace_url() {
        assert_eq!(
            parse_extension_id("dahong.theme-bear").unwrap(),
            "dahong.theme-bear"
        );
        assert_eq!(
            parse_extension_id("  DaHong.Theme-Bear  ").unwrap(),
            "dahong.theme-bear"
        );
        assert_eq!(
            parse_extension_id(
                "https://marketplace.visualstudio.com/items?itemName=dahong.theme-bear&ssr=false#overview"
            )
            .unwrap(),
            "dahong.theme-bear"
        );
        assert!(parse_extension_id("").is_err());
        assert!(parse_extension_id("invalid-no-dot").is_err());
        assert!(parse_extension_id("a.b.c").is_err());
        assert!(parse_extension_id("../etc.passwd").is_err());
        assert!(parse_extension_id("https://marketplace.visualstudio.com/items").is_err());
    }

    #[test]
    fn theme_store_persists_switches_and_falls_back_on_delete() {
        let dir = temp_dir("persist");
        let _ = fs::remove_dir_all(&dir);

        let mut store = ThemeStore::load_from_dir(dir.clone());
        assert_eq!(store.active_theme().id, "builtin-light");
        assert_eq!(store.list_themes().len(), 2);

        // Install a custom theme
        let mut custom = builtin_dark_theme();
        custom.id = "dahong.theme-bear:bear-theme".to_string();
        custom.label = "Bear Theme".to_string();
        custom.source = "marketplace".to_string();
        custom.extension_id = Some("dahong.theme-bear".to_string());

        let res = store.install_themes(vec![custom.clone()], true).unwrap();
        assert_eq!(res.active_theme.id, custom.id);
        assert_eq!(res.themes.len(), 3);

        // Reload from disk to verify persistence
        let mut reloaded = ThemeStore::load_from_dir(dir.clone());
        assert_eq!(reloaded.active_theme().id, custom.id);
        assert_eq!(reloaded.list_themes().len(), 3);

        // Cannot delete built-in
        assert!(reloaded.delete_theme("builtin-light").is_err());
        assert!(reloaded.delete_theme("builtin-dark").is_err());

        // Deleting active custom theme falls back to builtin-light
        let fallback = reloaded.delete_theme(&custom.id).unwrap();
        assert_eq!(fallback.id, "builtin-light");
        assert_eq!(reloaded.list_themes().len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }
}
