//! Confirmation and name dialogs.

use super::{
    AnyElement, ButtonTone, Context, DialogMode, FONT_UI_SMALL, FocusTarget, IconName,
    InteractiveElement, IntoElement, NoteId, Overlay, ParentElement, RADIUS_M, ReplaceAllRequest,
    Role, SettingText, StatefulInteractiveElement, Styled, UnsavedAction, WorkspaceView, div, icon,
    px,
};

impl WorkspaceView {
    pub(super) fn render_confirm_delete(
        &self,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let path = self
            .session
            .note_path(note)
            .map_or_else(|| note.as_str().to_owned(), |path| path.as_str().to_owned());
        let target = note.clone();
        self.dialog_card("confirm-delete-card", "Delete note?", 460.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Trash2, 17.0, theme.danger))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Delete note?"),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(format!("{path} will be removed from the vault.")),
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
                        "confirm-delete-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-delete-yes",
                        "Delete",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.delete_note(&target, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_clear_history(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        self.dialog_card(
            "confirm-clear-history-card",
            "Clear all history?",
            460.0,
        )
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Clear all history?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(
                        "Every recovery snapshot of every note in this vault will be permanently deleted, not only those of this note.",
                    ),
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
                        "confirm-clear-history-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::Recovery;
                            this.pending_focus = Some(FocusTarget::Workspace);
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-clear-history-yes",
                        "Clear all history",
                        ButtonTone::Danger,
                        cx.listener(|this, _event, _window, cx| this.clear_recovery_history(cx)),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_discard_recording(
        &self,
        route: super::audio_actions::CloseRoute,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        self.dialog_card(
            "confirm-discard-recording-card",
            "The recording could not be saved",
            520.0,
        )
        .gap(px(12.0))
        .p(px(22.0))
        .child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child("The recording could not be saved"),
        )
        .child(
            div()
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.muted)
                .child(self.audio.error.clone()),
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
                    "confirm-discard-recording-cancel",
                    "Cancel",
                    ButtonTone::Secondary,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.pending_focus = Some(this.note_focus_target());
                        cx.notify();
                    }),
                ))
                .child(self.styled_button(
                    "confirm-discard-recording-yes",
                    "Discard recording and close",
                    ButtonTone::Danger,
                    cx.listener(move |this, _event, window, cx| {
                        this.discard_recording_and_close(route, window, cx);
                    }),
                ))
                .child(self.styled_button(
                    "confirm-discard-recording-retry",
                    "Try again",
                    ButtonTone::Primary,
                    cx.listener(move |this, _event, window, cx| {
                        this.retry_close(route, window, cx);
                    }),
                )),
        )
        .into_any_element()
    }

    pub(super) fn render_confirm_replace_all(
        &self,
        request: ReplaceAllRequest,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let change = match &request.rule {
            painit_core::RefactorRule::Literal {
                needle,
                replacement,
                ..
            } => {
                if replacement.is_empty() {
                    format!("\u{201c}{needle}\u{201d} is deleted in every note.")
                } else {
                    format!(
                        "\u{201c}{needle}\u{201d} becomes \u{201c}{replacement}\u{201d} in every note."
                    )
                }
            }
            rule => rule.describe(request.preview.files, request.preview.changes),
        };
        let request_for_apply = request.clone();
        self.dialog_card(
            "confirm-replace-all-card",
            "Replace in the whole vault?",
            720.0,
        )
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Replace in the whole vault?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(change),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(
                        "Unsaved edits in these notes are saved too. File recovery keeps the current text of each note.",
                    ),
            )
            .child(self.render_vault_edit_diff(&request.preview))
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
                        "confirm-replace-all-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(FocusTarget::Search);
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-replace-all-yes",
                        "Replace all",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.apply_replace_all(&request_for_apply, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_link_edit(
        &self,
        edit: crate::startup::LinkEdit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let path = edit.note.as_str();
        let (title, effect, action, tone) = match edit.mode {
            crate::startup::LinkEditMode::Append => (
                "Add text to this note?",
                format!("A link wants to add text to the end of {path}."),
                "Add text",
                ButtonTone::Primary,
            ),
            crate::startup::LinkEditMode::Prepend => (
                "Add text to this note?",
                format!("A link wants to add text to the start of {path}."),
                "Add text",
                ButtonTone::Primary,
            ),
            crate::startup::LinkEditMode::Overwrite => (
                "Replace this note?",
                format!(
                    "A link wants to replace everything in {path}. File recovery keeps the current text."
                ),
                "Replace",
                ButtonTone::Danger,
            ),
        };
        let mut preview: String = edit.content.chars().take(400).collect();
        if preview.len() < edit.content.len() {
            preview.push('…');
        }
        if preview.trim().is_empty() {
            "(no text)".clone_into(&mut preview);
        }
        self.style_modal_card(
            div()
                .id("confirm-link-edit-card")
                .role(Role::Dialog)
                .aria_label(title),
            460.0,
        )
        .gap(px(12.0))
        .p(px(22.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(icon(IconName::Pencil, 17.0, theme.accent))
                .child(
                    div()
                        .text_lg()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(title),
                ),
        )
        .child(
            div()
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.muted)
                .child(effect),
        )
        .child(
            div()
                .p(px(8.0))
                .rounded(px(RADIUS_M))
                .bg(theme.panel_alt)
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.foreground)
                .child(preview),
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
                    "confirm-link-edit-cancel",
                    "Cancel",
                    ButtonTone::Secondary,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.pending_focus = Some(this.note_focus_target());
                        cx.notify();
                    }),
                ))
                .child(self.styled_button(
                    "confirm-link-edit-yes",
                    action,
                    tone,
                    cx.listener(move |this, _event, _window, cx| {
                        this.apply_link_edit(&edit, cx);
                    }),
                )),
        )
        .into_any_element()
    }

    pub(super) fn render_confirm_delete_folder(
        &self,
        folder: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let prefix = format!("{folder}/");
        let count = self.session.index().map_or(0, |index| {
            index
                .notes()
                .filter(|indexed| indexed.path().as_str().starts_with(&prefix))
                .count()
        });
        let message = if count > 0 {
            let noun = if count == 1 { "note" } else { "notes" };
            format!("Delete folder '{folder}' and {count} {noun} inside it? This cannot be undone.")
        } else {
            format!("Delete folder '{folder}'? This cannot be undone.")
        };
        let target = folder.to_owned();
        self.dialog_card("confirm-delete-folder-card", "Delete folder?", 460.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Trash2, 17.0, theme.danger))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Delete folder?"),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(message),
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
                        "cancel-delete-folder",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-delete-folder",
                        "Delete folder",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.delete_folder(&target, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_unsaved(
        &self,
        action: &UnsavedAction,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let description = match action {
            UnsavedAction::CloseTab { note, .. } => format!(
                "{} has unsaved changes. Save before closing this tab?",
                self.session
                    .note_title(note)
                    .unwrap_or_else(|| note.as_str())
            ),
            UnsavedAction::CloseTabs { .. } => {
                "Some of these tabs have unsaved changes. Save them before closing?".to_owned()
            }
            UnsavedAction::CloseWindow => format!(
                "The window has unsaved changes in {}. Save them before closing?",
                self.unsaved_names()
            ),
            UnsavedAction::OpenVault(_) => format!(
                "The vault has unsaved changes in {}. Save them before switching vaults?",
                self.unsaved_names()
            ),
        };
        self.dialog_card("confirm-unsaved-card", "Unsaved changes", 520.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::AlertCircle, 17.0, theme.warning))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Unsaved changes"),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(description),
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
                        "unsaved-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::confirm_unsaved_cancel),
                    ))
                    .child(self.styled_button(
                        "unsaved-discard",
                        "Discard",
                        ButtonTone::Danger,
                        cx.listener(Self::confirm_unsaved_discard),
                    ))
                    .child(self.styled_button(
                        "unsaved-save",
                        "Save",
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_unsaved_save),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_dialog(&self, mode: &DialogMode, cx: &mut Context<Self>) -> AnyElement {
        if let DialogMode::Secret(existing) = mode {
            return self.render_secret_dialog(existing.as_deref(), cx);
        }
        let theme = self.theme;
        let (title, prompt) = match mode {
            DialogMode::NewNote | DialogMode::NewNoteIn(_) => (
                "New note",
                "Path relative to the vault (for example notes/idea.md)",
            ),
            DialogMode::Move(_) => ("Move note", "New vault-relative path for the note"),
            DialogMode::Duplicate(_) => ("Duplicate note", "Vault-relative path for the copy"),
            DialogMode::EncryptFolder => (
                "Encrypt folder",
                "Folder path relative to the vault; leave empty for the whole vault",
            ),
            DialogMode::SaveWorkspace => (
                "Save workspace layout",
                "Name for this layout; an existing layout with the name is replaced",
            ),
            DialogMode::SettingText(SettingText::AccentColor) => (
                SettingText::AccentColor.label(),
                "Hex color like #3B82F6; leave empty for the theme default",
            ),
            DialogMode::SettingText(field) => (field.label(), "Leave empty to use the default"),
            DialogMode::CalloutField { field, .. } => (field.label(), field.prompt()),
            DialogMode::NewCallout => (
                "New callout",
                "Callout id written after `[!`, such as `comic`",
            ),
            DialogMode::CalloutFallback => (
                "Fallback callout",
                "Callout id used for unknown types; leave empty to use `note`",
            ),
            DialogMode::CalloutImport => (
                "Import callouts",
                "Paste Callout Studio, Callout Manager, or Admonition JSON",
            ),
            DialogMode::Secret(_) => ("Secret", ""),
            DialogMode::InstallPlugin(None) => (
                "Install plugin",
                "Path to a plugin folder or .zip archive, or an http(s) URL",
            ),
            DialogMode::InstallPlugin(Some(_)) => (
                "Update plugin",
                "Path to a plugin folder or .zip archive, or an http(s) URL; an installed plugin with the same id is replaced",
            ),
            DialogMode::BackupVault => (
                "Back up vault",
                "Path for the ZIP archive; it must be outside the vault folder",
            ),
            DialogMode::RestoreBackup(None) => {
                ("Restore backup", "Path to a painit backup ZIP archive")
            }
            DialogMode::RestoreBackup(Some(_)) => (
                "Restore backup",
                "Folder to restore into; it must be missing or empty",
            ),
            DialogMode::ExportVaultHtml => (
                "Export vault to HTML",
                "Folder for the exported pages; it must be missing or empty",
            ),
        };
        self.style_modal_card(
            div()
                .id("dialog-card")
                .role(Role::Dialog)
                .aria_label(title.to_owned()),
            480.0,
        )
        .gap(px(12.0))
        .p(px(22.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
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
                        .child(prompt),
                ),
        )
        .child(self.recessed_input_well(self.dialog_input.clone()))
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
                    "dialog-cancel",
                    "Cancel",
                    ButtonTone::Secondary,
                    cx.listener(Self::cancel_dialog_clicked),
                ))
                .child(self.styled_button(
                    "dialog-confirm",
                    match mode {
                        DialogMode::NewNote | DialogMode::NewNoteIn(_) | DialogMode::NewCallout => {
                            "Create"
                        }
                        DialogMode::Move(_) => "Move",
                        DialogMode::Duplicate(_) => "Duplicate",
                        DialogMode::EncryptFolder => "Encrypt",
                        DialogMode::SaveWorkspace
                        | DialogMode::SettingText(_)
                        | DialogMode::CalloutField { .. }
                        | DialogMode::CalloutFallback
                        | DialogMode::Secret(_) => "Save",
                        DialogMode::CalloutImport => "Import",
                        DialogMode::InstallPlugin(None) => "Install",
                        DialogMode::InstallPlugin(Some(_)) => "Update",
                        DialogMode::BackupVault => "Back up",
                        DialogMode::RestoreBackup(None) => "Next",
                        DialogMode::RestoreBackup(Some(_)) => "Restore",
                        DialogMode::ExportVaultHtml => "Export",
                    },
                    ButtonTone::Primary,
                    cx.listener(Self::confirm_dialog_clicked),
                )),
        )
        .into_any_element()
    }

    pub(super) fn render_create_link(&self, target: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        self.dialog_card("create-link-card", "Create missing note?", 480.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Link, 16.0, theme.muted))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Create missing note?"),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(format!("No note matches [[{target}]]. Create it now?")),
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
                        "create-link-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "create-link-confirm",
                        "Create note",
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_create_link_clicked),
                    )),
            )
            .into_any_element()
    }
}
