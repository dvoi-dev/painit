//! Undo and redo history: edit groups, their cursor positions, and the stacks.

use std::ops::Range;
use std::time::Instant;

use super::{Cursors, MAX_LINE_DIFF_TIME, MAX_UNDO_BYTES, MAX_UNDO_STEPS};

/// What kind of step an edit is, for grouping the undo history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Typed characters, which join a run of typing.
    Typing,
    /// Backspace, which joins a run of deleting backwards.
    Backspace,
    /// Delete, which joins a run of deleting forwards.
    Delete,
    /// Anything else, which stands as its own undo step.
    Other,
}

/// One replacement: `old` at `at` became `new`.
#[derive(Debug, Clone)]
pub(super) struct Edit {
    pub(super) at: usize,
    pub(super) old: String,
    pub(super) new: String,
}

/// Edits undone and redone together, with the selections either side.
#[derive(Debug, Clone)]
pub(super) struct Group {
    pub(super) edits: Vec<Edit>,
    pub(super) before: Cursors,
    pub(super) after: Cursors,
    pub(super) kind: EditKind,
    pub(super) at: Instant,
}

#[derive(Debug, Default)]
pub(super) struct History {
    pub(super) undo: Vec<Group>,
    pub(super) redo: Vec<Group>,
    /// Steps evicted from the front of `undo`, so an [`UndoMark`] stays valid
    /// once the stack is full.
    pub(super) evicted: usize,
}

impl History {
    pub(super) fn trim_undo(&mut self) {
        let before = self.undo.len();
        trim_stack(&mut self.undo);
        self.evicted += before - self.undo.len();
    }

    /// Where `mark` is on the stack now.
    pub(super) const fn position(&self, mark: UndoMark) -> usize {
        mark.0.saturating_sub(self.evicted)
    }
}

/// A place in the undo history, taken with [`TextBuffer::undo_mark`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UndoMark(pub(super) usize);

/// An exported undo/redo history, for callers that keep one per note while
/// a single editor widget is shared.
#[derive(Debug, Clone, Default)]
pub struct TextHistory {
    pub(super) undo: Vec<Group>,
    pub(super) redo: Vec<Group>,
}

impl TextHistory {
    /// Whether both stacks are empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.undo.is_empty() && self.redo.is_empty()
    }

    /// How many steps are on the undo stack.
    #[must_use]
    pub const fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// How many steps are on the redo stack.
    #[must_use]
    pub const fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Bytes retained by the undo stack, for bounding a per-note cache.
    #[must_use]
    pub fn undo_bytes(&self) -> usize {
        self.undo
            .iter()
            .map(Group::byte_len)
            .fold(0, usize::saturating_add)
    }

    /// Bytes retained by the redo stack.
    #[must_use]
    pub fn redo_bytes(&self) -> usize {
        self.redo
            .iter()
            .map(Group::byte_len)
            .fold(0, usize::saturating_add)
    }
}

impl Group {
    pub(super) fn byte_len(&self) -> usize {
        self.edits
            .iter()
            .map(|edit| edit.old.len().saturating_add(edit.new.len()))
            .fold(0, usize::saturating_add)
    }
}

/// The whole-line replacements, in order, that turn `old` into `new`.
pub(super) fn changed_lines(old: &str, new: &str) -> Vec<(Range<usize>, String)> {
    let offsets = |text: &str| -> Vec<usize> {
        std::iter::once(0)
            .chain(text.split_inclusive('\n').scan(0, |at, line| {
                *at += line.len();
                Some(*at)
            }))
            .collect()
    };
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let diff = similar::TextDiff::configure()
        .timeout(MAX_LINE_DIFF_TIME)
        .diff_slices(&old_lines, &new_lines);
    let at = |offsets: &[usize], line: usize| offsets.get(line).copied().unwrap_or_default();
    let old_at = offsets(old);
    let new_at = offsets(new);
    let mut edits: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for op in diff.ops() {
        if op.tag() == similar::DiffTag::Equal {
            continue;
        }
        let (from, to) = (op.old_range(), op.new_range());
        let from = at(&old_at, from.start)..at(&old_at, from.end);
        let to = at(&new_at, to.start)..at(&new_at, to.end);
        match edits.last_mut() {
            Some((range, text)) if range.end == from.start => {
                range.end = from.end;
                text.end = to.end;
            }
            _ => edits.push((from, to)),
        }
    }
    edits
        .into_iter()
        .map(|(range, text)| (range, new[text].to_owned()))
        .collect()
}

/// Where `offset` of `text` ends up once `edits` are applied. Inside a changed
/// line it keeps its distance from the unchanged start or end of that line.
pub(super) fn moved_offset(text: &str, edits: &[(Range<usize>, String)], offset: usize) -> usize {
    let mut removed = 0;
    let mut added = 0;
    for (range, new) in edits {
        if offset < range.start {
            break;
        }
        let old = &text[range.clone()];
        let on_last_line = offset == range.end && !old.is_empty() && !old.ends_with('\n');
        if offset < range.end || on_last_line {
            return range.start - removed + added + offset_in_hunk(old, new, offset - range.start);
        }
        removed += range.len();
        added += new.len();
    }
    offset - removed + added
}

pub(super) fn offset_in_hunk(old: &str, new: &str, offset: usize) -> usize {
    let old_start = old[..offset].rfind('\n').map_or(0, |at| at + 1);
    let index = old[..old_start].matches('\n').count();
    let line_at = |text: &str, start: usize| -> usize {
        text[start..]
            .find('\n')
            .map_or(text.len(), |len| start + len)
    };
    let mut new_start = 0;
    for _ in 0..index {
        let end = line_at(new, new_start);
        if end + 1 >= new.len() {
            break;
        }
        new_start = end + 1;
    }
    let from = &old[old_start..line_at(old, old_start)];
    let to = &new[new_start..line_at(new, new_start)];
    let column = offset - old_start;
    let same: usize = from
        .chars()
        .zip(to.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let mut target = if column <= same {
        column
    } else {
        to.len().saturating_sub(from.len() - column).max(same)
    };
    while !to.is_char_boundary(target) {
        target -= 1;
    }
    new_start + target
}

/// Evicts the oldest steps until `stack` fits the count and byte budget.
pub(super) fn trim_stack(stack: &mut Vec<Group>) {
    let mut bytes: usize = stack
        .iter()
        .map(Group::byte_len)
        .fold(0, usize::saturating_add);
    while stack.len() > MAX_UNDO_STEPS || bytes > MAX_UNDO_BYTES {
        let Some(oldest) = stack.first() else {
            break;
        };
        bytes = bytes.saturating_sub(oldest.byte_len());
        stack.remove(0);
    }
}
