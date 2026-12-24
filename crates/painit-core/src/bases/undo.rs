//! Undo and redo of a Bases table's cell edits: a paste, a Delete, a typed
//! cell, a checkbox, or a group drag.
//!
//! Adapted from Scoria's `scoria::bases::undo` (MIT, (c) 2026 ragtux). The
//! table keeps its own history apart from any note's: one step per action
//! however many notes it wrote, with the step's selection put back with it,
//! and a new action dropping the redo side.
//!
//! A step holds each note's text before and after the write. Taking it back
//! writes the note only if it is still what the step left: the same text,
//! restored exactly, or the same frontmatter values under a body edited since,
//! where only the frontmatter block is put back and the body edit stays. A
//! note whose frontmatter changed since is left alone, and the step is spent
//! all the same.

use std::ops::Range;

use crate::bases::selection::Selection;
use crate::composer::properties::{Value, note_properties};

/// One note an action wrote: its text either side of the write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteChange {
    /// Vault-relative note path.
    pub path: String,
    /// The note's bytes before the action.
    pub before: String,
    /// The note's bytes after the action.
    pub after: String,
}

/// One action: every note it wrote, and the table's selection after it,
/// which an undo and a redo both put back.
#[derive(Debug, Clone)]
pub struct Step {
    /// Every note the action changed.
    pub changes: Vec<NoteChange>,
    /// The table selection after the action.
    pub selection: Option<Selection>,
}

/// The table's two stacks.
#[derive(Debug, Default)]
pub struct CellHistory {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl CellHistory {
    /// Records a new action and drops anything that could have been redone.
    /// An action that wrote nothing is no step.
    pub fn record(&mut self, step: Step) {
        if step.changes.is_empty() {
            return;
        }
        self.undo.push(step);
        self.redo.clear();
    }

    /// The step undo takes back, moved to the redo side whether or not its
    /// notes can still be written.
    pub fn undo(&mut self) -> Option<Step> {
        let step = self.undo.pop()?;
        self.redo.push(step.clone());
        Some(step)
    }

    /// The step redo puts back, moved to the undo side.
    pub fn redo(&mut self) -> Option<Step> {
        let step = self.redo.pop()?;
        self.undo.push(step.clone());
        Some(step)
    }

    /// Drops both stacks.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// How many steps each side holds.
    #[must_use]
    pub fn depth(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }
}

/// What taking one note from `from` back to `to` writes, given the bytes on
/// disk now: `None` when the note is not what the step left.
#[must_use]
pub fn revert(on_disk: &str, from: &str, to: &str) -> Option<String> {
    if on_disk == from {
        return Some(to.to_owned());
    }
    if values(on_disk) != values(from) {
        return None;
    }
    let disk_block = block(on_disk);
    let to_block = block(to);
    let mut out = String::with_capacity(on_disk.len().saturating_add(to_block.len()));
    out.push_str(on_disk.get(..disk_block.start)?);
    out.push_str(to.get(to_block)?);
    out.push_str(on_disk.get(disk_block.end..)?);
    (out != on_disk).then_some(out)
}

/// The frontmatter as keys and values in file order: what Obsidian compares
/// before it takes a step back. No block is no values.
fn values(text: &str) -> Vec<(String, Value)> {
    note_properties(text)
        .map(|properties| {
            properties
                .entries
                .into_iter()
                .map(|entry| (entry.key, entry.value))
                .collect()
        })
        .unwrap_or_default()
}

/// The frontmatter block's bytes, fences and the newline after the closing
/// one included; with no block, the empty span where one would go (after a
/// BOM).
fn block(text: &str) -> Range<usize> {
    note_properties(text).map_or_else(
        || {
            let at = if text.starts_with('\u{feff}') { 3 } else { 0 };
            at..at
        },
        |properties| properties.block,
    )
}

#[cfg(test)]
mod tests {
    use super::{CellHistory, NoteChange, Step, revert};
    use crate::bases::selection::Selection;

    const SEED: &str = "---\nstatus: todo\nprice: 1.5\nnote: plain\n---\nAlpha body.\n";
    const EDITED: &str = "---\nstatus: done\nprice: 1.5\nnote: plain\n---\nAlpha body.\n";

    fn change(before: &str, after: &str) -> NoteChange {
        NoteChange {
            path: "cells/Alpha.md".into(),
            before: before.into(),
            after: after.into(),
        }
    }

    fn step(n: usize) -> Step {
        Step {
            changes: vec![change(&format!("{n}"), &format!("{n}'"))],
            selection: Some(Selection::at((n, 1))),
        }
    }

    #[test]
    fn each_action_is_one_step_undone_in_reverse_and_redone_in_order() {
        let mut history = CellHistory::default();
        for n in 1..=3 {
            history.record(step(n));
        }
        history.record(Step {
            changes: Vec::new(),
            selection: None,
        });
        assert_eq!(history.depth(), (3, 0));
        let undone: Vec<usize> = std::iter::from_fn(|| history.undo())
            .map(|step| step.selection.expect("selection").cursor.0)
            .collect();
        assert_eq!(undone, [3, 2, 1]);
        assert!(history.undo().is_none());
        assert_eq!(history.depth(), (0, 3));
        let redone: Vec<usize> = std::iter::from_fn(|| history.redo())
            .map(|step| step.selection.expect("selection").cursor.0)
            .collect();
        assert_eq!(redone, [1, 2, 3]);
        assert!(history.redo().is_none());
    }

    #[test]
    fn a_new_action_after_an_undo_drops_the_redo_side() {
        let mut history = CellHistory::default();
        history.record(step(1));
        history.record(step(2));
        assert!(history.undo().is_some());
        assert_eq!(history.depth(), (1, 1));
        history.record(step(3));
        assert_eq!(history.depth(), (2, 0));
        assert!(history.redo().is_none());
        history.clear();
        assert_eq!(history.depth(), (0, 0));
    }

    #[test]
    fn revert_restores_exact_bytes_when_the_note_is_untouched() {
        assert_eq!(revert(EDITED, EDITED, SEED).as_deref(), Some(SEED));
        assert_eq!(revert(SEED, SEED, EDITED).as_deref(), Some(EDITED));
    }

    #[test]
    fn revert_keeps_a_body_edit_when_the_frontmatter_is_unchanged() {
        let body_edited = EDITED.replace("Alpha body.", "Changed body.");
        let reverted = revert(&body_edited, EDITED, SEED).expect("frontmatter is restored");
        assert!(reverted.starts_with("---\nstatus: todo\n"));
        assert!(reverted.ends_with("Changed body.\n"), "{reverted}");
        let inserted = revert("Edited body.\n", "Original body.\n", SEED).expect("block returns");
        assert!(inserted.starts_with("---\nstatus: todo\n"), "{inserted}");
        assert!(inserted.ends_with("Edited body.\n"), "{inserted}");
    }

    #[test]
    fn revert_leaves_a_note_alone_when_its_frontmatter_changed() {
        let changed_again = EDITED.replace("status: done", "status: other");
        assert_eq!(revert(&changed_again, EDITED, SEED), None);
    }
}
