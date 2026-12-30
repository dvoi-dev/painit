//! The Appearance page: themes, accent color, fonts and snippets.

use super::settings_widgets::{ControlTone, RowEdge, edge_for};
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppearanceToggle {
    ShowViewHeader,
    ShowRibbon,
    HighContrast,
}

impl AppearanceToggle {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::ShowViewHeader => "Show view header",
            Self::ShowRibbon => "Show ribbon",
            Self::HighContrast => "High contrast",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::ShowViewHeader => "Show the file's path and title above the editor",
            Self::ShowRibbon => "Show the command ribbon on the left edge",
            Self::HighContrast => {
                "Use black backgrounds, white text, and a yellow accent for maximum readability"
            }
        }
    }

    fn value(self, appearance: &painit_core::settings::AppearanceConfig) -> bool {
        match self {
            Self::ShowViewHeader => appearance.show_view_header.unwrap_or(true),
            Self::ShowRibbon => appearance.show_ribbon.unwrap_or(true),
            Self::HighContrast => appearance.high_contrast.unwrap_or(false),
        }
    }
}

const ACCENT_PRESETS: [(&str, &str); 8] = [
    ("Ember", "#FE5711"),
    ("Amber", "#F59E0B"),
    ("Green", "#22C55E"),
    ("Teal", "#14B8A6"),
    ("Blue", "#3B82F6"),
    ("Indigo", "#6366F1"),
    ("Purple", "#A855F7"),
    ("Rose", "#F43F5E"),
];

impl WorkspaceView {
    /// Renders the per-vault appearance controls.
    pub(super) fn render_appearance_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let config_dir = self.session.config_dir_name();
        let themes_subtitle = format!("Installed in {config_dir}/themes/");
        let snippets_empty = format!("No CSS snippets in {config_dir}/snippets/");
        let snippets_subtitle = format!("Custom properties from {config_dir}/snippets/");
        let settings = self.session.vault_settings();
        let active_theme = settings
            .and_then(|settings| settings.appearance.css_theme.as_deref())
            .map(str::trim)
            .unwrap_or("");
        let enabled_snippets: BTreeSet<&str> = settings
            .and_then(|settings| settings.appearance.enabled_css_snippets.as_deref())
            .unwrap_or(&[])
            .iter()
            .map(String::as_str)
            .collect();
        let base = self
            .session
            .vault_settings()
            .and_then(crate::backend::VaultSettings::base_font_size)
            .unwrap_or(FONT_TEXT);

        let vault_themes = self.session.vault_themes();
        let theme_count = vault_themes.len().saturating_add(1);
        let mut theme_rows = Vec::with_capacity(theme_count);
        theme_rows.push(self.render_theme_row(
            "appearance-theme-default",
            "Default",
            "painit's monochrome dark palette",
            OnOff::from(active_theme.is_empty()),
            edge_for(0, theme_count),
            cx.listener(|this, _event, _window, cx| {
                this.select_theme(None, cx);
            }),
        ));
        for (index, entry) in vault_themes.iter().enumerate() {
            let theme_id = entry.id.clone();
            let selected = active_theme == entry.id.as_str();
            let mut detail = String::new();
            if let Some(author) = &entry.author {
                detail.push_str(author);
            }
            if let Some(version) = &entry.version {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push('v');
                detail.push_str(version);
            }
            if detail.is_empty() {
                detail = format!("CSS theme in {config_dir}/themes/");
            }
            let display_name = entry.name.clone();
            let row_id = format!("appearance-theme-{}", entry.id);
            theme_rows.push(self.render_theme_row(
                row_id,
                &display_name,
                &detail,
                OnOff::from(selected),
                edge_for(index.saturating_add(1), theme_count),
                cx.listener(move |this, _event, _window, cx| {
                    this.select_theme(Some(&theme_id), cx);
                }),
            ));
        }
        let themes_section = self.settings_card(
            Some((
                "Themes",
                Some(themes_subtitle.as_str()),
                Some(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(self.settings_control_button(
                            "appearance-themes-browse",
                            "Browse",
                            ControlTone::Secondary,
                            cx.listener(|this, _event, _window, cx| {
                                this.open_theme_browser(cx);
                            }),
                        ))
                        .child(self.settings_control_button(
                            "appearance-themes-rescan",
                            "Rescan",
                            ControlTone::Secondary,
                            cx.listener(|this, _event, _window, cx| {
                                this.rescan_themes(cx);
                            }),
                        ))
                        .into_any_element(),
                ),
            )),
            theme_rows,
        );

