//! HTML preview is never inserted into the application's DOM.
mod scan;

use super::markdown::OutlineHeading;
use serde::Serialize;
use std::borrow::Cow;

#[derive(Serialize)]
pub struct HeadingItem {
    #[serde(flatten)]
    heading: OutlineHeading,
    id: String,
    outline_id: String,
}

#[derive(Serialize)]
pub struct HtmlPreview {
    pub html: String,
    pub outline: Vec<HeadingItem>,
}

const HEAD: &str = r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src 'self' http: https: data: leafmark-asset: https://leafmark-asset.localhost http://leafmark-asset.localhost; style-src 'unsafe-inline'; font-src 'self' data:;"><style>"#;

fn clean_body(body: &str) -> String {
    ammonia::Builder::default()
        .add_tags(scan::BLOCKS)
        .add_clean_content_tags(&["iframe", "object", "applet", "embed"])
        .add_generic_attributes(&["id", "class", "data-source-line", "style"])
        .add_tag_attributes("details", &["open"])
        .url_schemes(["http", "https"].into_iter().collect())
        .attribute_filter(|tag, attr, value| match attr {
            "style" => Some(Cow::Owned(scan::css(value))),
            "data-source-line" if !scan::BLOCKS.contains(&tag) => None,
            // A sandbox still permits navigation of its own browsing context.
            "href" if !value.starts_with('#') => None,
            "src" => {
                if let Ok(url) = ammonia::Url::parse(value) {
                    let host = url.host_str()?.trim_end_matches('.');
                    if host == "leafmark-asset.localhost" {
                        return None;
                    }
                }
                if value.contains(['\\', '\t', '\r', '\n']) {
                    return None;
                }
                Some(Cow::Borrowed(value))
            }
            _ => Some(Cow::Borrowed(value)),
        })
        .clean(body)
        .to_string()
}

// Only consume Ammonia's canonical serialization: lowercase tags, double
// quoted values, and the five escapes emitted by the HTML serializer.
fn decode(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

fn attribute<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let mut parts = tag.split('"');
    while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
        if name.ends_with(key) {
            return Some(value);
        }
    }
    None
}

fn assemble(body: &str, styles: &str) -> HtmlPreview {
    let mut html = String::from(HEAD);
    html.push_str(styles);
    html.push_str("</style></head><body>");
    let mut outline: Vec<HeadingItem> = Vec::new();
    let mut headings: Vec<usize> = Vec::new();
    let mut pre_depth: usize = 0;
    let mut rest = body;
    while let Some(i) = rest.find('<') {
        let text = &rest[..i];
        if let Some(&index) = headings.last() {
            outline[index].heading.text.push_str(&decode(text));
        }
        html.push_str(text);
        rest = &rest[i..];
        let Some(end) = scan::tag_end(rest) else {
            break;
        };
        let tag = &rest[..end];
        rest = &rest[end..];
        let name = tag[1..].split([' ', '>']).next().unwrap_or_default();
        if name == "img" {
            // The shared rewriter leaves rejected paths unchanged. Never let
            // those resolve relative to the host WebView's application URL.
            if let Some(src) = attribute(tag, " src=") {
                let lower = src.to_ascii_lowercase();
                if !lower.starts_with("https://")
                    && !lower.starts_with("http://")
                    && !lower.starts_with("leafmark-asset://localhost/")
                {
                    html.push_str(&tag.replace(&format!(" src=\"{src}\""), ""));
                    continue;
                }
            }
        } else if name == "pre" {
            pre_depth += 1;
        } else if name == "/pre" {
            pre_depth = pre_depth.saturating_sub(1);
        } else if pre_depth == 0 && scan::is_heading(name) {
            if let Some(line) = attribute(tag, " data-source-line=").and_then(|v| v.parse().ok()) {
                let outline_id = format!("lm-h-{}", outline.len());
                html.push_str(&tag[..tag.len() - 1]);
                html.push_str(&format!(" data-outline-id=\"{outline_id}\">"));
                headings.push(outline.len());
                outline.push(HeadingItem {
                    heading: OutlineHeading {
                        level: name.as_bytes()[1] - b'0',
                        text: String::new(),
                        line,
                    },
                    id: decode(attribute(tag, " id=").unwrap_or_default()),
                    outline_id,
                });
                continue;
            }
        } else if pre_depth == 0 && matches!(name, "/h1" | "/h2" | "/h3" | "/h4" | "/h5" | "/h6") {
            if let Some(index) = headings.pop() {
                let item = &mut outline[index];
                item.heading.text = item
                    .heading
                    .text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
            }
        }
        html.push_str(tag);
    }
    html.push_str(rest);
    html.push_str("</body></html>");
    HtmlPreview { html, outline }
}

