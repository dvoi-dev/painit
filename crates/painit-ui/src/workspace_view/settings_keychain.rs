//! The Keychain page: named secrets that plugins can read.
//!
//! Secrets are stored per vault in the application configuration directory and
//! never inside the vault. Plugins read one secret at a time through the
//! `read-secret` host import, which requires the `secrets:read` capability.

use super::settings_widgets::{ControlTone, edge_for};
use super::*;

impl WorkspaceView {
    /// The Keychain page: add, edit, and remove named secrets.
    pub(super) fn render_keychain_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let keychain = self.session.keychain();
        let add_button = div()
            .id("keychain-add-secret")
            .role(Role::Button)
            .aria_label("Add secret")
            .focusable()
            .tab_stop(true)
            .focus_visible(crate::a11y::focus_ring(theme))
            .size(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(|this, _event, _window, cx| {
                this.open_secret_dialog(None, cx);
            }))
            .child(icon(IconName::Plus, 15.0, theme.muted))
            .into_any_element();
        let rows: Vec<AnyElement> = if keychain.is_empty() {
            vec![
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .px(px(14.0))
                    .py(px(16.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(
                        "No secrets have been added. Secrets are used to store information like \
                         API keys and passwords that plugins can use.",
                    )
                    .into_any_element(),
            ]
        } else {
            let total = keychain.secrets.len();
            keychain
                .secrets
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    let edge = edge_for(index, total);
                    let name = entry.name.clone();
                    let edit_name = name.clone();
                    div()
                        .id(SharedString::from(format!("keychain-secret-{name}")))
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .py(px(11.0))
                        .px(px(14.0))
                        .hover(|style| style.bg(theme.hover))
                        .when(edge.has_divider(), |row| {
                            row.border_b_1().border_color(theme.divider)
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(FONT_UI_SMALL))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_UI_SMALLER))
                                        .text_color(theme.muted)
                                        .child(masked_secret(&entry.value)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(8.0))
                                .child(self.settings_control_button(
                                    SharedString::from(format!("keychain-secret-edit-{name}")),
                                    "Edit",
                                    ControlTone::Secondary,
                                    cx.listener(move |this, _event, _window, cx| {
                                        this.open_secret_dialog(Some(edit_name.clone()), cx);
                                    }),
                                ))
                                .child(self.settings_control_button(
                                    SharedString::from(format!("keychain-secret-delete-{name}")),
                                    "Delete",
                                    ControlTone::Subtle,
                                    cx.listener(move |this, _event, _window, cx| {
                                        this.remove_secret(&name, cx);
                                    }),
                                )),
                        )
                        .into_any_element()
                })
                .collect()
        };
        let mut rows = rows;
        if let Some(error) = self.session.keychain_error() {
            rows.insert(
                0,
                self.settings_diagnostics_card("Keychain could not be loaded", vec![error]),
            );
        }
        self.settings_card(
            Some((
                "Secrets",
                Some("Secrets are used to store information like API keys and passwords that plugins can use."),
                Some(add_button),
            )),
            rows,
        )
    }

    /// Opens the secret dialog. `existing` names the secret being edited, or
    /// `None` to add a new one. The stored value is never loaded into the
    /// dialog, so editing a secret does not show it in plain text, and an
    /// empty value field keeps the stored value.
    pub(super) fn open_secret_dialog(&mut self, existing: Option<String>, cx: &mut Context<Self>) {
        let name = existing.clone().unwrap_or_default();
        self.dialog_input
            .update(cx, |input, cx| input.load_content(name, cx));
        self.dialog_second_input
            .update(cx, |input, cx| input.load_content(String::new(), cx));
        self.overlay = Overlay::Dialog(DialogMode::Secret(existing));
        self.pending_focus = Some(FocusTarget::Dialog);
        cx.notify();
    }

    /// Clears the secret dialog's name and value fields, so a typed secret does
    /// not stay in the input entities after the dialog closes.
    pub(super) fn clear_secret_dialog_inputs(&mut self, cx: &mut Context<Self>) {
        self.dialog_input
            .update(cx, |input, cx| input.load_content(String::new(), cx));
        self.dialog_second_input
            .update(cx, |input, cx| input.load_content(String::new(), cx));
    }

    /// Saves the secret entered in the dialog, renaming the previous entry when
    /// the name changed.
    pub(super) fn save_secret(
        &mut self,
        existing: Option<&str>,
        name: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        let mut keychain = self.session.keychain();
        let trimmed = match painit_core::keychain::validate_name(name) {
            Ok(trimmed) => trimmed,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        // An empty value field keeps the stored value, so the edit dialog
        // never has to show the secret it is replacing.
        let value = if value.is_empty() {
            existing
                .and_then(|name| keychain.get(name))
                .map_or_else(String::new, str::to_owned)
        } else {
            value.to_owned()
        };
        if let Err(error) = painit_core::keychain::validate_value(&value) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        if let Some(existing) = existing
            && !existing.eq_ignore_ascii_case(&trimmed)
        {
            if keychain.contains(&trimmed) {
                self.status = format!("A secret named {trimmed} already exists");
                cx.notify();
                return;
            }
            keychain.remove(existing);
        }
        if let Err(error) = keychain.set(&trimmed, &value) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        match self.session.update_keychain(keychain) {
            Ok(()) => {
                self.status = format!("Saved secret {trimmed}");
                self.clear_secret_dialog_inputs(cx);
                self.overlay = Overlay::Settings;
                self.pending_focus = Some(FocusTarget::Settings);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Removes the named secret and saves the keychain.
    pub(super) fn remove_secret(&mut self, name: &str, cx: &mut Context<Self>) {
        let mut keychain = self.session.keychain();
        if !keychain.remove(name) {
            return;
        }
        match self.session.update_keychain(keychain) {
            Ok(()) => self.status = format!("Removed secret {name}"),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// The Add secret / Edit secret dialog with Name and Value fields.
    pub(super) fn render_secret_dialog(
        &self,
        existing: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let title = if existing.is_some() {
            "Edit secret"
        } else {
            "Add secret"
        };
        self.style_modal_card(
            div()
                .id("secret-dialog-card")
                .role(Role::Dialog)
                .aria_label(title.to_owned()),
            460.0,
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
                        .child(if existing.is_some() {
                            "Plugins read the value by the name you enter; it is never stored in \
                             the vault. Leave the value empty to keep the stored one."
                        } else {
                            "Plugins read the value by the name you enter; it is never stored in \
                             the vault."
                        }),
                ),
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
                        .child("Name"),
                )
                .child(self.recessed_input_well(self.dialog_input.clone())),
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
                        .child("Value"),
                )
                .child(self.recessed_input_well(self.dialog_second_input.clone())),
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
                    "secret-dialog-cancel",
                    "Cancel",
                    ButtonTone::Secondary,
                    cx.listener(Self::cancel_dialog_clicked),
                ))
                .child(self.styled_button(
                    "secret-dialog-save",
                    "Save",
                    ButtonTone::Primary,
                    cx.listener(Self::confirm_dialog_clicked),
                )),
        )
        .into_any_element()
    }
}

/// How a stored value is shown in the list: fixed dots, or "Empty".
fn masked_secret(value: &str) -> String {
    if value.is_empty() {
        "Empty".to_owned()
    } else {
        "••••••••".to_owned()
    }
}
