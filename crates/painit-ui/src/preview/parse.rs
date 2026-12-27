use super::*;

/// Parses a Markdown source string into a cacheable [`ParsedMarkdown`] AST.
#[must_use]
pub fn parse_markdown(source: &str) -> ParsedMarkdown {
    parse_note(source, ReadingOptions::default())
}

/// Parses a note the way `options` asks for.
#[must_use]
pub fn parse_note(source: &str, options: ReadingOptions) -> ParsedMarkdown {
    let split = painit_core::split_document(source);
    let body = split.body;
    let body_offset = source.len().saturating_sub(body.len());
    let line_base = usize::try_from(split.body_first_line)
        .unwrap_or(1)
        .saturating_sub(1);
    let lines = mask_comments(
        body.split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line)),
    );
    let line_offsets = source_line_offsets(body, body_offset);
    let mut footnotes = Footnotes {
        line_breaks: options.line_breaks,
        ..Footnotes::default()
    };
    let mut thematic_breaks = Vec::new();
    let blocks = parse_blocks(
        &lines,
        &mut footnotes,
        line_base,
        Some(&mut thematic_breaks),
        Some(&line_offsets),
    );
    let mut blocks = blocks;
    append_footnotes(&mut blocks, footnotes);
    if let Some(block) = property_block(split.frontmatter, options.properties) {
        blocks.insert(0, block);
    }
    ParsedMarkdown {
        blocks,
        thematic_breaks,
        folded_callouts: Arc::new(Mutex::new(HashSet::new())),
        options,
    }
}

/// Byte offsets in `source` where each line of `body` starts.
fn source_line_offsets(body: &str, body_offset: usize) -> Vec<usize> {
    let mut offsets = vec![body_offset];
    for (index, byte) in body.bytes().enumerate() {
        if byte == b'\n' {
            offsets.push(body_offset.saturating_add(index).saturating_add(1));
        }
    }
    offsets
}

/// The frontmatter as a block above the note.
fn property_block(yaml: Option<&str>, display: PropertyDisplay) -> Option<MarkdownBlock> {
    let yaml = yaml?;
    match display {
        PropertyDisplay::Hidden => None,
        PropertyDisplay::Source => Some(MarkdownBlock::CodeBlock {
            language: Some("yaml".to_owned()),
            lines: yaml.lines().map(ToOwned::to_owned).collect(),
        }),
        PropertyDisplay::Table => {
            // Only the frontmatter is needed here; parsing the whole note
            // again would repeat the body scan for nothing.
            let frontmatter = painit_core::parse_yaml(yaml).unwrap_or_default();
            let cell = |text: &str| vec![InlineSpan::Text(text.to_owned())];
            let rows: Vec<_> = crate::panes::property_rows(&frontmatter)
                .into_iter()
                .map(|row| {
                    vec![
                        cell(&row.key),
                        parse_inlines_ctx(&row.value, &mut Footnotes::default()),
                    ]
                })
                .collect();
            (!rows.is_empty()).then(|| MarkdownBlock::Table {
                header: vec![cell("Property"), cell("Value")],
                alignments: vec![TableAlignment::None; 2],
                rows,
            })
        }
    }
}

/// Stands for a line break that is shown, in the joined text of a paragraph.
const SHOWN_BREAK: char = '\u{2028}';

/// Joins the lines of a paragraph. A line that ends in two spaces or a
/// backslash always breaks.
fn join_lines(lines: &[&str], breaks: LineBreaks) -> String {
    let mut joined = String::new();
    let last = lines.len().saturating_sub(1);
    for (index, line) in lines.iter().enumerate() {
        let text = line.trim();
        if index == last {
            joined.push_str(text);
            break;
        }
        let slash = text.strip_suffix('\\').filter(|rest| !rest.ends_with('\\'));
        joined.push_str(slash.unwrap_or(text));
        let shown = breaks == LineBreaks::Keep || slash.is_some() || line.ends_with("  ");
        joined.push(if shown { SHOWN_BREAK } else { ' ' });
    }
    joined
}

/// Turns the breaks inside styled text into spans of their own, and those
/// inside anything else, such as a link, into spaces.
fn resolve_breaks(spans: Vec<InlineSpan>) -> Vec<InlineSpan> {
    fn split(out: &mut Vec<InlineSpan>, text: &str, span: impl Fn(String) -> InlineSpan) {
        for (index, line) in text.split(SHOWN_BREAK).enumerate() {
            if index > 0 {
                out.push(InlineSpan::LineBreak);
            }
            if !line.is_empty() {
                out.push(span(line.to_owned()));
            }
        }
    }
    let spaced = |text: String| text.replace(SHOWN_BREAK, " ");
    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        match span {
            InlineSpan::Bold(text) => split(&mut out, &text, InlineSpan::Bold),
            InlineSpan::Italic(text) => split(&mut out, &text, InlineSpan::Italic),
            InlineSpan::Strike(text) => split(&mut out, &text, InlineSpan::Strike),
            InlineSpan::Highlight { text, color } => {
                split(&mut out, &text, |text| InlineSpan::Highlight {
                    text,
                    color,
                });
            }
            InlineSpan::Math { tex, display } => out.push(InlineSpan::Math {
                tex: spaced(tex),
                display,
            }),
            InlineSpan::Link { text, url } => out.push(InlineSpan::Link {
                text: spaced(text),
                url: spaced(url),
            }),
            InlineSpan::WikiLink { target, label } => out.push(InlineSpan::WikiLink {
                target: spaced(target),
                label: spaced(label),
            }),
            other => out.push(other),
        }
    }
    out
}

/// Renders a pre-parsed [`ParsedMarkdown`] AST into a GPUI element.

// ---------------------------------------------------------------------------
// Block parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Footnotes {
    definitions: Vec<(String, Vec<String>, usize)>,
    numbers: Vec<(String, usize)>,
    callouts: usize,
    /// Containers around the text being parsed; see [`MAX_NESTING`].
    nesting: usize,
    line_breaks: LineBreaks,
}

/// How deep HTML and callouts may nest. Parsing and rendering both recurse
/// once per level, so markup past this depth stays as literal text instead of
/// overflowing the stack.
const MAX_NESTING: usize = 32;

/// The largest `colspan` or `rowspan` a cell may ask for, which is the limit
/// HTML itself sets on `colspan`.
pub(super) const MAX_TABLE_SPAN: usize = 1_000;

