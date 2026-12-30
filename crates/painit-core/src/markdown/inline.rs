//! Link, tag, and heading scanning inside one Markdown line.
#![allow(
    clippy::wildcard_imports,
    reason = "shares the markdown parser's imports"
)]

use std::borrow::Cow;
use std::collections::BTreeSet;

use super::*;

/// Fenced code block marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fence {
    marker: u8,
    len: usize,
}

impl Fence {
    /// Returns the fence marker character.
    const fn marker(self) -> u8 {
        self.marker
    }
}

/// Fenced code state from line to line, including fences inside blockquotes
/// and callouts.
#[derive(Debug, Default)]
pub(crate) struct FenceState {
    /// The open fence and the number of quote markers around it.
    pub(super) open: Option<(usize, Fence)>,
}

impl FenceState {
    pub(super) const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Returns whether `line` is a fence delimiter or fenced content.
    pub(crate) fn consumes(&mut self, line: &str) -> bool {
        if let Some((depth, fence)) = self.open {
            let (found, rest) = strip_quote_markers(line, depth);
            if found == depth {
                if closes_fence(rest, fence) {
                    self.open = None;
                }
                return true;
            }
            // The quote ended, and the fence with it.
            self.open = None;
        }
        let (depth, rest) = strip_quote_markers(line, usize::MAX);
        self.open = fence_start(rest).map(|fence| (depth, fence));
        self.is_open()
    }
}

/// Removes up to `max` `>` markers, returning how many and the rest.
fn strip_quote_markers(line: &str, max: usize) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    while depth < max {
        let (indent, trimmed) = leading_indent(rest);
        let Some(after) = trimmed
            .strip_prefix('>')
            .filter(|_| indent <= MAX_HEADING_INDENT)
        else {
            break;
        };
        rest = after.strip_prefix([' ', '\t']).unwrap_or(after);
        depth += 1;
    }
    (depth, rest)
}

/// Parsed link plus any warnings produced while scanning it.
pub(super) struct ScannedLink {
    pub(super) link: WikiLink,
    pub(super) warnings: Vec<ParseWarning>,
}

/// Returns the heading a setext underline turns the previous paragraph line
/// into (`===` is H1, `---` is H2).
pub(super) fn setext_heading(previous: Option<(u32, &str)>, underline: &str) -> Option<Heading> {
    let (line_number, previous) = previous?;
    let text = previous.trim();
    if text.is_empty()
        || heading_at(previous, line_number).is_some()
        || text.starts_with(['>', '#', '`', '~', '|', '<'])
        || text.starts_with("%%")
    {
        return None;
    }
    let (indent, underline) = leading_indent(underline);
    if indent > MAX_HEADING_INDENT {
        return None;
    }
    let underline = underline.trim_end();
    let first = underline.chars().next()?;
    if underline.is_empty() || !underline.chars().all(|ch| ch == first) {
        return None;
    }
    let level = match first {
        '=' => HeadingLevel::H1,
        '-' => HeadingLevel::H2,
        _ => return None,
    };
    Some(Heading {
        level,
        text: text.to_owned(),
        line: line_number,
    })
}

/// Returns a heading when `line` is an ATX heading outside indented code.
pub(super) fn heading_at(line: &str, line_number: u32) -> Option<Heading> {
    let (indent, trimmed) = leading_indent(line);
    if indent > MAX_HEADING_INDENT {
        return None;
    }
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > MAX_HEADING_LEVEL {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if rest.is_empty() {
        return Some(Heading {
            level: HeadingLevel::from_hashes(hashes)?,
            text: String::new(),
            line: line_number,
        });
    }
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = trim_closing_hashes(rest.trim());
    Some(Heading {
        level: HeadingLevel::from_hashes(hashes)?,
        text: text.to_owned(),
        line: line_number,
    })
}

/// Removes a trailing run of `#` characters when it is preceded by whitespace.
fn trim_closing_hashes(text: &str) -> &str {
    let trimmed = text.trim_end();
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.len() == trimmed.len() {
        return trimmed;
    }
    if without_hashes.is_empty() || without_hashes.ends_with([' ', '\t']) {
        return without_hashes.trim_end();
    }
    trimmed
}

/// The destination of a `[text](path)` link, an `![](path)` embed, or a
/// `[label]: path` definition that names a file in the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownLink {
    /// One-based line of the note.
    pub line: u32,
    /// Bytes of the path inside the line, without `<>` and without `#heading`.
    pub span: LinkSpan,
    /// The path with `%20` and the like decoded.
    pub path: String,
    /// Whether the destination is written inside `<` and `>`.
    pub bracketed: bool,
}

