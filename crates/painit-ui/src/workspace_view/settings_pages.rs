//! The General, Editor, Files & links, File recovery and About pages.

use super::settings_widgets::{ControlTone, RowEdge, edge_for};
use super::*;
use crate::theme::FONT_UI_MEDIUM;

impl WorkspaceView {
    pub(super) fn render_about_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let version = painit_core::AppMetadata::current().version();
        let hero_card = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(14.0))
            .px(px(16.0))
            .py(px(14.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .min_w(px(0.0))
                    .child(
                        div()
                            .size(px(40.0))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS_M))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(theme.border)
                            .child(icon(IconName::FileText, 19.0, theme.primary)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_MEDIUM))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(theme.foreground)
                                    .child(painit_core::APP_NAME),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child("Local-first Markdown note-taking workspace"),
                            ),
                    ),
            )
            .child(self.settings_chip(format!("v{version}"), theme.foreground));

        let info_card = self.settings_card(
            Some(("Application details", None, None)),
            vec![
                self.settings_text_row("Application", painit_core::APP_NAME, RowEdge::Middle),
                self.settings_text_row("Version", version, RowEdge::Last),
            ],
        );

        let (status_text, status_color, status_icon, banner_border) = match &self.update_state {
            UpdateState::Idle => (
                "Check GitHub Releases for a newer painit version.".to_owned(),
                theme.muted,
                IconName::Info,
                theme.border,
            ),
            UpdateState::Checking => (
                "Checking for updates…".to_owned(),
                theme.muted,
                IconName::Info,
                theme.border,
            ),
            UpdateState::UpToDate { latest } => (
                format!("painit {latest} is up to date."),
                theme.success,
                IconName::CheckCircle,
                theme.border,
            ),
            UpdateState::Available(info) => (
                format!(
                    "painit {} is available; this window runs {}.",
                    info.latest_version, info.current_version
                ),
                theme.primary,
                IconName::Sparkles,
                theme.outline,
            ),
            UpdateState::Installing { version } => (
                format!("Downloading and installing painit {version}…"),
                theme.muted,
                IconName::Info,
                theme.border,
            ),
            UpdateState::Installed { version, target } => (
                format!("painit {version} is installed at {target}. Restart to use it."),
                theme.success,
                IconName::CheckCircle,
                theme.success.opacity(0.45),
            ),
            UpdateState::Failed { message } => (
                format!("Update failed: {message}"),
                theme.danger,
                IconName::AlertCircle,
                theme.danger.opacity(0.45),
            ),
        };

        let mut actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0));
        let mut has_actions = true;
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
                    .child(self.settings_control_button(
                        "update-check",
                        "Check again",
                        ControlTone::Secondary,
                        cx.listener(|this, _event, _window, cx| this.check_for_updates(cx)),
                    ));
            }
            UpdateState::Idle | UpdateState::UpToDate { .. } | UpdateState::Failed { .. } => {
                actions = actions.child(self.settings_control_button(
                    "update-check",
                    "Check for updates",
                    ControlTone::Secondary,
                    cx.listener(|this, _event, _window, cx| this.check_for_updates(cx)),
                ));
            }
            UpdateState::Checking | UpdateState::Installing { .. } => {
                has_actions = false;
            }
        }

        let mut update_card = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(14.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(banner_border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(10.0))
                    .child(div().pt(px(1.0)).flex_shrink_0().child(icon(
                        status_icon,
                        16.0,
                        status_color,
                    )))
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
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child("Updates"),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(match self.update_state {
                                        UpdateState::Failed { .. } => theme.danger,
                                        UpdateState::UpToDate { .. }
                                        | UpdateState::Available(_)
                                        | UpdateState::Installed { .. } => theme.foreground,
                                        UpdateState::Idle
                                        | UpdateState::Checking
                                        | UpdateState::Installing { .. } => theme.muted,
                                    })
                                    .child(status_text),
                            ),
                    ),
            );
        if let UpdateState::Available(info) = &self.update_state
            && !info.notes.trim().is_empty()
        {
            update_card = update_card.child(
                div()
                    .id("about-update-notes")
                    .w_full()
                    .min_w(px(0.0))
                    .max_h(px(200.0))
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(info.notes.clone()),
            );
        }
        if has_actions {
            update_card = update_card.child(actions);
        }

        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(hero_card)
            .child(info_card)
            .child(update_card)
            .into_any_element()
    }

    pub(super) fn render_general_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let vault = self
            .session
            .vault()
            .map_or_else(|| "No vault".to_owned(), |vault| vault.name().to_owned());
        let root = self
            .session
            .vault_root()
            .map_or_else(|| "—".to_owned(), |root| root.display().to_string());
        let vault_card = self.settings_card(
            Some(("Vault", Some("Current workspace metadata"), None)),
            vec![
                self.settings_text_row("Name", &vault, RowEdge::Middle),
                self.settings_text_row("Location", &root, RowEdge::Middle),
                self.settings_text_row(
                    "Notes",
                    &self.session.note_paths().len().to_string(),
                    RowEdge::Middle,
                ),
                self.settings_text_row(
                    "Open tabs",
                    &self.session.workspace().tab_count().to_string(),
                    RowEdge::Last,
                ),
            ],
        );

        let integration_rows = AppToggle::GENERAL
            .iter()
            .enumerate()
            .map(|(index, &toggle)| {
                self.settings_toggle_row(toggle, edge_for(index, AppToggle::GENERAL.len()), cx)
            })
            .collect();
        let integration_card = self.settings_card(
            Some((
                "Integration",
                Some("Local automation and query access"),
                None,
            )),
            integration_rows,
        );

        let window_rows = AppToggle::WINDOW
            .iter()
            .enumerate()
            .map(|(index, &toggle)| {
                self.settings_toggle_row(toggle, edge_for(index, AppToggle::WINDOW.len()), cx)
            })
            .collect();
        let window_card = self.settings_card(
            Some(("Window", Some("How settings open"), None)),
            window_rows,
        );

        let diagnostics = self
            .session
            .vault_settings()
            .map_or_else(Vec::new, |settings| settings.diagnostics.clone());
        let mut pane = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(vault_card)
            .child(integration_card)
            .child(window_card);
        if !diagnostics.is_empty() {
            pane = pane.child(self.settings_diagnostics_card("Vault diagnostics", diagnostics));
        }
        pane.into_any_element()
    }

    pub(super) fn render_editor_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        const DISPLAY_TOGGLES: [AppToggle; 8] = [
            AppToggle::LivePreview,
            AppToggle::ShowInlineTitle,
            AppToggle::ReadableLineLength,
            AppToggle::ShowLineNumber,
            AppToggle::ShowIndentGuide,
            AppToggle::StrictLineBreaks,
            AppToggle::RightToLeft,
            AppToggle::FocusNewTab,
        ];
        const EDITING_TOGGLES: [AppToggle; 5] = [
            AppToggle::AutoPairBrackets,
            AppToggle::AutoPairMarkdown,
            AppToggle::SmartIndentList,
            AppToggle::FormatOnSave,
            AppToggle::VimMode,
        ];
        const FOLDING_TOGGLES: [AppToggle; 2] = [AppToggle::FoldHeading, AppToggle::FoldIndent];

        let mode_card = self.settings_card(
            Some(("View defaults", None, None)),
            vec![
                self.settings_choice_row(AppChoice::DefaultViewMode, RowEdge::Middle, cx),
                self.settings_choice_row(AppChoice::PropertiesInDocument, RowEdge::Middle, cx),
                self.render_tab_size_settings(RowEdge::Last, cx),
            ],
        );

        let display_card = self.settings_card(
            Some(("Display & layout", None, None)),
            DISPLAY_TOGGLES
                .iter()
                .enumerate()
                .map(|(index, &toggle)| {
                    self.settings_toggle_row(toggle, edge_for(index, DISPLAY_TOGGLES.len()), cx)
                })
                .collect(),
        );

        let editing_card = self.settings_card(
            Some(("Behavior & input", None, None)),
            EDITING_TOGGLES
                .iter()
                .enumerate()
                .map(|(index, &toggle)| {
                    self.settings_toggle_row(toggle, edge_for(index, EDITING_TOGGLES.len()), cx)
                })
                .collect(),
        );

        let folding_card = self.settings_card(
            Some(("Folding", None, None)),
            FOLDING_TOGGLES
                .iter()
                .enumerate()
                .map(|(index, &toggle)| {
                    self.settings_toggle_row(toggle, edge_for(index, FOLDING_TOGGLES.len()), cx)
                })
                .collect(),
        );
        let spellcheck_card = self.render_spellcheck_settings(cx);

        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(mode_card)
            .child(display_card)
            .child(editing_card)
            .child(folding_card)
            .child(spellcheck_card)
            .into_any_element()
    }

    fn render_spellcheck_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let rescan = self.settings_control_button(
            "spellcheck-rescan",
            "Rescan",
            ControlTone::Subtle,
            cx.listener(|this, _event, _window, cx| this.rescan_spellcheck(cx)),
        );
        self.settings_card(
            Some((
                "Spellcheck",
                Some("Hunspell dictionaries and custom words"),
                Some(rescan),
            )),
            vec![
                self.settings_toggle_row(AppToggle::Spellcheck, RowEdge::Middle, cx),
                self.render_spellcheck_languages_row(cx),
                self.render_spellcheck_custom_words_row(cx),
            ],
        )
    }

    fn render_spellcheck_languages_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut chips = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.0));
        for dictionary in &self.spellcheck.available {
            let active = self.spellcheck.selected.contains(&dictionary.id);
            let id = dictionary.id.clone();
            chips = chips.child(
                div()
                    .id(SharedString::from(format!(
                        "spellcheck-language-{}",
                        dictionary.id
                    )))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(if active {
                        theme.outline.opacity(0.6)
                    } else {
                        theme.border
                    })
                    .bg(if active {
                        theme.secondary_container
                    } else {
                        theme.surface_lowest
                    })
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(if active {
                        gpui::FontWeight::SEMIBOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .text_color(if active { theme.primary } else { theme.muted })
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.set_spellcheck_language(&id, !active, cx);
                    }))
                    .child(dictionary.name.clone()),
            );
        }
        let (status, status_color) = if self.spellcheck.loading {
            ("Scanning for dictionaries…".to_owned(), theme.muted)
        } else if let Some(error) = &self.spellcheck.error {
            (error.clone(), theme.danger)
        } else if self.spellcheck.available.is_empty() {
            (
                "No Hunspell dictionaries found. Install one in ~/.local/share/hunspell or /usr/share/hunspell.".to_owned(),
                theme.muted,
            )
        } else {
            (String::new(), theme.muted)
        };
        let mut right = div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.0))
            .max_w(px(360.0))
            .child(chips);
        if !status.is_empty() {
            right = right.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(status_color)
                    .child(status),
            );
        }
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
                            .child("Languages"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("Dictionaries used for spellcheck; pick one or more"),
                    ),
            )
            .child(right)
            .into_any_element()
    }

    fn render_spellcheck_custom_words_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let count = self
            .session
            .vault_settings()
            .map_or(0, |settings| settings.app.spellcheck_words().len());
        let mut right = div().flex().flex_row().items_center().gap(px(8.0)).child(
            div()
                .text_size(px(FONT_UI_SMALLER))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(format!(
                    "{count} {}",
                    if count == 1 { "word" } else { "words" }
                )),
        );
        if count > 0 {
            right = right.child(self.settings_control_button(
                "spellcheck-clear-words",
                "Clear",
                ControlTone::Subtle,
                cx.listener(|this, _event, _window, cx| this.clear_spellcheck_words(cx)),
            ));
        }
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
                            .child("Custom words"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("Words added from the editor's right-click menu"),
                    ),
            )
            .child(right)
            .into_any_element()
    }

    pub(super) fn render_files_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });

        let rule_count = app.ignore_filters().len();
        let rule_label = if rule_count == 1 {
            "1 rule".to_owned()
        } else {
            format!("{rule_count} rules")
        };
        let files_card = self.settings_card(
            Some(("Files & deletion", None, None)),
            vec![
                self.settings_toggle_row(AppToggle::PromptDelete, RowEdge::Middle, cx),
                self.settings_toggle_row(AppToggle::ShowUnsupportedFiles, RowEdge::Middle, cx),
                self.settings_choice_row(AppChoice::TrashOption, RowEdge::Middle, cx),
                self.settings_text_row("Excluded files", &rule_label, RowEdge::Last),
            ],
        );

        let mut link_rows = vec![
            self.settings_toggle_row(AppToggle::AlwaysUpdateLinks, RowEdge::Middle, cx),
            self.settings_toggle_row(AppToggle::UseMarkdownLinks, RowEdge::Middle, cx),
            self.settings_choice_row(AppChoice::NewLinkFormat, RowEdge::Middle, cx),
            self.settings_choice_row(
                AppChoice::NewFileLocation,
                if self.session.vault_settings().is_some() {
                    RowEdge::Middle
                } else {
                    RowEdge::Last
                },
                cx,
            ),
        ];
        if let Some(settings) = self.session.vault_settings() {
            for (index, &field) in SettingText::FILES.iter().enumerate() {
                link_rows.push(self.settings_text_edit_row(
                    field,
                    field.value(settings),
                    edge_for(index, SettingText::FILES.len()),
                    cx,
                ));
            }
        }
        let links_card = self.settings_card(Some(("Links & folders", None, None)), link_rows);

        let mut pane = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(files_card)
            .child(links_card);
        if self.session.vault_settings().is_none() {
            pane = pane.child(self.settings_empty_state(
                IconName::Folder,
                "Open a vault to configure custom note and attachment folders.",
            ));
        }
        pane.into_any_element()
    }

    pub(super) fn render_text_settings(
        &self,
        fields: &[SettingText],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_text_settings_card("Configuration", None, fields, cx)
    }

    pub(super) fn render_text_settings_card(
        &self,
        title: &str,
        subtitle: Option<&str>,
        fields: &[SettingText],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(settings) = self.session.vault_settings() else {
            return self.settings_empty_state(IconName::Folder, "Open a vault to change settings");
        };
        let rows = fields
            .iter()
            .enumerate()
            .map(|(index, &field)| {
                self.settings_text_edit_row(
                    field,
                    field.value(settings),
                    edge_for(index, fields.len()),
                    cx,
                )
            })
            .collect();
        self.settings_card(Some((title, subtitle, None)), rows)
    }

    pub(super) fn render_daily_notes_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.session.vault_settings().is_none() {
            return self.settings_empty_state(IconName::Folder, "Open a vault to change settings");
        }
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.render_text_settings_card(
                "Daily notes",
                Some("Folder, format, and template for daily notes"),
                &SettingText::DAILY,
                cx,
            ))
            .child(self.render_text_settings_card(
                "Weekly notes",
                Some("Folder, format, and template for weekly periodic notes"),
                &SettingText::WEEKLY,
                cx,
            ))
            .child(self.render_text_settings_card(
                "Monthly notes",
                Some("Folder, format, and template for monthly periodic notes"),
                &SettingText::MONTHLY,
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn render_recovery_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let config = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::file_recovery)
            .unwrap_or_default();
        let theme = self.theme;
        let card = self.settings_card(
            Some((
                "Snapshots",
                Some("Automatic local history stored in this vault"),
                None,
            )),
            vec![
                self.settings_stepper_row(
                    "Snapshot interval",
                    "How often modified notes are snapshotted",
                    format!("{:.1} min", config.interval_minutes()),
                    "recovery-interval-smaller",
                    "-",
                    cx.listener(|this, _event, _window, cx| {
                        this.adjust_recovery(-1.0, 0, cx);
                    }),
                    "recovery-interval-larger",
                    "+",
                    cx.listener(|this, _event, _window, cx| {
                        this.adjust_recovery(1.0, 0, cx);
                    }),
                    RowEdge::Middle,
                ),
                self.settings_stepper_row(
                    "History length",
                    "How long snapshots are retained before pruning",
                    format!("{} days", config.keep_days()),
                    "recovery-days-smaller",
                    "-",
                    cx.listener(|this, _event, _window, cx| {
                        this.adjust_recovery(0.0, -1, cx);
                    }),
                    "recovery-days-larger",
                    "+",
                    cx.listener(|this, _event, _window, cx| {
                        this.adjust_recovery(0.0, 1, cx);
                    }),
                    RowEdge::Last,
                ),
            ],
        );
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(card)
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.panel)
                    .border_1()
                    .border_color(theme.border)
                    .child(icon(IconName::Info, 14.0, theme.outline))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(
                                "Snapshots are stored under .painit/recovery and pruned to this history length.",
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_tab_size_settings(&self, edge: RowEdge, cx: &mut Context<Self>) -> AnyElement {
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });
        let size = app.tab_size.map_or(4, |size| size.clamp(1, 8));
        self.settings_stepper_row(
            "Tab size",
            "Number of spaces per indentation level",
            format!("{size} sp"),
            "setting-tab-smaller",
            "-",
            cx.listener(|this, _event, _window, cx| {
                this.adjust_tab_size(-1, cx);
            }),
            "setting-tab-larger",
            "+",
            cx.listener(|this, _event, _window, cx| {
                this.adjust_tab_size(1, cx);
            }),
            edge,
        )
    }
}
