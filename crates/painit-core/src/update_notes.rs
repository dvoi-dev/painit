//! Release notes shown after an installed update.
//!
//! The release notes tab lives in the workspace like the graph view tab: it
//! has a reserved note identifier, is saved with a workspace, and is never a
//! file in the vault.

use crate::note::NoteId;

/// Workspace note identifier reserved for the release notes tab.
pub const UPDATE_NOTES_NOTE_ID: &str = "painit://update-notes";

/// Returns whether `note` is the reserved release notes tab identifier.
#[must_use]
pub fn is_update_notes_note(note: &NoteId) -> bool {
    note.as_str() == UPDATE_NOTES_NOTE_ID
}

#[cfg(test)]
mod tests {
    use super::{UPDATE_NOTES_NOTE_ID, is_update_notes_note};
    use crate::note::NoteId;

    #[test]
    fn the_release_notes_id_is_reserved_and_valid() {
        let note = NoteId::new(UPDATE_NOTES_NOTE_ID).expect("release notes id is valid");
        assert!(is_update_notes_note(&note));
        let other = NoteId::new("notes/alpha.md").expect("note id");
        assert!(!is_update_notes_note(&other));
    }
}
