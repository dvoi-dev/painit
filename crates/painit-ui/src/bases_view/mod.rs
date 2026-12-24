// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The Bases tab: a `.base` file rendered as a table.
//!
//! The query engine (expressions, filters, sorting, grouping, summaries) is
//! `painit_core::bases`. This module reads the vault into [`FileData`] rows,
//! asks the engine for a [`Table`], and draws it with editable cells. Editing a
//! property cell writes straight back to the note's frontmatter through the
//! surgical editor in `painit_core::composer::properties`, so a save keeps
//! YAML comments and formatting elsewhere in the note.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    reason = "Table geometry is f32 pixels while the engine's numbers are f64, and the draw functions are a direct transcription of the Scoria table layout"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, Modifiers, ObjectFit, Render, SharedString, Subscription, Window, div, img,
    prelude::*, px,
};
use indexmap::IndexMap;

use painit_core::bases::undo::{CellHistory, NoteChange, Step, revert};
use painit_core::bases::{
    Base, Bounds, CardsLayout, CellAt, CellKind, CellRange, CellWrite, Column, ColumnSource,
    CopiedCell, DateValue, Env, FileData, ImageFit, KanbanLayout, Layout, LinkValue, ListLayout,
    Markers, PasteTarget, PropertyValue as SelectionValue, Row, Selection, Table, Value, build,
    by_row, copied_value, copy_text, delete_plan, encode_tsv, parse_text, paste_plan, text_cells,
};
use painit_core::composer::properties::{
    self as properties, Change, Value as PropertyValue, apply, note_properties, plan,
};
use painit_core::frontmatter::MetadataValue;
use painit_core::index::VaultIndex;
use painit_core::markdown::Document;
use painit_core::note::{Note, NoteContent, NoteId, NotePath};

use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
use crate::theme::{FONT_UI_SMALL, RADIUS_M, RADIUS_S, ROW_HEIGHT, Theme};

pub(crate) mod scan;
mod table;
mod yaml;

use crate::vault_files::VaultFiles;
use scan::{build_table, load_base, resolve_path};
use table::{
    cell_display, column_editable, group_row_offsets, list_marker, row_body_cells, row_title,
};
use yaml::{write_note_properties, write_note_property};

/// Vault files larger than this are skipped: a Bases view is a note index, not
/// a binary attachment browser.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// How deep the vault walk goes below the vault root.
const MAX_DEPTH: usize = 12;
/// The number of files a single load will read.
const MAX_FILES: usize = 10_000;
/// Width of a leading file-name column.
const NAME_COLUMN: f32 = 240.0;
/// Width of every other column.
const COLUMN_WIDTH: f32 = 170.0;

/// What the view tells the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BasesEvent {
    /// The rendered table is up to date (`false`) or awaiting a write (`true`).
    Dirty(bool),
    /// Ctrl+S asked for a save.
    RequestSave,
    /// The tab should close.
    Close,
}

#[derive(Debug, Clone, Copy)]
enum DragMode {
    Static,
    Draggable,
}

#[derive(Debug, Clone, Copy)]
struct CardStyle {
    width: f32,
    image_ratio: Option<f32>,
    fit: ImageFit,
    drag: DragMode,
}

/// A kanban card being dragged to another group.
#[derive(Debug, Clone)]
struct CardDrag {
    /// The note, by path: the table may be rebuilt during the drag.
    path: String,
    title: SharedString,
}

struct CardGhost {
    title: SharedString,
    theme: Theme,
}

impl Render for CardGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(6.0))
            .rounded(px(RADIUS_M))
            .bg(self.theme.surface_high)
            .border_1()
            .border_color(self.theme.accent)
            .shadow_md()
            .child(self.title.clone())
    }
}

/// The cell currently open in the editor.
#[derive(Debug, Clone)]
struct EditTarget {
    row: usize,
    col: usize,
    note_path: String,
    property: String,
    kind: CellKind,
    /// The cell's text when editing began. Submitting it unchanged writes
    /// nothing, because the text does not say what type the value had.
    shown: String,
}

/// The GPUI Bases tab.
pub struct BasesView {
    base: Base,
    path: PathBuf,
    files: VaultFiles,
    table: Option<Table>,
    /// Counts table builds, so that an older result is dropped.
    scan: u64,
    loading: bool,
    layout: Layout,
    view_ix: usize,
    error: Option<String>,
    notice: Option<String>,
    theme: Theme,
    editor: Entity<TextArea>,
    _editor_subscription: Subscription,
    editing: Option<EditTarget>,
    focus: FocusHandle,
    /// The table's cursor and range, in row ordinals and column indexes.
    selection: Selection,
    /// The last range copied from this table, with its property types.
    last_copy: Option<table::CopiedGrid>,
    /// Whether the next table load resets the selection to the first cell.
    reset_selection: bool,
    /// The table's cell edits, for Ctrl+Z and Ctrl+Shift+Z.
    cell_history: CellHistory,
}

impl EventEmitter<BasesEvent> for BasesView {}

impl Focusable for BasesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl std::fmt::Debug for BasesView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BasesView")
            .field("path", &self.path)
            .field("view", &self.view_ix)
            .finish_non_exhaustive()
    }
}

/// Returns whether `path` names a base file this view can open.
#[must_use]
pub fn handles(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("base"))
}

