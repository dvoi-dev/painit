//! Exports a Markdown note as a paginated PDF.
//!
//! The export is self-contained: it lays Markdown blocks out as text with the
//! PDF standard Helvetica and Courier faces, then writes the PDF objects and
//! cross-reference table directly. Text those faces cannot write embeds the
//! bundled Inter face. No image codecs or external tools are needed, which
//! keeps exports deterministic.
//!
//! `app.json`'s `pdfExportSettings` selects the paper size, orientation,
//! margins, and whether the note name is printed. `downscalePercent` applies to
//! images; the text export currently omits image pixels and prints an embed
//! label instead.

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    clippy::suboptimal_flops,
    reason = "PDF layout uses point coordinates and indexes its own buffers"
)]

mod fonts;
mod inline;
mod metrics;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;

use crate::settings::PdfExportSettings;

use fonts::{Font, Glyph};
use inline::parse_inline;

/// Default paper size when `pdfExportSettings` leaves it unset.
pub const DEFAULT_PAGE_SIZE: &str = "A4";

/// An exported note and what could not be written into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfExport {
    /// The PDF file.
    pub bytes: Vec<u8>,
    /// Characters no font has a glyph for; the file shows `?` for each.
    pub lost_characters: BTreeSet<char>,
}

/// Exports `markdown` with note name `title` as PDF bytes.
#[must_use]
pub fn export_note_pdf(
    title: &str,
    markdown: &str,
    settings: Option<&PdfExportSettings>,
) -> Vec<u8> {
    export_note_pdf_with_report(title, markdown, settings).bytes
}

/// Exports like [`export_note_pdf`] and reports the characters that were lost.
#[must_use]
pub fn export_note_pdf_with_report(
    title: &str,
    markdown: &str,
    settings: Option<&PdfExportSettings>,
) -> PdfExport {
    let layout = Layout::from_settings(settings);
    let lines = parse_markdown(markdown);
    let pages = paginate(&layout, title, &lines);
    PdfExport {
        bytes: build_pdf(&layout, &pages),
        lost_characters: pages.iter().flat_map(|page| page.lost.clone()).collect(),
    }
}

#[derive(Debug, Clone, Copy)]
struct Layout {
    width: f32,
    height: f32,
    margin: f32,
    include_name: bool,
    footer_height: f32,
}

impl Layout {
    fn from_settings(settings: Option<&PdfExportSettings>) -> Self {
        let page_size = settings
            .and_then(|value| value.page_size.as_deref())
            .unwrap_or(DEFAULT_PAGE_SIZE);
        let landscape = settings.and_then(|value| value.landscape).unwrap_or(false);
        let (width, height) = page_size_points(page_size, landscape);
        let raw_margin = settings
            .and_then(|value| value.margin.as_deref())
            .unwrap_or("1");
        let margin = margin_points(raw_margin, width.min(height));
        Self {
            width,
            height,
            margin,
            include_name: settings
                .and_then(|value| value.include_name)
                .unwrap_or(true),
            footer_height: 18.0,
        }
    }

    const fn content_width(&self) -> f32 {
        self.width - 2.0 * self.margin
    }

    const fn top(&self) -> f32 {
        self.height - self.margin
    }

    const fn bottom(&self) -> f32 {
        self.margin + self.footer_height
    }
}

fn page_size_points(name: &str, landscape: bool) -> (f32, f32) {
    let key = name.trim().to_ascii_uppercase();
    let (width, height) = match key.as_str() {
        "A3" => (841.89, 1190.55),
        "A5" => (419.53, 595.28),
        "LETTER" => (612.0, 792.0),
        "LEGAL" => (612.0, 1008.0),
        "TABLOID" => (792.0, 1224.0),
        _ => (595.28, 841.89),
    };
    if landscape {
        (height, width)
    } else {
        (width, height)
    }
}

