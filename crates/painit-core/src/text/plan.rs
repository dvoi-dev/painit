//! What the editing commands plan: the edits Enter, Tab and Shift+Tab make
//! over the text.
//!
//! Adapted from Scoria (MIT, (c) 2026 ragtux).
//!
//! Pure functions over the text and its line index, so the editor's keys and
//! a round-trip test take the same path. Also where a byte offset lands
//! after a set of edits.

use crate::text::lists::{self, IndentStyle, SmartLists};
use std::collections::HashMap;
use std::ops::Range;

/// How Tab and Shift+Tab indent, and whether smart lists apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndentSettings {
    /// Tabs or spaces for each step.
    pub style: IndentStyle,
    /// Columns a tab counts for, and the width Shift+Tab removes.
    pub tab_size: u8,
    /// Whether ordered items renumber after the change.
    pub lists: SmartLists,
}

/// Whether an indent plan adds or removes a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentDirection {
    /// Tab: add one indentation step.
    Indent,
    /// Shift+Tab: remove one indentation step.
    Outdent,
}

/// The edits Enter makes at `head` with smart lists on.
///
/// The newline and continued prefix (or the clearing of an empty item, which
/// outdents by one `tab_size` step), plus the renumbering of the ordered
/// items that follow. Returns them with the cursor's new offset.
#[allow(
    clippy::indexing_slicing,
    reason = "the line index is kept in step with the text by the buffer"
)]
#[must_use]
pub fn newline_plan(
    text: &str,
    line_starts: &[usize],
    head: usize,
    tab_size: u8,
) -> (Vec<(Range<usize>, String)>, usize) {
    let line_index = match line_starts.binary_search(&head) {
        Ok(index) => index,
        Err(index) => index.saturating_sub(1),
    };
    let line_start = line_starts.get(line_index).copied().unwrap_or(0);
    let line_end = line_starts
        .get(line_index + 1)
        .map_or(text.len(), |next| next.saturating_sub(1));
    let line = text.get(line_start..line_end).unwrap_or_default();
    let col = head.saturating_sub(line_start);
    match lists::continuation(line, col, tab_size) {
        lists::Continuation::Insert(prefix) => {
            let mut edits = vec![(head..head, format!("\n{prefix}"))];
            let cursor = head + 1 + prefix.len();
            let parsed = lists::parse_prefix(line);
            if let Some(lists::Marker::Ordered { number, .. }) = parsed.marker
                && col >= parsed.content
            {
                let following =
                    line_starts[line_index + 1..]
                        .iter()
                        .enumerate()
                        .map(|(offset, &start)| {
                            let end = line_starts
                                .get(line_index + 2 + offset)
                                .map_or(text.len(), |next| next.saturating_sub(1));
                            text.get(start..end).unwrap_or_default()
                        });
                for (offset, range, number) in
                    lists::renumber_following(following, line, number + 2)
                {
                    let at = line_starts
                        .get(line_index + 1 + offset)
                        .copied()
                        .unwrap_or(0);
                    edits.push((at + range.start..at + range.end, number.to_string()));
                }
            }
            (edits, cursor)
        }
        lists::Continuation::Clear { range, with } => {
            let absolute = line_start + range.start..line_start + range.end;
            let cursor = absolute.start + with.len() + head.saturating_sub(absolute.end);
            (vec![(absolute, with)], cursor)
        }
    }
}