impl BasesView {
    /// Opens the base at `path`, resolving a relative path against the vault.
    pub fn new(cx: &mut Context<Self>, path: PathBuf, files: VaultFiles) -> Self {
        let theme = Theme::default();
        let full = resolve_path(&path, files.root());
        let (base, error) = load_base(&full);
        let layout = base.views.first().map_or_else(Layout::default, Layout::of);
        let editor = cx.new(|cx| {
            TextArea::new(
                cx,
                InputMode::SingleLine,
                "Property value",
                TextAreaColors::from_theme(&theme),
            )
        });
        let editor_subscription = cx.subscribe(
            &editor,
            |this: &mut Self, entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { content } = event {
                    let Some(target) = this.editing.take() else {
                        return;
                    };
                    let content = content.clone();
                    let _ = entity;
                    if content == target.shown {
                        cx.notify();
                        return;
                    }
                    this.write_property(&target, &content, cx);
                }
            },
        );
        let mut view = Self {
            base,
            path: full,
            files,
            table: None,
            scan: 0,
            loading: false,
            layout,
            view_ix: 0,
            error,
            notice: None,
            theme,
            editor,
            _editor_subscription: editor_subscription,
            editing: None,
            focus: cx.focus_handle(),
            selection: Selection::at((0, 0)),
            last_copy: None,
            reset_selection: true,
            cell_history: CellHistory::default(),
        };
        view.rebuild_table(cx);
        view
    }

    /// Replaces the shell theme.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.editor.update(cx, |editor, cx| {
            editor.set_colors(TextAreaColors::from_theme(&theme), cx);
        });
        cx.notify();
    }

    /// The absolute `.base` path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Points the view at the file's new path after a vault rename.
    pub(crate) fn set_path(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        self.path = resolve_path(path.as_ref(), self.files.root());
        self.rebuild_table(cx);
        cx.notify();
    }

    /// Edits are written to the vault immediately, so the tab is never dirty.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        false
    }

    /// Reloads the base and every note it indexes.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic only when the `.base` file itself cannot be read
    /// or parsed; individual note failures are shown in the notice strip.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.reload(cx);
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        cx.emit(BasesEvent::Dirty(false));
        Ok(())
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let (base, error) = load_base(&self.path);
        self.base = base;
        self.error = error;
        if self.view_ix >= self.base.views.len() {
            self.view_ix = 0;
        }
        self.reset_selection = true;
        self.rebuild_table(cx);
        self.layout = self
            .base
            .views
            .get(self.view_ix)
            .map_or_else(Layout::default, Layout::of);
        cx.notify();
    }

    /// Reads the vault again in the background. The current table stays until
    /// the new one is ready.
    fn rebuild_table(&mut self, cx: &mut Context<Self>) {
        self.scan = self.scan.wrapping_add(1);
        self.loading = true;
        let scan = self.scan;
        let base = self.base.clone();
        let view_ix = self.view_ix;
        let path = self.path.clone();
        let root = self.files.root().to_path_buf();
        let task = cx.background_spawn(async move { build_table(&base, view_ix, &path, &root) });
        cx.spawn(async move |this, cx| {
            let table = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.scan != scan {
                    return;
                }
                this.table = table;
                this.loading = false;
                this.sync_selection();
                this.follow_edited_cell();
                cx.notify();
            });
        })
        .detach();
    }

    /// Finds the cell being edited in a new table, whose rows may have moved.
    fn follow_edited_cell(&mut self) {
        let Some(target) = self.editing.as_mut() else {
            return;
        };
        let row = self.table.as_ref().and_then(|table| {
            table
                .rows
                .iter()
                .position(|row| row.file.path == target.note_path)
        });
        match row {
            Some(row) => target.row = row,
            None => self.editing = None,
        }
    }

    fn select_view(&mut self, index: usize, cx: &mut Context<Self>) {
        self.view_ix = index;
        self.table = None;
        self.reset_selection = true;
        self.rebuild_table(cx);
        self.layout = self
            .base
            .views
            .get(index)
            .map_or_else(Layout::default, Layout::of);
        self.editing = None;
        cx.notify();
    }

    fn sync_selection(&mut self) {
        let Some(table) = self.table.as_ref() else {
            self.selection = Selection::at((0, 0));
            return;
        };
        if std::mem::take(&mut self.reset_selection) {
            self.selection = Selection::at((0, 0));
        }
        table::clamp_selection(&mut self.selection, table);
    }

    fn table_layout_active(&self) -> bool {
        matches!(&self.layout, Layout::Table(_) | Layout::Unknown(_))
    }

    fn select_cell(&mut self, row: usize, col: usize) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.rows.is_empty() || table.columns.is_empty() {
            return;
        }
        let row = row.min(table.rows.len() - 1);
        let col = col.min(table.columns.len() - 1);
        self.selection = Selection::at((row, col));
    }

    fn extend_selection_to(&mut self, row: usize, col: usize) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.rows.is_empty() || table.columns.is_empty() {
            return;
        }
        let cursor = self.selection.cursor;
        let bounds = table::table_bounds(table, cursor.0.min(table.rows.len() - 1));
        let target = (
            row.min(table.rows.len() - 1),
            col.min(table.columns.len() - 1),
        );
        self.selection.extend_to(target, bounds);
    }

    fn click_cell(&mut self, row: usize, col: usize, shift: bool) {
        if shift {
            self.extend_selection_to(row, col);
        } else {
            self.select_cell(row, col);
        }
    }

    fn move_selection(&mut self, d_row: i32, d_col: i32, extend: bool) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.rows.is_empty() || table.columns.is_empty() {
            return;
        }
        let row = self.selection.cursor.0.min(table.rows.len() - 1);
        let bounds = table::table_bounds(table, row);
        if extend {
            self.selection.extend(d_row, d_col, bounds);
        } else {
            table::move_cursor(&mut self.selection, d_row, d_col, bounds);
        }
    }

    fn select_all_cells(&mut self) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.rows.is_empty() || table.columns.is_empty() {
            return;
        }
        let row = self.selection.cursor.0.min(table.rows.len() - 1);
        let bounds = table::table_bounds(table, row);
        self.selection.select_all(bounds);
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.rows.is_empty() || table.columns.is_empty() {
            return;
        }
        let copy = table::copy_grid(table, self.selection.range());
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.text.clone()));
        self.last_copy = Some(copy);
        cx.notify();
    }

    fn paste_selection(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        self.paste_text(&text, cx);
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.rows.is_empty() || table.columns.is_empty() {
            return;
        }
        let range = self.selection.range();
        let target = if self.selection.has_range() {
            PasteTarget::Range
        } else {
            PasteTarget::SingleCell
        };
        let own = self
            .last_copy
            .as_ref()
            .filter(|copy| copy.text == text)
            .map(|copy| copy.cells.clone());
        let cells = match own {
            Some(cells) => cells,
            None => {
                self.last_copy = None;
                text_cells(parse_text(text, target))
            }
        };
        let bounds = table::table_bounds(table, range.top.min(table.rows.len() - 1));
        let (writes, covered) = paste_plan(range, &cells, bounds, &|column| {
            column_editable(table, column)
        });
        let rows = table::plan_row_writes(table, &writes);
        let changes = self.write_row_writes(rows);
        self.selection.cover(covered);
        if !changes.is_empty() {
            self.record_step(changes);
            self.rebuild_table(cx);
            cx.emit(BasesEvent::Dirty(false));
        }
        cx.notify();
    }

    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.rows.is_empty() || table.columns.is_empty() {
            return;
        }
        let writes = delete_plan(self.selection.range(), &|column| {
            column_editable(table, column)
        });
        let rows = table::plan_row_writes(table, &writes);
        let changes = self.write_row_writes(rows);
        if !changes.is_empty() {
            self.record_step(changes);
            self.rebuild_table(cx);
            cx.emit(BasesEvent::Dirty(false));
        }
        cx.notify();
    }

    fn write_row_writes(&mut self, rows: Vec<table::RowWrites>) -> Vec<NoteChange> {
        if rows.is_empty() {
            return Vec::new();
        }
        let mut errors = Vec::new();
        let mut changes = Vec::new();
        for row in rows {
            let note_path = row.note_path;
            let values = row.values;
            match self.write_and_record(&note_path, |files, note| {
                write_note_properties(files, note, &values)
            }) {
                Ok(Some(change)) => changes.push(change),
                Ok(None) => {}
                Err(error) => errors.push(error),
            }
        }
        if errors.is_empty() {
            self.notice = None;
        } else {
            self.notice = Some(errors.join("; "));
        }
        self.editing = None;
        changes
    }

    /// Runs one write for `note_path` and captures the note's text either side
    /// of it, when the write changed the file.
    fn write_and_record(
        &self,
        note_path: &str,
        write: impl FnOnce(&VaultFiles, &Path) -> Result<(), String>,
    ) -> Result<Option<NoteChange>, String> {
        let note = self.files.root().join(note_path);
        let before = std::fs::read_to_string(&note)
            .map_err(|error| format!("could not read {}: {error}", note.display()))?;
        write(&self.files, &note)?;
        let after = std::fs::read_to_string(&note)
            .map_err(|error| format!("could not read {}: {error}", note.display()))?;
        Ok((before != after).then(|| NoteChange {
            path: note_path.to_owned(),
            before,
            after,
        }))
    }

    /// Records one action with the selection the table shows after it.
    fn record_step(&mut self, changes: Vec<NoteChange>) {
        self.cell_history.record(Step {
            changes,
            selection: Some(self.selection),
        });
    }

    fn undo_cells(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.cell_history.undo() {
            self.revert_step(&step, true, cx);
        }
    }

    fn redo_cells(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.cell_history.redo() {
            self.revert_step(&step, false, cx);
        }
    }

    fn revert_step(&mut self, step: &Step, undo: bool, cx: &mut Context<Self>) {
        let mut errors = Vec::new();
        for change in &step.changes {
            let note = self.files.root().join(&change.path);
            let Ok(on_disk) = std::fs::read_to_string(&note) else {
                continue;
            };
            let (from, to) = if undo {
                (&change.after, &change.before)
            } else {
                (&change.before, &change.after)
            };
            let Some(updated) = revert(&on_disk, from, to) else {
                continue;
            };
            if let Err(error) = self.files.replace(&note, updated.as_bytes()) {
                errors.push(error);
            }
        }
        self.notice = (!errors.is_empty()).then(|| errors.join("; "));
        if let Some(selection) = step.selection {
            self.selection = selection;
        }
        self.editing = None;
        self.rebuild_table(cx);
        cx.emit(BasesEvent::Dirty(false));
        cx.notify();
    }

    fn on_table_key(&mut self, key: &str, modifiers: Modifiers, cx: &mut Context<Self>) -> bool {
        if !self.table_layout_active() {
            return false;
        }
        let shift = modifiers.shift;
        let command = (modifiers.control || modifiers.platform) && !modifiers.alt;
        match key {
            "escape" => {
                if self.editing.take().is_some() {
                    cx.notify();
                    return true;
                }
                if self.selection.has_range() {
                    self.selection.collapse();
                    cx.notify();
                    return true;
                }
                false
            }
            "a" if command && !shift => {
                self.select_all_cells();
                cx.notify();
                true
            }
            "c" if command && !shift => {
                self.copy_selection(cx);
                true
            }
            "z" if command && shift => {
                self.redo_cells(cx);
                true
            }
            "z" if command && !shift => {
                self.undo_cells(cx);
                true
            }
            "v" if command && !shift => {
                self.paste_selection(cx);
                true
            }
            "delete" | "backspace" if !command && !modifiers.alt => {
                self.delete_selection(cx);
                true
            }
            "left" | "right" | "up" | "down" if !command && !modifiers.alt => {
                let (d_row, d_col) = match key {
                    "left" => (0, -1),
                    "right" => (0, 1),
                    "up" => (-1, 0),
                    _ => (1, 0),
                };
                self.move_selection(d_row, d_col, shift);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() && event.keystroke.key != "escape" {
            return;
        }
        if self.on_table_key(&event.keystroke.key, event.keystroke.modifiers, cx) {
            cx.stop_propagation();
        }
    }

    fn begin_edit(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        let Some(column) = table.columns.get(col) else {
            return;
        };
        let ColumnSource::Property(property) = &column.source else {
            return;
        };
        let Some(data) = table.rows.get(row) else {
            return;
        };
        let Some(cell) = data.cells.get(col) else {
            return;
        };
        let target = EditTarget {
            row,
            col,
            note_path: data.file.path.clone(),
            property: property.clone(),
            kind: cell.kind,
            shown: cell.text.clone(),
        };
        let text = cell.text.clone();
        self.editing = Some(target);
        self.editor.update(cx, |editor, cx| {
            editor.set_content(text, cx);
        });
        let focus = self.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn toggle_checkbox(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        let Some(column) = table.columns.get(col) else {
            return;
        };
        let ColumnSource::Property(property) = &column.source else {
            return;
        };
        let Some(data) = table.rows.get(row) else {
            return;
        };
        let Some(cell) = data.cells.get(col) else {
            return;
        };
        let checked = matches!(cell.value, painit_core::bases::Value::Bool(true));
        let target = EditTarget {
            row,
            col,
            note_path: data.file.path.clone(),
            property: property.clone(),
            kind: CellKind::Checkbox,
            shown: cell.text.clone(),
        };
        let value = if checked { "false" } else { "true" };
        self.write_property(&target, value, cx);
    }

    fn write_property(&mut self, target: &EditTarget, text: &str, cx: &mut Context<Self>) {
        let note_path = target.note_path.clone();
        let property = target.property.clone();
        let kind = target.kind;
        let result = self.write_and_record(&note_path, |files, note| {
            write_note_property(files, note, &property, kind, text)
        });
        match result {
            Ok(change) => {
                self.notice = None;
                if let Some(change) = change {
                    self.record_step(vec![change]);
                }
                self.rebuild_table(cx);
            }
            Err(error) => self.notice = Some(error),
        }
        self.editing = None;
        cx.emit(BasesEvent::Dirty(false));
        cx.notify();
    }

    const fn column_width(col: usize) -> f32 {
        if col == 0 { NAME_COLUMN } else { COLUMN_WIDTH }
    }

    // ---- rendering --------------------------------------------------------

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(36.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.panel)
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(
                        self.base
                            .views
                            .get(self.view_ix)
                            .map_or("Bases", |view| view.name.as_str())
                            .to_owned(),
                    ),
            )
            .children(self.base.views.iter().enumerate().map(|(index, view)| {
                let active = index == self.view_ix;
                div()
                    .id(SharedString::from(format!("bases-view-{index}")))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_M))
                    .bg(if active {
                        theme.secondary_container
                    } else {
                        theme.panel_alt
                    })
                    .border_1()
                    .border_color(if active { theme.outline } else { theme.border })
                    .text_color(if active { theme.primary } else { theme.muted })
                    .when(active, |pill| pill.font_weight(gpui::FontWeight::MEDIUM))
                    .text_size(px(FONT_UI_SMALL))
                    .cursor_pointer()
                    .when(!active, |pill| {
                        pill.hover(|style| {
                            style.bg(theme.surface_high).text_color(theme.foreground)
                        })
                    })
                    .child(view.name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.select_view(index, cx)))
            }))
            .child(
                div()
                    .id("bases-reload")
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.panel_alt)
                    .border_1()
                    .border_color(theme.border)
                    .text_color(theme.foreground)
                    .text_size(px(FONT_UI_SMALL))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.surface_high))
                    .child("Reload")
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
            .children(self.notice.as_ref().map(|notice| {
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.warning)
                    .child(notice.clone())
            }))
            .into_any_element()
    }

    fn render_header(&self, columns: &[Column]) -> AnyElement {
        let theme = self.theme;
        let mut cells = Vec::new();
        for (index, column) in columns.iter().enumerate() {
            cells.push(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .w(px(Self::column_width(index)))
                    .h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .border_r_1()
                    .border_color(theme.border)
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(column.display.clone())
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .h(px(ROW_HEIGHT))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.panel_alt)
            .children(cells)
            .into_any_element()
    }

    fn render_row(&self, row_ix: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let editable: Vec<bool> = self.table.as_ref().map_or_else(Vec::new, |table| {
            table
                .columns
                .iter()
                .map(|column| matches!(column.source, ColumnSource::Property(_)))
                .collect()
        });
        let has_range = self.selection.has_range();
        let selected = self.selection.range();
        let cursor = self.selection.cursor;
        let mut cells = Vec::new();
        for col in 0..editable.len() {
            let Some(cell) = row.cells.get(col) else {
                break;
            };
            let editing = self
                .editing
                .as_ref()
                .is_some_and(|target| target.row == row_ix && target.col == col);
            let width = Self::column_width(col);
            let mut element = div()
                .id(SharedString::from(format!("bases-{row_ix}-{col}")))
                .flex()
                .flex_shrink_0()
                .items_center()
                .w(px(width))
                .h(px(ROW_HEIGHT))
                .px(px(8.0))
                .border_r_1()
                .border_color(theme.border)
                .text_size(px(FONT_UI_SMALL))
                .text_color(if cell.error.is_some() {
                    theme.danger
                } else {
                    theme.foreground
                });
            if has_range && selected.contains((row_ix, col)) {
                element = element.bg(theme.selection);
            }
            if cursor == (row_ix, col) {
                element = element.border_1().border_color(theme.accent);
            }
            if editing {
                element = element.child(self.editor.clone());
            } else if cell.kind == CellKind::Checkbox {
                let checked = matches!(cell.value, painit_core::bases::Value::Bool(true));
                element = element.child(
                    div()
                        .size(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .border_1()
                        .border_color(if checked { theme.accent } else { theme.outline })
                        .bg(if checked {
                            theme.accent
                        } else {
                            theme.surface_lowest
                        })
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(theme.on_primary)
                        .when(checked, |checkbox| checkbox.child("✓")),
                );
            } else {
                element = element.child(cell.text.clone());
            }
            if !editing {
                let kind = cell.kind;
                let editable_cell = editable.get(col).copied() == Some(true);
                element = element.cursor_pointer().on_click(cx.listener(
                    move |this, event: &gpui::ClickEvent, window, cx| {
                        let shift = event.modifiers().shift;
                        this.click_cell(row_ix, col, shift);
                        if shift {
                            window.focus(&this.focus, cx);
                            cx.notify();
                            return;
                        }
                        if editable_cell {
                            if kind == CellKind::Checkbox {
                                window.focus(&this.focus, cx);
                                this.toggle_checkbox(row_ix, col, cx);
                            } else {
                                this.begin_edit(row_ix, col, window, cx);
                            }
                        } else {
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }
                    },
                ));
                if editable_cell {
                    element = element.hover(|style| style.bg(theme.hover));
                }
            }
            cells.push(element.into_any_element());
        }
        div()
            .flex()
            .h(px(ROW_HEIGHT))
            .border_b_1()
            .border_color(theme.border)
            .children(cells)
            .into_any_element()
    }

    fn drop_card(&mut self, drag: &CardDrag, target: Option<String>, cx: &mut Context<Self>) {
        let Some(group) = self
            .base
            .views
            .get(self.view_ix)
            .and_then(|view| view.group_by.as_ref())
        else {
            return;
        };
        let ColumnSource::Property(property) = painit_core::bases::source_of(&group.property)
        else {
            self.notice = Some(format!(
                "Cards cannot move between these groups: {} is not a note property",
                group.property
            ));
            cx.notify();
            return;
        };
        let kind = self.group_kind(target.as_deref(), &property);
        let value = target.unwrap_or_default();
        let note_path = drag.path.clone();
        let result = self.write_and_record(&note_path, |files, note| {
            write_note_property(files, note, &property, kind, &value)
        });
        match result {
            Ok(change) => {
                self.notice = None;
                if let Some(change) = change {
                    self.record_step(vec![change]);
                }
                self.rebuild_table(cx);
            }
            Err(error) => self.notice = Some(error),
        }
        self.editing = None;
        cx.emit(BasesEvent::Dirty(false));
        cx.notify();
    }

    /// How the notes already in group `key` store the grouped property.
    fn group_kind(&self, key: Option<&str>, property: &str) -> CellKind {
        let value = self
            .table
            .as_ref()
            .and_then(|table| {
                table
                    .groups
                    .iter()
                    .find(|group| key.is_some() && group.key.as_deref() == key)
            })
            .and_then(|group| group.rows.first())
            .and_then(|row| row.file.properties.get(property));
        match value {
            Some(Value::Bool(_)) => CellKind::Checkbox,
            Some(Value::Number(_)) => CellKind::Number,
            _ => CellKind::Text,
        }
    }

    fn grouped(&self) -> bool {
        self.base
            .views
            .get(self.view_ix)
            .is_some_and(|view| view.group_by.is_some())
    }

    fn group_header(&self, key: Option<&str>, rows: usize) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.muted)
            .child(key.unwrap_or("No value").to_owned())
            .child(format!("{rows}"))
            .into_any_element()
    }

    fn card_image(&self, row: &Row) -> Option<PathBuf> {
        let path = match &row.image.as_ref()?.value {
            Value::Link(link) => link.path.clone(),
            Value::File(file) => file.path.clone(),
            Value::Str(path) => path.clone(),
            _ => return None,
        };
        if path.trim().is_empty() {
            None
        } else {
            crate::vault_files::resolve(self.files.root(), Path::new(&path))
        }
    }

    fn render_card(
        &self,
        table: &Table,
        row_ix: usize,
        row: &Row,
        style: CardStyle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let mut card = div()
            .id(SharedString::from(format!("bases-card-{row_ix}")))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(style.width))
            .overflow_hidden()
            .rounded(px(RADIUS_M))
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_alt);
        if let Some(ratio) = style.image_ratio {
            let height = if ratio > 0.0 {
                style.width / ratio
            } else {
                style.width
            };
            let mut frame = div()
                .w_full()
                .h(px(height.max(1.0)))
                .flex_shrink_0()
                .overflow_hidden()
                .bg(theme.surface_lowest);
            if let Some(path) = self.card_image(row) {
                frame = frame.child(img(path).size_full().object_fit(match style.fit {
                    ImageFit::Cover => ObjectFit::Cover,
                    ImageFit::Contain => ObjectFit::Contain,
                }));
            }
            card = card.child(frame);
        }
        let title = row_title(row);
        let title_is_value = row
            .cells
            .first()
            .and_then(cell_display)
            .is_some_and(|text| !text.is_empty());
        let mut title_element = div()
            .id(SharedString::from(format!("bases-card-title-{row_ix}")))
            .min_w(px(0.0))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.foreground)
            .child(title.clone());
        if title_is_value && column_editable(table, 0) {
            title_element = title_element.cursor_pointer().on_click(
                cx.listener(move |this, _, window, cx| this.begin_edit(row_ix, 0, window, cx)),
            );
        }
        let body = row_body_cells(row).into_iter().map(|(col, value)| {
            let mut cell = div()
                .id(SharedString::from(format!("bases-card-{row_ix}-{col}")))
                .min_w(px(0.0))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.muted)
                .child(value);
            if column_editable(table, col) {
                cell = cell
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.begin_edit(row_ix, col, window, cx);
                    }));
            }
            cell
        });
        card = card.child(
            div()
                .flex()
                .flex_col()
                .min_w(px(0.0))
                .gap(px(2.0))
                .p(px(8.0))
                .child(title_element)
                .children(body),
        );
        if matches!(style.drag, DragMode::Draggable) {
            card = card.on_drag(
                CardDrag {
                    path: row.file.path.clone(),
                    title: title.into(),
                },
                move |drag, _, _, cx| {
                    cx.new(|_| CardGhost {
                        title: drag.title.clone(),
                        theme,
                    })
                },
            );
        }
        card.into_any_element()
    }

    fn render_cards(
        &self,
        table: &Table,
        layout: &CardsLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = (layout.card_size as f32).clamp(50.0, 800.0);
        let ratio = layout
            .image
            .as_ref()
            .map(|_| layout.image_aspect_ratio as f32);
        let grouped = self.grouped() && !table.groups.is_empty();
        let mut body = div()
            .id("bases-cards")
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll();
        if grouped {
            for (group, offset) in table.groups.iter().zip(group_row_offsets(table)) {
                body = body.child(self.group_header(group.key.as_deref(), group.rows.len()));
                let cards = group.rows.iter().enumerate().map(|(index, row)| {
                    let row_ix = offset + index;
                    self.render_card(
                        table,
                        row_ix,
                        row,
                        CardStyle {
                            width,
                            image_ratio: ratio,
                            fit: layout.image_fit,
                            drag: DragMode::Static,
                        },
                        cx,
                    )
                });
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.0))
                        .p(px(8.0))
                        .children(cards),
                );
            }
        } else {
            let cards = table.rows.iter().enumerate().map(|(row_ix, row)| {
                self.render_card(
                    table,
                    row_ix,
                    row,
                    CardStyle {
                        width,
                        image_ratio: ratio,
                        fit: layout.image_fit,
                        drag: DragMode::Static,
                    },
                    cx,
                )
            });
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .p(px(8.0))
                    .children(cards),
            );
        }
        body.into_any_element()
    }

    fn render_list(
        &self,
        table: &Table,
        layout: &ListLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let grouped = self.grouped() && !table.groups.is_empty();
        let sections: Vec<(Option<&str>, usize, &[Row])> = if grouped {
            table
                .groups
                .iter()
                .zip(group_row_offsets(table))
                .map(|(group, offset)| (group.key.as_deref(), offset, group.rows.as_slice()))
                .collect()
        } else {
            vec![(None, 0, table.rows.as_slice())]
        };
        let mut body = div()
            .id("bases-list")
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll();
        for (key, offset, rows) in sections {
            if grouped {
                body = body.child(self.group_header(key, rows.len()));
            }
            for (index, row) in rows.iter().enumerate() {
                let row_ix = offset + index;
                body = body.child(self.render_list_row(table, index + 1, row_ix, row, layout, cx));
            }
        }
        body.into_any_element()
    }

    fn render_list_row(
        &self,
        table: &Table,
        number: usize,
        row_ix: usize,
        row: &Row,
        layout: &ListLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let title = row_title(row);
        let title_is_value = row
            .cells
            .first()
            .and_then(cell_display)
            .is_some_and(|text| !text.is_empty());
        let values = row_body_cells(row);
        let mut line = div()
            .id(SharedString::from(format!(
                "bases-line-{number}-{}",
                row.file.path
            )))
            .flex()
            .flex_row()
            .items_start()
            .w_full()
            .px(px(8.0))
            .py(px(3.0))
            .gap(px(4.0))
            .overflow_hidden()
            .text_size(px(FONT_UI_SMALL));
        if let Some(marker) = list_marker(layout.markers, number) {
            line = line.child(
                div()
                    .flex_shrink_0()
                    .w(px(20.0))
                    .text_color(theme.muted)
                    .child(marker),
            );
        }
        let mut title_element = div()
            .id(SharedString::from(format!("bases-list-title-{row_ix}")))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(title);
        if title_is_value && column_editable(table, 0) {
            title_element = title_element.cursor_pointer().on_click(
                cx.listener(move |this, _, window, cx| this.begin_edit(row_ix, 0, window, cx)),
            );
        }
        let content = if layout.indent_properties {
            div()
                .flex()
                .flex_col()
                .min_w(px(0.0))
                .child(title_element)
                .children(values.into_iter().map(|(col, value)| {
                    let mut cell = div()
                        .id(SharedString::from(format!("bases-list-{row_ix}-{col}")))
                        .pl(px(16.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(theme.muted)
                        .child(value);
                    if column_editable(table, col) {
                        cell = cell.cursor_pointer().on_click(cx.listener(
                            move |this, _, window, cx| this.begin_edit(row_ix, col, window, cx),
                        ));
                    }
                    cell
                }))
        } else {
            let mut rest = String::new();
            if !values.is_empty() {
                rest.push_str(&layout.separator);
                rest.push_str(
                    &values
                        .iter()
                        .map(|(_, value)| value.clone())
                        .collect::<Vec<_>>()
                        .join(&layout.separator),
                );
            }
            div()
                .flex()
                .flex_row()
                .min_w(px(0.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(title_element),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(theme.muted)
                        .child(rest),
                )
        };
        line.child(content).into_any_element()
    }

    fn render_kanban(
        &self,
        table: &Table,
        layout: &KanbanLayout,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let width = (layout.column_width as f32).max(200.0);
        let grouped = !table.groups.is_empty();
        let columns: Vec<(Option<&str>, usize, &[Row])> = if grouped {
            table
                .groups
                .iter()
                .zip(group_row_offsets(table))
                .map(|(group, offset)| (group.key.as_deref(), offset, group.rows.as_slice()))
                .collect()
        } else {
            vec![(None, 0, table.rows.as_slice())]
        };
        let ratio = layout
            .image
            .as_ref()
            .map(|_| layout.image_aspect_ratio as f32);
        let board = div()
            .id("bases-kanban")
            .flex()
            .flex_row()
            .items_stretch()
            .flex_1()
            .min_h(px(0.0))
            .overflow_x_scroll()
            .gap(px(8.0))
            .p(px(8.0));
        let mut index = 0usize;
        let mut rendered = Vec::new();
        for (key, offset, rows) in columns {
            let title = if grouped {
                key.unwrap_or("No value")
            } else {
                "All"
            };
            let cards: Vec<AnyElement> = rows
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let row_ix = offset + index;
                    self.render_card(
                        table,
                        row_ix,
                        row,
                        CardStyle {
                            width: (width - 16.0).max(1.0),
                            image_ratio: ratio,
                            fit: layout.image_fit,
                            drag: DragMode::Draggable,
                        },
                        cx,
                    )
                })
                .collect();
            index += rows.len();
            rendered.push(
                div()
                    .id(SharedString::from(format!(
                        "bases-kanban-{index}-{}",
                        rows.len()
                    )))
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .w(px(width))
                    .gap(px(6.0))
                    .rounded(px(RADIUS_M))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.panel)
                    .p(px(8.0))
                    .on_drop(cx.listener({
                        let target = key.map(str::to_owned);
                        move |this, drag: &CardDrag, _, cx| {
                            this.drop_card(drag, target.clone(), cx);
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.foreground)
                            .child(title.to_owned())
                            .child(
                                div()
                                    .text_color(theme.muted)
                                    .child(format!("{}", rows.len())),
                            ),
                    )
                    .children(cards)
                    .into_any_element(),
            );
        }
        board.children(rendered).into_any_element()
    }

    fn render_table(&self, table: &Table, cx: &mut Context<Self>) -> AnyElement {
        if let Some(kind) = &table.unknown_kind {
            return div()
                .p(px(16.0))
                .text_color(self.theme.warning)
                .child(format!("Unknown view type: {kind}"))
                .into_any_element();
        }
        let total_width: f32 = (0..table.columns.len()).map(Self::column_width).sum();
        let rows: Vec<AnyElement> = table
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_row(index, row, cx))
            .collect();
        div()
            .id("bases-table")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_x_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(total_width))
                    .w_full()
                    .child(self.render_header(&table.columns))
                    .child(
                        div()
                            .id("bases-rows")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .children(rows),
                    ),
            )
            .into_any_element()
    }
}

