use super::backlinks_model::MentionLink;
use super::*;

/// Keyboard navigation target for a snippet row.
#[derive(Clone, Copy)]
pub(super) struct SnippetNavigation {
    pub(super) index: usize,
    pub(super) line: Option<u32>,
}

impl WorkspaceView {
    /// Opens the right sidebar on `pane`.
    pub(super) fn show_note_pane(&mut self, pane: NotePane, cx: &mut Context<Self>) {
        self.right_visible = true;
        self.note_pane = pane;
        if pane == NotePane::AllProperties {
            self.refresh_all_properties(Some(cx));
        }
        cx.notify();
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
        let tags = painit_core::settings::PaneState {
            search_query: Some(self.tag_search.clone()),
            sort_order: Some(self.tag_sort.as_str().to_owned()),
            use_hierarchy: Some(self.tag_show_nested),
            ..Default::default()
        };
        workspace.set_pane("tags", tags);
        let local_graph = painit_core::settings::PaneState {
            shown: Some(self.note_pane == NotePane::LocalGraph),
            ..Default::default()
        };
        workspace.set_pane("localgraph", local_graph);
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

    pub(super) fn render_right_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_right_drag = self
            .sidebar_resize
            .is_some_and(|drag| drag.edge == SidebarEdge::Right);
        let has_plugins = !self.plugin_panels.is_empty() || !self.plugin_diagnostics.is_empty();
        let graph_enabled = self.session.core_plugin_enabled("graph");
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
            NotePane::LocalGraph => (None, self.render_local_graph(cx)),
            NotePane::Plugins => self.render_plugins(cx),
        };
        let content = if pane == NotePane::LocalGraph {
            div()
                .id("right-sidebar")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .child(body)
        } else {
            div()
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
                }))
        };
        let mut tabs = div()
            .id("right-sidebar-tabs")
            .role(Role::TabList)
            .aria_label("Right sidebar tabs")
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
            (
                "note-pane-local-graph",
                IconName::Graph,
                NotePane::LocalGraph,
            ),
            ("note-pane-plugins", IconName::Puzzle, NotePane::Plugins),
        ] {
            if target == NotePane::Plugins && !has_plugins {
                continue;
            }
            if target == NotePane::LocalGraph && !graph_enabled {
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
            .id("right-sidebar-shell")
            .role(Role::Region)
            .aria_label("Right sidebar")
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

    /// The right sidebar's local graph, centred on the active note.
    fn render_local_graph(&self, _cx: &mut Context<Self>) -> AnyElement {
        let active = self
            .session
            .active_note()
            .filter(|note| !is_graph_view_note(note));
        if active.is_none() {
            return self.empty_note_pane(IconName::Graph, "Open a note to see its local graph");
        }
        let Some(entity) = self.local_graph_view.clone() else {
            return self.empty_note_pane(IconName::Graph, "No links to show in the local graph");
        };
        div()
            .id("sidebar-local-graph")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .child(entity)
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

    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "A chip's state is one display flag passed at the call site"
    )]
    pub(super) fn pane_chip(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .aria_toggled(if on {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .when(self.background_controls_focusable(), |chip| {
                chip.focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(theme))
            })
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
    /// spacer. The child count matches
    /// `backlinks_model::scroll_child_index`.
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

    /// Toggles whether a backlinks group shows its rows.
    pub(super) fn toggle_note_pane_group(&mut self, group: NotePaneGroup, cx: &mut Context<Self>) {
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
        let canvas = note.as_str().ends_with(".canvas");
        let click_note = note.clone();
        let hover_note = note.clone();
        self.note_pane_row(id, row_index)
            .on_click(cx.listener(move |this, _event, window, cx| {
                if let Some(index) = row_index {
                    this.backlink_selection = Some(index);
                    window.focus(&this.backlink_list_focus, cx);
                }
                if canvas {
                    this.open_external(std::path::PathBuf::from(click_note.as_str()), cx);
                } else {
                    this.open_note(click_note.clone(), cx);
                }
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if canvas {
                    return;
                }
                if *hovered {
                    this.hover_note(hover_note.clone(), None, true, window.mouse_position(), cx);
                } else {
                    this.page_preview_leave(cx);
                }
            }))
            .child(icon(
                if canvas {
                    IconName::LayoutGrid
                } else {
                    IconName::FileText
                },
                14.0,
                self.theme.outline,
            ))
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
        let element_id = SharedString::from(id.as_str());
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
                    || div().child(SharedString::from(value)).into_any_element(),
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
