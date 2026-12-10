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

use chrono::{DateTime, Local};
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
    row: usize,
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
}

/// The GPUI Bases tab.
pub struct BasesView {
    base: Base,
    path: PathBuf,
    vault_root: PathBuf,
    table: Option<Table>,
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
    /// Opens the base at `path`, resolving a relative path against `vault_root`.
    pub fn new(cx: &mut Context<Self>, path: PathBuf, vault_root: PathBuf) -> Self {
        let theme = Theme::default();
        let full = resolve_path(&path, &vault_root);
        let (base, error) = load_base(&full);
        let table = build_table(&base, 0, &full, &vault_root);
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
                    this.write_property(&target, &content, cx);
                }
            },
        );
        Self {
            base,
            path: full,
            vault_root,
            table,
            layout,
            view_ix: 0,
            error,
            notice: None,
            theme,
            editor,
            _editor_subscription: editor_subscription,
            editing: None,
            focus: cx.focus_handle(),
        }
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
        self.table = build_table(&self.base, self.view_ix, &self.path, &self.vault_root);
        self.layout = self
            .base
            .views
            .get(self.view_ix)
            .map_or_else(Layout::default, Layout::of);
        cx.notify();
    }

    fn select_view(&mut self, index: usize, cx: &mut Context<Self>) {
        self.view_ix = index;
        self.table = build_table(&self.base, index, &self.path, &self.vault_root);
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
        };
        let value = if checked { "false" } else { "true" };
        self.write_property(&target, value, cx);
    }

    fn write_property(&mut self, target: &EditTarget, text: &str, cx: &mut Context<Self>) {
        let note = self.vault_root.join(&target.note_path);
        let result = write_note_property(&note, &target.property, target.kind, text);
        match result {
            Ok(()) => {
                self.notice = None;
                self.table = build_table(&self.base, self.view_ix, &self.path, &self.vault_root);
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
                    .border_color(theme.border)
                    .text_color(if active {
                        theme.on_primary_container
                    } else {
                        theme.muted
                    })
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
                        .text_color(theme.surface_lowest)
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
        let Some(path) = self
            .table
            .as_ref()
            .and_then(|table| table.rows.get(drag.row))
            .map(|row| row.file.path.clone())
        else {
            return;
        };
        let property = group
            .property
            .strip_prefix("note.")
            .unwrap_or(&group.property)
            .to_owned();
        let note = self.vault_root.join(path);
        let value = target.unwrap_or_default();
        let result = write_note_property(&note, &property, CellKind::Text, &value);
        match result {
            Ok(()) => {
                self.notice = None;
                self.table = build_table(&self.base, self.view_ix, &self.path, &self.vault_root);
            }
            Err(error) => self.notice = Some(error),
        }
        self.editing = None;
        cx.emit(BasesEvent::Dirty(false));
        cx.notify();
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
        } else if Path::new(&path).is_absolute() {
            Some(PathBuf::from(path))
        } else {
            Some(self.vault_root.join(path))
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
                    row: row_ix,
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
                .child("This base has no view to render.")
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

fn cell_display(cell: &painit_core::bases::Cell) -> Option<String> {
    match cell.kind {
        CellKind::Checkbox => Some(if matches!(cell.value, Value::Bool(true)) {
            "✓".to_owned()
        } else {
            String::new()
        }),
        CellKind::Text | CellKind::Number => (!cell.text.is_empty()).then(|| cell.text.clone()),
    }
}

/// The first column's rendered value, or the file name when it is empty.
fn row_title(row: &Row) -> String {
    row.cells
        .first()
        .and_then(cell_display)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| row.file.name.clone())
}

/// The index of a row in the table's flat row list.
fn global_row(table: &Table, row: &Row) -> usize {
    table
        .rows
        .iter()
        .position(|candidate| candidate.file.path == row.file.path)
        .unwrap_or(0)
}

fn column_editable(table: &Table, column: usize) -> bool {
    matches!(
        table.columns.get(column).map(|column| &column.source),
        Some(ColumnSource::Property(_))
    )
}

/// The remaining columns' rendered values with their column indices.
fn row_body_cells(row: &Row) -> Vec<(usize, String)> {
    row.cells
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(column, cell)| cell_display(cell).map(|text| (column, text)))
        .filter(|(_, text)| !text.is_empty())
        .collect()
}

fn list_marker(markers: Markers, number: usize) -> Option<String> {
    match markers {
        Markers::Bullet => Some("•".to_owned()),
        Markers::Number => Some(format!("{number}.")),
        Markers::None => None,
    }
}

// ---- loading ---------------------------------------------------------------

fn resolve_path(path: &Path, vault_root: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        vault_root.join(path)
    }
}

