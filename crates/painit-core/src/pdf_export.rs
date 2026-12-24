//! Exports a Markdown note as a paginated PDF.
//!
//! The export is self-contained: it lays Markdown blocks out as text with the
//! PDF standard Helvetica and Courier faces, then writes the PDF objects and
//! cross-reference table directly. No font files, image codecs, or external
//! tools are needed, which keeps exports deterministic and dependency-free.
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
    reason = "PDF layout uses point coordinates; the inline parser indexes a small local character buffer"
)]

use std::fmt::Write as _;
use std::io::Write as _;

use crate::settings::PdfExportSettings;

/// Default paper size when `pdfExportSettings` leaves it unset.
pub const DEFAULT_PAGE_SIZE: &str = "A4";

/// Exports `markdown` with note name `title` as PDF bytes.
#[must_use]
pub fn export_note_pdf(
    title: &str,
    markdown: &str,
    settings: Option<&PdfExportSettings>,
) -> Vec<u8> {
    let layout = Layout::from_settings(settings);
    let lines = parse_markdown(markdown);
    let pages = paginate(&layout, title, &lines);
    build_pdf(&layout, &pages)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Font {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
}

impl Font {
    const fn pdf_name(self) -> &'static str {
        match self {
            Self::Regular => "F1",
            Self::Bold => "F2",
            Self::Italic => "F3",
            Self::BoldItalic => "F4",
            Self::Mono => "F5",
        }
    }

    const fn is_bold(self) -> bool {
        matches!(self, Self::Bold | Self::BoldItalic)
    }

    const fn is_italic(self) -> bool {
        matches!(self, Self::Italic | Self::BoldItalic)
    }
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

#[derive(Debug, Clone)]
struct Page {
    ops: String,
}

fn parse_markdown(markdown: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let body = crate::frontmatter::split_document(&normalized).body;
    let mut in_code = false;
    let mut pending_space = 0.0_f32;
    for raw in body.lines() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code = !in_code;
            pending_space = pending_space.max(if in_code { 6.0 } else { 4.0 });
            continue;
        }
        if in_code {
            let runs = vec![Run {
                text: raw.to_owned(),
                font: Font::Mono,
            }];
            let mut line = Line::text(runs, 9.0, 10.0, pending_space);
            line.code = true;
            pending_space = 0.0;
            lines.push(line);
            continue;
        }
        if raw.trim().is_empty() {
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
                0.0,
                pending_space.max(if level <= 2 { 14.0 } else { 10.0 }),
            ));
            pending_space = if level <= 2 { 6.0 } else { 4.0 };
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            let text = rest.trim_start_matches(' ').to_owned();
            let runs = parse_inline(&text, Font::Italic);
            lines.push(Line::text(runs, 10.5, 14.0, pending_space));
            pending_space = 0.0;
            continue;
        }
        if let Some((indent, marker, text)) = list_item(raw) {
            let mut runs = vec![Run {
                text: marker,
                font: Font::Regular,
            }];
            runs.extend(parse_inline(&text, Font::Regular));
            lines.push(Line::text(runs, 10.5, indent, pending_space));
            pending_space = 0.0;
            continue;
        }
        let runs = parse_inline(trimmed, Font::Regular);
        lines.push(Line::text(runs, 10.5, 0.0, pending_space));
        pending_space = 0.0;
    }
    lines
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
    if !trimmed[hashes..].starts_with(' ') && !rest.is_empty() {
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

fn parse_inline(text: &str, base: Font) -> Vec<Run> {
    let chars: Vec<char> = text.chars().collect();
    let mut runs = Vec::new();
    let mut current = String::new();
    let mut font = base;
    let mut bold = base.is_bold();
    let mut italic = base.is_italic();
    let mut mono = base == Font::Mono;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        if ch == '!'
            && next == Some('[')
            && chars.get(index + 2) == Some(&'[')
            && let Some(end) = find_double(&chars, index + 2, ']')
        {
            let target: String = chars[index + 3..end].iter().collect();
            flush_run(&mut runs, &mut current, font);
            runs.push(Run {
                text: embed_label(&target),
                font: Font::Italic,
            });
            index = end + 2;
            continue;
        }
        if ch == '['
            && next == Some('[')
            && let Some(end) = find_double(&chars, index + 2, ']')
        {
            let target: String = chars[index + 2..end].iter().collect();
            flush_run(&mut runs, &mut current, font);
            runs.push(Run {
                text: wiki_label(&target),
                font,
            });
            index = end + 2;
            continue;
        }
        if ch == '['
            && let Some((label, destination, after)) = markdown_link(&chars, index)
        {
            flush_run(&mut runs, &mut current, font);
            let mut text = label;
            if !destination.is_empty() && destination != text {
                text.push_str(" (");
                text.push_str(&destination);
                text.push(')');
            }
            runs.push(Run { text, font });
            index = after;
            continue;
        }
        if ch == '`' {
            flush_run(&mut runs, &mut current, font);
            mono = !mono;
            font = compose_font(bold, italic, mono);
            index += 1;
            continue;
        }
        if !mono && (ch == '*' || ch == '_') && emphasis_allowed(&chars, index) {
            let double = next == Some(ch);
            flush_run(&mut runs, &mut current, font);
            if double {
                bold = !bold;
                index += 2;
            } else {
                italic = !italic;
                index += 1;
            }
            font = compose_font(bold, italic, mono);
            continue;
        }
        if !mono
            && ch == '\\'
            && let Some(escaped) = next
        {
            current.push(escaped);
            index += 2;
            continue;
        }
        current.push(ch);
        index += 1;
    }
    flush_run(&mut runs, &mut current, font);
    runs.retain(|run| !run.text.is_empty());
    runs
}