/// The edits Tab ([`IndentDirection::Indent`]) or Shift+Tab make on `lines`.
///
/// One indentation step of `unit` added after each line's quote markers, or
/// one `tab_size` step removed, plus the new numbers of the ordered items the
/// change unsettled, all in pre-edit coordinates for one undo step.
#[allow(
    clippy::indexing_slicing,
    reason = "the line index is kept in step with the text by the buffer"
)]
#[must_use]
pub fn indent_plan(
    text: &str,
    line_starts: &[usize],
    lines: Range<usize>,
    unit: &str,
    settings: IndentSettings,
    direction: IndentDirection,
) -> Vec<(Range<usize>, String)> {
    let line_text = |line: usize| -> &str {
        let start = line_starts.get(line).copied().unwrap_or(0);
        let end = line_starts
            .get(line + 1)
            .map_or(text.len(), |next| next.saturating_sub(1));
        text.get(start..end).unwrap_or_default()
    };
    let mut edits = Vec::new();
    // Bytes each changed line gained before its marker, post minus pre.
    let mut deltas: HashMap<usize, isize> = HashMap::new();
    for line in lines.clone() {
        let text_of_line = line_text(line);
        match direction {
            IndentDirection::Indent => {
                let at =
                    line_starts.get(line).copied().unwrap_or(0) + lists::indent_point(text_of_line);
                edits.push((at..at, unit.to_string()));
                deltas.insert(line, isize::try_from(unit.len()).unwrap_or(isize::MAX));
            }
            IndentDirection::Outdent => {
                if let Some((range, new)) =
                    lists::outdent_edit(text_of_line, settings.style, settings.tab_size)
                {
                    let start = line_starts.get(line).copied().unwrap_or(0);
                    deltas.insert(
                        line,
                        isize::try_from(new.len()).unwrap_or(0)
                            - isize::try_from(range.len()).unwrap_or(0),
                    );
                    edits.push((start + range.start..start + range.end, new));
                }
            }
        }
    }
    if settings.lists == SmartLists::Disabled || edits.is_empty() {
        return edits;
    }
    // The list block around the change: its lines up to a blank one
    // either side, as they will read after the edit.
    let mut first = lines.start;
    while first > 0 && !line_text(first - 1).trim().is_empty() {
        first -= 1;
    }
    let mut last = lines.end;
    while last < line_starts.len() && !line_text(last).trim().is_empty() {
        last += 1;
    }
    let block: Vec<String> = (first..last)
        .map(|line| {
            let text_of_line = line_text(line);
            // Outdenting can make a line longer: a tab may become spaces.
            match deltas.get(&line).map(|_| direction) {
                Some(IndentDirection::Indent) => {
                    let at = lists::indent_point(text_of_line);
                    format!("{}{}{}", &text_of_line[..at], unit, &text_of_line[at..])
                }
                Some(IndentDirection::Outdent) => {
                    let (range, new) =
                        lists::outdent_edit(text_of_line, settings.style, settings.tab_size)
                            .unwrap_or((0..0, String::new()));
                    format!(
                        "{}{}{}",
                        &text_of_line[..range.start],
                        new,
                        &text_of_line[range.end..]
                    )
                }
                None => text_of_line.to_string(),
            }
        })
        .collect();
    let changed = lines.start - first..lines.end - first;
    for (index, digits, number) in lists::renumber_block(&block, changed) {
        let line = first + index;
        let delta = deltas.get(&line).copied().unwrap_or(0);
        let start = digits.start.saturating_add_signed(delta.saturating_neg());
        let at = line_starts.get(line).copied().unwrap_or(0) + start;
        edits.push((at..at + digits.len(), number.to_string()));
    }
    edits
}

/// Where byte `at` of the text sits after `edits` (disjoint, in any order)
/// are applied; a position inside a replaced range lands after its
/// replacement, and an insertion exactly at `at` goes before it.
#[must_use]
pub fn shifted(at: usize, edits: &[(Range<usize>, String)]) -> usize {
    let mut sorted: Vec<&(Range<usize>, String)> = edits.iter().collect();
    sorted.sort_by_key(|(range, _)| (range.start, range.end));
    let mut delta: isize = 0;
    for (range, new) in sorted {
        if range.end <= at {
            delta +=
                isize::try_from(new.len()).unwrap_or(0) - isize::try_from(range.len()).unwrap_or(0);
        } else if range.start < at {
            return range
                .start
                .saturating_add_signed(delta)
                .saturating_add(new.len());
        } else {
            break;
        }
    }
    at.saturating_add_signed(delta)
}

#[cfg(test)]
mod tests {
    use super::{IndentDirection, IndentSettings, indent_plan, newline_plan, shifted};
    use crate::text::lists::{IndentStyle, SmartLists};
    use std::ops::Range;

    fn line_starts(text: &str) -> Vec<usize> {
        std::iter::once(0)
            .chain(text.match_indices('\n').map(|(index, _)| index + 1))
            .collect()
    }