fn margin_points(raw: &str, shortest_side: f32) -> f32 {
    let trimmed = raw.trim();
    let inches = match trimmed.to_ascii_lowercase().as_str() {
        "none" | "minimal" | "0" => 0.0,
        "default" | "" => 1.0,
        "maximum" | "2" => 2.0,
        other => other.parse::<f32>().unwrap_or(1.0),
    };
    let points = inches.clamp(0.0, 3.0) * 72.0;
    points.min(shortest_side / 3.0).max(0.0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    text: String,
    font: Font,
}

#[derive(Debug, Clone)]
struct Line {
    runs: Vec<Run>,
    size: f32,
    indent: f32,
    space_before: f32,
    code: bool,
    rule: bool,
}

impl Line {
    const fn text(runs: Vec<Run>, size: f32, indent: f32, space_before: f32) -> Self {
        Self {
            runs,
            size,
            indent,
            space_before,
            code: false,
            rule: false,
        }
    }

    const fn rule(space_before: f32) -> Self {
        Self {
            runs: Vec::new(),
            size: 10.0,
            indent: 0.0,
            space_before,
            code: false,
            rule: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Page {
    ops: String,
    /// Glyphs of the embedded face this page draws, with their characters.
    glyphs: BTreeMap<u16, char>,
    lost: BTreeSet<char>,
}

fn parse_markdown(markdown: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let body = inline::strip_comments(crate::frontmatter::split_document(&normalized).body);
    let mut fence: Option<(char, usize, usize)> = None;
    let mut pending_space = 0.0_f32;
    for raw in body.lines() {
        let raw = expand_tabs(raw);
        let raw = raw.as_str();
        let (quote_depth, content) = inline::strip_quote_prefix(raw);
        let trimmed = content.trim_start();
        let quote_indent = 14.0 * quote_depth as f32;
        if let Some((marker, length, fence_depth)) = fence {
            if quote_depth < fence_depth {
                fence = None;
            } else {
                if quote_depth == fence_depth && inline::closes_fence(trimmed, (marker, length)) {
                    fence = None;
                    pending_space = pending_space.max(4.0);
                    continue;
                }
                let runs = vec![Run {
                    text: content.to_owned(),
                    font: Font::Mono,
                }];
                let mut line = Line::text(runs, 9.0, 10.0 + quote_indent, pending_space);
                line.code = true;
                pending_space = 0.0;
                lines.push(line);
                continue;
            }
        }
        if let Some((marker, length)) = inline::opening_fence(trimmed) {
            fence = Some((marker, length, quote_depth));
            pending_space = pending_space.max(6.0);
            continue;
        }
        if content.trim().is_empty() {
            pending_space = pending_space.max(6.0);
            continue;
        }
        if is_rule(trimmed) {
            lines.push(Line::rule(pending_space.max(8.0)));
            pending_space = 6.0;
            continue;
        }
        if let Some(heading) = heading_text(trimmed) {
            let (level, text) = heading;
            let size = match level {
                1 => 20.0,
                2 => 16.0,
                3 => 13.5,
                4 => 12.0,
                5 => 11.0,
                _ => 10.5,
            };
            let runs = parse_inline(&text, Font::Bold);
            lines.push(Line::text(
                runs,
                size,
                quote_indent,
                pending_space.max(if level <= 2 { 14.0 } else { 10.0 }),
            ));
            pending_space = if level <= 2 { 6.0 } else { 4.0 };
            continue;
        }
        if let Some((indent, marker, text)) = list_item(content) {
            let mut runs = vec![Run {
                text: marker,
                font: Font::Regular,
            }];
            runs.extend(parse_inline(&text, Font::Regular));
            lines.push(Line::text(runs, 10.5, indent + quote_indent, pending_space));
            pending_space = 0.0;
            continue;
        }
        if quote_depth > 0 {
            let runs = parse_inline(trimmed, Font::Italic);
            lines.push(Line::text(runs, 10.5, quote_indent, pending_space));
            pending_space = 0.0;
            continue;
        }
        let runs = parse_inline(trimmed, Font::Regular);
        lines.push(Line::text(runs, 10.5, 0.0, pending_space));
        pending_space = 0.0;
    }
    lines
}

/// Replaces tabs with spaces up to the next multiple of four columns.
fn expand_tabs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut column = 0_usize;
    for ch in line.chars() {
        if ch == '\t' {
            let spaces = 4 - column % 4;
            out.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
}

fn is_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.len() >= 3
        && (compact.chars().all(|ch| ch == '-')
            || compact.chars().all(|ch| ch == '*')
            || compact.chars().all(|ch| ch == '_'))
}

fn heading_text(trimmed: &str) -> Option<(usize, String)> {
    let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].trim();
    if !trimmed[hashes..].starts_with([' ', '\t']) && !rest.is_empty() {
        return None;
    }
    // A closing run of `#` only counts when whitespace separates it from the
    // title, so `# C#` keeps its language name.
    let without_closing = rest.trim_end_matches('#');
    let title = if without_closing.len() != rest.len()
        && (without_closing.is_empty() || without_closing.ends_with(' '))
    {
        without_closing.trim_end()
    } else {
        rest
    };
    Some((hashes, title.to_owned()))
}

fn list_item(raw: &str) -> Option<(f32, String, String)> {
    let leading = raw
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .count();
    let depth = leading / 2;
    let indent = 10.0 + depth as f32 * 14.0;
    let trimmed = raw.trim_start();
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            let text = checkbox_text(rest);
            return Some((indent, "\u{2022} ".to_owned(), text));
        }
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = trimmed.get(digits..)?;
        if let Some(text) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            let marker = format!("{}. ", &trimmed[..digits]);
            return Some((indent, marker, checkbox_text(text)));
        }
    }
    None
}

