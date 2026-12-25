use crate::core::syntax::{escape_html, highlight_code_html, is_allowed_tok_class};
use ammonia::Builder;
use pulldown_cmark::{html, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;
use std::collections::HashSet;

/// Render Markdown (with GFM tables, strikethrough, task lists, and syntax-highlighted
/// fenced code blocks) into strictly sanitized HTML.
/// Blocks `<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `on*` event handlers,
/// unsafe URL schemes, and non-checkbox `<input>` elements.
pub fn render_markdown_safe(markdown: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);

    let parser = Parser::new_ext(markdown, options);
    let mut events = Vec::new();
    let mut in_fenced_lang: Option<String> = None;
    let mut code_buf = String::new();

    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))) => {
                in_fenced_lang = Some(lang.into_string());
                code_buf.clear();
            }
            Event::Text(text) if in_fenced_lang.is_some() => {
                code_buf.push_str(&text);
            }
            Event::End(TagEnd::CodeBlock) if in_fenced_lang.is_some() => {
                let lang = in_fenced_lang.take().unwrap_or_default();
                let lang_token = lang.split_whitespace().next().unwrap_or("");
                let highlighted = highlight_code_html(lang_token, &code_buf);
                let html_block = if lang_token.is_empty() {
                    format!("<pre><code>{highlighted}</code></pre>\n")
                } else {
                    let safe_lang = escape_html(lang_token);
                    format!(
                        r#"<pre><code class="language-{safe_lang}">{highlighted}</code></pre>"#
                    ) + "\n"
                };
                events.push(Event::Html(html_block.into()));
            }
            other => events.push(other),
        }
    }

    let mut raw_html = String::with_capacity(markdown.len() * 2);
    html::push_html(&mut raw_html, events.into_iter());

    sanitize_html(&raw_html)
}

pub fn sanitize_html(raw_html: &str) -> String {
    let mut builder = Builder::default();
    builder
        .add_tags(&["input"])
        .add_tag_attributes("input", &["type", "checked", "disabled"])
        // Task-list checkboxes are read-only; force every `<input>` to a disabled checkbox
        // so raw HTML like `<input type="password">` or bare `<input>` cannot inject text fields.
        .set_tag_attribute_value("input", "type", "checkbox")
        .set_tag_attribute_value("input", "disabled", "")
        .add_tag_attributes("code", &["class"])
        .add_tag_attributes("span", &["class"])
        .attribute_filter(|element, attribute, value| {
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
}