const fn compose_font(bold: bool, italic: bool, mono: bool) -> Font {
    if mono {
        Font::Mono
    } else {
        match (bold, italic) {
            (true, true) => Font::BoldItalic,
            (true, false) => Font::Bold,
            (false, true) => Font::Italic,
            (false, false) => Font::Regular,
        }
    }
}

fn emphasis_allowed(chars: &[char], index: usize) -> bool {
    let previous = index.checked_sub(1).and_then(|before| chars.get(before));
    let next = chars.get(index + 1);
    let boundary_before = previous.is_none_or(|ch| ch.is_whitespace() || "([{\"'".contains(*ch));
    let after_ok = next.is_none_or(|ch| !ch.is_whitespace());
    let before_word = previous.is_some_and(|ch| !ch.is_whitespace());
    let next_boundary = next.is_none_or(|ch| ch.is_whitespace() || ".,;:!?)]}\"'".contains(*ch));
    if chars[index] == '_' {
        (boundary_before && after_ok) || (before_word && next_boundary)
    } else {
        before_word || (boundary_before && after_ok)
    }
}

fn flush_run(runs: &mut Vec<Run>, current: &mut String, font: Font) {
    if current.is_empty() {
        return;
    }
    runs.push(Run {
        text: std::mem::take(current),
        font,
    });
}

