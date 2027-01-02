//! Page preview: the hover popover for links, embeds, headings, tabs, and
//! graph nodes, including editing the previewed note in place.

use super::tab_actions::LinkDestination;
use super::*;

/// Delay before a hovered target opens its preview.
const PAGE_PREVIEW_DELAY: Duration = Duration::from_millis(350);
/// Delay before leaving a target or the popover closes it.
const PAGE_PREVIEW_HIDE_DELAY: Duration = Duration::from_millis(180);
/// Width of the hover preview card, matching `render_hover_preview`.
const PAGE_PREVIEW_WIDTH: f32 = 420.0;
/// Maximum height of the hover preview card.
const PAGE_PREVIEW_HEIGHT: f32 = 360.0;
/// Distance between the pointer and the card.
const PAGE_PREVIEW_OFFSET: f32 = 16.0;
/// Minimum distance between the card and the window edge.
const PAGE_PREVIEW_MARGIN: f32 = 8.0;

/// A note and optional section the page preview shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PagePreviewTarget {
    pub(super) note: NoteId,
    pub(super) subpath: Option<String>,
}

/// The open page preview popover.
#[derive(Debug, Clone)]
pub(super) struct PagePreview {
    pub(super) target: PagePreviewTarget,
    pub(super) title: String,
    pub(super) parsed: ParsedMarkdown,
    /// Transform key the parsed content belongs to.
    pub(super) transform_key: MarkdownTransformKey,
    /// Whether `parsed` came from plugin-transformed Markdown.
    pub(super) transformed: bool,
    pub(super) position: gpui::Point<gpui::Pixels>,
    pub(super) editing: bool,
}