    fn apply(text: &str, head: usize) -> (String, usize) {
        let (mut edits, cursor) = newline_plan(text, &line_starts(text), head, 4);
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.0.start));
        let mut out = text.to_string();
        for (range, text) in edits {
            out.replace_range(range, &text);
        }
        (out, cursor)
    }

    #[test]
    fn enter_continues_items_and_renumbers_the_rest() {
        assert_eq!(apply("- a", 3), ("- a\n- ".into(), 6));
        assert_eq!(
            apply("1. a\n2. b\n3. c", 4),
            ("1. a\n2. \n3. b\n4. c".into(), 8)
        );
        // Splitting an item carries the rest of the text to the new one.
        assert_eq!(apply("- ab", 3), ("- a\n- b".into(), 6));
        // An empty item clears; a nested one outdents and keeps the cursor.
        assert_eq!(apply("- a\n- ", 6), ("- a\n".into(), 4));
        assert_eq!(apply("- a\n\t- ", 7), ("- a\n- ".into(), 6));
        assert_eq!(apply("> q", 3), ("> q\n> ".into(), 6));
    }

    fn apply_many(text: &str, edits: Vec<(Range<usize>, String)>) -> String {
        let mut edits = edits;
        edits.sort_by_key(|edit| {
            (
                std::cmp::Reverse(edit.0.start),
                std::cmp::Reverse(edit.0.end),
            )
        });
        let mut out = text.to_string();
        for (range, text) in edits {
            out.replace_range(range, &text);
        }
        out
    }

    fn settings(style: IndentStyle, tab_size: u8, lists: SmartLists) -> IndentSettings {
        IndentSettings {
            style,
            tab_size,
            lists,
        }
    }

    #[test]
    fn tab_and_shift_tab_renumber_ordered_lists() {
        let text = "1. a\n2. b\n3. c\n";
        let edits = indent_plan(
            text,
            &line_starts(text),
            1..2,
            "\t",
            settings(IndentStyle::Tabs, 4, SmartLists::Enabled),
            IndentDirection::Indent,
        );
        assert_eq!(apply_many(text, edits), "1. a\n\t1. b\n2. c\n");

        let text = "1. a\n\t1. b\n2. c\n";
        let edits = indent_plan(
            text,
            &line_starts(text),
            1..2,
            "",
            settings(IndentStyle::Tabs, 4, SmartLists::Enabled),
            IndentDirection::Outdent,
        );
        assert_eq!(apply_many(text, edits), "1. a\n2. b\n3. c\n");

        // Without smart lists only the indentation changes.
        let text = "1. a\n2. b\n3. c\n";
        let edits = indent_plan(
            text,
            &line_starts(text),
            1..2,
            "  ",
            settings(IndentStyle::Tabs, 4, SmartLists::Disabled),
            IndentDirection::Indent,
        );
        assert_eq!(apply_many(text, edits), "1. a\n  2. b\n3. c\n");

        // A selection over two items indents both; numbers follow.
        let text = "1. a\n2. b\n3. c\n4. d\n";
        let edits = indent_plan(
            text,
            &line_starts(text),
            1..3,
            "\t",
            settings(IndentStyle::Tabs, 4, SmartLists::Enabled),
            IndentDirection::Indent,
        );
        assert_eq!(apply_many(text, edits), "1. a\n\t1. b\n\t2. c\n2. d\n");
    }

    /// Two tabs become four spaces here, so the outdented line gets longer.
    #[test]
    fn outdenting_a_tab_to_spaces_renumbers_the_right_digits() {
        let text = "1. a\n    1. x\n\t\t5. b\n2. c\n";
        let edits = indent_plan(
            text,
            &line_starts(text),
            2..3,
            "  ",
            settings(IndentStyle::Spaces, 4, SmartLists::Enabled),
            IndentDirection::Outdent,
        );
        assert_eq!(apply_many(text, edits), "1. a\n    1. x\n    2. b\n2. c\n");
    }

    #[test]
    fn shifted_positions_follow_the_edits() {
        let edits = vec![(2..2, "\t".to_string()), (10..11, "12".to_string())];
        assert_eq!(shifted(0, &edits), 0);
        assert_eq!(shifted(2, &edits), 3);
        assert_eq!(shifted(5, &edits), 6);
        assert_eq!(shifted(11, &edits), 13);
        assert_eq!(shifted(20, &edits), 22);
        // Inside a replaced range: after the replacement.
        let edits = vec![(3..6, String::new())];
        assert_eq!(shifted(4, &edits), 3);
    }
}
