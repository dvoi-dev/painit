//! Desktop shell wiring for the Note Composer.
//!
//! The core merge/extraction rules live in `painit_core::composer` and the
//! vault writes in `Session::merge_note` / `Session::extract_from_note`. This
//! module owns the prompts, target resolution, and UI refresh around them.

use painit_core::composer::{self, Placement, Replacement};
use painit_core::{Document, NotePath};

use super::*;

/// Whether `query` is the file name or path of `path`, not merely its title.
fn names_file(query: &str, path: &NotePath) -> bool {
    let name = query.to_lowercase();
    let name = name.strip_suffix(".md").unwrap_or(&name);
    name == path.file_stem().to_lowercase() || name == path.link_target().to_lowercase()
}

impl WorkspaceView {
    /// `note-composer:merge-file`: pick a note to merge the active note into.
    pub(super) fn open_composer_merge(&mut self, cx: &mut Context<Self>) {
        let Some((source, _)) = self.composer_source(cx) else {
            return;
        };
        self.open_composer_pick(
            ComposerPick {
                source,
                kind: ComposerPickKind::Merge,
            },
            String::new(),
            cx,
        );
    }

    /// `note-composer:split-file`: extract the selected text into another note.
    pub(super) fn open_composer_extract_selection(&mut self, cx: &mut Context<Self>) {
        let Some((source, _)) = self.composer_source(cx) else {
            return;
        };
        let (range, expected) = {
            let editor = self.editor.read(cx);
            let range = editor.selection_range();
            let expected = editor
                .content()
                .get(range.clone())
                .unwrap_or_default()
                .to_owned();
            (range, expected)
        };
        if range.is_empty() {
            self.status = "Select text to extract".to_owned();
            cx.notify();
            return;
        }
        self.open_composer_pick(
            ComposerPick {
                source,
                kind: ComposerPickKind::Extract {
                    range,
                    expected,
                    heading: false,
                },
            },
            String::new(),
            cx,
        );
    }

    /// `note-composer:extract-heading`: extract the heading section at the
    /// caret into another note.
    pub(super) fn open_composer_extract_heading(&mut self, cx: &mut Context<Self>) {
        let Some((source, _)) = self.composer_source(cx) else {
            return;
        };
        let content = self.editor.read(cx).content().to_owned();
        let cursor = self.editor.read(cx).cursor_offset();
        let line = content
            .get(..cursor)
            .map_or(1, |before| before.matches('\n').count().saturating_add(1));
        let document = Document::parse(&content, "note");
        let Some(section) = composer::heading_section(&content, &document, line) else {
            self.status = "Place the cursor on a heading".to_owned();
            cx.notify();
            return;
        };
        let initial = section.name.clone();
        let expected = content
            .get(section.range.clone())
            .unwrap_or_default()
            .to_owned();
        self.open_composer_pick(
            ComposerPick {
                source,
                kind: ComposerPickKind::Extract {
                    range: section.range,
                    expected,
                    heading: true,
                },
            },
            initial,
            cx,
        );
    }

    /// Returns the active Markdown note and its path, or reports why not.
    fn composer_source(&mut self, cx: &mut Context<Self>) -> Option<(NoteId, NotePath)> {
        if self.block_for_overlay(cx) {
            return None;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note first".to_owned();
            cx.notify();
            return None;
        };
        if external_kind(std::path::Path::new(note.as_str())).is_some() {
            self.status = "Open a Markdown note for the Note Composer".to_owned();
            cx.notify();
            return None;
        }
        if self.loaded_note.as_ref() != Some(&note) {
            self.status = "Open a Markdown note for the Note Composer".to_owned();
            cx.notify();
            return None;
        }
        let Some(path) = self.session.note_path(&note).cloned() else {
            self.status = "The active note is not indexed".to_owned();
            cx.notify();
            return None;
        };
        self.commit_active_preedit(cx);
        Some((note, path))
    }

    fn open_composer_pick(&mut self, pick: ComposerPick, initial: String, cx: &mut Context<Self>) {
        self.dialog_input
            .update(cx, |input, cx| input.load_content(initial, cx));
        self.palette_selection = 0;
        self.overlay = Overlay::Composer(ComposerPrompt::Pick(pick));
        self.pending_focus = Some(FocusTarget::Dialog);
        cx.notify();
    }