impl WorkspaceView {
    /// Reports a hovered link or embed target from a rendered note.
    pub(super) fn hover_link(
        &mut self,
        target: &str,
        source: Option<NoteId>,
        hovered: bool,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            self.page_preview_leave(cx);
            return;
        }
        if self
            .page_preview
            .as_ref()
            .is_some_and(|preview| preview.editing)
        {
            return;
        }
        let source = source.or_else(|| self.session.active_note().cloned());
        match self.link_destination(target.trim(), source.as_ref()) {
            LinkDestination::Note { note, subpath } => {
                self.hover_page_preview(PagePreviewTarget { note, subpath }, position, cx);
            }
            LinkDestination::Nowhere | LinkDestination::File(_) | LinkDestination::Missing(_) => {}
        }
    }

    /// Reports a hovered note, from a tab, graph node, or sidebar row.
    pub(super) fn hover_note(
        &mut self,
        note: NoteId,
        subpath: Option<String>,
        hovered: bool,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            self.page_preview_leave(cx);
            return;
        }
        if self
            .page_preview
            .as_ref()
            .is_some_and(|preview| preview.editing)
        {
            return;
        }
        if self.session.note_path(&note).is_none() {
            return;
        }
        self.hover_page_preview(PagePreviewTarget { note, subpath }, position, cx);
    }

    /// Reports a hovered heading in the active note's outline.
    pub(super) fn hover_heading(
        &mut self,
        note: NoteId,
        heading: String,
        hovered: bool,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            self.page_preview_leave(cx);
            return;
        }
        if self
            .page_preview
            .as_ref()
            .is_some_and(|preview| preview.editing)
        {
            return;
        }
        self.hover_page_preview(
            PagePreviewTarget {
                note,
                subpath: Some(heading),
            },
            position,
            cx,
        );
    }

    fn hover_page_preview(
        &mut self,
        target: PagePreviewTarget,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !self.session.core_plugin_enabled("page-preview") {
            return;
        }
        if self
            .page_preview
            .as_ref()
            .is_some_and(|preview| preview.target == target)
        {
            self.page_preview_hide_task = None;
            self.page_preview_pending = None;
            self.page_preview_show_task = None;
            return;
        }
        if self.page_preview_pending.as_ref() == Some(&target) {
            self.page_preview_position = position;
            return;
        }
        self.page_preview_pending = Some(target.clone());
        self.page_preview_position = position;
        self.page_preview_hide_task = None;
        self.page_preview_show_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAGE_PREVIEW_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.page_preview_show_task = None;
                if this.page_preview_pending.as_ref() == Some(&target) {
                    this.page_preview_pending = None;
                    this.show_page_preview(target, cx);
                }
            });
        }));
    }

    /// Reports that the pointer left a preview trigger.
    pub(super) fn page_preview_leave(&mut self, cx: &mut Context<Self>) {
        self.page_preview_pending = None;
        self.page_preview_show_task = None;
        if self
            .page_preview
            .as_ref()
            .is_some_and(|preview| preview.editing)
        {
            return;
        }
        if self.page_preview.is_none() || self.page_preview_hovered {
            return;
        }
        self.schedule_page_preview_hide(cx);
    }

    fn schedule_page_preview_hide(&mut self, cx: &mut Context<Self>) {
        self.page_preview_hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(PAGE_PREVIEW_HIDE_DELAY)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.page_preview_hide_task = None;
                if !this.page_preview_hovered
                    && !this
                        .page_preview
                        .as_ref()
                        .is_some_and(|preview| preview.editing)
                {
                    this.close_page_preview(cx);
                }
            });
        }));
    }

    fn show_page_preview(&mut self, target: PagePreviewTarget, cx: &mut Context<Self>) {
        if self.session.note_path(&target.note).is_none() {
            return;
        }
        let Some(content) = self.page_preview_content(&target.note) else {
            return;
        };
        let Some(lookup) = self.cached_or_request_markdown_transform(&target.note, &content, cx)
        else {
            return;
        };
        let source = lookup
            .transformed
            .as_deref()
            .map_or(content.as_str(), |text| text.as_str());
        let parsed = self.parse_page_preview_source(source);
        let parsed = match &target.subpath {
            Some(subpath) => parsed.section(subpath).unwrap_or(parsed),
            None => parsed,
        };
        let title = self.page_preview_title(&target);
        let transformed = lookup.transformed.is_some();
        self.page_preview = Some(PagePreview {
            target,
            title,
            parsed,
            transform_key: lookup.key,
            transformed,
            position: self.page_preview_position,
            editing: false,
        });
        self.page_preview_hovered = false;
        cx.notify();
    }

    fn page_preview_content(&mut self, note: &NoteId) -> Option<String> {
        if let Some(content) = self.session.note_content(note) {
            return Some(content.to_owned());
        }
        self.session
            .ensure_note_loaded(note)
            .ok()
            .map(|content| content.as_str().to_owned())
    }

    fn parse_page_preview_source(&self, source: &str) -> ParsedMarkdown {
        parse_note_with_callouts(
            source,
            self.reading_options(),
            self.session.callout_registry(),
        )
    }

    fn page_preview_title(&self, target: &PagePreviewTarget) -> String {
        let title = self
            .session
            .note_title(&target.note)
            .map_or_else(|| target.note.as_str().to_owned(), ToOwned::to_owned);
        match &target.subpath {
            Some(subpath) => format!("{title} › {subpath}"),
            None => title,
        }
    }

    /// Reparses the open preview when its note changed.
    pub(super) fn refresh_page_preview(&mut self, cx: &mut Context<Self>) {
        let Some((note, subpath, key, transformed)) = self.page_preview.as_ref().map(|preview| {
            (
                preview.target.note.clone(),
                preview.target.subpath.clone(),
                preview.transform_key.clone(),
                preview.transformed,
            )
        }) else {
            return;
        };
        if self.session.note_path(&note).is_none() {
            self.close_page_preview(cx);
            return;
        }
        let cache_key = self.session.cache_key();
        let revision = self.session.note_revision(&note);
        let current_path = self
            .session
            .note_path(&note)
            .map(|path| path.as_str().to_owned());
        let same_source = key.vault_epoch == cache_key.vault_epoch
            && key.plugin_generation == cache_key.plugin_generation
            && key.note == note
            && key.revision == revision
            && key.source_path == current_path;
        if same_source {
            let ready = self
                .markdown_transforms
                .entries
                .get(&note)
                .is_some_and(|cached| cached.key == key);
            if ready == transformed
                && (ready || self.markdown_transforms.pending.get(&note) == Some(&key))
            {
                return;
            }
        }
        let content = match self.session.note_content(&note) {
            Some(content) => Some(content.to_owned()),
            None => self.page_preview_content(&note),
        };
        let Some(content) = content else {
            return;
        };
        // A reload from disk must reach the popover editor too, or the next
        // keystroke there writes the old text back over it.
        if self
            .page_preview
            .as_ref()
            .is_some_and(|preview| preview.editing)
            && self.page_preview_editor.read(cx).content() != content
        {
            self.load_page_preview_editor(content.clone(), cx);
        }
        let Some(lookup) = self.cached_or_request_markdown_transform(&note, &content, cx) else {
            return;
        };
        let source = lookup
            .transformed
            .as_deref()
            .map_or(content.as_str(), |text| text.as_str());
        let parsed = self.parse_page_preview_source(source);
        let parsed = match &subpath {
            Some(subpath) => parsed.section(subpath).unwrap_or(parsed),
            None => parsed,
        };
        if let Some(preview) = self.page_preview.as_mut() {
            preview.parsed = parsed;
            preview.transform_key = lookup.key;
            preview.transformed = lookup.transformed.is_some();
        }
    }

    /// Closes the page preview and commits any edit in progress.
    pub(super) fn close_page_preview(&mut self, cx: &mut Context<Self>) {
        self.page_preview_pending = None;
        self.page_preview_show_task = None;
        self.page_preview_hide_task = None;
        self.page_preview_hovered = false;
        if self.page_preview.take().is_some() {
            self.page_preview_editor
                .update(cx, TextArea::commit_preedit);
            cx.notify();
        }
    }

    /// Switches the open preview between rendered and editable.
    pub(super) fn toggle_page_preview_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((note, editing)) = self
            .page_preview
            .as_ref()
            .map(|preview| (preview.target.note.clone(), preview.editing))
        else {
            return;
        };
        if editing {
            self.page_preview_editor
                .update(cx, TextArea::commit_preedit);
            if let Some(preview) = self.page_preview.as_mut() {
                preview.editing = false;
            }
            window.focus(&self.workspace_focus, cx);
            self.refresh_page_preview(cx);
        } else {
            self.session.ensure_draft(&note);
            // Without a draft, typed text would have nowhere to go.
            let Some(content) = self.session.note_content(&note).map(ToOwned::to_owned) else {
                return;
            };
            let colors = TextAreaColors::from_theme(&self.theme);
            self.page_preview_editor
                .update(cx, |editor, cx| editor.set_colors(colors, cx));
            self.load_page_preview_editor(content, cx);
            if let Some(preview) = self.page_preview.as_mut() {
                preview.editing = true;
            }
            let handle = self.page_preview_editor.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// Keeps the preview draft and the main editor in step with popover edits.
    pub(super) fn on_page_preview_editor_event(
        &mut self,
        event: &TextAreaEvent,
        cx: &mut Context<Self>,
    ) {
        let TextAreaEvent::Changed { generation } = event else {
            return;
        };
        if *generation != self.page_preview_editor_generation {
            return;
        }
        let Some(note) = self
            .page_preview
            .as_ref()
            .filter(|preview| preview.editing)
            .map(|preview| preview.target.note.clone())
        else {
            return;
        };
        let content = self.page_preview_editor.read(cx).content().to_owned();
        let modified = self.session.set_note_content(&note, content.clone());
        if self.note_open_in_windows(&note) {
            self.sync_workspace_windows_from_session(cx);
        }
        if self.loaded_note.as_ref() == Some(&note)
            && self.session.active_note() == Some(&note)
            && self.editor.read(cx).content() != content
        {
            self.editor
                .update(cx, |editor, cx| editor.set_content(content.clone(), cx));
        }
        if modified {
            self.schedule_autosave(cx);
        }
        self.refresh_page_preview(cx);
        cx.notify();
    }

    /// Keeps the popover editor in step with edits in the main editor.
    pub(super) fn sync_page_preview_editor(&mut self, content: &str, cx: &mut Context<Self>) {
        let Some(note) = self
            .page_preview
            .as_ref()
            .filter(|preview| preview.editing)
            .map(|preview| preview.target.note.clone())
        else {
            return;
        };
        if self.loaded_note.as_ref() != Some(&note) {
            return;
        }
        if self.page_preview_editor.read(cx).content() == content {
            return;
        }
        self.load_page_preview_editor(content.to_owned(), cx);
    }

    fn load_page_preview_editor(&mut self, content: String, cx: &mut Context<Self>) {
        self.page_preview_editor_generation = self.page_preview_editor_generation.wrapping_add(1);
        let generation = self.page_preview_editor_generation;
        self.page_preview_editor.update(cx, |editor, cx| {
            editor.load_content_with_generation(content, generation, cx);
        });
    }

    /// Renders the open page preview popover, if any.
    pub(super) fn render_page_preview(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !matches!(self.overlay, Overlay::None) {
            return div().into_any_element();
        }
        let Some(preview) = self.page_preview.as_ref() else {
            return div().into_any_element();
        };
        let theme = self.theme;
        let (x, y) = page_preview_position(preview.position, window.viewport_size());
        let editing = preview.editing;
        let title = preview.title.clone();
        let note = preview.target.note.clone();
        let edit_id = if editing {
            "page-preview-done"
        } else {
            "page-preview-edit"
        };
        let edit_icon = if editing {
            IconName::Check
        } else {
            IconName::Pencil
        };
        let actions = vec![
            div()
                .id(edit_id)
                .size(px(22.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(|this, _event, window, cx| {
                    this.toggle_page_preview_edit(window, cx);
                }))
                .child(icon(edit_icon, 13.0, theme.muted))
                .into_any_element(),
            div()
                .id("page-preview-close")
                .size(px(22.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(|this, _event, _window, cx| {
                    this.close_page_preview(cx);
                }))
                .child(icon(IconName::X, 12.0, theme.muted))
                .into_any_element(),
        ];
        let card = if editing {
            render_hover_preview_editing(
                &title,
                self.page_preview_editor.clone().into_any_element(),
                &theme,
                actions,
            )
        } else {
            // The card shows its own note: a click in it must not touch the
            // active note behind the card.
            let on_link = self.link_handler(Some(note.clone()), cx);
            let weak = cx.weak_entity();
            let source = note.clone();
            let on_hover: LinkHoverHandler = Rc::new(move |target, hovered, window, app| {
                let position = window.mouse_position();
                let source = source.clone();
                let _ = weak.update(app, |this: &mut Self, cx| {
                    this.hover_link(&target, Some(source.clone()), hovered, position, cx);
                });
            });
            let body_size = FONT_TEXT * self.text_scale;
            let resolver = self.preview_embed_resolver(&preview.parsed, &note, &theme, cx);
            render_hover_preview_with(
                &title,
                &preview.parsed,
                &theme,
                body_size,
                &on_link,
                Some(&on_hover),
                resolver
                    .as_ref()
                    .map(|resolver| resolver as &dyn EmbedResolver),
                actions,
            )
        };
        div()
            .id("page-preview")
            .absolute()
            .left(px(x))
            .top(px(y))
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            )
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                this.page_preview_hovered = *hovered;
                if *hovered {
                    this.page_preview_hide_task = None;
                } else if !this
                    .page_preview
                    .as_ref()
                    .is_some_and(|preview| preview.editing)
                {
                    this.schedule_page_preview_hide(cx);
                }
            }))
            .child(card)
            .into_any_element()
    }
}