impl Render for BasesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let toolbar = self.render_toolbar(cx);
        let body = match self.table.as_ref() {
            Some(table) => match self.layout.clone() {
                Layout::Cards(layout) => self.render_cards(table, &layout, cx),
                Layout::List(layout) => self.render_list(table, &layout, cx),
                Layout::Kanban(layout) => self.render_kanban(table, &layout, cx),
                Layout::Table(_) | Layout::Unknown(_) => self.render_table(table, cx),
            },
            None => div()
                .p(px(16.0))
                .text_color(theme.muted)
                .child(if self.loading {
                    "Reading the vault…"
                } else {
                    "This base has no view to render."
                })
                .into_any_element(),
        };
        div()
            .key_context("BasesView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.background)
            .child(toolbar)
            .children(self.error.as_ref().map(|error| {
                div()
                    .px(px(12.0))
                    .py(px(6.0))
                    .bg(theme.panel_alt)
                    .text_color(theme.danger)
                    .text_size(px(FONT_UI_SMALL))
                    .child(format!("This base could not be parsed: {error}"))
            }))
            .child(body)
    }
}

// ---- row helpers -----------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::scan::{bases_value, parent_folder, relative};
    use super::table::{
        clamp_selection, copy_grid, group_row_offsets, move_cursor, row_body_cells, row_title,
        table_bounds,
    };
    use super::yaml::{
        edited_value, nested_value, property_value, replace_nested_block, with_new_block,
        write_note_properties,
    };
    use painit_core::bases::{
        Bounds, CellKind, CellRange, Column, ColumnSource, Group, PropertyValue as SelectionValue,
        Row, Selection, Table, Value as BasesValue,
    };
    use painit_core::composer::properties::{Value, note_properties};
    use painit_core::frontmatter::MetadataValue;
    use std::path::Path;

    #[test]
    fn vault_paths_use_forward_slashes() {
        assert_eq!(
            relative(Path::new("/vault/notes/a.md"), Path::new("/vault")),
            "notes/a.md"
        );
        assert_eq!(
            parent_folder(Path::new("/vault/notes/a.md"), Path::new("/vault")),
            "notes"
        );
        assert_eq!(
            parent_folder(Path::new("/vault/a.md"), Path::new("/vault")),
            ""
        );
    }

    #[test]
    fn blank_text_clears_a_property() {
        assert_eq!(property_value(CellKind::Text, "status", "  "), Value::Empty);
        assert_eq!(
            property_value(CellKind::Text, "tags", "todo, doing"),
            Value::List(vec!["todo".to_owned(), "doing".to_owned()])
        );
    }

    #[test]
    fn a_list_stays_a_list() {
        let list = Value::List(vec!["Ann".to_owned(), "Bo".to_owned()]);
        assert_eq!(
            edited_value(Some(&list), CellKind::Text, "people", "Ann, Cy"),
            Ok(Value::List(vec!["Ann".to_owned(), "Cy".to_owned()]))
        );
        assert_eq!(
            edited_value(None, CellKind::Text, "people", "Ann, Cy"),
            Ok(Value::Text("Ann, Cy".to_owned()))
        );
        let commas = Value::List(vec!["Lee, Ann".to_owned()]);
        assert!(edited_value(Some(&commas), CellKind::Text, "people", "x").is_err());
        assert_eq!(
            nested_value(
                "meta:\n  people: [Ann, Bo]\n",
                &["meta".to_owned(), "people".to_owned()]
            ),
            Some(list)
        );
    }

    #[test]
    fn a_new_block_follows_the_files_format() {
        assert_eq!(
            with_new_block("\u{feff}body\r\n", "a: 1\r\n"),
            "\u{feff}---\r\na: 1\r\n---\r\nbody\r\n"
        );
    }

    #[test]
    fn numbers_and_checkboxes_keep_their_kind() {
        assert_eq!(
            property_value(CellKind::Number, "score", "3"),
            Value::Number(3.0)
        );
        assert_eq!(
            property_value(CellKind::Number, "score", "three"),
            Value::Text("three".to_owned())
        );
        assert_eq!(
            property_value(CellKind::Checkbox, "done", "TRUE"),
            Value::Checkbox(true)
        );
    }

    #[test]
    fn nested_edits_touch_only_the_leaf_and_keep_comments() {
        let yaml = "# keep this\nmeta: # mapping\n  status: todo # current\n  count: 2\nother: x\n";
        let out = replace_nested_block(yaml, &["meta".to_owned(), "status".to_owned()], "done")
            .expect("edit");
        assert_eq!(
            out,
            "# keep this\nmeta: # mapping\n  status: done # current\n  count: 2\nother: x\n"
        );
    }

    #[test]
    fn nested_edits_insert_missing_leaves_under_their_parent() {
        let yaml = "meta:\n  status: todo\n  count: 2\nother: x\n";
        let out = replace_nested_block(yaml, &["meta".to_owned(), "priority".to_owned()], "high")
            .expect("insert");
        assert_eq!(
            out,
            "meta:\n  status: todo\n  count: 2\n  priority: high\nother: x\n"
        );
    }

    #[test]
    fn nested_edits_append_a_missing_parent() {
        let yaml = "other: x\n";
        let out = replace_nested_block(yaml, &["new".to_owned(), "deep".to_owned()], "x")
            .expect("append");
        assert_eq!(out, "other: x\nnew:\n  deep: x\n");
    }

    fn cell(text: &str) -> painit_core::bases::Cell {
        painit_core::bases::Cell {
            value: painit_core::bases::Value::Str(text.to_owned()),
            error: None,
            kind: CellKind::Text,
            text: text.to_owned(),
        }
    }

    #[test]
    fn cards_take_the_first_cell_as_title_and_skip_empty_values() {
        let mut row = Row {
            file: std::sync::Arc::new(painit_core::bases::FileData {
                name: "A.md".to_owned(),
                ..painit_core::bases::FileData::default()
            }),
            cells: vec![cell("Alpha"), cell("todo"), cell(""), cell("3")],
            image: None,
        };
        assert_eq!(row_title(&row), "Alpha");
        assert_eq!(
            row_body_cells(&row),
            [(1, "todo".to_owned()), (3, "3".to_owned())]
        );
        row.cells[0] = cell("");
        assert_eq!(row_title(&row), "A.md");
    }

    #[test]
    fn metadata_becomes_a_bases_value() {
        assert_eq!(
            bases_value(&MetadataValue::Integer(7)),
            painit_core::bases::Value::Number(7.0)
        );
        assert_eq!(
            bases_value(&MetadataValue::String("done".to_owned())),
            painit_core::bases::Value::Str("done".to_owned())
        );
    }

    #[gpui::test]
    fn a_dropped_card_takes_the_groups_kind_of_value(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let base = |property: &str| {
            format!(
                "views:\n  - type: kanban\n    name: V\n    order: [file.name]\n    groupBy:\n      property: {property}\n      direction: ASC\n"
            )
        };
        std::fs::write(root.join("a.md"), "---\ndone: true\n---\n").unwrap();
        std::fs::write(root.join("b.md"), "---\ndone: false\n---\n").unwrap();
        std::fs::write(root.join("done.base"), base("note.done")).unwrap();
        std::fs::write(root.join("folder.base"), base("file.folder")).unwrap();
        let mut drop_first = |file: &str, group: &str| {
            let files = crate::session::test_support::files_in(root);
            let view = cx.new(|cx| super::BasesView::new(cx, file.into(), files));
            assert!(view.read_with(cx, |view, _| view.table.is_none() && view.loading));
            cx.run_until_parked();
            view.update(cx, |view, cx| {
                let mut rows = view.table.as_ref().unwrap().rows.iter();
                assert!(rows.any(|row| row.file.path == "b.md"));
                let drag = super::CardDrag {
                    path: "b.md".to_owned(),
                    title: "b".into(),
                };
                view.drop_card(&drag, Some(group.to_owned()), cx);
                view.notice.clone()
            })
        };
        assert_eq!(drop_first("done.base", "true"), None);
        let moved = "---\ndone: true\n---\n";
        assert_eq!(std::fs::read_to_string(root.join("b.md")).unwrap(), moved);
        assert!(drop_first("folder.base", "other").is_some());
        assert_eq!(std::fs::read_to_string(root.join("b.md")).unwrap(), moved);
    }

    fn column(source: ColumnSource) -> Column {
        Column {
            id: "col".to_owned(),
            display: "col".to_owned(),
            source,
        }
    }

    fn row(path: &str, cells: Vec<painit_core::bases::Cell>) -> Row {
        Row {
            file: std::sync::Arc::new(painit_core::bases::FileData {
                path: path.to_owned(),
                name: path.to_owned(),
                ..painit_core::bases::FileData::default()
            }),
            cells,
            image: None,
        }
    }

    fn value_cell(value: BasesValue, kind: CellKind, text: &str) -> painit_core::bases::Cell {
        painit_core::bases::Cell {
            value,
            error: None,
            kind,
            text: text.to_owned(),
        }
    }

    fn grouped_table() -> Table {
        let columns = vec![
            column(ColumnSource::Property("status".to_owned())),
            column(ColumnSource::Property("score".to_owned())),
        ];
        let rows: Vec<Row> = ["a.md", "b.md", "c.md", "d.md"]
            .iter()
            .map(|path| row(path, vec![cell("x"), cell("1")]))
            .collect();
        let groups = vec![
            Group {
                key: Some("todo".to_owned()),
                rows: rows[0..2].to_vec(),
            },
            Group {
                key: Some("done".to_owned()),
                rows: rows[2..4].to_vec(),
            },
        ];
        Table {
            columns,
            rows,
            groups,
            all_groups: Vec::new(),
            limited: false,
            unknown_kind: None,
        }
    }

    fn typed_table() -> Table {
        let columns = vec![
            column(ColumnSource::File("name".to_owned())),
            column(ColumnSource::Property("status".to_owned())),
            column(ColumnSource::Property("score".to_owned())),
            column(ColumnSource::Property("done".to_owned())),
        ];
        let rows = vec![
            row(
                "a.md",
                vec![
                    value_cell(BasesValue::Str("a.md".to_owned()), CellKind::Text, "a.md"),
                    cell("todo"),
                    value_cell(BasesValue::Number(1.5), CellKind::Number, "1.5"),
                    value_cell(BasesValue::Bool(true), CellKind::Checkbox, ""),
                ],
            ),
            row(
                "b.md",
                vec![
                    value_cell(BasesValue::Str("b.md".to_owned()), CellKind::Text, "b.md"),
                    cell("doing"),
                    value_cell(BasesValue::Number(2.0), CellKind::Number, "2"),
                    value_cell(BasesValue::Bool(false), CellKind::Checkbox, ""),
                ],
            ),
        ];
        Table {
            columns,
            rows,
            groups: Vec::new(),
            all_groups: Vec::new(),
            limited: false,
            unknown_kind: None,
        }
    }

    #[test]
    fn group_row_offsets_follow_the_flattened_row_order() {
        let table = grouped_table();
        let offsets = group_row_offsets(&table);
        assert_eq!(offsets, vec![0, 2]);
        for (offset, group) in offsets.into_iter().zip(&table.groups) {
            for (index, row) in group.rows.iter().enumerate() {
                assert_eq!(table.rows[offset + index].file.path, row.file.path);
            }
        }
    }

    #[test]
    fn a_selection_stays_inside_its_group_and_shrinks_with_the_table() {
        let table = grouped_table();
        assert_eq!(
            table_bounds(&table, 0),
            Bounds {
                first_row: 0,
                last_row: 1,
                columns: 2
            }
        );
        assert_eq!(
            table_bounds(&table, 3),
            Bounds {
                first_row: 2,
                last_row: 3,
                columns: 2
            }
        );
        let mut shifted = Selection::at((3, 1));
        shifted.extend_to((0, 0), table_bounds(&table, 3));
        assert_eq!(shifted.corner, Some((2, 0)));

        let mut all = Selection::at((3, 1));
        all.select_all(Bounds {
            first_row: 0,
            last_row: 3,
            columns: 2,
        });
        clamp_selection(&mut all, &table);
        assert_eq!(all.cursor, (3, 1));
        assert_eq!(
            all.range(),
            CellRange {
                top: 2,
                bottom: 3,
                start: 0,
                end: 1
            }
        );

        let shrunk = Table {
            columns: vec![column(ColumnSource::Property("status".to_owned()))],
            rows: vec![row("a.md", vec![cell("x")])],
            groups: Vec::new(),
            all_groups: Vec::new(),
            limited: false,
            unknown_kind: None,
        };
        clamp_selection(&mut all, &shrunk);
        assert_eq!(all.cursor, (0, 0));
        assert_eq!(
            all.range(),
            CellRange {
                top: 0,
                bottom: 0,
                start: 0,
                end: 0
            }
        );

        let mut outside = Selection::at((9, 9));
        outside.extend_to(
            (8, 8),
            Bounds {
                first_row: 0,
                last_row: 1,
                columns: 2,
            },
        );
        clamp_selection(&mut outside, &table);
        assert_eq!(outside.cursor, (3, 1));
        assert_eq!(outside.corner, Some((2, 1)));
    }

    #[test]
    fn a_plain_arrow_collapses_the_range_and_moves_the_cursor() {
        let bounds = Bounds {
            first_row: 0,
            last_row: 1,
            columns: 2,
        };
        let mut selection = Selection::at((0, 0));
        selection.extend(1, 1, bounds);
        assert!(selection.has_range());
        move_cursor(&mut selection, 1, 0, bounds);
        assert_eq!(selection.cursor, (1, 1));
        assert!(!selection.has_range());
        assert_eq!(selection.range(), CellRange::of((1, 1), (1, 1)));
    }

    #[test]
    fn copy_turns_a_range_into_tsv_and_keeps_property_types() {
        let copied = copy_grid(
            &typed_table(),
            CellRange {
                top: 0,
                bottom: 1,
                start: 0,
                end: 3,
            },
        );
        assert_eq!(copied.text, "a.md\ttodo\t1.5\ttrue\nb.md\tdoing\t2\tfalse");
        assert_eq!(
            copied.cells,
            vec![
                vec![
                    None,
                    Some(SelectionValue::Text("todo".to_owned())),
                    Some(SelectionValue::Number(1.5)),
                    Some(SelectionValue::Checkbox(true)),
                ],
                vec![
                    None,
                    Some(SelectionValue::Text("doing".to_owned())),
                    Some(SelectionValue::Number(2.0)),
                    Some(SelectionValue::Checkbox(false)),
                ],
            ]
        );
    }

    #[test]
    fn a_row_batch_writes_every_property_and_keeps_comments() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let note = root.join("note.md");
        std::fs::write(
            &note,
            "---\n# keep this\nstatus: todo\nmeta:\n  count: 1\n---\nbody\n",
        )
        .unwrap();
        let files = crate::session::test_support::files_in(root);
        let values = vec![
            ("status".to_owned(), SelectionValue::Text("true".to_owned())),
            ("score".to_owned(), SelectionValue::Number(2.5)),
            ("flag".to_owned(), SelectionValue::Checkbox(true)),
            ("empty".to_owned(), SelectionValue::Empty),
            ("meta.count".to_owned(), SelectionValue::Number(3.0)),
        ];
        write_note_properties(&files, &note, &values).unwrap();
        let text = std::fs::read_to_string(&note).unwrap();
        assert!(text.contains("# keep this\nstatus: \"true\"\n"), "{text}");
        let properties = note_properties(&text).unwrap();
        assert_eq!(properties.get("score").unwrap().value, Value::Number(2.5));
        assert_eq!(properties.get("flag").unwrap().value, Value::Checkbox(true));
        assert_eq!(properties.get("empty").unwrap().value, Value::Empty);
        assert!(text.contains("meta:\n  count: 3\n"), "{text}");
        assert!(text.ends_with("---\nbody\n"), "{text}");
    }

    const TABLE_BASE: &str = "filters:\n  and:\n    - 'file.ext == \"md\"'\nviews:\n  - type: table\n    name: T\n    order: [file.name, status, score, done]\n";

    fn table_view(
        cx: &mut gpui::TestAppContext,
    ) -> (tempfile::TempDir, gpui::Entity<super::BasesView>) {
        use gpui::AppContext as _;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(
            root.join("a.md"),
            "---\nstatus: todo\nscore: 1.5\ndone: true\n---\nbody a\n",
        )
        .unwrap();
        std::fs::write(
            root.join("b.md"),
            "---\nstatus: doing\nscore: 2\ndone: false\n---\nbody b\n",
        )
        .unwrap();
        std::fs::write(root.join("t.base"), TABLE_BASE).unwrap();
        let files = crate::session::test_support::files_in(root);
        let view = cx.new(|cx| super::BasesView::new(cx, "t.base".into(), files));
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.table.is_some()));
        (directory, view)
    }

    #[gpui::test]
    fn keyboard_selects_copies_and_collapses_a_range(cx: &mut gpui::TestAppContext) {
        let (_directory, view) = table_view(cx);
        let shift = gpui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let control = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        view.update(cx, |view, cx| {
            assert_eq!(view.selection.cursor, (0, 0));
            assert!(view.on_table_key("down", shift, cx));
            assert!(view.on_table_key("right", shift, cx));
        });
        view.read_with(cx, |view, _| {
            assert_eq!(view.selection.cursor, (1, 1));
            assert_eq!(
                view.selection.range(),
                CellRange {
                    top: 0,
                    bottom: 1,
                    start: 0,
                    end: 1
                }
            );
        });
        view.update(cx, |view, cx| assert!(view.on_table_key("c", control, cx)));
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("a.md\ttodo\nb.md\tdoing")
        );
        view.update(cx, |view, cx| {
            assert!(view.on_table_key("down", gpui::Modifiers::default(), cx));
            assert!(!view.selection.has_range());
            assert_eq!(view.selection.cursor, (1, 1));
            assert!(view.on_table_key("a", control, cx));
            assert_eq!(
                view.selection.range(),
                CellRange {
                    top: 0,
                    bottom: 1,
                    start: 0,
                    end: 3
                }
            );
            assert!(view.on_table_key("escape", gpui::Modifiers::default(), cx));
            assert!(!view.selection.has_range());
            assert_eq!(view.selection.cursor, (1, 1));
        });
    }

    #[gpui::test]
    fn an_external_paste_writes_strings_over_the_selected_block(cx: &mut gpui::TestAppContext) {
        let (directory, view) = table_view(cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            "true\t1.5\nabc\t12,5".to_owned(),
        ));
        let control = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        view.update(cx, |view, cx| {
            view.click_cell(0, 1, false);
            view.click_cell(0, 2, true);
            assert!(view.on_table_key("v", control, cx));
        });
        cx.run_until_parked();
        let a = note_properties(&std::fs::read_to_string(directory.path().join("a.md")).unwrap())
            .unwrap();
        let b = note_properties(&std::fs::read_to_string(directory.path().join("b.md")).unwrap())
            .unwrap();
        assert_eq!(
            a.get("status").unwrap().value,
            Value::Text("true".to_owned())
        );
        assert_eq!(a.get("score").unwrap().value, Value::Text("1.5".to_owned()));
        assert_eq!(
            b.get("status").unwrap().value,
            Value::Text("abc".to_owned())
        );
        assert_eq!(
            b.get("score").unwrap().value,
            Value::Text("12,5".to_owned())
        );
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.selection.range(),
                CellRange {
                    top: 0,
                    bottom: 1,
                    start: 1,
                    end: 2
                }
            );
            assert!(view.selection.has_range());
        });
    }

    #[gpui::test]
    fn pasting_the_tables_own_copy_keeps_property_types(cx: &mut gpui::TestAppContext) {
        let (directory, view) = table_view(cx);
        let control = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        view.update(cx, |view, cx| {
            view.click_cell(0, 2, false);
            view.click_cell(1, 3, true);
            assert!(view.on_table_key("c", control, cx));
        });
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("1.5\ttrue\n2\tfalse")
        );
        view.update(cx, |view, cx| {
            view.click_cell(0, 1, false);
            view.click_cell(1, 2, true);
            assert!(view.on_table_key("v", control, cx));
        });
        cx.run_until_parked();
        let a = note_properties(&std::fs::read_to_string(directory.path().join("a.md")).unwrap())
            .unwrap();
        let b = note_properties(&std::fs::read_to_string(directory.path().join("b.md")).unwrap())
            .unwrap();
        assert_eq!(a.get("status").unwrap().value, Value::Number(1.5));
        assert_eq!(a.get("score").unwrap().value, Value::Checkbox(true));
        assert_eq!(b.get("status").unwrap().value, Value::Number(2.0));
        assert_eq!(b.get("score").unwrap().value, Value::Checkbox(false));
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.selection.range(),
                CellRange {
                    top: 0,
                    bottom: 1,
                    start: 1,
                    end: 2
                }
            );
        });
    }

    #[gpui::test]
    fn delete_clears_only_editable_cells_and_keeps_the_range(cx: &mut gpui::TestAppContext) {
        let (directory, view) = table_view(cx);
        let control = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        view.update(cx, |view, cx| {
            assert!(view.on_table_key("a", control, cx));
            assert_eq!(
                view.selection.range(),
                CellRange {
                    top: 0,
                    bottom: 1,
                    start: 0,
                    end: 3
                }
            );
            assert!(view.on_table_key("delete", gpui::Modifiers::default(), cx));
        });
        cx.run_until_parked();
        for (name, body) in [("a.md", "body a\n"), ("b.md", "body b\n")] {
            let text = std::fs::read_to_string(directory.path().join(name)).unwrap();
            let properties = note_properties(&text).unwrap();
            for key in ["status", "score", "done"] {
                assert_eq!(
                    properties.get(key).unwrap().value,
                    Value::Empty,
                    "{name} {key}"
                );
            }
            assert!(text.ends_with(body), "{text}");
        }
        view.read_with(cx, |view, _| {
            let table = view.table.as_ref().unwrap();
            assert_eq!(table.rows.len(), 2);
            assert_eq!(table.columns.len(), 4);
            assert_eq!(
                view.selection.range(),
                CellRange {
                    top: 0,
                    bottom: 1,
                    start: 0,
                    end: 3
                }
            );
            assert!(view.selection.has_range());
        });
    }

    #[gpui::test]
    fn clicks_select_read_only_cells_and_shift_click_extends(cx: &mut gpui::TestAppContext) {
        let (_directory, view) = table_view(cx);
        view.update(cx, |view, _| {
            view.click_cell(0, 0, false);
            assert_eq!(view.selection.cursor, (0, 0));
            assert!(!view.selection.has_range());
            view.click_cell(1, 1, true);
            assert_eq!(view.selection.cursor, (0, 0));
            assert_eq!(
                view.selection.range(),
                CellRange {
                    top: 0,
                    bottom: 1,
                    start: 0,
                    end: 1
                }
            );
            view.click_cell(0, 2, false);
            assert_eq!(view.selection.cursor, (0, 2));
            assert!(!view.selection.has_range());
        });
    }

    #[gpui::test]
    fn undo_and_redo_restore_exact_note_bytes_for_a_paste(cx: &mut gpui::TestAppContext) {
        let (directory, view) = table_view(cx);
        let original_a = std::fs::read(directory.path().join("a.md")).unwrap();
        let original_b = std::fs::read(directory.path().join("b.md")).unwrap();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            "true\t1.5\nabc\t12,5".to_owned(),
        ));
        let control = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        let redo = gpui::Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        view.update(cx, |view, cx| {
            view.click_cell(0, 1, false);
            view.click_cell(0, 2, true);
            assert!(view.on_table_key("v", control, cx));
        });
        cx.run_until_parked();
        let pasted_a = std::fs::read(directory.path().join("a.md")).unwrap();
        let pasted_b = std::fs::read(directory.path().join("b.md")).unwrap();
        assert_ne!(pasted_a, original_a);
        assert_ne!(pasted_b, original_b);

        view.update(cx, |view, cx| {
            assert_eq!(view.cell_history.depth(), (1, 0));
            assert!(view.on_table_key("z", control, cx));
        });
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(directory.path().join("a.md")).unwrap(),
            original_a
        );
        assert_eq!(
            std::fs::read(directory.path().join("b.md")).unwrap(),
            original_b
        );

        view.update(cx, |view, cx| {
            assert_eq!(view.cell_history.depth(), (0, 1));
            assert!(view.on_table_key("z", redo, cx));
        });
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(directory.path().join("a.md")).unwrap(),
            pasted_a
        );
        assert_eq!(
            std::fs::read(directory.path().join("b.md")).unwrap(),
            pasted_b
        );

        view.update(cx, |view, cx| {
            assert!(view.on_table_key("z", control, cx));
        });
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            view.click_cell(0, 1, false);
            view.click_cell(0, 2, true);
            assert!(view.on_table_key("delete", gpui::Modifiers::default(), cx));
        });
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            assert_eq!(view.cell_history.depth(), (1, 0));
            assert!(view.on_table_key("z", redo, cx));
            assert_eq!(view.cell_history.depth(), (1, 0));
        });
    }

    #[gpui::test]
    fn undo_restores_a_typed_cell_edit_and_redo_applies_it_again(cx: &mut gpui::TestAppContext) {
        let (directory, view) = table_view(cx);
        let original = std::fs::read(directory.path().join("a.md")).unwrap();
        view.update(cx, |view, cx| {
            let target = super::EditTarget {
                row: 0,
                col: 1,
                note_path: "a.md".into(),
                property: "status".into(),
                kind: super::CellKind::Text,
                shown: "todo".into(),
            };
            view.write_property(&target, "doing", cx);
        });
        cx.run_until_parked();
        let edited = std::fs::read(directory.path().join("a.md")).unwrap();
        assert_ne!(edited, original);
        let text = String::from_utf8(edited.clone()).unwrap();
        assert!(text.contains("status: doing"));

        view.update(cx, |view, cx| {
            assert_eq!(view.cell_history.depth(), (1, 0));
            view.undo_cells(cx);
        });
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(directory.path().join("a.md")).unwrap(),
            original
        );
        view.update(cx, |view, cx| {
            assert_eq!(view.cell_history.depth(), (0, 1));
            view.redo_cells(cx);
        });
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(directory.path().join("a.md")).unwrap(),
            edited
        );
    }
}
