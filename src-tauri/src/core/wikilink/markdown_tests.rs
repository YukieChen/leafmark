use super::*;

#[test]
fn raw_anchors_cannot_emit_wikilink_metadata() {
    let anchor = r##"<a class="wikilink" data-wikilink="secret" href="#">fake</a>"##;
    let guessed = r##"<a data-wl-nonce="guess" class="wikilink" data-wikilink="secret" href="#">fake</a>"##;
    let misleading = r##"<!-- <a title=" --> <a class=wikilink data-wikilink=secret title="x" href="#">fake</a>"##;
    for raw in [
        anchor.to_owned(),
        format!("<!-- \" -->{anchor}"),
        guessed.to_owned(),
        misleading.to_owned(),
    ] {
        let html = render_markdown_preview_safe(&raw);
        assert!(html.contains(">fake</a>"), "{html}");
        for attribute in ["data-wikilink", r#"class="wikilink""#, "data-wl-nonce"] {
            assert!(!html.contains(attribute), "{html}");
        }
        let html = render_markdown_preview_safe(&format!("{raw}\n\n[[real]]"));
        assert_eq!(html.matches(r#"class="wikilink""#).count(), 1, "{html}");
        assert_eq!(html.matches("data-wikilink=").count(), 1, "{html}");
        assert!(html.contains(r#"data-wikilink="real""#), "{html}");
        assert!(!html.contains("data-wl-nonce"), "{html}");
    }
}

#[test]
fn wiki_targets_with_trailing_whitespace_are_not_rendered_as_links() {
    let html = render_markdown_preview_safe("[[foo |label]] [[\tfoo]] [[bar|label]]");
    assert_eq!(html.matches("data-wikilink=").count(), 1, "{html}");
    assert!(html.contains(r#"data-wikilink="bar""#), "{html}");
}

#[test]
fn renders_unicode_paths_and_aliases_through_the_sanitizer() {
    let html = render_markdown_preview_safe("# [[筆記]]、[[notes/meeting|會議紀錄]]");
    for (target, label) in [("筆記", "筆記"), ("notes/meeting", "會議紀錄")] {
        assert!(
            html.contains(&format!(r#"data-wikilink="{target}""#)),
            "{html}"
        );
        assert!(html.contains(&format!(">{label}</a>")), "{html}");
    }
    assert_eq!(html.matches(r#"class="wikilink""#).count(), 2, "{html}");
    assert_eq!(html.matches(r##"href="#"##).count(), 2, "{html}");
    assert!(html.contains(r#"<h1 data-source-line="1">"#), "{html}");
}

#[test]
fn leaves_code_raw_html_existing_links_and_malformed_wikilinks_nonclickable() {
    let markdown = concat!(
        "`[[inline]]` [[yes]] <span title=\"[[attribute]]\">[[raw inline body]]</span>\n\n",
        "```\n[[fenced]]\n```\n\n    [[indented]]\n\n",
        "<div>\n[[raw block]]\n</div>\n\n",
        "[[[nested]]] [[a [[b]]]] [[a *italic* [[c]]]] [[unclosed\n\n",
        r"\[[escaped]] [[escaped\]] &lbrack;&lbrack;entity]]",
        "\n\n[inside [[link]]](https://example.com) ![[[image]]](ok.png)\n",
    );
    let html = render_markdown_preview_safe(markdown);
    assert_eq!(html.matches("data-wikilink=").count(), 1, "{html}");
    assert!(html.contains(r#"data-wikilink="yes""#), "{html}");
}

#[test]
fn escapes_link_values_and_does_not_admit_invalid_or_raw_html_wikilinks() {
    let html = render_markdown_preview_safe(concat!(
        "[[O'Brien & Co|a \"quoted\" & label]] ",
        "[[javascript:alert(1)]] [[../escape]] [[/absolute]] [[a.exe]] ",
        "[[evil\" onmouseover=\"alert(1)|bad]] [[ ]] ",
        r#"<a class="wikilink" data-wikilink="forged" href="javascript:alert(1)">raw</a>"#,
    ));
    assert_eq!(html.matches("data-wikilink=").count(), 1, "{html}");
    assert!(
        html.contains(r#"data-wikilink="O'Brien &amp; Co""#),
        "{html}"
    );
    assert!(html.contains(">a \"quoted\" &amp; label</a>"), "{html}");
    assert!(!html.contains(r#"href="javascript:"#), "{html}");
    assert!(!html.contains(r#"<a onmouseover="#), "{html}");
}

#[test]
fn raw_html_sanitization_and_export_do_not_emit_wikilink_metadata() {
    let raw = r##"<a href="#" class="wikilink" data-wikilink="valid">forged</a>"##;
    let html = sanitize_html(raw);
    assert!(!html.contains("wikilink"), "{html}");

    let html = render_markdown_for_export("[[notes/meeting|會議紀錄]]");
    assert!(!html.contains("data-wikilink"), "{html}");
    assert!(html.contains("[[notes/meeting|會議紀錄]]"), "{html}");
}

#[test]
fn raw_html_blocks_protect_contents_across_markdown_blank_lines() {
    let html = render_markdown_preview_safe(concat!(
        "<div title='>'>\n\n",
        "[[inside]]\n\n",
        "</div>\n\n",
        "<!-- <div> -->\n\n",
        "[[outside]]",
    ));
    assert_eq!(html.matches("data-wikilink=").count(), 1, "{html}");
    assert!(html.contains(r#"data-wikilink="outside""#), "{html}");
    assert!(html.contains("[[inside]]"), "{html}");
}
