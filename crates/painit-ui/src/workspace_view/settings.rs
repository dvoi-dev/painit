use super::{
    AnyElement, Context, FONT_UI_SMALL, FONT_UI_SMALLER, FluentBuilder, IconName,
    InteractiveElement, IntoElement, ParentElement, RADIUS_M, RADIUS_S, Role, SettingText,
    SettingsTab, SharedString, StatefulInteractiveElement, Styled, WorkspaceView, div, icon, px,
};
use crate::theme::Theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavSection {
    Options,
    Plugins,
    PluginOptions,
    Application,
}

impl NavSection {
    pub(super) const ALL: [Self; 4] = [
        Self::Options,
        Self::Plugins,
        Self::PluginOptions,
        Self::Application,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Options => "OPTIONS",
            Self::Plugins => "PLUGINS",
            Self::PluginOptions => "PLUGIN OPTIONS",
            Self::Application => "APPLICATION",
        }
    }

    pub(super) const fn tabs(self) -> &'static [SettingsTab] {
        match self {
            Self::Options => &[
                SettingsTab::General,
                SettingsTab::Appearance,
                SettingsTab::Editor,
                SettingsTab::Files,
                SettingsTab::Hotkeys,
                SettingsTab::Keychain,
            ],
            Self::Plugins => &[SettingsTab::CorePlugins, SettingsTab::CommunityPlugins],
            Self::PluginOptions => &[
                SettingsTab::Callouts,
                SettingsTab::Backlinks,
                SettingsTab::CommandPalette,
                SettingsTab::QuickSwitcher,
                SettingsTab::Canvas,
                SettingsTab::DailyNotes,
                SettingsTab::Templates,
                SettingsTab::UniqueNotes,
                SettingsTab::FileRecovery,
            ],
            Self::Application => &[SettingsTab::About],
        }
    }
}

const fn settings_tab_icon(tab: SettingsTab) -> IconName {
    match tab {
        SettingsTab::General => IconName::Settings,
        SettingsTab::Appearance => IconName::Paintbrush,
        SettingsTab::Editor => IconName::Pencil,
        SettingsTab::Files => IconName::Folder,
        SettingsTab::Hotkeys => IconName::Terminal,
        SettingsTab::Keychain => IconName::Key,
        SettingsTab::CorePlugins => IconName::Puzzle,
        SettingsTab::CommunityPlugins => IconName::LayoutGrid,
        SettingsTab::Callouts => IconName::Quote,
        SettingsTab::Backlinks => IconName::Backlink,
        SettingsTab::CommandPalette => IconName::Search,
        SettingsTab::QuickSwitcher => IconName::QuickSwitch,
        SettingsTab::Canvas => IconName::SquareDashed,
        SettingsTab::DailyNotes => IconName::Calendar,
        SettingsTab::Templates => IconName::FileText,
        SettingsTab::UniqueNotes => IconName::Sparkles,
        SettingsTab::FileRecovery => IconName::Save,
        SettingsTab::About => IconName::Info,
    }
}

impl WorkspaceView {
    /// The active resolved theme, for child windows.
    pub(crate) const fn theme(&self) -> Theme {
        self.theme
    }