/// Lists the Markdown links to vault files in `source`, skipping frontmatter,
/// code, and web addresses.
#[must_use]
pub fn markdown_links(source: &str) -> Vec<MarkdownLink> {
    let split = split_document(source);
    let mut links = Vec::new();
    let mut fences = FenceState::default();
    for (index, line) in source.split('\n').enumerate() {
        let number = u32::try_from(index).map_or(u32::MAX, |index| index.saturating_add(1));
        if number < split.body_first_line {
            continue;
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        // A BOM would hide a fence or definition on the first line.
        let bom = if number == 1 { split.bom_bytes } else { 0 };
        let line = line.get(bom..).unwrap_or(line);
        if fences.consumes(line) || !line.contains(']') {
            continue;
        }
        let masked = mask_inline_code(line);
        let definition = masked
            .trim_start()
            .starts_with('[')
            .then(|| masked.find("]:"))
            .flatten();
        let starts = masked
            .match_indices("](")
            .map(|(at, _)| at)
            .chain(definition)
            .map(|at| at.saturating_add(2));
        for start in starts {
            if let Some((span, bracketed)) = destination(&masked, start)
                && let Some(raw) = line.get(span.start..span.end)
                && !raw.is_empty()
                && !raw.contains("://")
                && !raw.starts_with("mailto:")
            {
                links.push(MarkdownLink {
                    line: number,
                    path: crate::attachments::percent_decode(raw),
                    span: LinkSpan {
                        start: span.start.saturating_add(bom),
                        end: span.end.saturating_add(bom),
                    },
                    bracketed,
                });
            }
        }
    }
    links.sort_by_key(|link| (link.line, link.span.start));
    links
}

/// The distinct paths [`markdown_links`] finds.
pub(super) fn file_links(source: &str) -> Vec<String> {
    if !source.contains("](") && !source.contains("]:") {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    markdown_links(source)
        .into_iter()
        .map(|link| link.path)
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

/// Finds the path of the link destination that begins at byte `start`.
fn destination(line: &str, start: usize) -> Option<(LinkSpan, bool)> {
    let rest = line.get(start..)?;
    let start = start.saturating_add(rest.len().saturating_sub(rest.trim_start().len()));
    let rest = rest.trim_start();
    if let Some(inner) = rest.strip_prefix('<') {
        let inner = inner.get(..inner.find('>')?)?;
        let start = start.saturating_add(1);
        let end = start.saturating_add(inner.find('#').unwrap_or(inner.len()));
        return Some((LinkSpan { start, end }, true));
    }
    let mut depth = 0_usize;
    let mut length = rest.len();
    for (at, character) in rest.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' if depth > 0 => depth = depth.saturating_sub(1),
            ')' | ' ' | '\t' => {
                length = at;
                break;
            }
            _ => {}
        }
    }
    let raw = rest.get(..length)?;
    let end = start.saturating_add(raw.find('#').unwrap_or(raw.len()));
    Some((LinkSpan { start, end }, false))
}

/// Detects the opening line of a fenced code block.
fn fence_start(line: &str) -> Option<Fence> {
    let (indent, trimmed) = leading_indent(line);
    if indent > MAX_HEADING_INDENT {
        return None;
    }
    let marker = *trimmed.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    if len < 3 {
        return None;
    }
    // CommonMark forbids backticks in the info string of a backtick fence;
    // such a line is inline code with an unclosed run instead.
    if marker == b'`' && trimmed.get(len..).is_some_and(|rest| rest.contains('`')) {
        return None;
    }
    Some(Fence { marker, len })
}

/// Returns whether `line` closes `fence`.
fn closes_fence(line: &str, fence: Fence) -> bool {
    let (indent, trimmed) = leading_indent(line);
    if indent > MAX_HEADING_INDENT {
        return false;
    }
    let marker = fence.marker();
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    len >= fence.len
        && trimmed
            .get(len..)
            .is_some_and(|rest| rest.trim().is_empty())
}

/// Replaces inline code spans with spaces while preserving byte offsets.
///
/// Lines without a backtick are returned borrowed so parsing prose does not
/// allocate a masked copy per line.
pub(super) fn mask_inline_code(line: &str) -> Cow<'_, str> {
    if !line.as_bytes().contains(&b'`') {
        return Cow::Borrowed(line);
    }
    let bytes = line.as_bytes();
    // Collect every backtick run once. Pairing each run with the next run of
    // equal length is the CommonMark rule; precomputing those links makes the
    // pass linear even for adversarial runs.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes.get(cursor) != Some(&b'`') {
            cursor = cursor.saturating_add(1);
            continue;
        }
        let mut len = 0;
        while bytes.get(cursor.saturating_add(len)) == Some(&b'`') {
            len = len.saturating_add(1);
        }
        runs.push((cursor, len));
        cursor = cursor.saturating_add(len);
    }
    if runs.len() < 2 {
        return Cow::Borrowed(line);
    }

    let mut next_same = vec![None; runs.len()];
    let mut last_seen: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (index, (_, len)) in runs.iter().enumerate().rev() {
        if let Some(slot) = next_same.get_mut(index) {
            *slot = last_seen.insert(*len, index);
        }
    }

    let mut masked = bytes.to_vec();
    let mut index = 0;
    while index < runs.len() {
        let Some(open_run) = runs.get(index) else {
            break;
        };
        if let Some(close) = next_same.get(index).copied().flatten()
            && let Some(close_run) = runs.get(close)
        {
            let open_start = open_run.0;
            let close_end = close_run.0.saturating_add(close_run.1);
            if let Some(slice) = masked.get_mut(open_start..close_end) {
                slice.fill(b' ');
            }
            index = close.saturating_add(1);
        } else {
            index = index.saturating_add(1);
        }
    }

    Cow::Owned(String::from_utf8(masked).unwrap_or_else(|_| line.to_owned()))
}