    /// Handles Enter or a prompt button in the destination picker.
    pub(super) fn submit_composer_pick(
        &mut self,
        content: String,
        place: Placement,
        cx: &mut Context<Self>,
    ) {
        let Overlay::Composer(ComposerPrompt::Pick(pick)) = self.overlay.clone() else {
            return;
        };
        let query = content.trim();
        if query.is_empty() {
            self.status = "Enter a note name".to_owned();
            cx.notify();
            return;
        }
        let target = match self.composer_target(&pick.source, query) {
            Ok(target) => target,
            Err(message) => {
                self.status = message;
                cx.notify();
                return;
            }
        };
        if self.session.note_path(&pick.source) == Some(&target) {
            self.status = "A note cannot be merged into itself".to_owned();
            cx.notify();
            return;
        }
        match pick.kind {
            ComposerPickKind::Merge => {
                if self.composer_dont_ask_again {
                    self.perform_composer_merge(&pick.source, &target, place, cx);
                } else {
                    self.overlay = Overlay::Composer(ComposerPrompt::ConfirmMerge {
                        source: pick.source,
                        target,
                        place,
                    });
                    self.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }
            }
            ComposerPickKind::Extract {
                range, expected, ..
            } => {
                self.perform_composer_extract(&pick.source, range, &expected, &target, place, cx);
            }
        }
    }

    /// Resolves a typed name to the note it names exactly, or to a new note
    /// path in the configured location, else next to the source note. Fuzzy
    /// matches count only when the user picks one from the list.
    fn composer_target(&self, source: &NoteId, query: &str) -> Result<NotePath, String> {
        if let Some(index) = self.session.index() {
            let candidate = if has_markdown_extension(query) {
                query.to_owned()
            } else {
                format!("{query}.md")
            };
            if let Ok(path) = NotePath::parse(&candidate)
                && index.contains_path(&path)
            {
                return Ok(path);
            }
            if let Some(resolved) = index.resolve_link(query)
                && let Some(path) = self.session.note_path(&resolved)
                && names_file(query, path)
            {
                return Ok(path.clone());
            }
        }
        composer::check_name(query).map_err(str::to_owned)?;
        let source_path = self
            .session
            .note_path(source)
            .ok_or_else(|| "The active note is not indexed".to_owned())?;
        let file_name = if has_markdown_extension(query) {
            query.to_owned()
        } else {
            format!("{query}.md")
        };
        let folder = self
            .configured_new_note_folder()
            .unwrap_or_else(|| source_path.parent().unwrap_or_default().to_owned());
        let candidate = if folder.is_empty() {
            file_name
        } else {
            format!("{folder}/{file_name}")
        };
        NotePath::parse(&candidate).map_err(|error| error.to_string())
    }

    /// Confirms and performs a pending merge.
    pub(super) fn confirm_composer_merge(&mut self, cx: &mut Context<Self>) {
        let Overlay::Composer(ComposerPrompt::ConfirmMerge {
            source,
            target,
            place,
        }) = self.overlay.clone()
        else {
            return;
        };
        self.perform_composer_merge(&source, &target, place, cx);
    }

