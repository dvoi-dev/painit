use super::helpers::{OutlineFold, filter_outline_rows, natural_cmp, visible_outline_rows};
use super::*;

/// A heading being dragged in the outline pane.
#[derive(Debug, Clone)]
struct OutlineDrag {
    line: u32,
    title: SharedString,
}

/// The floating card shown while an outline heading is dragged.
struct OutlineGhost {
    title: SharedString,
    theme: Theme,
}

impl Render for OutlineGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .bg(self.theme.surface_high)
            .border_1()
            .border_color(self.theme.accent)
            .text_size(px(FONT_UI_SMALL))
            .text_color(self.theme.foreground)
            .child(self.title.clone())
    }
}

/// One navigable row of the backlinks pane in render order.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BacklinkListRow {
    Group(NotePaneGroup),
    Note {
        id: String,
        title: String,
        note: NoteId,
    },
    Snippet {
        id: String,
        text: String,
        ranges: Vec<Range<usize>>,
        note: NoteId,
        line: Option<u32>,
        mention: Option<MentionLink>,
    },
}

/// An unlinked mention the Link button can turn into a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MentionLink {
    target: NoteId,
    source_range: Range<usize>,
    mentioned: String,
}

/// The text shown when editing a property row's value.
fn property_edit_text(row: &PropertyRow) -> String {
    if row.kind == "tags" {
        row.value
            .split_whitespace()
            .map(|tag| tag.trim_start_matches('#'))
            .filter(|tag| !tag.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        row.value.clone()
    }
}

/// Shown when a value has more structure than a one-line field can hold.
const NESTED_PROPERTY: &str = "Edit this property in the note's source; it has nested values";

/// Returns the text a value's field opens with, or `None` when a one-line
/// field cannot hold the value without losing structure. `row_text` is the
/// pane's own text for simple values.
fn property_field_text(
    kind: &str,
    value: Option<&painit_core::composer::properties::Value>,
    row_text: String,
) -> Option<String> {
    use painit_core::composer::properties::Value;
    match value {
        Some(Value::Other(_)) => None,
        Some(Value::Text(text)) if text.contains('\n') => None,
        Some(Value::List(items)) if items.iter().any(|item| item.contains('\n')) => None,
        Some(Value::List(items)) if kind == "list" => Some(join_list_items(items)),
        Some(Value::Text(text)) if kind == "list" => {
            Some(join_list_items(std::slice::from_ref(text)))
        }
        None if kind == "object" => None,
        _ => Some(row_text),
    }
}

/// Joins list items with commas, quoting the ones that would not survive
/// [`split_list_items`].
fn join_list_items(items: &[String]) -> String {
    items
        .iter()
        .map(|item| {
            if item.is_empty() || item.contains(',') || item.starts_with('"') || item.trim() != item
            {
                format!("\"{}\"", item.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                item.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Splits a list field at its commas, except inside double quotes.
fn split_list_items(text: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        if let Some((item, after)) = quoted_list_item(rest) {
            items.push(item);
            rest = after.trim_start();
        } else {
            let (item, after) = rest.split_once(',').unwrap_or((rest, ""));
            if !item.trim().is_empty() {
                items.push(item.trim().to_owned());
            }
            rest = after.trim_start();
        }
    }
    items
}

/// Reads a leading `"quoted item"` and returns it with the text after its
/// comma. Text that only starts with a quote is not a quoted item.
fn quoted_list_item(text: &str) -> Option<(String, &str)> {
    let mut chars = text.strip_prefix('"')?.chars();
    let mut item = String::new();
    loop {
        match chars.next()? {
            '\\' => item.push(chars.next()?),
            '"' => break,
            other => item.push(other),
        }
    }
    let after = chars.as_str().trim_start();
    if after.is_empty() {
        Some((item, after))
    } else {
        Some((item, after.strip_prefix(',')?))
    }
}

/// Builds the editable YAML value for a property field commit.
fn property_value_from_text(
    key: &str,
    kind: &str,
    raw: &str,
) -> painit_core::composer::properties::Value {
    use painit_core::composer::properties::Value;
    let text = raw.trim();
    match kind {
        "tags" => {
            let items: Vec<String> = text
                .split(|c: char| c == ',' || c.is_whitespace())
                .map(|item| item.trim().trim_start_matches('#').trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect();
            if items.is_empty() {
                Value::Empty
            } else {
                Value::List(items)
            }
        }
        "list" => {
            let items = split_list_items(text);
            if items.is_empty() {
                Value::Empty
            } else {
                Value::List(items)
            }
        }
        "bool" => {
            if text.is_empty() {
                Value::Empty
            } else {
                Value::Checkbox(text.eq_ignore_ascii_case("true"))
            }
        }
        "number" => {
            if text.is_empty() {
                Value::Empty
            } else {
                text.parse::<f64>()
                    .map_or_else(|_| Value::Text(text.to_owned()), Value::Number)
            }
        }
        _ if key == "tags" => property_value_from_text(key, "tags", raw),
        _ => {
            if text.is_empty() {
                Value::Empty
            } else {
                Value::Text(text.to_owned())
            }
        }
    }
}

/// Infers a new property's YAML value from its typed text.
fn infer_property_value(text: &str) -> painit_core::composer::properties::Value {
    use painit_core::composer::properties::Value;
    let text = text.trim();
    if text.is_empty() {
        Value::Empty
    } else if text.eq_ignore_ascii_case("true") {
        Value::Checkbox(true)
    } else if text.eq_ignore_ascii_case("false") {
        Value::Checkbox(false)
    } else if let Ok(number) = text.parse::<f64>() {
        Value::Number(number)
    } else if text.contains(',') {
        Value::List(
            text.split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
        )
    } else {
        Value::Text(text.to_owned())
    }
}

/// The icon for an All properties type label.
fn property_kind_icon(kind: &str) -> IconName {
    match kind {
        "tags" => IconName::Hash,
        "list" | "object" => IconName::List,
        "bool" => IconName::CheckCircle,
        _ => IconName::FileText,
    }
}

/// Keyboard navigation target for a snippet row.
#[derive(Clone, Copy)]
pub(super) struct SnippetNavigation {
    index: usize,
    line: Option<u32>,
}

impl WorkspaceView {
    /// Opens the right sidebar on `pane`.
    pub(super) fn show_note_pane(&mut self, pane: NotePane, cx: &mut Context<Self>) {
        self.right_visible = true;
        self.note_pane = pane;
        if pane == NotePane::AllProperties {
            self.refresh_all_properties();
        }
        cx.notify();
    }

    /// Rebuilds the All properties rows when the index changed.
    pub(super) fn refresh_all_properties(&mut self) {
        let key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.sidebar_cache.all_properties_key == Some(key) {
            return;
        }
        self.sidebar_cache.all_properties = self.session.all_properties();
        self.sidebar_cache.all_properties_key = Some(key);
    }

    /// Schedules a debounced write of the workspace's per-pane UI state.
    pub(super) fn schedule_workspace_state_save(&mut self, cx: &mut Context<Self>) {
        self.workspace_state_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.workspace_state_save_task = None;
                this.save_workspace_state(cx);
            });
        }));
    }

    /// Writes the Backlinks, Outline pane, and in-document block state to the vault.
    pub(super) fn save_workspace_state(&mut self, cx: &mut Context<Self>) {
        let Some(mut workspace) = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::workspace_state)
        else {
            return;
        };
        workspace.set_pane("backlinks", self.backlink_state.to_config());
        let outline = painit_core::settings::PaneState {
            show_search: Some(self.outline_show_search),
            search_query: Some(self.outline_filter.clone()),
            ..Default::default()
        };
        workspace.set_pane("outline", outline);
        workspace
            .panes
            .retain(|key, _| !key.starts_with("document:"));
        for (note, state) in &self.doc_backlink_states {
            workspace.set_pane(format!("document:{}", note.as_str()), state.to_config());
        }
        if let Err(error) = self.session.update_workspace_state(workspace) {
            self.status = error.to_string();
            cx.notify();
        }
    }

    /// Toggles whether backlinks show the surrounding lines.
    pub(super) fn toggle_backlink_context(&mut self, cx: &mut Context<Self>) {
        self.backlink_state.extra_context = !self.backlink_state.extra_context;
        self.sidebar_cache.mentions.key = None;
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Toggles whether every backlinks section starts collapsed.
    pub(super) fn toggle_backlink_collapse_all(&mut self, cx: &mut Context<Self>) {
        self.backlink_state.collapse_all = !self.backlink_state.collapse_all;
        self.backlink_state.linked_collapsed = self.backlink_state.collapse_all;
        self.backlink_state.unlinked_collapsed = self.backlink_state.collapse_all;
        self.collapsed_groups.remove(&NotePaneGroup::Linked);
        self.collapsed_groups
            .remove(&NotePaneGroup::UnlinkedIncoming);
        if self.backlink_state.collapse_all {
            self.collapsed_groups.insert(NotePaneGroup::Linked);
            self.collapsed_groups
                .insert(NotePaneGroup::UnlinkedIncoming);
        }
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Cycles the Backlinks pane's sort order.
    pub(super) fn cycle_backlink_sort(&mut self, cx: &mut Context<Self>) {
        self.backlink_state.sort = self.backlink_state.sort.next();
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Shows or hides the Backlinks pane's search filter.
    pub(super) fn toggle_backlink_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backlink_state.show_search = !self.backlink_state.show_search;
        if self.backlink_state.show_search {
            let handle = self.backlink_filter_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Empties the Backlinks pane's filter while keeping its field focused.
    pub(super) fn clear_backlink_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backlink_filter_input
            .update(cx, |input, cx| input.load_content("", cx));
        self.backlink_state.search_query.clear();
        self.backlink_selection = None;
        let handle = self.backlink_filter_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// The trimmed, lowercased Backlinks pane filter.
    fn backlink_query(&self) -> String {
        self.backlink_state.search_query.trim().to_lowercase()
    }

    /// Shows or hides the Outline pane's search filter.
    pub(super) fn toggle_outline_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outline_show_search = !self.outline_show_search;
        if self.outline_show_search {
            let handle = self.outline_filter_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Empties the Outline pane's filter while keeping its field focused.
    pub(super) fn clear_outline_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outline_filter_input
            .update(cx, |input, cx| input.load_content("", cx));
        self.outline_filter.clear();
        let handle = self.outline_filter_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    pub(super) fn render_right_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_right_drag = self
            .sidebar_resize
            .is_some_and(|drag| drag.edge == SidebarEdge::Right);
        let has_plugins = !self.plugin_panels.is_empty() || !self.plugin_diagnostics.is_empty();
        let pane = if self.note_pane == NotePane::Plugins && !has_plugins {
            NotePane::Outline
        } else {
            self.note_pane
        };
        let (count, body) = match pane {
            NotePane::Outline => self.render_outline(cx),
            NotePane::Backlinks => self.render_backlinks(cx),
            NotePane::Outgoing => self.render_outgoing(cx),
            NotePane::Properties => self.render_properties(cx),
            NotePane::AllProperties => self.render_all_properties(cx),
            NotePane::Footnotes => self.render_footnotes(cx),
            NotePane::Plugins => self.render_plugins(cx),
        };
        let content = div()
            .id("right-sidebar")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .px(px(8.0))
            .py(px(8.0))
            .child(body)
            .children(self.watcher_diagnostics.iter().map(|diagnostic| {
                div()
                    .px(px(8.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone())
            }));
        let mut tabs = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(8.0))
            .border_b_1()
            .border_color(theme.divider);
        for (id, icon_name, target) in [
            ("note-pane-outline", IconName::List, NotePane::Outline),
            (
                "note-pane-backlinks",
                IconName::Backlink,
                NotePane::Backlinks,
            ),
            ("note-pane-outgoing", IconName::Outgoing, NotePane::Outgoing),
            (
                "note-pane-properties",
                IconName::Properties,
                NotePane::Properties,
            ),
            (
                "note-pane-all-properties",
                IconName::Hash,
                NotePane::AllProperties,
            ),
            (
                "note-pane-footnotes",
                IconName::Superscript,
                NotePane::Footnotes,
            ),
            ("note-pane-plugins", IconName::Puzzle, NotePane::Plugins),
        ] {
            if target == NotePane::Plugins && !has_plugins {
                continue;
            }
            let state = if pane == target {
                TabState::Active
            } else {
                TabState::Inactive
            };
            tabs = tabs.child(self.sidebar_tab_button(
                id,
                icon_name,
                state,
                cx.listener(move |this, _event, _window, cx| this.show_note_pane(target, cx)),
            ));
        }
        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(SUBHEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(16.0))
            .border_b_1()
            .border_color(theme.divider)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(pane.title())
                    .children(count.filter(|count| *count > 0).map(|count| {
                        div()
                            .text_color(theme.outline)
                            .child(SharedString::from(count.to_string()))
                    })),
            )
            .children((pane == NotePane::Outline).then(|| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(self.pane_chip(
                        "outline-filter",
                        "Filter",
                        self.outline_show_search,
                        cx.listener(|this, _event, window, cx| {
                            this.toggle_outline_search(window, cx);
                        }),
                    ))
                    .child(self.outline_auto_scroll_toggle(cx))
                    .child(self.explorer_icon_button(
                        "outline-collapse-all",
                        IconName::ChevronsDownUp,
                        TabState::Inactive,
                        cx.listener(|this, _event, _window, cx| {
                            this.collapse_all_outline(cx);
                        }),
                    ))
                    .child(self.explorer_icon_button(
                        "outline-expand-all",
                        IconName::ChevronsUpDown,
                        TabState::Inactive,
                        cx.listener(|this, _event, _window, cx| {
                            this.expand_all_outline(cx);
                        }),
                    ))
            }))
            .children((pane == NotePane::Backlinks).then(|| self.backlink_pane_controls(cx)));
        let filter = if pane == NotePane::Backlinks && self.backlink_state.show_search {
            Some(self.render_backlink_filter(cx))
        } else if pane == NotePane::Outline && self.outline_show_search {
            Some(self.render_outline_filter(cx))
        } else {
            None
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .w(px(self.right_sidebar_width))
            .min_w(px(MIN_SIDEBAR_WIDTH))
            .max_w(px(MAX_SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_hidden()
            .bg(theme.panel)
            .border_l_1()
            .border_color(if active_right_drag {
                theme.accent
            } else {
                theme.divider
            })
            .child(tabs)
            .child(title)
            .children(filter)
            .child(content)
            .child(self.render_sidebar_resize_handle(SidebarEdge::Right, cx))
            .into_any_element()
    }

    /// The centred message of a pane with nothing to list.
    pub(super) fn empty_note_pane(&self, icon_name: IconName, message: &'static str) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .py(px(32.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(icon(icon_name, 22.0, theme.outline))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.outline)
                    .child(message),
            )
            .into_any_element()
    }

    pub(super) fn render_plugins(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let mut content = div().flex().flex_col().gap(px(10.0));
        for panel in &self.plugin_panels {
            content = content.child(self.render_plugin_panel(panel, cx));
        }
        content = content.children(self.plugin_diagnostics.iter().map(|diagnostic| {
            div()
                .px(px(8.0))
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.danger)
                .child(diagnostic.clone())
        }));
        (Some(self.plugin_panels.len()), content.into_any_element())
    }

    pub(super) fn render_properties(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let Some(_note) = self.session.active_note() else {
            return (
                None,
                self.empty_note_pane(IconName::Properties, "No note is open"),
            );
        };
        let rows = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.rows.as_slice());
        let editing = self.active_property_edit();
        let mut list = div().flex().flex_col().gap(px(2.0));
        if rows.is_empty() {
            list = list
                .child(self.empty_note_pane(IconName::Properties, "No properties in this note"));
        }
        for row in rows {
            let editing_value = matches!(
                editing,
                Some(PropertyEditTarget::Value { key, .. }) if key == &row.key
            );
            let editing_key = matches!(
                editing,
                Some(PropertyEditTarget::Key { key }) if key == &row.key
            );
            let key_el = if editing_key {
                div()
                    .w(px(96.0))
                    .flex_shrink_0()
                    .child(self.recessed_input_well(self.property_input.clone()))
                    .into_any_element()
            } else {
                let edit_key = row.key.clone();
                let edit_value = row.key.clone();
                div()
                    .id(SharedString::from(format!("property-key-{}", row.key)))
                    .w(px(96.0))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .cursor_pointer()
                    .text_color(theme.muted)
                    .hover(|style| style.text_color(theme.foreground))
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.begin_property_edit(
                            PropertyEditTarget::Key {
                                key: edit_key.clone(),
                            },
                            edit_value.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(row.key.clone())
                    .into_any_element()
            };
            let value_el = if editing_value {
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.recessed_input_well(self.property_input.clone()))
                    .into_any_element()
            } else {
                let edit_key = row.key.clone();
                let kind = row.kind;
                let edit_text = property_edit_text(row);
                let value = if matches!(row.kind, "tags" | "list") {
                    let separator = if row.kind == "tags" { " " } else { ", " };
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.0))
                        .children(row.value.split(separator).map(|item| {
                            div()
                                .px(px(7.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(theme.surface_high)
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.primary)
                                .child(item.trim_start_matches('#').to_owned())
                        }))
                        .into_any_element()
                } else {
                    div()
                        .text_color(theme.foreground)
                        .child(row.value.clone())
                        .into_any_element()
                };
                div()
                    .id(SharedString::from(format!("property-value-{}", row.key)))
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.begin_property_value_edit(
                            edit_key.clone(),
                            kind,
                            edit_text.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(value)
                    .into_any_element()
            };
            let delete_key = row.key.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("property-{}", row.key)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .min_h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .hover(|style| style.bg(theme.hover))
                    .child(div().flex_shrink_0().child(icon(
                        property_icon(row),
                        14.0,
                        theme.outline,
                    )))
                    .child(key_el)
                    .child(value_el)
                    .child(
                        div()
                            .id(SharedString::from(format!("property-delete-{}", row.key)))
                            .size(px(18.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS_S))
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover))
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                cx.stop_propagation();
                                this.delete_property(&delete_key, cx);
                            }))
                            .child(icon(IconName::X, 11.0, theme.outline)),
                    ),
            );
            if let Some(target) = editing
                && matches!(target, PropertyEditTarget::Value { key, .. } | PropertyEditTarget::Key { key } if key == &row.key)
            {
                list = list.child(self.property_edit_actions(cx));
            }
        }
        if matches!(editing, Some(PropertyEditTarget::New)) {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .child("key: value"),
                    )
                    .child(self.recessed_input_well(self.property_input.clone()))
                    .child(self.property_edit_actions(cx)),
            );
        }
        list = list.child(
            div()
                .id("properties-add")
                .mt(px(4.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(RADIUS_S))
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.muted)
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                .on_click(cx.listener(|this, _event, window, cx| {
                    this.begin_property_edit(PropertyEditTarget::New, String::new(), window, cx);
                }))
                .child("+ Add property"),
        );
        (Some(rows.len()), list.into_any_element())
    }

    /// The Save and Cancel buttons under an open property field.
    fn property_edit_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(4.0))
            .child(self.action_button(
                "property-edit-cancel",
                "Cancel",
                cx.listener(|this, _event, _window, cx| this.cancel_property_edit(cx)),
            ))
            .child(self.action_button(
                "property-edit-save",
                "Save",
                cx.listener(|this, _event, _window, cx| {
                    let content = this.property_input.read(cx).content().to_owned();
                    this.commit_property_edit(&content, cx);
                }),
            ))
            .into_any_element()
    }

    /// The open property edit, when it belongs to the active note.
    fn active_property_edit(&self) -> Option<&PropertyEditTarget> {
        self.property_edit
            .as_ref()
            .filter(|edit| self.session.active_note() == Some(&edit.note))
            .map(|edit| &edit.target)
    }

    /// The text a property's field opens with, or `None` when it must be
    /// edited in the note's source.
    fn property_value_field(
        &self,
        key: &str,
        kind: &str,
        row_text: String,
        cx: &Context<Self>,
    ) -> Option<String> {
        let properties = self
            .session
            .active_note()
            .and_then(|note| self.property_source(note, cx))
            .and_then(|text| painit_core::composer::properties::note_properties(&text));
        let value = properties
            .as_ref()
            .and_then(|properties| properties.get(key))
            .map(|property| &property.value);
        property_field_text(kind, value, row_text)
    }

    /// The current text of `note`: the editor's when it is loaded there.
    fn property_source(&self, note: &NoteId, cx: &Context<Self>) -> Option<String> {
        if self.loaded_note.as_ref() == Some(note) {
            Some(self.editor.read(cx).content().to_owned())
        } else {
            self.session.note_content(note).map(ToOwned::to_owned)
        }
    }

    pub(super) fn begin_property_value_edit(
        &mut self,
        key: String,
        kind: &'static str,
        row_text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = self.property_value_field(&key, kind, row_text, cx) {
            self.begin_property_edit(PropertyEditTarget::Value { key, kind }, text, window, cx);
        } else {
            self.status = NESTED_PROPERTY.to_owned();
            cx.notify();
        }
    }

    fn begin_property_edit(
        &mut self,
        target: PropertyEditTarget,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.session.active_note().cloned() else {
            return;
        };
        let initial = self.property_input.update(cx, |input, cx| {
            input.load_content(text, cx);
            input.select_all_text(cx);
            input.content().to_owned()
        });
        self.property_edit = Some(PropertyEdit {
            note,
            target,
            initial,
        });
        let handle = self.property_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    fn cancel_property_edit(&mut self, cx: &mut Context<Self>) {
        self.property_edit = None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    pub(super) fn commit_property_edit(&mut self, raw: &str, cx: &mut Context<Self>) {
        let Some(edit) = self.property_edit.clone() else {
            return;
        };
        if self.session.active_note() != Some(&edit.note) {
            self.property_edit = None;
            self.status = "Property edit cancelled: another note is open".to_owned();
            cx.notify();
            return;
        }
        let change = match edit.target {
            PropertyEditTarget::Value { .. } if raw == edit.initial => {
                self.cancel_property_edit(cx);
                return;
            }
            PropertyEditTarget::Value { key, kind } => {
                if self
                    .property_value_field(&key, kind, String::new(), cx)
                    .is_none()
                {
                    self.property_edit = None;
                    self.status = NESTED_PROPERTY.to_owned();
                    cx.notify();
                    return;
                }
                painit_core::composer::properties::Change::Set {
                    key: key.clone(),
                    value: property_value_from_text(&key, kind, raw),
                }
            }
            PropertyEditTarget::Key { key } => {
                let new_key = raw.trim();
                if new_key.is_empty() || new_key == key {
                    self.property_edit = None;
                    cx.notify();
                    return;
                }
                painit_core::composer::properties::Change::Rename {
                    from: key,
                    to: new_key.to_owned(),
                }
            }
            PropertyEditTarget::New => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    self.property_edit = None;
                    cx.notify();
                    return;
                }
                let (key, value_text) = match trimmed.split_once(':') {
                    Some((key, value)) => (key.trim(), value.trim()),
                    None => (trimmed, ""),
                };
                if key.is_empty() {
                    self.property_edit = None;
                    cx.notify();
                    return;
                }
                if self
                    .property_value_field(key, "text", String::new(), cx)
                    .is_none()
                {
                    self.property_edit = None;
                    self.status = NESTED_PROPERTY.to_owned();
                    cx.notify();
                    return;
                }
                painit_core::composer::properties::Change::Set {
                    key: key.to_owned(),
                    value: infer_property_value(value_text),
                }
            }
        };
        self.apply_property_change(change, cx);
        self.property_edit = None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    fn delete_property(&mut self, key: &str, cx: &mut Context<Self>) {
        self.apply_property_change(
            painit_core::composer::properties::Change::Remove {
                key: key.to_owned(),
            },
            cx,
        );
        self.property_edit = None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    /// Applies one surgical frontmatter edit to the active note, through the
    /// editor buffer when it is loaded so the change is undoable and autosaved.
    fn apply_property_change(
        &mut self,
        change: painit_core::composer::properties::Change,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            return;
        };
        let loaded = self.loaded_note.as_ref() == Some(&note);
        let Some(text) = self.property_source(&note, cx) else {
            self.status = "The note is not open".to_owned();
            return;
        };
        let changes = [change];
        if let Some(props) = painit_core::composer::properties::note_properties(&text) {
            let Some(edits) = painit_core::composer::properties::plan(&text, &props, &changes)
            else {
                self.status = "Property unchanged".to_owned();
                return;
            };
            if loaded {
                let selection = self.editor.read(cx).selection_range();
                let plan = edits
                    .iter()
                    .map(|edit| (edit.start..edit.end, edit.text.clone()))
                    .collect();
                self.editor
                    .update(cx, |editor, cx| editor.apply_edit_plan(plan, selection, cx));
            } else {
                let updated = painit_core::composer::properties::apply(&text, &edits);
                let _modified = self.session.set_note_content(&note, updated);
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
            }
            self.status = "Updated property".to_owned();
        } else if let painit_core::composer::properties::Change::Set { key, value } = &changes[0] {
            let entry = painit_core::composer::properties::render_entry(key, value, "\n");
            let insertion = format!("---\n{entry}\n---\n");
            if loaded {
                self.editor.update(cx, |editor, cx| {
                    editor.apply_edit_plan(vec![(0..0, insertion)], 0..0, cx);
                });
            } else {
                let updated = format!("{insertion}{text}");
                let _modified = self.session.set_note_content(&note, updated);
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
            }
            self.status = "Added property".to_owned();
        }
    }

    pub(super) fn render_all_properties(
        &self,
        cx: &mut Context<Self>,
    ) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let entries = self.sidebar_cache.all_properties.as_slice();
        if entries.is_empty() {
            return (
                None,
                self.empty_note_pane(IconName::Hash, "No properties in this vault"),
            );
        }
        let mut list = div().flex().flex_col().gap(px(2.0));
        for entry in entries {
            let key = entry.key.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("all-property-{}", entry.key)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .min_h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.search_property(&key, cx);
                    }))
                    .child(icon(property_kind_icon(entry.kind), 14.0, theme.outline))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(theme.foreground)
                            .child(entry.key.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .child(entry.kind),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(SharedString::from(entry.count.to_string())),
                    ),
            );
        }
        (Some(entries.len()), list.into_any_element())
    }

    /// Opens the Search pane filtered to the clicked property.
    fn search_property(&mut self, key: &str, cx: &mut Context<Self>) {
        let query = format!("[\"{key}\"]");
        self.left_visible = true;
        self.sidebar_tab = SidebarTab::Search;
        self.search_query.clone_from(&query);
        self.search_collapsed.clear();
        self.search_debounce_task = None;
        self.search_input
            .update(cx, |input, cx| input.set_content(query, cx));
        self.pending_focus = Some(FocusTarget::Search);
        cx.notify();
    }

    /// The Backlinks pane header's collapse, context, sort, and filter controls.
    fn backlink_pane_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let state = &self.backlink_state;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(self.pane_chip(
                "backlinks-collapse",
                "Collapse",
                state.collapse_all,
                cx.listener(|this, _event, _window, cx| this.toggle_backlink_collapse_all(cx)),
            ))
            .child(self.pane_chip(
                "backlinks-context",
                "Context",
                state.extra_context,
                cx.listener(|this, _event, _window, cx| this.toggle_backlink_context(cx)),
            ))
            .child(
                div()
                    .id("backlinks-sort")
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.outline)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(|this, _event, _window, cx| this.cycle_backlink_sort(cx)))
                    .child(SharedString::from(format!("Sort: {}", state.sort.label()))),
            )
            .child(self.pane_chip(
                "backlinks-filter",
                "Filter",
                state.show_search,
                cx.listener(|this, _event, window, cx| this.toggle_backlink_search(window, cx)),
            ))
            .into_any_element()
    }

    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "A chip's state is one display flag passed at the call site"
    )]
    fn pane_chip(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(id)
            .px(px(5.0))
            .py(px(2.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALLER))
            .cursor_pointer()
            .when(on, |el| el.bg(theme.surface_high).text_color(theme.primary))
            .when(!on, |el| el.text_color(theme.outline))
            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            .on_click(handler)
            .child(label)
            .into_any_element()
    }

    /// The Backlinks pane's in-pane search filter field.
    fn render_backlink_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let has_query = !self.backlink_state.search_query.is_empty();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.recessed_input_well(self.backlink_filter_input.clone())),
            )
            .when(has_query, |row| {
                row.child(
                    div()
                        .id("backlinks-filter-clear")
                        .size(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.clear_backlink_filter(window, cx);
                        }))
                        .child(icon(IconName::X, 12.0, theme.muted)),
                )
            })
            .into_any_element()
    }

    /// The Outline pane's in-pane search filter field.
    fn render_outline_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let has_query = !self.outline_filter.is_empty();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.recessed_input_well(self.outline_filter_input.clone())),
            )
            .when(has_query, |row| {
                row.child(
                    div()
                        .id("outline-filter-clear")
                        .size(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.clear_outline_filter(window, cx);
                        }))
                        .child(icon(IconName::X, 12.0, theme.muted)),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_footnotes(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let entries = self.sidebar_cache.footnotes.entries.as_slice();
        if entries.is_empty() {
            return (
                None,
                self.empty_note_pane(IconName::Superscript, "No footnotes in this note"),
            );
        }
        let mut list = div().flex().flex_col().gap(px(2.0));
        for entry in entries {
            let line = entry.line;
            let number = SharedString::from(format!("{}.", entry.number));
            let text = if entry.text.is_empty() {
                "(empty footnote)".to_owned()
            } else {
                entry.text.clone()
            };
            let source = SharedString::from(format!("line {}", entry.line));
            list = list.child(
                div()
                    .id(SharedString::from(format!("footnote-{}", entry.number)))
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.jump_to_heading(line, cx);
                    }))
                    .child(
                        div()
                            .w(px(24.0))
                            .flex_shrink_0()
                            .text_color(theme.primary)
                            .child(number),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().text_color(theme.foreground).child(text))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.outline)
                                    .child(source),
                            ),
                    ),
            );
        }
        (Some(entries.len()), list.into_any_element())
    }

    /// The compact toggle in the outline header that follows the caret's heading.
    pub(super) fn outline_auto_scroll_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let on = self.outline_auto_scroll;
        div()
            .id("outline-auto-scroll")
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALLER))
            .cursor_pointer()
            .when(on, |el| el.bg(theme.surface_high).text_color(theme.primary))
            .when(!on, |el| el.text_color(theme.outline))
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(|this, _event, _window, cx| {
                this.toggle_outline_auto_scroll(cx);
            }))
            .child("Auto-scroll")
            .into_any_element()
    }

    /// Toggles whether the outline scrolls the caret's heading into view.
    pub(super) fn toggle_outline_auto_scroll(&mut self, cx: &mut Context<Self>) {
        self.outline_auto_scroll = !self.outline_auto_scroll;
        cx.notify();
    }

    /// Collapses every outline heading by folding heading sections in the editor.
    pub(super) fn collapse_all_outline(&mut self, cx: &mut Context<Self>) {
        self.editor
            .update(cx, crate::text_area::TextArea::fold_headings);
        cx.notify();
    }

    /// Expands every outline heading by unfolding heading sections in the editor.
    pub(super) fn expand_all_outline(&mut self, cx: &mut Context<Self>) {
        self.editor
            .update(cx, crate::text_area::TextArea::unfold_headings);
        cx.notify();
    }

    pub(super) fn render_outline(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let entries = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.outline.as_slice());
        if entries.is_empty() {
            return (
                None,
                self.empty_note_pane(IconName::List, "No headings in this note"),
            );
        }
        let headings_foldable = self.editor.read(cx).fold_options().headings;
        let rows = visible_outline_rows(entries, |line_index| {
            if !headings_foldable {
                return OutlineFold::Disabled;
            }
            if self.editor.read(cx).is_folded_at(line_index) {
                OutlineFold::Folded
            } else {
                OutlineFold::Expanded
            }
        });
        let rows = filter_outline_rows(rows, &self.outline_filter);
        if rows.is_empty() {
            return (
                None,
                self.empty_note_pane(IconName::List, "No matching headings"),
            );
        }
        let visible_count = rows.len();
        if self.outline_auto_scroll
            && let Some(index) = self
                .active_heading
                .and_then(|line| rows.iter().position(|row| row.entry.line == line))
        {
            self.outline_scroll.scroll_to_item(index);
        }
        let mut list = div()
            .id("outline-list")
            .track_scroll(&self.outline_scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll();
        for row in &rows {
            let entry = row.entry;
            let line = entry.line;
            let active = self.active_heading == Some(line);
            let title: SharedString = entry.text.clone().into();
            let mut element = div()
                .id(SharedString::from(format!("outline-{line}")))
                .relative()
                .w_full()
                .min_h(px(ROW_HEIGHT))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.0))
                .pl(px(f32::from(row.depth).mul_add(TREE_INDENT, 8.0)))
                .pr(px(8.0))
                .py(px(4.0))
                .rounded(px(RADIUS_S))
                .text_size(px(FONT_UI_SMALL))
                .text_color(if active { theme.primary } else { theme.muted })
                .when(active, |row| row.bg(theme.surface_high))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.jump_to_heading(line, cx);
                }))
                .on_drag(
                    OutlineDrag {
                        line,
                        title: title.clone(),
                    },
                    move |drag, _, _, cx| {
                        cx.new(|_| OutlineGhost {
                            title: drag.title.clone(),
                            theme,
                        })
                    },
                )
                .on_drop(cx.listener(move |this, drag: &OutlineDrag, _window, cx| {
                    this.move_outline_section(drag.line, line, cx);
                }))
                .children(self.render_indent_guides(usize::from(row.depth)));
            if row.foldable {
                let chevron = if row.folded {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                };
                element = element.child(
                    div()
                        .id(SharedString::from(format!("outline-fold-{line}")))
                        .size(px(15.0))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.toggle_outline_fold(line, cx);
                        }))
                        .child(icon(chevron, 12.0, theme.muted)),
                );
            }
            element = element.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            );
            list = list.child(element);
        }
        (Some(visible_count), list.into_any_element())
    }

    /// Toggles the editor fold starting on a one-based outline line.
    fn toggle_outline_fold(&mut self, line: u32, cx: &mut Context<Self>) {
        let Ok(index) = usize::try_from(line.saturating_sub(1)) else {
            return;
        };
        self.editor
            .update(cx, |editor, cx| editor.toggle_fold_at(index, cx));
        cx.notify();
    }

    /// Moves the section dragged from one outline heading before another.
    fn move_outline_section(&mut self, from_line: u32, target_line: u32, cx: &mut Context<Self>) {
        if from_line == target_line {
            return;
        }
        let content = self.editor.read(cx).content().to_owned();
        let Some(moved) = painit_core::move_section(
            &content,
            from_line,
            target_line,
            painit_core::SectionPlacement::Before,
        ) else {
            return;
        };
        self.editor.update(cx, |editor, cx| {
            editor.set_content(moved.text, cx);
            editor.set_cursor_position(
                painit_core::CursorPosition {
                    line: moved.heading_line,
                    column: 1,
                },
                cx,
            );
        });
        self.status = "Moved section".to_owned();
        self.track_active_heading(cx);
        cx.notify();
    }

    /// Moves the editor caret to a one-based source line.
    pub(super) fn jump_to_heading(&mut self, line: u32, cx: &mut Context<Self>) {
        if let Some(tab) = self.session.workspace().focused_tab().map(Tab::id)
            && let Some(tab) = self.session.workspace_mut().tab_mut(tab)
            && tab.view() != ViewMode::Source
        {
            tab.set_view(ViewMode::Source);
        }
        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(painit_core::CursorPosition { line, column: 1 }, cx);
        });
        self.pending_focus = Some(FocusTarget::Editor);
        cx.notify();
    }

    /// A group header that folds the rows below it.
    pub(super) fn note_pane_group(
        &self,
        group: NotePaneGroup,
        label: &'static str,
        count: usize,
        rows: Vec<AnyElement>,
        row_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = self.collapsed_groups.contains(&group);
        let mut section = div()
            .flex()
            .flex_col()
            .pb(px(8.0))
            .child(self.note_pane_group_header(group, label, count, row_index, cx));
        if !collapsed {
            if rows.is_empty() {
                section = section.child(self.note_pane_group_none());
            }
            section = section.children(rows);
        }
        section.into_any_element()
    }

    /// Renders a group as flat direct children for a scrollable list: the
    /// header, its rows (or the "None" placeholder), and the group's bottom
    /// spacer. The child count matches `backlink_child_index`.
    pub(super) fn note_pane_group_rows(
        &self,
        group: NotePaneGroup,
        label: &'static str,
        count: usize,
        rows: Vec<AnyElement>,
        row_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let collapsed = self.collapsed_groups.contains(&group);
        let mut children = vec![self.note_pane_group_header(group, label, count, row_index, cx)];
        if !collapsed {
            if rows.is_empty() {
                children.push(self.note_pane_group_none());
            } else {
                children.extend(rows);
            }
        }
        children.push(div().h(px(8.0)).flex_shrink_0().into_any_element());
        children
    }

    /// The clickable header shared by both group renderings.
    fn note_pane_group_header(
        &self,
        group: NotePaneGroup,
        label: &'static str,
        count: usize,
        row_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let collapsed = self.collapsed_groups.contains(&group);
        let selected = row_index.is_some_and(|index| self.backlink_selection == Some(index));
        div()
            .id(label)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .min_h(px(ROW_HEIGHT))
            .px(px(4.0))
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .when(selected, |header| header.bg(theme.secondary_container))
            .when(!selected, |header| {
                header.hover(|style| style.bg(theme.hover))
            })
            .text_size(px(FONT_UI_SMALLER))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(if selected {
                theme.foreground
            } else {
                theme.muted
            })
            .on_click(cx.listener(move |this, _event, window, cx| {
                if let Some(index) = row_index {
                    this.backlink_selection = Some(index);
                    window.focus(&this.backlink_list_focus, cx);
                }
                this.toggle_note_pane_group(group, cx);
            }))
            .child(icon(
                if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                },
                12.0,
                theme.outline,
            ))
            .child(div().flex_1().child(label))
            .child(
                div()
                    .pr(px(4.0))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(theme.outline)
                    .child(SharedString::from(count.to_string())),
            )
            .into_any_element()
    }

    /// The placeholder of an expanded group with no rows.
    fn note_pane_group_none(&self) -> AnyElement {
        let theme = self.theme;
        div()
            .pl(px(20.0))
            .py(px(4.0))
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.outline)
            .child("None")
            .into_any_element()
    }

    pub(super) fn render_backlinks(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        if self.session.active_note().is_none() {
            return (
                None,
                self.empty_note_pane(IconName::Backlink, "No note is open"),
            );
        }
        let backlinks = &self.sidebar_cache.backlinks.backlinks;
        let mentions = &self.sidebar_cache.mentions.incoming;
        let rows = self.backlink_list_rows();
        let mut linked = Vec::new();
        let mut unlinked = Vec::new();
        let mut linked_index = None;
        let mut unlinked_index = None;
        let mut in_linked = true;
        for (index, row) in rows.iter().enumerate() {
            let element = match row {
                BacklinkListRow::Group(NotePaneGroup::Linked) => {
                    linked_index = Some(index);
                    continue;
                }
                BacklinkListRow::Group(_) => {
                    unlinked_index = Some(index);
                    in_linked = false;
                    continue;
                }
                BacklinkListRow::Note { id, title, note } => {
                    self.linked_note_row(id.clone(), title.clone(), note.clone(), Some(index), cx)
                }
                BacklinkListRow::Snippet {
                    id,
                    text,
                    ranges,
                    note,
                    line,
                    mention,
                } => self.snippet_row(
                    id.clone(),
                    text,
                    ranges,
                    note.clone(),
                    Some(SnippetNavigation { index, line: *line }),
                    mention.as_ref(),
                    cx,
                ),
            };
            if in_linked {
                linked.push(element);
            } else {
                unlinked.push(element);
            }
        }
        let mut children = self.note_pane_group_rows(
            NotePaneGroup::Linked,
            "Linked mentions",
            backlinks.len(),
            linked,
            linked_index,
            cx,
        );
        children.extend(self.note_pane_group_rows(
            NotePaneGroup::UnlinkedIncoming,
            "Unlinked mentions",
            mentions.count,
            unlinked,
            unlinked_index,
            cx,
        ));
        let content = div()
            .id("backlink-list")
            .track_focus(&self.backlink_list_focus)
            .key_context("BacklinkList")
            .track_scroll(&self.backlink_scroll)
            .on_action(cx.listener(Self::backlink_list_up))
            .on_action(cx.listener(Self::backlink_list_down))
            .on_action(cx.listener(Self::backlink_list_open))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .children(children);
        (Some(backlinks.len()), content.into_any_element())
    }

    /// The modification and creation times of `notes`, read from disk once per
    /// index state. The panes ask on every frame.
    fn backlink_times<'a>(
        &self,
        notes: impl Iterator<Item = &'a NoteId>,
    ) -> HashMap<NoteId, (u64, u64)> {
        let key = IndexCacheKey::from_vault_key(self.session.cache_key());
        let mut cache = self.backlink_times.borrow_mut();
        if cache.0 != Some(key) {
            *cache = (Some(key), HashMap::new());
        }
        let root = self.session.vault_root();
        notes
            .map(|note| {
                let times = *cache.1.entry(note.clone()).or_insert_with(|| {
                    root.zip(self.session.note_path(note))
                        .and_then(|(root, path)| self.backend.file_times(root, path.as_str()))
                        .unwrap_or((0, 0))
                });
                (note.clone(), times)
            })
            .collect()
    }

    /// Sorts backlink or mention groups in the given order.
    fn sort_backlink_groups(
        &self,
        groups: &mut [(NoteId, String, Vec<BacklinkListRow>)],
        order: FileSortOrder,
    ) {
        let stamps = match order {
            FileSortOrder::NameAsc | FileSortOrder::NameDesc => HashMap::new(),
            _ => self.backlink_times(groups.iter().map(|(note, _, _)| note)),
        };
        groups.sort_by(|(left_note, left_title, _), (right_note, right_title, _)| {
            let by_name = natural_cmp(left_title, right_title)
                .then_with(|| natural_cmp(left_note.as_str(), right_note.as_str()));
            let left_stamp = stamps.get(left_note).copied().unwrap_or((0, 0));
            let right_stamp = stamps.get(right_note).copied().unwrap_or((0, 0));
            match order {
                FileSortOrder::NameAsc => by_name,
                FileSortOrder::NameDesc => by_name.reverse(),
                FileSortOrder::ModifiedNewest => right_stamp.0.cmp(&left_stamp.0).then(by_name),
                FileSortOrder::ModifiedOldest => left_stamp.0.cmp(&right_stamp.0).then(by_name),
                FileSortOrder::CreatedNewest => right_stamp.1.cmp(&left_stamp.1).then(by_name),
                FileSortOrder::CreatedOldest => left_stamp.1.cmp(&right_stamp.1).then(by_name),
            }
        });
    }

    /// Builds the linked and unlinked groups from cached backlink data.
    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "One flag selects the wider context without a wrapper type"
    )]
    fn build_backlink_group_lists(
        &self,
        backlinks: &[Backlink],
        mentions: &MentionSection,
        extra: bool,
        query: &str,
        order: FileSortOrder,
    ) -> (
        Vec<(NoteId, String, Vec<BacklinkListRow>)>,
        Vec<(NoteId, String, Vec<BacklinkListRow>)>,
    ) {
        let mut linked_groups: Vec<(NoteId, String, Vec<BacklinkListRow>)> = Vec::new();
        let mut group_at: HashMap<NoteId, usize> = HashMap::new();
        let mut source_texts: HashMap<NoteId, Option<String>> = HashMap::new();
        let mut previous: Option<(&NoteId, u32)> = None;
        for backlink in backlinks {
            let place = (&backlink.source, backlink.line);
            // Several links on one line share one excerpt.
            if previous == Some(place) {
                continue;
            }
            let group_index = match group_at.get(&backlink.source).copied() {
                Some(index) => index,
                None => {
                    let title = self
                        .session
                        .note_title(&backlink.source)
                        .unwrap_or_else(|| backlink.source_path.as_str())
                        .to_owned();
                    let index = linked_groups.len();
                    linked_groups.push((backlink.source.clone(), title, Vec::new()));
                    group_at.insert(backlink.source.clone(), index);
                    index
                }
            };
            previous = Some(place);
            let text = if extra {
                source_texts
                    .entry(backlink.source.clone())
                    .or_insert_with(|| self.note_source_text(&backlink.source))
                    .as_deref()
                    .and_then(|text| line_context(text, backlink.line, true))
                    .unwrap_or_else(|| backlink.snippet.clone())
            } else {
                backlink.snippet.clone()
            };
            if let Some((_, _, snippets)) = linked_groups.get_mut(group_index) {
                snippets.push(BacklinkListRow::Snippet {
                    id: format!("backlink-{}:{}", backlink.source.as_str(), backlink.line),
                    text,
                    ranges: Vec::new(),
                    note: backlink.source.clone(),
                    line: Some(backlink.line),
                    mention: None,
                });
            }
        }
        let unlinked_groups: Vec<(NoteId, String, Vec<BacklinkListRow>)> = mentions
            .groups
            .iter()
            .map(|group| {
                let snippets = group
                    .matches
                    .iter()
                    .map(|mention| {
                        let mentioned = mention
                            .ranges
                            .first()
                            .and_then(|range| mention.text.get(range.clone()))
                            .unwrap_or_default()
                            .to_owned();
                        let mention_link = mention
                            .target
                            .clone()
                            .filter(|_| !mentioned.is_empty())
                            .map(|target| MentionLink {
                                target,
                                source_range: mention.source_range.clone(),
                                mentioned,
                            });
                        BacklinkListRow::Snippet {
                            id: format!("mention-{}:{}", group.note.as_str(), mention.offset),
                            text: mention.text.clone(),
                            ranges: mention.ranges.clone(),
                            note: group.note.clone(),
                            line: None,
                            mention: mention_link,
                        }
                    })
                    .collect();
                (group.note.clone(), group.label.clone(), snippets)
            })
            .collect();
        let filter = |groups: Vec<(NoteId, String, Vec<BacklinkListRow>)>| {
            let query = query.trim().to_lowercase();
            if query.is_empty() {
                return groups;
            }
            groups
                .into_iter()
                .filter(|(note, title, snippets)| {
                    title.to_lowercase().contains(&query)
                        || self
                            .session
                            .note_path(note)
                            .is_some_and(|path| path.as_str().to_lowercase().contains(&query))
                        || snippets.iter().any(|row| match row {
                            BacklinkListRow::Snippet { text, .. } => {
                                text.to_lowercase().contains(&query)
                            }
                            _ => false,
                        })
                })
                .collect()
        };
        let mut linked_groups = filter(linked_groups);
        let mut unlinked_groups = filter(unlinked_groups);
        self.sort_backlink_groups(&mut linked_groups, order);
        self.sort_backlink_groups(&mut unlinked_groups, order);
        (linked_groups, unlinked_groups)
    }

    /// Flattens the visible backlinks pane rows in render order.
    fn backlink_list_rows(&self) -> Vec<BacklinkListRow> {
        let (linked_groups, unlinked_groups) = self.build_backlink_group_lists(
            &self.sidebar_cache.backlinks.backlinks,
            &self.sidebar_cache.mentions.incoming,
            self.backlink_state.extra_context,
            &self.backlink_query(),
            self.backlink_state.sort,
        );
        let mut rows = vec![BacklinkListRow::Group(NotePaneGroup::Linked)];
        if !self.collapsed_groups.contains(&NotePaneGroup::Linked) {
            for (note, title, snippets) in linked_groups {
                rows.push(BacklinkListRow::Note {
                    id: format!("backlink-{}", note.as_str()),
                    title,
                    note,
                });
                rows.extend(snippets);
            }
        }
        rows.push(BacklinkListRow::Group(NotePaneGroup::UnlinkedIncoming));
        if !self
            .collapsed_groups
            .contains(&NotePaneGroup::UnlinkedIncoming)
        {
            for (note, title, snippets) in unlinked_groups {
                rows.push(BacklinkListRow::Note {
                    id: format!("mentions-{}", note.as_str()),
                    title,
                    note,
                });
                rows.extend(snippets);
            }
        }
        rows
    }

    /// Returns a note's source text for building wider backlink context.
    fn note_source_text(&self, note: &NoteId) -> Option<String> {
        if let Some(content) = self.session.note_content(note) {
            return Some(content.to_owned());
        }
        if let Some(content) = self.session.index().and_then(|index| index.content(note)) {
            return Some(content.to_owned());
        }
        let root = self.session.vault_root()?;
        let path = self.session.note_path(note)?;
        self.backend
            .read_note(root, path)
            .ok()
            .map(painit_core::NoteContent::into_string)
    }

    /// Turns an unlinked mention of `target` in `source` into a link.
    pub(super) fn link_mention(
        &mut self,
        source: NoteId,
        target: NoteId,
        range: Range<usize>,
        mentioned: String,
        cx: &mut Context<Self>,
    ) {
        let format = LinkFormat::from_config(
            self.session
                .vault_settings()
                .and_then(|settings| settings.app.new_link_format.as_deref()),
        );
        let markdown = self
            .session
            .vault_settings()
            .and_then(|settings| settings.app.use_markdown_links)
            .unwrap_or(false);
        let link = self.session.index().and_then(|index| {
            link_for_mention(index, &target, &source, &mentioned, format, markdown)
        });
        let Some(link) = link else {
            self.status = "Could not build a link for that mention".to_owned();
            cx.notify();
            return;
        };
        // The mention was found in the file's bytes; the edit happens in the
        // editor's form of the text.
        let range = self
            .session
            .index()
            .and_then(|index| index.content(&source))
            .map_or_else(
                || range.clone(),
                |raw| {
                    painit_core::text::FileText::offset_in_text(raw, range.start)
                        ..painit_core::text::FileText::offset_in_text(raw, range.end)
                },
            );
        let active_loaded = self.session.active_note() == Some(&source)
            && self.loaded_note.as_ref() == Some(&source);
        if active_loaded {
            let content = self.editor.read(cx).content().to_owned();
            if content.get(range.clone()) != Some(mentioned.as_str()) {
                self.status = format!("{} changed; not linked", source.as_str());
                cx.notify();
                return;
            }
            self.editor.update(cx, |editor, cx| {
                editor.replace_text_at(range, &link, cx);
            });
        } else {
            match self
                .session
                .replace_note_span(&source, range, &mentioned, &link)
            {
                Ok(()) => {}
                Err(error) => {
                    self.status = error.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        self.sidebar_cache.backlinks.key = None;
        self.sidebar_cache.mentions.key = None;
        self.sidebar_cache.doc_backlinks.clear();
        self.sync_popouts_from_session(cx);
        self.status = "Linked mention".to_owned();
        cx.notify();
    }

    /// The direct child index inside the backlinks scroll container for a
    /// flattened row, accounting for placeholders and group spacers.
    fn backlink_child_index(
        rows: &[BacklinkListRow],
        collapsed_groups: &BTreeSet<NotePaneGroup>,
        row_index: usize,
    ) -> Option<usize> {
        let mut child = 0usize;
        let mut index = 0usize;
        while let Some(row) = rows.get(index) {
            let BacklinkListRow::Group(group) = row else {
                if index == row_index {
                    return Some(child);
                }
                child += 1;
                index += 1;
                continue;
            };
            if index == row_index {
                return Some(child);
            }
            child += 1;
            index += 1;
            let rows_start = index;
            while let Some(next) = rows.get(index)
                && !matches!(next, BacklinkListRow::Group(_))
            {
                if index == row_index {
                    return Some(child);
                }
                child += 1;
                index += 1;
            }
            if rows_start == index && !collapsed_groups.contains(group) {
                // The "None" placeholder takes a child slot.
                child += 1;
            }
            // The group's bottom spacer takes a child slot.
            child += 1;
        }
        None
    }

    /// Toggles whether a backlinks group shows its rows.
    fn toggle_note_pane_group(&mut self, group: NotePaneGroup, cx: &mut Context<Self>) {
        let collapsed = if self.collapsed_groups.remove(&group) {
            false
        } else {
            self.collapsed_groups.insert(group);
            true
        };
        match group {
            NotePaneGroup::Linked => {
                self.backlink_state.linked_collapsed = collapsed;
                self.schedule_workspace_state_save(cx);
            }
            NotePaneGroup::UnlinkedIncoming => {
                self.backlink_state.unlinked_collapsed = collapsed;
                self.schedule_workspace_state_save(cx);
            }
            NotePaneGroup::Links | NotePaneGroup::UnlinkedOutgoing => {}
        }
        cx.notify();
    }

    /// Opens a backlink target and, when known, moves the caret to its line.
    fn open_backlink_note(&mut self, note: NoteId, line: Option<u32>, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let target = note.clone();
        self.open_note(note, cx);
        if let Some(line) = line
            && self.session.active_note() == Some(&target)
        {
            self.jump_to_heading(line, cx);
        }
    }

    fn move_backlink_selection(&mut self, step: FileTreeStep, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let rows = self.backlink_list_rows();
        let len = rows.len();
        self.backlink_selection = step_list_selection(self.backlink_selection, len, step);
        if let Some(row_index) = self.backlink_selection
            && let Some(child_index) =
                Self::backlink_child_index(&rows, &self.collapsed_groups, row_index)
        {
            self.backlink_scroll.scroll_to_item(child_index);
        }
        cx.notify();
    }

    fn backlink_list_up(
        &mut self,
        _: &SidebarListUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_backlink_selection(FileTreeStep::Previous, cx);
    }

    fn backlink_list_down(
        &mut self,
        _: &SidebarListDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_backlink_selection(FileTreeStep::Next, cx);
    }

    fn backlink_list_open(
        &mut self,
        _: &SidebarListOpen,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        let rows = self.backlink_list_rows();
        let selection = self.backlink_selection.filter(|index| *index < rows.len());
        if self.backlink_selection != selection {
            self.backlink_selection = selection;
            cx.notify();
        }
        let Some(row) = selection.and_then(|index| rows.get(index)) else {
            return;
        };
        match row {
            BacklinkListRow::Group(group) => {
                self.toggle_note_pane_group(*group, cx);
            }
            BacklinkListRow::Note { note, .. } => {
                self.open_backlink_note(note.clone(), None, cx);
            }
            BacklinkListRow::Snippet { note, line, .. } => {
                self.open_backlink_note(note.clone(), *line, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn render_outgoing(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let Some(note) = self.session.active_note() else {
            return (
                None,
                self.empty_note_pane(IconName::Outgoing, "No note is open"),
            );
        };
        let links = self
            .session
            .index()
            .and_then(|index| index.outgoing_links(note).ok())
            .unwrap_or_default();
        let mut linked = Vec::new();
        for (link, target) in &links {
            let written = link_written(link);
            let title = target.and_then(|note| self.session.note_title(note));
            let resolved = title.is_some();
            let label = title.map_or_else(|| link.target.clone(), ToOwned::to_owned);
            let (icon_name, color) = if resolved {
                (IconName::FileText, theme.muted)
            } else {
                (IconName::FilePlus, theme.outline)
            };
            linked.push(
                self.note_pane_row(format!("outgoing-{}:{}", link.line, link.column), None)
                    .text_color(color)
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.open_link(written.clone(), cx);
                    }))
                    .child(icon(icon_name, 14.0, theme.outline))
                    .child(ellipsis_label(label))
                    .into_any_element(),
            );
        }
        let mentions = &self.sidebar_cache.mentions.outgoing;
        let mut unlinked = Vec::new();
        for mention in mentions {
            let Some(target) = &mention.target else {
                continue;
            };
            let title = self
                .session
                .note_title(target)
                .unwrap_or_else(|| target.as_str())
                .to_owned();
            let id = format!("unlinked-{}", mention.offset);
            unlinked.push(self.linked_note_row(id, title, target.clone(), None, cx));
            unlinked.push(self.mention_row(target, mention, cx));
        }
        let content = div()
            .flex()
            .flex_col()
            .child(self.note_pane_group(
                NotePaneGroup::Links,
                "Links",
                links.len(),
                linked,
                None,
                cx,
            ))
            .child(self.note_pane_group(
                NotePaneGroup::UnlinkedOutgoing,
                "Unlinked mentions",
                unlinked.len() / 2,
                unlinked,
                None,
                cx,
            ));
        (Some(links.len()), content.into_any_element())
    }

    /// The shared look of a clickable right sidebar row.
    pub(super) fn note_pane_row(
        &self,
        id: String,
        row_index: Option<usize>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let selected = row_index.is_some_and(|index| self.backlink_selection == Some(index));
        div()
            .id(SharedString::from(id))
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .pl(px(20.0))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .text_color(if selected {
                theme.foreground
            } else {
                theme.muted
            })
            .when(selected, |row| row.bg(theme.secondary_container))
            .cursor_pointer()
            .when(!selected, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
    }

    /// The title row of a note other rows belong to.
    pub(super) fn linked_note_row(
        &self,
        id: String,
        title: String,
        note: NoteId,
        row_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.note_pane_row(id, row_index)
            .on_click(cx.listener(move |this, _event, window, cx| {
                if let Some(index) = row_index {
                    this.backlink_selection = Some(index);
                    window.focus(&this.backlink_list_focus, cx);
                }
                this.open_note(note.clone(), cx);
            }))
            .child(icon(IconName::FileText, 14.0, self.theme.outline))
            .child(ellipsis_label(title))
            .into_any_element()
    }

    /// The text around a mention, set below its note.
    #[allow(
        clippy::too_many_arguments,
        reason = "A row needs its text, ranges, navigation, and optional mention action"
    )]
    pub(super) fn snippet_row(
        &self,
        id: String,
        text: &str,
        ranges: &[Range<usize>],
        note: NoteId,
        navigation: Option<SnippetNavigation>,
        mention_link: Option<&MentionLink>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let selected = navigation.is_some_and(|nav| self.backlink_selection == Some(nav.index));
        let element_id = SharedString::from(id.clone());
        let link_id = SharedString::from(format!("mention-link-{id}"));
        let link_button = mention_link.map(|link| {
            let source = note.clone();
            let target = link.target.clone();
            let range = link.source_range.clone();
            let mentioned = link.mentioned.clone();
            div()
                .id(link_id)
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(RADIUS_S))
                .bg(theme.surface_high)
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.primary)
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.link_mention(
                        source.clone(),
                        target.clone(),
                        range.clone(),
                        mentioned.clone(),
                        cx,
                    );
                }))
                .child("Link")
                .into_any_element()
        });
        div()
            .id(element_id)
            .ml(px(40.0))
            .mr(px(8.0))
            .mb(px(4.0))
            .px(px(8.0))
            .py(px(5.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .rounded(px(RADIUS_S))
            .bg(if selected {
                theme.secondary_container
            } else {
                theme.background
            })
            .text_size(px(FONT_UI_SMALLER))
            .text_color(if selected {
                theme.foreground
            } else {
                theme.muted
            })
            .cursor_pointer()
            .when(!selected, |row| row.hover(|style| style.bg(theme.hover)))
            .on_click(cx.listener(move |this, _event, window, cx| {
                if let Some(navigation) = navigation {
                    this.backlink_selection = Some(navigation.index);
                    window.focus(&this.backlink_list_focus, cx);
                    this.open_backlink_note(note.clone(), navigation.line, cx);
                } else {
                    this.open_note(note.clone(), cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(6.0))
                    .child(div().flex_1().min_w(px(0.0)).child(highlighted_text(
                        text,
                        ranges,
                        theme.primary,
                    )))
                    .children(link_button),
            )
            .into_any_element()
    }

    /// One unlinked mention row.
    pub(super) fn mention_row(
        &self,
        source: &NoteId,
        mention: &MentionMatch,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let link = mention.target.clone().and_then(|target| {
            let mentioned = mention
                .ranges
                .first()
                .and_then(|range| mention.text.get(range.clone()))?
                .to_owned();
            Some(MentionLink {
                target,
                source_range: mention.source_range.clone(),
                mentioned,
            })
        });
        self.snippet_row(
            format!("mention-{}:{}", source.as_str(), mention.offset),
            &mention.text,
            &mention.ranges,
            source.clone(),
            None,
            link.as_ref(),
            cx,
        )
    }

    /// Returns a note's in-document backlinks state, or its defaults.
    fn doc_backlink_state(&self, note: &NoteId) -> DocBacklinkState {
        self.doc_backlink_states
            .get(note)
            .cloned()
            .unwrap_or_default()
    }

    /// Whether `note`'s in-document backlinks block is shown.
    pub(super) fn doc_backlinks_shown(&self, note: &NoteId) -> bool {
        if !self.session.core_plugin_enabled("backlink") {
            return false;
        }
        let setting = self
            .session
            .vault_settings()
            .is_some_and(|settings| settings.backlink().backlinks_in_document());
        self.doc_backlink_state(note).shown.unwrap_or(setting)
    }

    /// `backlink:toggle-backlinks-in-document`: flips the active note's block.
    pub(super) fn toggle_backlinks_in_document(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let shown = self.doc_backlinks_shown(&note);
        let state = self.doc_backlink_states.entry(note.clone()).or_default();
        state.shown = Some(!shown);
        self.sidebar_cache.doc_backlinks.remove(&note);
        self.schedule_workspace_state_save(cx);
        self.status = if shown {
            "Backlinks hidden in document".to_owned()
        } else {
            "Backlinks shown in document".to_owned()
        };
        cx.notify();
    }

    /// Updates one document backlinks block's state and persists it.
    fn update_doc_backlink_state(
        &mut self,
        note: &NoteId,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut DocBacklinkState),
    ) {
        let state = self.doc_backlink_states.entry(note.clone()).or_default();
        update(state);
        self.sidebar_cache.doc_backlinks.remove(note);
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// The in-document backlinks block drawn at the foot of `note`.
    ///
    /// Returns an empty element when the block is off or the Backlinks core
    /// plugin is disabled, so the editor and reading view can always append
    /// it unconditionally.
    pub(super) fn render_document_backlinks(
        &self,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.doc_backlinks_shown(note) {
            return div().into_any_element();
        }
        let theme = self.theme;
        let state = self.doc_backlink_state(note);
        let Some(cache) = self.sidebar_cache.doc_backlinks.get(note) else {
            return div().into_any_element();
        };
        let (linked_groups, unlinked_groups) = self.build_backlink_group_lists(
            &cache.backlinks,
            &cache.mentions,
            state.extra_context,
            "",
            state.sort,
        );
        let linked_count: usize = linked_groups.iter().map(|(_, _, rows)| rows.len()).sum();
        let unlinked_count: usize = unlinked_groups.iter().map(|(_, _, rows)| rows.len()).sum();
        let field_id = format!("doc-backlinks-{}", note.as_str());
        let mut block = div()
            .id(SharedString::from(field_id))
            .w_full()
            .mt(px(24.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(theme.divider)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .text_size(px(FONT_UI_SMALL))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.muted)
                            .child("Backlinks"),
                    )
                    .child(self.pane_chip(
                        "doc-backlinks-context",
                        "More context",
                        state.extra_context,
                        {
                            let note = note.clone();
                            cx.listener(move |this, _event, _window, cx| {
                                this.update_doc_backlink_state(&note, cx, |state| {
                                    state.extra_context = !state.extra_context;
                                });
                            })
                        },
                    ))
                    .child({
                        let note = note.clone();
                        div()
                            .id("doc-backlinks-sort")
                            .px(px(5.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                this.update_doc_backlink_state(&note, cx, |state| {
                                    state.sort = state.sort.next();
                                });
                            }))
                            .child(SharedString::from(format!("Sort: {}", state.sort.label())))
                    }),
            );
        if linked_groups.is_empty() && unlinked_groups.is_empty() {
            return block
                .child(
                    div()
                        .py(px(6.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.outline)
                        .child("No backlinks found."),
                )
                .into_any_element();
        }
        // Linked mentions section.
        block = block.child(self.document_section_header(
            note,
            NotePaneGroup::Linked,
            "Linked mentions",
            linked_count,
            state.linked_collapsed,
            cx,
        ));
        if !state.linked_collapsed {
            if linked_groups.is_empty() {
                block = block.child(self.document_section_none());
            }
            for (group_note, title, snippets) in linked_groups {
                block = block.child(self.document_note_row(
                    note,
                    &group_note,
                    title,
                    format!("doc-linked-{}-{}", note.as_str(), group_note.as_str()),
                    cx,
                ));
                for snippet in snippets {
                    if let BacklinkListRow::Snippet {
                        id,
                        text,
                        ranges,
                        note: source,
                        line,
                        ..
                    } = snippet
                    {
                        block = block.child(self.document_snippet_row(
                            note,
                            format!("doc-{id}"),
                            &text,
                            &ranges,
                            source,
                            line,
                            None,
                            cx,
                        ));
                    }
                }
            }
        }
        // Unlinked mentions section.
        block = block.child(self.document_section_header(
            note,
            NotePaneGroup::UnlinkedIncoming,
            "Unlinked mentions",
            unlinked_count,
            state.unlinked_collapsed,
            cx,
        ));
        if !state.unlinked_collapsed {
            if unlinked_groups.is_empty() {
                block = block.child(self.document_section_none());
            }
            for (group_note, title, snippets) in unlinked_groups {
                block = block.child(self.document_note_row(
                    note,
                    &group_note,
                    title,
                    format!("doc-unlinked-{}-{}", note.as_str(), group_note.as_str()),
                    cx,
                ));
                for snippet in snippets {
                    if let BacklinkListRow::Snippet {
                        id,
                        text,
                        ranges,
                        note: source,
                        line,
                        mention,
                    } = snippet
                    {
                        block = block.child(self.document_snippet_row(
                            note,
                            format!("doc-{id}"),
                            &text,
                            &ranges,
                            source,
                            line,
                            mention.as_ref(),
                            cx,
                        ));
                    }
                }
            }
        }
        block.into_any_element()
    }

    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "A section header's folded state is one display flag"
    )]
    fn document_section_header(
        &self,
        note: &NoteId,
        group: NotePaneGroup,
        label: &'static str,
        count: usize,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let note = note.clone();
        div()
            .id(SharedString::from(format!(
                "doc-backlinks-section-{}-{label}",
                note.as_str()
            )))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .py(px(4.0))
            .cursor_pointer()
            .text_size(px(FONT_UI_SMALLER))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme.muted)
            .hover(|style| style.text_color(theme.foreground))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.update_doc_backlink_state(&note, cx, |state| match group {
                    NotePaneGroup::Linked => state.linked_collapsed = !state.linked_collapsed,
                    NotePaneGroup::UnlinkedIncoming => {
                        state.unlinked_collapsed = !state.unlinked_collapsed;
                    }
                    NotePaneGroup::Links | NotePaneGroup::UnlinkedOutgoing => {}
                });
            }))
            .child(icon(
                if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                },
                12.0,
                theme.outline,
            ))
            .child(div().flex_1().child(label))
            .child(
                div()
                    .text_color(theme.outline)
                    .font_weight(gpui::FontWeight::NORMAL)
                    .child(SharedString::from(count.to_string())),
            )
            .into_any_element()
    }

    fn document_section_none(&self) -> AnyElement {
        div()
            .pl(px(18.0))
            .py(px(2.0))
            .text_size(px(FONT_UI_SMALLER))
            .text_color(self.theme.outline)
            .child("None")
            .into_any_element()
    }

    fn document_note_row(
        &self,
        _owner: &NoteId,
        note: &NoteId,
        title: String,
        id: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let target = note.clone();
        div()
            .id(SharedString::from(id))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .py(px(2.0))
            .px(px(4.0))
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .text_color(theme.muted)
            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_note(target.clone(), cx);
            }))
            .child(icon(IconName::FileText, 13.0, theme.outline))
            .child(ellipsis_label(title))
            .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "A document row needs its text, ranges, note target, and optional mention action"
    )]
    fn document_snippet_row(
        &self,
        _owner: &NoteId,
        id: String,
        text: &str,
        ranges: &[Range<usize>],
        note: NoteId,
        line: Option<u32>,
        mention_link: Option<&MentionLink>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let element_id = SharedString::from(id.clone());
        let link_id = SharedString::from(format!("{id}-link"));
        let link_button = mention_link.map(|link| {
            let source = note.clone();
            let target = link.target.clone();
            let range = link.source_range.clone();
            let mentioned = link.mentioned.clone();
            div()
                .id(link_id)
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(RADIUS_S))
                .bg(theme.surface_high)
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.primary)
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.link_mention(
                        source.clone(),
                        target.clone(),
                        range.clone(),
                        mentioned.clone(),
                        cx,
                    );
                }))
                .child("Link")
                .into_any_element()
        });
        div()
            .id(element_id)
            .ml(px(24.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .bg(theme.background)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_backlink_note(note.clone(), line, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(6.0))
                    .child(div().flex_1().min_w(px(0.0)).child(highlighted_text(
                        text,
                        ranges,
                        theme.primary,
                    )))
                    .children(link_button),
            )
            .into_any_element()
    }

    pub(super) fn render_plugin_panel(
        &self,
        panel: &PanelState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let weak = cx.weak_entity();
        let plugin = panel.plugin.clone();
        let on_event: Rc<dyn Fn(UiEvent, &mut App)> = Rc::new(move |event, app| {
            let plugin = plugin.clone();
            let _ = weak.update(app, move |this: &mut Self, cx| {
                this.handle_plugin_event(plugin.clone(), event.clone(), cx);
            });
        });
        let inputs = self.plugin_inputs.clone();
        let prefix = format!("{}:", panel.plugin.as_str());
        let render_input: Rc<dyn Fn(&str, &str, Option<&str>) -> AnyElement> =
            Rc::new(move |id, value, _placeholder| {
                let key = format!("{prefix}{id}");
                let inner = inputs.get(&key).map_or_else(
                    || {
                        div()
                            .child(SharedString::from(value.to_owned()))
                            .into_any_element()
                    },
                    |entity| entity.clone().into_any_element(),
                );
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .child(inner)
                    .into_any_element()
            });
        let callbacks = DeclarativeCallbacks {
            on_event,
            render_input,
        };
        div()
            .id(SharedString::from(format!(
                "plugin-panel-{}",
                panel.plugin.as_str()
            )))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.muted)
                    .child(panel.panel.title.clone()),
            )
            .child(render_node(&panel.panel.root, &theme, &callbacks))
            .into_any_element()
    }
}
