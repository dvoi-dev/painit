//! The Hotkeys page.

use super::hotkeys::HotkeyRecordMode;
use super::settings_widgets::{ControlTone, edge_for};
use super::{
    AnyElement, Context, Element, FONT_UI_SMALL, FONT_UI_SMALLER, FluentBuilder,
    InteractiveElement, IntoElement, ParentElement, RADIUS_M, RADIUS_S, SharedString,
    StatefulInteractiveElement, Styled, WorkspaceView, div, px,
};

impl WorkspaceView {
    pub(super) fn render_hotkey_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let commands: Vec<(String, String, Vec<String>, bool)> = self
            .session
            .commands()
            .iter()
            .filter(|command| command.is_named() || command.custom)
            .map(|command| {
                let keys = command
                    .hotkeys
                    .iter()
                    .map(painit_core::commands::hotkey_label)
                    .collect();
                (
                    command.id.clone(),
                    command.name.clone(),
                    keys,
                    command.custom,
                )
            })
            .collect();
        let customized = self
            .session
            .commands()
            .iter()
            .filter(|command| command.custom)
            .count();

        let mut pane = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0));
        if customized > 0 {
            let label = if customized == 1 {
                "1 command customized".to_owned()
            } else {
                format!("{customized} commands customized")
            };
            pane = pane.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.panel_alt)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(self.settings_chip(customized.to_string(), theme.primary))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(label),
                            ),
                    )
                    .child(self.settings_control_button(
                        "hotkeys-reset-all",
                        "Reset all",
                        ControlTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.reset_all_hotkeys(cx);
                        }),
                    )),
            );
        }

        let total = commands.len();
        let mut rows = Vec::with_capacity(total);
        for (index, (id, name, keys, custom)) in commands.into_iter().enumerate() {
            let edge = edge_for(index, total);
            let recording = self
                .hotkey_recording
                .as_ref()
                .filter(|recording| recording.command_id.as_str() == id.as_str());
            let is_recording = recording.is_some();
            let right = if let Some(recording) = recording {
                let prompt = match recording.mode {
                    HotkeyRecordMode::Replace => "Press the new shortcut…",
                    HotkeyRecordMode::Append => "Press a shortcut to add…",
                };
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(3.0))
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.secondary_container)
                            .border_1()
                            .border_color(theme.accent)
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.primary)
                            .child(prompt),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.muted)
                            .child("Backspace unbinds, Esc cancels"),
                    )
                    .into_any_element()
            } else {
                let badges: AnyElement = if keys.is_empty() {
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.faint)
                        .child("Unbound")
                        .into_any_element()
                } else {
                    let mut badges = div().flex().flex_row().flex_wrap().gap(px(4.0));
                    for (binding_index, key) in keys.into_iter().enumerate() {
                        let remove_id = id.clone();
                        badges = badges.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .pl(px(7.0))
                                .pr(px(3.0))
                                .py(px(2.0))
                                .rounded(px(RADIUS_S))
                                .bg(theme.surface_lowest)
                                .border_1()
                                .border_color(theme.border)
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(key)
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "hotkey-remove-{id}-{binding_index}"
                                        )))
                                        .size(px(16.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(3.0))
                                        .text_color(theme.muted)
                                        .cursor_pointer()
                                        .hover(|style| {
                                            style.bg(theme.hover).text_color(theme.danger)
                                        })
                                        .on_click(cx.listener(move |this, _event, _window, cx| {
                                            this.remove_hotkey_binding(
                                                &remove_id,
                                                binding_index,
                                                cx,
                                            );
                                        }))
                                        .child("×"),
                                ),
                        );
                    }
                    badges.into_any_element()
                };
                let edit_id = id.clone();
                let add_id = id.clone();
                let reset_id = id.clone();
                let mut controls = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(5.0))
                    .child(badges)
                    .child(div().w(px(2.0)))
                    .child(self.settings_control_button(
                        SharedString::from(format!("hotkey-edit-{id}")),
                        "Edit",
                        ControlTone::Secondary,
                        cx.listener(move |this, _event, window, cx| {
                            this.start_hotkey_recording(
                                edit_id.clone(),
                                HotkeyRecordMode::Replace,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(self.settings_control_button(
                        SharedString::from(format!("hotkey-add-{id}")),
                        "Add",
                        ControlTone::Subtle,
                        cx.listener(move |this, _event, window, cx| {
                            this.start_hotkey_recording(
                                add_id.clone(),
                                HotkeyRecordMode::Append,
                                window,
                                cx,
                            );
                        }),
                    ));
                if custom {
                    controls = controls.child(self.settings_control_button(
                        SharedString::from(format!("hotkey-reset-{id}")),
                        "Reset",
                        ControlTone::Subtle,
                        cx.listener(move |this, _event, _window, cx| {
                            this.reset_hotkey(&reset_id, cx);
                        }),
                    ));
                }
                controls.into_any_element()
            };
            rows.push(
                div()
                    .id(SharedString::from(format!("hotkey-row-{index}")))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .py(px(8.0))
                    .px(px(14.0))
                    .when(is_recording, |row| row.bg(theme.surface_high))
                    .when(!is_recording, |row| {
                        row.hover(|style| style.bg(theme.hover))
                    })
                    .when(edge.has_divider(), |row| {
                        row.border_b_1().border_color(theme.divider)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(if custom {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(theme.foreground)
                                    .child(name),
                            )
                            .when(custom, |container| {
                                container.child(
                                    div()
                                        .size(px(5.0))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(theme.accent),
                                )
                            }),
                    )
                    .child(right)
                    .into_any_element(),
            );
        }

        pane.child(self.settings_card(None, rows))
            .into_any_element()
    }
}