fn load_base(path: &Path) -> (Base, Option<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => match Base::from_yaml(&text) {
            Ok(base) => (base, None),
            Err(error) => (Base::default(), Some(error.to_string())),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Base::default(), None),
        Err(error) => (
            Base::default(),
            Some(format!("could not read {}: {error}", path.display())),
        ),
    }
}

fn build_table(base: &Base, view_ix: usize, base_path: &Path, vault_root: &Path) -> Option<Table> {
    if base.views.is_empty() && view_ix > 0 {
        return None;
    }
    let mut files = collect_files(vault_root);
    let base_file = base_file_data(base_path, vault_root);
    if let Some(base_file) = base_file.clone() {
        files.push(base_file);
    }
    let env = Env {
        files,
        base_file,
        now: Local::now().naive_local(),
    };
    Some(build(base, view_ix, &env))
}

fn collect_files(root: &Path) -> Vec<Arc<FileData>> {
    let mut paths = Vec::new();
    walk(root, 0, &mut paths);
    paths.sort();
    let notes: Vec<ScannedNote> = paths
        .into_iter()
        .take(MAX_FILES)
        .filter_map(|path| scan_file(&path, root))
        .collect();
    let mut index = VaultIndex::new();
    let mut ids = Vec::with_capacity(notes.len());
    for note in &notes {
        match NotePath::parse(&note.data.path) {
            Ok(path) => {
                let id = NoteId::from_path(&path);
                let indexed = Note::new(path, NoteContent::new(note.content.clone()));
                let _ = index.upsert_note(&indexed, &note.document);
                ids.push(Some(id));
            }
            Err(_) => ids.push(None),
        }
    }
    notes
        .into_iter()
        .zip(ids)
        .map(|(mut note, id)| {
            if let Some(id) = id
                && let Ok(links) = index.backlinks(&id)
            {
                note.data.backlinks = links
                    .iter()
                    .map(|link| {
                        let path = link.source_path.as_str().to_owned();
                        LinkValue {
                            display: Some(last_segment(&path).to_owned()),
                            path,
                        }
                    })
                    .collect();
            }
            Arc::new(note.data)
        })
        .collect()
}

struct ScannedNote {
    data: FileData,
    document: Document,
    content: String,
}

fn last_segment(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if path.is_dir() {
            walk(&path, depth + 1, out);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            out.push(path);
        }
    }
}

fn base_file_data(path: &Path, root: &Path) -> Option<Arc<FileData>> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Arc::new(FileData {
        name: path.file_name()?.to_string_lossy().into_owned(),
        basename: path.file_stem()?.to_string_lossy().into_owned(),
        fullname: path.file_name()?.to_string_lossy().into_owned(),
        path: relative(path, root),
        folder: parent_folder(path, root),
        ext: "base".to_owned(),
        size: metadata.len() as f64,
        ctime: created(&metadata),
        mtime: modified(&metadata),
        tags: Vec::new(),
        links: Vec::new(),
        embeds: Vec::new(),
        backlinks: Vec::new(),
        properties: IndexMap::new(),
    }))
}

fn scan_file(path: &Path, root: &Path) -> Option<ScannedNote> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let content = std::fs::read_to_string(path).ok()?;
    let basename = path.file_stem()?.to_string_lossy().into_owned();
    let document = Document::parse(&content, &basename);
    let mut links = Vec::new();
    let mut embeds = Vec::new();
    for link in &document.links {
        let value = LinkValue {
            path: link.target.clone(),
            display: link.alias.clone(),
        };
        if link.embed {
            embeds.push(value);
        } else {
            links.push(value);
        }
    }
    let data = FileData {
        name: path.file_name()?.to_string_lossy().into_owned(),
        basename,
        fullname: path.file_name()?.to_string_lossy().into_owned(),
        path: relative(path, root),
        folder: parent_folder(path, root),
        ext: "md".to_owned(),
        size: metadata.len() as f64,
        ctime: created(&metadata),
        mtime: modified(&metadata),
        tags: document
            .tags
            .iter()
            .map(|tag| format!("#{}", tag.name))
            .collect(),
        links,
        embeds,
        backlinks: Vec::new(),
        properties: yaml_properties(&document),
    };
    Some(ScannedNote {
        data,
        document,
        content,
    })
}