        let snippets = self.session.css_snippets();
        let snippet_rows = if snippets.is_empty() {
            vec![
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(14.0))
                    .py(px(14.0))
                    .child(icon(IconName::Code, 14.0, theme.outline))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(snippets_empty.clone()),
                    )
                    .into_any_element(),
            ]
        } else {
            snippets
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let snippet = name.clone();
                    let enabled = enabled_snippets.contains(name.as_str());
                    let edge = edge_for(index, snippets.len());
                    div()
                        .id(SharedString::from(format!("appearance-snippet-{snippet}")))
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
                                        .text_size(px(FONT_UI_SMALL))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(snippet.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_UI_SMALLER))
                                        .text_color(theme.muted)
                                        .child(format!("{config_dir}/snippets/{snippet}.css")),
                                ),
                        )
                        .child(self.render_toggle_switch(
                            SharedString::from(format!("appearance-snippet-toggle-{snippet}")),
                            snippet.clone(),
                            OnOff::from(enabled),
                            cx.listener(move |this, _event, _window, cx| {
                                this.set_css_snippet(&snippet, OnOff::from(!enabled), cx);
                            }),
                        ))
                        .into_any_element()
                })
                .collect()
        };
        let snippets_section = self.settings_card(
            Some(("CSS snippets", Some(snippets_subtitle.as_str()), None)),
            snippet_rows,
        );

        let typography_section = self.settings_card(
            Some(("Typography", None, None)),
            vec![self.settings_stepper_row(
                "Base font size",
                "Text size for reading and editing notes",
                format!("{base:.0}px"),
                "appearance-font-smaller",
                "A-",
                cx.listener(|this, _event, _window, cx| {
                    this.adjust_base_font_size(-1, cx);
                }),
                "appearance-font-larger",
                "A+",
                cx.listener(|this, _event, _window, cx| {
                    this.adjust_base_font_size(1, cx);
                }),
                RowEdge::Last,
            )],
        );

        let appearance = settings
            .map(|settings| settings.appearance.clone())
            .unwrap_or_default();
        let interface_section = self.settings_card(
            Some(("Interface", None, None)),
            vec![
                self.render_appearance_toggle_row(
                    AppearanceToggle::ShowViewHeader,
                    RowEdge::Middle,
                    &appearance,
                    cx,
                ),
                self.render_appearance_toggle_row(
                    AppearanceToggle::ShowRibbon,
                    RowEdge::Middle,
                    &appearance,
                    cx,
                ),
                self.render_appearance_toggle_row(
                    AppearanceToggle::HighContrast,
                    RowEdge::Last,
                    &appearance,
                    cx,
                ),
            ],
        );

        let active_accent = settings
            .and_then(|settings| settings.appearance.accent_color.as_deref())
            .and_then(crate::theme::normalize_hex_color);
        let accent_section = self.render_accent_color_section(active_accent.as_deref(), cx);

        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(themes_section)
            .child(accent_section)
            .child(snippets_section)
            .child(interface_section)
            .child(typography_section)
            .into_any_element()
    }

    fn render_appearance_toggle_row(
        &self,
        toggle: AppearanceToggle,
        edge: RowEdge,
        appearance: &painit_core::settings::AppearanceConfig,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let enabled = toggle.value(appearance);
        div()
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
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(toggle.label()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(toggle.description()),
                    ),
            )
            .child(self.render_toggle_switch(
                SharedString::from(format!("appearance-{toggle:?}")),
                toggle.label(),
                OnOff::from(enabled),
                cx.listener(move |this, _event, _window, cx| {
                    this.set_appearance_toggle(toggle, OnOff::from(!enabled), cx);
                }),
            ))
            .into_any_element()
    }

    /// Renders the accent color presets and custom hex controls.
    fn render_accent_color_section(
        &self,
        active_accent: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let config_dir = self.session.config_dir_name();
        let default_selected = active_accent.is_none();
        let mut swatches = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id("appearance-accent-default")
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(theme.surface_highest)
                    .border_2()
                    .border_color(if default_selected {
                        theme.primary
                    } else {
                        theme.border
                    })
                    .cursor_pointer()
                    .hover(|style| style.border_color(theme.outline))
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.set_accent_color(None, cx);
                    }))
                    .child(if default_selected {
                        icon(IconName::Check, 13.0, theme.primary)
                    } else {
                        icon(IconName::X, 12.0, theme.muted)
                    }),
            );
        for (name, hex_value) in ACCENT_PRESETS {
            let selected = active_accent == Some(hex_value);
            let swatch_color = crate::theme::parse_color(hex_value).unwrap_or(theme.accent);
            let ink = crate::theme::accent_overrides(hex_value)
                .and_then(|tokens| {
                    tokens
                        .into_iter()
                        .find(|(key, _)| *key == "on-primary")
                        .and_then(|(_, val)| crate::theme::parse_color(&val))
                })
                .unwrap_or(theme.on_primary);
            let slug = name.to_ascii_lowercase();
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("appearance-accent-{slug}")))
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(swatch_color)
                    .border_2()
                    .border_color(if selected {
                        theme.primary
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .hover(|style| style.border_color(theme.foreground))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.set_accent_color(Some(hex_value), cx);
                    }))
                    .when(selected, |chip| {
                        chip.child(icon(IconName::Check, 13.0, ink))
                    }),
            );
        }

        let presets_row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(11.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child("Preset"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("Choose a color or reset to theme default"),
                    ),
            )
            .child(swatches)
            .into_any_element();

        let custom_label = active_accent.unwrap_or("Theme default").to_owned();
        let custom_row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(11.0))
            .px(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child("Custom hex"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(format!(
                                "Saved as accentColor in {config_dir}/appearance.json"
                            )),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(7.0))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .w(px(12.0))
                                    .h(px(12.0))
                                    .rounded(px(3.0))
                                    .bg(theme.accent)
                                    .border_1()
                                    .border_color(theme.outline.opacity(0.5)),
                            )
                            .child(
                                div()
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(if active_accent.is_some() {
                                        theme.foreground
                                    } else {
                                        theme.muted
                                    })
                                    .child(custom_label),
                            ),
                    )
                    .child(self.settings_control_button(
                        "appearance-accent-custom",
                        "Edit",
                        ControlTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.open_dialog(DialogMode::SettingText(SettingText::AccentColor), cx);
                        }),
                    )),
            )
            .into_any_element();

        let reset_button = active_accent.map(|_| {
            self.settings_control_button(
                "appearance-accent-reset",
                "Reset",
                ControlTone::Secondary,
                cx.listener(|this, _event, _window, cx| {
                    this.set_accent_color(None, cx);
                }),
            )
        });
        self.settings_card(
            Some((
                "Accent color",
                Some("Highlights buttons, toggles, links, and active indicators"),
                reset_button,
            )),
            vec![presets_row, custom_row],
        )
    }

    /// Renders one selectable theme row.
    fn render_theme_row(
        &self,
        id: impl Into<ElementId>,
        name: &str,
        detail: &str,
        state: OnOff,
        edge: RowEdge,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state.is_on();
        div()
            .id(id)
            .relative()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(11.0))
            .px(px(14.0))
            .when(active, |row| row.bg(theme.selected))
            .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
            .when(edge.has_divider(), |row| {
                row.border_b_1().border_color(theme.divider)
            })
            .cursor_pointer()
            .on_click(handler)
            .when(active, |row| {
                row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.0))
                        .bottom(px(8.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                )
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
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                theme.primary
                            } else {
                                theme.foreground
                            })
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(detail.to_owned()),
                    ),
            )
            .child(if active {
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.outline.opacity(0.6))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.primary)
                    .child(icon(IconName::Check, 12.0, theme.primary))
                    .child("Active")
                    .into_any_element()
            } else {
                div()
                    .flex_shrink_0()
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_high)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.muted)
                    .child("Use")
                    .into_any_element()
            })
            .into_any_element()
    }
}