fn page_preview_position(
    position: gpui::Point<gpui::Pixels>,
    viewport: gpui::Size<gpui::Pixels>,
) -> (f32, f32) {
    let max_x = (f32::from(viewport.width) - PAGE_PREVIEW_WIDTH - PAGE_PREVIEW_MARGIN)
        .max(PAGE_PREVIEW_MARGIN);
    let max_y = (f32::from(viewport.height) - PAGE_PREVIEW_HEIGHT - PAGE_PREVIEW_MARGIN)
        .max(PAGE_PREVIEW_MARGIN);
    let x = (f32::from(position.x) + PAGE_PREVIEW_OFFSET).clamp(PAGE_PREVIEW_MARGIN, max_x);
    let y = (f32::from(position.y) + PAGE_PREVIEW_OFFSET).clamp(PAGE_PREVIEW_MARGIN, max_y);
    (x, y)
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, point, px};
    use painit_core::NoteId;

    use super::super::save_tests::{on_disk, setup, setup_memory, wait_for_autosave};
    use super::*;

    fn hover_link(view: &Entity<WorkspaceView>, cx: &mut TestAppContext, target: &str) {
        view.update(cx, |view, cx| {
            view.hover_link(target, None, true, point(px(10.0), px(10.0)), cx);
        });
    }

    fn advance(cx: &mut TestAppContext, millis: u64) {
        cx.executor().advance_clock(Duration::from_millis(millis));
        cx.run_until_parked();
    }

    fn preview_text(view: &Entity<WorkspaceView>, cx: &mut TestAppContext) -> String {
        view.read_with(cx, |view, _| {
            let preview = view.page_preview.as_ref().expect("preview opened");
            format!("{:?}", preview.parsed.blocks())
        })
    }

    #[gpui::test]
    fn hovering_a_wikilink_opens_its_preview_after_the_delay(cx: &mut TestAppContext) {
        let (view, _) = setup(cx, &[("a.md", "[[b]]\n"), ("b.md", "# B\n\nBody of B\n")]);
        hover_link(&view, cx, "b");
        assert!(view.read_with(cx, |view, _| view.page_preview.is_none()));
        advance(cx, 400);
        view.read_with(cx, |view, _| {
            let preview = view.page_preview.as_ref().expect("preview opened");
            assert_eq!(preview.target.note, NoteId::new("b.md").unwrap());
        });
        assert!(preview_text(&view, cx).contains("Body of B"));

        view.update(cx, |view, cx| {
            view.hover_link("b", None, false, point(px(10.0), px(10.0)), cx);
        });
        advance(cx, 250);
        assert!(view.read_with(cx, |view, _| view.page_preview.is_none()));
    }

    #[gpui::test]
    fn a_transformed_note_reaches_the_hover_preview_in_the_background(cx: &mut TestAppContext) {
        let (view, memory) = setup_memory(cx, &[("a.md", "[[b]]\n"), ("b.md", "original\n")]);
        memory.set_markdown_transform(Some("# B\n\nsee[^p]\n\n[^p]: hover transformed\n"));
        hover_link(&view, cx, "b");
        advance(cx, 400);
        view.read_with(cx, |view, _| {
            let preview = view.page_preview.as_ref().expect("preview opened");
            let summaries = preview.parsed.footnote_summaries();
            assert!(
                summaries
                    .iter()
                    .any(|summary| summary.text.contains("hover transformed")),
                "{summaries:?}"
            );
        });
    }

    #[gpui::test]
    fn markdown_links_preview_the_named_heading_section(cx: &mut TestAppContext) {
        let (view, _) = setup(
            cx,
            &[
                ("a.md", "[go](b.md#Goals)\n"),
                (
                    "b.md",
                    "# B\n\nIntro\n\n## Goals\n\nGoal body\n\n## Other\n\nOther body\n",
                ),
            ],
        );
        hover_link(&view, cx, "b.md#Goals");
        advance(cx, 400);
        view.read_with(cx, |view, _| {
            let preview = view.page_preview.as_ref().expect("preview opened");
            assert_eq!(preview.target.subpath.as_deref(), Some("Goals"));
        });
        let text = preview_text(&view, cx);
        assert!(text.contains("Goal body"), "{text}");
        assert!(!text.contains("Other body"), "{text}");
    }

    #[gpui::test]
    fn hovering_an_outline_heading_previews_that_section(cx: &mut TestAppContext) {
        let (view, _) = setup(
            cx,
            &[(
                "a.md",
                "# Top\n\nIntro\n\n## Goals\n\nGoal body\n\n## Other\n\nOther body\n",
            )],
        );
        view.update(cx, |view, cx| {
            view.hover_heading(
                NoteId::new("a.md").unwrap(),
                "Goals".to_owned(),
                true,
                point(px(10.0), px(10.0)),
                cx,
            );
        });
        advance(cx, 400);
        view.read_with(cx, |view, _| {
            let preview = view.page_preview.as_ref().expect("preview opened");
            assert_eq!(preview.target.subpath.as_deref(), Some("Goals"));
        });
        let text = preview_text(&view, cx);
        assert!(text.contains("Goal body"), "{text}");
        assert!(!text.contains("Other body"), "{text}");
    }

    #[gpui::test]
    fn hovering_a_graph_node_previews_its_note(cx: &mut TestAppContext) {
        let (view, _) = setup(cx, &[("a.md", "a\n"), ("b.md", "graph body\n")]);
        view.update(cx, |view, cx| {
            view.hover_note(
                NoteId::new("b.md").unwrap(),
                None,
                true,
                point(px(10.0), px(10.0)),
                cx,
            );
        });
        advance(cx, 400);
        view.read_with(cx, |view, _| {
            let preview = view.page_preview.as_ref().expect("preview opened");
            assert_eq!(preview.target.note, NoteId::new("b.md").unwrap());
        });
        assert!(preview_text(&view, cx).contains("graph body"));
    }

    #[gpui::test]
    fn editing_inside_the_popover_updates_and_saves_the_note(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx, &[("a.md", "[[b]]\n"), ("b.md", "old\n")]);
        hover_link(&view, cx, "b");
        advance(cx, 400);
        {
            let window = cx.add_empty_window();
            window.update(|window, cx| {
                view.update(cx, |view, cx| view.toggle_page_preview_edit(window, cx));
            });
        }
        view.read_with(cx, |view, _| {
            assert!(
                view.page_preview
                    .as_ref()
                    .is_some_and(|preview| preview.editing)
            );
        });
        view.update(cx, |view, cx| {
            view.page_preview_editor
                .update(cx, |editor, cx| editor.set_content("new\n", cx));
        });
        assert_eq!(
            view.read_with(cx, |view, _| {
                view.session
                    .note_content(&NoteId::new("b.md").unwrap())
                    .map(ToOwned::to_owned)
            }),
            Some("new\n".to_owned())
        );
        wait_for_autosave(cx);
        assert_eq!(on_disk(&backend, "b.md"), "new\n");

        {
            let window = cx.add_empty_window();
            window.update(|window, cx| {
                view.update(cx, |view, cx| view.toggle_page_preview_edit(window, cx));
            });
        }
        view.read_with(cx, |view, _| {
            let preview = view.page_preview.as_ref().expect("preview still open");
            assert!(!preview.editing);
        });
        assert!(preview_text(&view, cx).contains("new"));
    }

    #[gpui::test]
    fn a_disabled_page_preview_plugin_opens_nothing(cx: &mut TestAppContext) {
        let (view, _) = setup(cx, &[("a.md", "[[b]]\n"), ("b.md", "body\n")]);
        view.update(cx, |view, cx| {
            view.set_core_plugin("page-preview", OnOff::Off, cx);
        });
        hover_link(&view, cx, "b");
        advance(cx, 400);
        assert!(view.read_with(cx, |view, _| view.page_preview.is_none()));
    }

    #[gpui::test]
    fn a_change_from_outside_reaches_the_popover_editor(cx: &mut TestAppContext) {
        let (view, _) = setup(cx, &[("a.md", "[[b]]\n"), ("b.md", "old\n")]);
        hover_link(&view, cx, "b");
        advance(cx, 400);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            view.update(cx, |view, cx| view.toggle_page_preview_edit(window, cx));
        });
        view.update(cx, |view, cx| {
            view.session
                .set_note_content(&NoteId::new("b.md").unwrap(), "outside\n".to_owned());
            view.refresh_page_preview(cx);
            assert_eq!(view.page_preview_editor.read(cx).content(), "outside\n");
        });
    }

    #[gpui::test]
    fn formatting_while_editing_the_popover_leaves_the_open_note_alone(cx: &mut TestAppContext) {
        let (view, _) = setup(cx, &[("a.md", "[[b]]\n"), ("b.md", "word\n")]);
        hover_link(&view, cx, "b");
        advance(cx, 400);
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            view.update(cx, |view, cx| view.toggle_page_preview_edit(window, cx));
        });
        view.update(cx, |view, cx| {
            view.page_preview_editor
                .update(cx, |editor, cx| editor.set_selection(0, 4, cx));
            let command = super::super::editor_command_for("editor:toggle-bold").unwrap();
            view.execute_editor_command(command, cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, cx| {
            let note = NoteId::new("b.md").unwrap();
            assert_eq!(view.session.note_content(&note), Some("**word**\n"));
            assert_eq!(view.editor.read(cx).content(), "[[b]]\n");
        });
    }

    /// Fires the link handler the open card renders its body with.
    fn click_card(view: &Entity<WorkspaceView>, cx: &mut TestAppContext, target: &str) {
        let note = view.read_with(cx, |view, _| {
            view.page_preview
                .as_ref()
                .expect("preview opened")
                .target
                .note
                .clone()
        });
        let on_link = view.update(cx, |view, cx| view.link_handler(Some(note), cx));
        cx.update(|app| on_link(target.to_owned(), app));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_task_in_the_hover_card_changes_the_previewed_note(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx, &[("a.md", "[[b]]\n- [ ] a\n"), ("b.md", "- [ ] b\n")]);
        hover_link(&view, cx, "b");
        advance(cx, 400);
        click_card(&view, cx, "painit:task-toggle:1");
        assert_eq!(on_disk(&backend, "b.md"), "- [x] b\n");
        assert_eq!(
            on_disk(&backend, "a.md"),
            "[[b]]\n- [ ] a\n",
            "the active note behind the card keeps its own task"
        );
    }

    #[gpui::test]
    fn a_link_in_the_hover_card_resolves_from_the_previewed_note(cx: &mut TestAppContext) {
        let (view, _) = setup(
            cx,
            &[
                ("a.md", "[[two/b]]\n"),
                ("one/plan.md", "one plan\n"),
                ("two/b.md", "[[plan]]\n"),
                ("two/plan.md", "two plan\n"),
            ],
        );
        hover_link(&view, cx, "two/b");
        advance(cx, 400);
        click_card(&view, cx, "plan");
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.session.active_note().map(ToString::to_string),
                Some("two/plan.md".to_owned()),
                "the link resolves from the card's note, not the active one"
            );
        });
    }
}
