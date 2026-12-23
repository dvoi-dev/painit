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
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, ObjectFit,
    Render, SharedString, Subscription, Window, div, img, prelude::*, px,
};
use indexmap::IndexMap;

use painit_core::bases::{
    Base, CardsLayout, CellKind, Column, ColumnSource, DateValue, Env, FileData, ImageFit,
    KanbanLayout, Layout, LinkValue, ListLayout, Markers, Row, Table, Value, build,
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
use table::{cell_display, column_editable, global_row, list_marker, row_body_cells, row_title};
use yaml::write_note_property;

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
        self.rebuild_table(cx);
        self.layout = self
            .base
            .views
            .get(index)
            .map_or_else(Layout::default, Layout::of);
        self.editing = None;
        cx.notify();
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
        let note = self.files.root().join(&target.note_path);
        let result = write_note_property(&self.files, &note, &target.property, target.kind, text);
        match result {
            Ok(()) => {
                self.notice = None;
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
            if editable.get(col).copied() == Some(true) && !editing {
                let kind = cell.kind;
                element = element
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if kind == CellKind::Checkbox {
                            this.toggle_checkbox(row_ix, col, cx);
                        } else {
                            this.begin_edit(row_ix, col, window, cx);
                        }
                    }));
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
        let note = self.files.root().join(&drag.path);
        let value = target.unwrap_or_default();
        let result = write_note_property(&self.files, &note, &property, kind, &value);
        match result {
            Ok(()) => {
                self.notice = None;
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
        let mut index = 0usize;
        if grouped {
            for group in &table.groups {
                body = body.child(self.group_header(group.key.as_deref(), group.rows.len()));
                let cards = group.rows.iter().map(|row| {
                    let row_ix = global_row(table, row);
                    let card = self.render_card(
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
                    );
                    index += 1;
                    card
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
                let card = self.render_card(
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
                );
                index += 1;
                card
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
        let sections: Vec<(Option<&str>, &[Row])> = if grouped {
            table
                .groups
                .iter()
                .map(|group| (group.key.as_deref(), group.rows.as_slice()))
                .collect()
        } else {
            vec![(None, table.rows.as_slice())]
        };
        let mut body = div()
            .id("bases-list")
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll();
        for (key, rows) in sections {
            if grouped {
                body = body.child(self.group_header(key, rows.len()));
            }
            for (index, row) in rows.iter().enumerate() {
                let row_ix = global_row(table, row);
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
        let columns: Vec<(Option<&str>, &[Row])> = if grouped {
            table
                .groups
                .iter()
                .map(|group| (group.key.as_deref(), group.rows.as_slice()))
                .collect()
        } else {
            vec![(None, table.rows.as_slice())]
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
        for (key, rows) in columns {
            let title = if grouped {
                key.unwrap_or("No value")
            } else {
                "All"
            };
            let cards: Vec<AnyElement> = rows
                .iter()
                .map(|row| {
                    let row_ix = global_row(table, row);
                    let card = self.render_card(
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
                    );
                    index += 1;
                    card
                })
                .collect();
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
    use super::table::{row_body_cells, row_title};
    use super::yaml::{
        edited_value, nested_value, property_value, replace_nested_block, with_new_block,
    };
    use painit_core::bases::{CellKind, Row};
    use painit_core::composer::properties::Value;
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
}