fn yaml_properties(document: &Document) -> IndexMap<String, Value> {
    let mut map = IndexMap::new();
    for (key, value) in &document.frontmatter.metadata {
        map.insert(key.clone(), bases_value(value));
    }
    if !document.frontmatter.tags.is_empty() {
        map.entry("tags".to_owned()).or_insert_with(|| {
            Value::List(
                document
                    .frontmatter
                    .tags
                    .iter()
                    .map(|tag| Value::Str(tag.clone()))
                    .collect(),
            )
        });
    }
    if !document.frontmatter.aliases.is_empty() {
        map.entry("aliases".to_owned()).or_insert_with(|| {
            Value::List(
                document
                    .frontmatter
                    .aliases
                    .iter()
                    .map(|alias| Value::Str(alias.clone()))
                    .collect(),
            )
        });
    }
    map
}

fn bases_value(value: &MetadataValue) -> Value {
    match value {
        MetadataValue::Null => Value::Null,
        MetadataValue::Bool(value) => Value::Bool(*value),
        MetadataValue::Integer(value) => Value::Number(*value as f64),
        MetadataValue::Float(value) => Value::Number(*value),
        MetadataValue::String(value) => Value::Str(value.clone()),
        MetadataValue::Sequence(items) => Value::List(items.iter().map(bases_value).collect()),
        MetadataValue::Mapping(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), bases_value(value)))
                .collect(),
        ),
    }
}

fn created(metadata: &std::fs::Metadata) -> Option<DateValue> {
    metadata
        .created()
        .ok()
        .or_else(|| metadata.modified().ok())
        .map(|time| DateValue {
            at: DateTime::<Local>::from(time).naive_local(),
            has_time: true,
        })
}

