use super::helpers::{OutlineFold, visible_outline_rows};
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
    },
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
            NotePane::Properties => self.render_properties(),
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
            }));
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
            .child(icon(icon_name, 22.0, theme.border))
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

    pub(super) fn render_properties(&self) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let rows = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.rows.as_slice());
        if rows.is_empty() {
            let empty = self.empty_note_pane(IconName::Properties, "No properties in this note");
            return (None, empty);
        }
        let mut list = div().flex().flex_col();
        for row in rows {
            let separator = if row.kind == "tags" { " " } else { ", " };
            let value = if matches!(row.kind, "tags" | "list") {
                div().flex().flex_row().flex_wrap().gap(px(4.0)).children(
                    row.value.split(separator).map(|item| {
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(theme.surface_high)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.primary)
                            .child(item.trim_start_matches('#').to_owned())
                    }),
                )
            } else {
                div().text_color(theme.foreground).child(row.value.clone())
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("property-{}", row.key)))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.0))
                    .min_h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .hover(|style| style.bg(theme.hover))
                    .child(div().flex_shrink_0().pt(px(3.0)).child(icon(
                        property_icon(row),
                        14.0,
                        theme.outline,
                    )))
                    .child(
                        div()
                            .w(px(84.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(theme.muted)
                            .child(row.key.clone()),
                    )
                    .child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(value)),
            );
        }
        (Some(rows.len()), list.into_any_element())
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
                if !this.collapsed_groups.remove(&group) {
                    this.collapsed_groups.insert(group);
                }
                cx.notify();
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
                } => self.snippet_row(
                    id.clone(),
                    text,
                    ranges,
                    note.clone(),
                    Some(SnippetNavigation { index, line: *line }),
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

    /// Flattens the visible backlinks pane rows in render order.
    fn backlink_list_rows(&self) -> Vec<BacklinkListRow> {
        let backlinks = &self.sidebar_cache.backlinks.backlinks;
        let mentions = &self.sidebar_cache.mentions.incoming;
        let mut rows = vec![BacklinkListRow::Group(NotePaneGroup::Linked)];
        if !self.collapsed_groups.contains(&NotePaneGroup::Linked) {
            let mut previous: Option<(&NoteId, u32)> = None;
            for backlink in backlinks {
                let place = (&backlink.source, backlink.line);
                // Several links on one line share one excerpt.
                if previous == Some(place) {
                    continue;
                }
                if previous.map(|(source, _)| source) != Some(&backlink.source) {
                    let title = self
                        .session
                        .note_title(&backlink.source)
                        .unwrap_or_else(|| backlink.source_path.as_str())
                        .to_owned();
                    rows.push(BacklinkListRow::Note {
                        id: format!("backlink-{}", backlink.source.as_str()),
                        title,
                        note: backlink.source.clone(),
                    });
                }
                previous = Some(place);
                rows.push(BacklinkListRow::Snippet {
                    id: format!("backlink-{}:{}", backlink.source.as_str(), backlink.line),
                    text: backlink.snippet.clone(),
                    ranges: Vec::new(),
                    note: backlink.source.clone(),
                    line: Some(backlink.line),
                });
            }
        }
        rows.push(BacklinkListRow::Group(NotePaneGroup::UnlinkedIncoming));
        if !self
            .collapsed_groups
            .contains(&NotePaneGroup::UnlinkedIncoming)
        {
            for group in &mentions.groups {
                rows.push(BacklinkListRow::Note {
                    id: format!("mentions-{}", group.note.as_str()),
                    title: group.label.clone(),
                    note: group.note.clone(),
                });
                for mention in &group.matches {
                    rows.push(BacklinkListRow::Snippet {
                        id: format!("mention-{}:{}", group.note.as_str(), mention.offset),
                        text: mention.text.clone(),
                        ranges: mention.ranges.clone(),
                        note: group.note.clone(),
                        line: None,
                    });
                }
            }
        }
        rows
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
        if !self.collapsed_groups.remove(&group) {
            self.collapsed_groups.insert(group);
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
    pub(super) fn snippet_row(
        &self,
        id: String,
        text: &str,
        ranges: &[Range<usize>],
        note: NoteId,
        navigation: Option<SnippetNavigation>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let selected = navigation.is_some_and(|nav| self.backlink_selection == Some(nav.index));
        div()
            .id(SharedString::from(id))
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
            .child(highlighted_text(text, ranges, theme.primary))
            .into_any_element()
    }

    /// One unlinked mention row.
    pub(super) fn mention_row(
        &self,
        source: &NoteId,
        mention: &MentionMatch,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.snippet_row(
            format!("mention-{}:{}", source.as_str(), mention.offset),
            &mention.text,
            &mention.ranges,
            source.clone(),
            None,
            cx,
        )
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
