// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Graph view: notes as nodes, resolved links as edges.
//!
//! The view's non-UI half: [`build()`] turns the vault index and `graph.json`
//! into nodes and edges, [`layout`] runs the force simulation over them, and
//! [`timelapse`] schedules how a graph animation brings nodes back. Rendering,
//! zooming, panning, and dragging stay in the UI layer.

pub mod build;
pub mod layout;
pub mod settings;
pub mod timelapse;

pub use build::{
    Graph, GraphSource, LocalOptions, Node, NodeKind, SourceNote, build, build_source, node_index,
};
pub use layout::{Body, Forces, Layout};
pub use settings::{
    GRAPH_FILE, GraphColor, GraphColorGroup, GraphConfig, parse as parse_graph_config,
};
pub use timelapse::{STEP, schedule, shown_at};