fn modified(metadata: &std::fs::Metadata) -> Option<DateValue> {
    metadata.modified().ok().map(|time| DateValue {
        at: DateTime::<Local>::from(time).naive_local(),
        has_time: true,
    })
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn parent_folder(path: &Path, root: &Path) -> String {
    let relative = relative(path, root);
    relative
        .rsplit_once('/')
        .map_or_else(String::new, |(folder, _)| folder.to_owned())
}

// ---- writing ---------------------------------------------------------------

fn write_note_property(
    note: &Path,
    property: &str,
    kind: CellKind,
    text: &str,
) -> Result<(), String> {
    if property.contains('.') {
        return write_nested_property(note, property, kind, text);
    }
    let source = std::fs::read_to_string(note)
        .map_err(|error| format!("could not read {}: {error}", note.display()))?;
    let value = property_value(kind, property, text);
    let updated = match note_properties(&source) {
        Some(existing) => {
            let changes = [Change::Set {
                key: property.to_owned(),
                value,
            }];
            match plan(&source, &existing, &changes) {
                Some(edits) => apply(&source, &edits),
                None => source.clone(),
            }
        }
        None => {
            let entry = properties::render_entry(property, &value, "\n");
            format!("---\n{entry}\n---\n{source}")
        }
    };
    if updated == source {
        return Ok(());
    }
    std::fs::write(note, updated)
        .map_err(|error| format!("could not write {}: {error}", note.display()))
}

/// One parsed key line of a YAML mapping block.
struct YamlLine {
    /// Byte just past this line's newline, where a following line starts.
    next_start: usize,
    indent: usize,
    key: Option<String>,
    path: Vec<String>,
    has_value: bool,
    value_start: usize,
    value_end: usize,
}

fn yaml_lines(yaml: &str) -> Vec<YamlLine> {
    let mut lines = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut offset = 0;
    for raw in yaml.split_inclusive('\n') {
        let next_start = offset + raw.len();
        let line_start = offset;
        let line = raw.trim_end_matches(['\n', '\r']);
        let line_end = line_start + line.len();
        let indent = line.len() - line.trim_start_matches(' ').len();
        let content = &line[indent..];
        let mut entry = YamlLine {
            next_start,
            indent,
            key: None,
            path: Vec::new(),
            has_value: false,
            value_start: line_end,
            value_end: line_end,
        };
        if !content.is_empty() && !content.starts_with('#') && content != "---" {
            if let Some((key, colon)) = parse_yaml_key(content) {
                while stack.last().is_some_and(|(level, _)| *level >= indent) {
                    stack.pop();
                }
                let mut path: Vec<String> = stack.iter().map(|(_, key)| key.clone()).collect();
                path.push(key.clone());
                let after = &content[colon + 1..];
                let leading = after.len() - after.trim_start().len();
                let value_start = line_start + indent + colon + 1 + leading;
                let rest = &yaml[value_start..line_end];
                let has_value = !rest.trim().is_empty() && !rest.trim_start().starts_with('#');
                let value_end = if has_value {
                    let end = comment_index(rest).unwrap_or(rest.len());
                    value_start + rest[..end].trim_end().len()
                } else {
                    value_start
                };
                entry = YamlLine {
                    next_start,
                    indent,
                    key: Some(key.clone()),
                    path,
                    has_value,
                    value_start,
                    value_end,
                };
                stack.push((indent, key));
            }
        }
        lines.push(entry);
        offset = next_start;
    }
    lines
}

fn parse_yaml_key(content: &str) -> Option<(String, usize)> {
    if content.starts_with('-') {
        return None;
    }
    if content.starts_with('"') || content.starts_with('\'') {
        let quote = content.chars().next()?;
        let mut escaped = false;
        let mut close = None;
        for (index, character) in content.char_indices().skip(1) {
            if escaped {
                escaped = false;
                continue;
            }
            if quote == '"' && character == '\\' {
                escaped = true;
                continue;
            }
            if character == quote {
                close = Some(index);
                break;
            }
        }
        let close = close?;
        let rest = &content[close + 1..];
        let colon = close + 1 + rest.find(':')?;
        let raw = &content[..=close];
        return Some((unquote_yaml_key(raw), colon));
    }
    for (index, character) in content.char_indices() {
        if character != ':' {
            continue;
        }
        let next = content[index + 1..].chars().next();
        if next.is_none() || next == Some(' ') || next == Some('\t') {
            let key = content[..index].trim();
            if key.is_empty() {
                return None;
            }
            return Some((unquote_yaml_key(key), index));
        }
    }
    None
}

fn unquote_yaml_key(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        return raw[1..raw.len() - 1]
            .replace("\\\\", "\\")
            .replace("\\\"", "\"");
    }
    if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        return raw[1..raw.len() - 1].replace("''", "'");
    }
    raw.to_owned()
}

fn comment_index(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if active == '"' && character == '\\' {
                escaped = true;
            } else if character == active {
                quote = None;
            }
            continue;
        }
        if character == '"' || character == '\'' {
            quote = Some(character);
        } else if character == '#'
            && (index == 0 || text[..index].ends_with(' ') || text[..index].ends_with('\t'))
        {
            return Some(index);
        }
    }
    None
}

fn nested_block(segments: &[String], scalar: &str, indent: usize) -> String {
    let mut out = String::new();
    for (index, segment) in segments.iter().enumerate() {
        let level = indent + index * 2;
        out.push_str(&" ".repeat(level));
        out.push_str(&properties::render_key(segment));
        if index + 1 == segments.len() && !scalar.is_empty() {
            out.push_str(": ");
            out.push_str(scalar);
        } else {
            out.push(':');
        }
        out.push('\n');
    }
    out
}

