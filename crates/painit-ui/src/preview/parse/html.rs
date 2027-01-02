//! HTML tag, attribute, style, block, and table parsing for the preview.

use super::*;

// ---------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------

/// A parsed HTML start or end tag: `(lowercase name, closing, self_closing,
/// attribute text, byte length)`.
fn parse_html_tag(text: &str) -> Option<(String, bool, bool, String, usize)> {
    let rest = text.strip_prefix('<')?;
    let (closing, body) = match rest.strip_prefix('/') {
        Some(body) => (true, body),
        None => (false, rest),
    };
    let name_len = body
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | ':' | '_'))
        .count();
    if name_len == 0 {
        return None;
    }
    let name = body.get(..name_len)?.to_ascii_lowercase();
    let tail = body.get(name_len..)?;
    if !tail.is_empty()
        && !tail.starts_with(char::is_whitespace)
        && !tail.starts_with('>')
        && !tail.starts_with('/')
    {
        return None;
    }
    let mut quote: Option<char> = None;
    let mut close = None;
    for (index, ch) in tail.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => {
                close = Some(index);
                break;
            }
            // No tag holds a bare `<`; stopping keeps a run of unclosed
            // tags from each being scanned to the end of the text.
            None if ch == '<' => return None,
            Some(_) | None => {}
        }
    }
    let close = close?;
    let inner = tail.get(..close)?;
    let self_closing = inner.trim_end().ends_with('/');
    let attrs = inner.trim_end().trim_end_matches('/').trim().to_owned();
    let len = 1 + usize::from(closing) + name_len + close + 1;
    Some((name, closing, self_closing, attrs, len))
}

#[allow(
    clippy::indexing_slicing,
    reason = "every byte index is guarded by the loop bound on the attribute bytes"
)]
fn parse_html_attrs(attrs: &str) -> Vec<(String, String)> {
    let bytes = attrs.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'/') {
            at += 1;
        }
        if at >= bytes.len() {
            break;
        }
        let name_start = at;
        while at < bytes.len()
            && !bytes[at].is_ascii_whitespace()
            && bytes[at] != b'='
            && bytes[at] != b'/'
        {
            at += 1;
        }
        let name = attrs
            .get(name_start..at)
            .unwrap_or_default()
            .to_ascii_lowercase();
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let mut value = String::new();
        if at < bytes.len() && bytes[at] == b'=' {
            at += 1;
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            if at < bytes.len() && (bytes[at] == b'"' || bytes[at] == b'\'') {
                let quote = bytes[at];
                at += 1;
                let start = at;
                while at < bytes.len() && bytes[at] != quote {
                    at += 1;
                }
                value = attrs.get(start..at).unwrap_or_default().to_owned();
                if at < bytes.len() {
                    at += 1;
                }
            } else {
                let start = at;
                while at < bytes.len() && !bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                value = attrs.get(start..at).unwrap_or_default().to_owned();
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        }
    }
    out
}

fn parse_css_style(declarations: &str) -> HtmlStyle {
    let mut style = HtmlStyle::default();
    for declaration in declarations.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            continue;
        }
        match property.as_str() {
            "color" => style.color = Some(value),
            "background" | "background-color" => {
                if !matches!(value.as_str(), "none" | "transparent") {
                    style.background = Some(value);
                }
            }
            "font-weight" => {
                if value == "bold"
                    || value == "bolder"
                    || value.parse::<u32>().is_ok_and(|n| n >= 600)
                {
                    style.bold = true;
                }
            }
            "font-style" => {
                if matches!(value.as_str(), "italic" | "oblique") {
                    style.italic = true;
                }
            }
            "text-decoration" | "text-decoration-line" => {
                if value.contains("underline") {
                    style.underline = true;
                }
                if value.contains("line-through") {
                    style.strike = true;
                }
            }
            "font-size" => {
                let smaller = matches!(
                    value.as_str(),
                    "xx-small" | "x-small" | "small" | "smaller" | "0.8em" | "0.75em"
                );
                if smaller || value.parse::<f32>().is_ok_and(|size| size < 1.0) {
                    style.small = true;
                }
            }
            "vertical-align" => {
                if value == "super" {
                    style.sup = true;
                } else if value == "sub" {
                    style.sub = true;
                }
            }
            _ => {}
        }
    }
    style
}

