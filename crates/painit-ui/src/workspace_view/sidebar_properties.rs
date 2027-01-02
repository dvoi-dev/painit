//! The Properties and All properties panes, and editing a property value.

use super::*;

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

/// Parses `text` as a number only when it is finite and renders back to the
/// same text, so `007`, `nan`, `inf` and long IDs stay text.
fn parse_property_number(text: &str) -> Option<f64> {
    use painit_core::composer::properties::Value;
    let number = text
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())?;
    (Value::Number(number).display() == text).then_some(number)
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
                parse_property_number(text)
                    .map_or_else(|| Value::Text(text.to_owned()), Value::Number)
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
    } else if let Some(number) = parse_property_number(text) {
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

impl WorkspaceView {
    /// Rebuilds the All properties rows when the index changed, off the UI
    /// thread when a context is available.
    pub(super) fn refresh_all_properties(&mut self, cx: Option<&mut Context<Self>>) {
        let key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.sidebar_cache.all_properties_key == Some(key) {
            return;
        }
        if self.sidebar_cache.all_properties_pending == Some(key) {
            return;
        }
        let Some(cx) = cx else {
            self.sidebar_cache.all_properties = self.session.all_properties();
            self.sidebar_cache.all_properties_key = Some(key);
            return;
        };
        let Some(snapshot) = self.sidebar_job_snapshot(key) else {
            return;
        };
        let types = self
            .session
            .vault_settings()
            .and_then(|settings| settings.types.clone());
        self.sidebar_cache.all_properties_pending = Some(key);
        let task = cx.background_spawn(async move {
            let index = super::sidebar_cache::hydrated_snapshot_index(&snapshot);
            let entries = crate::panes::all_properties_with_types(index.as_ref(), types.as_ref());
            (key, entries)
        });
        cx.spawn(async move |this, cx| {
            let (key, entries) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.sidebar_cache.all_properties_pending != Some(key) {
                    return;
                }
                this.sidebar_cache.all_properties_pending = None;
                this.sidebar_cache.all_properties = entries;
                this.sidebar_cache.all_properties_key = Some(key);
                cx.notify();
            });
        })
        .detach();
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

    /// Whether the active note already has a property named `key`.
    fn property_exists(&self, key: &str, cx: &Context<Self>) -> bool {
        self.session
            .active_note()
            .and_then(|note| self.property_source(note, cx))
            .and_then(|text| painit_core::composer::properties::note_properties(&text))
            .is_some_and(|properties| properties.get(key).is_some())
    }

    /// Ends the field edit without writing: `key` is already taken.
    fn refuse_property(&mut self, key: &str, cx: &mut Context<Self>) {
        self.property_edit = None;
        self.pending_focus = Some(self.note_focus_target());
        self.status = format!("Property already exists: {key}");
        cx.notify();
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
                if self.property_exists(new_key, cx) {
                    self.refuse_property(new_key, cx);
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
                if self.property_exists(key, cx) {
                    self.refuse_property(key, cx);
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
}
