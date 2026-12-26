//! Pure-Rust OOXML `.docx` generator with zero extra crate dependencies.
//! Reuses `pulldown-cmark`, `zip`, `syntax`, `assets`, and `export`.
//! Targets strict Microsoft Word / LibreOffice / Google Docs OOXML compliance.

use crate::core::assets::{
    base64_decode, detect_image_format, resolve_safe_local_image, MAX_IMAGE_BYTES,
};
use crate::core::export::{atomic_write_bytes_with_replace, validate_export_style, ExportStyle};
use crate::core::markdown::{
    extract_yaml_frontmatter, is_mermaid_fence, markdown_options, match_alert_blockquote, AlertKind,
};
use crate::core::syntax::{tokenize_code, HighlightToken, TokenKind};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const A4_WIDTH_TWIPS: u32 = 11906;
const A4_HEIGHT_TWIPS: u32 = 16838;
const TWIPS_PER_MM: f32 = 56.6929;
const EMU_PER_TWIP: u64 = 635;
const EMU_PER_PX_96DPI: u64 = 9525;
const FALLBACK_IMG_W_PX: u32 = 480;
const FALLBACK_IMG_H_PX: u32 = 320;
const MAX_LIST_LEVEL: usize = 8;
const FIRST_CUSTOM_NUM_ID: usize = 3;
const MAX_DOCX_TOTAL_MEDIA_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_BODY_FONT: &str = "Microsoft JhengHei";
const DEFAULT_CODE_FONT: &str = "Consolas";

/// Builds a strictly compliant OOXML `.docx` archive in memory.
pub fn build_docx_bytes(
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
) -> Result<Vec<u8>, String> {
    build_docx_bytes_with_mermaid(markdown, style, base_dir, &[])
}

fn build_docx_bytes_with_mermaid(
    markdown: &str,
    style: &ExportStyle,
    base_dir: Option<&Path>,
    mermaid_pngs: &[Option<String>],
) -> Result<Vec<u8>, String> {
    let validated = validate_export_style(style)?;
    let body_font = extract_primary_font(&validated.font_family, DEFAULT_BODY_FONT);
    let code_font = extract_primary_font(&validated.code_font_family, DEFAULT_CODE_FONT);

    let mut builder = DocxBuilder::new(&validated, &code_font, base_dir);
    builder.mermaid_pngs = mermaid_pngs;
    builder.render_markdown(markdown);

    let content_types_xml = build_content_types_xml();
    let root_rels_xml = build_root_rels_xml();
    let doc_rels_xml = builder.build_document_rels_xml();
    let styles_xml = build_styles_xml(&validated, &body_font);
    let numbering_xml = build_numbering_xml(&builder.list_starts);
    let document_xml = builder.build_document_xml();

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        write_zip_entry(&mut zip, "[Content_Types].xml", content_types_xml.as_bytes(), opts)?;
        write_zip_entry(&mut zip, "_rels/.rels", root_rels_xml.as_bytes(), opts)?;
        write_zip_entry(
            &mut zip,
            "word/_rels/document.xml.rels",
            doc_rels_xml.as_bytes(),
            opts,
        )?;
        write_zip_entry(&mut zip, "word/styles.xml", styles_xml.as_bytes(), opts)?;
        write_zip_entry(&mut zip, "word/numbering.xml", numbering_xml.as_bytes(), opts)?;
        write_zip_entry(&mut zip, "word/document.xml", document_xml.as_bytes(), opts)?;

        for media in &builder.media_items {
            let entry_name = format!("word/media/{}", media.file_name);
            write_zip_entry(&mut zip, &entry_name, &media.bytes, opts)?;
        }

        zip.finish()
            .map_err(|e| format!("Failed to finalize DOCX archive: {e}"))?;
    }

    Ok(buf.into_inner())
}

/// Generates a `.docx` file and atomically writes it to `output_path`.
pub fn export_markdown_to_docx(
    markdown: &str,
    style: &ExportStyle,
    output_path: &Path,
    base_dir: Option<&Path>,
    allow_replace: bool,
) -> Result<(), String> {
    export_markdown_to_docx_with_mermaid(
        markdown,
        style,
        output_path,
        base_dir,
        allow_replace,
        None,
    )
}

pub(crate) fn export_markdown_to_docx_with_mermaid(
    markdown: &str,
    style: &ExportStyle,
    output_path: &Path,
    base_dir: Option<&Path>,
    allow_replace: bool,
    mermaid_pngs: Option<Vec<Option<String>>>,
) -> Result<(), String> {
    let bytes = build_docx_bytes_with_mermaid(
        markdown,
        style,
        base_dir,
        mermaid_pngs.as_deref().unwrap_or_default(),
    )?;
    atomic_write_bytes_with_replace(output_path, &bytes, allow_replace)
}

fn write_zip_entry(
    zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
    name: &str,
    data: &[u8],
    opts: SimpleFileOptions,
) -> Result<(), String> {
    zip.start_file(name, opts)
        .map_err(|e| format!("Failed to create DOCX entry '{name}': {e}"))?;
    zip.write_all(data)
        .map_err(|e| format!("Failed to write DOCX entry '{name}': {e}"))?;
    Ok(())
}

/// Strips XML 1.0 illegal control characters (`0x00..=0x08`, `0x0B`, `0x0C`, `0x0E..=0x1F`,
/// `0xFFFE`, `0xFFFF`) and escapes `&`, `<`, `>`, `"`, `'`.
fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let code = ch as u32;
        if code <= 0x08
            || code == 0x0B
            || code == 0x0C
            || (0x0E..=0x1F).contains(&code)
            || code == 0xFFFE
            || code == 0xFFFF
        {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn strip_hex(raw: &str) -> String {
    raw.trim().trim_start_matches('#').to_ascii_uppercase()
}

fn extract_primary_font(css_font_family: &str, fallback: &str) -> String {
    for part in css_font_family.split(',') {
        let trimmed = part.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "sans-serif" | "serif" | "monospace" | "cursive" | "fantasy" | "system-ui"
        ) {
            continue;
        }
        return trimmed.to_string();
    }
    fallback.to_string()
}

fn is_safe_hyperlink_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

fn margin_mm_to_twips(margin_mm: f32) -> u32 {
    (margin_mm * TWIPS_PER_MM).round().max(144.0) as u32
}

fn pt_to_half_points(pt: f32) -> u32 {
    (pt * 2.0).round().max(2.0) as u32
}

fn line_spacing_twips(font_size_pt: f32, line_height: f32) -> u32 {
    (font_size_pt * line_height * 20.0).round().max(200.0) as u32
}

fn syntax_tok_color(kind: TokenKind, grayscale: bool, default_color: &str) -> (String, bool, bool) {
    let is_keyword = kind == TokenKind::Keyword;
    if grayscale {
        return ("000000".to_string(), is_keyword, false);
    }
    match kind {
        TokenKind::Comment => ("6B7280".to_string(), false, true),
        TokenKind::String => ("065F46".to_string(), false, false),
        TokenKind::Keyword => ("B91C1C".to_string(), true, false),
        TokenKind::Function => ("6D28D9".to_string(), false, false),
        TokenKind::Number => ("1D4ED8".to_string(), false, false),
        TokenKind::Type => ("B45309".to_string(), false, false),
        TokenKind::Operator => ("B91C1C".to_string(), false, false),
        TokenKind::Tag => ("047857".to_string(), false, false),
        TokenKind::Attribute => ("1D4ED8".to_string(), false, false),
        TokenKind::Property => ("0369A1".to_string(), false, false),
        TokenKind::Plain | TokenKind::Variable | TokenKind::Punctuation => {
            (default_color.to_string(), false, false)
        }
    }
}

fn split_tokens_into_lines<'a>(tokens: Vec<HighlightToken<'a>>) -> Vec<Vec<(TokenKind, &'a str)>> {
    let mut lines: Vec<Vec<(TokenKind, &'a str)>> = vec![Vec::new()];
    for token in tokens {
        let mut first = true;
        for part in token.text.split('\n') {
            if !first {
                lines.push(Vec::new());
            }
            first = false;
            let clean = part.strip_suffix('\r').unwrap_or(part);
            if !clean.is_empty() {
                lines.last_mut().unwrap().push((token.kind, clean));
            }
        }
    }
    lines
}

/// Pure-Rust image dimension parser supporting PNG, GIF, JPEG, and WebP.
fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }

    // GIF
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return (w > 0 && h > 0).then_some((w, h));
    }

    // JPEG
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 1 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0x00 || marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && seg_len >= 7 {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                return (w > 0 && h > 0).then_some((w, h));
            }
            i += seg_len;
        }
        return None;
    }

    // WebP
    if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let chunk = &bytes[12..16];
        if chunk == b"VP8X" {
            let w = 1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
            let h = 1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));
            return (w > 0 && h > 0).then_some((w, h));
        }
        if chunk == b"VP8 " && bytes[23] == 0x9D && bytes[24] == 0x01 && bytes[25] == 0x2A {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        if chunk == b"VP8L" && bytes[20] == 0x2F {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = 1 + (bits & 0x3FFF);
            let h = 1 + ((bits >> 14) & 0x3FFF);
            return (w > 0 && h > 0).then_some((w, h));
        }
    }

    None
}