fn html_tag_style(name: &str, attrs: &str) -> HtmlStyle {
    let mut style = match name {
        "sup" => HtmlStyle {
            sup: true,
            ..HtmlStyle::default()
        },
        "sub" => HtmlStyle {
            sub: true,
            ..HtmlStyle::default()
        },
        "small" => HtmlStyle {
            small: true,
            ..HtmlStyle::default()
        },
        "b" | "strong" => HtmlStyle {
            bold: true,
            ..HtmlStyle::default()
        },
        "i" | "em" => HtmlStyle {
            italic: true,
            ..HtmlStyle::default()
        },
        "u" | "ins" => HtmlStyle {
            underline: true,
            ..HtmlStyle::default()
        },
        "s" | "del" | "strike" => HtmlStyle {
            strike: true,
            ..HtmlStyle::default()
        },
        "mark" => HtmlStyle {
            background: Some("#fef08a".to_owned()),
            ..HtmlStyle::default()
        },
        _ => HtmlStyle::default(),
    };
    for (key, value) in parse_html_attrs(attrs) {
        if key == "style" {
            style.merge(&parse_css_style(&value));
        }
    }
    style
}

fn html_attr(attrs: &str, name: &str) -> Option<String> {
    parse_html_attrs(attrs)
        .into_iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// The closing tag of every opening tag in one text, found in a single pass so
/// that many unclosed tags do not each search the rest of the text.
pub(super) struct TagPairs {
    /// By the offset of an opening tag: the byte range of its closing tag.
    closes: HashMap<usize, Option<(usize, usize)>>,
}

impl TagPairs {
    fn new(text: &str) -> Self {
        let mut closes = HashMap::new();
        let mut open: HashMap<String, Vec<usize>> = HashMap::new();
        let mut cursor = 0;
        while let Some(found) = text.get(cursor..).and_then(|rest| rest.find('<')) {
            let at = cursor.saturating_add(found);
            let Some((name, closing, self_closing, _, len)) =
                text.get(at..).and_then(parse_html_tag)
            else {
                cursor = at.saturating_add(1);
                continue;
            };
            cursor = at.saturating_add(len);
            if closing {
                if let Some(start) = open.get_mut(&name).and_then(Vec::pop) {
                    closes.insert(start, Some((at, cursor)));
                }
            } else {
                closes.insert(at, None);
                if !self_closing {
                    open.entry(name).or_default().push(at);
                }
            }
        }
        Self { closes }
    }

    /// The closing tag of the `name` element opening at `at`, whose content
    /// starts at `from`.
    fn close(&self, text: &str, at: usize, from: usize, name: &str) -> Option<(usize, usize)> {
        self.closes
            .get(&at)
            .copied()
            // The pass read this `<` as part of an earlier tag's attribute.
            .unwrap_or_else(|| matching_close_tag(text, from, name))
    }
}

/// Finds the closing tag that matches an opening element of `name` whose
/// content starts at `from`, counting nested elements with the same name.
/// Returns the byte range of the matching closing tag.
fn matching_close_tag(text: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let mut depth = 1_usize;
    let mut cursor = from;
    while let Some(found) = text.get(cursor..).and_then(|rest| rest.find('<')) {
        let at = cursor.saturating_add(found);
        let Some((tag_name, closing, self_closing, _, len)) =
            text.get(at..).and_then(parse_html_tag)
        else {
            cursor = at.saturating_add(1);
            continue;
        };
        if tag_name == name {
            if closing {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((at, at.saturating_add(len)));
                }
            } else if !self_closing {
                depth = depth.saturating_add(1);
            }
        }
        cursor = at.saturating_add(len);
    }
    None
}