/// Replaces parsed link spans with spaces so tags cannot be read from links.
pub(super) fn mask_link_spans<'a>(line: &'a str, links: &[ScannedLink]) -> Cow<'a, str> {
    if links.is_empty() {
        return Cow::Borrowed(line);
    }
    let mut masked = String::with_capacity(line.len());
    let mut cursor = 0;
    for link in links {
        let start = link.link.span.start.min(line.len());
        let end = link.link.span.end.min(line.len());
        if start < cursor || end <= start {
            continue;
        }
        if let Some(prefix) = line.get(cursor..start) {
            masked.push_str(prefix);
        }
        masked.push_str(&" ".repeat(end.saturating_sub(start)));
        cursor = end;
    }
    if let Some(suffix) = line.get(cursor..) {
        masked.push_str(suffix);
    }
    Cow::Owned(masked)
}

/// Blanks Markdown link destinations, HTML tags and comments, and autolinks,
/// where a `#` is a fragment or a colour rather than a tag.
pub(super) fn mask_destinations_and_html(line: &str) -> Cow<'_, str> {
    let mut spans: Vec<LinkSpan> = line
        .match_indices("](")
        .filter_map(|(at, _)| {
            let start = at.saturating_add(2);
            let end = closing_parenthesis(line, start)?;
            Some(LinkSpan { start, end })
        })
        .collect();
    spans.extend(line.match_indices('<').filter_map(|(start, _)| {
        let end = start.saturating_add(html_len(line.get(start..)?)?);
        Some(LinkSpan { start, end })
    }));
    spans.extend(definition_destination(line));
    spans.sort_by_key(|span| span.start);
    mask_spans(line, &spans)
}

/// The offset of the `)` ending the link destination and title at `start`.
fn closing_parenthesis(line: &str, start: usize) -> Option<usize> {
    let rest = line.get(start..)?;
    let bracketed = rest.trim_start().strip_prefix('<');
    let skipped = match bracketed {
        Some(inner) => rest.len().saturating_sub(inner.len()) + inner.find('>')?,
        None => 0,
    };
    let mut depth = 0_usize;
    for (at, character) in rest.get(skipped..)?.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' if depth == 0 => return Some(start + skipped + at),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The destination of a `[label]: destination` definition.
fn definition_destination(line: &str) -> Option<LinkSpan> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('[') || trimmed.starts_with("[^") {
        return None;
    }
    let after = line.find("]:")?.saturating_add(2);
    let rest = line.get(after..)?;
    let start = after + rest.len().saturating_sub(rest.trim_start().len());
    let destination = line.get(start..)?;
    let length = destination
        .find(char::is_whitespace)
        .unwrap_or(destination.len());
    Some(LinkSpan {
        start,
        end: start.saturating_add(length),
    })
}