const fn find_double(chars: &[char], start: usize, needle: char) -> Option<usize> {
    let mut index = start;
    while index + 1 < chars.len() {
        if chars[index] == needle && chars[index + 1] == needle {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn wiki_label(target: &str) -> String {
    let (name, alias) = target
        .split_once('|')
        .map_or((target, None), |(name, alias)| (name, Some(alias)));
    let name = name.split('#').next().unwrap_or(name);
    alias.unwrap_or(name).to_owned()
}

fn embed_label(target: &str) -> String {
    let (name, alias) = target
        .split_once('|')
        .map_or((target, None), |(name, alias)| (name, Some(alias)));
    let clean = name.split('#').next().unwrap_or(name);
    if let Some(alias) = alias {
        return format!("[{alias}]");
    }
    format!("[Embedded: {clean}]")
}

fn markdown_link(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let mut index = start + 1;
    let mut label = String::new();
    while index < chars.len() && chars[index] != ']' {
        label.push(chars[index]);
        index += 1;
    }
    if chars.get(index) != Some(&']') || chars.get(index + 1) != Some(&'(') {
        return None;
    }
    index += 2;
    let mut destination = String::new();
    while index < chars.len() && chars[index] != ')' {
        destination.push(chars[index]);
        index += 1;
    }
    if chars.get(index) != Some(&')') {
        return None;
    }
    let label = if label.is_empty() {
        destination.clone()
    } else {
        label
    };
    Some((label, destination, index + 1))
}

fn char_width(font: Font, ch: char) -> f32 {
    if font == Font::Mono {
        return 0.6;
    }
    let base = match ch {
        ' ' => 0.278,
        'i' | 'l' | 'j' | '.' | ',' | ';' | ':' | '\'' | '!' | '|' => 0.27,
        'f' | 't' | 'r' => 0.33,
        'm' | 'w' => 0.78,
        'M' | 'W' | '@' | '%' => 0.85,
        'A'..='Z' => 0.66,
        '0'..='9' => 0.556,
        _ => 0.5,
    };
    if font.is_bold() { base * 1.05 } else { base }
}

fn text_width(text: &str, font: Font, size: f32) -> f32 {
    text.chars().map(|ch| char_width(font, ch)).sum::<f32>() * size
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
        let space_width = 0.28 * size;
        if !line.is_empty() && width + space_width + word_width > max_width {
            lines.push(std::mem::take(&mut line));
            width = 0.0;
        }
        if line.is_empty() && word_width > max_width {
            let mut chunk = Vec::new();
            let mut chunk_width = 0.0_f32;
            for run in word {
                for ch in run.text.chars() {
                    let char_w = char_width(run.font, ch) * size;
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
    let mut page = Page { ops: String::new() };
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
            draw_runs(&mut page.ops, &wrapped, size, layout.margin, y);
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
                pages.push(std::mem::replace(&mut page, Page { ops: String::new() }));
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
                pages.push(std::mem::replace(&mut page, Page { ops: String::new() }));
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
            draw_runs(&mut page.ops, &row, line.size, x, y);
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
            escape_pdf_text(&label)
        );
    }
    pages
}

fn wrap_code(runs: &[Run], size: f32, max_width: f32) -> Vec<Vec<Run>> {
    let text: String = runs.iter().map(|run| run.text.as_str()).collect();
    let char_width = 0.6 * size;
    let max_chars = (max_width / char_width).floor().max(1.0) as usize;
    if text.is_empty() {
        return vec![Vec::new()];
    }
    let mut rows = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    for chunk in chars.chunks(max_chars) {
        rows.push(vec![Run {
            text: chunk.iter().collect(),
            font: Font::Mono,
        }]);
    }
    rows
}

fn draw_runs(ops: &mut String, runs: &[Run], size: f32, x: f32, y: f32) {
    let mut cursor = x;
    let mut current_font = None;
    let mut buffer = String::new();
    let mut buffer_x = cursor;
    for run in runs {
        if current_font == Some(run.font) {
            buffer.push_str(&run.text);
        } else {
            if let Some(font) = current_font {
                emit_text(ops, font, size, buffer_x, y, &buffer);
            }
            current_font = Some(run.font);
            buffer.clear();
            buffer.push_str(&run.text);
            buffer_x = cursor;
        }
        cursor += text_width(&run.text, run.font, size);
    }
    if let Some(font) = current_font {
        emit_text(ops, font, size, buffer_x, y, &buffer);
    }
}

fn emit_text(ops: &mut String, font: Font, size: f32, x: f32, y: f32, text: &str) {
    let _ = writeln!(
        ops,
        "BT /{} {:.2} Tf 0 g 1 0 0 1 {:.2} {:.2} Tm ({}) Tj ET",
        font.pdf_name(),
        size,
        x,
        y,
        escape_pdf_text(text)
    );
}

fn escape_pdf_text(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '(' => escaped.push_str("\\("),
            ')' => escaped.push_str("\\)"),
            '\u{2022}' => escaped.push_str("\\225"),
            '\u{2013}' => escaped.push_str("\\226"),
            '\u{2014}' => escaped.push_str("\\227"),
            '\u{2018}' => escaped.push_str("\\221"),
            '\u{2019}' => escaped.push_str("\\222"),
            '\u{201c}' => escaped.push_str("\\223"),
            '\u{201d}' => escaped.push_str("\\224"),
            '\u{2026}' => escaped.push_str("\\205"),
            other => {
                let code = u32::from(other);
                if (32..=126).contains(&code) {
                    escaped.push(other);
                } else if (160..=255).contains(&code) {
                    let _ = write!(escaped, "\\{code:03o}");
                } else {
                    escaped.push('?');
                }
            }
        }
    }
    escaped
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
    for (index, page) in pages.iter().enumerate() {
        let content_id = first_page_object + index * 2 + 1;
        let page_object = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R /F5 7 0 R >> >> /Contents {content_id} 0 R >>",
            layout.width, layout.height
        );
        objects.push(page_object.into_bytes());
        let mut stream = format!("<< /Length {} >>\nstream\n", page.ops.len()).into_bytes();
        stream.extend_from_slice(page.ops.as_bytes());
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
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
        Font, Layout, Line, Run, export_note_pdf, page_size_points, paginate, parse_markdown,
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
    }
}