fn checkbox_text(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("[ ] ") {
        return format!("[ ] {rest}");
    }
    if let Some(rest) = text
        .strip_prefix("[x] ")
        .or_else(|| text.strip_prefix("[X] "))
    {
        return format!("[x] {rest}");
    }
    text.to_owned()
}

fn text_width(text: &str, font: Font, size: f32) -> f32 {
    text.chars().map(|ch| fonts::advance(font, ch)).sum::<f32>() * size
}

fn wrap_runs(runs: &[Run], size: f32, max_width: f32) -> Vec<Vec<Run>> {
    let mut words: Vec<Vec<Run>> = Vec::new();
    let mut word: Vec<Run> = Vec::new();
    let mut word_text = String::new();
    let mut word_font = Font::Regular;
    for run in runs {
        for ch in run.text.chars() {
            if ch.is_whitespace() {
                if !word_text.is_empty() {
                    word.push(Run {
                        text: std::mem::take(&mut word_text),
                        font: word_font,
                    });
                }
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            } else {
                if word_text.is_empty() {
                    word_font = run.font;
                }
                word_text.push(ch);
            }
        }
        if !word_text.is_empty() {
            word.push(Run {
                text: std::mem::take(&mut word_text),
                font: word_font,
            });
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    if words.is_empty() {
        return vec![Vec::new()];
    }
    let mut lines: Vec<Vec<Run>> = Vec::new();
    let mut line: Vec<Run> = Vec::new();
    let mut width = 0.0_f32;
    for word in words {
        let word_width: f32 = word
            .iter()
            .map(|run| text_width(&run.text, run.font, size))
            .sum();
        let space_width = fonts::advance(Font::Regular, ' ') * size;
        if !line.is_empty() && width + space_width + word_width > max_width {
            lines.push(std::mem::take(&mut line));
            width = 0.0;
        }
        if line.is_empty() && word_width > max_width {
            let mut chunk = Vec::new();
            let mut chunk_width = 0.0_f32;
            for run in word {
                for ch in run.text.chars() {
                    let char_w = fonts::advance(run.font, ch) * size;
                    if !chunk.is_empty() && chunk_width + char_w > max_width {
                        lines.push(std::mem::take(&mut chunk));
                        chunk_width = 0.0;
                    }
                    chunk.push(Run {
                        text: ch.to_string(),
                        font: run.font,
                    });
                    chunk_width += char_w;
                }
            }
            if !chunk.is_empty() {
                lines.push(chunk);
            }
            continue;
        }
        if !line.is_empty() {
            line.push(Run {
                text: " ".to_owned(),
                font: word.first().map_or(Font::Regular, |run| run.font),
            });
            width += space_width;
        }
        for run in word {
            width += text_width(&run.text, run.font, size);
            line.push(run);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn paginate(layout: &Layout, title: &str, lines: &[Line]) -> Vec<Page> {
    let mut pages: Vec<Page> = Vec::new();
    let mut page = Page::default();
    let mut y = layout.top();
    let content_width = layout.content_width();
    if layout.include_name && !title.trim().is_empty() {
        let size = 18.0;
        for wrapped in wrap_runs(
            &[Run {
                text: title.trim().to_owned(),
                font: Font::Bold,
            }],
            size,
            content_width,
        ) {
            y -= size * 1.3;
            draw_runs(&mut page, &wrapped, size, layout.margin, y);
        }
        y -= 10.0;
    }
    let mut pending = 0.0_f32;
    for line in lines {
        let mut before = pending.max(line.space_before);
        pending = 0.0;
        if line.rule {
            y -= before + 6.0;
            if y < layout.bottom() {
                pages.push(std::mem::take(&mut page));
                y = layout.top();
            }
            let x2 = (layout.width - layout.margin).max(layout.margin);
            let _ = writeln!(
                page.ops,
                "q 0.78 G 0.6 w {:.2} {:.2} m {:.2} {:.2} l S Q",
                layout.margin, y, x2, y
            );
            y -= 8.0;
            continue;
        }
        let max_width = (content_width - line.indent).max(24.0);
        let wrapped = if line.code {
            wrap_code(&line.runs, line.size, max_width)
        } else {
            wrap_runs(&line.runs, line.size, max_width)
        };
        let line_height = line.size * 1.35;
        for row in wrapped {
            if y - before - line_height < layout.bottom() {
                pages.push(std::mem::take(&mut page));
                y = layout.top();
                before = 0.0;
            }
            y -= before + line_height;
            before = 0.0;
            let x = layout.margin + line.indent;
            if line.code {
                let _ = writeln!(
                    page.ops,
                    "q 0.94 g {:.2} {:.2} {:.2} {:.2} re f Q",
                    x - 4.0,
                    y - line.size * 0.25,
                    (content_width - line.indent + 4.0).max(8.0),
                    line_height
                );
            }
            draw_runs(&mut page, &row, line.size, x, y);
        }
        pending = if line.code { 0.0 } else { 3.0 };
    }
    if !page.ops.is_empty() || pages.is_empty() {
        pages.push(page);
    }
    let page_count = pages.len();
    for (index, page) in pages.iter_mut().enumerate() {
        let label = format!("{} / {}", index + 1, page_count);
        let width = text_width(&label, Font::Regular, 8.0);
        let _ = writeln!(
            page.ops,
            "BT /F1 8 Tf 0.45 g 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET",
            (layout.width - width) / 2.0,
            (layout.margin * 0.45).max(10.0),
            label
        );
    }
    pages
}

fn wrap_code(runs: &[Run], size: f32, max_width: f32) -> Vec<Vec<Run>> {
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut width = 0.0_f32;
    for ch in runs.iter().flat_map(|run| run.text.chars()) {
        let advance = fonts::advance(Font::Mono, ch) * size;
        // The tolerance absorbs rounding in a row that fits exactly.
        if !row.is_empty() && width + advance > max_width + 0.01 {
            rows.push(vec![Run {
                text: std::mem::take(&mut row),
                font: Font::Mono,
            }]);
            width = 0.0;
        }
        row.push(ch);
        width += advance;
    }
    rows.push(if row.is_empty() {
        Vec::new()
    } else {
        vec![Run {
            text: row,
            font: Font::Mono,
        }]
    });
    rows
}

/// Writes one row of runs, switching to the embedded face where a character
/// needs it.
fn draw_runs(page: &mut Page, runs: &[Run], size: f32, x: f32, y: f32) {
    let mut cursor = x;
    // The open segment: its font name, start, and encoded string.
    let mut segment: Option<(&str, f32, String)> = None;
    for run in runs {
        for ch in run.text.chars() {
            let glyph = fonts::glyph(ch);
            let font = match glyph {
                Glyph::Skip => continue,
                Glyph::Embedded(_) => "F6",
                Glyph::Standard(_) | Glyph::Lost => run.font.pdf_name(),
            };
            if segment.as_ref().is_none_or(|(open, _, _)| *open != font) {
                if let Some((open, start, text)) = segment.take() {
                    emit_text(&mut page.ops, open, size, start, y, &text);
                }
                segment = Some((font, cursor, String::new()));
            }
            if let Some((_, _, text)) = segment.as_mut() {
                match glyph {
                    Glyph::Standard(code) => push_code(text, code),
                    Glyph::Embedded(id) => {
                        page.glyphs.insert(id, ch);
                        let _ = write!(text, "{id:04X}");
                    }
                    Glyph::Lost => {
                        page.lost.insert(ch);
                        text.push('?');
                    }
                    Glyph::Skip => {}
                }
            }
            cursor += fonts::advance(run.font, ch) * size;
        }
    }
    if let Some((open, start, text)) = segment {
        emit_text(&mut page.ops, open, size, start, y, &text);
    }
}

/// Appends one `WinAnsiEncoding` code to a PDF literal string.
fn push_code(out: &mut String, code: u8) {
    match code {
        b'\\' | b'(' | b')' => {
            out.push('\\');
            out.push(char::from(code));
        }
        32..=126 => out.push(char::from(code)),
        _ => {
            let _ = write!(out, "\\{code:03o}");
        }
    }
}

fn emit_text(ops: &mut String, font: &str, size: f32, x: f32, y: f32, text: &str) {
    // The embedded face takes glyph ids in hexadecimal.
    let (open, close) = if font == "F6" { ('<', '>') } else { ('(', ')') };
    let _ = writeln!(
        ops,
        "BT /{font} {size:.2} Tf 0 g 1 0 0 1 {x:.2} {y:.2} Tm {open}{text}{close} Tj ET"
    );
}

fn build_pdf(layout: &Layout, pages: &[Page]) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let page_count = pages.len();
    let first_page_object = 8;
    let mut kids = String::new();
    for index in 0..page_count {
        let _ = write!(kids, "{} 0 R ", first_page_object + index * 2);
    }
    objects.push(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {page_count} >>",
            kids.trim_end()
        )
        .into_bytes(),
    );
    for base in [
        "Helvetica",
        "Helvetica-Bold",
        "Helvetica-Oblique",
        "Helvetica-BoldOblique",
        "Courier",
    ] {
        objects.push(
            format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{base} /Encoding /WinAnsiEncoding >>"
            )
            .into_bytes(),
        );
    }
    let glyphs: BTreeMap<u16, char> = pages.iter().flat_map(|page| page.glyphs.clone()).collect();
    let embedded_object = first_page_object + page_count * 2;
    let embedded_resource = if glyphs.is_empty() {
        String::new()
    } else {
        format!(" /F6 {embedded_object} 0 R")
    };
    for (index, page) in pages.iter().enumerate() {
        let content_id = first_page_object + index * 2 + 1;
        let page_object = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R /F5 7 0 R{embedded_resource} >> >> /Contents {content_id} 0 R >>",
            layout.width, layout.height
        );
        objects.push(page_object.into_bytes());
        let mut stream = format!("<< /Length {} >>\nstream\n", page.ops.len()).into_bytes();
        stream.extend_from_slice(page.ops.as_bytes());
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
    }
    if !glyphs.is_empty() {
        objects.extend(fonts::embedded_objects(embedded_object, &glyphs));
    }
    let mut pdf = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        let _ = writeln!(pdf, "{} 0 obj", index + 1);
        pdf.extend_from_slice(object);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref_offset = pdf.len();
    let _ = writeln!(pdf, "xref\n0 {}", objects.len() + 1);
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets {
        let _ = writeln!(pdf, "{offset:010} 00000 n ");
    }
    let _ = writeln!(
        pdf,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF",
        objects.len() + 1
    );
    pdf
}

#[cfg(test)]
mod tests {
    use super::{
        Font, Layout, Line, Run, export_note_pdf, export_note_pdf_with_report, page_size_points,
        paginate, parse_markdown, text_width,
    };
    use crate::settings::PdfExportSettings;
    use std::fmt::Write as _;

    fn settings(
        page: &str,
        landscape: bool,
        margin: &str,
        include_name: bool,
    ) -> PdfExportSettings {
        PdfExportSettings {
            include_name: Some(include_name),
            page_size: Some(page.to_owned()),
            landscape: Some(landscape),
            margin: Some(margin.to_owned()),
            downscale_percent: Some(100),
            ..PdfExportSettings::default()
        }
    }

    #[test]
    fn exports_a_valid_looking_pdf_with_the_note_title() {
        let pdf = export_note_pdf(
            "Meeting Notes",
            "# Meeting Notes\n\nHello **world**.\n\n- one\n- two\n",
            None,
        );
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("(Meeting Notes)"));
        assert!(text.contains("(Hello)"));
        assert!(text.contains(" world)"));
        assert!(text.contains("xref"));
        assert!(text.ends_with("%%EOF\n"));
    }

    #[test]
    fn page_settings_change_orientation_and_size() {
        let portrait = export_note_pdf("Note", "Body", Some(&settings("Letter", false, "1", true)));
        assert!(String::from_utf8_lossy(&portrait).contains("/MediaBox [0 0 612.00 792.00]"));
        let landscape = export_note_pdf("Note", "Body", Some(&settings("A4", true, "0", false)));
        let text = String::from_utf8_lossy(&landscape);
        assert!(text.contains("/MediaBox [0 0 841.89 595.28]"));
        assert!(!text.contains("(Note)"));
        assert_eq!(page_size_points("a5", false), (419.53, 595.28));
    }

    #[test]
    fn long_notes_paginate_and_number_pages() {
        let mut body = String::new();
        for index in 0..120 {
            let _ = writeln!(body, "line {index}");
        }
        let pdf = export_note_pdf("Long", &body, Some(&settings("A4", false, "1", true)));
        let text = String::from_utf8_lossy(&pdf);
        let pages = text.matches("/Type /Page /Parent").count();
        assert!(pages >= 2);
        assert!(text.contains(&format!("(1 / {pages})")));
        assert!(text.contains(&format!("({pages} / {pages})")));
    }

    fn baselines(ops: &str) -> Vec<f32> {
        ops.lines()
            .filter(|line| line.contains(" Tm ("))
            .filter_map(|line| {
                line.split(" Tm (")
                    .next()?
                    .split_whitespace()
                    .last()?
                    .parse::<f32>()
                    .ok()
            })
            .collect()
    }

    fn narrow_layout(height: f32) -> Layout {
        Layout {
            width: 120.0,
            height,
            margin: 10.0,
            include_name: false,
            footer_height: 18.0,
        }
    }

    fn wrapping_line() -> Line {
        Line::text(
            vec![Run {
                text: "aaaaaaaaaa bbbbbbbbbb".to_owned(),
                font: Font::Regular,
            }],
            10.5,
            0.0,
            12.0,
        )
    }

    #[test]
    fn space_before_applies_once_across_the_wrapped_rows_of_a_paragraph() {
        let pages = paginate(&narrow_layout(400.0), "", &[wrapping_line()]);
        assert_eq!(pages.len(), 1);
        let rows = baselines(&pages[0].ops);
        assert!(rows.len() >= 2);
        let line_height = 10.5 * 1.35;
        assert!((rows[0] - rows[1] - line_height).abs() < 0.05);
    }

    #[test]
    fn a_page_break_does_not_carry_the_space_before_onto_the_new_page() {
        let pages = paginate(&narrow_layout(70.0), "", &[wrapping_line()]);
        assert_eq!(pages.len(), 2);
        let second_page = baselines(&pages[1].ops);
        let expected = 70.0 - 10.0 - 10.5 * 1.35;
        assert!((second_page[0] - expected).abs() < 0.05);
    }

    #[test]
    fn frontmatter_is_stripped_and_closing_rules_keep_their_markdown_text() {
        let pages = parse_markdown("---\ntitle: Secret\n...\nVisible body\n");
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].runs[0].text, "Visible body");
        let with_bom = parse_markdown("\u{feff}---\ntitle: Secret\n---\nVisible body\n");
        assert_eq!(with_bom.len(), 1);
        assert_eq!(with_bom[0].runs[0].text, "Visible body");
        let heading = parse_markdown("# C#\n");
        assert_eq!(heading[0].runs[0].text, "C#");
        let closed = parse_markdown("## Title ##\n");
        assert_eq!(closed[0].runs[0].text, "Title");
        let tabbed = parse_markdown("#\tTabbed\n");
        assert_eq!(tabbed[0].runs[0].text, "Tabbed");
    }

    fn runs(markdown: &str) -> Vec<(String, Font)> {
        parse_markdown(markdown)
            .into_iter()
            .flat_map(|line| line.runs)
            .map(|run| (run.text, run.font))
            .collect()
    }

    fn plain(markdown: &str) -> String {
        runs(markdown).into_iter().map(|(text, _)| text).collect()
    }

    #[test]
    fn only_matched_emphasis_pairs_are_consumed() {
        assert_eq!(plain("area = w*h*d"), "area = w*h*d");
        assert_eq!(
            plain("a* and b **c and snake_case_name"),
            "a* and b **c and snake_case_name"
        );
        assert_eq!(plain("C:\\Users \\*x\\*"), "C:\\Users *x*");
        assert_eq!(
            runs("**bold** and *it* and ***both***"),
            [
                ("bold".to_owned(), Font::Bold),
                (" and ".to_owned(), Font::Regular),
                ("it".to_owned(), Font::Italic),
                (" and ".to_owned(), Font::Regular),
                ("both".to_owned(), Font::BoldItalic),
            ]
        );
    }

    #[test]
    fn code_spans_keep_their_text() {
        for code in ["a[0](x)", "[[link]]", "![[e]]", "**x**", "%%y%%", "a`b"] {
            let ticks = if code.contains('`') { "``" } else { "`" };
            assert_eq!(
                runs(&format!("{ticks}{code}{ticks}")),
                [(code.to_owned(), Font::Mono)]
            );
        }
        assert_eq!(plain("[t](u(1)) [[n|alias]]"), "t (u(1)) alias");
    }

    #[test]
    fn a_fence_closes_only_on_its_own_marker_and_length() {
        let lines = runs("````\n```\n~~~~\n**x**\n````\n**y**\n");
        assert_eq!(
            lines,
            [
                ("```".to_owned(), Font::Mono),
                ("~~~~".to_owned(), Font::Mono),
                ("**x**".to_owned(), Font::Mono),
                ("y".to_owned(), Font::Bold),
            ]
        );
    }

    #[test]
    fn quoted_code_blocks_keep_their_text_and_indentation() {
        let lines = runs("> ```python\n>     __init__\n> ```\n> after\n");
        assert_eq!(
            lines,
            [
                ("    __init__".to_owned(), Font::Mono),
                ("after".to_owned(), Font::Italic),
            ]
        );
        assert!(!plain("> ```\n> %%kept%%\n> ```\n").is_empty());
        assert!(plain("> ```\n> %%kept%%\n> ```\n").contains("%%kept%%"));
    }

    #[test]
    fn comments_are_not_exported() {
        let note = "a %%one%% b\n%%\ndo not share\n%%\nc %% two\nlines %% d\n```\n%%kept%%\n```\n50%% off\n";
        let text = plain(note);
        assert!(!text.contains("one") && !text.contains("share") && !text.contains("two"));
        assert!(!text.contains("lines"));
        assert!(text.contains("%%kept%%") && text.contains("50%% off"));
        assert_eq!(plain("seen\n%%\nnever closed"), "seen");
    }

    #[test]
    fn tabs_become_spaces_and_the_whole_win_ansi_range_is_written() {
        let export = export_note_pdf_with_report(
            "T",
            "```\n\tfmt.Println()\n```\n5 \u{20ac} \u{2122} \u{17e}\n",
            None,
        );
        let text = String::from_utf8_lossy(&export.bytes);
        assert!(text.contains("(    fmt.Println\\(\\))"), "{text}");
        assert!(text.contains("(5 \\200 \\231 \\236)"));
        assert!(export.lost_characters.is_empty());
        assert!(!text.contains("/F6"));
    }

    #[test]
    fn other_scripts_embed_a_font_and_missing_glyphs_are_reported() {
        let export = export_note_pdf_with_report(
            "\u{417}\u{430}\u{43c}\u{435}\u{442}\u{43a}\u{430}",
            "\u{3b1}\u{3b2} and \u{6f22}\n",
            None,
        );
        let text = String::from_utf8_lossy(&export.bytes);
        assert!(text.contains("/Subtype /Type0"));
        assert!(text.contains("/FontFile2"));
        assert!(text.contains("/ToUnicode"));
        assert!(text.contains("> <0417>"));
        assert_eq!(
            export.lost_characters.into_iter().collect::<String>(),
            "\u{6f22}"
        );
    }

    #[test]
    fn widths_are_helveticas_metrics() {
        let width = |text, font| text_width(text, font, 1000.0).round();
        assert_eq!(width("abdeghnopqu", Font::Regular), 11.0 * 556.0);
        assert_eq!(width("DHNU", Font::Regular), 4.0 * 722.0);
        assert_eq!(width("ai W", Font::Bold), 556.0 + 278.0 + 278.0 + 944.0);
        assert_eq!(width("mm", Font::Mono), 1200.0);
    }
}
