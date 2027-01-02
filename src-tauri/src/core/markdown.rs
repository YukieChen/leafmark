use crate::core::syntax::{escape_html, highlight_code_html_with_prefix, is_allowed_tok_class};
use crate::core::wikilink::{preview::PreviewLinks, WikiTarget};
use ammonia::Builder;
use pulldown_cmark::{html, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

const SOURCE_LINE_TAGS: &[&str] = &[
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "p",
    "li",
    "blockquote",
    "pre",
    "hr",
    "div",
    "details",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    pub fn as_class_slug(self) -> &'static str {
        match self {
            AlertKind::Note => "note",
            AlertKind::Tip => "tip",
            AlertKind::Important => "important",
            AlertKind::Warning => "warning",
            AlertKind::Caution => "caution",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AlertKind::Note => "Note",
            AlertKind::Tip => "Tip",
            AlertKind::Important => "Important",
            AlertKind::Warning => "Warning",
            AlertKind::Caution => "Caution",
        }
    }

    pub fn border_hex(self) -> &'static str {
        match self {
            AlertKind::Note => "0969DA",
            AlertKind::Tip => "1A7F37",
            AlertKind::Important => "8250DF",
            AlertKind::Warning => "9A6700",
            AlertKind::Caution => "CF222E",
        }
    }

    pub fn bg_hex(self) -> &'static str {
        match self {
            AlertKind::Note => "F0F6FC",
            AlertKind::Tip => "F0FDF4",
            AlertKind::Important => "F5F3FF",
            AlertKind::Warning => "FFFBEB",
            AlertKind::Caution => "FEF2F2",
        }
    }
}

/// Parses a standalone GFM alert marker line (e.g. `[!NOTE]`, `[!tip]`, `[!WARNING]`).
pub fn parse_alert_marker(text: &str) -> Option<AlertKind> {
    let trimmed = text.trim_matches([' ', '\t', '\r']);
    if trimmed.eq_ignore_ascii_case("[!NOTE]") {
        Some(AlertKind::Note)
    } else if trimmed.eq_ignore_ascii_case("[!TIP]") {
        Some(AlertKind::Tip)
    } else if trimmed.eq_ignore_ascii_case("[!IMPORTANT]") {
        Some(AlertKind::Important)
    } else if trimmed.eq_ignore_ascii_case("[!WARNING]") {
        Some(AlertKind::Warning)
    } else if trimmed.eq_ignore_ascii_case("[!CAUTION]") {
        Some(AlertKind::Caution)
    } else {
        None
    }
}

/// Inspects the events immediately following `Event::Start(Tag::BlockQuote(_))`.
/// Because `pulldown-cmark` splits `[` and `]` into separate `Event::Text` tokens,
/// this collects consecutive `Event::Text` events inside the first paragraph until
/// `SoftBreak`, `HardBreak`, or `End(TagEnd::Paragraph)`.
/// Returns `Some((kind, skip_count, drop_empty_para))` where `skip_count` is the
/// number of events to skip AFTER the `Start(BlockQuote)` event (including `Start(Paragraph)`,
/// all marker `Text` events, and any trailing `SoftBreak`/`HardBreak` or `End(Paragraph)`).
pub fn match_alert_blockquote<'a>(
    mut events: impl Iterator<Item = &'a Event<'a>>,
) -> Option<(AlertKind, usize, bool)> {
    match events.next()? {
        Event::Start(Tag::Paragraph) => {}
        _ => return None,
    }
    let mut marker = String::new();
    let mut consumed = 1usize; // Start(Paragraph)
    loop {
        match events.next()? {
            Event::Text(text) => {
                marker.push_str(text);
                consumed += 1;
                if marker.len() > 32 {
                    return None;
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                let kind = parse_alert_marker(&marker)?;
                return Some((kind, consumed + 1, false));
            }
            Event::End(TagEnd::Paragraph) => {
                let kind = parse_alert_marker(&marker)?;
                return Some((kind, consumed + 1, true));
            }
            _ => return None,
        }
    }
}

fn is_allowed_alert_blockquote_class(value: &str) -> bool {
    matches!(
        value,
        "md-alert md-alert-note"
            | "md-alert md-alert-tip"
            | "md-alert md-alert-important"
            | "md-alert md-alert-warning"
            | "md-alert md-alert-caution"
    )
}

const FOOTNOTE_PREFIX: &str = "lm-fn-";

fn footnote_id(label: &str) -> String {
    use std::fmt::Write;
    let mut id = String::from(FOOTNOTE_PREFIX);
    for byte in label.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            id.push(char::from(byte));
        } else {
            // Escape '_' too so literal labels cannot collide with encoded bytes.
            write!(id, "_{byte:02x}").expect("writing to a String is infallible");
        }
    }
    id
}

fn is_source_line_tag(tag: &str) -> bool {
    SOURCE_LINE_TAGS.contains(&tag)
}