/// Parses the inline HTML element at `at`, returning its spans and bytes
/// consumed.
pub(super) fn parse_html_inline(
    source: &str,
    at: usize,
    pairs: &mut Option<TagPairs>,
    footnotes: &mut Footnotes,
) -> Option<(Vec<InlineSpan>, usize)> {
    let text = source.get(at..)?;
    let (name, closing, self_closing, attrs, len) = parse_html_tag(text)?;
    if closing {
        return None;
    }
    if name == "br" {
        return Some((vec![InlineSpan::LineBreak], len));
    }
    if name == "img" {
        let src = html_attr(&attrs, "src")?;
        let alt = html_attr(&attrs, "alt").unwrap_or_default();
        let title = html_attr(&attrs, "title");
        return Some((vec![InlineSpan::Image { src, alt, title }], len));
    }
    if self_closing {
        return Some((Vec::new(), len));
    }
    if footnotes.at_nesting_limit() {
        return None;
    }
    let (close_start, close_end) = pairs.get_or_insert_with(|| TagPairs::new(source)).close(
        source,
        at,
        at.saturating_add(len),
        &name,
    )?;
    let (close_start, close_end) = (close_start.checked_sub(at)?, close_end.checked_sub(at)?);
    let inner = text.get(len..close_start)?;
    footnotes.nesting = footnotes.nesting.saturating_add(1);
    let children = parse_inlines_ctx(inner, footnotes);
    footnotes.nesting = footnotes.nesting.saturating_sub(1);
    let style = html_tag_style(&name, &attrs);
    let total = close_end;
    if style.is_empty() {
        return Some((children, total));
    }
    Some((vec![InlineSpan::Html { style, children }], total))
}

/// Finds an ASCII `needle` in any case, without copying the haystack.
fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len().max(1))
        .position(|window| window.eq_ignore_ascii_case(needle))
}

/// A closed HTML block collected from source lines.
struct CollectedHtml {
    /// Lines joined with newlines, through the line holding the closing tag.
    html: String,
    /// Byte offset where the matching closing tag starts.
    close_start: usize,
    /// Byte offset just past the matching closing tag.
    close_end: usize,
    /// Number of source lines consumed.
    consumed: usize,
}

/// The lines of one block parse joined, with their tags paired.
pub(super) struct HtmlLines {
    text: String,
    starts: Vec<usize>,
    pairs: TagPairs,
}

impl HtmlLines {
    fn new(lines: &[String]) -> Self {
        let text = lines.join("\n");
        let mut start = 0_usize;
        let starts = lines
            .iter()
            .map(|line| {
                let here = start;
                start = start.saturating_add(line.len()).saturating_add(1);
                here
            })
            .collect();
        let pairs = TagPairs::new(&text);
        Self {
            text,
            starts,
            pairs,
        }
    }

    /// Collects lines from `start` through the matching closing tag of `name`.
    /// The opening tag ends at `open_end` in the first line.
    fn collect(&self, start: usize, name: &str, open_end: usize) -> Option<CollectedHtml> {
        let base = *self.starts.get(start)?;
        let rest = self.text.get(base..)?;
        let at = base.saturating_add(rest.len().saturating_sub(rest.trim_start().len()));
        let (close_start, close_end) =
            self.pairs
                .close(&self.text, at, base.saturating_add(open_end), name)?;
        let end = self
            .text
            .get(close_end..)?
            .find('\n')
            .map_or(self.text.len(), |newline| close_end.saturating_add(newline));
        let html = self.text.get(base..end)?.to_owned();
        let consumed = html.matches('\n').count().saturating_add(1);
        Some(CollectedHtml {
            html,
            close_start: close_start.checked_sub(base)?,
            close_end: close_end.checked_sub(base)?,
            consumed,
        })
    }
}

/// Keeps text that follows an HTML block's closing tag on the same line as a
/// following paragraph.
fn append_trailing_content(
    blocks: &mut Vec<MarkdownBlock>,
    collected: &CollectedHtml,
    footnotes: &mut Footnotes,
) {
    let Some(tail) = collected.html.get(collected.close_end..) else {
        return;
    };
    let tail = tail.trim();
    if tail.is_empty() {
        return;
    }
    blocks.push(MarkdownBlock::Paragraph {
        inlines: parse_inlines_ctx(tail, footnotes),
    });
}

fn decode_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

