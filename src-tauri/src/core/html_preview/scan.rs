pub(super) const BLOCKS: &[&str] = &[
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "p",
    "div",
    "section",
    "article",
    "header",
    "footer",
    "main",
    "aside",
    "nav",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "pre",
    "blockquote",
    "figure",
    "figcaption",
    "hr",
    "form",
    "fieldset",
    "details",
    "summary",
    "address",
];

pub(super) fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

fn without_comments(mut source: &str) -> String {
    let mut result = String::with_capacity(source.len());
    while let Some((before, comment)) = source.split_once("/*") {
        result.push_str(before);
        result.push(' ');
        source = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    result.push_str(source);
    result
}

// Drop the whole offending declaration, never splice two untrusted tokens together.
// Resources belong in <img>, not CSS (which would bypass asset registration).
pub(super) fn css(source: &str) -> String {
    const BLOCKED: &[&str] = &[
        "@import",
        "expression(",
        "javascript:",
        "vbscript:",
        "behavior:",
        "-moz-binding",
        "url(",
        "image-set(",
        "data:text/html",
        "leafmark-asset",
    ];
    let source = without_comments(source);
    let mut out = String::new();
    let mut start = 0;
    for (end, delimiter) in source
        .match_indices([';', '{', '}'])
        .chain(std::iter::once((source.len(), "")))
    {
        let part = &source[start..end];
        let key: String = part
            .chars()
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if !part.contains(['\\', '\0']) && !BLOCKED.iter().any(|token| key.contains(token)) {
            // No literal '<' can reach the HTML raw-text parser.
            out.push_str(&part.replace('<', "\\3c "));
        }
        out.push_str(delimiter);
        start = end + delimiter.len();
    }
    out
}

pub(super) fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (i, byte) in tag.bytes().enumerate() {
        match (quote, byte) {
            (Some(q), b) if b == q => quote = None,
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'>') => return Some(i + 1),
            _ => {}
        }
    }
    None
}

fn raw_text<'a>(input: &'a str, name: &str) -> (&'a str, &'a str) {
    for (i, _) in input.match_indices("</") {
        let tail = &input[i + 2..];
        if tail
            .get(..name.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(name))
            && tail[name.len()..].starts_with([' ', '\t', '\n', '\x0c', '/', '>'])
        {
            let end = tag_end(tail).unwrap_or(tail.len());
            return (&input[..i], &tail[end..]);
        }
    }
    (input, "")
}

// Normalize newlines before counting, as the HTML tokenizer does. Ammonia,
// not this source-location pass, owns the HTML security boundary.
pub(super) fn scan(source: &str) -> (String, String) {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut rest = normalized.as_str();
    let mut body = String::with_capacity(source.len());
    let mut styles = String::new();
    let mut in_body = false;
    let mut pre_depth: usize = 0;
    let mut line = 1;
    while let Some(i) = rest.find('<') {
        body.push_str(&rest[..i]);
        line += rest[..i].matches('\n').count();
        let tag = &rest[i..];
        if let Some(comment) = tag.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
        } else if !tag
            .as_bytes()
            .get(1)
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/')
        {
            body.push('<');
            rest = &tag[1..];
        } else {
            let Some(end) = tag_end(tag) else {
                rest = tag;
                break;
            };
            rest = &tag[end..];
            let start = if tag.starts_with("</") { 2 } else { 1 };
            let name_end = tag[start..end]
                .find([' ', '\t', '\n', '\x0c', '/', '>'])
                .map_or(end, |n| n + start);
            let name = tag[1..name_end].to_ascii_lowercase();
            match name.as_str() {
                "body" if !in_body => {
                    body.clear();
                    pre_depth = 0;
                    in_body = true;
                }
                "/body" if in_body => return (body, styles),
                "style" | "script" | "title" | "textarea" | "xmp" | "iframe" => {
                    let (text, after) = raw_text(rest, &name);
                    rest = after;
                    match name.as_str() {
                        "style" => {
                            styles.push_str(&css(text));
                            styles.push('\n');
                        }
                        "textarea" | "xmp" => body.push_str(&text.replace('<', "&lt;")),
                        _ => {}
                    }
                }
                name if pre_depth == 0 && BLOCKS.contains(&name) => {
                    // HTML5 keeps the first attribute when duplicates occur.
                    body.push_str(&tag[..name_end]);
                    body.push_str(&format!(" data-source-line=\"{line}\""));
                    body.push_str(&tag[name_end..end]);
                }
                _ => body.push_str(&tag[..end]),
            }
            match name.as_str() {
                "pre" => pre_depth += 1,
                "/pre" => pre_depth = pre_depth.saturating_sub(1),
                _ => {}
            }
        }
        line += tag[..tag.len() - rest.len()].matches('\n').count();
    }
    body.push_str(rest);
    (body, styles)
}