pub fn render_html_preview(source: &str, rewrite: impl FnOnce(String) -> String) -> HtmlPreview {
    let (body, styles) = scan::scan(source);
    assemble(&rewrite(clean_body(&body)), &styles)
}

#[cfg(test)]
mod tests {
    use super::render_html_preview;
    use crate::core::assets::{rewrite_local_images_to_protocol, PreviewAssetRegistry};

    #[test]
    fn comments_preserve_layout_but_cannot_hide_imports_or_forge_asset_urls() {
        let preview = render_html_preview(
            r#"<style>/* layout */ .grid { display: grid; /* gap */ gap: 1em; }
            @im/**/port "secret.css"; p { background: u\72l(evil) }</style>
            <img src="http://%6ceafmark-asset.localhost/99"><img src="https://example.org/image">
            <p style="color:green; width:ex/**/pression(bad)">text</p>"#,
            |body| body,
        );
        for safe in [
            ".grid",
            "gap: 1em",
            "color:green",
            "https://example.org/image",
        ] {
            assert!(
                preview.html.contains(safe),
                "missing {safe}: {}",
                preview.html
            );
        }
        for unsafe_part in ["secret.css", "evil", "bad", "localhost/99"] {
            assert!(!preview.html.contains(unsafe_part), "{}", preview.html);
        }
    }

    #[test]
    fn preserves_source_positions_and_only_outlines_real_headings() {
        let input = "<title><h6>title</h6></title>\r\n<!--\n<h2>fake</h2> -->\n\
            <style>p:before{content:'<p>'}</style>\n<body>\n\
            <H1\n title='a > b' data-SOURCE-line='88' id='intro'>One <em>&amp; 二</em></H1>\n\
            <pre><h3>literal</h3></pre>\n<textarea><p>text</p></textarea>\n\
            <xmp><h4>x</h4></xmp>\n<script>\"<h5>\"</script>\n<hr/>\n<h6>End</h6>";
        let result = render_html_preview(input, |s| s);
        let html = &result.html;
        assert_eq!(html.matches("data-source-line=").count(), 4, "{html}");
        for line in [6, 8, 12, 13] {
            assert!(
                html.contains(&format!("data-source-line=\"{line}\"")),
                "{html}"
            );
        }
        let outline = serde_json::to_value(result.outline).unwrap();
        assert_eq!(outline.as_array().unwrap().len(), 2);
        assert_eq!(
            outline[0],
            serde_json::json!({"level":1,"line":6,"id":"intro","text":"One & 二","outline_id":"lm-h-0"})
        );
        assert_eq!(outline[1]["level"], 6);
        assert_eq!(outline[1]["line"], 13);
        assert!(html.contains("literal"));
    }

    #[test]
    fn minified_headings_have_distinct_preview_targets_even_with_forged_attributes() {
        let result = render_html_preview(
            r#"<div data-outline-id="lm-h-1"><h1>A</h1><h2>B</h2><h3 id="x" DATA-OUTLINE-ID="lm-h-1">C</h3><h4 id="x">D</h4></div>"#,
            |s| s,
        );
        let outline = serde_json::to_value(result.outline).unwrap();
        assert_eq!(outline.as_array().unwrap().len(), 4);
        assert_eq!(result.html.matches("data-outline-id=").count(), 4);
        for (i, text) in ["A", "B", "C", "D"].iter().enumerate() {
            let key = format!("lm-h-{i}");
            assert_eq!(outline[i]["outline_id"], key);
            assert_eq!(outline[i]["line"], 1);
            assert_eq!(outline[i]["id"], if i < 2 { "" } else { "x" });
            let (tag, _) = result.html.split_once(&format!(">{text}</h")).unwrap();
            assert!(tag
                .rsplit('<')
                .next()
                .unwrap()
                .contains(&format!("data-outline-id=\"{key}\"")));
        }
    }

    #[test]
    fn pre_keeps_inline_markup_and_resumes_source_lines_after_nested_pre() {
        let result = render_html_preview(
            "<pre><code>let n = 42;</code></pre>\n<pre><span class=\"kw\">fn</span></pre>\n\
             <pre><pre><div>inner</div></pre><p>outer</p></pre>\n<h5>after</h5>",
            |s| s,
        );
        assert!(result
            .html
            .contains("<pre data-source-line=\"1\"><code>let n = 42;</code></pre>"));
        assert!(result
            .html
            .contains("<pre data-source-line=\"2\"><span class=\"kw\">fn</span></pre>"));
        assert_eq!(result.html.matches("data-source-line=").count(), 4);
        assert_eq!(result.outline[0].heading.line, 4);
    }

