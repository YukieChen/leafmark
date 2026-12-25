//! Unified application data directory resolution (portable-first with safe fallback)
//! and one-way first-run migration from the legacy OS config directory.

use crate::core::model::{canonical_path_key, normalize_path};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const PORTABLE_DATA_DIR_NAME: &str = "leafmark-data";

static PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Legacy OS configuration directory (`<config_dir>/leafmark`, or `.leafmark`).
pub fn default_fallback_dir() -> PathBuf {
    dirs::config_dir()
        .map(|p| p.join("leafmark"))
        .unwrap_or_else(|| PathBuf::from(".leafmark"))
}

/// Resolves the single application data directory:
/// prefers `<exe_dir>/leafmark-data` when writable, otherwise falls back to the OS config dir.
pub fn resolve_app_data_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    resolve_app_data_dir_with(exe_dir.as_deref(), default_fallback_dir())
}

/// Testable core resolver for portable-first app data directory selection.
pub fn resolve_app_data_dir_with(exe_dir: Option<&Path>, fallback_dir: PathBuf) -> PathBuf {
    if let Some(dir) = exe_dir {
        let candidate = dir.join(PORTABLE_DATA_DIR_NAME);
        if ensure_writable_dir(&candidate) {
            migrate_legacy_config_if_needed(&fallback_dir, &candidate);
            return candidate;
        }
    }
    fallback_dir
}

/// Verifies real write permission by creating and immediately deleting a unique probe file.
/// Avoids relying on `metadata.permissions().readonly()`, which is unreliable under Windows NTFS ACLs.
/// If the directory did not exist before and the probe fails, removes the empty created directory.
fn ensure_writable_dir(dir: &Path) -> bool {
    let existed = dir.exists();
    if existed {
        if !dir.is_dir() {
            return false;
        }
    } else if fs::create_dir_all(dir).is_err() {
        return false;
    }

    let pid = std::process::id();
    let seq = PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let probe_path = dir.join(format!(".leafmark-write-probe-{pid}-{seq}"));

    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)
    {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe_path);
            true
        }
        Err(_) => {
            if !existed {
                // Never leave behind an unusable empty portable directory.
                let _ = fs::remove_dir(dir);
            }
            false
        }
    }
}

fn is_same_dir(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    #[cfg(windows)]
    {
        return a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy());
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn has_any_json_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("json"))
            .unwrap_or(false);
        if !is_json {
            return false;
        }
        fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
    })
}

fn has_existing_portable_config(portable_dir: &Path) -> bool {
    portable_dir.join("themes").join("themes.json").exists()
        || has_any_json_file(&portable_dir.join("export-styles"))
        || portable_dir.join("export-state.json").exists()
        || portable_dir.join("preferences.json").exists()
}

fn copy_regular_file_if_missing(src: &Path, dst: &Path) {
    let meta = match fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            eprintln!(
                "[leafmark] 遷移時無法讀取來源檔案資訊 '{}'：{e}",
                src.display()
            );
            return;
        }
    };

    if !meta.file_type().is_file() {
        return;
    }

    // Never overwrite any existing destination file or symlink.
    if fs::symlink_metadata(dst).is_ok() {
        return;
    }

    if let Some(parent) = dst.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!(
                "[leafmark] 遷移時無法建立目標資料夾 '{}'：{e}",
                parent.display()
            );
            return;
        }
    }

    if let Err(e) = fs::copy(src, dst) {
        eprintln!(
            "[leafmark] 遷移檔案失敗 '{}' -> '{}'：{e}",
            src.display(),
            dst.display()
        );
    }
}

fn migrate_legacy_config_if_needed(fallback_dir: &Path, portable_dir: &Path) {
    if is_same_dir(fallback_dir, portable_dir) || !fallback_dir.is_dir() {
        return;
    }
    if has_existing_portable_config(portable_dir) {
        return;
    }

    copy_regular_file_if_missing(
        &fallback_dir.join("themes").join("themes.json"),
        &portable_dir.join("themes").join("themes.json"),
    );
    copy_regular_file_if_missing(
        &fallback_dir.join("export-state.json"),
        &portable_dir.join("export-state.json"),
    );
    copy_regular_file_if_missing(
        &fallback_dir.join("preferences.json"),
        &portable_dir.join("preferences.json"),
    );

    let legacy_styles_dir = fallback_dir.join("export-styles");
    if let Ok(entries) = fs::read_dir(&legacy_styles_dir) {
        let target_styles_dir = portable_dir.join("export-styles");
        for entry_res in entries {
            let entry = match entry_res {
                Ok(e) => e,
                Err(e) => {
                    eprintln!(
                        "[leafmark] 遷移時讀取資料夾項目失敗 '{}'：{e}",
                        legacy_styles_dir.display()
                    );
                    continue;
                }
            };
            let src_path = entry.path();
            let is_json = src_path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("json"))
                .unwrap_or(false);
            if !is_json {
                continue;
            }
            let Some(file_name) = src_path.file_name() else {
                continue;
            };
            copy_regular_file_if_missing(&src_path, &target_styles_dir.join(file_name));
        }
    }
}

