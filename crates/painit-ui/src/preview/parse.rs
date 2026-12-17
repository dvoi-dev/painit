use super::*;

/// Parses a Markdown source string into a cacheable [`ParsedMarkdown`] AST.
#[must_use]
pub fn parse_markdown(source: &str) -> ParsedMarkdown {
    let split = painit_core::split_document(source);
    let body = split.body;
    let line_base = usize::try_from(split.body_first_line)
        .unwrap_or(1)
        .saturating_sub(1);
    let raw: Vec<String> = body
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    let lines = mask_comments(&raw);
    let mut footnotes = Footnotes::default();
    let blocks = parse_blocks(&lines, &mut footnotes, line_base);
    let mut blocks = blocks;
    append_footnotes(&mut blocks, footnotes, line_base);
    ParsedMarkdown {
        blocks,
        folded_callouts: Arc::new(Mutex::new(HashSet::new())),
    }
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
}

impl Footnotes {
    fn number_for(&mut self, label: &str) -> usize {
        if let Some((_, number)) = self.numbers.iter().find(|(name, _)| name == label) {
            return *number;
        }
        let number = self.numbers.len().saturating_add(1);
        self.numbers.push((label.to_owned(), number));
        number
    }

    const fn next_callout(&mut self) -> usize {
        let index = self.callouts;
        self.callouts = self.callouts.saturating_add(1);
        index
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "One block parser keeps the Obsidian block ordering visible in one place"
)]
fn parse_blocks(
    lines: &[String],
    footnotes: &mut Footnotes,
    line_base: usize,
) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let mut index = 0;
    while let Some(line) = lines.get(index).map(String::as_str) {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            blocks.push(MarkdownBlock::Blank);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((marker, language)) = fence_start(trimmed) {
            let mut code = Vec::new();
            index = index.saturating_add(1);
            while let Some(next) = lines.get(index).map(String::as_str) {
                if closes_fence(next, marker) {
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
            blocks.push(MarkdownBlock::HorizontalRule);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((level, text)) = atx_heading(trimmed) {
            let (text, block_ref) = split_block_ref(text);
            let mut inlines = parse_inlines_ctx(&text, footnotes);
            if let Some(id) = block_ref {
                inlines.push(InlineSpan::BlockRef(id));
            }
            blocks.push(MarkdownBlock::Heading { level, inlines });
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
            if let Some((type_name, fold, title)) = quote_lines
                .first()
                .and_then(|line| parse_callout_header(line.trim_start().trim_start_matches('>')))
            {
                let body: Vec<String> = quote_lines
                    .iter()
                    .skip(1)
                    .map(|line| strip_quote_prefix(line).to_owned())
                    .collect();
                let index = footnotes.next_callout();
                let children = parse_blocks(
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
                let joined = quote_lines
                    .iter()
                    .map(|line| strip_quote_prefix(line).trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                blocks.push(MarkdownBlock::Blockquote {
                    inlines: parse_inlines_ctx(&joined, footnotes),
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
        while let Some(next) = lines.get(index).map(String::as_str) {
            let next = next.trim();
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
            paragraph_lines.push(next.to_owned());
            index = index.saturating_add(1);
        }
        let joined = paragraph_lines.join(" ");
        let (text, block_ref) = split_block_ref(&joined);
        let mut inlines = parse_inlines_ctx(&text, footnotes);
        if let Some(id) = block_ref {
            inlines.push(InlineSpan::BlockRef(id));
        }
        blocks.push(MarkdownBlock::Paragraph { inlines });
    }
    blocks
}

fn append_footnotes(blocks: &mut Vec<MarkdownBlock>, mut footnotes: Footnotes, line_base: usize) {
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
            blocks: parse_blocks(&lines, &mut footnotes, line_base),
        })
        .collect();
    blocks.push(MarkdownBlock::Footnotes { notes });
}

fn mask_comments(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut in_comment = false;
    let mut fence: Option<u8> = None;
    for line in lines {
        let trimmed = line.trim();
        if let Some(marker) = fence {
            out.push(line.clone());
            if closes_fence(trimmed, marker) {
                fence = None;
            }
            continue;
        }
        if let Some((marker, _)) = fence_start(trimmed) {
            fence = Some(marker);
            out.push(line.clone());
            continue;
        }
        let mut masked = String::with_capacity(line.len());
        let characters: Vec<char> = line.chars().collect();
        let mut cursor = 0_usize;
        let mut in_code = false;
        while cursor < characters.len() {
            if in_comment {
                if characters.get(cursor) == Some(&'%')
                    && characters.get(cursor.saturating_add(1)) == Some(&'%')
                {
                    in_comment = false;
                    cursor = cursor.saturating_add(2);
                } else {
                    cursor = cursor.saturating_add(1);
                }
                continue;
            }
            if !in_code
                && characters.get(cursor) == Some(&'%')
                && characters.get(cursor.saturating_add(1)) == Some(&'%')
            {
                in_comment = true;
                cursor = cursor.saturating_add(2);
                continue;
            }
            if characters.get(cursor) == Some(&'`') {
                let run = characters
                    .get(cursor..)
                    .map_or(0, |rest| rest.iter().take_while(|ch| **ch == '`').count());
                masked.extend(
                    characters
                        .get(cursor..cursor.saturating_add(run))
                        .unwrap_or(&[]),
                );
                if run == 1 {
                    in_code = !in_code;
                }
                cursor = cursor.saturating_add(run);
                continue;
            }
            if let Some(ch) = characters.get(cursor) {
                masked.push(*ch);
            }
            cursor = cursor.saturating_add(1);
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
    let Some(header) = lines.get(index).map(|line| line.trim()) else {
        return false;
    };
    let Some(delimiter) = lines.get(index.saturating_add(1)).map(|line| line.trim()) else {
        return false;
    };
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

#[must_use]
pub(super) fn split_table_row(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            cell.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '|' {
            cells.push(std::mem::take(&mut cell));
        } else {
            cell.push(ch);
        }
    }
    cells.push(cell);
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
    reason = "The inline scanner is a single delimiter dispatch table; splitting it obscures order"
)]
fn parse_inlines_ctx(text: &str, footnotes: &mut Footnotes) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut cursor = 0_usize;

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

        if let Some(after_open) = rest.strip_prefix('`')
            && let Some(end) = after_open.find('`')
        {
            let code = after_open.get(..end).unwrap_or_default();
            spans.push(InlineSpan::Code(code.to_owned()));
            cursor = cursor.saturating_add(end).saturating_add(2);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("![[")
            && let Some(end) = inner.find("]]")
        {
            spans.push(InlineSpan::Embed(embed_from_wikilink(
                inner.get(..end).unwrap_or_default(),
            )));
            cursor = cursor.saturating_add(end).saturating_add(5);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("[[")
            && let Some(end) = inner.find("]]")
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

        if let Some(inner) = rest.strip_prefix("**")
            && let Some(end) = inner.find("**")
        {
            spans.push(InlineSpan::Bold(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("__")
            && let Some(end) = inner.find("__")
        {
            spans.push(InlineSpan::Bold(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("~~")
            && let Some(end) = inner.find("~~")
        {
            spans.push(InlineSpan::Strike(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("==")
            && let Some(end) = inner.find("==")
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
            && let Some(end) = inner.find("$$")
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
            if opens && let Some(end) = inner.find('$') {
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
            && let Some(end) = inner.find(']')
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
            && let Some(close) = inner.find("](")
            && let Some(rest_after) = inner.get(close + 2..)
            && let Some(end) = rest_after.find(')')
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
            && let Some(close) = inner.find("](")
            && let Some(rest_after) = inner.get(close + 2..)
            && let Some(end) = rest_after.find(')')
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
            && let Some(end) = inner.find("))")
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

        if let Some(inner) = rest.strip_prefix('*')
            && let Some(end) = inner.find('*')
        {
            spans.push(InlineSpan::Italic(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(2);
            continue;
        }

        if let Some(inner) = rest.strip_prefix('_')
            && let Some(end) = inner.find('_')
        {
            spans.push(InlineSpan::Italic(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(2);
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
    spans
}

fn next_special(text: &str) -> Option<usize> {
    let mut best = None;
    for needle in [
        "`", "![[", "[[", "**", "__", "~~", "==", "[^", "![", "[", "((", "#", "*", "_", "$",
    ] {
        let mut from = 0;
        while let Some(found) = text.get(from..).and_then(|rest| rest.find(needle)) {
            let at = from.saturating_add(found);
            if needle == "#" && !tag_boundary(text, at) {
                from = at.saturating_add(1);
                continue;
            }
            if needle == "_" && !tag_boundary(text, at) {
                from = at.saturating_add(1);
                continue;
            }
            if needle == "*"
                && text
                    .get(at.saturating_add(1)..)
                    .is_some_and(|r| r.starts_with('*'))
            {
                from = at.saturating_add(1);
                continue;
            }
            best = Some(best.map_or(at, |current: usize| current.min(at)));
            break;
        }
    }
    best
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

fn push_plain_span(spans: &mut Vec<InlineSpan>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(InlineSpan::Text(existing)) = spans.last_mut() {
        existing.push_str(text);
    } else {
        spans.push(InlineSpan::Text(text.to_owned()));
    }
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

fn fence_start(line: &str) -> Option<(u8, Option<String>)> {
    let marker = *line.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = line.bytes().take_while(|byte| *byte == marker).count();
    if len < 3 {
        return None;
    }
    let language = line
        .get(len..)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    Some((marker, language))
}

fn closes_fence(line: &str, marker: u8) -> bool {
    let trimmed = line.trim();
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    len >= 3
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
fn parse_list_item(
    marker: ListMarker,
    indent_level: usize,
    line: usize,
    text: &str,
    footnotes: &mut Footnotes,
) -> ListItem {
    let (task, rest) = if let Some(rest) = text.strip_prefix("[ ] ") {
        (Some(TaskState::Unchecked), rest)
    } else if let Some(rest) = text
        .strip_prefix("[x] ")
        .or_else(|| text.strip_prefix("[X] "))
    {
        (Some(TaskState::Checked), rest)
    } else {
        (None, text)
    };
    ListItem {
        marker,
        indent_level,
        line,
        task,
        inlines: parse_inlines_ctx(rest, footnotes),
    }
}
