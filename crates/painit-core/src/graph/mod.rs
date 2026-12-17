// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Graph view: notes as nodes, resolved links as edges.
//!
//! The view's non-UI half: [`build()`] turns the vault index and `graph.json`
//! into nodes and edges, [`layout`] runs the force simulation over them, and
//! [`timelapse`] schedules how a graph animation brings nodes back. Rendering,
//! zooming, panning, and dragging stay in the UI layer.

use crate::note::NoteId;

pub mod build;
pub mod layout;
pub mod settings;
pub mod timelapse;

/// Workspace note identifier reserved for a graph view tab.
///
/// A graph tab lives in the workspace like a note tab so it can be saved with
/// a workspace and shown in the tab strip, but it is not a file in the vault
/// and never resolves through the index.
pub const GRAPH_VIEW_NOTE_ID: &str = "painit://graph";

/// Display title of the graph view tab.
pub const GRAPH_VIEW_TITLE: &str = "Graph view";

/// Returns whether `note` is the reserved graph view tab identifier.
#[must_use]
pub fn is_graph_view_note(note: &NoteId) -> bool {
    note.as_str() == GRAPH_VIEW_NOTE_ID
}

pub use build::{
    Graph, GraphSource, LocalOptions, Node, NodeKind, SourceNote, build, build_source, node_index,
};
pub use layout::{Body, Forces, Layout};
pub use settings::{
    GRAPH_FILE, GraphColor, GraphColorGroup, GraphConfig, parse as parse_graph_config,
};
pub use timelapse::{STEP, schedule, shown_at};

#[cfg(test)]
mod tests {
    use super::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE, is_graph_view_note};
    use crate::note::NoteId;

    #[test]
    fn graph_tab_identifier_is_reserved_and_not_a_note_path() {
        let graph = NoteId::new(GRAPH_VIEW_NOTE_ID).expect("graph id is valid");
        assert!(is_graph_view_note(&graph));
        let note = NoteId::new("alpha.md").expect("note id is valid");
        assert!(!is_graph_view_note(&note));
        assert_eq!(GRAPH_VIEW_TITLE, "Graph view");
    }
}