pub(super) fn parse_html_blocks(
    lines: &[String],
    index: usize,
    html_lines: &mut Option<HtmlLines>,
    footnotes: &mut Footnotes,
    line_base: usize,
) -> Option<(Vec<MarkdownBlock>, usize)> {
    if footnotes.at_nesting_limit() {
        return None;
    }
    let raw = lines.get(index)?;
    let line = raw.trim_start();
    if !line.starts_with('<') {
        return None;
    }
    let (name, closing, _self_closing, attrs, tag_len) = parse_html_tag(line)?;
    if closing {
        return None;
    }
    // The collected block starts with the untrimmed line.
    let len = tag_len.saturating_add(raw.len().saturating_sub(line.len()));
    match name.as_str() {
        "hr" if line
            .get(tag_len..)
            .is_some_and(|rest| rest.trim().is_empty()) =>
        {
            Some((vec![MarkdownBlock::HorizontalRule], 1))
        }
        "details" => {
            let collected = html_lines
                .get_or_insert_with(|| HtmlLines::new(lines))
                .collect(index, &name, len)?;
            let inner = collected.html.get(len..collected.close_start)?;
            let open = parse_html_attrs(&attrs)
                .iter()
                .any(|(key, _)| key == "open");
            let (summary, body) = if let Some(summary_start) = find_ci(inner, "<summary") {
                let after = inner.get(summary_start..)?;
                let (_, _, _, _, open_len) = parse_html_tag(after)?;
                let after_open = after.get(open_len..)?;
                let summary_close = find_ci(after_open, "</summary>")?;
                let summary_html = after_open.get(..summary_close)?;
                let mut reordered = String::new();
                reordered.push_str(inner.get(..summary_start)?);
                let rest = after_open.get(summary_close + "</summary>".len()..)?;
                // Keep the removed summary's line breaks, so later lines keep
                // their source line numbers.
                let removed = inner.get(summary_start..inner.len().saturating_sub(rest.len()))?;
                reordered.extend(removed.matches('\n'));
                reordered.push_str(rest);
                (parse_inlines_ctx(summary_html.trim(), footnotes), reordered)
            } else {
                (Vec::new(), inner.to_owned())
            };
            let body_lines: Vec<String> = body.split('\n').map(ToOwned::to_owned).collect();
            let ordinal = footnotes.next_details();
            let blocks =
                parse_nested_blocks(&body_lines, footnotes, line_base.saturating_add(index));
            let mut out = vec![MarkdownBlock::Details {
                open,
                summary,
                blocks,
                index: ordinal,
            }];
            append_trailing_content(&mut out, &collected, footnotes);
            Some((out, collected.consumed))
        }
        "pre" => {
            let collected = html_lines
                .get_or_insert_with(|| HtmlLines::new(lines))
                .collect(index, &name, len)?;
            let inner = collected.html.get(len..collected.close_start)?;
            let inner = inner.strip_prefix('\n').unwrap_or(inner);
            let mut out = vec![MarkdownBlock::Preformatted {
                text: decode_entities(inner),
            }];
            append_trailing_content(&mut out, &collected, footnotes);
            Some((out, collected.consumed))
        }
        "table" => {
            let collected = html_lines
                .get_or_insert_with(|| HtmlLines::new(lines))
                .collect(index, &name, len)?;
            let table_html = collected.html.get(..collected.close_end)?;
            let (caption, rows) = parse_html_table(table_html, footnotes)?;
            let mut out = vec![MarkdownBlock::HtmlTable { caption, rows }];
            append_trailing_content(&mut out, &collected, footnotes);
            Some((out, collected.consumed))
        }
        name if matches!(
            name,
            "div"
                | "p"
                | "section"
                | "article"
                | "main"
                | "header"
                | "footer"
                | "aside"
                | "figure"
                | "figcaption"
                | "center"
                | "nav"
                | "fieldset"
                | "form"
        ) =>
        {
            let collected = html_lines
                .get_or_insert_with(|| HtmlLines::new(lines))
                .collect(index, name, len)?;
            let inner = collected.html.get(len..collected.close_start)?;
            let body_lines: Vec<String> = inner.split('\n').map(ToOwned::to_owned).collect();
            let blocks =
                parse_nested_blocks(&body_lines, footnotes, line_base.saturating_add(index));
            let mut out = vec![MarkdownBlock::HtmlBlock { blocks }];
            append_trailing_content(&mut out, &collected, footnotes);
            Some((out, collected.consumed))
        }
        name if name.len() == 2
            && name.starts_with('h')
            && name.as_bytes().get(1).is_some_and(u8::is_ascii_digit) =>
        {
            let level = name
                .as_bytes()
                .get(1)
                .map_or(0, |digit| digit.saturating_sub(b'0'));
            let collected = html_lines
                .get_or_insert_with(|| HtmlLines::new(lines))
                .collect(index, name, len)?;
            let inner = collected.html.get(len..collected.close_start)?;
            let inlines = parse_inlines_ctx(inner.trim(), footnotes);
            let mut out = vec![MarkdownBlock::Heading { level, inlines }];
            append_trailing_content(&mut out, &collected, footnotes);
            Some((out, collected.consumed))
        }
        _ => None,
    }
}