fn compute_image_emu(width_px: u32, height_px: u32, max_width_emu: u64) -> (u64, u64) {
    let w_emu = (width_px.max(1) as u64).saturating_mul(EMU_PER_PX_96DPI);
    let h_emu = (height_px.max(1) as u64).saturating_mul(EMU_PER_PX_96DPI);
    if w_emu <= max_width_emu || w_emu == 0 {
        return (w_emu.max(1), h_emu.max(1));
    }
    let scaled_h = ((h_emu as u128).saturating_mul(max_width_emu as u128) / (w_emu as u128))
        .max(1) as u64;
    (max_width_emu.max(1), scaled_h)
}

struct MediaItem {
    rel_id: String,
    file_name: String,
    bytes: Vec<u8>,
    width_px: u32,
    height_px: u32,
}

struct RelEntry {
    id: String,
    rel_type: &'static str,
    target: String,
    external: bool,
}

#[derive(Clone, Default)]
struct RunStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

#[derive(Clone, Copy)]
struct ListState {
    num_id: usize,
    ilvl: usize,
}

struct DocxBuilder<'a> {
    style: &'a ExportStyle,
    code_font: &'a str,
    base_dir: Option<&'a Path>,
    margin_twips: u32,
    content_width_twips: u32,
    content_width_emu: u64,

    body: String,
    next_rel_id: u32,
    next_drawing_id: u32,
    rels: Vec<RelEntry>,
    media_items: Vec<MediaItem>,
    media_cache: HashMap<PathBuf, usize>,
    total_media_bytes: usize,

    // Block state
    in_paragraph: bool,
    para_buf: String,
    para_style_id: Option<&'static str>,
    para_list: Option<ListState>,
    para_align: Option<Alignment>,
    pending_task_prefix: Option<&'static str>,

    heading_level: Option<u8>,
    blockquote_depth: usize,
    blockquote_alert_stack: Vec<Option<AlertKind>>,
    list_stack: Vec<ListState>,
    list_starts: Vec<(usize, u64)>, // (level, start) in custom numId order

    // Footnote state
    footnote_numbers: HashMap<String, usize>,
    footnote_defs: Vec<String>, // one slot per number, in output order
    footnote_save_stack: Vec<(usize, String)>,

    // Code block state
    in_code_block: bool,
    code_lang: String,
    code_buf: String,
    mermaid_pngs: &'a [Option<String>],
    mermaid_block_index: usize,

    // Table state
    in_table: bool,
    table_alignments: Vec<Alignment>,
    in_table_head: bool,
    in_table_row: bool,
    in_table_cell: bool,
    table_rows: Vec<(bool, Vec<(String, Alignment)>)>,
    current_row_cells: Vec<(String, Alignment)>,
    current_cell_buf: String,
    current_cell_idx: usize,

    // Inline state
    run_style: RunStyle,
    bold_depth: usize,
    italic_depth: usize,
    strike_depth: usize,
    active_link: Option<(String, String)>,
    link_runs_buf: String,
    in_image: bool,
    image_src: String,
    image_alt: String,
}

impl<'a> DocxBuilder<'a> {
    fn new(
        style: &'a ExportStyle,
        code_font: &'a str,
        base_dir: Option<&'a Path>,
    ) -> Self {
        let margin_twips = margin_mm_to_twips(style.margin_mm);
        let content_width_twips = A4_WIDTH_TWIPS.saturating_sub(margin_twips * 2).max(1440);
        let content_width_emu = (content_width_twips as u64) * EMU_PER_TWIP;
        Self {
            style,
            code_font,
            base_dir,
            margin_twips,
            content_width_twips,
            content_width_emu,
            body: String::with_capacity(4096),
            next_rel_id: 3, // rId1 = styles.xml, rId2 = numbering.xml
            next_drawing_id: 1,
            rels: Vec::new(),
            media_items: Vec::new(),
            media_cache: HashMap::new(),
            total_media_bytes: 0,
            in_paragraph: false,
            para_buf: String::new(),
            para_style_id: None,
            para_list: None,
            para_align: None,
            pending_task_prefix: None,
            heading_level: None,
            blockquote_depth: 0,
            blockquote_alert_stack: Vec::new(),
            list_stack: Vec::new(),
            list_starts: Vec::new(),
            footnote_numbers: HashMap::new(),
            footnote_defs: Vec::new(),
            footnote_save_stack: Vec::new(),
            in_code_block: false,
            code_lang: String::new(),
            code_buf: String::new(),
            mermaid_pngs: &[],
            mermaid_block_index: 0,
            in_table: false,
            table_alignments: Vec::new(),
            in_table_head: false,
            in_table_row: false,
            in_table_cell: false,
            table_rows: Vec::new(),
            current_row_cells: Vec::new(),
            current_cell_buf: String::new(),
            current_cell_idx: 0,
            run_style: RunStyle::default(),
            bold_depth: 0,
            italic_depth: 0,
            strike_depth: 0,
            active_link: None,
            link_runs_buf: String::new(),
            in_image: false,
            image_src: String::new(),
            image_alt: String::new(),
        }
    }

    fn alloc_rel_id(&mut self) -> String {
        let id = format!("rId{}", self.next_rel_id);
        self.next_rel_id += 1;
        id
    }

    fn register_hyperlink(&mut self, url: &str) -> String {
        let rid = self.alloc_rel_id();
        self.rels.push(RelEntry {
            id: rid.clone(),
            rel_type: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
            target: url.to_string(),
            external: true,
        });
        rid
    }

    fn register_or_get_image(&mut self, raw_src: &str) -> Option<(String, u32, u32)> {
        let base_dir = self.base_dir?;
        let img_path = resolve_safe_local_image(base_dir, raw_src)?;
        if let Some(&idx) = self.media_cache.get(&img_path) {
            let item = &self.media_items[idx];
            return Some((item.rel_id.clone(), item.width_px, item.height_px));
        }

        let bytes = fs::read(&img_path).ok()?;
        let idx = self.media_items.len();
        let image = self.register_image(bytes, false)?;
        self.media_cache.insert(img_path, idx);
        Some(image)
    }

    fn register_image(&mut self, bytes: Vec<u8>, mermaid: bool) -> Option<(String, u32, u32)> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
        if self.total_media_bytes.saturating_add(bytes.len()) > MAX_DOCX_TOTAL_MEDIA_BYTES {
            return None;
        }
        let (ext, _mime) = detect_image_format(&bytes)?;
        let (width_px, height_px) = if mermaid {
            if ext != "png" {
                return None;
            }
            parse_image_dimensions(&bytes)?
        } else {
            parse_image_dimensions(&bytes).unwrap_or((FALLBACK_IMG_W_PX, FALLBACK_IMG_H_PX))
        };

