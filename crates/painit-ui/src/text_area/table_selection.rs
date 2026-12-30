//! Excel-style cell selection for Live Preview pipe tables.
//!
//! A table cell is edited in place when the caret is in it. Dragging across
//! cells, Shift+clicking, and Shift+arrows select a rectangular block of
//! cells instead. `Delete` clears the selected cells, `Ctrl+C` copies them
//! as tab-separated text, and the table commands remove every row or column
//! the block covers.

use painit_core::text::table::{self, CellRange, CellStep, TableAt, TableEdit};

use super::*;

/// A rectangular block of cells selected in a Live Preview table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TableCellSelection {
    /// The cell the selection started in.
    pub(super) anchor: (usize, usize),
    /// The cell the selection currently reaches.
    pub(super) focus: (usize, usize),
}

impl TableCellSelection {
    pub(super) const fn new(anchor: (usize, usize), focus: (usize, usize)) -> Self {
        Self { anchor, focus }
    }

    /// The rectangle the two corners cover.
    pub(super) fn range(self) -> CellRange {
        CellRange::of(self.anchor, self.focus)
    }
}

/// Where a drag inside a table widget started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TableDrag {
    /// First source line of the table widget.
    pub(super) table_line: usize,
    /// The cell where the pointer went down.
    pub(super) cell: (usize, usize),
    /// Caret byte offset in the buffer where the pointer went down.
    pub(super) offset: usize,
}

/// A pointer position mapped onto a Live Preview table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TableHit {
    /// Caret byte offset in the buffer for the clicked character.
    pub(super) offset: usize,
    /// The cell row and column under the pointer.
    pub(super) cell: (usize, usize),
    /// First source line of the table widget.
    pub(super) table_line: usize,
}

impl TextArea {
    /// The table at the caret and the selected cell block, when a block of
    /// more than one cell is selected.
    pub(super) fn table_cell_selection(&self) -> Option<(TableAt, CellRange)> {
        let selection = self.table_selection?;
        let at = table::table_at(self.buffer.content(), self.buffer.cursor())?;
        let range = selection
            .range()
            .clamp(at.table.rows.len(), at.table.columns())?;
        (range.cell_count() > 1).then_some((at, range))
    }

    /// Whether a block of table cells is selected.
    #[must_use]
    pub fn has_table_cell_selection(&self) -> bool {
        self.table_cell_selection().is_some()
    }

    /// Whether `hit` lands on a cell in the selected block.
    pub(super) fn table_selection_contains(&self, hit: TableHit) -> bool {
        let Some((at, range)) = self.table_cell_selection() else {
            return false;
        };
        let Some(clicked) = table::table_at(self.buffer.content(), hit.offset) else {
            return false;
        };
        clicked.span == at.span && range.contains(hit.cell.0, hit.cell.1)
    }

    /// Selects the cell block between `anchor` and `focus`. The caret stays
    /// in the cell it was in.
    pub(super) fn set_table_cell_selection(
        &mut self,
        anchor: (usize, usize),
        focus: (usize, usize),
    ) {
        self.table_selection = Some(TableCellSelection::new(anchor, focus));
        // A block selection is not a text selection.
        let cursor = self.buffer.cursor();
        self.buffer.set_anchor_offset(cursor);
        self.buffer.core.forget_planted();
        self.buffer.marked_range = None;
    }

    /// Drops the cell block and any drag that started it.
    pub(super) fn clear_table_selection(&mut self) {
        self.table_selection = None;
        self.table_drag = None;
    }

    /// Extends or starts the cell block one cell in `direction`, as
    /// Shift+arrows do.
    pub(super) fn table_extend_selection(
        &mut self,
        direction: CellStep,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(at) = table::table_at(self.buffer.content(), self.buffer.cursor()) else {
            return false;
        };
        if let Some(selection) = self.table_selection {
            let focus =
                table::cell_step_from(&at, selection.focus, direction).unwrap_or(selection.focus);
            self.table_selection = Some(TableCellSelection::new(selection.anchor, focus));
        } else {
            let anchor = (at.row, at.col);
            let Some(focus) = table::cell_step_from(&at, anchor, direction) else {
                cx.notify();
                return true;
            };
            self.set_table_cell_selection(anchor, focus);
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        true
    }

    /// A plain arrow while a cell block is selected: drops the block and
    /// moves the caret to the neighbouring cell.
    pub(super) fn table_selection_move(
        &mut self,
        direction: CellStep,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.table_selection.is_none() {
            return false;
        }
        if !self.in_table_grid() {
            self.clear_table_selection();
            return false;
        }
        self.clear_table_selection();
        if !self.table_move_cell(direction, cx) {
            cx.notify();
        }
        true
    }

    /// Ctrl+A inside a table selects every cell; a second press falls back
    /// to selecting the whole document.
    pub(super) fn table_select_all_cells(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.in_table_grid() {
            return false;
        }
        let Some(at) = table::table_at(self.buffer.content(), self.buffer.cursor()) else {
            return false;
        };
        let rows = at.table.rows.len();
        let columns = at.table.columns();
        if rows == 0 || columns == 0 || rows.saturating_mul(columns) <= 1 {
            return false;
        }
        let whole = CellRange::of((0, 0), (rows - 1, columns - 1));
        if self
            .table_cell_selection()
            .is_some_and(|(_, range)| range == whole)
        {
            self.clear_table_selection();
            return false;
        }
        self.set_table_cell_selection((0, 0), (rows - 1, columns - 1));
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        true
    }

    /// Deletes the text of every cell in the selected block as one undo
    /// step, keeping the selection. True when a block was up, even if its
    /// cells were already empty.
    pub(super) fn clear_table_selection_cells(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((at, range)) = self.table_cell_selection() else {
            return false;
        };
        let Some(edit) = table::clear_cells(&at, range) else {
            cx.notify();
            return true;
        };
        self.apply_table_selection_edit(&at, edit, true, cx);
        true
    }

    /// Applies a prepared table edit as one undo step, keeping the cell
    /// block when `keep_selection` is set.
    pub(super) fn apply_table_selection_edit(
        &mut self,
        at: &TableAt,
        edit: TableEdit,
        keep_selection: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = self.table_selection;
        let changed = self.buffer.core.apply_table_edit(at, edit);
        if changed {
            self.buffer.shaped_cache.reset(self.buffer.line_count());
            self.buffer.marked_range = None;
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            self.emit_changed(cx);
        }
        self.table_selection = if keep_selection { selection } else { None };
        cx.notify();
        changed
    }

    /// Copies the selected cell block as tab-separated text.
    pub(super) fn copy_table_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((at, range)) = self.table_cell_selection() else {
            return false;
        };
        let text = table::copy_cells(&at, range);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(own_clipboard_item(text));
        true
    }

    /// Copies the selected cell block and empties its cells.
    pub(super) fn cut_table_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.copy_table_selection(cx) {
            return false;
        }
        self.clear_table_selection_cells(cx);
        true
    }
}
