//! Desktop wiring for vault-wide refactoring: tag and property rename or
//! merge, heading rename with link updates, and regex replace.
//!
//! The pure rules live in `painit_core::refactor` and the preview, conflict,
//! and recovery pipeline lives in `Session`. This module owns the prompts,
//! background previews, and the diff view shown before anything is written.

use painit_core::{CaseSensitivity, Document, RefactorRule};

use super::*;
use crate::session::VaultEditPreview;

impl WorkspaceView {
    /// `painit:rename-tag`: ask for the old and new tag names.
    pub(super) fn open_refactor_tag(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) || self.block_while_replacing(cx) {
            return;
        }
        self.open_refactor_input(RefactorInputKind::Tag, String::new(), String::new(), cx);
    }

    /// `painit:rename-property`: ask for the old and new property keys.
    pub(super) fn open_refactor_property(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) || self.block_while_replacing(cx) {
            return;
        }
        self.open_refactor_input(
            RefactorInputKind::Property,
            String::new(),
            String::new(),
            cx,
        );
    }

    /// `painit:regex-replace`: ask for the pattern and replacement.
    pub(super) fn open_refactor_regex(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) || self.block_while_replacing(cx) {
            return;
        }
        self.open_refactor_input(RefactorInputKind::Regex, String::new(), String::new(), cx);
    }

    /// `editor:rename-heading`: rename the heading under the caret and update
    /// every `[[Note#Heading]]` link.
    pub(super) fn open_rename_heading(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) || self.block_while_replacing(cx) {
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
            self.status = "Open a Markdown note to rename a heading".to_owned();
            cx.notify();
            return;
        }
        self.commit_active_preedit(cx);
        let content = self.editor.read(cx).content().to_owned();
        let cursor = self.editor.read(cx).cursor_offset();
        let line = content
            .get(..cursor)
            .map_or(1, |before| before.matches('\n').count().saturating_add(1));
        let document = Document::parse(&content, "note");
        let Some(section) = painit_core::composer::heading_section(&content, &document, line)
        else {
            self.status = "Place the cursor on a heading".to_owned();
            cx.notify();
            return;
        };
        let from = section.name.clone();
        self.open_refactor_input(
            RefactorInputKind::Heading {
                note,
                from: from.clone(),
            },
            from,
            String::new(),
            cx,
        );
    }

    fn open_refactor_input(
        &mut self,
        kind: RefactorInputKind,
        first: String,
        second: String,
        cx: &mut Context<Self>,
    ) {
        let (first_placeholder, second_placeholder) = match &kind {
            RefactorInputKind::Tag => ("Tag to rename, without #", "New tag, without #"),
            RefactorInputKind::Property => ("Property to rename", "New property name"),
            RefactorInputKind::Regex => ("Regular expression", "Replacement, with $1 for groups"),
            RefactorInputKind::Heading { .. } => ("New heading", ""),
        };
        let is_heading = matches!(kind, RefactorInputKind::Heading { .. });
        self.dialog_input.update(cx, |input, cx| {
            input.set_placeholder(first_placeholder, cx);
            input.load_content(first, cx);
            if is_heading {
                input.select_all_text(cx);
            }
        });
        self.dialog_second_input.update(cx, |input, cx| {
            input.set_placeholder(second_placeholder, cx);
            input.load_content(second, cx);
        });
        self.overlay = Overlay::Refactor(RefactorPrompt::Input(kind));
        self.pending_focus = Some(FocusTarget::Dialog);
        cx.notify();
    }

    /// Validates the refactor input, counts the changes in the background, and
    /// opens the diff preview.
    pub(super) fn submit_refactor_input(&mut self, cx: &mut Context<Self>) {
        let Overlay::Refactor(RefactorPrompt::Input(kind)) = self.overlay.clone() else {
            return;
        };
        // Text still in an open composition belongs to the note as well.
        self.commit_active_preedit(cx);
        self.sync_active_editor_draft(cx);
        let first = self.dialog_input.read(cx).content().to_owned();
        let second = self.dialog_second_input.read(cx).content().to_owned();
        let case_sensitivity = if self.refactor_case_sensitive {
            CaseSensitivity::Sensitive
        } else {
            CaseSensitivity::Insensitive
        };
        let rule = match &kind {
            RefactorInputKind::Tag => RefactorRule::tag(&first, &second),
            RefactorInputKind::Property => RefactorRule::property(&first, &second),
            RefactorInputKind::Regex => RefactorRule::regex(&first, &second, case_sensitivity),
            RefactorInputKind::Heading { note, from } => match self.session.index() {
                Some(index) => RefactorRule::heading(index, note, from, &first),
                None => {
                    self.status = "Open a vault first".to_owned();
                    cx.notify();
                    return;
                }
            },
        };
        let rule = match rule {
            Ok(rule) => rule,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        if rule.is_noop() {
            self.status = match &kind {
                RefactorInputKind::Regex => "Enter a pattern to replace".to_owned(),
                _ => "Nothing to change".to_owned(),
            };
            cx.notify();
            return;
        }
        let job = match self.session.edit_job(rule.clone()) {
            Ok(job) => job,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        self.overlay = Overlay::None;
        let epoch = self.session.cache_key().vault_epoch;
        let done = self.show_replace_progress("Checking", job.total(), cx);
        let task = cx.background_spawn(async move { job.preview(&done) });
        cx.spawn(async move |this, cx| {
            let preview = task.await;
            let _ = this.update(cx, |this, cx| {
                this.replace_progress = None;
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                if this.overlay != Overlay::None {
                    this.status = "The refactor was cancelled by another dialog".to_owned();
                    cx.notify();
                    return;
                }
                if preview.changes == 0 {
                    this.status = rule.describe(0, 0);
                    this.pending_focus = Some(this.note_focus_target());
                } else {
                    this.overlay = Overlay::Refactor(RefactorPrompt::Confirm { rule, preview });
                    this.pending_focus = Some(FocusTarget::Workspace);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Applies a rule the user agreed to, in the background.
    pub(super) fn apply_refactor_rule(&mut self, rule: &RefactorRule, cx: &mut Context<Self>) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(FocusTarget::Workspace);
        if self.block_while_replacing(cx) {
            return;
        }
        self.commit_active_preedit(cx);
        self.sync_active_editor_draft(cx);
        self.apply_rule_in_background(rule.clone(), "Applying in", cx);
    }

    /// Renders the refactor input or confirmation card.
    pub(super) fn render_refactor_prompt(
        &self,
        prompt: &RefactorPrompt,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match prompt {
            RefactorPrompt::Input(kind) => self.render_refactor_input(kind, cx),
            RefactorPrompt::Confirm { rule, preview } => {
                self.render_refactor_confirm(rule, preview, cx)
            }
        }
    }

    fn render_refactor_input(
        &self,
        kind: &RefactorInputKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let (title, hint, first_label, second_label) = match kind {
            RefactorInputKind::Tag => (
                "Rename or merge tag",
                "Every inline #tag and frontmatter tag with this name changes across the vault. Nested tags below it follow.",
                "Tag",
                Some("New tag"),
            ),
            RefactorInputKind::Property => (
                "Rename or merge property",
                "The frontmatter key changes in every note. A note that already has the new key gets the old value merged into it.",
                "Property",
                Some("New property"),
            ),
            RefactorInputKind::Regex => (
                "Regex replace in the vault",
                "Matches every note. $1 to $9 in the replacement expand capture groups and $$ is a literal dollar sign.",
                "Pattern",
                Some("Replacement"),
            ),
            RefactorInputKind::Heading { note, from } => {
                let path = self
                    .session
                    .note_path(note)
                    .map_or_else(|| note.as_str().to_owned(), |path| path.as_str().to_owned());
                return self.render_heading_input(&path, from, cx);
            }
        };
        let mut card = self
            .dialog_card("refactor-input-card", "Refactor", 520.0)
            .gap(px(10.0))
            .p(px(22.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(hint),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(first_label),
                    )
                    .child(self.recessed_input_well(self.dialog_input.clone())),
            );
        if let Some(second_label) = second_label {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(second_label),
                    )
                    .child(self.recessed_input_well(self.dialog_second_input.clone())),
            );
        }
        if matches!(kind, RefactorInputKind::Regex) {
            card = card.child(div().flex().flex_row().items_center().gap(px(6.0)).child(
                self.search_chip(
                    "refactor-regex-case",
                    "Aa",
                    OnOff::from(self.refactor_case_sensitive),
                    cx.listener(|this, _event, _window, cx| {
                        this.refactor_case_sensitive = !this.refactor_case_sensitive;
                        cx.notify();
                    }),
                ),
            ));
        }
        card.child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.0))
                .pt(px(12.0))
                .border_t_1()
                .border_color(theme.divider)
                .child(self.styled_button(
                    "refactor-input-cancel",
                    "Cancel",
                    ButtonTone::Secondary,
                    cx.listener(Self::cancel_dialog_clicked),
                ))
                .child(self.styled_button(
                    "refactor-input-continue",
                    "Preview",
                    ButtonTone::Primary,
                    cx.listener(|this, _event, _window, cx| this.submit_refactor_input(cx)),
                )),
        )
        .into_any_element()
    }

    fn render_heading_input(&self, path: &str, from: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        self.dialog_card("refactor-heading-card", "Extract heading", 520.0)
            .gap(px(10.0))
            .p(px(22.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Rename heading"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(format!(
                        "\u{201c}{from}\u{201d} in {path}. Links such as [[Note#{from}]] follow the new name."
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("New heading"),
                    )
                    .child(self.recessed_input_well(self.dialog_input.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(self.styled_button(
                        "refactor-heading-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "refactor-heading-continue",
                        "Preview",
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| this.submit_refactor_input(cx)),
                    )),
            )
            .into_any_element()
    }

    fn render_refactor_confirm(
        &self,
        rule: &RefactorRule,
        preview: &VaultEditPreview,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let title = match rule {
            RefactorRule::Literal { .. } | RefactorRule::Regex { .. } => {
                "Replace in the whole vault?"
            }
            RefactorRule::Tag { .. } => "Rename tag in the whole vault?",
            RefactorRule::Property { .. } => "Rename property in the whole vault?",
            RefactorRule::Heading(_) => "Rename heading and update links?",
        };
        let summary = rule.describe(preview.files, preview.changes);
        let rule = rule.clone();
        self.dialog_card("refactor-confirm-card", "Confirm refactor", 720.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(summary),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(
                        "Unsaved edits in these notes are saved too. File recovery keeps the current text of each note.",
                    ),
            )
            .child(self.render_vault_edit_diff(preview))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(self.styled_button(
                        "refactor-confirm-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(FocusTarget::Workspace);
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "refactor-confirm-apply",
                        "Apply",
                        ButtonTone::Primary,
                        cx.listener(move |this, _event, _window, cx| {
                            this.apply_refactor_rule(&rule, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    /// Renders the diffs of a preview in a scrollable monospace box.
    pub(super) fn render_vault_edit_diff(&self, preview: &VaultEditPreview) -> AnyElement {
        let theme = self.theme;
        let mut list = div()
            .id("vault-edit-diff")
            .flex()
            .flex_col()
            .gap(px(6.0))
            .flex_1()
            .min_h(px(0.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .p(px(8.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
            .font_family(crate::fonts::mono())
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.foreground);
        for note in &preview.notes {
            let changes = if note.changes == 1 {
                "1 change".to_owned()
            } else {
                format!("{} changes", note.changes)
            };
            list = list.child(
                div()
                    .px(px(4.0))
                    .py(px(2.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.primary)
                    .child(format!("{} ({changes})", note.path)),
            );
            for hunk in &note.diff.hunks {
                list = list.child(
                    div()
                        .px(px(4.0))
                        .py(px(2.0))
                        .bg(theme.surface_highest)
                        .text_color(theme.primary)
                        .child(hunk.header()),
                );
                for line in &hunk.lines {
                    let (background, foreground, marker) = match line.kind {
                        painit_core::git::DiffLineKind::Added => (
                            theme.success.opacity(0.12),
                            theme.success,
                            line.kind.marker(),
                        ),
                        painit_core::git::DiffLineKind::Removed => {
                            (theme.danger.opacity(0.12), theme.danger, line.kind.marker())
                        }
                        painit_core::git::DiffLineKind::Context => {
                            (theme.surface_lowest, theme.muted, line.kind.marker())
                        }
                    };
                    list = list.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .bg(background)
                            .text_color(foreground)
                            .child(
                                div()
                                    .w(px(34.0))
                                    .flex_shrink_0()
                                    .pr(px(6.0))
                                    .text_right()
                                    .text_color(theme.outline)
                                    .child(
                                        line.old_line
                                            .map_or_else(String::new, |number| number.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(34.0))
                                    .flex_shrink_0()
                                    .pr(px(6.0))
                                    .text_right()
                                    .text_color(theme.outline)
                                    .child(
                                        line.new_line
                                            .map_or_else(String::new, |number| number.to_string()),
                                    ),
                            )
                            .child(div().w(px(12.0)).flex_shrink_0().child(marker.to_string()))
                            .child(line.text.clone()),
                    );
                }
            }
            if note.truncated {
                list = list.child(
                    div()
                        .px(px(4.0))
                        .py(px(2.0))
                        .text_color(theme.muted)
                        .child("\u{2026} diff shortened"),
                );
            }
        }
        let shown = u32::try_from(preview.notes.len()).unwrap_or(u32::MAX);
        let total = u32::try_from(preview.files).unwrap_or(u32::MAX);
        if total > shown {
            list = list.child(
                div()
                    .px(px(4.0))
                    .py(px(2.0))
                    .text_color(theme.muted)
                    .child(format!("and {} more notes", total.saturating_sub(shown))),
            );
        }
        list.into_any_element()
    }
}
