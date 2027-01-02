use super::WikiTarget;
use crate::core::syntax::escape_html;
use pulldown_cmark::{Event, Tag, TagEnd};
use std::ops::Range;

pub(in crate::core) struct PreviewLinks<'a> {
    nonce: &'a str,
    raw_elements: Vec<&'a str>,
    markdown_depth: usize,
    scanned_to: usize,
}

impl<'a> PreviewLinks<'a> {
    pub(in crate::core) fn new(nonce: &'a str) -> Self {
        Self {
            nonce,
            raw_elements: Vec::new(),
            markdown_depth: 0,
            scanned_to: 0,
        }
    }

    pub(in crate::core) fn consume(
        &mut self,
        source: &'a str,
        events: &[(Event<'a>, Range<usize>)],
    ) -> Option<(Event<'a>, usize)> {
        let (event, range) = events.first()?;
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => {
                self.markdown_depth += 1;
            }
            Event::End(TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image) => {
                self.markdown_depth -= 1;
            }
            Event::InlineHtml(_) => self.observe_html(&source[range.clone()]),
            Event::Text(_) if self.markdown_depth == 0 && self.raw_elements.is_empty() => {
                return self.link(source, range.start, events);
            }
            _ => {}
        }
        None
    }

    pub(in crate::core) fn observe_html(&mut self, mut fragment: &'a str) {
        while let Some((_, tag)) = fragment.split_once('<') {
            fragment = tag;
            let terminator = if tag.starts_with("!--") {
                Some("-->")
            } else if tag.starts_with("![CDATA[") {
                Some("]]>")
            } else if tag.starts_with('?') {
                Some("?>")
            } else {
                None
            };
            if let Some(terminator) = terminator {
                let Some((_, rest)) = tag.split_once(terminator) else {
                    break;
                };
                fragment = rest;
                continue;
            }
            if !tag
                .strip_prefix('/')
                .unwrap_or(tag)
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'!')
            {
                continue;
            }
            let mut quote = None;
            let Some(end) = tag.bytes().position(|b| match quote {
                Some(current) if b == current => {
                    quote = None;
                    false
                }
                Some(_) => false,
                None if matches!(b, b'\'' | b'"') => {
                    quote = Some(b);
                    false
                }
                None => b == b'>',
            }) else {
                break;
            };
            self.observe_tag(&tag[..=end]);
            fragment = &tag[end + 1..];
        }
    }

    fn observe_tag(&mut self, tag: &'a str) {
        let closing = tag.starts_with('/');
        let tag = tag.strip_prefix('/').unwrap_or(tag);
        let end = tag.find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '>' | '/'));
        let Some(name) = end.and_then(|end| tag.get(..end)) else {
            return;
        };
        if !name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) {
            return;
        }
        if self.raw_elements.last().is_some_and(|top| {
            matches!(
                top.to_ascii_lowercase().as_str(),
                "script"
                    | "style"
                    | "textarea"
                    | "title"
                    | "xmp"
                    | "iframe"
                    | "noembed"
                    | "noframes"
            ) && !(closing && top.eq_ignore_ascii_case(name))
        }) {
            return;
        }
        if closing {
            if let Some(index) = self
                .raw_elements
                .iter()
                .rposition(|n| n.eq_ignore_ascii_case(name))
            {
                self.raw_elements.truncate(index);
            }
        } else if !matches!(
            name.to_ascii_lowercase().as_str(),
            "area"
                | "base"
                | "br"
                | "col"
                | "embed"
                | "hr"
                | "img"
                | "input"
                | "link"
                | "meta"
                | "param"
                | "source"
                | "track"
                | "wbr"
        ) {
            self.raw_elements.push(name);
        }
    }

    fn link(
        &mut self,
        source: &str,
        start: usize,
        events: &[(Event<'a>, Range<usize>)],
    ) -> Option<(Event<'a>, usize)> {
        if start < self.scanned_to || !source[start..].starts_with("[[") || escaped(source, start) {
            return None;
        }
        let content_start = start + 2;
        let mut depth = 1;
        let mut nested = false;
        let mut bytes = source.as_bytes()[content_start..]
            .iter()
            .copied()
            .enumerate()
            .peekable();
        loop {
            let Some((offset, byte)) = bytes.next() else {
                self.scanned_to = source.len();
                return None;
            };
            let pos = content_start + offset;
            if matches!(byte, b'\n' | b'\r') {
                self.scanned_to = pos;
                return None;
            }
            if !matches!(byte, b'[' | b']')
                || !bytes.peek().is_some_and(|&(_, next)| next == byte)
                || escaped(source, pos)
            {
                continue;
            }
            bytes.next();
            if byte == b'[' {
                depth += 1;
                nested = true;
            } else {
                depth -= 1;
                if depth == 0 {
                    self.scanned_to = pos + 2;
                    if nested {
                        return None;
                    }
                    break;
                }
            }
        }
        let end = self.scanned_to;
        let body = &source[content_start..end - 2];
        if body.contains(['[', ']']) {
            return None;
        }
        let (target, label) = body.split_once('|').unwrap_or((body, body));
        WikiTarget::parse(target).ok()?;

        // Delimiters must be source brackets, not decoded entities. Everything
        // between them must also belong to this Markdown text context.
        let mut cursor = start;
        for (index, (event, range)) in events.iter().enumerate() {
            match event {
                Event::Text(_) if range.start == cursor && range.end <= end => cursor = range.end,
                Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
                    if range.start == cursor && range.end <= end =>
                {
                    cursor = range.end;
                }
                // The start event already accounts for all the source in this
                // span, but still reject code/HTML/links among its children.
                Event::Text(_)
                | Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
                | Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough)
                    if range.end <= cursor => {}
                _ => return None,
            }
            if cursor == end {
                let html = format!(
                    r##"<a data-wl-nonce="{0}" class="{0}wikilink" data-wikilink="{0}{1}" href="#">{2}</a>"##,
                    self.nonce,
                    escape_html(target.trim_start()),
                    escape_html(label.trim()),
                );
                return Some((Event::InlineHtml(html.into()), index + 1));
            }
        }
        None
    }
}

fn escaped(source: &str, pos: usize) -> bool {
    source.as_bytes()[..pos]
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count()
        % 2
        != 0
}