    fn perform_composer_merge(
        &mut self,
        source: &NoteId,
        target: &NotePath,
        place: Placement,
        cx: &mut Context<Self>,
    ) {
        match self.session.merge_note(source, target, place) {
            Ok(target_note) => {
                self.audio.rename(source, &target_note);
                self.note_histories.remove(source);
                self.preview_cache.remove(source);
                self.preview_cache.remove(&target_note);
                if self.loaded_note.as_ref() == Some(source) {
                    self.loaded_note = None;
                }
                self.file_selection = Some(target_note);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                self.sync_workspace_windows_from_session(cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => {
                self.overlay = Overlay::None;
                self.pending_focus = Some(self.note_focus_target());
                self.status = error.to_string();
            }
        }
        cx.notify();
    }

    fn perform_composer_extract(
        &mut self,
        source: &NoteId,
        range: std::ops::Range<usize>,
        expected: &str,
        target: &NotePath,
        place: Placement,
        cx: &mut Context<Self>,
    ) {
        match self.session.extract_from_note(
            source,
            range,
            expected,
            target,
            place,
            Replacement::Link,
        )
        {
            Ok(extraction) => {
                self.note_histories.remove(source);
                self.preview_cache.remove(source);
                self.preview_cache.remove(&extraction.target);
                if self.loaded_note.as_ref() == Some(source) {
                    self.loaded_note = None;
                }
                self.file_selection = Some(extraction.target);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                self.sync_workspace_windows_from_session(cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => {
                self.overlay = Overlay::None;
                self.pending_focus = Some(self.note_focus_target());
                self.status = error.to_string();
            }
        }
        cx.notify();
    }

    /// Runs an editor catalog command from the palette or a hotkey.
    pub(super) fn execute_editor_command(
        &mut self,
        command: EditorCommand,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        // A popover being edited holds the focus: clicking outside closes it.
        if self
            .page_preview
            .as_ref()
            .is_some_and(|preview| preview.editing)
        {
            self.page_preview_editor
                .update(cx, |editor, cx| command.apply(editor, cx));
            cx.notify();
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note first".to_owned();
            cx.notify();
            return;
        };
        if external_kind(std::path::Path::new(note.as_str())).is_some()
            || self.loaded_note.as_ref() != Some(&note)
        {
            self.status = "Open a Markdown note to format".to_owned();
            cx.notify();
            return;
        }
        self.commit_active_preedit(cx);
        self.editor
            .update(cx, |editor, cx| command.apply(editor, cx));
        self.pending_focus = Some(FocusTarget::Editor);
        cx.notify();
    }

    /// Renders the Note Composer picker or merge confirmation.
    pub(super) fn render_composer_prompt(
        &self,
        prompt: &ComposerPrompt,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match prompt {
            ComposerPrompt::Pick(pick) => self.render_composer_pick(pick, cx),
            ComposerPrompt::ConfirmMerge {
                source,
                target,
                place,
            } => self.render_composer_confirm(source, target, *place, cx),
        }
    }

    fn render_composer_pick(&self, pick: &ComposerPick, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let title = match pick.kind {
            ComposerPickKind::Merge => "Note composer: Merge current file with another file...",
            ComposerPickKind::Extract { heading, .. } => {
                if heading {
                    "Note composer: Extract this heading..."
                } else {
                    "Note composer: Extract current selection..."
                }
            }
        };
        let query = self.dialog_input.read(cx).content().trim().to_owned();
        let entries: Vec<(String, String)> = self
            .session
            .quick_switch_items(&query, 12)
            .into_iter()
            // Composer destinations must be existing notes.
            .filter(|item| item.kind != SwitcherKind::Unresolved)
            .filter_map(|item| {
                let path = NotePath::parse(item.path.as_str()).ok()?;
                let note = NoteId::from_path(&path);
                (note != pick.source).then_some((item.label, item.path))
            })
            .collect();
        let mut list = div()
            .id("composer-target-list")
            .flex()
            .flex_col()
            .max_h(px(260.0))
            .overflow_y_scroll()
            .gap(px(2.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .p(px(10.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No matching notes. Enter a name to create one."),
            );
        }
        for (index, (label, path)) in entries.iter().enumerate() {
            let path_owned = path.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("composer-target-{index}")))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.surface_high)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.composer_choose_path(path_owned.clone(), Placement::Append, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.foreground)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .child(path.clone()),
                    ),
            );
        }
        let primary_label = match pick.kind {
            ComposerPickKind::Merge => "Merge",
            ComposerPickKind::Extract { .. } => "Extract",
        };
        self.dialog_card("composer-pick-card", "Composer", 540.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Type a note name, or choose an existing note below."),
            )
            .child(self.recessed_input_well(self.dialog_input.clone()))
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "composer-cancel",
                        composer::CANCEL,
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "composer-at-top",
                        "At top",
                        ButtonTone::Secondary,
                        cx.listener(move |this, _event, _window, cx| {
                            let content = this.dialog_input.read(cx).content().to_owned();
                            this.submit_composer_pick(content, Placement::Prepend, cx);
                        }),
                    ))
                    .child(self.styled_button(
                        "composer-confirm",
                        primary_label,
                        ButtonTone::Primary,
                        cx.listener(move |this, _event, _window, cx| {
                            let content = this.dialog_input.read(cx).content().to_owned();
                            this.submit_composer_pick(content, Placement::Append, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn composer_choose_path(&mut self, path: String, place: Placement, cx: &mut Context<Self>) {
        let Overlay::Composer(ComposerPrompt::Pick(pick)) = self.overlay.clone() else {
            return;
        };
        let Ok(target) = NotePath::parse(&path) else {
            return;
        };
        self.dialog_input
            .update(cx, |input, cx| input.load_content(path, cx));
        match pick.kind {
            ComposerPickKind::Merge => {
                self.submit_composer_pick(target.as_str().to_owned(), place, cx);
            }
            ComposerPickKind::Extract {
                range, expected, ..
            } => {
                self.perform_composer_extract(&pick.source, range, &expected, &target, place, cx);
            }
        }
    }

    fn render_composer_confirm(
        &self,
        source: &NoteId,
        target: &NotePath,
        _place: Placement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let source_path = self.session.note_path(source).map_or_else(
            || source.as_str().to_owned(),
            |path| path.as_str().to_owned(),
        );
        let confirmation = composer::confirmation(&source_path, target.as_str());
        let dont_ask = self.composer_dont_ask_again;
        self.dialog_card("composer-confirm-card", "Merge notes?", 480.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child(composer::CONFIRM_TITLE),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(confirmation),
            )
            .child(
                div()
                    .id("composer-dont-ask")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.composer_dont_ask_again = !this.composer_dont_ask_again;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(14.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(theme.border)
                            .bg(if dont_ask {
                                theme.primary
                            } else {
                                theme.surface_lowest
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.foreground)
                            .child(composer::DONT_ASK_AGAIN),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "composer-confirm-cancel",
                        composer::CANCEL,
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "composer-confirm-merge",
                        composer::MERGE,
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| {
                            this.confirm_composer_merge(cx);
                        }),
                    )),
            )
            .into_any_element()
    }
}
