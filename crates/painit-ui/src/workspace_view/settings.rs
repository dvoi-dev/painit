use super::hotkeys::HotkeyRecordMode;
use super::*;

impl WorkspaceView {
    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_tab = self.settings_tab;
        let mut nav = div()
            .flex()
            .flex_col()
            .h_full()
            .flex_shrink_0()
            .w(px(220.0))
            .bg(theme.panel)
            .border_r_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(18.0))
                    .pt(px(18.0))
                    .pb(px(14.0))
                    .text_size(px(18.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Settings"),
            );
        let mut nav_list = div()
            .id("settings-nav")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .px(px(10.0))
            .pb(px(12.0))
            .gap(px(2.0));
        for tab in SettingsTab::ALL {
            let active = active_tab == tab;
            let mut item = div()
                .id(SharedString::from(format!("settings-tab-{}", tab.label())))
                .relative()
                .w_full()
                .h(px(32.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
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
                .child(tab.label());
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
        nav = nav.child(nav_list);
        let body = match self.settings_tab {
            SettingsTab::General => self.render_general_settings(cx),
            SettingsTab::Appearance => self.render_appearance_settings(cx),
            SettingsTab::Editor => self.render_editor_settings(cx),
            SettingsTab::Files => self.render_files_settings(cx),
            SettingsTab::Hotkeys => self.render_hotkey_settings(cx),
            SettingsTab::CorePlugins => self.render_core_plugin_settings(cx),
            SettingsTab::CommunityPlugins => self.render_community_plugins(cx),
            SettingsTab::DailyNotes => self.render_text_settings(&SettingText::DAILY, cx),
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
            .bg(theme.surface_high)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .flex_shrink_0()
                    .px(px(28.0))
                    .pt(px(22.0))
                    .pb(px(16.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.outline)
                                    .child("Settings"),
                            )
                            .child(
                                div()
                                    .text_size(px(20.0))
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
                    )
                    .child(
                        div()
                            .id("settings-close")
                            .size(px(28.0))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS_S))
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover))
                            .on_click(cx.listener(Self::close_settings_clicked))
                            .child(icon(IconName::X, 16.0, theme.muted)),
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
                    .px(px(28.0))
                    .py(px(14.0))
                    .gap(px(6.0))
                    .child(body),
            );
        self.style_modal_card(div().id("settings-card"), 860.0)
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

    pub(super) fn render_about_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let version = painit_core::AppMetadata::current().version();
        let mut pane = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(self.settings_text_row("Application", painit_core::APP_NAME))
            .child(self.settings_text_row("Version", version));
        let (status_text, status_color) = match &self.update_state {
            UpdateState::Idle => (
                "Check GitHub Releases for a newer painit version.".to_owned(),
                theme.muted,
            ),
            UpdateState::Checking => ("Checking for updates…".to_owned(), theme.muted),
            UpdateState::UpToDate { latest } => (
                format!("painit {latest} is the newest release."),
                theme.foreground,
            ),
            UpdateState::Available(info) => (
                format!(
                    "painit {} is available; this window runs {}.",
                    info.latest_version, info.current_version
                ),
                theme.foreground,
            ),
            UpdateState::Installing { version } => (
                format!("Downloading and installing painit {version}…"),
                theme.muted,
            ),
            UpdateState::Installed { version, target } => (
                format!("painit {version} is installed at {target}. Restart to use it."),
                theme.foreground,
            ),
            UpdateState::Failed { message } => (format!("Update failed: {message}"), theme.danger),
        };
        pane = pane.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .pt(px(14.0))
                .px(px(4.0))
                .text_size(px(FONT_UI_SMALL))
                .text_color(status_color)
                .child(status_text),
        );
        if let UpdateState::Available(info) = &self.update_state
            && !info.notes.trim().is_empty()
        {
            pane = pane.child(
                div()
                    .id("about-update-notes")
                    .w_full()
                    .min_w(px(0.0))
                    .mt(px(10.0))
                    .max_h(px(200.0))
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.panel_alt)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(info.notes.clone()),
            );
        }
        let mut actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .mt(px(14.0))
            .px(px(4.0));
        match &self.update_state {
            UpdateState::Installed { .. } => {
                actions = actions.child(self.styled_button(
                    "update-restart",
                    "Restart painit",
                    ButtonTone::Primary,
                    cx.listener(|this, _event, _window, cx| this.restart_after_update(cx)),
                ));
            }
            UpdateState::Available(info) => {
                let label = SharedString::from(format!("Install painit {}", info.latest_version));
                actions = actions
                    .child(self.styled_button(
                        "update-install",
                        label,
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| this.install_update(cx)),
                    ))
                    .child(self.action_button(
                        "update-check",
                        "Check again",
                        cx.listener(|this, _event, _window, cx| this.check_for_updates(cx)),
                    ));
            }
            UpdateState::Idle | UpdateState::UpToDate { .. } | UpdateState::Failed { .. } => {
                actions = actions.child(self.action_button(
                    "update-check",
                    "Check for updates",
                    cx.listener(|this, _event, _window, cx| this.check_for_updates(cx)),
                ));
            }
            UpdateState::Checking | UpdateState::Installing { .. } => {}
        }
        pane.child(actions).into_any_element()
    }

    pub(super) fn render_general_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let vault = self
            .session
            .vault()
            .map_or_else(|| "No vault".to_owned(), |vault| vault.name().to_owned());
        let root = self
            .session
            .vault_root()
            .map_or_else(String::new, |root| root.display().to_string());
        let mut rows = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
        rows = rows
            .child(self.settings_text_row("Vault", &vault))
            .child(self.settings_text_row("Location", &root))
            .child(self.settings_text_row("Notes", &self.session.note_paths().len().to_string()))
            .child(self.settings_text_row(
                "Open tabs",
                &self.session.workspace().tab_count().to_string(),
            ));
        for toggle in AppToggle::GENERAL {
            rows = rows.child(self.settings_toggle_row(toggle, cx));
        }
        rows = rows.child(
            div()
                .min_w(px(0.0))
                .px(px(4.0))
                .pb(px(6.0))
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.muted)
                .child(
                    "Allow local `painit search`, backlinks, frontmatter, Bases, and MCP queries while the window is open.",
                ),
        );
        let mut diagnostics = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
        for diagnostic in self
            .session
            .vault_settings()
            .map_or_else(Vec::new, |settings| settings.diagnostics.clone())
        {
            diagnostics = diagnostics.child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic),
            );
        }
        rows.child(diagnostics).into_any_element()
    }

    pub(super) fn render_editor_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut pane = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
        for toggle in AppToggle::EDITOR {
            pane = pane.child(self.settings_toggle_row(toggle, cx));
        }
        pane = pane
            .child(self.settings_choice_row(AppChoice::DefaultViewMode, cx))
            .child(self.settings_choice_row(AppChoice::PropertiesInDocument, cx))
            .child(self.render_tab_size_settings(cx));
        pane.into_any_element()
    }

    pub(super) fn render_files_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });
        let mut pane = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
        for toggle in AppToggle::FILES {
            pane = pane.child(self.settings_toggle_row(toggle, cx));
        }
        for choice in AppChoice::FILES {
            pane = pane.child(self.settings_choice_row(choice, cx));
        }
        pane = pane.child(self.render_text_settings(&SettingText::FILES, cx));
        pane.child(self.settings_text_row(
            "Excluded files",
            &format!("{} rule(s)", app.ignore_filters().len()),
        ))
        .into_any_element()
    }

    pub(super) fn render_text_settings(
        &self,
        fields: &[SettingText],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(settings) = self.session.vault_settings() else {
            return div()
                .min_w(px(0.0))
                .text_size(px(FONT_UI_SMALLER))
                .text_color(self.theme.muted)
                .child("Open a vault to change settings")
                .into_any_element();
        };
        let mut pane = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
        for field in fields {
            let value = field.value(settings);
            let field = *field;
            pane = pane.child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(8.0))
                    .px(px(4.0))
                    .border_b_1()
                    .border_color(self.theme.divider)
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(self.theme.muted)
                            .child(field.label()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .text_right()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(self.theme.foreground)
                                    .child(if value.is_empty() {
                                        "(empty)".to_owned()
                                    } else {
                                        value
                                    }),
                            )
                            .child(div().flex_shrink_0().child(self.action_button(
                                SharedString::from(format!("setting-edit-{field:?}")),
                                "Edit",
                                cx.listener(move |this, _event, _window, cx| {
                                    this.overlay = Overlay::None;
                                    this.open_dialog(DialogMode::SettingText(field), cx);
                                }),
                            ))),
                    ),
            );
        }
        pane.into_any_element()
    }

    pub(super) fn render_recovery_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let config = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::file_recovery)
            .unwrap_or_default();
        let theme = self.theme;
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(8.0))
                    .px(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.foreground)
                            .child(format!(
                                "Snapshot interval: {:.1} min",
                                config.interval_minutes()
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(self.action_button(
                                "recovery-interval-smaller",
                                "-",
                                cx.listener(|this, _event, _window, cx| {
                                    this.adjust_recovery(-1.0, 0, cx);
                                }),
                            ))
                            .child(self.action_button(
                                "recovery-interval-larger",
                                "+",
                                cx.listener(|this, _event, _window, cx| {
                                    this.adjust_recovery(1.0, 0, cx);
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(8.0))
                    .px(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.foreground)
                            .child(format!("History length: {} days", config.keep_days())),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .child(self.action_button(
                                "recovery-days-smaller",
                                "-",
                                cx.listener(|this, _event, _window, cx| {
                                    this.adjust_recovery(0.0, -1, cx);
                                }),
                            ))
                            .child(self.action_button(
                                "recovery-days-larger",
                                "+",
                                cx.listener(|this, _event, _window, cx| {
                                    this.adjust_recovery(0.0, 1, cx);
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .px(px(4.0))
                    .pt(px(4.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Snapshots are stored under .painit/recovery and pruned to this history length."),
            )
            .into_any_element()
    }

    pub(super) fn render_hotkey_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut list = div().w_full().min_w(px(0.0)).flex().flex_col();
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
        if customized > 0 {
            let label = if customized == 1 {
                "1 command customized".to_owned()
            } else {
                format!("{customized} commands customized")
            };
            list = list.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .pb(px(6.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(label),
                    )
                    .child(self.action_button(
                        "hotkeys-reset-all",
                        "Reset all",
                        cx.listener(|this, _event, _window, cx| {
                            this.reset_all_hotkeys(cx);
                        }),
                    )),
            );
        }
        for (index, (id, name, keys, custom)) in commands.into_iter().enumerate() {
            let recording = self
                .hotkey_recording
                .as_ref()
                .filter(|recording| recording.command_id.as_str() == id.as_str());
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
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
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
                                .gap(px(4.0))
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(RADIUS_S))
                                .bg(theme.surface_highest)
                                .border_1()
                                .border_color(theme.border)
                                .text_size(px(11.0))
                                .text_color(theme.foreground)
                                .child(key)
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "hotkey-remove-{id}-{binding_index}"
                                        )))
                                        .px(px(2.0))
                                        .rounded(px(2.0))
                                        .text_color(theme.muted)
                                        .cursor_pointer()
                                        .hover(|style| style.text_color(theme.danger))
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
                    .gap(px(6.0))
                    .child(badges)
                    .child(self.action_button(
                        SharedString::from(format!("hotkey-edit-{id}")),
                        "Edit",
                        cx.listener(move |this, _event, window, cx| {
                            this.start_hotkey_recording(
                                edit_id.clone(),
                                HotkeyRecordMode::Replace,
                                window,
                                cx,
                            );
                        }),
                    ))
                    .child(self.action_button(
                        SharedString::from(format!("hotkey-add-{id}")),
                        "Add",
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
                    controls = controls.child(self.action_button(
                        SharedString::from(format!("hotkey-reset-{id}")),
                        "Reset",
                        cx.listener(move |this, _event, _window, cx| {
                            this.reset_hotkey(&reset_id, cx);
                        }),
                    ));
                }
                controls.into_any_element()
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("hotkey-row-{index}")))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .py(px(6.0))
                    .px(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .child(right),
            );
        }
        list.into_any_element()
    }

    pub(super) fn render_core_plugin_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let settings = self
            .session
            .vault_settings()
            .and_then(|settings| settings.core_plugins.as_ref());
        let backlink_in_document = self
            .session
            .vault_settings()
            .is_some_and(|settings| settings.backlink().backlinks_in_document());
        let mut list = div().w_full().min_w(px(0.0)).flex().flex_col();
        for plugin in painit_core::settings::CORE_PLUGINS {
            let enabled =
                painit_core::settings::CorePlugins::is_enabled_or_default(settings, plugin);
            let id = plugin.id;
            let row = div()
                .id(SharedString::from(format!("core-plugin-{id}")))
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .py(px(10.0))
                .px(px(4.0))
                .border_b_1()
                .border_color(theme.divider)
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
                                .text_size(px(FONT_UI_SMALL))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(plugin.name),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.muted)
                                .child(plugin.description),
                        ),
                )
                .child(self.render_toggle_switch(
                    SharedString::from(format!("core-plugin-toggle-{id}")),
                    OnOff::from(enabled),
                    cx.listener(move |this, _event, _window, cx| {
                        this.set_core_plugin(id, OnOff::from(!enabled), cx);
                    }),
                ));
            list = list.child(row);
            if id == "backlink" && enabled {
                list = list.child(
                    div()
                        .id("core-plugin-backlink-in-document")
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .py(px(8.0))
                        .pl(px(24.0))
                        .pr(px(4.0))
                        .border_b_1()
                        .border_color(theme.divider)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(FONT_UI_SMALLER))
                                        .text_color(theme.foreground)
                                        .child("Backlinks in document"),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_UI_SMALLER))
                                        .text_color(theme.muted)
                                        .child("Show backlinks at the bottom of notes."),
                                ),
                        )
                        .child(self.render_toggle_switch(
                            "core-plugin-backlink-in-document-toggle",
                            OnOff::from(backlink_in_document),
                            cx.listener(move |this, _event, _window, cx| {
                                this.set_backlinks_in_document(
                                    OnOff::from(!backlink_in_document),
                                    cx,
                                );
                            }),
                        )),
                );
            }
        }
        list.into_any_element()
    }

    pub(super) fn set_backlinks_in_document(&mut self, state: OnOff, cx: &mut Context<Self>) {
        let mut config = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::backlink)
            .unwrap_or_default();
        config.backlink_in_document = Some(state.is_on());
        match self.session.update_backlink_config(config) {
            Ok(()) => {
                self.status = if state.is_on() {
                    "Backlinks in document enabled".to_owned()
                } else {
                    "Backlinks in document disabled".to_owned()
                };
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn render_community_plugins(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut list = div()
            .id("plugin-list")
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(8.0));
        if self.session.plugins().plugins.is_empty() {
            list = list.child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No plugins discovered in the vault or user plugin directory."),
            );
        }
        for (index, plugin) in self.session.plugins().plugins.iter().enumerate() {
            let id = plugin.id.clone();
            let enabled = plugin.enabled;
            let toggle = if enabled {
                PluginToggle::Disable
            } else {
                PluginToggle::Enable
            };
            let mut row = div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(10.0))
                .rounded(px(RADIUS_M))
                .bg(if index == self.plugin_selection {
                    theme.secondary_container
                } else {
                    theme.panel_alt
                })
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(FONT_UI_SMALL))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(format!("{} {}", plugin.name, plugin.version)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(RADIUS_S))
                                .bg(theme.surface_highest)
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.muted)
                                .child(plugin.tier.label()),
                        )
                        .child(div().flex_1())
                        .child(div().flex_shrink_0().child(self.styled_button(
                            SharedString::from(format!("plugin-toggle-{}", id.as_str())),
                            if enabled { "Disable" } else { "Enable" },
                            if enabled {
                                ButtonTone::Active
                            } else {
                                ButtonTone::Secondary
                            },
                            cx.listener(move |this, _event, _window, cx| {
                                this.toggle_plugin(id.clone(), toggle, cx);
                            }),
                        ))),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(plugin.id.as_str().to_owned()),
                );
            if let Some(description) = &plugin.description {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(description.clone()),
                );
            }
            if !plugin.capabilities.is_empty() {
                let caps = plugin
                    .capabilities
                    .iter()
                    .map(painit_core::Capability::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.primary)
                        .child(format!("capabilities: {caps}")),
                );
            }
            for detail in &plugin.details {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(detail.clone()),
                );
            }
            for diagnostic in &plugin.diagnostics {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.danger)
                        .child(diagnostic.clone()),
                );
            }
            list = list.child(row);
        }
        let mut diagnostics = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
        for diagnostic in &self.session.plugins().diagnostics {
            diagnostics = diagnostics.child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone()),
            );
        }
        for diagnostic in &self.plugin_diagnostics {
            diagnostics = diagnostics.child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone()),
            );
        }
        for diagnostic in &self.watcher_diagnostics {
            diagnostics = diagnostics.child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone()),
            );
        }
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(list)
            .child(diagnostics)
            .into_any_element()
    }

    pub(super) fn settings_text_row(&self, label: &str, value: &str) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(8.0))
            .px(px(4.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .text_right()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.foreground)
                    .child(value.to_owned()),
            )
            .into_any_element()
    }

    pub(super) fn settings_toggle_row(
        &self,
        toggle: AppToggle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });
        let enabled = toggle.value(&app);
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(8.0))
            .px(px(4.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(toggle.label()),
            )
            .child(self.render_toggle_switch(
                SharedString::from(format!("setting-{toggle:?}")),
                OnOff::from(enabled),
                cx.listener(move |this, _event, _window, cx| {
                    this.set_app_toggle(toggle, cx);
                }),
            ))
            .into_any_element()
    }

    pub(super) fn settings_choice_row(
        &self,
        choice: AppChoice,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });
        let current = choice.value(&app);
        let mut buttons = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(4.0));
        for (value, label) in choice.options() {
            let value = *value;
            let active = current == value;
            buttons = buttons.child(
                div()
                    .id(SharedString::from(format!(
                        "setting-choice-{choice:?}-{value}"
                    )))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(if active {
                        theme.foreground
                    } else {
                        theme.muted
                    })
                    .bg(if active {
                        theme.secondary_container
                    } else {
                        theme.panel_alt
                    })
                    .cursor_pointer()
                    .when(!active, |btn| {
                        btn.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    })
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.set_app_choice(choice, value, cx);
                    }))
                    .child(*label),
            );
        }
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .py(px(8.0))
            .px(px(4.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(choice.label()),
            )
            .child(buttons)
            .into_any_element()
    }

    pub(super) fn render_tab_size_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });
        let size = app.tab_size.map_or(4, |size| size.clamp(1, 8));
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(8.0))
            .px(px(4.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(format!("Tab size: {size}")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .child(self.action_button(
                        "setting-tab-smaller",
                        "-",
                        cx.listener(|this, _event, _window, cx| {
                            this.adjust_tab_size(-1, cx);
                        }),
                    ))
                    .child(self.action_button(
                        "setting-tab-larger",
                        "+",
                        cx.listener(|this, _event, _window, cx| {
                            this.adjust_tab_size(1, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn set_app_toggle(&mut self, toggle: AppToggle, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        let enabled = !toggle.value(&app);
        toggle.set(&mut app, OnOff::from(enabled));
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                self.apply_app_settings(&app, cx);
                self.status = "Settings saved".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn set_app_choice(
        &mut self,
        choice: AppChoice,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        choice.set(&mut app, value);
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                self.apply_app_settings(&app, cx);
                self.status = "Settings saved".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn adjust_recovery(
        &mut self,
        interval_delta: f64,
        days_delta: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut config = settings.file_recovery();
        if interval_delta.abs() > f64::EPSILON {
            let next = (config.interval_minutes() + interval_delta).clamp(1.0, 120.0);
            config.interval_minutes = serde_json::Number::from_f64(next);
        }
        if days_delta != 0 {
            let next = if days_delta < 0 {
                config.keep_days().saturating_sub(days_delta.unsigned_abs())
            } else {
                config.keep_days().saturating_add(days_delta.unsigned_abs())
            }
            .clamp(1, 365);
            config.keep_days = Some(serde_json::Number::from(next));
        }
        settings.file_recovery = Some(config);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = "Settings saved".to_owned(),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn adjust_tab_size(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let current = settings.app.tab_size.map_or(4, |size| size.clamp(1, 8));
        let step = u8::try_from(delta.unsigned_abs().min(u32::from(u8::MAX))).unwrap_or(u8::MAX);
        let next = if delta < 0 {
            current.saturating_sub(step)
        } else {
            current.saturating_add(step)
        }
        .clamp(1, 8);
        if next == current {
            return;
        }
        let mut app = settings.app.clone();
        app.tab_size = Some(next);
        match self.session.update_app(app.clone()) {
            Ok(()) => self.apply_app_settings(&app, cx),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn apply_app_settings(
        &mut self,
        app: &painit_core::settings::AppConfig,
        cx: &mut Context<Self>,
    ) {
        let options = super::EditorOptions::from_app(Some(app));
        self.editor.update(cx, |area, cx| options.apply(area, cx));
        self.apply_editor_config_to_popouts(cx);
    }

    pub(super) fn set_core_plugin(&mut self, id: &str, state: OnOff, cx: &mut Context<Self>) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut map = match settings.core_plugins.take() {
            Some(painit_core::settings::CorePlugins::Map(map)) => map,
            Some(painit_core::settings::CorePlugins::List(list)) => {
                painit_core::settings::CORE_PLUGINS
                    .iter()
                    .map(|plugin| {
                        (
                            plugin.id.to_owned(),
                            list.iter().any(|enabled| enabled == plugin.id),
                        )
                    })
                    .collect()
            }
            None => painit_core::settings::CORE_PLUGINS
                .iter()
                .map(|plugin| (plugin.id.to_owned(), plugin.default_on))
                .collect(),
        };
        map.insert(id.to_owned(), state.is_on());
        settings.core_plugins = Some(painit_core::settings::CorePlugins::Map(map));
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = format!("Core plugin {id} updated"),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Renders the per-vault appearance controls.
    pub(super) fn render_appearance_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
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

        let mut theme_rows = div().w_full().min_w(px(0.0)).flex().flex_col();
        theme_rows = theme_rows.child(self.render_theme_row(
            "appearance-theme-default",
            "Default",
            "painit's monochrome dark palette",
            OnOff::from(active_theme.is_empty()),
            cx.listener(|this, _event, _window, cx| {
                this.select_theme(None, cx);
            }),
        ));
        for entry in self.session.vault_themes() {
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
                detail.push_str("CSS theme in .painit/themes/");
            }
            let display_name = entry.name.clone();
            let row_id = format!("appearance-theme-{}", entry.id);
            theme_rows = theme_rows.child(self.render_theme_row(
                row_id,
                &display_name,
                &detail,
                OnOff::from(selected),
                cx.listener(move |this, _event, _window, cx| {
                    this.select_theme(Some(&theme_id), cx);
                }),
            ));
        }
        let themes_section = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child("Themes"),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child("Installed in .painit/themes/"),
                            ),
                    )
                    .child(self.action_button(
                        "appearance-themes-rescan",
                        "Rescan",
                        cx.listener(|this, _event, _window, cx| {
                            this.rescan_themes(cx);
                        }),
                    )),
            )
            .child(div().px(px(6.0)).py(px(2.0)).child(theme_rows));

        let mut snippet_rows = div().w_full().min_w(px(0.0)).flex().flex_col();
        if self.session.css_snippets().is_empty() {
            snippet_rows = snippet_rows.child(
                div()
                    .px(px(10.0))
                    .py(px(12.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("No CSS snippets in .painit/snippets/"),
            );
        } else {
            for name in self.session.css_snippets() {
                let snippet = name.clone();
                let enabled = enabled_snippets.contains(name.as_str());
                let row = div()
                    .id(SharedString::from(format!("appearance-snippet-{snippet}")))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(10.0))
                    .px(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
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
                                    .child(format!(".painit/snippets/{snippet}.css")),
                            ),
                    )
                    .child(self.render_toggle_switch(
                        SharedString::from(format!("appearance-snippet-toggle-{snippet}")),
                        OnOff::from(enabled),
                        cx.listener(move |this, _event, _window, cx| {
                            this.set_css_snippet(&snippet, OnOff::from(!enabled), cx);
                        }),
                    ));
                snippet_rows = snippet_rows.child(row);
            }
        }
        let snippets_section = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child("CSS snippets"),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child("Custom properties from .painit/snippets/"),
                            ),
                    ),
            )
            .child(div().px(px(6.0)).py(px(2.0)).child(snippet_rows));

        let font_row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .p(px(10.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Appearance"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(format!("Base font size: {base:.0}px")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .child(self.action_button(
                        "appearance-font-smaller",
                        "A-",
                        cx.listener(|this, _event, _window, cx| {
                            this.adjust_base_font_size(-1, cx);
                        }),
                    ))
                    .child(self.action_button(
                        "appearance-font-larger",
                        "A+",
                        cx.listener(|this, _event, _window, cx| {
                            this.adjust_base_font_size(1, cx);
                        }),
                    )),
            );

        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(themes_section)
            .child(snippets_section)
            .child(font_row)
            .into_any_element()
    }

    /// Renders one selectable theme row.
    fn render_theme_row(
        &self,
        id: impl Into<ElementId>,
        name: &str,
        detail: &str,
        state: OnOff,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state.is_on();
        div()
            .id(id)
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(10.0))
            .px(px(4.0))
            .border_b_1()
            .border_color(theme.divider)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(handler)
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
                            .text_color(theme.foreground)
                            .when(active, |row| row.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(detail.to_owned()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(if active { theme.primary } else { theme.muted })
                    .child(if active { "Active" } else { "Use" }),
            )
            .into_any_element()
    }

    /// Selects a vault CSS theme, or the painit default for `None`.
    pub(super) fn select_theme(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change themes".to_owned();
            cx.notify();
            return;
        };
        let selected = id.unwrap_or("").trim().to_owned();
        let current = settings
            .appearance
            .css_theme
            .as_deref()
            .map(str::trim)
            .unwrap_or("");
        if current == selected {
            return;
        }
        let appearance = painit_core::AppearanceConfig {
            css_theme: Some(selected.clone()),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_theme_to_inputs(cx);
                self.status = if selected.is_empty() {
                    "Using the default painit theme".to_owned()
                } else {
                    format!("Theme set to {selected}")
                };
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }

    /// Enables or disables one CSS snippet from `.painit/snippets/`.
    pub(super) fn set_css_snippet(&mut self, name: &str, state: OnOff, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change CSS snippets".to_owned();
            cx.notify();
            return;
        };
        let mut enabled = settings
            .appearance
            .enabled_css_snippets
            .clone()
            .unwrap_or_default();
        if state.is_on() {
            if !enabled.iter().any(|entry| entry == name) {
                enabled.push(name.to_owned());
            }
        } else {
            enabled.retain(|entry| entry != name);
        }
        enabled.sort_by_key(|entry| entry.to_lowercase());
        let appearance = painit_core::AppearanceConfig {
            enabled_css_snippets: Some(enabled),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_theme_to_inputs(cx);
                self.status = if state.is_on() {
                    format!("Enabled CSS snippet {name}")
                } else {
                    format!("Disabled CSS snippet {name}")
                };
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }

    /// Rescans `.painit/themes/` and `.painit/snippets/` and applies changes.
    pub(super) fn rescan_themes(&mut self, cx: &mut Context<Self>) {
        self.session.refresh_vault_themes();
        self.theme = Theme::from_definition(self.session.theme());
        self.apply_theme_to_inputs(cx);
        let themes = self.session.vault_themes().len();
        let snippets = self.session.css_snippets().len();
        self.status = format!("Found {themes} themes and {snippets} CSS snippets");
        cx.notify();
    }

    /// Changes the vault base font size and writes `appearance.json`.
    pub(super) fn adjust_base_font_size(&mut self, delta: i32, cx: &mut Context<Self>) {
        const DEFAULT_BASE_FONT_SIZE: u32 = 16;
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change appearance settings".to_owned();
            cx.notify();
            return;
        };
        let current = settings
            .appearance
            .base_font_size
            .unwrap_or(DEFAULT_BASE_FONT_SIZE);
        let magnitude = delta.unsigned_abs();
        let next = if delta < 0 {
            current.saturating_sub(magnitude)
        } else {
            current.saturating_add(magnitude)
        }
        .clamp(10, 32);
        if next == current {
            return;
        }
        let appearance = painit_core::AppearanceConfig {
            base_font_size: Some(next),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                let base = f32::from(u16::try_from(next).unwrap_or(16));
                self.text_scale = base / FONT_TEXT;
                let editor = self.editor.clone();
                editor.update(cx, |area, cx| {
                    area.set_font_metrics(px(base), px(base * LINE_HEIGHT_NORMAL), cx);
                });
                self.apply_editor_config_to_popouts(cx);
                self.status = format!("Base font size set to {next}px");
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }
}