/// The byte length of the HTML tag, comment or autolink `text` starts with.
fn html_len(text: &str) -> Option<usize> {
    if let Some(comment) = text.strip_prefix("<!--") {
        return comment.find("-->").map(|end| end + 7);
    }
    let rest = text.strip_prefix('<')?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    if !rest.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        return None;
    }
    let mut rest = rest
        .trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'));
    if let Some(address) = rest.strip_prefix(':') {
        let end = address.find(|ch: char| ch == '>' || ch == '<' || ch.is_whitespace())?;
        let tail = address.get(end..)?.strip_prefix('>')?;
        return Some(text.len().saturating_sub(tail.len()));
    }
    // Attributes, each preceded by whitespace.
    loop {
        let trimmed = rest.trim_start();
        if let Some(tail) = trimmed
            .strip_prefix("/>")
            .or_else(|| trimmed.strip_prefix('>'))
        {
            return Some(text.len().saturating_sub(tail.len()));
        }
        let is_name = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-');
        if trimmed.len() == rest.len() || !trimmed.starts_with(is_name) {
            return None;
        }
        rest = trimmed.trim_start_matches(is_name);
        if let Some(value) = rest.trim_start().strip_prefix('=') {
            let value = value.trim_start();
            rest = match value.chars().next()? {
                quote @ ('"' | '\'') => value.get(1..)?.split_once(quote)?.1,
                _ => value.trim_start_matches(|ch: char| {
                    !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '=' | '<' | '>' | '`')
                }),
            };
        }
    }
}

/// Scans one masked line for wikilinks.
pub(super) fn scan_links_into(
    line: &str,
    masked: &str,
    line_number: u32,
    scanned: &mut Vec<ScannedLink>,
) {
    let mut search_from = 0;

    while let Some(relative) = masked.get(search_from..).and_then(|rest| rest.find("[[")) {
        let start = search_from.saturating_add(relative);
        let body_start = start.saturating_add(2);
        let Some(relative_close) = masked.get(body_start..).and_then(|rest| rest.find("]]")) else {
            scanned.push(ScannedLink {
                link: placeholder_link(
                    line,
                    LinkSpan {
                        start,
                        // Only the unclosed opener is a link construct. Masking
                        // the rest of the line would hide real `#tags` after it.
                        end: start.saturating_add(2),
                    },
                    line_number,
                ),
                warnings: vec![ParseWarning {
                    kind: WarningKind::Link,
                    message: "wikilink is missing its closing `]]`".to_owned(),
                    line: Some(line_number),
                }],
            });
            break;
        };
        let body_end = body_start.saturating_add(relative_close);
        let end = body_end.saturating_add(2);
        let embed = start > 0 && masked.as_bytes().get(start.saturating_sub(1)) == Some(&b'!');
        let span_start = if embed {
            start.saturating_sub(1)
        } else {
            start
        };
        let raw = line.get(body_start..body_end).unwrap_or("");
        search_from = end;

        match parse_link_body(raw) {
            Some((target, heading, alias)) => scanned.push(ScannedLink {
                link: WikiLink {
                    target,
                    heading,
                    alias,
                    line: line_number,
                    column: column_of(line, span_start),
                    span: LinkSpan {
                        start: span_start,
                        end,
                    },
                    embed,
                },
                warnings: Vec::new(),
            }),
            None => scanned.push(ScannedLink {
                link: placeholder_link(
                    line,
                    LinkSpan {
                        start: span_start,
                        end,
                    },
                    line_number,
                ),
                warnings: vec![ParseWarning {
                    kind: WarningKind::Link,
                    message: "wikilink has no target".to_owned(),
                    line: Some(line_number),
                }],
            }),
        }
    }
}

/// Builds a placeholder link used to retain spans for malformed links.
fn placeholder_link(line: &str, span: LinkSpan, line_number: u32) -> WikiLink {
    WikiLink {
        target: String::new(),
        heading: None,
        alias: None,
        line: line_number,
        column: column_of(line, span.start),
        span,
        embed: false,
    }
}

/// Splits `target#heading|alias` into its three components.
fn parse_link_body(raw: &str) -> Option<(String, Option<String>, Option<String>)> {
    let parts = parse_wikilink_body(raw);
    let heading = match parts.subpath {
        Some(LinkSubpath::Headings(headings)) if !headings.is_empty() => Some(headings.join("#")),
        Some(LinkSubpath::Block(block)) => Some(format!("^{block}")),
        None | Some(LinkSubpath::Headings(_)) => None,
    };
    if parts.target.is_empty() && heading.is_none() {
        return None;
    }
    Some((parts.target, heading, parts.alias))
}