fn parse_html_table(
    html: &str,
    footnotes: &mut Footnotes,
) -> Option<(Option<Vec<InlineSpan>>, Vec<HtmlTableRow>)> {
    let caption = if let Some(start) = find_ci(html, "<caption") {
        let after = html.get(start..)?;
        let (_, _, _, _, open_len) = parse_html_tag(after)?;
        let after_open = after.get(open_len..)?;
        let end = find_ci(after_open, "</caption>")?;
        Some(parse_inlines_ctx(after_open.get(..end)?.trim(), footnotes))
    } else {
        None
    };
    let mut rows = Vec::new();
    let mut cursor = 0;
    while let Some(rel) = html.get(cursor..).and_then(|rest| find_ci(rest, "<tr")) {
        let start = cursor.saturating_add(rel);
        let Some(after) = html.get(start..) else {
            break;
        };
        let Some((_, _, _, _, open_len)) = parse_html_tag(after) else {
            cursor = start.saturating_add(3);
            continue;
        };
        let row_start = start.saturating_add(open_len);
        let row_end = find_ci(html.get(row_start..).unwrap_or_default(), "</tr>")
            .map_or(html.len(), |end| row_start.saturating_add(end));
        let row_html = html.get(row_start..row_end).unwrap_or_default();
        rows.push(HtmlTableRow {
            cells: parse_html_table_cells(row_html, footnotes),
        });
        cursor = if row_end < html.len() {
            row_end.saturating_add("</tr>".len())
        } else {
            html.len()
        };
    }
    Some((caption, rows))
}

fn parse_html_table_cells(row: &str, footnotes: &mut Footnotes) -> Vec<HtmlTableCell> {
    let mut cells = Vec::new();
    let mut cursor = 0;
    while let Some(rel) = row.get(cursor..).and_then(|rest| rest.find('<')) {
        let start = cursor.saturating_add(rel);
        let Some(after) = row.get(start..) else {
            break;
        };
        let Some((name, closing, self_closing, attrs, open_len)) = parse_html_tag(after) else {
            cursor = start.saturating_add(1);
            continue;
        };
        if closing || !matches!(name.as_str(), "td" | "th") {
            cursor = start.saturating_add(open_len.max(1));
            continue;
        }
        let content_start = start.saturating_add(open_len);
        let closing_tag = format!("</{name}>");
        if self_closing {
            cells.push(HtmlTableCell {
                colspan: 1,
                rowspan: 1,
                header: name == "th",
                alignment: html_cell_alignment(&attrs),
                inlines: Vec::new(),
            });
            cursor = content_start;
            continue;
        }
        let end = find_ci(row.get(content_start..).unwrap_or_default(), &closing_tag)
            .map_or(row.len(), |end| content_start.saturating_add(end));
        let inner = row.get(content_start..end).unwrap_or_default();
        cells.push(HtmlTableCell {
            colspan: html_span(&attrs, "colspan"),
            rowspan: html_span(&attrs, "rowspan"),
            header: name == "th",
            alignment: html_cell_alignment(&attrs),
            inlines: parse_inlines_ctx(inner.trim(), footnotes),
        });
        cursor = end.saturating_add(closing_tag.len()).min(row.len());
    }
    cells
}

fn html_span(attrs: &str, name: &str) -> usize {
    html_attr(attrs, name)
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, MAX_TABLE_SPAN)
}

fn html_cell_alignment(attrs: &str) -> TableAlignment {
    let align = html_attr(attrs, "align")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(align.as_str(), "left" | "center" | "right") {
        return match align.as_str() {
            "left" => TableAlignment::Left,
            "center" => TableAlignment::Center,
            _ => TableAlignment::Right,
        };
    }
    let style = html_attr(attrs, "style")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if style.contains("text-align:center") || style.contains("text-align: center") {
        TableAlignment::Center
    } else if style.contains("text-align:right") || style.contains("text-align: right") {
        TableAlignment::Right
    } else if style.contains("text-align:left") || style.contains("text-align: left") {
        TableAlignment::Left
    } else {
        TableAlignment::None
    }
}
