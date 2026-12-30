//! The welcome screen and the list of recent vaults.

use super::*;

impl WorkspaceView {
    pub(super) fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let current = self
            .session
            .vault()
            .map_or_else(String::new, |vault| vault.name().to_owned());
        self.dialog_card("welcome-card", "Welcome to painit", 560.0)
            .gap(px(14.0))
            .p(px(28.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.0))
                                    .rounded(px(RADIUS_M))
                                    .bg(theme.accent)
                                    .child(icon(IconName::FileText, 15.0, theme.on_primary)),
                            )
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(theme.foreground)
                                    .child("painit"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.muted)
                            .child(
                                "Local-first Markdown notes. Open an existing vault folder or create a new one.",
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.outline)
                            .child(if current.is_empty() {
                                "Vault directory".to_owned()
                            } else {
                                format!("Current vault · {current}")
                            }),
                    )
                    .child(self.recessed_input_well(self.welcome_input.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .pt(px(4.0))
                            .child(self.styled_button(
                                "welcome-open",
                                "Open or Create Vault",
                                ButtonTone::Primary,
                                cx.listener(Self::open_vault_clicked),
                            ))
                            .child(self.styled_button(
                                "welcome-browse",
                                "Browse…",
                                ButtonTone::Secondary,
                                cx.listener(Self::browse_vault_clicked),
                            ))
                            .child(self.styled_button(
                                "welcome-settings",
                                "Settings",
                                ButtonTone::Secondary,
                                cx.listener(Self::settings_clicked),
                            )),
                    ),
            )
            .child(self.render_recent_vaults(cx))
            .into_any_element()
    }

    pub(super) fn render_recent_vaults(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let recent: Vec<_> = self.recent_vaults.clone();
        let mut pane = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(6.0));
        if recent.is_empty() {
            return pane.into_any_element();
        }
        pane = pane
            .pt(px(12.0))
            .border_t_1()
            .border_color(theme.divider)
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child("Recent vaults"),
            );
        let mut list = div()
            .id("welcome-recent")
            .w_full()
            .min_w(px(0.0))
            .max_h(px(210.0))
            .overflow_y_scroll()
            .p(px(4.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .flex()
            .flex_col()
            .gap(px(2.0));
        for (index, path) in recent.into_iter().enumerate() {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            let target = path.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("welcome-recent-{index}")))
                    .role(Role::Button)
                    .aria_label(format!("Open vault {name}"))
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(theme))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.secondary_container))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.begin_open_vault(target.clone(), cx);
                    }))
                    .child(icon(IconName::Folder, 15.0, theme.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.outline)
                                    .child(path.display().to_string()),
                            ),
                    )
                    .child(icon(IconName::ChevronRight, 13.0, theme.faint)),
            );
        }
        pane.child(list).into_any_element()
    }
}
