use ammonia::Builder;
use pulldown_cmark::{html, Options, Parser};
use std::borrow::Cow;
use std::collections::HashSet;

/// Render Markdown (with GFM tables, strikethrough, and task lists) into strictly sanitized HTML.
/// Blocks `<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `on*` event handlers,
/// unsafe URL schemes, and non-checkbox `<input>` elements.
pub fn render_markdown_safe(markdown: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);

    let parser = Parser::new_ext(markdown, options);
    let mut raw_html = String::with_capacity(markdown.len() * 2);
    html::push_html(&mut raw_html, parser);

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
        .attribute_filter(|element, attribute, value| {
            if element == "input" && attribute == "type" {
                if value.eq_ignore_ascii_case("checkbox") {
                    Some(Cow::Borrowed("checkbox"))
                } else {
                    None
                }
            } else {
                Some(Cow::Borrowed(value))
            }
        })
        .add_tag_attributes("code", &["class"])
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
}
