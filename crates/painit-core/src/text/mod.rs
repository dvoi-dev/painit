//! The editor's pure text model.
//!
//!
//! [`TextBuffer`] holds one `\n`-normalized `String` with a line index, the
//! selections over it, and the undo/redo history. [`plan`] decides the edits
//! Enter, Tab and Shift+Tab make, and [`lists`] reads the Markdown list and
//! quote prefixes those plans continue.
//! [`mod@format`] decides what the formatting commands write, [`table`] finds
//! and rewrites pipe tables, and [`vim`] is the modal key state machine.
//!
//! Nothing here depends on GPUI, the filesystem, or the platform layers, so
//! every path from a keystroke to the bytes of a note is testable headlessly.

pub mod buffer;
pub mod fence;
pub mod find;
pub mod format;
pub mod lists;
pub mod pair;
pub mod plan;
pub mod table;
pub mod vim;
pub mod writing;

pub use buffer::{
    Cursor, Cursors, EditKind, FileText, MAX_UNDO_BYTES, MAX_UNDO_STEPS, Sel, TextBuffer,
    TextHistory, UndoMark, char_class, next_grapheme_boundary, prev_grapheme_boundary,
};
pub use find::{
    FindError, FindOptions, MAX_FIND_MATCHES, expand_replacement, find_matches, replace_edits,
    replace_match_at, replace_matches, replace_matches_all,
};
pub use format::{BlockInsert, LineDirection, LinePrefix, LinkSyntax, Toggle};
pub use lists::{
    Continuation, IndentStyle, Marker, Prefix, SmartLists, continuation, indent_point, indent_unit,
    outdent_edit, outdent_range, parse_prefix, renumber_block, renumber_following,
};
pub use pair::{Act, CloserOrigin, Pairing, TypedOutcome};
pub use plan::{IndentDirection, IndentSettings, indent_plan, newline_plan, shifted};
pub use table::{
    Alignment, Axis, CellRange, CellStep, Table, TableAt, TableCommand, TableEdit, cell_bounds,
    cell_step, cell_step_from, cell_text_after, clear_cells, copy_cells, delete_columns,
    delete_rows, ends_table,
};
pub use vim::{Host, Key, Mode, NoClipboard, Outcome, View, Vim};
pub use writing::{READING_WORDS_PER_MINUTE, TextStatistics, paragraph_lines, statistics};