    /// Renders the Settings card in a dedicated window.
    pub(crate) fn render_settings_window(&self, cx: &mut Context<Self>) -> AnyElement {
        self.render_settings(cx)
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_tab = self.settings_tab;
        let mut nav = div()
            .flex()
            .flex_col()
            .h_full()
            .flex_shrink_0()
            .w(px(232.0))
            .bg(theme.panel)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(16.0))
                    .pt(px(18.0))
                    .pb(px(14.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .size(px(26.0))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_high)
                            .border_1()
                            .border_color(theme.border)
                            .child(icon(IconName::Settings, 14.0, theme.primary)),
                    )
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Settings"),
                    ),
            );
        let mut nav_list = div()
            .id("settings-nav")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .px(px(10.0))
            .pt(px(6.0))
            .pb(px(14.0))
            .gap(px(2.0));
        for (section_index, section) in NavSection::ALL.iter().enumerate() {
            nav_list = nav_list.child(
                div()
                    .flex_shrink_0()
                    .px(px(10.0))
                    .pt(px(if section_index == 0 { 6.0 } else { 14.0 }))
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child(section.label()),
            );
            for &tab in section.tabs() {
                let active = active_tab == tab;
                let tab_icon = settings_tab_icon(tab);
                let mut item = div()
                    .id(SharedString::from(format!("settings-tab-{}", tab.label())))
                    .role(Role::Tab)
                    .aria_label(tab.label())
                    .aria_selected(active)
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(theme))
                    .relative()
                    .w_full()
                    .h(px(32.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(10.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .cursor_pointer()
                    .when(active, |item| {
                        item.bg(theme.secondary_container)
                            .text_color(theme.primary)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .when(!active, |item| {
                        item.text_color(theme.muted)
                            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    })
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.cancel_hotkey_recording(cx);
                        this.settings_tab = tab;
                        cx.notify();
                    }))
                    .child(icon(
                        tab_icon,
                        14.0,
                        if active { theme.primary } else { theme.outline },
                    ))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(tab.label()),
                    );
                if active {
                    item = item.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(7.0))
                            .bottom(px(7.0))
                            .w(px(2.0))
                            .rounded(px(1.0))
                            .bg(theme.accent),
                    );
                }
                nav_list = nav_list.child(item);
            }
        }
        nav = nav.child(nav_list);
        let body = match self.settings_tab {
            SettingsTab::General => self.render_general_settings(cx),
            SettingsTab::Appearance => self.render_appearance_settings(cx),
            SettingsTab::Editor => self.render_editor_settings(cx),
            SettingsTab::Files => self.render_files_settings(cx),
            SettingsTab::Hotkeys => self.render_hotkey_settings(cx),
            SettingsTab::Keychain => self.render_keychain_settings(cx),
            SettingsTab::CorePlugins => self.render_core_plugin_settings(cx),
            SettingsTab::CommunityPlugins => self.render_community_plugins(cx),
            SettingsTab::Callouts => self.render_callout_settings(cx),
            SettingsTab::Backlinks => self.render_backlink_plugin_settings(cx),
            SettingsTab::CommandPalette => self.render_command_palette_plugin_settings(cx),
            SettingsTab::QuickSwitcher => self.render_quick_switcher_plugin_settings(cx),
            SettingsTab::Canvas => self.render_canvas_plugin_settings(cx),
            SettingsTab::DailyNotes => self.render_daily_notes_settings(cx),
            SettingsTab::Templates => self.render_text_settings(&SettingText::TEMPLATES, cx),
            SettingsTab::UniqueNotes => self.render_text_settings(&SettingText::UNIQUE, cx),
            SettingsTab::FileRecovery => self.render_recovery_settings(cx),
            SettingsTab::About => self.render_about_settings(cx),
        };
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .bg(theme.background)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    .flex_shrink_0()
                    .px(px(26.0))
                    .pt(px(20.0))
                    .pb(px(16.0))
                    .bg(theme.background)
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(12.0))
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .size(px(36.0))
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(RADIUS_M))
                                    .bg(theme.panel_alt)
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(icon(
                                        settings_tab_icon(self.settings_tab),
                                        17.0,
                                        theme.primary,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(19.0))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(theme.foreground)
                                            .child(self.settings_tab.label()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(FONT_UI_SMALLER))
                                            .text_color(theme.muted)
                                            .child(self.settings_tab.description()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-close")
                            .size(px(30.0))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS_S))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.panel_alt)
                            .cursor_pointer()
                            .hover(|style| {
                                style
                                    .bg(theme.secondary_container)
                                    .border_color(theme.outline)
                            })
                            .on_click(cx.listener(Self::close_settings_clicked))
                            .child(icon(IconName::X, 15.0, theme.foreground)),
                    ),
            )
            .child(
                div()
                    .id("settings-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .overflow_x_hidden()
                    .overflow_y_scroll()
                    .px(px(26.0))
                    .py(px(18.0))
                    .gap(px(14.0))
                    .child(body),
            );
        self.dialog_card("settings-card", "Settings", 860.0)
            .track_focus(&self.settings_focus)
            .key_context("Settings")
            .on_key_down(
                cx.listener(|this, event: &gpui::KeyDownEvent, _window, cx| {
                    if event.keystroke.key == "escape" {
                        if this.hotkey_escape_consumed {
                            this.hotkey_escape_consumed = false;
                            return;
                        }
                        if this.hotkey_recording.is_some() {
                            return;
                        }
                        this.close_settings_clicked_for_backdrop(cx);
                    }
                }),
            )
            .overflow_hidden()
            .h(px(640.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(nav)
                    .child(main),
            )
            .into_any_element()
    }
}
