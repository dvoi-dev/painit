//! The lines of a note that are not Markdown: frontmatter, fenced code and
//! indented code. Table editing and clear formatting leave them alone.

#![allow(
    clippy::indexing_slicing,
    reason = "byte offsets come from scanning the same line"
)]

use crate::frontmatter::split_document;
use crate::text::lists;
use std::ops::Range;

/// An open fence.
struct Fence {
    marker: u8,
    len: usize,
    /// Quote markers around the opener; a line with fewer ends the block.
    quotes: usize,
    /// The column the closer may be indented up to three spaces past.
    column: usize,
    start: usize,
}

/// The byte ranges of the literal blocks of `text`, sorted and disjoint,
/// from the start of a line to the end of one. An unclosed fence runs to the
/// end of its quote, or of the text. One pass over the lines.
#[allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "one pass keeps the fence, list and indentation state together"
)]
#[must_use]
pub fn code_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let split = split_document(text);
    let body_start = if split.frontmatter.is_some() {
        text.len() - split.body.len()
    } else {
        0
    };
    if body_start > 0 {
        out.push(0..text[..body_start].trim_end_matches(['\n', '\r']).len());
    }
    let mut fence: Option<Fence> = None;
    // The content column of the list item the line may belong to.
    let mut list = 0;
    // Whether an indented line here starts or continues indented code.
    let mut may_indent = true;
    let mut start = body_start;
    let mut previous_end = body_start;
    for raw in text[body_start..].split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let at = start;
        let end = at + line.len();
        start += raw.len() + 1;
        if let Some(open) = &fence {
            let (depth, rest) = strip_quotes(line, open.quotes);
            if depth == open.quotes {
                let (column, rest) = indent_of(rest);
                let run = rest.bytes().take_while(|&b| b == open.marker).count();
                if column <= open.column + 3 && run >= open.len && rest[run..].trim().is_empty() {
                    out.push(open.start..end);
                    fence = None;
                    may_indent = true;
                }
                previous_end = end;
                continue;
            }
            out.push(open.start..previous_end);
            fence = None;
        }
        previous_end = end;
        let (quotes, rest) = strip_quotes(line, usize::MAX);
        let (column, rest) = indent_of(rest);
        if rest.is_empty() {
            may_indent = true;
            continue;
        }
        if column < list {
            list = 0;
        }
        if may_indent && column >= list + 4 {
            out.push(at..end);
            continue;
        }
        may_indent = false;
        let prefix = lists::parse_prefix(rest);
        let (column, rest) = if prefix.marker.is_some() {
            list = column + prefix.content;
            (list, &rest[prefix.content.min(rest.len())..])
        } else if column > list + 3 {
            continue;
        } else {
            (column, rest)
        };
        let Some((marker, len)) = fence_marker(rest) else {
            continue;
        };
        fence = Some(Fence {
            marker,
            len,
            quotes,
            column,
            start: at,
        });
    }
    if let Some(open) = fence {
        out.push(open.start..previous_end);
    }
    out
}

/// The fence marker and its run length when `rest` starts a fenced code block.
pub(crate) fn fence_marker(rest: &str) -> Option<(u8, usize)> {
    let marker @ (b'`' | b'~') = *rest.as_bytes().first()? else {
        return None;
    };
    let len = rest.bytes().take_while(|&b| b == marker).count();
    // A backtick in the info string makes it inline code instead.
    (len >= 3 && !(marker == b'`' && rest[len..].contains('`'))).then_some((marker, len))
}

/// Whether the line starting at `at` is inside one of `ranges`.
#[must_use]
pub fn contains_line(ranges: &[Range<usize>], at: usize) -> bool {
    let index = ranges.partition_point(|range| range.end < at);
    ranges.get(index).is_some_and(|range| range.start <= at)
}

/// Takes up to `max` `>` markers off `line`: how many, and what is left.
fn strip_quotes(line: &str, max: usize) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    while depth < max {
        let trimmed = rest.trim_start_matches(' ');
        if rest.len() - trimmed.len() > 3 {
            break;
        }
        let Some(after) = trimmed.strip_prefix('>') else {
            break;
        };
        rest = after.strip_prefix(' ').unwrap_or(after);
        depth += 1;
    }
    (depth, rest)
}

/// The column of the first non-blank of `line`, tabs to multiples of four,
/// and the line from there.
fn indent_of(line: &str) -> (usize, &str) {
    let rest = line.trim_start_matches([' ', '\t']);
    let column = line[..line.len() - rest.len()]
        .bytes()
        .fold(0, |column, byte| {
            if byte == b'\t' {
                column / 4 * 4 + 4
            } else {
                column + 1
            }
        });
    (column, rest)
}

#[cfg(test)]
mod tests {
    use super::code_ranges;

    fn blocks(text: &str) -> Vec<&str> {
        code_ranges(text)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn fences_keep_their_length_and_marker() {
        assert_eq!(blocks("a\n````\n```\nx\n````\nb"), ["````\n```\nx\n````"]);
        assert_eq!(blocks("~~~md\n```\n~~~\nb"), ["~~~md\n```\n~~~"]);
        assert_eq!(blocks("a\n```\nx\n\ny"), ["```\nx\n\ny"]);
        assert_eq!(blocks("```a`b\nx"), Vec::<&str>::new());
    }

    #[test]
    fn quotes_lists_frontmatter_and_indented_code_are_followed() {
        assert_eq!(blocks("> ```\n> x\nout"), ["> ```\n> x"]);
        assert_eq!(blocks("- ```\n  x\n  ```\nb"), ["- ```\n  x\n  ```"]);
        assert_eq!(blocks("---\na: 1\n---\nb"), ["---\na: 1\n---"]);
        assert_eq!(blocks("a\n\n    x\n    y\nb"), ["    x", "    y"]);
        assert_eq!(blocks("- a\n\n    para\n"), Vec::<&str>::new());
        assert_eq!(blocks("a\n    wrapped"), Vec::<&str>::new());
    }
}