fn is_valid_source_line(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn heading_level_num(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn compute_line_starts(markdown: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in markdown.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn byte_offset_to_line(line_starts: &[usize], offset: usize) -> usize {
    line_starts.partition_point(|&s| s <= offset).max(1)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineHeading {
    pub level: u8,
    pub text: String,
    pub line: usize, // 1-based source line
}

fn is_yaml_kv_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
        return false;
    }
    let Some((key, rest)) = trimmed.split_once(':') else {
        return false;
    };
    if key.is_empty() || key != key.trim_end() {
        return false;
    }
    if !key
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
    {
        return false;
    }
    rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t')
}

/// Extracts a leading YAML frontmatter block if present at the very start of `markdown`.
/// Allows an optional UTF-8 BOM, requires opening `---` and closing `---` or `...` on
/// standalone lines, and requires at least one YAML `key: value` line so a leading
/// horizontal rule followed by a Setext H2 heading is not misclassified as frontmatter.
/// Returns `(raw_yaml_without_delimiters, body_start_byte_offset)`.
pub fn extract_yaml_frontmatter(markdown: &str) -> Option<(&str, usize)> {
    let bytes = markdown.as_bytes();
    let start = if markdown.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let rest = &bytes[start..];
    let first_nl = rest.iter().position(|&b| b == b'\n')?;
    let first_line = markdown[start..start + first_nl].trim_end_matches('\r');
    if first_line != "---" {
        return None;
    }

    let content_start = start + first_nl + 1;
    let mut pos = content_start;
    let mut has_kv = false;
    while pos <= bytes.len() {
        let next_nl = bytes[pos..].iter().position(|&b| b == b'\n');
        let line_end = next_nl.map_or(bytes.len(), |rel| pos + rel);
        let line = markdown[pos..line_end].trim_end_matches('\r');
        let trimmed = line.trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            if !has_kv {
                return None;
            }
            let body_start = next_nl.map_or(bytes.len(), |rel| pos + rel + 1);
            let raw_yaml = markdown[content_start..pos].trim_end_matches(['\r', '\n']);
            return Some((raw_yaml, body_start));
        }
        if is_yaml_kv_line(line) {
            has_kv = true;
        }
        let Some(rel) = next_nl else {
            break;
        };
        pos += rel + 1;
    }

    None
}

/// Extract document outline headings using `pulldown-cmark` as the single source of truth.
/// Supports ATX (`#`) and Setext (`===`/`---`) headings, ignores fenced/indented code blocks,
/// skips leading YAML frontmatter (`---\n...\n---`), and returns exact 1-based source line numbers.
pub fn extract_outline(markdown: &str) -> Vec<OutlineHeading> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);

    let line_starts = compute_line_starts(markdown);
    let fm_end = extract_yaml_frontmatter(markdown).map_or(0, |(_, end)| end);
    let body = &markdown[fm_end..];

    let mut headings = Vec::new();
    let mut current: Option<(u8, usize, String)> = None;

    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let line = byte_offset_to_line(&line_starts, fm_end + range.start);
                current = Some((heading_level_num(level), line, String::new()));
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, _, ref mut buf)) = current {
                    buf.push_str(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, _, ref mut buf)) = current {
                    buf.push(' ');
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, line, buf)) = current.take() {
                    let text = buf.trim().to_string();
                    if !text.is_empty() {
                        headings.push(OutlineHeading { level, text, line });
                    }
                }
            }
            _ => {}
        }
    }

    headings
}

struct CodeBlockState {
    lang: Option<String>,
    start_line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RenderMode {
    Standard,
    Preview,
    Export,
}

fn render_nonce() -> Option<String> {
    let mut bytes = [0u8; 16];
    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut bytes).ok()?;
    }
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
        }
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
        // SAFETY: This flag requires a null algorithm handle; bytes is writable for 16 bytes.
        let status = unsafe {
            BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), 16, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
        };
        if status < 0 {
            return None;
        }
    }
    Some(format!("{:032x}:", u128::from_be_bytes(bytes)))
}

/// Render Markdown (with GFM tables, strikethrough, task lists, and syntax-highlighted
/// fenced code blocks) into strictly sanitized HTML.
/// Blocks `<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `on*` event handlers,
/// unsafe URL schemes, and non-checkbox `<input>` elements.
pub fn render_markdown_safe(markdown: &str) -> String {
    render_markdown_inner(markdown, RenderMode::Standard)
}

pub(super) fn render_markdown_for_export(markdown: &str) -> String {
    render_markdown_inner(markdown, RenderMode::Export)
}

/// Render Markdown for live preview with 1-based `data-source-line` anchors injected
/// on block-level elements for bidirectional synchronized scrolling.
pub fn render_markdown_preview_safe(markdown: &str) -> String {
    render_markdown_inner(markdown, RenderMode::Preview)
}

pub(super) fn markdown_options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_MATH);
    options
}

pub(super) fn is_mermaid_fence(info: &str) -> bool {
    info.split_whitespace()
        .next()
        .is_some_and(|token| token.eq_ignore_ascii_case("mermaid"))
}

pub fn extract_mermaid_blocks(markdown: &str) -> Vec<String> {
    let body_start = extract_yaml_frontmatter(markdown).map_or(0, |(_, end)| end);
    let mut blocks = Vec::new();
    let mut source = None;
    for event in Parser::new_ext(&markdown[body_start..], markdown_options()) {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) if is_mermaid_fence(&info) => {
                source = Some(String::new());
            }
            Event::Text(text) => {
                if let Some(buf) = &mut source {
                    buf.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(buf) = source.take() {
                    blocks.push(buf);
                }
            }
            _ => {}
        }
    }
    blocks
}

