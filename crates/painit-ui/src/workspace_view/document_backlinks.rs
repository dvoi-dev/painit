//! The backlinks section below a note.

use super::sidebar_backlinks::{BacklinkListRow, MentionLink};
use super::{
    AnyElement, Context, DocBacklinkState, Element, FONT_UI_SMALL, FONT_UI_SMALLER, FluentBuilder,
    IconName, InteractiveElement, IntoElement, NoteId, NotePaneGroup, ParentElement, RADIUS_S,
    Range, SharedString, StatefulInteractiveElement, Styled, WorkspaceView, div, ellipsis_label,
    highlighted_text, icon, px,
};

impl WorkspaceView {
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
}
