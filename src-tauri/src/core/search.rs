use crate::core::model::{DocumentTab, WorkspaceState, READ_ONLY_ERROR_MSG};
use regex::{NoExpand, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceAllSummary {
    pub affected_tabs: usize,
    pub total_replacements: usize,
    pub updated_tabs: Vec<u64>,
}

fn build_regex(options: &SearchOptions) -> Result<Option<Regex>, String> {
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

fn search_tab(tab: &DocumentTab, re: &Regex) -> Vec<SearchMatch> {
    let content = &tab.content;
    let mut matches = Vec::new();
    let mut cursor_byte = 0usize;
    let mut cursor = SearchCursor {
        line: 1,
        column: 1,
        utf16: 0,
    };

    for m in re.find_iter(content).take(MAX_MATCHES_PER_TAB) {
        let byte_start = m.start();
        let byte_end = m.end();
        cursor.advance(&content[cursor_byte..byte_start]);
        let (line, column, utf16_start) = (cursor.line, cursor.column, cursor.utf16);
        cursor.advance(m.as_str());
        cursor_byte = byte_end;
        let (line_text, line_utf16_start, line_utf16_end) =
            match_snippet(content, byte_start, byte_end);

        matches.push(SearchMatch {
            tab_id: tab.id,
            tab_revision: tab.revision,
            tab_title: tab.title.clone(),
            line,
            column,
            byte_start,
            byte_end,
            utf16_start,
            utf16_end: cursor.utf16,
            line_utf16_start,
            line_utf16_end,
            line_text,
        });
    }

    matches
}

/// Search either the active tab or all open tabs in the workspace.
pub fn search_workspace(
    ws: &WorkspaceState,
    options: &SearchOptions,
) -> Result<Vec<SearchMatch>, String> {
    let Some(re) = build_regex(options)? else {
        return Ok(Vec::new());
    };

    let mut results = Vec::new();
    match options.scope {
        SearchScope::CurrentTab => {
            if let Some(tab) = ws.active_tab() {
                results.extend(search_tab(tab, &re));
            }
        }
        SearchScope::AllOpenTabs => {
            for tab in &ws.tabs {
                results.extend(search_tab(tab, &re));
            }
        }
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
    let tab = ws
        .tab_mut(tab_id)
        .ok_or_else(|| format!("Tab {tab_id} not found"))?;

    if tab.read_only {
        return Err(READ_ONLY_ERROR_MSG.to_string());
    }

    if tab.revision != expected_revision {
        return Err(format!(
            "Stale search match for tab {tab_id}: expected revision {expected_revision}, current revision {}",
            tab.revision
        ));
    }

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

    let normalized_replacement = replacement.replace("\r\n", "\n").replace('\r', "\n");

    let final_replacement = if options.use_regex {
        let re = build_regex(options)?
            .ok_or_else(|| "Search query cannot be empty for regex replacement".to_string())?;
        let caps = re.captures_at(&tab.content, byte_start).ok_or_else(|| {
            format!("Regex match not found at byte range {byte_start}..{byte_end}")
        })?;
        let matched = caps.get(0).ok_or_else(|| {
            format!("Regex match not found at byte range {byte_start}..{byte_end}")
        })?;
        if matched.start() != byte_start || matched.end() != byte_end {
            return Err(format!(
                "Regex match at byte offset {byte_start} resolved to {}..{}, expected {byte_start}..{byte_end}",
                matched.start(),
                matched.end()
            ));
        }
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

    tab.commit_normalized_content(new_content);
    Ok(())
}

/// Replace all matches in the current tab or across all open tabs.
/// Modifies tabs strictly in memory (never writes to disk) and updates dirty state automatically.
pub fn replace_all(
    ws: &mut WorkspaceState,
    options: &SearchOptions,
    replacement: &str,
) -> Result<ReplaceAllSummary, String> {
    let Some(re) = build_regex(options)? else {
        return Ok(ReplaceAllSummary {
            affected_tabs: 0,
            total_replacements: 0,
            updated_tabs: Vec::new(),
        });
    };

    let normalized_replacement = replacement.replace("\r\n", "\n").replace('\r', "\n");
    let target_ids: Vec<u64> = match options.scope {
        SearchScope::CurrentTab => ws.active_tab_id.into_iter().collect(),
        SearchScope::AllOpenTabs => ws.tabs.iter().map(|t| t.id).collect(),
    };

    let mut affected_tabs = 0usize;
    let mut total_replacements = 0usize;
    let mut updated_tabs = Vec::new();

    for tab_id in target_ids {
        let Some(tab) = ws.tab_mut(tab_id) else {
            continue;
        };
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

        tab.set_content(new_content);
        affected_tabs += 1;
        total_replacements += count;
        updated_tabs.push(tab_id);
    }

    Ok(ReplaceAllSummary {
        affected_tabs,
        total_replacements,
        updated_tabs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::LineEnding;
    use crate::core::storage::open_file_into_workspace;
    use std::fs;
    use std::path::PathBuf;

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
        assert!(empty.is_empty());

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
        assert_eq!(insensitive.len(), 3);

        let sensitive = search_workspace(
            &ws,
            &opts("leaf", true, false, false, SearchScope::CurrentTab),
        )
        .unwrap();
        assert_eq!(sensitive.len(), 2);

        let whole_word = search_workspace(
            &ws,
            &opts("leaf", false, true, false, SearchScope::CurrentTab),
        )
        .unwrap();
        assert_eq!(whole_word.len(), 2);
        assert_eq!(whole_word[0].column, 1);
        assert_eq!(whole_word[1].column, 6);

        let regex_hits = search_workspace(
            &ws,
            &opts(r"item-\d+", true, false, true, SearchScope::CurrentTab),
        )
        .unwrap();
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
        let hits = search_workspace(&ws, &search_opts).unwrap();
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
        assert!(cur_hits.is_empty());

        // Scope AllOpenTabs finds across id1 and id2
        let all_hits = search_workspace(
            &ws,
            &opts("beta", true, false, false, SearchScope::AllOpenTabs),
        )
        .unwrap();
        assert_eq!(all_hits.len(), 2);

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
        let hits = search_workspace(&ws, &regex_opts).unwrap();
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
        let lit_hits = search_workspace(&ws, &literal_opts).unwrap();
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
    fn replace_one_rejects_stale_revision_without_mutating_content() {
        let mut ws = WorkspaceState::empty();
        let id = ws.open_loaded_document(
            PathBuf::from("race.md"),
            "alpha beta gamma".to_string(),
            LineEnding::Lf,
        );

        let search_opts = opts("beta", true, false, false, SearchScope::CurrentTab);
        let hits = search_workspace(&ws, &search_opts).unwrap();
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
    fn search_caps_dense_single_lines_per_tab() {
        let mut ws = WorkspaceState::new();
        let first = ws.tabs[0].id;
        let query = opts("x", true, false, false, SearchScope::AllOpenTabs);
        // Check the cap before exercising a line that would otherwise allocate 10 GB.
        ws.update_tab_content(first, "x".repeat(5_001)).unwrap();
        assert_eq!(search_workspace(&ws, &query).unwrap().len(), 5_000);

        ws.update_tab_content(first, "x".repeat(100_000)).unwrap();
        let second = ws.new_tab().id;
        ws.update_tab_content(second, "x".into()).unwrap();
        let hits = search_workspace(&ws, &query).unwrap();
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
        let hits = search_workspace(&ws, &query).unwrap();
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
        assert_eq!(matches.len(), 1);
        let m = &matches[0];
        assert_eq!(m.line, 2);
        assert_eq!(m.line_text, "😀🚀 foo bar 😀");

        let line_u16: Vec<u16> = m.line_text.encode_utf16().collect();
        let hit = String::from_utf16(&line_u16[m.line_utf16_start..m.line_utf16_end]).unwrap();
        assert_eq!(hit, "foo");
    }
}