fn replace_nested_block(yaml: &str, segments: &[String], scalar: &str) -> Result<String, String> {
    let lines = yaml_lines(yaml);
    if let Some(line) = lines.iter().find(|line| line.path == segments) {
        if !line.has_value {
            return Err(format!(
                "{} already holds nested values",
                segments.join(".")
            ));
        }
        let mut out = String::with_capacity(yaml.len() + scalar.len());
        out.push_str(&yaml[..line.value_start]);
        out.push_str(scalar);
        out.push_str(&yaml[line.value_end..]);
        return Ok(out);
    }
    let mut best: Option<(usize, &YamlLine, usize)> = None;
    for (index, line) in lines.iter().enumerate() {
        if line.key.is_none() || line.path.len() >= segments.len() {
            continue;
        }
        if segments.starts_with(&line.path) {
            let deeper = best.is_none_or(|(_, _, length)| line.path.len() > length);
            if deeper {
                best = Some((index, line, line.path.len()));
            }
        }
    }
    let (insert_at, indent, rest) = if let Some((index, line, length)) = best {
        if line.has_value {
            return Err(format!(
                "{} is not a mapping in this note",
                line.path.join(".")
            ));
        }
        let mut insert = line.next_start;
        for later in lines.iter().skip(index + 1) {
            if later.key.is_some() && later.indent <= line.indent {
                break;
            }
            insert = later.next_start;
        }
        (insert, line.indent + 2, &segments[length..])
    } else {
        (yaml.len(), 0, segments)
    };
    if rest.is_empty() {
        return Err("empty nested property path".to_owned());
    }
    let block = nested_block(rest, scalar, indent);
    let mut out = String::with_capacity(yaml.len() + block.len() + 1);
    out.push_str(&yaml[..insert_at]);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&block);
    out.push_str(&yaml[insert_at..]);
    Ok(out)
}

fn nested_scalar(value: &PropertyValue) -> String {
    match value {
        PropertyValue::Text(text) | PropertyValue::Other(text) => properties::render_scalar(text),
        PropertyValue::Number(_) | PropertyValue::Checkbox(_) => value.display(),
        PropertyValue::Empty => String::new(),
        PropertyValue::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| properties::render_scalar(item))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Writes a dotted property such as `meta.status` through the nested mapping
/// it names.
///
/// Only the leaf's value bytes change: comments, key order, quoting elsewhere,
/// and the note body stay byte-for-byte identical. Missing keys are inserted
/// with two-space indentation at the end of the deepest existing parent.
fn write_nested_property(
    note: &Path,
    property: &str,
    kind: CellKind,
    text: &str,
) -> Result<(), String> {
    let source = std::fs::read_to_string(note)
        .map_err(|error| format!("could not read {}: {error}", note.display()))?;
    let segments: Vec<String> = property
        .split('.')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    if segments.is_empty() {
        return Err(format!("{property} is not a property path"));
    }
    let scalar = nested_scalar(&property_value(kind, property, text));
    let updated = match note_properties(&source) {
        Some(existing) => {
            let yaml = &source[existing.yaml.clone()];
            let yaml = replace_nested_block(yaml, &segments, &scalar)?;
            let mut out = String::with_capacity(source.len() + yaml.len());
            out.push_str(&source[..existing.yaml.start]);
            out.push_str(&yaml);
            out.push_str(&source[existing.yaml.end..]);
            out
        }
        None => {
            let block = nested_block(&segments, &scalar, 0);
            format!("---\n{block}---\n{source}")
        }
    };
    if updated == source {
        return Ok(());
    }
    std::fs::write(note, updated)
        .map_err(|error| format!("could not write {}: {error}", note.display()))
}

fn property_value(kind: CellKind, property: &str, text: &str) -> PropertyValue {
    match kind {
        CellKind::Checkbox => PropertyValue::Checkbox(text.trim().eq_ignore_ascii_case("true")),
        CellKind::Number => text.trim().parse::<f64>().map_or_else(
            |_| PropertyValue::Text(text.to_owned()),
            PropertyValue::Number,
        ),
        CellKind::Text => {
            if text.trim().is_empty() {
                PropertyValue::Empty
            } else if matches!(property, "tags" | "aliases")
                && text.contains(',')
                && !text.contains('\n')
            {
                PropertyValue::List(
                    text.split(',')
                        .map(|item| item.trim().trim_start_matches('#').to_owned())
                        .filter(|item| !item.is_empty())
                        .collect(),
                )
            } else {
                PropertyValue::Text(text.to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        bases_value, parent_folder, property_value, relative, replace_nested_block, row_body_cells,
        row_title,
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
}
