use crate::core::syntax::{escape_html, highlight_code_html, is_allowed_tok_class};
use ammonia::Builder;
use pulldown_cmark::{html, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::collections::HashSet;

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
];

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

fn yaml_frontmatter_end_offset(markdown: &str) -> usize {
    let bytes = markdown.as_bytes();
    let Some(first_nl) = bytes.iter().position(|&b| b == b'\n') else {
        return 0;
    };
    let first_line = markdown[..first_nl].trim_end_matches('\r');
    if first_line != "---" {
        return 0;
    }

    let mut pos = first_nl + 1;
    while pos <= bytes.len() {
        let next_nl = bytes[pos..].iter().position(|&b| b == b'\n');
        let line_end = next_nl.map_or(bytes.len(), |rel| pos + rel);
        let line = markdown[pos..line_end].trim_end_matches('\r');
        let trimmed = line.trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            return next_nl.map_or(bytes.len(), |rel| pos + rel + 1);
        }
        let Some(rel) = next_nl else {
            break;
        };
        pos += rel + 1;
    }

    0
}

/// Extract document outline headings using `pulldown-cmark` as the single source of truth.
/// Supports ATX (`#`) and Setext (`===`/`---`) headings, ignores fenced/indented code blocks,
/// skips leading YAML frontmatter (`---\n...\n---`), and returns exact 1-based source line numbers.
pub fn extract_outline(markdown: &str) -> Vec<OutlineHeading> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);

    let line_starts = compute_line_starts(markdown);
    let fm_end = yaml_frontmatter_end_offset(markdown);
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

/// Render Markdown (with GFM tables, strikethrough, task lists, and syntax-highlighted
/// fenced code blocks) into strictly sanitized HTML.
/// Blocks `<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `on*` event handlers,
/// unsafe URL schemes, and non-checkbox `<input>` elements.
pub fn render_markdown_safe(markdown: &str) -> String {
    render_markdown_inner(markdown, false)
}

/// Render Markdown for live preview with 1-based `data-source-line` anchors injected
/// on block-level elements for bidirectional synchronized scrolling.
pub fn render_markdown_preview_safe(markdown: &str) -> String {
    render_markdown_inner(markdown, true)
}

fn render_markdown_inner(markdown: &str, with_source_lines: bool) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);

    let line_starts = if with_source_lines {
        Some(compute_line_starts(markdown))
    } else {
        None
    };

    let parser = Parser::new_ext(markdown, options).into_offset_iter();
    let mut events = Vec::new();
    let mut in_code_block: Option<CodeBlockState> = None;
    let mut code_buf = String::new();

    for (event, range) in parser {
        let line = line_starts
            .as_deref()
            .map(|starts| byte_offset_to_line(starts, range.start))
            .unwrap_or(1);

        match event {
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
                let pre_open = if with_source_lines {
                    format!(r#"<pre data-source-line="{}">"#, block.start_line)
                } else {
                    "<pre>".to_string()
                };
                let html_block = match block.lang {
                    Some(lang) => {
                        let lang_token = lang.split_whitespace().next().unwrap_or("");
                        let highlighted = highlight_code_html(lang_token, &code_buf);
                        if lang_token.is_empty() {
                            format!("{pre_open}<code>{highlighted}</code></pre>\n")
                        } else {
                            let safe_lang = escape_html(lang_token);
                            format!(
                                r#"{pre_open}<code class="language-{safe_lang}">{highlighted}</code></pre>"#
                            ) + "\n"
                        }
                    }
                    None => {
                        let escaped = escape_html(&code_buf);
                        format!("{pre_open}<code>{escaped}</code></pre>\n")
                    }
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
            Event::End(TagEnd::BlockQuote(_)) if with_source_lines => {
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
    }

    let mut raw_html = String::with_capacity(markdown.len() * 2);
    html::push_html(&mut raw_html, events.into_iter());

    sanitize_html_inner(&raw_html, with_source_lines)
}

pub fn sanitize_html(raw_html: &str) -> String {
    sanitize_html_inner(raw_html, false)
}

fn sanitize_html_inner(raw_html: &str, allow_source_lines: bool) -> String {
    let mut builder = Builder::default();
    builder
        .add_tags(&["input"])
        .add_tag_attributes("input", &["type", "checked", "disabled"])
        // Task-list checkboxes are read-only; force every `<input>` to a disabled checkbox
        // so raw HTML like `<input type="password">` or bare `<input>` cannot inject text fields.
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .add_tag_attributes("code", &["class"])
        .add_tag_attributes("span", &["class"]);

    if allow_source_lines {
        for tag in SOURCE_LINE_TAGS {
            builder.add_tag_attributes(tag, &["data-source-line"]);
        }
        builder.add_tag_attributes("div", &["class"]);
    }

    builder
        .attribute_filter(move |element, attribute, value| {
            if element == "input" && attribute == "type" {
                if value.eq_ignore_ascii_case("checkbox") {
                    Some(Cow::Borrowed("checkbox"))
                } else {
                    None
                }
            } else if element == "span" && attribute == "class" {
                // Strictly allow only single whitelisted `tok-*` classes from syntax.rs
                if is_allowed_tok_class(value) {
                    Some(Cow::Borrowed(value))
                } else {
                    None
                }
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
                if allow_source_lines && value == "md-table-wrap" {
                    Some(Cow::Borrowed("md-table-wrap"))
                } else {
                    None
                }
            } else {
                Some(Cow::Borrowed(value))
            }
        })
        .add_clean_content_tags(&["script", "style", "iframe", "object", "embed"])
        .url_schemes(HashSet::from(["http", "https", "mailto"]));

    builder.clean(raw_html).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