    #[test]
    fn slash_attributes_cannot_duplicate_outline_targets_even_inside_pre() {
        let result = render_html_preview(
            r#"<object><h2>removed</h2></object>
<h2/data-outline-id="lm-h-0" data-source-line="1">A</h2><h2>B</h2>
<pre><h2/data-outline-id="lm-h-1" data-source-line="1">fake</h2></pre>"#,
            |s| s,
        );
        assert_eq!(
            result.html.matches("data-outline-id=").count(),
            2,
            "{}",
            result.html
        );
        assert_eq!(result.outline.len(), 2);
        for (i, text) in ["A", "B"].iter().enumerate() {
            let key = format!("lm-h-{i}");
            let attr = format!("data-outline-id=\"{key}\"");
            assert_eq!(result.html.matches(&attr).count(), 1);
            let (before, _) = result.html.split_once(&format!(">{text}</h2>")).unwrap();
            assert!(before.rsplit('<').next().unwrap().contains(&attr));
            assert_eq!(result.outline[i].outline_id, key);
            assert_eq!(result.outline[i].heading.line, 2);
            assert_eq!(result.outline[i].heading.text, *text);
        }
    }

    #[test]
    fn pre_cannot_claim_another_headings_target() {
        let result = render_html_preview(
            r#"<pre><h2 data-outline-id="lm-h-0" data-source-line="1">fake</h2></pre><h2>real</h2>"#,
            |s| s,
        );
        assert_eq!(result.html.matches("data-outline-id=").count(), 1);
        assert_eq!(result.outline.len(), 1);
        assert_eq!(result.outline[0].heading.text, "real");
    }

    #[test]
    fn pre_strips_scripts_instead_of_displaying_their_contents() {
        let result = render_html_preview("<pre><script>alert(1)</script></pre>", |s| s);
        assert!(result.html.contains("<pre data-source-line=\"1\"></pre>"));
        assert!(!result.html.contains("alert(1)"));
    }

    #[test]
    fn fragment_registers_only_contained_images() {
        let dir = std::env::temp_dir().join(format!("html-images-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("ok.png"), b"\x89PNG\r\n\x1a\n12345678").unwrap();
        let mut registry = PreviewAssetRegistry::default();
        let result = render_html_preview(
            "<img src='ok.png'><img src='../bad.png'><img src='leafmark-asset://localhost/99'>",
            |s| rewrite_local_images_to_protocol(&s, &dir, &mut registry),
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(registry.len(), 1);
        assert!(result.html.contains("localhost/1"));
        assert!(!result.html.contains("../bad.png"));
        assert!(!result.html.contains("localhost/99"));
    }

    #[test]
    fn isolates_active_content_and_preserves_safe_layout() {
        let result = render_html_preview(
            r#"<style>.card { display: grid; color: teal; }
            @import "bad"; p{width:expression(alert(1));background:url(javascript:bad)}
            a{behavior:url(bad);-moz-binding:url(bad);background:url(data:text/html,bad)}
            </STYLE ><script>alert(1)</script><body onload="bad">
            <base href="/"><meta http-equiv=refresh><link href=x>
            <iframe src=x></iframe><object>bad</object><embed><applet>bad</applet>
            <section class="card" id="one" onclick="bad" style="color:red;behavior:bad">
            <a href="java&#115;cript:bad">text</a><img src="vbscript:bad" onerror="bad">
            <script>alert(2)</script></section></body><p>outside</p>"#,
            |s| s,
        );
        let html = result.html.to_lowercase();
        for bad in [
            "<script",
            "<iframe",
            "<object",
            "<embed",
            "<applet",
            "<base",
            "<link",
            "onerror",
            "onclick",
            "onload",
            "javascript:",
            "vbscript:",
            "@import",
            "expression",
            "behavior:",
            "-moz-binding",
            "data:text/html",
            "outside",
            "refresh",
        ] {
            assert!(!html.contains(bad), "{bad}: {html}");
        }
        assert_eq!(html.matches("</style>").count(), 1);
        for good in [
            "default-src 'none'",
            "style-src 'unsafe-inline'",
            "leafmark-asset:",
            ".card",
            "display: grid",
            "color: teal",
            "<section",
            "class=\"card\"",
            "id=\"one\"",
        ] {
            assert!(html.contains(good), "{good}: {html}");
        }
    }
}