/// Trims a value and returns `None` when the result is empty.
pub(super) fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Computes a one-based character column for a byte offset.
pub(super) fn column_of(line: &str, byte_offset: usize) -> u32 {
    u32::try_from(
        line.get(..byte_offset)
            .map_or(0, |prefix| prefix.chars().count())
            .saturating_add(1),
    )
    .unwrap_or(u32::MAX)
}

/// Scans a masked line for inline `#tags`.
pub(super) fn scan_tags_into(
    masked: &str,
    line_number: u32,
    tags: &mut Vec<Tag>,
    spans: &mut Vec<InlineTagSpan>,
) {
    let mut characters = masked.char_indices().peekable();
    let mut previous: Option<char> = None;

    while let Some((start, character)) = characters.next() {
        if character != '#' || !is_tag_boundary(previous) {
            previous = Some(character);
            continue;
        }

        let Some(&(_, first)) = characters.peek() else {
            previous = Some(character);
            continue;
        };
        if !is_tag_character(first) {
            previous = Some(character);
            continue;
        }

        let mut end = start.saturating_add(character.len_utf8());
        while let Some(&(index, candidate)) = characters.peek() {
            if !is_tag_character(candidate) {
                break;
            }
            end = index.saturating_add(candidate.len_utf8());
            previous = Some(candidate);
            characters.next();
        }

        let name = masked.get(start.saturating_add(1)..end).unwrap_or("");
        if !name.is_empty() && name.chars().any(|candidate| !candidate.is_ascii_digit()) {
            tags.push(Tag {
                name: name.to_owned(),
                source: TagSource::Inline,
                line: Some(line_number),
            });
            spans.push(InlineTagSpan {
                name: name.to_owned(),
                line: line_number,
                span: LinkSpan { start, end },
            });
        }
    }
}

/// Lists every inline `#tag` of a note with its line and byte span.
///
/// Spans are measured against the line after any leading UTF-8 BOM is
/// stripped, matching the spans [`WikiLink`] carries on the first line.
#[must_use]
pub fn inline_tag_spans(source: &str) -> Vec<InlineTagSpan> {
    let split = split_document(source);
    let mut scanner = BodyScanner::new(Vec::new());
    scanner.scan_body(split.body, split.body_first_line, split.bom_bytes);
    scanner.tag_spans
}

/// Returns whether `character` may follow the start of a tag.
fn is_tag_boundary(previous: Option<char>) -> bool {
    previous.is_none_or(|character| {
        !character.is_alphanumeric() && !matches!(character, '#' | '\\' | '/' | '_')
    })
}

/// Returns whether `character` is valid inside an inline tag.
fn is_tag_character(character: char) -> bool {
    character.is_alphanumeric()
        || matches!(character, '_' | '-' | '/')
        || (!character.is_ascii() && !character.is_whitespace())
}

/// Returns the byte length of an inline `#tag` at the start of `text`, or
/// `None` when `text` does not start with a tag.
///
/// The rules match the document scanner: the `#` must be followed by a tag
/// character, and the name needs at least one non-digit character.
#[must_use]
pub fn inline_tag_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix('#')?;
    let len = tag_name_len(body);
    if len == 0 {
        return None;
    }
    body.get(..len)?
        .chars()
        .any(|character| !character.is_ascii_digit())
        .then_some(len.saturating_add(1))
}

/// Returns the byte length of the tag name at the start of `text`.
///
/// A tag name is a run of tag characters; it may be empty.
#[must_use]
pub fn tag_name_len(text: &str) -> usize {
    text.char_indices()
        .take_while(|(_, character)| is_tag_character(*character))
        .map(|(index, character)| index.saturating_add(character.len_utf8()))
        .last()
        .unwrap_or(0)
}

/// Merges inline and frontmatter tags, deduplicating case-insensitively.
pub(super) fn merge_tags(inline: &[Tag], frontmatter: &Frontmatter) -> Vec<Tag> {
    let mut seen = BTreeSet::new();
    let mut tags = Vec::new();

    for tag in inline {
        let key = tag.name.to_lowercase();
        if seen.insert(key) {
            tags.push(tag.clone());
        }
    }
    for name in &frontmatter.tags {
        let key = name.to_lowercase();
        if seen.insert(key) {
            tags.push(Tag {
                name: name.clone(),
                source: TagSource::Frontmatter,
                line: None,
            });
        }
    }

    tags
}