/// Parse file path arguments from a CLI invocation (`argv`).
/// - Skips `args[0]` (executable path).
/// - Respects `--` separator: every argument after `--` is treated as a file path.
/// - Before `--`, skips option flags starting with `-`.
/// - Resolves relative paths against `cwd`.
/// - Keeps only existing regular files (`is_file()`).
/// - Deduplicates by canonical path key (case-insensitive on Windows).
pub fn parse_cli_file_args(args: &[String], cwd: Option<&Path>) -> Vec<PathBuf> {
    let mut after_sep = false;
    let mut seen = HashSet::new();
    let mut result = Vec::new();

    for raw in args.iter().skip(1) {
        if raw.is_empty() {
            continue;
        }
        if !after_sep {
            if raw == "--" {
                after_sep = true;
                continue;
            }
            if raw.starts_with('-') {
                continue;
            }
        }

        let p = Path::new(raw);
        let candidate = if p.is_relative() {
            match cwd {
                Some(base) => base.join(p),
                None => p.to_path_buf(),
            }
        } else {
            p.to_path_buf()
        };

        if !candidate.is_file() {
            continue;
        }

        let key = canonical_path_key(&candidate);
        if seen.insert(key) {
            result.push(normalize_path(&candidate));
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let path = std::env::temp_dir().join(format!("leafmark-paths-{label}-{pid}-{seq}"));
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
    fn prefers_writable_exe_dir_portable_folder() {
        let root = TestDir::new("writable");
        let exe_dir = root.path.join("app");
        let fallback = root.path.join("config");
        fs::create_dir_all(&exe_dir).unwrap();

        let resolved = resolve_app_data_dir_with(Some(&exe_dir), fallback);
        assert_eq!(resolved, exe_dir.join(PORTABLE_DATA_DIR_NAME));
        assert!(resolved.is_dir());

        // No probe files left behind.
        let leftover_probes: Vec<_> = fs::read_dir(&resolved)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".leafmark-write-probe-")
            })
            .collect();
        assert!(leftover_probes.is_empty());
    }

    #[test]
    fn falls_back_when_exe_dir_is_none_or_unwritable() {
        let root = TestDir::new("fallback");
        let fallback = root.path.join("fallback-config");

        // None exe_dir
        assert_eq!(resolve_app_data_dir_with(None, fallback.clone()), fallback);

        // exe_dir points to an existing regular file -> cannot create subdir
        let exe_as_file = root.path.join("not-a-dir");
        fs::write(&exe_as_file, b"file").unwrap();
        assert_eq!(
            resolve_app_data_dir_with(Some(&exe_as_file), fallback.clone()),
            fallback
        );

        // portable path itself exists as a regular file -> cannot use as dir
        let exe_with_blocking_file = root.path.join("app-blocked");
        fs::create_dir_all(&exe_with_blocking_file).unwrap();
        fs::write(exe_with_blocking_file.join(PORTABLE_DATA_DIR_NAME), b"x").unwrap();
        assert_eq!(
            resolve_app_data_dir_with(Some(&exe_with_blocking_file), fallback.clone()),
            fallback
        );
    }

    #[test]
    fn migrates_legacy_config_once_without_deleting_or_overwriting() {
        let root = TestDir::new("migrate");
        let exe_dir = root.path.join("portable-app");
        let fallback = root.path.join("legacy-config");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(fallback.join("themes")).unwrap();
        fs::create_dir_all(fallback.join("export-styles")).unwrap();

        let themes_src = fallback.join("themes").join("themes.json");
        let state_src = fallback.join("export-state.json");
        let prefs_src = fallback.join("preferences.json");
        let style_src = fallback.join("export-styles").join("custom.json");
        let ignored_txt = fallback.join("export-styles").join("notes.txt");

        fs::write(&themes_src, br#"{"active_theme_id":"builtin-dark"}"#).unwrap();
        fs::write(&state_src, br#"{"lastExportStyleId":"custom"}"#).unwrap();
        fs::write(&prefs_src, br#"{"wordWrap":false,"zoom":120}"#).unwrap();
        fs::write(&style_src, br#"{"name":"Custom"}"#).unwrap();
        fs::write(&ignored_txt, b"ignore me").unwrap();

        let portable = resolve_app_data_dir_with(Some(&exe_dir), fallback.clone());
        assert_eq!(portable, exe_dir.join(PORTABLE_DATA_DIR_NAME));

        // Destination received expected files.
        assert_eq!(
            fs::read_to_string(portable.join("themes").join("themes.json")).unwrap(),
            r#"{"active_theme_id":"builtin-dark"}"#
        );
        assert_eq!(
            fs::read_to_string(portable.join("export-state.json")).unwrap(),
            r#"{"lastExportStyleId":"custom"}"#
        );
        assert_eq!(
            fs::read_to_string(portable.join("preferences.json")).unwrap(),
            r#"{"wordWrap":false,"zoom":120}"#
        );
        assert_eq!(
            fs::read_to_string(portable.join("export-styles").join("custom.json")).unwrap(),
            r#"{"name":"Custom"}"#
        );
        assert!(!portable.join("export-styles").join("notes.txt").exists());

        // Legacy source files are untouched.
        assert!(themes_src.exists());
        assert!(state_src.exists());
        assert!(prefs_src.exists());
        assert!(style_src.exists());

        // Modify destination and re-run resolver: must NOT overwrite existing portable files.
        fs::write(
            portable.join("export-state.json"),
            br#"{"lastExportStyleId":"default"}"#,
        )
        .unwrap();
        let _ = resolve_app_data_dir_with(Some(&exe_dir), fallback);
        assert_eq!(
            fs::read_to_string(portable.join("export-state.json")).unwrap(),
            r#"{"lastExportStyleId":"default"}"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn migration_skips_symlinks() {
        let root = TestDir::new("symlink");
        let exe_dir = root.path.join("portable-app");
        let fallback = root.path.join("legacy-config");
        let secret = root.path.join("secret.json");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(fallback.join("export-styles")).unwrap();
        fs::write(&secret, br#"{"secret":true}"#).unwrap();
        std::os::unix::fs::symlink(&secret, fallback.join("export-styles").join("link.json"))
            .unwrap();

        let portable = resolve_app_data_dir_with(Some(&exe_dir), fallback);
        assert!(!portable.join("export-styles").join("link.json").exists());
    }

    #[test]
    fn empty_export_styles_dir_does_not_skip_migration() {
        let root = TestDir::new("empty-styles");
        let exe_dir = root.path.join("portable-app");
        let fallback = root.path.join("legacy-config");
        let portable_dir = exe_dir.join(PORTABLE_DATA_DIR_NAME);
        fs::create_dir_all(portable_dir.join("export-styles")).unwrap();
        fs::create_dir_all(fallback.join("export-styles")).unwrap();
        fs::write(fallback.join("preferences.json"), br#"{"wordWrap":false}"#).unwrap();
        fs::write(
            fallback.join("export-styles").join("custom.json"),
            br#"{"name":"Custom"}"#,
        )
        .unwrap();

        let resolved = resolve_app_data_dir_with(Some(&exe_dir), fallback);
        assert_eq!(resolved, portable_dir);
        assert_eq!(
            fs::read_to_string(resolved.join("preferences.json")).unwrap(),
            r#"{"wordWrap":false}"#
        );
        assert_eq!(
            fs::read_to_string(resolved.join("export-styles").join("custom.json")).unwrap(),
            r#"{"name":"Custom"}"#
        );
    }

    #[test]
    fn parse_cli_file_args_filters_flags_dirs_missing_and_deduplicates() {
        let root = TestDir::new("cli-args");
        let sub = root.path.join("notes");
        fs::create_dir_all(&sub).unwrap();

        let file_a = root.path.join("a.md");
        let file_b = sub.join("b.md");
        let dash_file = root.path.join("-weird.md");
        fs::write(&file_a, "# A").unwrap();
        fs::write(&file_b, "# B").unwrap();
        fs::write(&dash_file, "# Dash").unwrap();

        let args = vec![
            "leafmark.exe".to_string(),
            "--some-flag".to_string(),
            "-x".to_string(),
            "notes".to_string(), // directory -> skip
            "missing.md".to_string(), // nonexistent -> skip
            "".to_string(), // empty -> skip
            "a.md".to_string(), // relative -> keep
            "./notes/../a.md".to_string(), // duplicate of a.md -> skip
            file_b.to_string_lossy().into_owned(), // absolute -> keep
            "--".to_string(),
            "-weird.md".to_string(), // after `--` -> treated as file path, keep
        ];

        let parsed = parse_cli_file_args(&args, Some(&root.path));
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], normalize_path(&file_a));
        assert_eq!(parsed[1], normalize_path(&file_b));
        assert_eq!(parsed[2], normalize_path(&dash_file));

        // When no args other than executable are passed, returns empty.
        let empty = parse_cli_file_args(&["leafmark".to_string()], Some(&root.path));
        assert!(empty.is_empty());
    }
}
