use crate::core::folder;
use crate::core::model::{
    canonical_path_key, normalized_path_key, strip_windows_verbatim_prefix, DocumentTab,
    CommitError, DocumentCommitGuard, DocumentText, WorkspaceState,
};
use crate::core::storage::normalize_line_endings;
use regex::{NoExpand, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

pub struct SearchQuery {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSearchMatch {
    pub file_path: String,
    pub rel_path: String,
    pub file_name: String,
    pub tab_id: Option<u64>,
    pub line: usize,
    pub col: usize,
    pub doc_hash: u32,
    pub doc_utf16_len: usize,
    pub utf16_start: usize,
    pub utf16_end: usize,
    pub line_utf16_start: usize,
    pub line_utf16_end: usize,
    pub line_text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSearchResult {
    pub matches: Vec<FolderSearchMatch>,
    pub total_matches: usize,
    pub matched_files: usize,
    pub scanned_files: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchScope {
    CurrentTab,
    AllOpenTabs,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub scope: SearchScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMatch {
    pub tab_id: u64,
    pub tab_revision: u64,
    pub tab_title: String,
    pub line: usize,
    pub column: usize,
    pub byte_start: usize,
    pub byte_end: usize,
    pub utf16_start: usize,
    pub utf16_end: usize,
    pub line_utf16_start: usize,
    pub line_utf16_end: usize,
    pub line_text: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSearchResult {
    pub matches: Vec<SearchMatch>,
    pub total_matches: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceAllSummary {
    pub affected_tabs: usize,
    pub total_replacements: usize,
    pub updated_tabs: Vec<u64>,
    pub skipped_tabs: Vec<u64>,
}

pub struct SearchTab {
    pub id: u64,
    pub title: String,
    pub path: Option<PathBuf>,
    pub revision: u64,
    pub read_only: bool,
    pub content: DocumentText,
}

pub fn snapshot_tabs(ws: &WorkspaceState, scope: SearchScope, writable_only: bool) -> Vec<SearchTab> {
    ws.tabs.iter()
        .filter(|tab| scope == SearchScope::AllOpenTabs || Some(tab.id) == ws.active_tab_id)
        .filter(|tab| !writable_only || !tab.read_only)
        .map(|tab| SearchTab {
            id: tab.id,
            title: tab.title.clone(),
            path: tab.path.clone(),
            revision: tab.revision,
            read_only: tab.read_only,
            content: tab.content.clone(),
        })
        .collect()
}

fn build_regex(options: &SearchOptions) -> Result<Option<Regex>, String> {
    compile_query(&SearchQuery {
        query: options.query.clone(),
        case_sensitive: options.case_sensitive,
        whole_word: options.whole_word,
        use_regex: options.use_regex,
    })
}

fn compile_query(options: &SearchQuery) -> Result<Option<Regex>, String> {
    if options.query.is_empty() {
        return Ok(None);
    }

    let base_pattern = if options.use_regex {
        options.query.clone()
    } else {
        regex::escape(&options.query)
    };

    let full_pattern = if options.whole_word {
        format!(r"\b(?:{base_pattern})\b")
    } else {
        base_pattern
    };

    RegexBuilder::new(&full_pattern)
        .case_insensitive(!options.case_sensitive)
        .multi_line(true)
        .build()
        .map(Some)
        .map_err(|e| format!("Invalid regular expression: {e}"))
}

const MAX_MATCHES_PER_TAB: usize = 5_000;
const MAX_FOLDER_MATCHES: usize = 1_000;
const MAX_FOLDER_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const SNIPPET_CHARS: usize = 240;

struct SearchCursor {
    line: usize,
    column: usize,
    utf16: usize,
}

impl SearchCursor {
    fn advance(&mut self, text: &str) {
        for ch in text.chars() {
            self.utf16 += ch.len_utf16();
            if ch == '\n' {
                self.line += 1;
                self.column = 1;
            } else {
                self.column += 1;
            }
        }
    }
}

// Keep the visible part of the match first, then balance the remaining context.
// All scans here are bounded, even when the line or match spans megabytes.
fn match_snippet(text: &str, start: usize, end: usize) -> (String, usize, usize) {
    let mut visible_end = start;
    let mut budget = SNIPPET_CHARS;
    for ch in text[start..end].chars().take(SNIPPET_CHARS) {
        if ch == '\n' {
            break;
        }
        visible_end += ch.len_utf8();
        budget -= 1;
    }

    let mut left = text[..start].chars().rev().take_while(|&c| c != '\n');
    let mut from = start;
    for ch in left.by_ref().take(budget / 2) {
        from -= ch.len_utf8();
        budget -= 1;
    }
    let mut to = visible_end;
    for ch in text[visible_end..].chars().take(budget) {
        if ch == '\n' {
            break;
        }
        to += ch.len_utf8();
        budget -= 1;
    }
    for ch in left.take(budget) {
        from -= ch.len_utf8();
    }

    let offset = text[from..start].encode_utf16().count();
    let length = text[start..visible_end].encode_utf16().count();
    (text[from..to].to_owned(), offset, offset + length)
}

struct TextMatch {
    line: usize,
    column: usize,
    byte_start: usize,
    byte_end: usize,
    utf16_start: usize,
    utf16_end: usize,
    line_utf16_start: usize,
    line_utf16_end: usize,
    line_text: String,
}

fn text_matches<'text, I: Iterator<Item = regex::Match<'text>>>(
    content: &'text str,
    matches: I,
) -> impl Iterator<Item = TextMatch> + use<'text, I> {
    let mut cursor_byte = 0usize;
    let mut cursor = SearchCursor {
        line: 1,
        column: 1,
        utf16: 0,
    };

    matches.map(move |m| {
        let byte_start = m.start();
        let byte_end = m.end();
        cursor.advance(&content[cursor_byte..byte_start]);
        let (line, column, utf16_start) = (cursor.line, cursor.column, cursor.utf16);
        cursor.advance(m.as_str());
        cursor_byte = byte_end;
        let (line_text, line_utf16_start, line_utf16_end) =
            match_snippet(content, byte_start, byte_end);

        TextMatch {
            line,
            column,
            byte_start,
            byte_end,
            utf16_start,
            utf16_end: cursor.utf16,
            line_utf16_start,
            line_utf16_end,
            line_text,
        }
    })
}

fn search_tab(tab: &SearchTab, re: &Regex, result: &mut DocumentSearchResult) {
    let mut hits = re.find_iter(&tab.content);
    let start = result.matches.len();
    for m in text_matches(&tab.content, hits.by_ref().take(MAX_MATCHES_PER_TAB)) {
        result.matches.push(SearchMatch {
            tab_id: tab.id,
            tab_revision: tab.revision,
            tab_title: tab.title.clone(),
            line: m.line,
            column: m.column,
            byte_start: m.byte_start,
            byte_end: m.byte_end,
            utf16_start: m.utf16_start,
            utf16_end: m.utf16_end,
            line_utf16_start: m.line_utf16_start,
            line_utf16_end: m.line_utf16_end,
            line_text: m.line_text,
        });
    }
    // Count the tail without building snippets or calculating offsets.
    let omitted = hits.count();
    result.truncated |= omitted != 0;
    result.total_matches += result.matches.len() - start + omitted;
}

fn read_folder_text(root: &Path, target: &Path) -> Option<String> {
    let (_, file, meta) = folder::open_regular_file_inside_root(root, target).ok()?;
    if meta.len() > MAX_FOLDER_SEARCH_FILE_BYTES {
        return None;
    }
    let mut raw = String::new();
    // Bound reads even if the file grew since the metadata check.
    let bytes = file
        .take(MAX_FOLDER_SEARCH_FILE_BYTES + 1)
        .read_to_string(&mut raw)
        .ok()?;
    if u64::try_from(bytes).ok()? > MAX_FOLDER_SEARCH_FILE_BYTES || raw.contains('\0') {
        return None;
    }
    Some(normalize_line_endings(&raw).0)
}

// FNV-1a over UTF-16 units, matching hashUtf16 in search.js.
fn document_fingerprint(content: &str) -> (u32, usize) {
    content.encode_utf16().fold((0x811c_9dc5, 0), |(hash, len), unit| {
        ((hash ^ u32::from(unit)).wrapping_mul(0x0100_0193), len + 1)
    })
}

fn searchable_text(text: &str) -> bool {
    text.len() as u64 <= MAX_FOLDER_SEARCH_FILE_BYTES && !text.contains('\0')
}

pub fn folder_tab_snapshot(root: &Path, tabs: &[DocumentTab]) -> Vec<(u64, PathBuf, Option<String>)> {
    // Tab paths are already normalized. Avoid filesystem I/O under the workspace lock.
    let root = strip_windows_verbatim_prefix(root.to_owned());
    #[cfg(windows)]
    let root = PathBuf::from(normalized_path_key(&root));
    tabs.iter()
        .filter_map(|tab| {
            let path = tab.path.as_ref()?;
            #[cfg(windows)]
            let inside = Path::new(&normalized_path_key(path)).starts_with(&root);
            #[cfg(not(windows))]
            let inside = path.starts_with(&root);
            if !inside {
                return None;
            }
            // An excluded open buffer still shadows its on-disk version.
            let text = searchable_text(&tab.content).then(|| tab.content.to_string());
            Some((tab.id, path.clone(), text))
        })
        .collect()
}

pub fn search_in_folder(
    root: &Path,
    open_tabs: &[(u64, PathBuf, Option<String>)],
    query: &SearchQuery,
) -> Result<FolderSearchResult, String> {
    search_in_folder_cancellable(root, open_tabs, query, || false)
}

pub fn search_in_folder_cancellable(
    root: &Path,
    open_tabs: &[(u64, PathBuf, Option<String>)],
    query: &SearchQuery,
    is_cancelled: impl Fn() -> bool,
) -> Result<FolderSearchResult, String> {
    if is_cancelled() {
        return Ok(FolderSearchResult::default());
    }
    search_canonical_folder(&folder::folder_root(root)?, open_tabs, query, is_cancelled)
}

/// Use the root validated by AppState::folder_root or search_in_folder.
/// Re-resolving it here could silently authorize a different directory.
pub(crate) fn search_canonical_folder(
    canonical_root: &Path,
    open_tabs: &[(u64, PathBuf, Option<String>)],
    query: &SearchQuery,
    is_cancelled: impl Fn() -> bool,
) -> Result<FolderSearchResult, String> {
    let mut result = FolderSearchResult::default();
    if is_cancelled() {
        return Ok(result);
    }
    let Some(re) = compile_query(query)? else {
        return Ok(result);
    };
    let tree = match folder::scan_canonical_folder(canonical_root, &is_cancelled) {
        Err(_) if is_cancelled() => return Ok(result),
        tree => tree?,
    };
    result.truncated = tree.truncated;
    let mut tabs = HashMap::with_capacity(open_tabs.len());
    for (id, path, text) in open_tabs {
        if is_cancelled() {
            return Ok(FolderSearchResult::default());
        }
        tabs.insert(canonical_path_key(path), (*id, text.as_deref()));
    }
    let mut pending: Vec<_> = tree.entries.iter().rev().collect();
    while let Some(entry) = pending.pop() {
        if entry.is_dir {
            pending.extend(entry.children.iter().rev());
            continue;
        }
        if is_cancelled() {
            return Ok(FolderSearchResult::default());
        }
        let target = Path::new(&entry.rel_path);
        let (tab_id, content) = match tabs.get(&normalized_path_key(Path::new(&entry.path))) {
            Some(&(_, None)) => continue,
            Some(&(id, Some(text))) => {
                let Ok((path, meta)) = folder::regular_file(canonical_root, target) else {
                    continue;
                };
                if meta.len() > MAX_FOLDER_SEARCH_FILE_BYTES
                    || !path.canonicalize().is_ok_and(|p| p.starts_with(canonical_root))
                    || !searchable_text(text)
                {
                    continue;
                }
                (Some(id), Cow::Borrowed(text))
            }
            None => {
                let Some(text) = read_folder_text(canonical_root, target) else {
                    continue;
                };
                (None, Cow::Owned(text))
            }
        };
        result.scanned_files += 1;
        let mut fingerprint = None;
        for m in text_matches(&content, re.find_iter(&content)) {
            if result.total_matches == MAX_FOLDER_MATCHES {
                result.truncated = true;
                return Ok(result);
            }
            let (doc_hash, doc_utf16_len) = *fingerprint.get_or_insert_with(|| {
                result.matched_files += 1;
                document_fingerprint(&content)
            });
            result.total_matches += 1;
            result.matches.push(FolderSearchMatch {
                file_path: entry.path.clone(),
                rel_path: entry.rel_path.clone(),
                file_name: entry.name.clone(),
                tab_id,
                line: m.line,
                col: m.column,
                doc_hash,
                doc_utf16_len,
                utf16_start: m.utf16_start,
                utf16_end: m.utf16_end,
                line_utf16_start: m.line_utf16_start,
                line_utf16_end: m.line_utf16_end,
                line_text: m.line_text,
            });
        }
    }
    Ok(result)
}

/// Search either the active tab or all open tabs in the workspace.
pub fn search_workspace(
    ws: &WorkspaceState,
    options: &SearchOptions,
) -> Result<DocumentSearchResult, String> {
    search_snapshot(&snapshot_tabs(ws, options.scope, false), options)
}

pub fn search_snapshot(
    tabs: &[SearchTab],
    options: &SearchOptions,
) -> Result<DocumentSearchResult, String> {
    let mut results = DocumentSearchResult::default();
    let Some(re) = build_regex(options)? else {
        return Ok(results);
    };

    for tab in tabs {
        search_tab(tab, &re, &mut results);
    }

    Ok(results)
}

/// Replace a single match by UTF-8 byte offsets in memory.
/// Verifies `expected_revision` against `tab.revision` to prevent stale-offset overwrites
/// and expands regex capture groups when `options.use_regex` is true.
pub fn replace_one(
    ws: &mut WorkspaceState,
    tab_id: u64,
    expected_revision: u64,
    byte_start: usize,
    byte_end: usize,
    options: &SearchOptions,
    replacement: &str,
) -> Result<(), String> {
    let guard = DocumentCommitGuard {
        require_active: options.scope == SearchScope::CurrentTab,
        expected_revision: Some(expected_revision),
        ..DocumentCommitGuard::writable(tab_id)
    };
    let tab = ws.validate_commit_guard_mut(guard).map_err(|err| match err {
        CommitError::RevisionChanged { expected, actual } => format!(
            "Stale search match for tab {tab_id}: expected revision {expected}, current revision {actual}"
        ),
        other => other.into(),
    })?;

    if byte_start > byte_end || byte_end > tab.content.len() {
        return Err(format!(
            "Invalid byte range {byte_start}..{byte_end} for content length {}",
            tab.content.len()
        ));
    }

    if !tab.content.is_char_boundary(byte_start) || !tab.content.is_char_boundary(byte_end) {
        return Err(format!(
            "Byte range {byte_start}..{byte_end} does not fall on valid UTF-8 character boundaries"
        ));
    }

    // Match against the full document so word boundaries see both neighbors.
    let re = build_regex(options)?
        .ok_or_else(|| "Search query cannot be empty for replacement".to_string())?;
    let caps = re
        .captures_at(&tab.content, byte_start)
        .filter(|caps| caps.get(0).is_some_and(|m| m.range() == (byte_start..byte_end)))
        .ok_or_else(|| format!("Stale search match at byte range {byte_start}..{byte_end}"))?;
    let normalized_replacement = replacement.replace("\r\n", "\n").replace('\r', "\n");
    let final_replacement = if options.use_regex {
        let mut expanded = String::new();
        caps.expand(&normalized_replacement, &mut expanded);
        expanded
    } else {
        normalized_replacement
    };

    let mut new_content = String::with_capacity(
        tab.content.len() - (byte_end - byte_start) + final_replacement.len(),
    );
    new_content.push_str(&tab.content[..byte_start]);
    new_content.push_str(&final_replacement);
    new_content.push_str(&tab.content[byte_end..]);

    if tab.commit_normalized_content(new_content) {
        ws.record_change();
    }
    Ok(())
}

/// Replace all matches in the current tab or across all open tabs.
/// Modifies tabs strictly in memory (never writes to disk) and updates dirty state automatically.
pub fn replace_all(
    ws: &mut WorkspaceState,
    options: &SearchOptions,
    replacement: &str,
) -> Result<ReplaceAllSummary, String> {
    let tabs = snapshot_tabs(ws, options.scope, true);
    let plan = plan_replacements(&tabs, options, replacement)?;
    Ok(commit_replacements(ws, plan))
}

pub struct Replacement {
    id: u64,
    revision: u64,
    count: usize,
    changed_text: Option<DocumentText>,
}

pub fn plan_replacements(
    tabs: &[SearchTab],
    options: &SearchOptions,
    replacement: &str,
) -> Result<Vec<Replacement>, String> {
    let Some(re) = build_regex(options)? else {
        return Ok(Vec::new());
    };

    let normalized_replacement = replacement.replace("\r\n", "\n").replace('\r', "\n");
    let mut plan = Vec::new();
    for tab in tabs {
        if tab.read_only {
            continue;
        }

        let count = re.find_iter(&tab.content).count();
        if count == 0 {
            continue;
        }

        let new_content = if options.use_regex {
            re.replace_all(&tab.content, normalized_replacement.as_str())
                .into_owned()
        } else {
            re.replace_all(&tab.content, NoExpand(normalized_replacement.as_str()))
                .into_owned()
        };

        plan.push(Replacement {
            id: tab.id,
            revision: tab.revision,
            count,
            changed_text: (tab.content != new_content.as_str()).then(|| new_content.into()),
        });
    }
    Ok(plan)
}

pub fn commit_replacements(ws: &mut WorkspaceState, plan: Vec<Replacement>) -> ReplaceAllSummary {
    let mut updated_tabs = Vec::new();
    let mut skipped_tabs = Vec::new();
    let mut total_replacements = 0;
    let mut changed = false;
    for change in plan {
        let guard = DocumentCommitGuard {
            expected_revision: Some(change.revision),
            ..DocumentCommitGuard::writable(change.id)
        };
        let Ok(tab) = ws.validate_commit_guard_mut(guard) else {
            skipped_tabs.push(change.id);
            continue;
        };
        if let Some(text) = change.changed_text {
            tab.install_changed_text(text);
            changed = true;
        }
        total_replacements += change.count;
        updated_tabs.push(change.id);
    }
    if changed {
        ws.record_change();
    }
    ReplaceAllSummary {
        affected_tabs: updated_tabs.len(),
        total_replacements,
        updated_tabs,
        skipped_tabs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::folder::tests::Temp;
    use crate::core::model::LineEnding;
    use crate::core::storage::open_file_into_workspace;
    use std::fs;
    use std::path::PathBuf;

    fn folder_query() -> SearchQuery {
        SearchQuery {
            query: "leaf".into(),
            case_sensitive: false,
            whole_word: true,
            use_regex: false,
        }
    }

    #[test]
    fn folder_disk_offsets_match_normalized_editor_text() {
        let root = Temp::new();
        fs::create_dir(root.0.join("docs")).unwrap();
        fs::write(root.0.join("docs/a.md"), "\u{feff}leaflet\r\n😀 Leaf").unwrap();
        fs::write(root.0.join("other.txt"), "nothing").unwrap();
        let result = search_in_folder(&root.0, &[], &folder_query()).unwrap();
        assert_eq!((result.scanned_files, result.matched_files), (2, 1));
        assert_eq!(result.total_matches, 1);
        let hit = &result.matches[0];
        assert_eq!(hit.tab_id, None);
        assert_eq!(hit.rel_path, "docs/a.md");
        assert_eq!((hit.line, hit.col), (2, 3));
        assert_eq!((hit.utf16_start, hit.utf16_end), (11, 15));
        // JS charCodeAt vector for "leaflet\n😀 Leaf" (no BOM or CR).
        assert_eq!((hit.doc_hash, hit.doc_utf16_len), (883_200_475, 15));
        assert_eq!((hit.line_utf16_start, hit.line_utf16_end), (3, 7));
    }

    #[cfg(unix)]
    #[test]
    fn folder_search_distinguishes_literal_backslash_from_separator() {
        let temp = Temp::new();
        let root = temp.0.canonicalize().unwrap();
        fs::create_dir(root.join("docs")).unwrap();
        let files = [("docs/B.md", "nested leaf"), (r"docs\B.md", "literal leaf")];
        for (rel, text) in files {
            fs::write(root.join(rel), text).unwrap();
        }

        let result = search_in_folder(&root, &[], &folder_query()).unwrap();
        assert_eq!(result.matches.len(), 2);
        for (rel, text) in files {
            let hit = result.matches.iter().find(|m| m.rel_path == rel).unwrap();
            assert_eq!(Path::new(&hit.file_path), root.join(rel));
            assert_eq!(hit.line_text, text);
        }
    }

    #[test]
    fn folder_ranges_cover_multiline_long_and_zero_width_matches() {
        let root = Temp::new();
        let path = root.0.join("note.md");
        for (text, pattern, range, snippet, hash) in [
            ("😀a\r\nb".into(), "a\\nb", (2, 5), "😀a".into(), 521_496_819),
            (format!("😀{}", "a".repeat(241)), "a+", (2, 243), "a".repeat(240), 2_639_444_619),
            ("😀a\nb".into(), "\\z", (5, 5), "b".into(), 521_496_819),
        ] {
            fs::write(&path, text).unwrap();
            let query = SearchQuery {
                query: pattern.into(),
                whole_word: false,
                use_regex: true,
                ..folder_query()
            };
            let result = search_in_folder(&root.0, &[], &query).unwrap();
            assert_eq!(result.total_matches, 1);
            let hit = &result.matches[0];
            assert_eq!((hit.utf16_start, hit.utf16_end), range);
            assert_eq!(hit.line_text, snippet);
            assert_eq!((hit.doc_hash, hit.doc_utf16_len), (hash, range.1));
        }
    }

    #[test]
    fn folder_prefers_unsaved_tab_at_canonical_path() {
        let root = Temp::new();
        fs::create_dir(root.0.join("sub")).unwrap();
        let path = root.0.join("note.md");
        fs::write(&path, "original").unwrap();
        let tabs = [(42, root.0.join("sub/../note.md"), Some("new leaf".into()))];
        let result = search_in_folder(&root.0, &tabs, &folder_query()).unwrap();
        assert_eq!(result.matches[0].tab_id, Some(42));
        assert_eq!(result.matches[0].line_text, "new leaf");
        assert_eq!(fs::read_to_string(path).unwrap(), "original");
    }

    #[test]
    fn excluded_open_buffers_suppress_stale_disk_matches() {
        let root = Temp::new();
        let path = root.0.join("note.md");
        fs::write(&path, "leaf").unwrap();
        let mut ws = WorkspaceState::empty();
        let id = open_file_into_workspace(&mut ws, &path).unwrap();
        for content in ["binary\0".into(), "x".repeat(MAX_FOLDER_SEARCH_FILE_BYTES as usize + 1)] {
            ws.tabs[0].content = content.into();
            let tabs = folder_tab_snapshot(&root.0.canonicalize().unwrap(), &ws.tabs);
            assert!(matches!(tabs.as_slice(), [(tab_id, _, None)] if *tab_id == id));
            let result = search_in_folder(&root.0, &tabs, &folder_query()).unwrap();
            assert_eq!(result.scanned_files, 0);
            assert!(result.matches.is_empty());
        }
    }

    #[test]
    fn cancelled_search_skips_invalid_regex() {
        let query = SearchQuery {
            query: "(".into(),
            use_regex: true,
            ..folder_query()
        };
        let root = Temp::new();
        assert!(search_in_folder(&root.0, &[], &query).is_err());
        let result = search_in_folder_cancellable(&root.0, &[], &query, || true).unwrap();
        assert_eq!(result.scanned_files, 0);
    }

    #[test]
    fn folder_skips_excluded_binary_invalid_and_oversized_files() {
        let root = Temp::new();
        fs::create_dir(root.0.join(".git")).unwrap();
        fs::write(root.0.join(".git/note.md"), "leaf").unwrap();
        fs::write(root.0.join("binary.txt"), b"leaf\0").unwrap();
        fs::write(root.0.join("invalid.md"), b"leaf\xff").unwrap();
        let large = format!("leaf{}", " ".repeat(2 * 1024 * 1024 - 3));
        fs::write(root.0.join("large.md"), large).unwrap();
        fs::write(root.0.join("ok.txt"), "leaf").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.0.join("ok.txt"), root.0.join("link.md")).unwrap();
        let result = search_in_folder(&root.0, &[], &folder_query()).unwrap();
        assert_eq!(result.scanned_files, 1);
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].file_name, "ok.txt");
    }

    #[test]
    fn folder_only_truncates_after_one_thousand_across_files() {
        let root = Temp::new();
        fs::write(root.0.join("a.md"), "leaf ".repeat(600)).unwrap();
        for count in [400, 401] {
            fs::write(root.0.join("b.md"), "leaf ".repeat(count)).unwrap();
            let result = search_in_folder(&root.0, &[], &folder_query()).unwrap();
            assert_eq!(result.truncated, count == 401);
            assert_eq!(result.matches.len(), 1000);
            assert_eq!(result.matched_files, 2);
            assert_eq!(result.matches[999].line_text.len(), 240);
        }
    }

    fn opts(
        query: &str,
        case_sensitive: bool,
        whole_word: bool,
        use_regex: bool,
        scope: SearchScope,
    ) -> SearchOptions {
        SearchOptions {
            query: query.to_string(),
            case_sensitive,
            whole_word,
            use_regex,
            scope,
        }
    }

    #[test]
    fn empty_query_returns_empty_and_invalid_regex_returns_error() {
        let mut ws = WorkspaceState::new();
        let id = ws.tabs[0].id;
        ws.update_tab_content(id, "hello world".to_string()).unwrap();

        let empty = search_workspace(
            &ws,
            &opts("", false, false, false, SearchScope::CurrentTab),
        )
        .unwrap();
        assert!(empty.matches.is_empty());

        let invalid = search_workspace(
            &ws,
            &opts("[unclosed(", false, false, true, SearchScope::CurrentTab),
        );
        assert!(invalid.is_err());
        assert!(invalid.unwrap_err().contains("Invalid regular expression"));
    }

    #[test]
    fn case_sensitive_whole_word_and_regex_search() {
        let mut ws = WorkspaceState::new();
        let id = ws.tabs[0].id;
        ws.update_tab_content(id, "Leaf leaf leafmark\nitem-123 item-456".to_string())
            .unwrap();

        let insensitive = search_workspace(
            &ws,
            &opts("leaf", false, false, false, SearchScope::CurrentTab),
        )
        .unwrap();
        assert_eq!(insensitive.matches.len(), 3);

        let sensitive = search_workspace(
            &ws,
            &opts("leaf", true, false, false, SearchScope::CurrentTab),
        )
        .unwrap();
        assert_eq!(sensitive.matches.len(), 2);

        let whole_word = search_workspace(
            &ws,
            &opts("leaf", false, true, false, SearchScope::CurrentTab),
        )
        .unwrap();
        let whole_word = whole_word.matches;
        assert_eq!(whole_word.len(), 2);
        assert_eq!(whole_word[0].column, 1);
        assert_eq!(whole_word[1].column, 6);

        let regex_hits = search_workspace(
            &ws,
            &opts(r"item-\d+", true, false, true, SearchScope::CurrentTab),
        )
        .unwrap();
        let regex_hits = regex_hits.matches;
        assert_eq!(regex_hits.len(), 2);
        assert_eq!(regex_hits[0].line, 2);
        assert_eq!(regex_hits[0].column, 1);
        assert_eq!(regex_hits[1].column, 10);
    }

    #[test]
    fn utf8_traditional_chinese_offsets_and_columns_are_accurate() {
        let mut ws = WorkspaceState::new();
        let id = ws.tabs[0].id;
        let text = "第一行繁體中文\n前綴目標後綴\n結尾";
        ws.update_tab_content(id, text.to_string()).unwrap();

        let search_opts = opts("目標", true, false, false, SearchScope::CurrentTab);
        let hits = search_workspace(&ws, &search_opts).unwrap().matches;
        assert_eq!(hits.len(), 1);
        let m = &hits[0];
        assert_eq!(m.line, 2);
        assert_eq!(m.column, 3); // 前=1, 綴=2, 目=3
        assert_eq!(m.line_text, "前綴目標後綴");
        assert_eq!(&text[m.byte_start..m.byte_end], "目標");

        // Replace single match and verify UTF-8 integrity
        replace_one(
            &mut ws,
            id,
            m.tab_revision,
            m.byte_start,
            m.byte_end,
            &search_opts,
            "替換",
        )
        .unwrap();
        assert_eq!(ws.tab(id).unwrap().content, "第一行繁體中文\n前綴替換後綴\n結尾");

        // Mid-character byte offset must be rejected without panic
        let current_rev = ws.tab(id).unwrap().revision;
        let bad = replace_one(&mut ws, id, current_rev, 1, 2, &search_opts, "x");
        assert!(bad.is_err());
    }

    #[test]
    fn replace_all_across_open_tabs_marks_dirty_and_never_writes_disk() {
        let dir = std::env::temp_dir().join(format!(
            "leafmark-search-test-{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        let p1 = dir.join("a.md");
        let p2 = dir.join("b.md");
        let p3 = dir.join("c.md");
        fs::write(&p1, "alpha beta alpha").unwrap();
        fs::write(&p2, "beta gamma").unwrap();
        fs::write(&p3, "no match here").unwrap();

        let mut ws = WorkspaceState::new();
        let id1 = open_file_into_workspace(&mut ws, &p1).unwrap();
        let id2 = open_file_into_workspace(&mut ws, &p2).unwrap();
        let id3 = open_file_into_workspace(&mut ws, &p3).unwrap();

        // Scope CurrentTab only searches active tab (id3 -> 0 hits)
        let cur_hits = search_workspace(
            &ws,
            &opts("beta", true, false, false, SearchScope::CurrentTab),
        )
        .unwrap();
        assert!(cur_hits.matches.is_empty());

        // Scope AllOpenTabs finds across id1 and id2
        let all_hits = search_workspace(
            &ws,
            &opts("beta", true, false, false, SearchScope::AllOpenTabs),
        )
        .unwrap();
        assert_eq!(all_hits.matches.len(), 2);

        // Literal replacement with $1 must NOT expand capture syntax when use_regex is false
        let summary = replace_all(
            &mut ws,
            &opts("beta", true, false, false, SearchScope::AllOpenTabs),
            "BETA-$1",
        )
        .unwrap();

        assert_eq!(summary.affected_tabs, 2);
        assert_eq!(summary.total_replacements, 2);
        assert_eq!(summary.updated_tabs, vec![id1, id2]);

        assert_eq!(ws.tab(id1).unwrap().content, "alpha BETA-$1 alpha");
        assert_eq!(ws.tab(id2).unwrap().content, "BETA-$1 gamma");
        assert_eq!(ws.tab(id3).unwrap().content, "no match here");

        assert!(ws.tab(id1).unwrap().is_dirty());
        assert!(ws.tab(id2).unwrap().is_dirty());
        assert!(!ws.tab(id3).unwrap().is_dirty());

        // Disk files MUST remain untouched
        assert_eq!(fs::read_to_string(&p1).unwrap(), "alpha beta alpha");
        assert_eq!(fs::read_to_string(&p2).unwrap(), "beta gamma");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn regex_replace_all_expands_capture_groups() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("regex.md"),
            "foo_1 foo_2".to_string(),
            LineEnding::Lf,
        );

        let summary = replace_all(
            &mut ws,
            &opts(r"foo_(\d+)", true, false, true, SearchScope::CurrentTab),
            "bar[$1]",
        )
        .unwrap();

        assert_eq!(summary.affected_tabs, 1);
        assert_eq!(summary.total_replacements, 2);
        assert_eq!(ws.tab(id).unwrap().content, "bar[1] bar[2]");
        assert!(ws.tab(id).unwrap().is_dirty());
    }

    #[test]
    fn replace_one_expands_regex_captures_and_preserves_literal_dollar() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("single-regex.md"),
            "foo_1 foo_2".to_string(),
            LineEnding::Lf,
        );

        let regex_opts = opts(r"foo_(\d+)", true, false, true, SearchScope::CurrentTab);
        let hits = search_workspace(&ws, &regex_opts).unwrap().matches;
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].tab_revision, 0);

        // Single regex replace expands $1 -> bar[1]
        replace_one(
            &mut ws,
            id,
            hits[0].tab_revision,
            hits[0].byte_start,
            hits[0].byte_end,
            &regex_opts,
            "bar[$1]",
        )
        .unwrap();
        assert_eq!(ws.tab(id).unwrap().content, "bar[1] foo_2");
        assert_eq!(ws.tab(id).unwrap().revision, 1);
        assert!(ws.tab(id).unwrap().is_dirty());

        // Mismatched byte range under regex mode is rejected without modifying content
        let bad_range = replace_one(&mut ws, id, 1, 7, 11, &regex_opts, "bar[$1]");
        assert!(bad_range.is_err());
        assert_eq!(ws.tab(id).unwrap().content, "bar[1] foo_2");

        // Single literal replace preserves $1 verbatim
        let literal_opts = opts("foo_2", true, false, false, SearchScope::CurrentTab);
        let lit_hits = search_workspace(&ws, &literal_opts).unwrap().matches;
        assert_eq!(lit_hits.len(), 1);
        assert_eq!(lit_hits[0].tab_revision, 1);

        replace_one(
            &mut ws,
            id,
            lit_hits[0].tab_revision,
            lit_hits[0].byte_start,
            lit_hits[0].byte_end,
            &literal_opts,
            "lit[$1]",
        )
        .unwrap();
        assert_eq!(ws.tab(id).unwrap().content, "bar[1] lit[$1]");
        assert_eq!(ws.tab(id).unwrap().revision, 2);
        assert!(ws.tab(id).unwrap().is_dirty());
    }

    #[test]
    fn literal_replace_revalidates_selected_match() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document("note.md".into(), "Catapult Cat".into(), LineEnding::Lf);
        for (query, case, word) in [("dog", false, false), ("cat", true, false), ("Cat", true, true)] {
            let options = opts(query, case, word, false, SearchScope::CurrentTab);
            assert!(replace_one(&mut ws, id, 0, 0, 3, &options, "x").is_err());
            assert_eq!(ws.tab(id).unwrap().content, "Catapult Cat");
            assert_eq!(ws.tab(id).unwrap().revision, 0);
        }
        let options = opts("cat", false, true, false, SearchScope::CurrentTab);
        replace_one(&mut ws, id, 0, 9, 12, &options, "$1").unwrap();
        assert_eq!(ws.tab(id).unwrap().content, "Catapult $1");
    }

    #[test]
    fn replace_one_rejects_changed_active_tab() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document("a.md".into(), "alpha".into(), LineEnding::Lf);
        let mut options = opts("alpha", true, false, false, SearchScope::CurrentTab);
        let hit = &search_workspace(&ws, &options).unwrap().matches[0];
        ws.new_tab();
        let replace = |ws: &mut WorkspaceState, options: &SearchOptions| {
            replace_one(ws, id, hit.tab_revision, hit.byte_start, hit.byte_end, options, "beta")
        };
        assert_eq!(
            replace(&mut ws, &options).unwrap_err(),
            "STALE_SEARCH_SCOPE: Active tab changed"
        );
        assert_eq!(ws.tab(id).unwrap().content, "alpha");
        assert_eq!(ws.tab(id).unwrap().revision, 0);
        options.scope = SearchScope::AllOpenTabs;
        replace(&mut ws, &options).unwrap();
        assert_eq!(ws.tab(id).unwrap().content, "beta");
    }

    #[test]
    fn replace_one_rejects_stale_revision_without_mutating_content() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("race.md"),
            "alpha beta gamma".to_string(),
            LineEnding::Lf,
        );

        let search_opts = opts("beta", true, false, false, SearchScope::CurrentTab);
        let hits = search_workspace(&ws, &search_opts).unwrap().matches;
        assert_eq!(hits.len(), 1);
        let stale_match = &hits[0];
        assert_eq!(stale_match.tab_revision, 0);

        // Simulate concurrent edit before replace_one arrives
        ws.update_tab_content(id, "INSERTED alpha beta gamma".to_string())
            .unwrap();
        assert_eq!(ws.tab(id).unwrap().revision, 1);

        let err = replace_one(
            &mut ws,
            id,
            stale_match.tab_revision,
            stale_match.byte_start,
            stale_match.byte_end,
            &search_opts,
            "REPLACED",
        );
        assert!(err.is_err());
        assert!(err.unwrap_err().contains("Stale"));

        // Content and revision must remain completely untouched
        assert_eq!(ws.tab(id).unwrap().content, "INSERTED alpha beta gamma");
        assert_eq!(ws.tab(id).unwrap().revision, 1);
    }

    #[test]
    fn search_snapshot_shares_text_until_edit_and_preserves_old_revision() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document("note.md".into(), "original".into(), LineEnding::Lf);
        let tabs = snapshot_tabs(&ws, SearchScope::CurrentTab, false);
        assert_eq!(tabs[0].content.as_ptr(), ws.tab(id).unwrap().content.as_ptr());
        ws.update_tab_content(id, "edited".into()).unwrap();
        assert_eq!(tabs[0].content, "original");
        assert_eq!(tabs[0].revision, 0);
        let options = opts("edited", true, false, false, SearchScope::CurrentTab);
        replace_all(&mut ws, &options, "original").unwrap();
        assert!(!ws.tab(id).unwrap().is_dirty());
        assert_eq!(ws.tab(id).unwrap().revision, 2);
        replace_all(&mut ws, &opts("original", true, false, false, SearchScope::CurrentTab), "original").unwrap();
        assert_eq!(ws.tab(id).unwrap().revision, 2);
    }

    #[test]
    fn workspace_version_orders_replace_commit_after_intervening_tab_switch() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document("one.md".into(), "leaf".into(), LineEnding::Lf);
        ws.new_tab();
        let version = |ws: &WorkspaceState| {
            serde_json::to_value(ws.snapshot()).unwrap()["stateVersion"].as_u64().unwrap()
        };
        let before = version(&ws);
        let options = opts("leaf", true, false, false, SearchScope::AllOpenTabs);
        let plan = plan_replacements(&snapshot_tabs(&ws, options.scope, true), &options, "tree").unwrap();
        assert_eq!(version(&ws), before);
        ws.set_active_tab(id).unwrap();
        let switched = version(&ws);
        assert!(switched > before);
        commit_replacements(&mut ws, plan);
        assert!(version(&ws) > switched);
        assert!(ws.snapshot().active_tab.unwrap().dirty);
    }

    #[test]
    fn replace_plan_skips_changed_closed_and_newly_read_only_tabs() {
        let mut ws = WorkspaceState::empty();
        let ids = ["edited", "closed", "readonly", "stable"].map(|name| {
            ws.open_loaded_document(PathBuf::from(name), "葉1".into(), LineEnding::Lf)
        });
        let options = opts("葉(1)", true, false, true, SearchScope::AllOpenTabs);
        let tabs = snapshot_tabs(&ws, options.scope, true);
        let plan = plan_replacements(&tabs, &options, "第$1").unwrap();
        ws.update_tab_content(ids[0], "new".into()).unwrap();
        ws.tabs.retain(|tab| tab.id != ids[1]);
        ws.tab_mut(ids[2]).unwrap().read_only = true;
        let result = commit_replacements(&mut ws, plan);
        assert_eq!(result.skipped_tabs, ids[..3]);
        assert_eq!(result.updated_tabs, [ids[3]]);
        assert_eq!(result.total_replacements, 1);
        assert_eq!(ws.tab(ids[0]).unwrap().content, "new");
        assert_eq!(ws.tab(ids[2]).unwrap().content, "葉1");
        assert_eq!(ws.tab(ids[3]).unwrap().content, "第1");
        assert_eq!(search_snapshot(&tabs, &options).unwrap().total_matches, 4);
    }

    #[test]
    fn replace_all_across_multiple_tabs_updates_only_matching_tabs_and_revisions() {
        let mut ws = WorkspaceState::empty();
        let id1 = ws.open_loaded_document(
            PathBuf::from("one.md"),
            "leaf one leaf".to_string(),
            LineEnding::Lf,
        );
        let id2 = ws.open_loaded_document(
            PathBuf::from("two.md"),
            "leaf two".to_string(),
            LineEnding::Lf,
        );
        let id3 = ws.open_loaded_document(
            PathBuf::from("three.md"),
            "untouched".to_string(),
            LineEnding::Lf,
        );

        let summary = replace_all(
            &mut ws,
            &opts("leaf", true, false, false, SearchScope::AllOpenTabs),
            "mark",
        )
        .unwrap();

        assert_eq!(summary.affected_tabs, 2);
        assert_eq!(summary.total_replacements, 3);
        assert_eq!(ws.tab(id1).unwrap().content, "mark one mark");
        assert_eq!(ws.tab(id2).unwrap().content, "mark two");
        assert_eq!(ws.tab(id3).unwrap().content, "untouched");
        assert!(ws.tab(id1).unwrap().is_dirty());
        assert!(ws.tab(id2).unwrap().is_dirty());
        assert!(!ws.tab(id3).unwrap().is_dirty());
        assert_eq!(ws.tab(id1).unwrap().revision, 1);
        assert_eq!(ws.tab(id2).unwrap().revision, 1);
        assert_eq!(ws.tab(id3).unwrap().revision, 0);
    }

    #[test]
    fn workspace_search_reports_truncation() {
        let mut ws = WorkspaceState::new();
        let query = opts("x", true, false, false, SearchScope::AllOpenTabs);
        for count in [5_000, 5_050] {
            ws.update_tab_content(ws.tabs[0].id, "x".repeat(count)).unwrap();
            let result = search_workspace(&ws, &query).unwrap();
            assert_eq!(result.matches.len(), 5_000);
            assert_eq!(result.total_matches, count);
            assert_eq!(result.truncated, count > 5_000);
        }
    }

    #[test]
    fn search_caps_dense_single_lines_per_tab() {
        let mut ws = WorkspaceState::new();
        let first = ws.tabs[0].id;
        let query = opts("x", true, false, false, SearchScope::AllOpenTabs);
        // Check the cap before exercising a line that would otherwise allocate 10 GB.
        ws.update_tab_content(first, "x".repeat(5_001)).unwrap();
        assert_eq!(search_workspace(&ws, &query).unwrap().matches.len(), 5_000);

        ws.update_tab_content(first, "x".repeat(100_000)).unwrap();
        let second = ws.new_tab().id;
        ws.update_tab_content(second, "x".into()).unwrap();
        let result = search_workspace(&ws, &query).unwrap();
        assert_eq!(result.total_matches, 100_001);
        assert!(result.truncated);
        let hits = result.matches;
        assert_eq!(hits.len(), 5_001);
        assert_eq!(hits[5_000].tab_id, second);
        for (i, hit) in hits[..5_000].iter().enumerate() {
            assert_eq!(hit.column, i + 1);
            assert_eq!((hit.utf16_start, hit.utf16_end), (i, i + 1));
            assert!(hit.line_text.len() <= 240);
            assert_eq!(&hit.line_text[hit.line_utf16_start..hit.line_utf16_end], "x");
        }
    }

    #[test]
    fn long_unicode_snippets_align_with_multiline_matches() {
        let mut ws = WorkspaceState::new();
        let text = format!("{}目🚀\n😀目🚀\n", "😀".repeat(300));
        ws.update_tab_content(ws.tabs[0].id, text).unwrap();
        let query = opts("目🚀\n", true, false, false, SearchScope::CurrentTab);
        let hits = search_workspace(&ws, &query).unwrap().matches;
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].line, hits[0].column), (1, 301));
        assert_eq!((hits[0].utf16_start, hits[0].utf16_end), (600, 604));
        assert_eq!((hits[1].line, hits[1].column), (2, 2));
        assert_eq!((hits[1].utf16_start, hits[1].utf16_end), (606, 610));
        for hit in hits {
            assert!(hit.line_text.chars().count() <= 240);
            let units: Vec<_> = hit.line_text.encode_utf16().collect();
            let marked = &units[hit.line_utf16_start..hit.line_utf16_end];
            assert_eq!(String::from_utf16(marked).unwrap(), "目🚀");
        }
    }

    #[test]
    fn search_tab_reports_line_utf16_offsets_for_emoji_and_multiline() {
        let mut ws = WorkspaceState::new();
        let id = ws.new_tab().id;
        let text = "line1\n😀🚀 foo bar 😀\n";
        ws.update_tab_content(id, text.to_string()).unwrap();

        let matches = search_workspace(
            &ws,
            &opts("foo", true, false, false, SearchScope::CurrentTab),
        )
        .unwrap();
        let matches = matches.matches;
        assert_eq!(matches.len(), 1);
        let m = &matches[0];
        assert_eq!(m.line, 2);
        assert_eq!(m.line_text, "😀🚀 foo bar 😀");

        let line_u16: Vec<u16> = m.line_text.encode_utf16().collect();
        let hit = String::from_utf16(&line_u16[m.line_utf16_start..m.line_utf16_end]).unwrap();
        assert_eq!(hit, "foo");
    }
}
