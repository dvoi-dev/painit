//! Search result lines windowed around their first hit.

use std::ops::Range;

use super::MatchLine;

/// Narrowest snippet window, in bytes, around the first hit on a line.
const SNIPPET_WIDTH: usize = 160;

/// Lead-in bytes kept before the first hit on a snippet line.
const SNIPPET_LEAD: usize = 40;

/// What a snippet starts with when its line was cut on the left.
const ELLIPSIS: &str = "\u{2026}";

/// Clamps `at` into `text` and rounds it down to a character boundary.
fn floor_byte(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at = at.saturating_sub(1);
    }
    at
}

/// Clamps `at` into `text` and rounds it up to a character boundary.
fn ceil_byte(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at = at.saturating_add(1);
    }
    at
}

/// Groups hit ranges by line and windows each hit line around its first hit.
///
/// Ranges are byte offsets into `text`. Each returned snippet has a few words
/// of lead-in and an ellipsis when the line was cut, and its ranges are
/// rewritten against the snippet. The line number is one-based. Every line
/// also carries the non-blank lines directly above and below it, for the
/// expandable ±1 line context in the Search pane.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn match_lines(text: &str, ranges: &[Range<usize>]) -> Vec<MatchLine> {
    let entries: Vec<(usize, usize, &str)> = {
        let mut entries = Vec::new();
        let mut at: usize = 0;
        for raw in text.split_inclusive('\n') {
            let body = raw.trim_end_matches(['\n', '\r']);
            entries.push((at, raw.len(), body));
            at = at.saturating_add(raw.len());
        }
        entries
    };

    let mut lines = Vec::new();
    let mut range_index = 0;
    for (index, &(line_start, raw_len, body)) in entries.iter().enumerate() {
        let line_end = line_start.saturating_add(raw_len);
        let mut hits: Vec<Range<usize>> = Vec::new();
        while let Some(range) = ranges.get(range_index) {
            if range.start >= line_end {
                break;
            }
            let start = floor_byte(body, range.start.saturating_sub(line_start));
            let end = ceil_byte(body, range.end.saturating_sub(line_start));
            if end > start {
                hits.push(start..end);
            }
            if range.end <= line_end {
                range_index = range_index.saturating_add(1);
            } else {
                break;
            }
        }

        if let Some(first_hit) = hits.first() {
            let first = first_hit.start;
            let mut window_start = floor_byte(body, first.saturating_sub(SNIPPET_LEAD));
            if window_start > 0
                && let Some(lead_in) = body.get(window_start..first)
                && let Some((at, whitespace)) = lead_in
                    .char_indices()
                    .find(|(_, character)| character.is_whitespace())
            {
                window_start = window_start
                    .saturating_add(at)
                    .saturating_add(whitespace.len_utf8());
            }
            let window_end = ceil_byte(body, window_start.saturating_add(SNIPPET_WIDTH));
            let window = body.get(window_start..window_end).unwrap_or("");
            let snippet = window.trim_start();
            let base = window_start.saturating_add(window.len().saturating_sub(snippet.len()));
            let (prefix, shift) = if window_start > 0 {
                (ELLIPSIS, ELLIPSIS.len())
            } else {
                ("", 0)
            };

            let mut line_snippet = String::with_capacity(prefix.len() + snippet.len());
            line_snippet.push_str(prefix);
            line_snippet.push_str(snippet);
            let before = context_line(index.checked_sub(1).and_then(|at| entries.get(at)));
            let after = context_line(entries.get(index.saturating_add(1)));
            let line_number = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
            lines.push(MatchLine {
                line: line_number,
                offset: line_start,
                snippet: line_snippet,
                ranges: hits
                    .iter()
                    .filter(|hit| hit.start >= base && hit.end <= window_end)
                    .filter_map(|hit| {
                        let start = hit.start.checked_sub(base)?.checked_add(shift)?;
                        let end = hit.end.checked_sub(base)?.checked_add(shift)?;
                        Some(start..end)
                    })
                    .collect(),
                before,
                after,
            });
        }

        if range_index >= ranges.len() {
            break;
        }
    }
    lines
}

fn context_line(entry: Option<&(usize, usize, &str)>) -> Option<String> {
    let (_, _, body) = entry?;
    let trimmed = body.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