        self.total_media_bytes = self.total_media_bytes.saturating_add(bytes.len());
        let idx = self.media_items.len();
        let file_name = format!("image{}.{ext}", idx + 1);
        let rel_id = self.alloc_rel_id();
        self.rels.push(RelEntry {
            id: rel_id.clone(),
            rel_type: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            target: format!("media/{file_name}"),
            external: false,
        });
        self.media_items.push(MediaItem {
            rel_id: rel_id.clone(),
            file_name,
            bytes,
            width_px,
            height_px,
        });
        Some((rel_id, width_px, height_px))
    }

    fn render_markdown(&mut self, markdown: &str) {
        let body_md = if let Some((yaml, fm_end)) = extract_yaml_frontmatter(markdown) {
            self.emit_frontmatter_box(yaml);
            &markdown[fm_end..]
        } else {
            markdown
        };

        let events: Vec<Event<'_>> = Parser::new_ext(body_md, markdown_options()).collect();
        // Reserve referenced slots before rendering any definitions, even those
        // preceding their first reference. Unreferenced notes follow in source order.
        for event in &events {
            if let Event::FootnoteReference(label) = event {
                self.assign_footnote_number(label);
            }
        }
        let mut i = 0usize;

        while i < events.len() {
            if let Event::Start(Tag::BlockQuote(_)) = &events[i] {
                if let Some((kind, skip_count, drop_empty_para)) =
                    match_alert_blockquote(events[i + 1..].iter())
                {
                    if self.in_paragraph {
                        self.flush_paragraph();
                    }
                    self.blockquote_depth += 1;
                    self.blockquote_alert_stack.push(Some(kind));
                    self.emit_alert_title(kind);
                    if !drop_empty_para {
                        self.begin_paragraph(None, None, None);
                    }
                    i += 1 + skip_count;
                    continue;
                }
            }

            self.handle_event(events[i].clone());
            i += 1;
        }

        if self.in_paragraph {
            self.flush_paragraph();
        }
        if self.in_code_block {
            self.flush_code_block();
        }
        if self.in_table {
            self.flush_table();
        }
        self.flush_footnotes();
    }

    fn assign_footnote_number(&mut self, label: &str) -> usize {
        if let Some(&n) = self.footnote_numbers.get(label) {
            return n;
        }
        self.footnote_defs.push(String::new());
        let n = self.footnote_defs.len();
        self.footnote_numbers.insert(label.to_string(), n);
        n
    }

    fn emit_footnote_reference(&mut self, label: &str) {
        let num = self.assign_footnote_number(label);
        let color = if self.style.grayscale_print {
            "000000".to_string()
        } else {
            strip_hex(&self.style.link_color)
        };
        let sz = pt_to_half_points((self.style.font_size_pt * 0.85).max(8.0));
        let xml = format!(
            r#"<w:r><w:rPr><w:b/><w:color w:val="{color}"/><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/><w:vertAlign w:val="superscript"/></w:rPr><w:t xml:space="preserve">[{num}]</w:t></w:r>"#
        );
        self.push_inline_xml(&xml);
    }

    fn flush_footnotes(&mut self) {
        if self.footnote_defs.iter().all(String::is_empty) {
            return;
        }
        self.emit_horizontal_rule();
        for definition in &self.footnote_defs {
            self.body.push_str(definition);
        }
    }

    fn begin_footnote(&mut self, label: &str) {
        if self.in_paragraph {
            self.flush_paragraph();
        }
        let num = self.assign_footnote_number(label);
        self.footnote_save_stack.push((num, std::mem::take(&mut self.body)));

        // A following paragraph continues this run; other blocks flush the
        // label as a separate paragraph before starting their own structure.
        self.begin_paragraph(None, None, None);
        let label_color = if self.style.grayscale_print {
            "000000".to_string()
        } else {
            strip_hex(&self.style.link_color)
        };
        let sz = pt_to_half_points((self.style.font_size_pt * 0.9).max(8.0));

        self.para_buf.push_str(&format!(
            r#"<w:r><w:rPr><w:b/><w:color w:val="{label_color}"/><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr><w:t xml:space="preserve">[{num}] </w:t></w:r>"#
        ));
    }

    fn emit_frontmatter_box(&mut self, yaml: &str) {
        let gray = self.style.grayscale_print;
        let border = if gray {
            "444444".to_string()
        } else {
            strip_hex(&self.style.code_border)
        };
        let bg = if gray { "F5F5F5" } else { "F6F8FA" };
        let title_color = if gray {
            "000000".to_string()
        } else {
            strip_hex(&self.style.blockquote_text)
        };
        let body_color = if gray {
            "000000".to_string()
        } else {
            strip_hex(&self.style.code_text)
        };
        let f = escape_xml(self.code_font);
        let sz = pt_to_half_points((self.style.font_size_pt * 0.85).max(8.0));

        let mut cell_paras = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="40"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="{title_color}"/><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr><w:t xml:space="preserve">Frontmatter</w:t></w:r></w:p>"#
        );
        for line in yaml.lines() {
            let clean = line.strip_suffix('\r').unwrap_or(line);
            let esc = escape_xml(clean);
            cell_paras.push_str(&format!(
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/><w:color w:val="{body_color}"/><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr><w:t xml:space="preserve">{esc}</w:t></w:r></w:p>"#
            ));
        }

        let w = self.content_width_twips;
        self.body.push_str(&format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="{w}" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:left w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:right w:val="single" w:sz="4" w:space="0" w:color="{border}"/></w:tblBorders><w:tblCellMar><w:top w:w="80" w:type="dxa"/><w:left w:w="140" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:right w:w="140" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{w}"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{bg}"/></w:tcPr>{cell_paras}</w:tc></w:tr></w:tbl>"#
        ));
    }

    fn emit_alert_title(&mut self, kind: AlertKind) {
        let color = if self.style.grayscale_print {
            "000000"
        } else {
            kind.border_hex()
        };
        let label = kind.label();
        self.begin_paragraph(None, None, None);
        self.para_buf.push_str(&format!(
            r#"<w:r><w:rPr><w:b/><w:color w:val="{color}"/></w:rPr><w:t xml:space="preserve">{label}</w:t></w:r>"#
        ));
        self.flush_paragraph();
    }

    fn handle_event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.handle_start(tag),
            Event::End(tag_end) => self.handle_end(tag_end),
            Event::Text(text) => self.handle_text(&text),
            Event::Code(code) | Event::InlineMath(code) => self.handle_inline_code(&code),
            Event::DisplayMath(text) => {
                // Cells, links and image descriptions collect inline content only.
                if self.in_table_cell || self.in_image || self.active_link.is_some() {
                    self.handle_inline_code(&text);
                } else {
                    if !self.para_buf.is_empty() {
                        self.flush_paragraph();
                    }
                    self.begin_paragraph(None, self.para_list, Some(Alignment::Center));
                    self.handle_inline_code(&text);
                    self.flush_paragraph();
                }
            }
            Event::TaskListMarker(checked) => {
                self.pending_task_prefix = Some(if checked { "☑ " } else { "☐ " });
            }
            Event::SoftBreak => {
                if self.in_code_block {
                    self.code_buf.push('\n');
                } else if self.in_image {
                    self.image_alt.push(' ');
                } else {
                    self.emit_run(" ", &self.run_style.clone());
                }
            }
            Event::HardBreak => {
                if self.in_code_block {
                    self.code_buf.push('\n');
                } else if !self.in_image {
                    self.push_inline_xml("<w:r><w:br/></w:r>");
                }
            }
            Event::Rule => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.emit_horizontal_rule();
            }
            Event::FootnoteReference(label) => {
                self.emit_footnote_reference(&label);
            }
            Event::Html(_) | Event::InlineHtml(_) => {}
        }
    }

    fn handle_start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                let lvl = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.heading_level = Some(lvl);
                self.begin_paragraph(
                    Some(match lvl {
                        1 => "Heading1",
                        2 => "Heading2",
                        3 => "Heading3",
                        4 => "Heading4",
                        5 => "Heading5",
                        _ => "Heading6",
                    }),
                    None,
                    None,
                );
            }
            Tag::Paragraph => {
                if !self.in_paragraph {
                    self.begin_paragraph(None, None, None);
                }
            }
            Tag::BlockQuote(_) => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.blockquote_depth += 1;
                self.blockquote_alert_stack.push(None);
            }
            Tag::FootnoteDefinition(label) => self.begin_footnote(&label),
            Tag::List(first_num) => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                let ilvl = self.list_stack.len().min(MAX_LIST_LEVEL);
                let num_id = match first_num {
                    None => 1,
                    Some(start) => {
                        let id = FIRST_CUSTOM_NUM_ID + self.list_starts.len();
                        self.list_starts.push((ilvl, start.clamp(1, i32::MAX as u64)));
                        id
                    }
                };
                self.list_stack.push(ListState { num_id, ilvl });
            }
            Tag::Item => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.para_list = self.list_stack.last().copied();
            }
            Tag::CodeBlock(kind) => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.in_code_block = true;
                self.code_buf.clear();
                self.code_lang = match kind {
                    CodeBlockKind::Fenced(info) => info.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
            }
            Tag::Table(alignments) => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.in_table = true;
                self.table_alignments = alignments;
                self.table_rows.clear();
            }
            Tag::TableHead => {
                self.in_table_head = true;
                self.current_row_cells.clear();
                self.current_cell_idx = 0;
            }
            Tag::TableRow => {
                self.in_table_row = true;
                self.current_row_cells.clear();
                self.current_cell_idx = 0;
            }
            Tag::TableCell => {
                self.in_table_cell = true;
                self.current_cell_buf.clear();
            }
            Tag::Strong => {
                self.bold_depth += 1;
                self.run_style.bold = true;
            }
            Tag::Emphasis => {
                self.italic_depth += 1;
                self.run_style.italic = true;
            }
            Tag::Strikethrough => {
                self.strike_depth += 1;
                self.run_style.strike = true;
            }
            Tag::Link { dest_url, .. } => {
                let url = dest_url.trim();
                if is_safe_hyperlink_url(url) {
                    let rid = self.register_hyperlink(url);
                    self.active_link = Some((rid, url.to_string()));
                    self.link_runs_buf.clear();
                    self.run_style.link = true;
                }
            }
            Tag::Image { dest_url, .. } => {
                self.in_image = true;
                self.image_src = dest_url.to_string();
                self.image_alt.clear();
            }
            _ => {}
        }
    }

    fn handle_end(&mut self, tag_end: TagEnd) {
        match tag_end {
            TagEnd::Heading(_) => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.heading_level = None;
            }
            TagEnd::Paragraph => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
            }
            TagEnd::BlockQuote(_) => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.blockquote_depth = self.blockquote_depth.saturating_sub(1);
                self.blockquote_alert_stack.pop();
            }
            TagEnd::FootnoteDefinition => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                if let Some((num, saved_body)) = self.footnote_save_stack.pop() {
                    self.footnote_defs[num - 1] = std::mem::replace(&mut self.body, saved_body);
                }
            }
            TagEnd::List(_) => {
                if self.in_paragraph {
                    self.flush_paragraph();
                }
                self.list_stack.pop();
            }
            TagEnd::Item => {
                if self.in_paragraph {
                    self.flush_paragraph();
                } else if self.pending_task_prefix.is_some() || self.para_list.is_some() {
                    self.begin_paragraph(None, self.para_list, None);
                    self.flush_paragraph();
                }
                self.para_list = None;
                self.pending_task_prefix = None;
            }
            TagEnd::CodeBlock => {
                if self.in_code_block {
                    self.flush_code_block();
                }
            }
            TagEnd::TableCell => {
                if self.in_table_cell {
                    self.in_table_cell = false;
                    let align = self
                        .table_alignments
                        .get(self.current_cell_idx)
                        .copied()
                        .unwrap_or(Alignment::None);
                    let inner_runs = std::mem::take(&mut self.current_cell_buf);
                    self.current_row_cells.push((inner_runs, align));
                    self.current_cell_idx += 1;
                }
            }
            TagEnd::TableHead => {
                if self.in_table_head {
                    self.in_table_head = false;
                    if !self.current_row_cells.is_empty() {
                        let cells = std::mem::take(&mut self.current_row_cells);
                        self.table_rows.push((true, cells));
                    }
                }
            }
            TagEnd::TableRow => {
                if self.in_table_row {
                    self.in_table_row = false;
                    if !self.current_row_cells.is_empty() {
                        let cells = std::mem::take(&mut self.current_row_cells);
                        self.table_rows.push((false, cells));
                    }
                }
            }
            TagEnd::Table => {
                if self.in_table {
                    self.flush_table();
                }
            }
            TagEnd::Strong => {
                self.bold_depth = self.bold_depth.saturating_sub(1);
                self.run_style.bold = self.bold_depth > 0;
            }
            TagEnd::Emphasis => {
                self.italic_depth = self.italic_depth.saturating_sub(1);
                self.run_style.italic = self.italic_depth > 0;
            }
            TagEnd::Strikethrough => {
                self.strike_depth = self.strike_depth.saturating_sub(1);
                self.run_style.strike = self.strike_depth > 0;
            }
            TagEnd::Link => {
                if let Some((rid, url)) = self.active_link.take() {
                    let mut inner = std::mem::take(&mut self.link_runs_buf);
                    if inner.is_empty() {
                        let rpr = self.build_run_rpr(&self.run_style);
                        let escaped = escape_xml(&url);
                        inner.push_str(&format!(
                            r#"<w:r>{rpr}<w:t xml:space="preserve">{escaped}</w:t></w:r>"#
                        ));
                    }
                    self.run_style.link = false;
                    let hyperlink = format!(
                        r#"<w:hyperlink r:id="{rid}" w:history="1">{inner}</w:hyperlink>"#,
                    );
                    self.push_inline_xml_direct(&hyperlink);
                }
            }
            TagEnd::Image => {
                if self.in_image {
                    self.in_image = false;
                    let src = std::mem::take(&mut self.image_src);
                    let alt = std::mem::take(&mut self.image_alt);
                    self.emit_image(&src, &alt);
                }
            }
            _ => {}
        }
    }

    fn handle_text(&mut self, text: &str) {
        if self.in_code_block {
            self.code_buf.push_str(text);
            return;
        }
        if self.in_image {
            self.image_alt.push_str(text);
            return;
        }
        if !self.in_table_cell && !self.in_paragraph {
            self.begin_paragraph(None, self.para_list, None);
        }
        let rs = self.run_style.clone();
        self.emit_run(text, &rs);
    }

    fn handle_inline_code(&mut self, code: &str) {
        if self.in_image {
            self.image_alt.push_str(code);
            return;
        }
        if !self.in_table_cell && !self.in_paragraph {
            self.begin_paragraph(None, self.para_list, None);
        }
        let mut rs = self.run_style.clone();
        rs.code = true;
        self.emit_run(code, &rs);
    }

    fn begin_paragraph(
        &mut self,
        style_id: Option<&'static str>,
        list: Option<ListState>,
        align: Option<Alignment>,
    ) {
        self.in_paragraph = true;
        self.para_buf.clear();
        self.para_style_id = style_id;
        if list.is_some() {
            self.para_list = list;
        }
        self.para_align = align;
    }

    fn push_inline_xml(&mut self, xml: &str) {
        if self.active_link.is_some() {
            self.link_runs_buf.push_str(xml);
        } else {
            self.push_inline_xml_direct(xml);
        }
    }

    fn push_inline_xml_direct(&mut self, xml: &str) {
        // Prefix the first complete inline element, never the contents of a hyperlink.
        self.emit_pending_task_prefix();
        self.append_inline_xml(xml);
    }

    fn emit_pending_task_prefix(&mut self) {
        if let Some(prefix) = self.pending_task_prefix.take() {
            let rpr = self.build_run_rpr(&RunStyle::default());
            self.append_inline_xml(&format!(
                r#"<w:r>{rpr}<w:t xml:space="preserve">{prefix}</w:t></w:r>"#
            ));
        }
    }

    fn append_inline_xml(&mut self, xml: &str) {
        if self.in_table_cell {
            self.current_cell_buf.push_str(xml);
        } else {
            if !self.in_paragraph {
                self.begin_paragraph(None, self.para_list, None);
            }
            self.para_buf.push_str(xml);
        }
    }

    fn emit_run(&mut self, text: &str, rs: &RunStyle) {
        if text.is_empty() {
            return;
        }
        let rpr = self.build_run_rpr(rs);
        let escaped = escape_xml(text);
        let run = format!(r#"<w:r>{rpr}<w:t xml:space="preserve">{escaped}</w:t></w:r>"#);
        self.push_inline_xml(&run);
    }

    fn build_run_rpr(&self, rs: &RunStyle) -> String {
        let mut parts = String::new();
        let gray = self.style.grayscale_print;

        if rs.code {
            let f = escape_xml(self.code_font);
            parts.push_str(&format!(
                r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/>"#
            ));
        }
        if rs.bold || self.in_table_head {
            parts.push_str("<w:b/>");
        }
        if rs.italic {
            parts.push_str("<w:i/>");
        }
        if rs.strike {
            parts.push_str("<w:strike/>");
        }
        if rs.link {
            let color = if gray {
                "000000".to_string()
            } else {
                strip_hex(&self.style.link_color)
            };
            parts.push_str(&format!(r#"<w:color w:val="{color}"/>"#));
        } else if rs.code {
            let color = if gray {
                "000000".to_string()
            } else {
                strip_hex(&self.style.code_text)
            };
            parts.push_str(&format!(r#"<w:color w:val="{color}"/>"#));
        }
        if rs.code {
            let half_pt = pt_to_half_points((self.style.font_size_pt * 0.92).max(8.0));
            parts.push_str(&format!(r#"<w:sz w:val="{half_pt}"/><w:szCs w:val="{half_pt}"/>"#));
        }
        if rs.link {
            parts.push_str(r#"<w:u w:val="single"/>"#);
        }
        if rs.code {
            let fill = if gray { "F5F5F5" } else { "F1F5F9" };
            parts.push_str(&format!(
                r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#
            ));
        }

        if parts.is_empty() {
            String::new()
        } else {
            format!("<w:rPr>{parts}</w:rPr>")
        }
    }

    fn flush_paragraph(&mut self) {
        self.in_paragraph = false;
        let inner = std::mem::take(&mut self.para_buf);
        let style_id = self.para_style_id.take();
        let list = self.para_list.take();
        let align = self.para_align.take();

        let mut ppr = String::new();
        if let Some(sid) = style_id {
            ppr.push_str(&format!(r#"<w:pStyle w:val="{sid}"/>"#));
        }
        if let Some(ListState { num_id, ilvl }) = list {
            ppr.push_str(&format!(
                r#"<w:numPr><w:ilvl w:val="{ilvl}"/><w:numId w:val="{num_id}"/></w:numPr>"#
            ));
        }
        if self.blockquote_depth > 0 {
            let active_alert = self.blockquote_alert_stack.last().copied().flatten();
            let (border_color, fill) = if self.style.grayscale_print {
                ("444444", "FFFFFF")
            } else if let Some(kind) = active_alert {
                (kind.border_hex(), kind.bg_hex())
            } else {
                ("3B82F6", "F8FAFC")
            };
            ppr.push_str(&format!(
                r#"<w:pBdr><w:left w:val="single" w:sz="18" w:space="10" w:color="{border_color}"/></w:pBdr>"#
            ));
            ppr.push_str(&format!(
                r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#
            ));
        }
        if self.heading_level.is_some() {
            ppr.push_str(r#"<w:spacing w:before="200" w:after="100"/>"#);
        } else if list.is_some() {
            let line = line_spacing_twips(self.style.font_size_pt, self.style.line_height);
            ppr.push_str(&format!(
                r#"<w:spacing w:before="20" w:after="40" w:line="{line}" w:lineRule="auto"/>"#
            ));
        } else {
            let line = line_spacing_twips(self.style.font_size_pt, self.style.line_height);
            ppr.push_str(&format!(
                r#"<w:spacing w:before="60" w:after="100" w:line="{line}" w:lineRule="auto"/>"#
            ));
        }
        if self.blockquote_depth > 0 && list.is_none() {
            let indent = (self.blockquote_depth as u32) * 420;
            ppr.push_str(&format!(r#"<w:ind w:left="{indent}"/>"#));
        }
        if let Some(a) = align {
            let jc = match a {
                Alignment::Center => Some("center"),
                Alignment::Right => Some("right"),
                Alignment::Left => Some("left"),
                Alignment::None => None,
            };
            if let Some(val) = jc {
                ppr.push_str(&format!(r#"<w:jc w:val="{val}"/>"#));
            }
        }

        let ppr_xml = if ppr.is_empty() {
            String::new()
        } else {
            format!("<w:pPr>{ppr}</w:pPr>")
        };
        self.body.push_str(&format!("<w:p>{ppr_xml}{inner}</w:p>"));
    }

    fn emit_horizontal_rule(&mut self) {
        let color = if self.style.grayscale_print {
            "444444"
        } else {
            "D0D7DE"
        };
        self.body.push_str(&format!(
            r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="4" w:color="{color}"/></w:pBdr><w:spacing w:before="120" w:after="120"/></w:pPr></w:p>"#
        ));
    }

    fn flush_code_block(&mut self) {
        self.in_code_block = false;
        let lang = std::mem::take(&mut self.code_lang);
        let raw_code = std::mem::take(&mut self.code_buf);
        if is_mermaid_fence(&lang) {
            let index = self.mermaid_block_index;
            self.mermaid_block_index += 1;
            let image = self
                .mermaid_pngs
                .get(index)
                .and_then(Option::as_deref)
                .and_then(|encoded| base64_decode(encoded).ok())
                .and_then(|bytes| self.register_image(bytes, true));
            if let Some(image) = image {
                self.begin_paragraph(None, self.para_list, Some(Alignment::Center));
                self.emit_drawing(image, "Mermaid");
                self.flush_paragraph();
                return;
            }
        }
        let trimmed = raw_code.strip_suffix('\n').unwrap_or(&raw_code);
        let gray = self.style.grayscale_print;
        let bg = if gray { "F5F5F5" } else { "F8FAFC" };
        let border = if gray {
            "444444".to_string()
        } else {
            strip_hex(&self.style.code_border)
        };
        let default_color = if gray {
            "000000".to_string()
        } else {
            strip_hex(&self.style.code_text)
        };
        let code_half_pt = pt_to_half_points((self.style.font_size_pt * 0.88).max(8.0));
        let f = escape_xml(self.code_font);

        let tokens = tokenize_code(&lang, trimmed);
        let lines = split_tokens_into_lines(tokens);

        let mut cell_paras = String::new();
        for line in lines {
            let mut runs = String::new();
            for (kind, text) in line {
                let (color, bold, italic) = syntax_tok_color(kind, gray, &default_color);
                let mut rpr = format!(
                    r#"<w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/>"#
                );
                if bold {
                    rpr.push_str("<w:b/>");
                }
                if italic {
                    rpr.push_str("<w:i/>");
                }
                rpr.push_str(&format!(
                    r#"<w:color w:val="{color}"/><w:sz w:val="{code_half_pt}"/><w:szCs w:val="{code_half_pt}"/>"#
                ));
                let esc = escape_xml(text);
                runs.push_str(&format!(
                    r#"<w:r><w:rPr>{rpr}</w:rPr><w:t xml:space="preserve">{esc}</w:t></w:r>"#
                ));
            }
            cell_paras.push_str(&format!(
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="260" w:lineRule="auto"/></w:pPr>{runs}</w:p>"#
            ));
        }

        if cell_paras.is_empty() {
            cell_paras.push_str("<w:p/>");
        }

        let w = self.content_width_twips;
        self.body.push_str(&format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="{w}" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:left w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:right w:val="single" w:sz="4" w:space="0" w:color="{border}"/></w:tblBorders><w:tblCellMar><w:top w:w="100" w:type="dxa"/><w:left w:w="140" w:type="dxa"/><w:bottom w:w="100" w:type="dxa"/><w:right w:w="140" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{w}"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{bg}"/></w:tcPr>{cell_paras}</w:tc></w:tr></w:tbl>"#
        ));
    }

    fn build_table_cell_xml(
        &self,
        inner_runs: String,
        is_header: bool,
        align: Alignment,
        col_w: u32,
    ) -> String {
        let jc = match align {
            Alignment::Center => r#"<w:jc w:val="center"/>"#,
            Alignment::Right => r#"<w:jc w:val="right"/>"#,
            _ => r#"<w:jc w:val="left"/>"#,
        };
        let shd = if is_header {
            let fill = if self.style.grayscale_print { "EEEEEE" } else { "F3F4F6" };
            format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#)
        } else {
            String::new()
        };
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="{col_w}" w:type="dxa"/>{shd}<w:tcMar><w:top w:w="60" w:type="dxa"/><w:left w:w="100" w:type="dxa"/><w:bottom w:w="60" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tcMar><w:vAlign w:val="center"/></w:tcPr><w:p><w:pPr><w:spacing w:before="20" w:after="20"/>{jc}</w:pPr>{inner_runs}</w:p></w:tc>"#
        )
    }

    fn flush_table(&mut self) {
        self.in_table = false;
        let rows = std::mem::take(&mut self.table_rows);
        if rows.is_empty() {
            return;
        }
        let col_count = rows
            .iter()
            .map(|(_, c)| c.len())
            .max()
            .unwrap_or(0)
            .max(self.table_alignments.len())
            .max(1);
        let col_w = (self.content_width_twips / col_count as u32).max(1);
        let mut grid_cols = String::new();
        for _ in 0..col_count {
            grid_cols.push_str(&format!(r#"<w:gridCol w:w="{col_w}"/>"#));
        }
        let border = if self.style.grayscale_print {
            "444444"
        } else {
            "D0D7DE"
        };
        let w = self.content_width_twips;
        let mut rows_xml = String::new();
        for (is_header, cells) in rows {
            let tr_pr = if is_header {
                "<w:trPr><w:tblHeader/></w:trPr>"
            } else {
                ""
            };
            let cell_len = cells.len();
            let mut row_cells = String::new();
            for (inner_runs, align) in cells {
                row_cells.push_str(&self.build_table_cell_xml(inner_runs, is_header, align, col_w));
            }
            for _ in cell_len..col_count {
                row_cells.push_str(&format!(
                    r#"<w:tc><w:tcPr><w:tcW w:w="{col_w}" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#
                ));
            }
            rows_xml.push_str(&format!("<w:tr>{tr_pr}{row_cells}</w:tr>"));
        }
        self.body.push_str(&format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="{w}" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:left w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:right w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="{border}"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="{border}"/></w:tblBorders></w:tblPr><w:tblGrid>{grid_cols}</w:tblGrid>{rows_xml}</w:tbl>"#
        ));
    }

    fn emit_image(&mut self, raw_src: &str, alt: &str) {
        if let Some(image) = self.register_or_get_image(raw_src) {
            self.emit_drawing(image, alt);
        } else {
            let label = if alt.trim().is_empty() {
                "[Image]".to_string()
            } else {
                format!("[Image: {}]", alt.trim())
            };
            self.emit_run(&label, &self.run_style.clone());
        }
    }

    fn emit_drawing(&mut self, (rel_id, width_px, height_px): (String, u32, u32), alt: &str) {
        let (cx, cy) = compute_image_emu(width_px, height_px, self.content_width_emu);
        let doc_id = self.next_drawing_id;
        self.next_drawing_id += 1;
        let name = escape_xml(if alt.trim().is_empty() {
            "image"
        } else {
            alt.trim()
        });
        let drawing = format!(
            r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="{doc_id}" name="{name}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{doc_id}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rel_id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        );
        self.push_inline_xml(&drawing);
    }

    fn build_document_rels_xml(&self) -> String {
        let mut out = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#,
        );
        for rel in &self.rels {
            let target = escape_xml(&rel.target);
            if rel.external {
                out.push_str(&format!(
                    "\n  <Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\" TargetMode=\"External\"/>",
                    rel.id, rel.rel_type, target
                ));
            } else {
                out.push_str(&format!(
                    "\n  <Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"/>",
                    rel.id, rel.rel_type, target
                ));
            }
        }
        out.push_str("\n</Relationships>\n");
        out
    }

    fn build_document_xml(&self) -> String {
        let m = self.margin_twips;
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
  <w:body>
    {}
    <w:sectPr>
      <w:pgSz w:w="{A4_WIDTH_TWIPS}" w:h="{A4_HEIGHT_TWIPS}"/>
      <w:pgMar w:top="{m}" w:right="{m}" w:bottom="{m}" w:left="{m}" w:header="708" w:footer="708" w:gutter="0"/>
    </w:sectPr>
  </w:body>
</w:document>
"#,
            self.body
        )
    }
}

fn build_content_types_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Default Extension="jpg" ContentType="image/jpeg"/>
  <Default Extension="jpeg" ContentType="image/jpeg"/>
  <Default Extension="gif" ContentType="image/gif"/>
  <Default Extension="webp" ContentType="image/webp"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>
</Types>
"#
}

fn build_root_rels_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>
"#
}

fn build_styles_xml(style: &ExportStyle, body_font: &str) -> String {
    let f = escape_xml(body_font);
    let body_sz = pt_to_half_points(style.font_size_pt);
    let text_color = if style.grayscale_print {
        "000000".to_string()
    } else {
        strip_hex(&style.text_color)
    };
    let line = line_spacing_twips(style.font_size_pt, style.line_height);

    let headings = [
        (1, &style.headings.h1),
        (2, &style.headings.h2),
        (3, &style.headings.h3),
        (4, &style.headings.h4),
        (5, &style.headings.h5),
        (6, &style.headings.h6),
    ];

    let mut heading_styles = String::new();
    for (lvl, hs) in headings {
        let sz = pt_to_half_points(hs.size_pt);
        let color = if style.grayscale_print {
            "000000".to_string()
        } else {
            strip_hex(&hs.color)
        };
        let outline_lvl = lvl - 1;
        heading_styles.push_str(&format!(
            r#"
  <w:style w:type="paragraph" w:styleId="Heading{lvl}">
    <w:name w:val="heading {lvl}"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:qFormat/>
    <w:pPr>
      <w:keepNext/>
      <w:spacing w:before="200" w:after="80"/>
      <w:outlineLvl w:val="{outline_lvl}"/>
    </w:pPr>
    <w:rPr>
      <w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/>
      <w:b/>
      <w:color w:val="{color}"/>
      <w:sz w:val="{sz}"/>
      <w:szCs w:val="{sz}"/>
    </w:rPr>
  </w:style>"#
        ));
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/>
        <w:color w:val="{text_color}"/>
        <w:sz w:val="{body_sz}"/>
        <w:szCs w:val="{body_sz}"/>
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr>
        <w:spacing w:after="100" w:line="{line}" w:lineRule="auto"/>
      </w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:qFormat/>
    <w:rPr>
      <w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/>
      <w:color w:val="{text_color}"/>
      <w:sz w:val="{body_sz}"/>
      <w:szCs w:val="{body_sz}"/>
    </w:rPr>
  </w:style>{heading_styles}
</w:styles>
"#
    )
}

fn build_numbering_xml(starts: &[(usize, u64)]) -> String {
    let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
"#);
    for abstract_id in 0..=1 {
        xml.push_str(&format!(r#"<w:abstractNum w:abstractNumId="{abstract_id}">"#));
        for ilvl in 0..=MAX_LIST_LEVEL {
            let (fmt, text) = if abstract_id == 0 {
                ("bullet", ["•", "◦", "▪"][ilvl % 3].to_owned())
            } else {
                (["decimal", "lowerLetter", "lowerRoman"][ilvl % 3], format!("%{}.", ilvl + 1))
            };
            let left = 720 * (ilvl + 1);
            xml.push_str(&format!(r#"
    <w:lvl w:ilvl="{ilvl}">
      <w:start w:val="1"/>
      <w:numFmt w:val="{fmt}"/>
      <w:lvlText w:val="{text}"/>
      <w:lvlJc w:val="left"/>
      <w:pPr><w:ind w:left="{left}" w:hanging="360"/></w:pPr>
    </w:lvl>"#));
        }
        xml.push_str("</w:abstractNum>\n");
    }
    xml.push_str(r#"
  <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
"#);
    for (index, (ilvl, start)) in starts.iter().enumerate() {
        let id = FIRST_CUSTOM_NUM_ID + index;
        xml.push_str(&format!(
            r#"<w:num w:numId="{id}"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="{ilvl}"><w:startOverride w:val="{start}"/></w:lvlOverride></w:num>"#
        ));
    }
    xml.push_str("</w:numbering>\n");
    xml
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::export::{default_print_bw_style, default_screen_color_style};
    use std::io::Read;
    use std::sync::atomic::{AtomicU64, Ordering};
    use zip::ZipArchive;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "leafmark-docx-test-{label}-{}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    const VALID_PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // signature
        0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R', // IHDR
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1x1
        0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53, 0xDE,
    ];

    fn read_zip_text(archive: &mut ZipArchive<Cursor<Vec<u8>>>, name: &str) -> String {
        let mut entry = archive.by_name(name).unwrap_or_else(|e| panic!("missing {name}: {e}"));
        let mut s = String::new();
        entry.read_to_string(&mut s).expect("read zip text");
        s
    }

    fn list_xml(markdown: &str) -> (String, String) {
        let bytes = build_docx_bytes(markdown, &default_screen_color_style(), None).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        (
            read_zip_text(&mut archive, "word/numbering.xml"),
            read_zip_text(&mut archive, "word/document.xml"),
        )
    }

    #[test]
    fn ordered_start_applies_to_both_items() {
        let (nums, doc) = list_xml("7. Step seven\n8. Step eight");
        assert!(nums.contains(concat!(
            r#"<w:num w:numId="3"><w:abstractNumId w:val="1"/>"#,
            r#"<w:lvlOverride w:ilvl="0"><w:startOverride w:val="7"/></w:lvlOverride>"#
        )));
        assert_eq!(doc.matches(r#"<w:ilvl w:val="0"/><w:numId w:val="3"/>"#).count(), 2);
    }

    #[test]
    fn nested_ordered_start_restores_outer_numbering() {
        let (nums, doc) = list_xml("7. Outer\n\n   3. Inner\n\n8. Next");
        for (id, level, start) in [(3, 0, 7), (4, 1, 3)] {
            assert!(nums.contains(&format!(
                r#"<w:num w:numId="{id}"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="{level}"><w:startOverride w:val="{start}"/></w:lvlOverride>"#
            )));
        }
        let outer = r#"<w:ilvl w:val="0"/><w:numId w:val="3"/>"#;
        let inner = r#"<w:ilvl w:val="1"/><w:numId w:val="4"/>"#;
        let (before, after) = doc.split_once(inner).expect("nested numbering");
        assert!(before.contains(outer) && after.contains(outer));
    }

    #[test]
    fn sibling_ordered_lists_restart_without_resetting_the_parent() {
        let (nums, doc) = list_xml(
            "7. First group\n   1. Alpha\n   2. Beta\n8. Second group\n   1. Gamma",
        );
        let mut paragraphs = doc.split("<w:p>").skip(1);
        for (text, level, id) in [
            ("First group", 0, 3),
            ("Alpha", 1, 4),
            ("Beta", 1, 4),
            ("Second group", 0, 3),
            ("Gamma", 1, 5),
        ] {
            let paragraph = paragraphs.next().expect(text);
            assert!(paragraph.contains(text));
            assert!(
                paragraph.contains(&format!(r#"<w:ilvl w:val="{level}"/><w:numId w:val="{id}"/>"#)),
                "{text}: {paragraph}"
            );
        }
        for (id, level, start) in [(3, 0, 7), (4, 1, 1), (5, 1, 1)] {
            assert!(nums.contains(&format!(
                r#"<w:num w:numId="{id}"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="{level}"><w:startOverride w:val="{start}"/></w:lvlOverride>"#
            )));
        }
    }

    #[test]
    fn deep_zero_start_uses_last_defined_level_and_positive_start() {
        let (nums, doc) = list_xml(&format!("{}0. Deep", "- ".repeat(10)));
        assert!(nums.contains(r#"<w:lvlText w:val="%9."/>"#));
        assert!(nums.contains(r#"<w:lvlOverride w:ilvl="8"><w:startOverride w:val="1"/></w:lvlOverride>"#));
        assert!(doc.contains(r#"<w:ilvl w:val="8"/><w:numId w:val="3"/>"#));
    }

    #[test]
    fn builds_full_gfm_docx_with_safe_media_and_blocks_traversal_and_xss() {
        let dir = TempDir::new("full");
        let assets = dir.path.join("assets");
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("ok.png"), VALID_PNG_1X1).unwrap();

        let outside = TempDir::new("outside");
        fs::write(outside.path.join("secret.png"), VALID_PNG_1X1).unwrap();

        let md = concat!(
            "# Heading 1\n",
            "## Heading 2\n",
            "### Heading 3\n",
            "#### Heading 4\n",
            "##### Heading 5\n",
            "###### Heading 6\n\n",
            "Paragraph with **bold**, *italic*, ~~strike~~, `code`, ",
            "[Safe](https://example.com), [Evil](javascript:alert(1)), ",
            "and bad ctrl \u{0000}\u{0008} chars.\n\n",
            "- bullet 1\n",
            "  - bullet 2\n",
            "    - bullet 3\n",
            "- [ ] todo\n",
            "- [x] done\n\n",
            "1. ordered 1\n",
            "   1. ordered 2\n\n",
            "> Quoted line\n\n",
            "```rust\n",
            "fn main() {\n",
            "    let x = 42;\n",
            "}\n",
            "```\n\n",
            "| Left | Center | Right |\n",
            "| :--- | :---: | ---: |\n",
            "| a | | c |\n\n",
            "---\n\n",
            "![local](assets/ok.png)\n",
            "![traversal](../secret.png)\n",
            "![remote](https://example.com/pic.png)\n",
        );

        let style = default_screen_color_style();
        let bytes = build_docx_bytes(md, &style, Some(&dir.path)).expect("build docx");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("open docx zip");

        for required in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
            "word/numbering.xml",
            "word/document.xml",
            "word/media/image1.png",
        ] {
            assert!(archive.by_name(required).is_ok(), "missing {required}");
        }
        assert!(archive.by_name("word/media/image2.png").is_err());

        let doc_rels = read_zip_text(&mut archive, "word/_rels/document.xml.rels");
        assert!(doc_rels.contains("https://example.com"));
        assert!(!doc_rels.contains("javascript:"));
        assert!(doc_rels.contains("media/image1.png"));

        let doc_xml = read_zip_text(&mut archive, "word/document.xml");
        for lvl in 1..=6 {
            assert!(doc_xml.contains(&format!(r#"w:val="Heading{lvl}""#)));
        }
        assert!(doc_xml.contains("<w:b/>"));
        assert!(doc_xml.contains("<w:i/>"));
        assert!(doc_xml.contains("<w:strike/>"));
        assert!(doc_xml.contains("☐ "));
        assert!(doc_xml.contains("☑ "));
        assert!(doc_xml.contains("B91C1C")); // rust keyword highlight in color mode
        assert!(doc_xml.contains("<w:tblHeader/>"));
        assert!(doc_xml.contains(r#"w:val="center""#));
        assert!(doc_xml.contains(r#"w:val="right""#));
        assert!(!doc_xml.contains("<w:tc/>"));
        assert!(doc_xml.contains("[Image: traversal]"));
        assert!(doc_xml.contains("[Image: remote]"));
        assert!(!doc_xml.contains('\u{0000}'));
        assert!(!doc_xml.contains('\u{0008}'));
        assert!(doc_xml.contains(r#"w:w="11906" w:h="16838""#));
    }

    #[test]
    fn docx_image_only_task_preserves_checkbox() {
        let dir = TempDir::new("tasks");
        for name in ["a.png", "b.png"] {
            fs::write(dir.path.join(name), VALID_PNG_1X1).unwrap();
        }
        let bytes = build_docx_bytes(
            "- [x] ![Done](a.png)\n- [ ] ![Todo](b.png)",
            &default_screen_color_style(),
            Some(&dir.path),
        )
        .unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let xml = read_zip_text(&mut archive, "word/document.xml");
        let mut paragraphs = xml.split("<w:p>").skip(1);
        for prefix in ["☑ ", "☐ "] {
            let paragraph = paragraphs.next().unwrap();
            let (before, _) = paragraph.split_once("<w:drawing>").unwrap();
            assert!(before.contains(prefix));
            assert_eq!(xml.matches(prefix).count(), 1);
        }
    }

    #[test]
    fn exports_escaped_inline_and_centered_display_math() {
        let bytes = build_docx_bytes(
            "Before $a<&>b$ after\n\n$$x<&>y$$\n\nEnd",
            &default_screen_color_style(),
            None,
        )
        .expect("build math docx");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("open zip");
        let xml = read_zip_text(&mut archive, "word/document.xml");
        let paragraphs: Vec<_> = xml.split("<w:p>").skip(1).collect();
        assert_eq!(paragraphs.len(), 3);
        assert!(paragraphs[0].contains("Before ") && paragraphs[0].contains(" after"));
        assert!(paragraphs[0].contains(">a&lt;&amp;&gt;b</w:t>"));
        assert!(paragraphs[0].contains("<w:rFonts "));
        assert!(paragraphs[1].contains(r#"<w:jc w:val="center"/>"#));
        assert!(paragraphs[1].contains(">x&lt;&amp;&gt;y</w:t>"));
        assert!(paragraphs[2].contains(">End</w:t>"));
    }

    #[test]
    fn grayscale_mode_strips_color_headings_and_code_highlights() {
        let md = "# Title\n\n```rust\nlet a = 1;\n```\n\n[link](https://example.com)\n";
        let style = default_print_bw_style();
        let bytes = build_docx_bytes(md, &style, None).expect("build grayscale docx");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("open zip");

        let styles_xml = read_zip_text(&mut archive, "word/styles.xml");
        assert!(!styles_xml.contains("1D4ED8"));
        assert!(!styles_xml.contains("2563EB"));
        assert!(styles_xml.contains(r#"w:val="000000""#));

        let doc_xml = read_zip_text(&mut archive, "word/document.xml");
        assert!(!doc_xml.contains("B91C1C"));
        assert!(!doc_xml.contains("1D4ED8"));
    }

    #[test]
    fn parses_png_gif_jpeg_webp_dimensions_and_exports_atomically() {
        assert_eq!(parse_image_dimensions(VALID_PNG_1X1), Some((1, 1)));
        assert_eq!(
            parse_image_dimensions(b"GIF89a\x20\x00\x10\x00\x00\x00\x00;"),
            Some((32, 16))
        );
        let dir = TempDir::new("atomic");
        let out_path = dir.path.join("nested").join("output.docx");
        export_markdown_to_docx("# Hi\n", &default_screen_color_style(), &out_path, None, false)
            .expect("atomic export");
        assert!(out_path.is_file());
        let data = fs::read(&out_path).unwrap();
        assert!(ZipArchive::new(Cursor::new(data)).is_ok());
    }

    #[test]
    fn enforces_ooxml_element_order_tblgrid_and_security_filters() {
        let md = concat!(
            "> - item\n\n",
            "[`code`](https://example.com)\n\n",
            "[](https://example.com/empty)\n\n",
            "[space](https://example.com/a b)\n\n",
            "| `col` | col2 |\n",
            "| --- | --- |\n",
            "| only_one |\n\n",
            "```rust\n",
            "let x = 1;\n",
            "```\n\n",
            "bad\u{FFFE}and\u{FFFF}end\n",
        );

        let style = default_screen_color_style();
        let bytes = build_docx_bytes(md, &style, None).expect("build docx");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("open zip");

        let doc_rels = read_zip_text(&mut archive, "word/_rels/document.xml.rels");
        assert!(doc_rels.contains("https://example.com/empty"));
        assert!(!doc_rels.contains("https://example.com/a b"));
        assert!(!is_safe_hyperlink_url("https://example.com/a b"));
        assert!(!is_safe_hyperlink_url("https://example.com/a\nb"));
        assert!(!is_safe_hyperlink_url("https://example.com/\u{0000}x"));

        let doc_xml = read_zip_text(&mut archive, "word/document.xml");

        // P0-1: tblGrid and tcW present for both table and code block
        assert!(doc_xml.contains("<w:tblGrid><w:gridCol w:w="));
        assert_eq!(doc_xml.matches("<w:tblGrid>").count(), 2);
        assert!(doc_xml.contains(r#"<w:tcPr><w:tcW w:w="#));
        assert!(doc_xml.contains(r#"w:type="dxa"/>"#));

        // P0-1: flush_table pads short rows directly to col_count
        let mut pad_builder = DocxBuilder::new(&style, DEFAULT_CODE_FONT, None);
        pad_builder.table_alignments = vec![Alignment::Left, Alignment::Right];
        pad_builder.table_rows = vec![
            (true, vec![("h1".to_string(), Alignment::Left), ("h2".to_string(), Alignment::Right)]),
            (false, vec![("c1".to_string(), Alignment::Left)]),
        ];
        pad_builder.flush_table();
        assert!(pad_builder.body.contains(r#"w:type="dxa"/></w:tcPr><w:p/></w:tc>"#));

        // P0-2: `> - item` has numPr before pBdr
        let num_pr_pos = doc_xml.find("<w:numPr>").expect("numPr");
        let p_bdr_pos = doc_xml.find("<w:pBdr>").expect("pBdr");
        assert!(num_pr_pos < p_bdr_pos, "numPr must precede pBdr in CT_PPr");

        // P0-2: [`code`](https://example.com) has u before shd
        let u_pos = doc_xml.find(r#"<w:u w:val="single"/>"#).expect("underline");
        let shd_after_u = doc_xml[u_pos..].find("<w:shd ").expect("shd after u");
        assert!(shd_after_u > 0, "u must precede shd in CT_RPr");

        // P0-2: | `col` | has rFonts before b
        let col_idx = doc_xml.find(">col<").expect("header col text");
        let header_run_start = doc_xml[..col_idx].rfind("<w:r><w:rPr>").expect("header run rPr");
        let header_rpr = &doc_xml[header_run_start..col_idx];
        let rfonts_pos = header_rpr.find("<w:rFonts ").expect("rFonts in header code run");
        let bold_pos = header_rpr.find("<w:b/>").expect("b in header code run");
        assert!(rfonts_pos < bold_pos, "rFonts must precede b in CT_RPr");

        // Nit-2: empty link uses URL as display text
        assert!(doc_xml.contains(">https://example.com/empty</w:t></w:r></w:hyperlink>"));

        // P1-2: U+FFFE and U+FFFF stripped
        assert!(!doc_xml.contains('\u{FFFE}'));
        assert!(!doc_xml.contains('\u{FFFF}'));
        assert!(doc_xml.contains("badandend"));
    }

    const PNG_1X1_BASE64: &str = concat!(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1Pe",
        "AAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC"
    );

    #[test]
    fn docx_embeds_rendered_mermaid_png_and_falls_back_on_none_or_invalid() {
        let markdown = concat!(
            "```mermaid\nmissing\n```\n\n",
            "```mermaid\nbadbase64\n```\n\n",
            "```mermaid\nnotpng\n```\n\n",
            "```mermaidish\nordinary\n```\n\n",
            "```MeRmAiD extra\nflowchart TD\n```\n\n",
            "```mermaid\nunpaired\n```\n",
        );
        let pngs = [
            None,
            Some("!!!!".into()),
            Some("R0lGODlhAQABAA==".into()), // GIF header with valid dimensions
            Some(PNG_1X1_BASE64.into()),
        ];
        let style = default_screen_color_style();
        let bytes = build_docx_bytes_with_mermaid(markdown, &style, None, &pngs).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let doc = read_zip_text(&mut archive, "word/document.xml");
        assert_eq!(doc.matches("<w:drawing>").count(), 1);
        assert!(doc.contains(r#"<w:jc w:val="center"/>"#));
        assert!(!doc.contains("flowchart"));
        for source in ["missing", "badbase64", "notpng", "ordinary", "unpaired"] {
            assert!(doc.contains(source), "{source}");
        }
        let rels = read_zip_text(&mut archive, "word/_rels/document.xml.rels");
        assert!(rels.contains(r#"Target="media/image1.png""#));
        let mut media = Vec::new();
        archive
            .by_name("word/media/image1.png")
            .unwrap()
            .read_to_end(&mut media)
            .unwrap();
        assert_eq!(media, base64_decode(PNG_1X1_BASE64).unwrap());
    }

    #[test]
    fn enforces_total_media_bytes_limit() {
        let style = default_screen_color_style();
        let mut builder = DocxBuilder::new(&style, DEFAULT_CODE_FONT, None);
        builder.total_media_bytes = MAX_DOCX_TOTAL_MEDIA_BYTES;
        let dir = TempDir::new("media-limit");
        fs::write(dir.path.join("a.png"), VALID_PNG_1X1).unwrap();
        builder.base_dir = Some(&dir.path);
        assert!(builder.register_or_get_image("a.png").is_none());
        let pngs = [Some(PNG_1X1_BASE64.into())];
        builder.mermaid_pngs = &pngs;
        builder.render_markdown("```mermaid\nfallback\n```");
        assert!(builder.body.contains("fallback"));
        assert!(builder.media_items.is_empty());
    }

    #[test]
    fn code_block_highlights_directly_from_tokenize_code() {
        let md = concat!(
            "```rust\n",
            "const MAX_SIZE: usize = 42;\n",
            "let s = r#\"<tag>&amp;\"#;\n",
            "/* outer /* inner */ end */\n",
            "let v: MyStruct = Foo;\n",
            "```\n",
        );
        let style = default_screen_color_style();
        let bytes = build_docx_bytes(md, &style, None).expect("build docx");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("open zip");
        let doc_xml = read_zip_text(&mut archive, "word/document.xml");

        // MAX_SIZE must use default code color (111827), NOT Type color (B45309)
        assert!(doc_xml.contains(r#"<w:color w:val="111827"/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">MAX_SIZE</w:t>"#));
        // MyStruct IS PascalCase so it uses Type color (B45309)
        assert!(doc_xml.contains(r#"<w:color w:val="B45309"/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">MyStruct</w:t>"#));
        // Raw string is XML-escaped and colored as string (065F46)
        assert!(doc_xml.contains(r#"<w:color w:val="065F46"/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">r#&quot;&lt;tag&gt;&amp;amp;&quot;#</w:t>"#));
        // Nested comment kept as single italic comment run (6B7280)
        assert!(doc_xml.contains(r#"<w:i/><w:color w:val="6B7280"/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr><w:t xml:space="preserve">/* outer /* inner */ end */</w:t>"#));
    }

    #[test]
    fn footnotes_follow_first_reference_then_unreferenced_source_order() {
        let md = concat!(
            "[^zulu]: Unused Z\n\n",
            "[^beta]: Second\n\n",
            "See[^alpha] again[^alpha] then[^beta].\n\n",
            "[^alpha]: First\n\n",
            "[^apple]: Unused A\n\n",
            "[^mid]: Unused M\n",
        );
        let style = default_screen_color_style();
        let mut doc = DocxBuilder::new(&style, "Mono", None);
        doc.render_markdown(md);
        let texts: Vec<_> = doc.body.split("<w:t xml:space=\"preserve\">")
            .skip(1)
            .map(|s| s.split_once("</w:t>").unwrap().0)
            .collect();
        assert_eq!(texts, [
            "See", "[1]", " again", "[1]", " then", "[2]", ".",
            "[1] ", "First", "[2] ", "Second", "[3] ", "Unused Z",
            "[4] ", "Unused A", "[5] ", "Unused M",
        ]);
    }

    #[test]
    fn footnote_labels_precede_code_and_table_outside_cells() {
        let md = concat!(
            "See[^code] and [^table].\n\n",
            "[^code]:\n    ```\n    example\n    ```\n\n",
            "[^table]:\n    | Head |\n    | ---- |\n    | Cell |\n",
        );
        let style = default_screen_color_style();
        let mut doc = DocxBuilder::new(&style, "Mono", None);
        doc.render_markdown(md);
        for (n, content) in [(1, "example"), (2, "Cell")] {
            let prefix = format!(">[{n}] </w:t></w:r></w:p><w:tbl>");
            let (_, table) = doc.body.split_once(&prefix).expect("label before table");
            assert!(table.split_once("</w:tbl>").unwrap().0.contains(content));
        }
    }

    #[test]
    fn escapes_xml_in_frontmatter_and_footnotes() {
        let md = "---\ntitle: <&> \"' \n---\nSee[^a&b].\n\n[^a&b]: `a<&>\"'`";
        let style = default_screen_color_style();
        let mut doc = DocxBuilder::new(&style, "Mono", None);
        doc.render_markdown(md);
        assert!(doc.body.contains("title: &lt;&amp;&gt; &quot;&apos;"));
        assert!(doc.body.contains(">a&lt;&amp;&gt;&quot;&apos;</w:t>"));
        assert!(doc.body.contains(">[1] </w:t>"));
        assert!(!doc.body.contains("a&b"));
    }

    #[test]
    fn docx_renders_footnotes_frontmatter_and_gfm_alerts() {
        let md = concat!(
            "---\n",
            "title: Report\n",
            "author: Coder\n",
            "---\n\n",
            "See note[^1] and second[^two].\n\n",
            "> [!NOTE]\n",
            "> Note body text.\n\n",
            "> [!WARNING]\n",
            "> Warning body text.\n\n",
            "> [!TIP]\n> Hint.\n\n",
            "> [!IMPORTANT]\n> Key point.\n\n",
            "> [!CAUTION]\n> Danger.\n\n",
            "[^1]: First footnote body.\n",
            "[^two]: Second footnote body.\n",
        );

        let style = default_screen_color_style();
        let bytes = build_docx_bytes(md, &style, None).expect("build docx");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("open zip");
        let doc_xml = read_zip_text(&mut archive, "word/document.xml");

        // Frontmatter metadata box
        assert!(doc_xml.contains("Frontmatter"), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("title: Report"), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("author: Coder"), "doc_xml:\n{doc_xml}");

        // Alerts: semantic titles & colors, no literal [!NOTE] / [!WARNING]
        assert!(!doc_xml.contains("[!NOTE]"), "doc_xml:\n{doc_xml}");
        assert!(!doc_xml.contains("[!WARNING]"), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains(">Note<"), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("Note body text."), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains(">Warning<"), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("Warning body text."), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("0969DA"), "expected NOTE blue border in doc_xml");
        assert!(doc_xml.contains("9A6700"), "expected WARNING amber border in doc_xml");
        for (title, color, body) in [
            ("Tip", "1A7F37", "Hint."),
            ("Important", "8250DF", "Key point."),
            ("Caution", "CF222E", "Danger."),
        ] {
            assert!(doc_xml.contains(&format!(">{title}</w:t>")));
            assert!(doc_xml.contains(&format!("w:color=\"{color}\"")));
            assert!(doc_xml.contains(body));
        }
        assert!(!doc_xml.contains("[!"));

        // Footnotes: superscript refs and end-of-document definitions
        assert!(doc_xml.contains(r#"<w:vertAlign w:val="superscript"/>"#), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("[1]"), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("[2]"), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("First footnote body."), "doc_xml:\n{doc_xml}");
        assert!(doc_xml.contains("Second footnote body."), "doc_xml:\n{doc_xml}");
    }
}