fn render_markdown_inner(markdown: &str, mode: RenderMode) -> String {
    let with_source_lines = mode == RenderMode::Preview;

    let line_starts = if with_source_lines {
        Some(compute_line_starts(markdown))
    } else {
        None
    };

    let frontmatter = extract_yaml_frontmatter(markdown);
    let fm_end = frontmatter.map_or(0, |(_, end)| end);
    let body = &markdown[fm_end..];

    let raw_events: Vec<(Event<'_>, std::ops::Range<usize>)> =
        Parser::new_ext(body, markdown_options()).into_offset_iter().collect();
    let mut events = Vec::with_capacity(raw_events.len() + 8);
    let mut in_code_block: Option<CodeBlockState> = None;
    let mut code_buf = String::new();
    let nonce = render_nonce().unwrap_or_default();
    let mut wiki_links = PreviewLinks::new(&nonce);
    let mut footnotes = HashMap::new();
    let mut image_depth = 0;
    let mut i = 0usize;

    while i < raw_events.len() {
        if mode != RenderMode::Export {
            if let Some((link, consumed)) = wiki_links.consume(body, &raw_events[i..]) {
                events.push(link);
                i += consumed;
                continue;
            }
        }
        let (event, range) = raw_events[i].clone();
        let line = line_starts
            .as_deref()
            .map(|starts| byte_offset_to_line(starts, fm_end + range.start))
            .unwrap_or(1);

        if let Event::Start(Tag::BlockQuote(_)) = &event {
            if let Some((kind, skip_count, drop_empty_para)) =
                match_alert_blockquote(raw_events[i + 1..].iter().map(|(ev, _)| ev))
            {
                let slug = kind.as_class_slug();
                let label = kind.label();
                let open_tag = if with_source_lines {
                    format!(
                        r#"<blockquote class="{nonce}md-alert md-alert-{slug}" data-source-line="{line}">"#
                    )
                } else {
                    format!(r#"<blockquote class="{nonce}md-alert md-alert-{slug}">"#)
                };
                events.push(Event::Html(
                    format!("{open_tag}\n<p class=\"{nonce}md-alert-title\">{label}</p>\n").into(),
                ));
                i += 1 + skip_count;
                if !drop_empty_para {
                    if let Some(starts) = &line_starts {
                        let p_line = byte_offset_to_line(starts, fm_end + raw_events[i].1.start);
                        events.push(Event::Html(
                            format!(r#"<p data-source-line="{p_line}">"#).into(),
                        ));
                    } else {
                        events.push(Event::Start(Tag::Paragraph));
                    }
                }
                continue;
            }
        }

        match event {
            Event::Html(raw) => {
                // A single HTML block may span several parser events.
                let mut block = raw.into_string();
                while let Some((Event::Html(next), _)) = raw_events.get(i + 1) {
                    block.push_str(next);
                    i += 1;
                }
                if mode != RenderMode::Export {
                    wiki_links.observe_html(&body[range.start..raw_events[i].1.end]);
                }
                events.push(Event::Html(block.into()));
            }
            Event::InlineMath(text) => events.push(Event::InlineHtml(
                format!(r#"<span class="{nonce}md-math-inline">{}</span>"#, escape_html(&text)).into(),
            )),
            Event::DisplayMath(text) => events.push(Event::Html(
                format!(r#"<div class="{nonce}md-math-display">{}</div>"#, escape_html(&text)).into(),
            )),
            Event::FootnoteReference(label) => {
                let id = footnote_id(&label);
                let next = footnotes.len() + 1;
                let number = *footnotes.entry(id.clone()).or_insert(next);
                if image_depth == 0 {
                    events.push(Event::InlineHtml(format!(
                        r##"<sup class="{nonce}footnote-reference"><a href="#{id}">{number}</a></sup>"##
                    ).into()));
                } else {
                    events.push(Event::Text(format!("[{number}]").into()));
                }
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let id = footnote_id(&label);
                let next = footnotes.len() + 1;
                let number = *footnotes.entry(id.clone()).or_insert(next);
                events.push(Event::Html(format!(
                    "\n<div class=\"{nonce}footnote-definition\" id=\"{nonce}{id}\"><sup class=\"{nonce}footnote-definition-label\">{number}</sup>"
                ).into()));
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                events.push(Event::Html("</div>\n".into()));
            }
            Event::Start(Tag::Image { .. }) => {
                image_depth += 1;
                events.push(event);
            }
            Event::End(TagEnd::Image) => {
                image_depth -= 1;
                events.push(event);
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))) => {
                in_code_block = Some(CodeBlockState {
                    lang: Some(lang.into_string()),
                    start_line: line,
                });
                code_buf.clear();
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)) if with_source_lines => {
                in_code_block = Some(CodeBlockState {
                    lang: None,
                    start_line: line,
                });
                code_buf.clear();
            }
            Event::Text(text) if in_code_block.is_some() => {
                code_buf.push_str(&text);
            }
            Event::End(TagEnd::CodeBlock) if in_code_block.is_some() => {
                let block = in_code_block.take().expect("code block state present");
                let source = if with_source_lines {
                    format!(r#" data-source-line="{}""#, block.start_line)
                } else {
                    String::new()
                };
                let lang = block.lang.as_deref().and_then(|info| info.split_whitespace().next());
                let html_block = match lang {
                    Some(token) if is_mermaid_fence(token) => format!(
                        "<div class=\"{nonce}md-mermaid\"{source}><pre><code>{}</code></pre></div>\n",
                        escape_html(&code_buf)
                    ),
                    Some(token) => format!(
                        "<pre{source}><code class=\"{nonce}language-{}\">{}</code></pre>\n",
                        escape_html(token),
                        highlight_code_html_with_prefix(token, &code_buf, &nonce)
                    ),
                    None => format!("<pre{source}><code>{}</code></pre>\n", escape_html(&code_buf)),
                };
                events.push(Event::Html(html_block.into()));
            }
            Event::Start(Tag::Heading { level, .. }) if with_source_lines => {
                let n = heading_level_num(level);
                events.push(Event::Html(
                    format!(r#"<h{n} data-source-line="{line}">"#).into(),
                ));
            }
            Event::End(TagEnd::Heading(level)) if with_source_lines => {
                let n = heading_level_num(level);
                events.push(Event::Html(format!("</h{n}>\n").into()));
            }
            Event::Start(Tag::Paragraph) if with_source_lines => {
                events.push(Event::Html(
                    format!(r#"<p data-source-line="{line}">"#).into(),
                ));
            }
            Event::End(TagEnd::Paragraph) if with_source_lines => {
                events.push(Event::Html("</p>\n".into()));
            }
            Event::Start(Tag::Item) if with_source_lines => {
                events.push(Event::Html(
                    format!(r#"<li data-source-line="{line}">"#).into(),
                ));
            }
            Event::End(TagEnd::Item) if with_source_lines => {
                events.push(Event::Html("</li>\n".into()));
            }
            Event::Start(Tag::BlockQuote(_)) if with_source_lines => {
                events.push(Event::Html(
                    format!(r#"<blockquote data-source-line="{line}">"#).into(),
                ));
                events.push(Event::Html("\n".into()));
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                events.push(Event::Html("</blockquote>\n".into()));
            }
            Event::Rule if with_source_lines => {
                events.push(Event::Html(
                    format!(r#"<hr data-source-line="{line}" />"#).into(),
                ));
                events.push(Event::Html("\n".into()));
            }
            Event::Start(Tag::Table(_)) if with_source_lines => {
                events.push(Event::Html(
                    format!(r#"<div class="md-table-wrap" data-source-line="{line}">"#).into(),
                ));
                events.push(Event::Html("\n".into()));
                events.push(event);
            }
            Event::End(TagEnd::Table) if with_source_lines => {
                events.push(event);
                events.push(Event::Html("</div>\n".into()));
            }
            other => events.push(other),
        }

        i += 1;
    }

    let mut raw_html = String::with_capacity(markdown.len() * 2);
    if let Some((yaml, _)) = frontmatter {
        let escaped_yaml = escape_html(yaml);
        let attributes = match mode {
            RenderMode::Standard => "",
            RenderMode::Preview => r#" data-source-line="1""#,
            RenderMode::Export => " open",
        };
        raw_html.push_str(&format!(
            r#"<details class="{nonce}md-frontmatter"{attributes}><summary>Frontmatter</summary><pre class="{nonce}md-frontmatter-body">{escaped_yaml}</pre></details>"#
        ));
        raw_html.push('\n');
    }
    html::push_html(&mut raw_html, events.into_iter());

    sanitize_html_inner(&raw_html, mode, Some(nonce))
}

pub fn sanitize_html(raw_html: &str) -> String {
    sanitize_html_inner(raw_html, RenderMode::Standard, None)
}

fn sanitize_html_inner(raw_html: &str, mode: RenderMode, nonce: Option<String>) -> String {
    let allow_source_lines = mode == RenderMode::Preview;
    let mut builder = Builder::default();
    builder
        .add_tags(&["input", "details", "summary", "section"])
        .add_tag_attributes("input", &["type", "checked", "disabled"])
        // Task-list checkboxes are read-only; force every `<input>` to a disabled checkbox
        // so raw HTML like `<input type="password">` or bare `<input>` cannot inject text fields.
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .add_tag_attributes("code", &["class"])
        .add_tag_attributes("span", &["class"])
        .add_tag_attributes("sup", &["class"])
        .add_tag_attributes("div", &["class", "id"])
        .add_tag_attributes("section", &["class"])
        .add_tag_attributes("blockquote", &["class"])
        .add_tag_attributes("p", &["class"])
        .add_tag_attributes("details", &["class"])
        .add_tag_attributes("pre", &["class"]);

    if mode == RenderMode::Export {
        builder.add_tag_attributes("details", &["open"]);
    }
    if mode != RenderMode::Export && nonce.is_some() {
        builder.add_tag_attributes("a", &["class", "data-wikilink", "data-wl-nonce"]);
    }
    if allow_source_lines {
        for tag in SOURCE_LINE_TAGS {
            builder.add_tag_attributes(tag, &["data-source-line"]);
        }
    }

    builder
        .attribute_filter(move |element, attribute, value| {
            // Ammonia exposes one parsed attribute at a time. Authenticate each
            // reserved value instead of relying on sibling order or scanner state.
            let authenticated = || nonce.as_deref()
                .filter(|nonce| !nonce.is_empty())
                .and_then(|nonce| value.strip_prefix(nonce));
            if attribute == "data-wl-nonce" {
                return None;
            }
            let value = match attribute {
                "id" | "data-wikilink" => authenticated()?,
                "class" if element == "a" => authenticated()?,
                "class" if nonce.is_some() && !(element == "div" && value == "md-table-wrap") => {
                    authenticated()?
                }
                _ => value,
            };
            if element == "input" && attribute == "type" {
                if value.eq_ignore_ascii_case("checkbox") {
                    Some(Cow::Borrowed("checkbox"))
                } else {
                    None
                }
            } else if element == "span" && attribute == "class" {
                if value == "md-math-inline" || is_allowed_tok_class(value) {
                    Some(Cow::Borrowed(value))
                } else {
                    None
                }
            } else if element == "a" && attribute == "class" {
                (value == "wikilink").then_some(Cow::Borrowed(value))
            } else if element == "a" && attribute == "data-wikilink" {
                WikiTarget::parse(value)
                    .is_ok()
                    .then_some(Cow::Borrowed(value))
            } else if attribute == "data-source-line" {
                if allow_source_lines
                    && is_source_line_tag(element)
                    && is_valid_source_line(value)
                {
                    Some(Cow::Borrowed(value))
                } else {
                    None
                }
            } else if element == "div" && attribute == "class" {
                if matches!(value, "footnote-definition" | "md-math-display" | "md-mermaid")
                    || (allow_source_lines && value == "md-table-wrap")
                {
                    Some(Cow::Borrowed(value))
                } else {
                    None
                }
            } else if element == "section" && attribute == "class" {
                (value == "footnotes").then_some(Cow::Borrowed("footnotes"))
            } else if element == "sup" && attribute == "class" {
                matches!(value, "footnote-reference" | "footnote-definition-label")
                    .then_some(Cow::Borrowed(value))
            } else if attribute == "id" {
                let suffix = value.strip_prefix(FOOTNOTE_PREFIX)?;
                (element == "div"
                    && !suffix.is_empty()
                    && suffix.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
                    .then_some(Cow::Borrowed(value))
            } else if element == "blockquote" && attribute == "class" {
                is_allowed_alert_blockquote_class(value).then_some(Cow::Borrowed(value))
            } else if element == "p" && attribute == "class" {
                (value == "md-alert-title").then_some(Cow::Borrowed("md-alert-title"))
            } else if element == "details" && attribute == "class" {
                (value == "md-frontmatter").then_some(Cow::Borrowed("md-frontmatter"))
            } else if element == "pre" && attribute == "class" {
                (value == "md-frontmatter-body").then_some(Cow::Borrowed("md-frontmatter-body"))
            } else {
                Some(Cow::Borrowed(value))
            }
        })
        .add_clean_content_tags(&["script", "style", "iframe", "object", "embed"])
        .url_schemes(HashSet::from(["http", "https", "mailto"]));

    builder.clean(raw_html).to_string()
}

#[cfg(test)]
#[path = "wikilink/markdown_tests.rs"]
mod wikilink_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_is_escaped_text_in_inline_and_display_wrappers() {
        let html = render_markdown_safe(
            "See $x < y & z$.\n\n$$a^2 + b^2$$\n\n$<script>x</script>$\n\n$$<img onerror=bad>$$",
        );
        assert!(html.contains(r#"<span class="md-math-inline">x &lt; y &amp; z</span>"#));
        assert!(html.contains(r#"<div class="md-math-display">a^2 + b^2</div>"#));
        assert!(html.contains("&lt;script&gt;x&lt;/script&gt;"));
        assert!(html.contains("&lt;img onerror=bad&gt;"));
        assert!(!html.contains("<script") && !html.contains("<img"));
    }

    #[test]
    fn mermaid_extraction_preserves_quoted_then_top_level_order() {
        let md = concat!(
            "> ~~~mermaid\n> graph TD\n> A --> B\n> ~~~\n\n",
            "~~~MeRmAiD title\nsequenceDiagram\n~~~\n",
        );
        assert_eq!(extract_mermaid_blocks(md), ["graph TD\nA --> B\n", "sequenceDiagram\n"]);
    }

    #[test]
    fn mermaid_extraction_matches_export_in_containers_and_skips_examples() {
        let md = concat!(
            "---\ntitle: Example\n~~~mermaid\nyaml\n~~~\n---\n",
            "- item\n\n  ```mermaid\n  graph LR\n    X --> Y\n  ```\n\n",
            "````markdown\n```mermaid\nexample\n```\n````\n\n",
            "~~~mermaid-extra\nignored\n~~~\n\n",
            "Note[^1]\n\n[^1]: footnote\n\n    ~~~mermaid\n    graph TD\n    ~~~\n",
        );
        let blocks = extract_mermaid_blocks(md);
        assert_eq!(blocks, ["graph LR\n  X --> Y\n", "graph TD\n"]);
        let html = render_markdown_for_export(md);
        assert_eq!(blocks.len(), html.matches("class=\"md-mermaid\"").count());
    }

    #[test]
    fn mermaid_fence_keeps_escaped_fallback_and_preview_line() {
        let md = "\n```MeRmAiD extra\ngraph TD\nA-->B\n</code><script>bad</script>\n```";
        let html = render_markdown_for_export(md);
        assert!(html.contains("<div class=\"md-mermaid\"><pre><code>graph TD\nA--&gt;B\n"));
        assert!(html.contains("&lt;/code&gt;&lt;script&gt;bad&lt;/script&gt;\n</code></pre></div>"));
        assert!(!html.contains("<script"));
        assert!(render_markdown_preview_safe(md)
            .contains(r#"<div class="md-mermaid" data-source-line="2">"#));
        assert!(!render_markdown_safe("```mermaidish\nx\n```").contains("md-mermaid"));
    }

    #[test]
    fn renders_gfm_tables_strikethrough_tasklists_and_code() {
        let md = r#"# Leafmark

~~deprecated~~

- [x] Done task
- [ ] Todo task

| Name | Value |
| ---- | ----- |
| A    | 1     |

```rust
fn main() {}
```
"#;
        let html = render_markdown_safe(md);
        assert!(html.contains("<h1>Leafmark</h1>"));
        assert!(html.contains("<del>deprecated</del>"));
        assert!(html.contains("<table>"));
        assert!(html.contains("<th>Name</th>"));
        assert!(html.contains("<td>1</td>"));
        assert!(html.contains(r#"type="checkbox""#));
        assert!(html.contains("disabled"));
        assert!(html.contains("checked"));
        assert!(html.contains(r#"<code class="language-rust">"#));
    }

    #[test]
    fn sanitizes_xss_scripts_events_and_dangerous_urls() {
        let hostile = r#"
<script>alert('xss')</script>

<style>body { background: url("javascript:alert(2)"); }</style>

<img src="x" onerror="alert(1)">

<a href="https://example.com" onclick="steal()">ok</a>

[bad-js](javascript:alert(1))
[bad-vbs](vbscript:msgbox(1))
[bad-data](<data:text/html,xss>)

<a href="data:text/html,<script>alert(1)</script>">bad-data-html</a>

<iframe src="https://evil.example">evil</iframe>

<object data="evil.swf">obj</object>

<embed src="evil.swf">

<input type="password" value="secret" onfocus="alert(1)">
<input type="text" placeholder="phish">
<input>
"#;
        let html = render_markdown_safe(hostile);
        let lower = html.to_lowercase();

        assert!(!lower.contains("<script"));
        assert!(!lower.contains("<style"));
        assert!(!lower.contains("background:"));
        assert!(!lower.contains("alert("));
        assert!(!lower.contains("msgbox("));
        assert!(!lower.contains("steal("));
        assert!(!lower.contains("onerror"));
        assert!(!lower.contains("onclick"));
        assert!(!lower.contains("onfocus"));
        assert!(!lower.contains("javascript:"));
        assert!(!lower.contains("vbscript:"));
        assert!(!lower.contains("data:text/html"));
        assert!(!lower.contains("<iframe"));
        assert!(!lower.contains("evil"));
        assert!(!lower.contains("<object"));
        assert!(!lower.contains("<embed"));
        assert!(!lower.contains(r#"type="password""#));
        assert!(!lower.contains(r#"type="text""#));
        assert!(!lower.contains(r#"value="secret""#));
        assert!(!lower.contains("placeholder"));

        // Safe link still preserved
        assert!(html.contains(r#"href="https://example.com""#));
        assert!(html.contains(">ok</a>"));
        // Dangerous Markdown & raw HTML links become href-less anchors preserving only safe label text
        assert!(html.contains(">bad-js</a>"));
        assert!(html.contains(">bad-vbs</a>"));
        assert!(html.contains(">bad-data</a>"));
        assert!(html.contains(">bad-data-html</a>"));
    }

    #[test]
    fn input_tags_only_allow_disabled_checkbox() {
        let raw = r#"<input type="password" value="123"><input type="text"><input><input type="CHECKBOX" checked>"#;
        let clean = sanitize_html(raw);
        let lower = clean.to_lowercase();

        assert!(!lower.contains("password"));
        assert!(!lower.contains("text"));
        assert!(!lower.contains("value="));
        assert_eq!(lower.matches("<input").count(), 4);
        assert_eq!(lower.matches(r#"type="checkbox""#).count(), 4);
        assert_eq!(lower.matches("disabled").count(), 4);
    }

    #[test]
    fn span_class_filter_allows_only_tok_whitelist_and_highlights_fenced_code() {
        let md = "```rust\nfn main() {\n    // <script>alert(1)</script>\n    let x = \"hi\";\n}\n```";
        let html = render_markdown_safe(md);
        assert!(html.contains(r#"<code class="language-rust">"#));
        assert!(html.contains(r#"<span class="tok-keyword">fn</span>"#));
        assert!(html.contains(r#"<span class="tok-comment">// &lt;script&gt;alert(1)&lt;/script&gt;</span>"#));
        assert!(html.contains(r#"<span class="tok-string">"hi"</span>"#));
        assert!(!html.contains("<script>"));

        let raw = r#"<span class="tok-keyword">ok</span><span class="evil-class">no</span><span class="tok-keyword evil">no2</span><span class="tok-fake" onclick="alert(1)">no3</span>"#;
        let clean = sanitize_html(raw);
        assert!(clean.contains(r#"<span class="tok-keyword">ok</span>"#));
        assert!(!clean.contains("evil-class"));
        assert!(!clean.contains("tok-keyword evil"));
        assert!(!clean.contains("tok-fake"));
        assert!(!clean.contains("onclick"));
    }

    #[test]
    fn render_markdown_safe_omits_data_source_line() {
        let md = "# Title\n\nParagraph\n\n- item\n\n> quote\n\n---\n\n```rust\nfn a() {}\n```\n";
        let html = render_markdown_safe(md);
        assert!(!html.contains("data-source-line"));
        assert!(!html.contains("md-table-wrap"));
    }

    #[test]
    fn preview_injects_source_lines_for_block_elements_and_crlf() {
        let md = "# H1\r\n## H2\r\n### H3\r\n#### H4\r\n##### H5\r\n###### H6\r\n\r\nPara line\r\n\r\n- item 1\r\n- [x] task done\r\n\r\n1. ord 1\r\n\r\n> quote line\r\n\r\n| Left | Center | Right |\r\n| :--- | :----: | ----: |\r\n| a    | b      | c     |\r\n\r\n---\r\n\r\n```rust\r\nfn main() {}\r\n```\r\n\r\n    indented code\r\n";
        let html = render_markdown_preview_safe(md);

        assert!(html.contains(r#"<h1 data-source-line="1">H1</h1>"#), "html:\n{html}");
        assert!(html.contains(r#"<h2 data-source-line="2">H2</h2>"#));
        assert!(html.contains(r#"<h3 data-source-line="3">H3</h3>"#));
        assert!(html.contains(r#"<h4 data-source-line="4">H4</h4>"#));
        assert!(html.contains(r#"<h5 data-source-line="5">H5</h5>"#));
        assert!(html.contains(r#"<h6 data-source-line="6">H6</h6>"#));
        assert!(html.contains(r#"<p data-source-line="8">Para line</p>"#));
        assert!(html.contains(r#"<li data-source-line="10">item 1</li>"#));
        assert!(html.contains(r#"<li data-source-line="11">"#));
        assert!(html.contains(r#"type="checkbox""#));
        assert!(html.contains("checked"));
        assert!(html.contains(r#"<li data-source-line="13">ord 1</li>"#));
        assert!(html.contains(r#"<blockquote data-source-line="15">"#));
        assert!(html.contains(r#"<div class="md-table-wrap" data-source-line="17">"#));
        assert!(html.contains("<table>"));
        assert!(html.contains("<th>Left</th>"), "html:\n{html}");
        assert!(html.contains("<th>Center</th>"));
        assert!(html.contains("<th>Right</th>"));
        assert!(html.contains("<td>a</td>"));
        assert!(html.contains("<td>b</td>"));
        assert!(html.contains("<td>c</td>"));
        assert!(html.contains("</table>\n</div>") || html.contains("</table></div>"), "html:\n{html}");
        assert!(html.contains(r#"<hr data-source-line="21">"#) || html.contains(r#"<hr data-source-line="21"/>"#) || html.contains(r#"<hr data-source-line="21" />"#), "html:\n{html}");
        assert!(html.contains(r#"<pre data-source-line="23"><code class="language-rust">"#), "html:\n{html}");
        assert!(html.contains(r#"<pre data-source-line="27"><code>indented code"#), "html:\n{html}");
    }

    #[test]
    fn preview_sanitizes_malicious_source_line_and_div_class() {
        let hostile = r#"<p data-source-line="12">ok</p>
<p data-source-line="abc">bad-alpha</p>
<p data-source-line="12px">bad-unit</p>
<p data-source-line="-1">bad-neg</p>
<p data-source-line="">bad-empty</p>
<p data-source-line="1&quot; onclick=&quot;alert(1)">bad-inject</p>
<span data-source-line="5">inline-disallowed</span>
<div class="evil-wrap" data-source-line="9">bad-div-class</div>
<div class="md-table-wrap" data-source-line="10">ok-div-class</div>
<script>alert(1)</script>
<a href="javascript:alert(2)">js</a>
"#;
        let html = render_markdown_preview_safe(hostile);
        let lower = html.to_lowercase();

        assert!(html.contains(r#"<p data-source-line="12">ok</p>"#), "html:\n{html}");
        assert!(!html.contains(r#"data-source-line="abc""#));
        assert!(!html.contains(r#"data-source-line="12px""#));
        assert!(!html.contains(r#"data-source-line="-1""#));
        assert!(!html.contains(r#"data-source-line="""#));
        assert!(!lower.contains("onclick"));
        assert!(!html.contains(r#"<span data-source-line="5""#));
        assert!(!html.contains("evil-wrap"));
        assert!(html.contains(r#"<div class="md-table-wrap" data-source-line="10">ok-div-class</div>"#), "html:\n{html}");
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("javascript:"));
    }

    #[test]
    fn extract_outline_handles_atx_setext_code_blocks_and_yaml_frontmatter() {
        let md = concat!(
            "---\n",
            "title: Frontmatter\n",
            "# Not a heading\n",
            "---\n",
            "\n",
            "# Main **Title** with `code`\n",
            "\n",
            "Setext H1\n",
            "=========\n",
            "\n",
            "Setext H2\n",
            "---------\n",
            "\n",
            "```markdown\n",
            "# Fake Heading Inside Fence\n",
            "```\n",
            "\n",
            "### [Link Text](https://example.com) Section ###\n",
            "\n",
            "    # Indented code heading\n",
            "\n",
            "###### Deepest\n",
        );
        let outline = extract_outline(md);
        assert_eq!(
            outline,
            vec![
                OutlineHeading {
                    level: 1,
                    text: "Main Title with code".to_string(),
                    line: 6,
                },
                OutlineHeading {
                    level: 1,
                    text: "Setext H1".to_string(),
                    line: 8,
                },
                OutlineHeading {
                    level: 2,
                    text: "Setext H2".to_string(),
                    line: 11,
                },
                OutlineHeading {
                    level: 3,
                    text: "Link Text Section".to_string(),
                    line: 18,
                },
                OutlineHeading {
                    level: 6,
                    text: "Deepest".to_string(),
                    line: 22,
                },
            ]
        );
    }

    #[test]
    fn renders_footnotes_and_preserves_safe_attributes_while_blocking_xss() {
        let md = concat!(
            "Here is a note[^1], html[^xss], and link[^js].\n\n",
            "[^1]: Footnote body with [link](https://example.com).\n",
            "[^xss]: <script>alert(1)</script><img src=x onerror=alert(2)>\n",
            "[^js]: [bad](javascript:alert(3))\n",
        );

        let html = render_markdown_safe(md);
        let preview = render_markdown_preview_safe(md);

        for out in [&html, &preview] {
            let lower = out.to_lowercase();
            assert!(out.contains(r#"<sup class="footnote-reference"><a href=""#), "out:\n{out}");
            assert!(out.contains(r##"href="#lm-fn-1""##), "out:\n{out}");
            assert!(out.contains(r#">1</a></sup>"#), "out:\n{out}");
            assert!(out.contains(r#"class="footnote-definition""#), "out:\n{out}");
            assert!(out.contains(r#"id="lm-fn-1""#), "out:\n{out}");
            assert!(out.contains(r#"class="footnote-definition-label""#), "out:\n{out}");
            assert!(out.contains(r#"href="https://example.com""#), "out:\n{out}");
            assert!(!lower.contains("<script"), "out:\n{out}");
            assert!(!lower.contains("onerror"), "out:\n{out}");
            assert!(!lower.contains("javascript:"), "out:\n{out}");
            assert!(out.contains(">bad</a>"), "out:\n{out}");
        }
    }

    #[test]
    fn raw_container_keeps_markdown_across_blank_lines_without_accepting_ids() {
        let md = "<div>\n\n**正文**\n\n</div>\n\n<div id=\"lm-fn-1\">spoofed</div>";
        for html in [
            render_markdown_safe(md),
            render_markdown_preview_safe(md),
            render_markdown_for_export(md),
        ] {
            let (body, rest) = html
                .strip_prefix("<div>")
                .unwrap()
                .split_once("</div>")
                .unwrap();
            assert!(body.contains("<strong>正文</strong>"), "{html}");
            assert_eq!(rest.trim(), "<div>spoofed</div>");
        }
    }

    #[test]
    fn raw_ids_are_removed_without_rewriting_quoted_values_or_text() {
        let md = concat!(
            "<div title=\"a > id=literal\"\n",
            " Id = lm-fn-1 id='lm-fn-2'>id=literal</div>\n",
            "<!-- <div title=\" --> <div id=lm-fn-3>spoofed</div>\n",
            "<div < id=lm-fn-4>malformed</div>",
        );
        let html = render_markdown_safe(md);
        assert!(html.contains(" id=literal\">id=literal</div>"), "{html}");
        assert!(html.contains("<div>spoofed</div>"), "{html}");
        assert!(!html.contains("lm-fn-"), "{html}");
    }

    #[test]
    fn raw_ids_inside_quoted_titles_are_literal_text() {
        let plain = r#"<div title="<span id=literal>">正文</div>"#;
        let with_id = r#"<div id="lm-fn-1" title="<span id=literal>">正文</div>"#;
        let single = "<div title='<span id=literal>' id='lm-fn-1'>正文</div>";
        let expected = render_markdown_safe(plain);
        assert!(expected.contains("id=literal"), "{expected}");
        for input in [with_id, single] {
            assert_eq!(render_markdown_safe(input), expected);
        }
    }

    #[test]
    fn raw_html_cannot_shadow_a_generated_footnote() {
        let md = "<div id=\"lm-fn-1\">spoofed</div>\n\nBody[^1]\n\n[^1]: Real footnote";
        for html in [
            render_markdown_safe(md),
            render_markdown_preview_safe(md),
            render_markdown_for_export(md),
        ] {
            assert_eq!(html.matches(r#"id="lm-fn-1""#).count(), 1, "{html}");
            assert!(html.contains("<div>spoofed</div>"), "{html}");
            let (_, definition) = html
                .split_once(r#"<div class="footnote-definition" id="lm-fn-1">"#)
                .expect("the real definition owns the target");
            let (body, _) = definition.split_once("</div>").unwrap();
            assert!(body.contains("Real footnote"), "{html}");
        }
    }

    #[test]
    fn inline_html_cannot_impersonate_footnote_markup() {
        let md = r#"Text <sup class="footnote-reference">fake</sup> and <div ID='lm-fn-1' class='footnote-definition'>spoofed</div>"#;
        let html = render_markdown_preview_safe(md);
        assert!(html.contains("<sup>fake</sup>"), "{html}");
        assert!(html.contains("<div>spoofed</div>"), "{html}");
    }

    #[test]
    fn strips_application_ids_and_keeps_distinct_footnote_targets() {
        let md = concat!(
            "<div id=\"print-style-sheet\">evil</div>\n\n",
            "<section id=\"preview\"><a id=\"editor\">text</a></section>\n\n",
            "See[^a&b] and [^a-b].\n\n[^a&b]: One\n[^a-b]: Two\n",
        );
        for html in [render_markdown_safe(md), render_markdown_preview_safe(md)] {
            assert!(html.contains("<div>evil</div>"), "{html}");
            assert_eq!(html.matches(" id=\"").count(), 2, "{html}");
            let targets: Vec<_> = html
                .split("href=\"#")
                .skip(1)
                .map(|s| s.split_once('"').unwrap().0)
                .collect();
            assert_eq!(targets.len(), 2);
            assert_ne!(targets[0], targets[1]);
            for id in targets {
                assert!(id.starts_with("lm-fn-"));
                assert!(html.contains(&format!("id=\"{id}\"")));
            }
        }
    }

    #[test]
    fn preview_alert_body_starts_after_marker_for_lf_and_crlf() {
        for newline in ["\n", "\r\n"] {
            let md = "---\ntitle: Test\n---\n> [!TIP]\n> **Body**\n\n> [!NOTE]  \n> More"
                .replace('\n', newline);
            let html = render_markdown_preview_safe(&md);
            assert!(html.contains(r#"md-alert-tip" data-source-line="4""#), "{html}");
            assert!(html.contains(r#"<p data-source-line="5"><strong>Body"#), "{html}");
            assert!(html.contains(r#"<p data-source-line="8">More"#), "{html}");
        }
    }

    #[test]
    fn extract_yaml_frontmatter_rejects_setext_hr_and_handles_bom_and_dots() {
        let basic = "---\ntitle: Leafmark\nauthor: Coder\n---\n\n# Heading\n";
        let (yaml, end) = extract_yaml_frontmatter(basic).expect("basic frontmatter");
        assert!(yaml.contains("title: Leafmark"));
        assert!(yaml.contains("author: Coder"));
        assert_eq!(&basic[end..], "\n# Heading\n");

        let crlf_dots = "\u{feff}---\r\ntitle: CRLF\r\ntags:\r\n  - rust\r\n...\r\n# H1\r\n";
        let (yaml_dots, end_dots) = extract_yaml_frontmatter(crlf_dots).expect("bom+crlf+dots");
        assert!(yaml_dots.contains("title: CRLF"));
        assert_eq!(&crlf_dots[end_dots..], "# H1\r\n");

        // Horizontal rule + Setext H2 MUST NOT be misclassified as frontmatter
        let hr_setext = "---\nSetext Heading\n---\n\nBody\n";
        assert!(extract_yaml_frontmatter(hr_setext).is_none());
        let outline = extract_outline(hr_setext);
        assert_eq!(outline.len(), 1);
        assert_eq!(outline[0].level, 2);
        assert_eq!(outline[0].text, "Setext Heading");

        // Empty or comment-only block MUST NOT be misclassified
        assert!(extract_yaml_frontmatter("---\n\n---\n").is_none());
        assert!(extract_yaml_frontmatter("---\n# just a comment\n---\n").is_none());
        assert!(extract_yaml_frontmatter("---\nhttps://example.com\n---\n").is_none());
    }

    #[test]
    fn renders_frontmatter_details_escapes_xss_and_keeps_source_lines_aligned() {
        let md = concat!(
            "---\n",
            "title: <script>alert(1)</script>\n",
            "note: \"a\" onclick=\"evil()\"\n",
            "---\n",
            "\n",
            "# Real Heading\n",
            "\n",
            "Body paragraph\n",
        );

        let html = render_markdown_safe(md);
        assert!(html.contains(r#"<details class="md-frontmatter"><summary>Frontmatter</summary><pre class="md-frontmatter-body">"#), "html:\n{html}");
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "html:\n{html}");
        assert!(!html.to_lowercase().contains("<script"), "html:\n{html}");
        assert!(!html.contains("data-source-line"), "html:\n{html}");

        let preview = render_markdown_preview_safe(md);
        assert!(preview.contains(r#"<details class="md-frontmatter" data-source-line="1"><summary>Frontmatter</summary><pre class="md-frontmatter-body">"#), "preview:\n{preview}");
        assert!(preview.contains(r#"<h1 data-source-line="6">Real Heading</h1>"#), "preview:\n{preview}");
        assert!(preview.contains(r#"<p data-source-line="8">Body paragraph</p>"#), "preview:\n{preview}");
    }

    #[test]
    fn renders_all_five_gfm_alerts_case_insensitively_and_preserves_content() {
        let md = concat!(
            "> [!NOTE]\n",
            "> Useful info.\n\n",
            "> [!tip]\n",
            "> Helpful tip.\n\n",
            "> [!Important]\n",
            "> Critical detail.\n\n",
            "> [!WARNING]\n",
            "> Careful here.\n\n",
            "> [!caution]\n",
            "> Danger zone.\n",
            "> \n",
            "> - item 1\n",
            "> - item 2\n\n",
            "> Regular quote with [link](https://example.com)\n",
        );

        let html = render_markdown_safe(md);
        let preview = render_markdown_preview_safe(md);

        for (kind, label, snippet) in [
            ("note", "Note", "Useful info."),
            ("tip", "Tip", "Helpful tip."),
            ("important", "Important", "Critical detail."),
            ("warning", "Warning", "Careful here."),
            ("caution", "Caution", "Danger zone."),
        ] {
            let open = format!(r#"<blockquote class="md-alert md-alert-{kind}""#);
            let title = format!(r#"<p class="md-alert-title">{label}</p>"#);
            assert!(html.contains(&open), "missing {open} in:\n{html}");
            assert!(html.contains(&title), "missing {title} in:\n{html}");
            assert!(html.contains(snippet), "missing {snippet} in:\n{html}");
            assert!(preview.contains(&open), "missing {open} in preview:\n{preview}");
            assert!(preview.contains(&title), "missing {title} in preview:\n{preview}");
        }

        assert!(html.contains("<li>item 1</li>"), "html:\n{html}");
        assert!(html.contains("Regular quote"), "html:\n{html}");
        assert!(!html.contains("[!NOTE]"), "html:\n{html}");
        assert!(!html.contains("[!tip]"), "html:\n{html}");
        assert!(!html.contains("[!Important]"), "html:\n{html}");
        assert!(!html.contains("[!WARNING]"), "html:\n{html}");
        assert!(!html.contains("[!caution]"), "html:\n{html}");
    }
}