impl Footnotes {
    fn number_for(&mut self, label: &str) -> usize {
        if let Some((_, number)) = self.numbers.iter().find(|(name, _)| name == label) {
            return *number;
        }
        let number = self.numbers.len().saturating_add(1);
        self.numbers.push((label.to_owned(), number));
        number
    }

    const fn at_nesting_limit(&self) -> bool {
        self.nesting >= MAX_NESTING
    }

    const fn next_callout(&mut self) -> usize {
        let index = self.callouts;
        self.callouts = self.callouts.saturating_add(1);
        index
    }
}

fn setext_underline(line: &str) -> Option<u8> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let first = trimmed.chars().next()?;
    let level = match first {
        '=' => 1,
        '-' => 2,
        _ => return None,
    };
    trimmed.chars().all(|ch| ch == first).then_some(level)
}

fn setext_heading(lines: &[String], index: usize) -> Option<(u8, &str)> {
    let current = lines.get(index)?.trim();
    if current.is_empty()
        || current.starts_with('>')
        || current.starts_with('#')
        || current.starts_with('`')
        || current.starts_with('~')
        || current.starts_with('|')
        || current.starts_with('<')
        || list_marker_starts_list(current)
        || is_horizontal_rule(current)
        || block_embed(current).is_some()
    {
        return None;
    }
    let next = lines.get(index.saturating_add(1))?;
    let level = setext_underline(next)?;
    Some((level, current))
}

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
struct TagPairs {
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
fn parse_html_inline(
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
struct HtmlLines {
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

fn parse_html_blocks(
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
            let blocks =
                parse_nested_blocks(&body_lines, footnotes, line_base.saturating_add(index));
            let mut out = vec![MarkdownBlock::Details {
                open,
                summary,
                blocks,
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

fn parse_nested_blocks(
    lines: &[String],
    footnotes: &mut Footnotes,
    line_base: usize,
) -> Vec<MarkdownBlock> {
    footnotes.nesting = footnotes.nesting.saturating_add(1);
    let blocks = parse_blocks(lines, footnotes, line_base, None, None);
    footnotes.nesting = footnotes.nesting.saturating_sub(1);
    blocks
}

#[allow(
    clippy::too_many_lines,
    reason = "One block parser keeps the Obsidian block ordering visible in one place"
)]
fn parse_blocks(
    lines: &[String],
    footnotes: &mut Footnotes,
    line_base: usize,
    mut breaks: Option<&mut Vec<usize>>,
    line_offsets: Option<&[usize]>,
) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let mut index = 0;
    let mut html_lines = None;
    while let Some(line) = lines.get(index).map(String::as_str) {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            blocks.push(MarkdownBlock::Blank);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((html_blocks, consumed)) =
            parse_html_blocks(lines, index, &mut html_lines, footnotes, line_base)
        {
            blocks.extend(html_blocks);
            index = index.saturating_add(consumed);
            continue;
        }

        if let Some((level, text)) = setext_heading(lines, index) {
            blocks.push(MarkdownBlock::Heading {
                level,
                inlines: parse_inlines_with_ref(text, footnotes),
            });
            index = index.saturating_add(2);
            continue;
        }

        if let Some((marker, length, language)) = fence_start(trimmed) {
            let mut code = Vec::new();
            index = index.saturating_add(1);
            while let Some(next) = lines.get(index).map(String::as_str) {
                if closes_fence(next, marker, length) {
                    index = index.saturating_add(1);
                    break;
                }
                code.push(next.to_owned());
                index = index.saturating_add(1);
            }
            blocks.push(MarkdownBlock::CodeBlock {
                language,
                lines: code,
            });
            continue;
        }

        if let Some((tex, consumed)) = math_block(lines, index) {
            blocks.push(MarkdownBlock::Math { tex });
            index = index.saturating_add(consumed);
            continue;
        }

        if let Some((label, rest, consumed)) = footnote_definition(lines, index) {
            footnotes
                .definitions
                .push((label, rest, line_base.saturating_add(index)));
            index = index.saturating_add(consumed);
            continue;
        }

        if is_horizontal_rule(trimmed) {
            record_thematic_break(&mut breaks, line_offsets, index);
            blocks.push(MarkdownBlock::HorizontalRule);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((level, text)) = atx_heading(trimmed) {
            blocks.push(MarkdownBlock::Heading {
                level,
                inlines: parse_inlines_with_ref(text, footnotes),
            });
            index = index.saturating_add(1);
            continue;
        }

        if let Some((table, consumed)) = parse_table(lines, index, footnotes) {
            blocks.push(table);
            index = index.saturating_add(consumed);
            continue;
        }

        if trimmed.starts_with('>') {
            let quote_start = index;
            let mut quote_lines = Vec::new();
            while let Some(next) = lines.get(index).map(String::as_str) {
                if !next.trim_start().starts_with('>') {
                    break;
                }
                quote_lines.push(next);
                index = index.saturating_add(1);
            }
            if !footnotes.at_nesting_limit()
                && let Some((type_name, fold, title)) = quote_lines.first().and_then(|line| {
                    parse_callout_header(line.trim_start().trim_start_matches('>'))
                })
            {
                let body: Vec<String> = quote_lines
                    .iter()
                    .skip(1)
                    .map(|line| strip_quote_prefix(line).to_owned())
                    .collect();
                let index = footnotes.next_callout();
                let children = parse_nested_blocks(
                    &body,
                    footnotes,
                    line_base.saturating_add(quote_start).saturating_add(1),
                );
                blocks.push(MarkdownBlock::Callout {
                    type_name: type_name.clone(),
                    callout_type: canonical_callout_type(&type_name),
                    title,
                    fold,
                    blocks: children,
                    index,
                });
            } else {
                let quoted: Vec<&str> = quote_lines
                    .iter()
                    .map(|line| strip_quote_prefix(line))
                    .collect();
                let joined = join_lines(&quoted, footnotes.line_breaks);
                blocks.push(MarkdownBlock::Blockquote {
                    inlines: parse_inlines_with_ref(&joined, footnotes),
                });
            }
            continue;
        }

        if let Some(embed) = block_embed(trimmed) {
            blocks.push(MarkdownBlock::Embed(embed));
            index = index.saturating_add(1);
            continue;
        }

        if list_marker_starts_list(trimmed) {
            let mut items = Vec::new();
            let mut next_index = index;
            while let Some(next) = lines.get(next_index).map(String::as_str) {
                let indent_level = leading_indent_columns(next) / 2;
                let trimmed_item = next.trim_start();
                let Some((marker, text)) = list_marker(trimmed_item) else {
                    break;
                };
                items.push(parse_list_item(
                    marker,
                    indent_level,
                    line_base.saturating_add(next_index).saturating_add(1),
                    text,
                    footnotes,
                ));
                next_index = next_index.saturating_add(1);
            }
            blocks.push(MarkdownBlock::List { items });
            index = next_index;
            continue;
        }

        let mut paragraph_lines = Vec::new();
        while let Some(line) = lines.get(index).map(String::as_str) {
            let next = line.trim();
            if next.is_empty()
                || fence_start(next).is_some()
                || math_block(lines, index).is_some()
                || atx_heading(next).is_some()
                || next.starts_with('>')
                || list_marker_starts_list(next)
                || is_horizontal_rule(next)
                || block_embed(next).is_some()
                || footnote_definition(lines, index).is_some()
                || table_starts(lines, index)
            {
                break;
            }
            paragraph_lines.push(line);
            index = index.saturating_add(1);
        }
        let joined = join_lines(&paragraph_lines, footnotes.line_breaks);
        blocks.push(MarkdownBlock::Paragraph {
            inlines: parse_inlines_with_ref(&joined, footnotes),
        });
    }
    blocks
}

/// Records a top-level thematic break's source offset when recording is on.
fn record_thematic_break(
    breaks: &mut Option<&mut Vec<usize>>,
    line_offsets: Option<&[usize]>,
    index: usize,
) {
    if let Some(breaks) = breaks.as_deref_mut()
        && let Some(offset) = line_offsets.and_then(|offsets| offsets.get(index))
    {
        breaks.push(*offset);
    }
}

fn append_footnotes(blocks: &mut Vec<MarkdownBlock>, mut footnotes: Footnotes) {
    if footnotes.definitions.is_empty() {
        return;
    }
    // A definition nobody referenced still gets a number, after the ones
    // that were referenced, so nothing silently disappears.
    let definitions = std::mem::take(&mut footnotes.definitions);
    let mut ordered: Vec<(String, Vec<String>, usize, usize)> = Vec::new();
    for (label, lines, line) in definitions {
        let number = footnotes.number_for(&label);
        ordered.push((label, lines, number, line));
    }
    ordered.sort_by_key(|(_, _, number, _)| *number);
    let notes = ordered
        .into_iter()
        .map(|(label, lines, number, line)| Footnote {
            number,
            label,
            line: u32::try_from(line.saturating_add(1)).unwrap_or(u32::MAX),
            blocks: parse_blocks(&lines, &mut footnotes, line, None, None),
        })
        .collect();
    blocks.push(MarkdownBlock::Footnotes { notes });
}

fn mask_comments<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_comment = false;
    let mut fence: Option<(u8, usize)> = None;
    for line in lines {
        let trimmed = line.trim();
        if let Some((marker, length)) = fence {
            out.push(line.to_owned());
            if closes_fence(trimmed, marker, length) {
                fence = None;
            }
            continue;
        }
        if let Some((marker, length, _)) = fence_start(trimmed) {
            fence = Some((marker, length));
            out.push(line.to_owned());
            continue;
        }
        // Most lines hold neither a comment nor code, so they pass through
        // without a scan or a second allocation.
        if !in_comment && !line.contains('%') && !line.contains('`') {
            out.push(line.to_owned());
            continue;
        }
        let bytes = line.as_bytes();
        let mut masked = String::with_capacity(line.len());
        let mut cursor = 0_usize;
        let mut copied = 0_usize;
        let mut in_code = false;
        while cursor < bytes.len() {
            if in_comment {
                if bytes.get(cursor) == Some(&b'%') && bytes.get(cursor + 1) == Some(&b'%') {
                    in_comment = false;
                    cursor += 2;
                    copied = cursor;
                } else {
                    cursor += 1;
                }
                continue;
            }
            if !in_code && bytes.get(cursor) == Some(&b'%') && bytes.get(cursor + 1) == Some(&b'%')
            {
                masked.push_str(line.get(copied..cursor).unwrap_or_default());
                in_comment = true;
                cursor += 2;
                continue;
            }
            if bytes.get(cursor) == Some(&b'`') {
                let run = bytes.get(cursor..).map_or(0, |rest| {
                    rest.iter().take_while(|byte| **byte == b'`').count()
                });
                cursor += run;
                if run == 1 {
                    in_code = !in_code;
                }
                continue;
            }
            cursor += 1;
        }
        if !in_comment {
            masked.push_str(line.get(copied..).unwrap_or_default());
        }
        out.push(masked);
    }
    out
}

fn strip_quote_prefix(line: &str) -> &str {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix('>') else {
        return line;
    };
    rest.strip_prefix(' ').unwrap_or(rest)
}

fn parse_callout_header(line: &str) -> Option<(String, Option<CalloutFold>, String)> {
    let inner = line.trim().strip_prefix("[!")?;
    let close = inner.find(']')?;
    let type_name = inner.get(..close)?.trim().to_owned();
    if type_name.is_empty() {
        return None;
    }
    let mut rest = inner.get(close + 1..)?.trim();
    let fold = match rest.chars().next() {
        Some('-') => {
            rest = rest.get(1..).unwrap_or("").trim();
            Some(CalloutFold::Collapsed)
        }
        Some('+') => {
            rest = rest.get(1..).unwrap_or("").trim();
            Some(CalloutFold::Expanded)
        }
        _ => None,
    };
    let title = if rest.is_empty() {
        callout_default_title(&type_name)
    } else {
        rest.to_owned()
    };
    Some((type_name, fold, title))
}

fn footnote_definition(lines: &[String], index: usize) -> Option<(String, Vec<String>, usize)> {
    let line = lines.get(index)?.trim_start();
    let rest = line.strip_prefix("[^")?;
    let close = rest.find("]:")?;
    let label = rest.get(..close)?.trim().to_owned();
    if label.is_empty() {
        return None;
    }
    let first = rest.get(close + 2..)?.trim().to_owned();
    let mut body = vec![first];
    let mut consumed = 1;
    while let Some(next) = lines.get(index + consumed) {
        if next.trim().is_empty() {
            break;
        }
        if next.starts_with("    ") || next.starts_with('\t') {
            body.push(next.trim_start().to_owned());
            consumed += 1;
        } else {
            break;
        }
    }
    Some((label, body, consumed))
}

fn parse_table(
    lines: &[String],
    index: usize,
    footnotes: &mut Footnotes,
) -> Option<(MarkdownBlock, usize)> {
    let header_line = lines.get(index)?.trim();
    let delimiter = lines.get(index.saturating_add(1))?.trim();
    if !header_line.contains('|') || !delimiter.contains('|') {
        return None;
    }
    let alignments = parse_table_delimiter(delimiter)?;
    let header = split_table_row(header_line)
        .into_iter()
        .map(|cell| parse_inlines_ctx(&cell, footnotes))
        .collect::<Vec<_>>();
    if header.len() != alignments.len() {
        return None;
    }
    let mut rows = Vec::new();
    let mut consumed = 2;
    while let Some(row) = lines.get(index + consumed).map(String::as_str) {
        let row = row.trim();
        if row.is_empty() || !row.contains('|') {
            break;
        }
        let cells = split_table_row(row);
        let mut parsed = Vec::new();
        for (ix, cell) in cells.iter().enumerate() {
            if ix >= alignments.len() {
                break;
            }
            parsed.push(parse_inlines_ctx(cell, footnotes));
        }
        while parsed.len() < alignments.len() {
            parsed.push(Vec::new());
        }
        rows.push(parsed);
        consumed += 1;
    }
    Some((
        MarkdownBlock::Table {
            header,
            alignments,
            rows,
        },
        consumed,
    ))
}

fn table_starts(lines: &[String], index: usize) -> bool {
    lines.get(index).is_some_and(|header| {
        lines
            .get(index.saturating_add(1))
            .is_some_and(|delimiter| is_table_start(header, delimiter))
    })
}

pub(super) fn is_table_start(header: &str, delimiter: &str) -> bool {
    let (header, delimiter) = (header.trim(), delimiter.trim());
    header.contains('|')
        && delimiter.contains('|')
        && parse_table_delimiter(delimiter).is_some()
        && split_table_row(header).len() == split_table_row(delimiter).len()
}

fn parse_table_delimiter(line: &str) -> Option<Vec<TableAlignment>> {
    let cells = split_table_row(line);
    if cells.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(cells.len());
    for cell in cells {
        let cell = cell.trim();
        if cell.is_empty() || !cell.chars().all(|c| c == '-' || c == ':') {
            return None;
        }
        let left = cell.starts_with(':');
        let right = cell.ends_with(':');
        out.push(match (left, right) {
            (true, true) => TableAlignment::Center,
            (true, false) => TableAlignment::Left,
            (false, true) => TableAlignment::Right,
            (false, false) => TableAlignment::None,
        });
    }
    Some(out)
}

/// Splits a row at its unescaped pipes. Only `\|` is consumed here; every
/// other backslash stays for the inline parser, code and math.
#[must_use]
pub(super) fn split_table_row(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut ends_with_pipe = false;
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        ends_with_pipe = ch == '|';
        match ch {
            '\\' => match chars.next() {
                Some('|') => cell.push('|'),
                Some(next) => cell.extend(['\\', next]),
                None => cell.push('\\'),
            },
            '|' => cells.push(std::mem::take(&mut cell)),
            _ => cell.push(ch),
        }
    }
    // The closing pipe of the row does not start another cell.
    if !ends_with_pipe {
        cells.push(cell);
    }
    cells
}

fn block_embed(line: &str) -> Option<Embed> {
    if let Some(inner) = line.strip_prefix("![[") {
        let inner = inner.strip_suffix("]]")?;
        return Some(embed_from_wikilink(inner));
    }
    let inner = line.strip_prefix("![")?;
    let close = inner.find("](")?;
    let label = inner.get(..close)?;
    let rest = inner.get(close + 2..)?;
    let end = rest.find(')')?;
    Some(embed_from_markdown(label, rest.get(..end)?))
}

fn embed_from_wikilink(body: &str) -> Embed {
    let (target, alias) = body
        .split_once('|')
        .map_or((body, ""), |(target, alias)| (target, alias));
    let (label, width, height) = media::alias_parts(alias);
    Embed {
        target: target.trim().to_owned(),
        label,
        image: matches!(media::kind_for(target), MediaKind::Image),
        width,
        height,
    }
}

fn embed_from_markdown(label: &str, target: &str) -> Embed {
    let (label, width, height) = media::alias_parts(label);
    Embed {
        target: target.trim().to_owned(),
        label,
        image: true,
        width,
        height,
    }
}

fn split_block_ref(text: &str) -> (String, Option<String>) {
    let trimmed = text.trim_end();
    if let Some(caret) = trimmed.rfind('^') {
        let id = trimmed.get(caret + 1..).unwrap_or("").trim();
        let separated = caret == 0
            || trimmed
                .get(..caret)
                .and_then(|prefix| prefix.chars().next_back())
                .is_some_and(char::is_whitespace);
        if !id.is_empty()
            && separated
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            let before = trimmed.get(..caret).unwrap_or("").trim_end().to_owned();
            return (before, Some(id.to_owned()));
        }
    }
    (text.to_owned(), None)
}

// ---------------------------------------------------------------------------
// Inline parsing
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(super) fn parse_inlines(text: &str) -> Vec<InlineSpan> {
    parse_inlines_ctx(text, &mut Footnotes::default())
}

#[allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "The inline scanner is a single delimiter dispatch table; splitting it obscures order"
)]
fn parse_inlines_ctx(text: &str, footnotes: &mut Footnotes) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut cursor = 0_usize;
    let mut closers = Closers::default();
    let mut pairs = None;

    while cursor < text.len() {
        let rest = text.get(cursor..).unwrap_or_default();
        let Some(offset) = next_special(rest) else {
            push_plain_span(&mut spans, rest);
            break;
        };
        if offset > 0 {
            push_plain_span(&mut spans, rest.get(..offset).unwrap_or_default());
            cursor = cursor.saturating_add(offset);
            continue;
        }

        if rest.starts_with(SHOWN_BREAK) {
            spans.push(InlineSpan::LineBreak);
            cursor = cursor.saturating_add(SHOWN_BREAK.len_utf8());
            continue;
        }

        if rest.starts_with('<')
            && let Some((parsed, consumed)) = parse_html_inline(text, cursor, &mut pairs, footnotes)
        {
            spans.extend(parsed);
            cursor = cursor.saturating_add(consumed);
            continue;
        }

        if let Some(escaped) = rest.strip_prefix('\\')
            && let Some(ch) = escaped.chars().next()
            && ch.is_ascii_punctuation()
        {
            let len = 1 + ch.len_utf8();
            append_text(&mut spans, rest.get(1..len).unwrap_or_default());
            cursor = cursor.saturating_add(len);
            continue;
        }

        if rest.starts_with('`') {
            let run = rest.chars().take_while(|ch| *ch == '`').count();
            let after_open = rest.get(run..).unwrap_or_default();
            let from = cursor.saturating_add(run);
            if let Some(end) = closers.code(text, from, run) {
                let raw = after_open.get(..end).unwrap_or_default();
                let code = normalize_code_span(raw);
                spans.push(InlineSpan::Code(code));
                cursor = cursor
                    .saturating_add(run)
                    .saturating_add(end)
                    .saturating_add(run);
                continue;
            }
            append_text(&mut spans, rest.get(..run).unwrap_or_default());
            cursor = cursor.saturating_add(run);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("![[")
            && let Some(end) = closers.wiki.find(text, cursor.saturating_add(3))
        {
            spans.push(InlineSpan::Embed(embed_from_wikilink(
                inner.get(..end).unwrap_or_default(),
            )));
            cursor = cursor.saturating_add(end).saturating_add(5);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("[[")
            && let Some(end) = closers.wiki.find(text, cursor.saturating_add(2))
        {
            let body = inner.get(..end).unwrap_or_default();
            let (target, label) = body
                .split_once('|')
                .map_or((body, body), |(target, label)| (target, label));
            spans.push(InlineSpan::WikiLink {
                target: target.trim().to_owned(),
                label: wikilink_label(label.trim()),
            });
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if rest.starts_with("**") || rest.starts_with("__") {
            if let Some((span, len)) = closers.emphasis(rest, previous_char(text, cursor)) {
                spans.push(span);
                cursor = cursor.saturating_add(len);
                continue;
            }
            let run = rest
                .chars()
                .take_while(|ch| *ch == rest.chars().next().unwrap_or('*'))
                .count();
            append_text(&mut spans, rest.get(..run).unwrap_or_default());
            cursor = cursor.saturating_add(run);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("~~")
            && let Some(end) = closers.strike.find(text, cursor.saturating_add(2))
        {
            spans.push(InlineSpan::Strike(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("==")
            && let Some(end) = closers.highlight.find(text, cursor.saturating_add(2))
        {
            let raw = inner.get(..end).unwrap_or_default();
            let (color, start) =
                HighlightColor::leading(raw).map_or((None, 0), |(c, n)| (Some(c), n));
            spans.push(InlineSpan::Highlight {
                text: raw.get(start..).unwrap_or_default().to_owned(),
                color,
            });
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("$$")
            && let Some(end) = closers.display_math.find(text, cursor.saturating_add(2))
        {
            let tex = inner.get(..end).unwrap_or_default().trim();
            if !tex.is_empty() {
                spans.push(InlineSpan::Math {
                    tex: tex.to_owned(),
                    display: true,
                });
                cursor = cursor.saturating_add(end).saturating_add(4);
                continue;
            }
        }

        if let Some(inner) = rest.strip_prefix('$') {
            let opens = inner
                .chars()
                .next()
                .is_some_and(|character| !character.is_whitespace());
            if opens && let Some(end) = closers.math.find(text, cursor.saturating_add(1)) {
                let tex = inner.get(..end).unwrap_or_default();
                let closes = tex
                    .chars()
                    .next_back()
                    .is_some_and(|character| !character.is_whitespace());
                if !tex.is_empty() && closes {
                    spans.push(InlineSpan::Math {
                        tex: tex.to_owned(),
                        display: false,
                    });
                    cursor = cursor.saturating_add(end).saturating_add(2);
                    continue;
                }
            }
        }

        if let Some(inner) = rest.strip_prefix("[^")
            && let Some(end) = closers.footnote.find(text, cursor.saturating_add(2))
        {
            let label = inner.get(..end).unwrap_or_default().trim();
            let number = footnotes.number_for(label);
            spans.push(InlineSpan::FootnoteRef {
                number,
                label: label.to_owned(),
            });
            cursor = cursor.saturating_add(end).saturating_add(3);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("![")
            && let Some(close) = closers.label.find(text, cursor.saturating_add(2))
            && let Some(rest_after) = inner.get(close + 2..)
            && let Some(end) = closers.paren.find(text, cursor.saturating_add(close + 4))
        {
            spans.push(InlineSpan::Embed(embed_from_markdown(
                inner.get(..close).unwrap_or_default(),
                rest_after.get(..end).unwrap_or_default(),
            )));
            cursor = cursor
                .saturating_add(close)
                .saturating_add(end)
                .saturating_add(5);
            continue;
        }

        if let Some(inner) = rest.strip_prefix('[')
            && let Some(close) = closers.label.find(text, cursor.saturating_add(1))
            && let Some(rest_after) = inner.get(close + 2..)
            && let Some(end) = closers.paren.find(text, cursor.saturating_add(close + 3))
        {
            let label = inner.get(..close).unwrap_or_default().to_owned();
            let url = rest_after.get(..end).unwrap_or_default().to_owned();
            spans.push(InlineSpan::Link { text: label, url });
            cursor = cursor
                .saturating_add(close)
                .saturating_add(end)
                .saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("((")
            && let Some(end) = closers.block_ref.find(text, cursor.saturating_add(2))
        {
            spans.push(InlineSpan::BlockRef(
                inner.get(..end).unwrap_or_default().trim().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if rest.starts_with('#')
            && let Some((tag, len)) = parse_tag(rest)
        {
            spans.push(InlineSpan::Tag(tag));
            cursor = cursor.saturating_add(len);
            continue;
        }

        if rest.starts_with('*') || rest.starts_with('_') {
            if let Some((span, len)) = closers.emphasis(rest, previous_char(text, cursor)) {
                spans.push(span);
                cursor = cursor.saturating_add(len);
                continue;
            }
            let marker = rest.chars().next().unwrap_or('*');
            let run = rest.chars().take_while(|ch| *ch == marker).count();
            append_text(&mut spans, rest.get(..run).unwrap_or_default());
            cursor = cursor.saturating_add(run);
            continue;
        }

        let literal_len = if rest.starts_with("![[")
            || rest.starts_with("[[")
            || rest.starts_with("**")
            || rest.starts_with("__")
            || rest.starts_with("~~")
            || rest.starts_with("==")
            || rest.starts_with("[^")
            || rest.starts_with("((")
            || rest.starts_with("![")
        {
            2
        } else {
            rest.chars().next().map_or(1, char::len_utf8)
        };
        push_plain_span(&mut spans, rest.get(..literal_len).unwrap_or_default());
        cursor = cursor.saturating_add(literal_len);
    }
    resolve_breaks(spans)
}

/// A closing delimiter. The inline scanner only moves forward, so the last
/// match, or the fact that there is none, answers later searches and an
/// unclosed delimiter does not rescan the rest of the text each time.
struct Closer {
    needle: &'static str,
    /// Where the last search started and the match it found.
    last: Option<(usize, Option<usize>)>,
}

impl Closer {
    const fn new(needle: &'static str) -> Self {
        Self { needle, last: None }
    }

    /// The offset past `from` of the next match, as `str::find` returns it.
    fn find(&mut self, text: &str, from: usize) -> Option<usize> {
        let at = match self.last {
            Some((since, found)) if since <= from && found.is_none_or(|at| at >= from) => found,
            _ => {
                let found = text
                    .get(from..)
                    .and_then(|rest| rest.find(self.needle))
                    .map(|offset| from.saturating_add(offset));
                self.last = Some((from, found));
                found
            }
        };
        at.map(|at| at.saturating_sub(from))
    }
}

/// What the inline scanner knows about the closers in one text.
struct Closers {
    wiki: Closer,
    strike: Closer,
    highlight: Closer,
    display_math: Closer,
    math: Closer,
    footnote: Closer,
    label: Closer,
    paren: Closer,
    block_ref: Closer,
    /// Backtick run lengths with no closing run ahead.
    open_code: HashSet<usize>,
    /// Emphasis markers and lengths with no closer ahead.
    open_emphasis: HashSet<(char, usize)>,
}

impl Default for Closers {
    fn default() -> Self {
        Self {
            wiki: Closer::new("]]"),
            strike: Closer::new("~~"),
            highlight: Closer::new("=="),
            display_math: Closer::new("$$"),
            math: Closer::new("$"),
            footnote: Closer::new("]"),
            label: Closer::new("]("),
            paren: Closer::new(")"),
            block_ref: Closer::new("))"),
            open_code: HashSet::new(),
            open_emphasis: HashSet::new(),
        }
    }
}

impl Closers {
    fn code(&mut self, text: &str, from: usize, run: usize) -> Option<usize> {
        if self.open_code.contains(&run) {
            return None;
        }
        let found = find_code_close(text.get(from..)?, run);
        if found.is_none() {
            self.open_code.insert(run);
        }
        found
    }

    fn emphasis(&mut self, rest: &str, previous: Option<char>) -> Option<(InlineSpan, usize)> {
        let marker = rest.chars().next()?;
        let run = marker_run(rest, marker);
        // Inside a word `_` never opens, which says nothing about closers.
        let skipped = marker == '_' && previous.is_some_and(char::is_alphanumeric);
        let spaced = rest
            .get(run..)
            .is_none_or(|inner| inner.is_empty() || inner.starts_with(char::is_whitespace));
        if skipped || spaced || self.open_emphasis.contains(&(marker, run)) {
            return None;
        }
        let found = parse_emphasis(rest, previous);
        if found.is_none() {
            self.open_emphasis.insert((marker, run));
        }
        found
    }
}

/// The offset of the next character that may start something other than
/// plain text, in one pass.
fn next_special(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut token = 0;
    for (at, ch) in text.char_indices() {
        let next = || bytes.get(at.saturating_add(1)).copied();
        let special = match ch {
            '`' | '[' | '$' | '<' | '\\' | '*' | SHOWN_BREAK => true,
            '!' => next() == Some(b'['),
            '~' => next() == Some(b'~'),
            '=' => next() == Some(b'='),
            '(' => next() == Some(b'('),
            '_' => next() == Some(b'_') || tag_boundary(text, at),
            '#' => tag_boundary(text, at),
            _ => false,
        };
        if special && !in_bare_url(text.get(token..at).unwrap_or_default()) {
            return Some(at);
        }
        if ch.is_whitespace() {
            token = at.saturating_add(ch.len_utf8());
        }
    }
    None
}

fn tag_boundary(text: &str, at: usize) -> bool {
    if at == 0 {
        return true;
    }
    text.get(..at)
        .and_then(|prefix| prefix.chars().next_back())
        .is_some_and(|c| !c.is_alphanumeric() && c != '_' && c != '#')
}

fn parse_tag(rest: &str) -> Option<(String, usize)> {
    let body = rest.strip_prefix('#')?;
    let mut chars = body.char_indices();
    let (_, first) = chars.next()?;
    if !(first.is_alphanumeric() || first == '_') {
        return None;
    }
    let mut end = first.len_utf8();
    for (ix, ch) in chars {
        if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/') {
            end = ix.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
    Some((
        format!("#{}", body.get(..end).unwrap_or_default()),
        end.saturating_add(1),
    ))
}

fn wikilink_label(label: &str) -> String {
    let Some((target, subpath)) = label.split_once('#') else {
        return label.to_owned();
    };
    if subpath.is_empty() {
        return target.to_owned();
    }
    format!("{target} > {subpath}")
}

fn previous_char(text: &str, cursor: usize) -> Option<char> {
    text.get(..cursor)?.chars().next_back()
}

fn append_text(spans: &mut Vec<InlineSpan>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(InlineSpan::Text(existing)) = spans.last_mut() {
        existing.push_str(text);
    } else {
        spans.push(InlineSpan::Text(text.to_owned()));
    }
}

fn push_plain_span(spans: &mut Vec<InlineSpan>, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut cursor = 0_usize;
    let mut url = next_bare_url(text, 0);
    let mut email = next_bare_email(text, 0);
    loop {
        // Each kind is searched again only once the last find is behind.
        if url.as_ref().is_some_and(|link| link.start < cursor) {
            url = next_bare_url(text, cursor);
        }
        if email.as_ref().is_some_and(|link| link.start < cursor) {
            email = next_bare_email(text, cursor);
        }
        let link = match (&url, &email) {
            (Some(url), Some(email)) if email.start < url.start => email,
            (Some(url), _) => url,
            (None, Some(email)) => email,
            (None, None) => break,
        };
        if link.start > cursor {
            append_text(spans, text.get(cursor..link.start).unwrap_or_default());
        }
        let label = text
            .get(link.start..link.end)
            .unwrap_or_default()
            .to_owned();
        let url = if link.email {
            format!("mailto:{label}")
        } else {
            label.clone()
        };
        spans.push(InlineSpan::Link { text: label, url });
        cursor = link.end;
    }
    if cursor < text.len() {
        append_text(spans, text.get(cursor..).unwrap_or_default());
    }
}

struct Autolink {
    start: usize,
    end: usize,
    email: bool,
}

/// The next `http://` or `https://` link at or after `from`.
fn next_bare_url(text: &str, from: usize) -> Option<Autolink> {
    let mut search = from;
    let start = loop {
        let separator = search.saturating_add(text.get(search..)?.find("://")?);
        let before = text.get(from..separator)?;
        let scheme = ["https", "http"].iter().find_map(|scheme| {
            let at = before.len().checked_sub(scheme.len())?;
            before
                .get(at..)?
                .eq_ignore_ascii_case(scheme)
                .then_some(from.saturating_add(at))
        });
        if let Some(at) = scheme
            && !text
                .get(..at)
                .and_then(|prefix| prefix.chars().next_back())
                .is_some_and(char::is_alphanumeric)
        {
            break at;
        }
        search = separator.saturating_add(3);
    };
    let rest = text.get(start..)?;
    let mut end = rest
        .char_indices()
        .find(|(_, ch)| ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\''))
        .map_or(rest.len(), |(index, _)| index);
    // Closing brackets with no partner are not part of the link.
    let count = |needle: char| rest.get(..end).unwrap_or_default().matches(needle).count();
    let mut parens = count(')').saturating_sub(count('('));
    let mut brackets = count(']').saturating_sub(count('['));
    while let Some(ch) = rest.get(..end).and_then(|link| link.chars().next_back()) {
        match ch {
            '.' | ',' | ';' | ':' | '!' | '?' => {}
            ')' if parens > 0 => parens = parens.saturating_sub(1),
            ']' if brackets > 0 => brackets = brackets.saturating_sub(1),
            _ => break,
        }
        end = end.saturating_sub(ch.len_utf8());
    }
    (end > 0).then_some(Autolink {
        start,
        end: start.saturating_add(end),
        email: false,
    })
}

fn next_bare_email(text: &str, from: usize) -> Option<Autolink> {
    let mut search = from;
    while let Some(found) = text.get(search..).and_then(|rest| rest.find('@')) {
        let at = search.saturating_add(found);
        let mut local_start = at;
        while local_start > from {
            let ch = text
                .get(local_start.saturating_sub(1)..local_start)?
                .chars()
                .next()?;
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '%' | '+' | '-') {
                local_start = local_start.saturating_sub(1);
            } else {
                break;
            }
        }
        let local = text.get(local_start..at).unwrap_or_default();
        let local = local.trim_matches('.');
        let local_start = local_start.saturating_add(
            text.get(local_start..at)
                .unwrap_or_default()
                .len()
                .saturating_sub(local.len()),
        );
        if local.is_empty() {
            search = at.saturating_add(1);
            continue;
        }
        let domain_start = at.saturating_add(1);
        let mut domain_end = domain_start;
        while domain_end < text.len() {
            let Some(ch) = text.get(domain_end..).and_then(|s| s.chars().next()) else {
                break;
            };
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-') {
                domain_end = domain_end.saturating_add(ch.len_utf8());
            } else {
                break;
            }
        }
        let domain = text.get(domain_start..domain_end).unwrap_or_default();
        let domain = domain.trim_end_matches('.');
        let domain_end = domain_start.saturating_add(domain.len());
        let valid_domain = domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
            && !domain.ends_with('-')
            && domain.split('.').all(|label| !label.is_empty());
        let before_ok = local_start == from
            || text
                .get(..local_start)
                .and_then(|prefix| prefix.chars().next_back())
                .is_some_and(|prev| {
                    !(prev.is_ascii_alphanumeric() || matches!(prev, '.' | '_' | '%' | '+' | '-'))
                });
        let after_ok = domain_end >= text.len()
            || text
                .get(domain_end..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|next| {
                    !(next.is_ascii_alphanumeric() || matches!(next, '.' | '-' | '_'))
                });
        if valid_domain && before_ok && after_ok && domain_end > domain_start {
            return Some(Autolink {
                start: local_start,
                end: domain_end,
                email: true,
            });
        }
        search = at.saturating_add(1);
    }
    None
}

/// Whether what follows `token`, the text since the last space, is part of a
/// bare URL.
fn in_bare_url(token: &str) -> bool {
    token.starts_with("http://") || token.starts_with("https://")
}

fn find_code_close(text: &str, run: usize) -> Option<usize> {
    let needle = "`".repeat(run);
    let mut from = 0;
    while let Some(found) = text.get(from..).and_then(|rest| rest.find(&needle)) {
        let at = from.saturating_add(found);
        if is_escaped(text, at) {
            from = at.saturating_add(1);
            continue;
        }
        let total = text
            .get(at..)
            .map_or(0, |rest| rest.chars().take_while(|ch| *ch == '`').count());
        if total == run {
            return Some(at);
        }
        from = at.saturating_add(total.max(1));
    }
    None
}

fn normalize_code_span(raw: &str) -> String {
    let mut code = raw.replace(['\n', SHOWN_BREAK], " ");
    if code.starts_with(' ')
        && code.ends_with(' ')
        && code.len() >= 2
        && code.chars().any(|ch| ch != ' ')
    {
        code = code
            .get(1..code.len().saturating_sub(1))
            .unwrap_or(&code)
            .to_owned();
    }
    code
}

fn is_escaped(text: &str, at: usize) -> bool {
    let mut slashes = 0;
    for ch in text.get(..at).unwrap_or_default().chars().rev() {
        if ch == '\\' {
            slashes += 1;
        } else {
            break;
        }
    }
    slashes % 2 == 1
}

fn marker_run(text: &str, marker: char) -> usize {
    text.chars().take_while(|ch| *ch == marker).count()
}

fn parse_emphasis(rest: &str, previous: Option<char>) -> Option<(InlineSpan, usize)> {
    let marker = rest.chars().next().filter(|ch| matches!(ch, '*' | '_'))?;
    if marker == '_' && previous.is_some_and(char::is_alphanumeric) {
        return None;
    }
    let run = marker_run(rest, marker);
    if run == 0 || run > 3 {
        return None;
    }
    let len = run;
    let inner = rest.get(len..)?;
    if inner.is_empty() || inner.starts_with(char::is_whitespace) {
        return None;
    }
    let mut from = 0;
    while let Some(found) = inner.get(from..).and_then(|tail| tail.find(marker)) {
        let at = from.saturating_add(found);
        let closing_run = marker_run(inner.get(at..).unwrap_or_default(), marker);
        let before = inner.get(..at).and_then(|s| s.chars().next_back());
        let after = inner
            .get(at.saturating_add(closing_run)..)
            .and_then(|s| s.chars().next());
        let closes = !is_escaped(inner, at)
            && before.is_some_and(|ch| !ch.is_whitespace())
            && closing_run >= len
            && (marker != '_' || !after.is_some_and(char::is_alphanumeric));
        if closes {
            let close_start = at.saturating_add(closing_run.saturating_sub(len));
            let content = inner.get(..close_start).unwrap_or_default();
            if content.is_empty() || content.ends_with(char::is_whitespace) {
                from = at.saturating_add(closing_run.max(1));
                continue;
            }
            let span = match len {
                1 => InlineSpan::Italic(content.to_owned()),
                _ => InlineSpan::Bold(content.to_owned()),
            };
            let total = len.saturating_add(close_start).saturating_add(len);
            return Some((span, total));
        }
        from = at.saturating_add(closing_run.max(1));
    }
    None
}

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Small parsers shared with tests
// ---------------------------------------------------------------------------

fn math_block(lines: &[String], index: usize) -> Option<(String, usize)> {
    let trimmed = lines.get(index)?.trim();
    if !trimmed.starts_with("$$") {
        return None;
    }
    if trimmed.len() > 4
        && trimmed.ends_with("$$")
        && let Some(tex) = trimmed.get(2..trimmed.len().saturating_sub(2))
    {
        return Some((tex.trim().to_owned(), 1));
    }
    if trimmed != "$$" {
        return None;
    }
    let mut content = Vec::new();
    let mut cursor = index.saturating_add(1);
    while let Some(line) = lines.get(cursor).map(String::as_str) {
        if line.trim() == "$$" {
            return Some((
                content.join("\n").trim().to_owned(),
                cursor.saturating_sub(index).saturating_add(1),
            ));
        }
        content.push(line.to_owned());
        cursor = cursor.saturating_add(1);
    }
    None
}

fn fence_start(line: &str) -> Option<(u8, usize, Option<String>)> {
    let marker = *line.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = line.bytes().take_while(|byte| *byte == marker).count();
    // A backtick in the info string makes the line inline code instead.
    if len < 3 || (marker == b'`' && line.get(len..).is_some_and(|info| info.contains('`'))) {
        return None;
    }
    let language = line
        .get(len..)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    Some((marker, len, language))
}

fn closes_fence(line: &str, marker: u8, opening_len: usize) -> bool {
    let trimmed = line.trim();
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    len >= opening_len
        && trimmed
            .get(len..)
            .is_some_and(|rest| rest.trim().is_empty())
}

pub(super) fn is_horizontal_rule(line: &str) -> bool {
    let compact: String = line
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let Some(first) = compact.chars().next() else {
        return false;
    };
    compact.len() >= 3
        && matches!(first, '-' | '*' | '_')
        && compact.chars().all(|character| character == first)
}

pub(super) fn atx_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line.get(hashes..)?;
    if rest.is_empty() {
        return Some((u8::try_from(hashes).unwrap_or(1), ""));
    }
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim_end();
    Some((u8::try_from(hashes).unwrap_or(1), text))
}

fn leading_indent_columns(line: &str) -> usize {
    let mut columns = 0_usize;
    for byte in line.bytes() {
        match byte {
            b' ' => columns = columns.saturating_add(1),
            b'\t' => columns = columns.saturating_add(4),
            _ => break,
        }
    }
    columns
}

pub(super) fn list_marker(line: &str) -> Option<(ListMarker, &str)> {
    for (prefix, marker) in [
        ("- ", ListMarker::Unordered),
        ("* ", ListMarker::Unordered),
        ("+ ", ListMarker::Unordered),
    ] {
        if let Some(rest) = line.strip_prefix(prefix) {
            return Some((marker, rest));
        }
    }
    let (number, rest) = line.split_once(". ")?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = number.parse::<usize>().ok()?;
    Some((ListMarker::Ordered(number), rest))
}

pub(super) fn list_marker_starts_list(line: &str) -> bool {
    match list_marker(line) {
        Some((ListMarker::Unordered, _)) => true,
        Some((ListMarker::Ordered(number), _)) => number == 1,
        None => false,
    }
}

#[allow(
    clippy::option_if_let_else,
    reason = "The checkbox ladder reads more clearly than nested Option combinators"
)]
fn parse_task_box(text: &str) -> Option<(Option<TaskState>, &str)> {
    let mut chars = text.chars();
    if chars.next()? != '[' {
        return None;
    }
    let mark = chars.next()?;
    if chars.next()? != ']' {
        return None;
    }
    let consumed = mark.len_utf8() + 2;
    let rest = text.get(consumed..)?;
    let rest = rest.strip_prefix(' ')?;
    let state = match mark {
        ' ' => TaskState::Unchecked,
        'x' | 'X' => TaskState::Checked,
        other => TaskState::Custom(other),
    };
    Some((Some(state), rest))
}

fn parse_list_item(
    marker: ListMarker,
    indent_level: usize,
    line: usize,
    text: &str,
    footnotes: &mut Footnotes,
) -> ListItem {
    let (task, rest) = parse_task_box(text).unwrap_or((None, text));
    ListItem {
        marker,
        indent_level,
        line,
        task,
        inlines: parse_inlines_with_ref(rest, footnotes),
    }
}

/// Parses the text of a block that may end in a `^block-id`.
fn parse_inlines_with_ref(text: &str, footnotes: &mut Footnotes) -> Vec<InlineSpan> {
    let (text, block_ref) = split_block_ref(text);
    let mut inlines = parse_inlines_ctx(&text, footnotes);
    if let Some(id) = block_ref {
        inlines.push(InlineSpan::BlockRef(id));
    }
    inlines
}
