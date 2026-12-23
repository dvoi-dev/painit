//! Text motions, positions, and literal pattern helpers for Vim mode.

use super::{Direction, WordKind};
use crate::text::buffer::TextBuffer;

fn ch(text: &str, i: usize) -> Option<char> {
    text.get(i..)?.chars().next()
}

pub(super) fn next(text: &str, i: usize) -> usize {
    i + ch(text, i).map_or(0, char::len_utf8)
}

pub(super) fn prev(text: &str, i: usize) -> usize {
    text[..i]
        .chars()
        .next_back()
        .map_or(i, |c| i - c.len_utf8())
}

/// 0 blank, 1 word, 2 punctuation; a WORD (`big`) is anything not blank.
pub(super) fn cls(text: &str, i: usize, kind: WordKind) -> u8 {
    match ch(text, i) {
        None => 0,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if kind == WordKind::Big || c.is_alphanumeric() || c == '_' => 1,
        Some(_) => 2,
    }
}

/// An empty line counts as a word to `w` and `b`.
fn empty_line(text: &str, i: usize) -> bool {
    let b = text.as_bytes();
    b.get(i) == Some(&b'\n') && (i == 0 || b[i - 1] == b'\n')
}

pub(super) fn word_fwd(text: &str, pos: usize, kind: WordKind) -> usize {
    let len = text.len();
    let mut i = pos;
    if i >= len {
        return len;
    }
    let c0 = cls(text, i, kind);
    if c0 != 0 {
        while i < len && cls(text, i, kind) == c0 {
            i = next(text, i);
        }
    }
    while i < len && cls(text, i, kind) == 0 {
        if i != pos && empty_line(text, i) {
            break;
        }
        i = next(text, i);
    }
    i
}

pub(super) fn word_back(text: &str, pos: usize, kind: WordKind) -> usize {
    if pos == 0 {
        return 0;
    }
    let mut i = prev(text, pos);
    while i > 0 && cls(text, i, kind) == 0 && !empty_line(text, i) {
        i = prev(text, i);
    }
    let c = cls(text, i, kind);
    if c == 0 {
        return i;
    }
    while i > 0 && cls(text, prev(text, i), kind) == c {
        i = prev(text, i);
    }
    i
}

pub(super) fn word_end(text: &str, pos: usize, kind: WordKind) -> usize {
    let len = text.len();
    if pos >= len {
        return pos;
    }
    let mut i = next(text, pos);
    while i < len && cls(text, i, kind) == 0 {
        i = next(text, i);
    }
    if i >= len {
        return prev(text, len).max(pos);
    }
    let c = cls(text, i, kind);
    while next(text, i) < len && cls(text, next(text, i), kind) == c {
        i = next(text, i);
    }
    i
}

pub(super) fn word_end_back(text: &str, pos: usize, kind: WordKind) -> usize {
    let mut i = pos.min(text.len());
    let c0 = cls(text, i, kind);
    if c0 != 0 {
        while i > 0 && cls(text, i, kind) == c0 {
            i = prev(text, i);
        }
        if cls(text, i, kind) == c0 {
            return 0;
        }
    } else if i > 0 {
        i = prev(text, i);
    }
    while i > 0 && cls(text, i, kind) == 0 && !empty_line(text, i) {
        i = prev(text, i);
    }
    i
}

/// Where `cw` stops: the end of the word under the cursor, not the start
/// of the next one.
pub(super) fn change_word_end(text: &str, from: usize, kind: WordKind, count: usize) -> usize {
    let len = text.len();
    let mut i = from;
    for k in 0..count {
        if k > 0 {
            while i < len && cls(text, i, kind) == 0 {
                i = next(text, i);
            }
        }
        let c = cls(text, i, kind);
        if c == 0 {
            break;
        }
        while i < len && cls(text, i, kind) == c {
            i = next(text, i);
        }
    }
    i
}

pub(super) fn line_of(buf: &TextBuffer, pos: usize) -> usize {
    buf.cursor_at(pos.min(buf.len())).line
}

pub(super) fn first_nonblank(buf: &TextBuffer, line: usize) -> usize {
    let t = buf.line_text(line);
    buf.line_range(line).start + (t.len() - t.trim_start().len())
}

pub(super) fn last_char(buf: &TextBuffer, line: usize) -> usize {
    let r = buf.line_range(line);
    if r.is_empty() {
        r.start
    } else {
        buf.prev_grapheme_boundary(r.end).max(r.start)
    }
}

/// The nearest place a normal-mode cursor can be.
pub(super) fn clamp(buf: &TextBuffer, pos: usize) -> usize {
    let pos = buf.clamp_offset(pos.min(buf.len()));
    pos.min(last_char(buf, line_of(buf, pos)))
}

pub(super) fn col_of(buf: &TextBuffer, pos: usize) -> usize {
    let start = buf.line_range(line_of(buf, pos)).start;
    buf.text()[start..pos].chars().count()
}

pub(super) fn at_col(buf: &TextBuffer, line: usize, col: usize) -> usize {
    let r = buf.line_range(line);
    match buf.line_text(line).char_indices().nth(col) {
        Some((i, _)) if col != usize::MAX => r.start + i,
        _ => r.end,
    }
}

/// The end of an inclusive range whose last character starts at `last`:
/// one character on, but never over the line's newline.
pub(super) fn inclusive_end(buf: &TextBuffer, last: usize) -> usize {
    let end = buf.line_range(line_of(buf, last)).end;
    if last >= end {
        end
    } else {
        buf.next_grapheme_boundary(last)
    }
}

/// A literal search, case-insensitive unless `pattern` has an uppercase
/// letter, wrapping around the document. Vim's regex search is not needed
/// by the commands here, and a pattern that looks like one is searched for
/// as it stands.
pub(super) fn find_pattern(
    text: &str,
    pattern: &str,
    from: usize,
    direction: Direction,
) -> Option<usize> {
    if pattern.is_empty() {
        return None;
    }
    let sensitive = pattern.chars().any(char::is_uppercase);
    let hits = |at: usize| {
        let mut chars = text.get(at..).unwrap_or_default().chars();
        pattern.chars().all(|want| {
            chars.next().is_some_and(|got| {
                if sensitive {
                    got == want
                } else {
                    got.to_lowercase().eq(want.to_lowercase())
                }
            })
        })
    };
    match direction {
        Direction::Forward => {
            let start = next(text, from.min(text.len()));
            (start..=text.len())
                .filter(|&at| text.is_char_boundary(at))
                .find(|&at| hits(at))
                .or_else(|| {
                    (0..start)
                        .filter(|&at| text.is_char_boundary(at))
                        .find(|&at| hits(at))
                })
        }
        Direction::Backward => {
            let before = (0..from).rfind(|&at| text.is_char_boundary(at) && hits(at));
            before.or_else(|| (0..=text.len()).rfind(|&at| text.is_char_boundary(at) && hits(at)))
        }
    }
}

pub(super) fn toggle_case(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_uppercase() {
                c.to_lowercase().collect::<Vec<_>>()
            } else {
                c.to_uppercase().collect::<Vec<_>>()
            }
        })
        .collect()
}
