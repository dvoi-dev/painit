use gpui::Hsla;
use painit_core::Capability;

use super::hotkeys::HotkeyRecordMode;
use super::*;
use crate::backend::PluginSummary;
use crate::theme::FONT_UI_MEDIUM;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowEdge {
    Middle,
    Last,
}

impl RowEdge {
    const fn has_divider(self) -> bool {
        matches!(self, Self::Middle)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlTone {
    Secondary,
    Subtle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavSection {
    Options,
    Plugins,
    PluginOptions,
    Application,
}

impl NavSection {
    const ALL: [Self; 4] = [
        Self::Options,
        Self::Plugins,
        Self::PluginOptions,
        Self::Application,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Options => "OPTIONS",
            Self::Plugins => "PLUGINS",
            Self::PluginOptions => "PLUGIN OPTIONS",
            Self::Application => "APPLICATION",
        }
    }

    const fn tabs(self) -> &'static [SettingsTab] {
        match self {
            Self::Options => &[
                SettingsTab::General,
                SettingsTab::Appearance,
                SettingsTab::Editor,
                SettingsTab::Files,
                SettingsTab::Hotkeys,
            ],
            Self::Plugins => &[SettingsTab::CorePlugins, SettingsTab::CommunityPlugins],
            Self::PluginOptions => &[
                SettingsTab::DailyNotes,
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
        SettingsTab::CorePlugins => IconName::Puzzle,
        SettingsTab::CommunityPlugins => IconName::LayoutGrid,
        SettingsTab::DailyNotes => IconName::Calendar,
        SettingsTab::UniqueNotes => IconName::Sparkles,
        SettingsTab::FileRecovery => IconName::Save,
        SettingsTab::About => IconName::Info,
    }
}

const fn toggle_description(toggle: AppToggle) -> &'static str {
    match toggle {
        AppToggle::AutoPairBrackets => "Automatically insert matching closing brackets and quotes",
        AppToggle::AutoPairMarkdown => "Automatically close Markdown delimiters like bold and code",
        AppToggle::SmartIndentList => "Continue and align list markers when pressing Enter",
        AppToggle::VimMode => "Enable modal Vim key bindings in the editor",
        AppToggle::ShowInlineTitle => "Display the note filename as an editable title at the top",
        AppToggle::ReadableLineLength => "Limit line width for comfortable reading and writing",
        AppToggle::StrictLineBreaks => "Follow standard Markdown rules for single line breaks",
        AppToggle::FoldHeading => "Allow collapsing and expanding sections under headings",
        AppToggle::FoldIndent => "Allow collapsing indented blocks and nested lists",
        AppToggle::ShowLineNumber => "Show line numbers in the editor gutter",
        AppToggle::ShowIndentGuide => "Draw subtle vertical guides for indented lines",
        AppToggle::RightToLeft => "Use right-to-left text direction inside notes",
        AppToggle::LivePreview => "Render formatted Markdown inline while editing",
        AppToggle::FocusNewTab => "Switch focus to newly created tabs immediately",
        AppToggle::PromptDelete => "Ask for confirmation before deleting files or folders",
        AppToggle::AlwaysUpdateLinks => "Update internal wikilinks automatically on rename or move",
        AppToggle::UseMarkdownLinks => "Insert standard Markdown links instead of wikilinks",
        AppToggle::ShowUnsupportedFiles => "Show non-Markdown files in the file explorer",
        AppToggle::FormatOnSave => "Apply Markdown formatting when saving a note",
        AppToggle::CliAccess => {
            "Allow local `painit search`, backlinks, frontmatter, Bases, and MCP queries while the window is open."
        }
    }
}

const fn choice_description(choice: AppChoice) -> &'static str {
    match choice {
        AppChoice::DefaultViewMode => "Initial mode when opening a note",
        AppChoice::PropertiesInDocument => "How YAML frontmatter is shown at the top of notes",
        AppChoice::NewFileLocation => "Where newly created notes are placed",
        AppChoice::TrashOption => "What happens when you delete a note",
        AppChoice::NewLinkFormat => "Path format used when generating internal links",
    }
}

const fn setting_text_description(field: SettingText) -> &'static str {
    match field {
        SettingText::DailyFormat => "Chrono date pattern used for daily note filenames",
        SettingText::DailyFolder => "Folder inside the vault where daily notes are saved",
        SettingText::DailyTemplate => "Optional template note applied to new daily notes",
        SettingText::UniqueFormat => "Prefix pattern generated for unique notes",
        SettingText::UniqueFolder => "Folder inside the vault where unique notes are saved",
        SettingText::UniqueTemplate => "Optional template note applied to new unique notes",
        SettingText::NewNoteFolder => "Target folder when creating notes in a fixed location",
        SettingText::AttachmentFolder => "Folder where pasted and embedded attachments are stored",
        SettingText::AccentColor => "Hex color for buttons, toggles, links, and active indicators",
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

fn edge_for(index: usize, len: usize) -> RowEdge {
    if index.saturating_add(1) < len {
        RowEdge::Middle
    } else {
        RowEdge::Last
    }
}

impl WorkspaceView {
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
                    .text_size(px(10.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child(section.label()),
            );
            for &tab in section.tabs() {
                let active = active_tab == tab;
                let tab_icon = settings_tab_icon(tab);
                let mut item = div()
                    .id(SharedString::from(format!("settings-tab-{}", tab.label())))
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
                            .w(px(2.5))
                            .rounded(px(2.0))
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
                format!("painit {latest} is the newest release."),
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
            .child(integration_card);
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
            .into_any_element()
    }

    pub(super) fn render_files_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });

        let files_card = self.settings_card(
            Some(("Files & deletion", None, None)),
            vec![
                self.settings_toggle_row(AppToggle::PromptDelete, RowEdge::Middle, cx),
                self.settings_toggle_row(AppToggle::ShowUnsupportedFiles, RowEdge::Middle, cx),
                self.settings_choice_row(AppChoice::TrashOption, RowEdge::Middle, cx),
                self.settings_text_row(
                    "Excluded files",
                    &format!("{} rule(s)", app.ignore_filters().len()),
                    RowEdge::Last,
                ),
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
        self.settings_card(Some(("Configuration", None, None)), rows)
    }

    fn settings_text_edit_row(
        &self,
        field: SettingText,
        value: String,
        edge: RowEdge,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let is_empty = value.is_empty();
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
                            .child(field.label()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(setting_text_description(field)),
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
                            .max_w(px(220.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(theme.border)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(if is_empty {
                                theme.faint
                            } else {
                                theme.foreground
                            })
                            .child(if is_empty {
                                "(empty)".to_owned()
                            } else {
                                value
                            }),
                    )
                    .child(self.settings_control_button(
                        SharedString::from(format!("setting-edit-{field:?}")),
                        "Edit",
                        ControlTone::Secondary,
                        cx.listener(move |this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.open_dialog(DialogMode::SettingText(field), cx);
                        }),
                    )),
            )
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
        let plugins = painit_core::settings::CORE_PLUGINS;
        let mut rows = Vec::with_capacity(plugins.len().saturating_add(1));
        for (index, plugin) in plugins.iter().enumerate() {
            let enabled =
                painit_core::settings::CorePlugins::is_enabled_or_default(settings, plugin);
            let id = plugin.id;
            let show_backlink_sub = id == "backlink" && enabled;
            let row_edge = if show_backlink_sub {
                RowEdge::Middle
            } else {
                edge_for(index, plugins.len())
            };
            rows.push(
                div()
                    .id(SharedString::from(format!("core-plugin-{id}")))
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
                    .when(row_edge.has_divider(), |row| {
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
                    ))
                    .into_any_element(),
            );
            if show_backlink_sub {
                let sub_edge = edge_for(index, plugins.len());
                rows.push(
                    div()
                        .id("core-plugin-backlink-in-document")
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .py(px(9.0))
                        .pl(px(28.0))
                        .pr(px(14.0))
                        .bg(theme.panel)
                        .hover(|style| style.bg(theme.hover))
                        .when(sub_edge.has_divider(), |row| {
                            row.border_b_1().border_color(theme.divider)
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .flex_1()
                                .min_w(px(0.0))
                                .child(
                                    div()
                                        .w(px(2.0))
                                        .h(px(26.0))
                                        .flex_shrink_0()
                                        .rounded(px(1.0))
                                        .bg(theme.border),
                                )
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
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .child("Backlinks in document"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(FONT_UI_SMALLER))
                                                .text_color(theme.muted)
                                                .child("Show backlinks at the bottom of notes."),
                                        ),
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
                        ))
                        .into_any_element(),
                );
            }
        }
        self.settings_card(
            Some((
                "Built-in plugins",
                Some("Enable or disable core workspace features"),
                None,
            )),
            rows,
        )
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
            .gap(px(10.0));
        if self.session.plugins().plugins.is_empty() {
            list = list.child(self.settings_empty_state(
                IconName::Puzzle,
                "No plugins discovered in the vault or user plugin directory.",
            ));
        }
        for (index, plugin) in self.session.plugins().plugins.iter().enumerate() {
            let id = plugin.id.clone();
            let enabled = plugin.enabled;
            let selected = index == self.plugin_selection;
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
                .gap(px(6.0))
                .p(px(12.0))
                .rounded(px(RADIUS_M))
                .bg(if selected {
                    theme.secondary_container
                } else {
                    theme.panel_alt
                })
                .border_1()
                .border_color(if selected {
                    theme.outline
                } else {
                    theme.border
                })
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
                                .size(px(26.0))
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .rounded(px(RADIUS_S))
                                .bg(theme.surface_lowest)
                                .border_1()
                                .border_color(theme.border)
                                .child(icon(
                                    IconName::Puzzle,
                                    13.0,
                                    if enabled {
                                        theme.primary
                                    } else {
                                        theme.outline
                                    },
                                )),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(FONT_UI_SMALL))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(plugin.name.clone()),
                        )
                        .child(self.settings_chip(format!("v{}", plugin.version), theme.muted))
                        .child(self.settings_chip(plugin.tier.label().to_owned(), theme.foreground))
                        .child(div().flex_1())
                        .when(plugin.needs_permission, |header| {
                            let id = id.clone();
                            header.child(div().flex_shrink_0().child(self.styled_button(
                                SharedString::from(format!("plugin-off-{}", id.as_str())),
                                "Turn off",
                                ButtonTone::Secondary,
                                cx.listener(move |this, _event, _window, cx| {
                                    this.toggle_plugin(id.clone(), PluginToggle::Disable, cx);
                                }),
                            )))
                        })
                        .child(div().flex_shrink_0().child(self.styled_button(
                            SharedString::from(format!("plugin-toggle-{}", id.as_str())),
                            match (enabled, plugin.needs_permission) {
                                (true, _) => "Disable",
                                (false, true) => "Allow",
                                (false, false) => "Enable",
                            },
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
                        .text_size(px(11.0))
                        .text_color(theme.faint)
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
            if plugin.tier == PluginTier::Wasm && !enabled {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.foreground)
                        .child(plugin_consent(plugin)),
                );
            }
            if !plugin.capabilities.is_empty() {
                let mut cap_row = div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.0))
                    .pt(px(2.0));
                for capability in plugin.capabilities.iter() {
                    cap_row = cap_row
                        .child(self.settings_chip(capability.as_str().to_owned(), theme.muted));
                }
                row = row.child(cap_row);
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
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(6.0))
                        .min_w(px(0.0))
                        .pt(px(2.0))
                        .child(div().pt(px(2.0)).flex_shrink_0().child(icon(
                            IconName::AlertCircle,
                            12.0,
                            theme.danger,
                        )))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.danger)
                                .child(diagnostic.clone()),
                        ),
                );
            }
            list = list.child(row);
        }

        let mut diagnostics = Vec::new();
        diagnostics.extend(self.session.plugins().diagnostics.iter().cloned());
        diagnostics.extend(self.plugin_diagnostics.iter().cloned());
        diagnostics.extend(self.watcher_diagnostics.iter().map(ToString::to_string));

        let mut pane = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(list);
        if !diagnostics.is_empty() {
            pane = pane.child(self.settings_diagnostics_card("Plugin diagnostics", diagnostics));
        }
        pane.into_any_element()
    }

    fn settings_card(
        &self,
        header: Option<(&str, Option<&str>, Option<AnyElement>)>,
        rows: Vec<AnyElement>,
    ) -> AnyElement {
        let theme = self.theme;
        let mut card = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden();
        if let Some((title, subtitle, action)) = header {
            let mut title_block = div().flex().flex_col().min_w(px(0.0)).gap(px(2.0)).child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(title.to_owned()),
            );
            if let Some(subtitle) = subtitle {
                title_block = title_block.child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(subtitle.to_owned()),
                );
            }
            let mut header_row = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(10.0))
                .bg(theme.panel)
                .border_b_1()
                .border_color(theme.divider)
                .child(title_block);
            if let Some(action) = action {
                header_row = header_row.child(div().flex_shrink_0().child(action));
            }
            card = card.child(header_row);
        }
        for row in rows {
            card = card.child(row);
        }
        card.into_any_element()
    }

    fn settings_chip(&self, text: String, text_color: Hsla) -> AnyElement {
        let theme = self.theme;
        div()
            .flex_shrink_0()
            .px(px(6.0))
            .py(px(1.5))
            .rounded(px(RADIUS_S))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
            .text_size(px(11.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(text_color)
            .child(text)
            .into_any_element()
    }

    fn settings_control_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        tone: ControlTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let base = div()
            .id(id)
            .flex_shrink_0()
            .px(px(9.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALLER))
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_pointer()
            .on_click(handler)
            .child(label.into());
        match tone {
            ControlTone::Secondary => base
                .bg(theme.surface_high)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.foreground)
                .hover(|style| {
                    style
                        .bg(theme.secondary_container)
                        .border_color(theme.outline)
                }),
            ControlTone::Subtle => base
                .text_color(theme.muted)
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground)),
        }
        .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "renders a single reusable segmented stepper row with distinct minus/plus IDs and handlers"
    )]
    fn settings_stepper_row(
        &self,
        label: &str,
        description: &str,
        value_label: String,
        dec_id: &'static str,
        dec_label: &'static str,
        on_dec: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        inc_id: &'static str,
        inc_label: &'static str,
        on_inc: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        edge: RowEdge,
    ) -> AnyElement {
        let theme = self.theme;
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
                            .child(label.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(description.to_owned()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .child(
                        div()
                            .id(dec_id)
                            .min_w(px(28.0))
                            .h(px(26.0))
                            .px(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_r_1()
                            .border_color(theme.border)
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover))
                            .on_click(on_dec)
                            .child(dec_label),
                    )
                    .child(
                        div()
                            .min_w(px(58.0))
                            .px(px(10.0))
                            .text_center()
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.primary)
                            .child(value_label),
                    )
                    .child(
                        div()
                            .id(inc_id)
                            .min_w(px(28.0))
                            .h(px(26.0))
                            .px(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_l_1()
                            .border_color(theme.border)
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover))
                            .on_click(on_inc)
                            .child(inc_label),
                    ),
            )
            .into_any_element()
    }

    fn settings_empty_state(&self, icon_name: IconName, message: &str) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .px(px(14.0))
            .py(px(14.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(icon(icon_name, 16.0, theme.outline))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(message.to_owned()),
            )
            .into_any_element()
    }

    fn settings_diagnostics_card(&self, title: &str, messages: Vec<String>) -> AnyElement {
        let theme = self.theme;
        let mut list = div().flex().flex_col().gap(px(4.0));
        for message in messages {
            list = list.child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(message),
            );
        }
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(12.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.danger.opacity(0.45))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon(IconName::AlertCircle, 14.0, theme.danger))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.danger)
                            .child(title.to_owned()),
                    ),
            )
            .child(list)
            .into_any_element()
    }

    fn settings_text_row(&self, label: &str, value: &str, edge: RowEdge) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(10.0))
            .px(px(14.0))
            .when(edge.has_divider(), |row| {
                row.border_b_1().border_color(theme.divider)
            })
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
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_right()
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(value.to_owned()),
            )
            .into_any_element()
    }

    fn settings_toggle_row(
        &self,
        toggle: AppToggle,
        edge: RowEdge,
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
            .py(px(10.0))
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
                            .child(toggle_description(toggle)),
                    ),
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

    fn settings_choice_row(
        &self,
        choice: AppChoice,
        edge: RowEdge,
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
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(3.0))
            .p(px(3.0))
            .rounded(px(RADIUS_S + 2.0))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border);
        for (value, label) in choice.options() {
            let value = *value;
            let active = current == value;
            buttons = buttons.child(
                div()
                    .id(SharedString::from(format!(
                        "setting-choice-{choice:?}-{value}"
                    )))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(if active {
                        theme.outline.opacity(0.6)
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
                    .bg(if active {
                        theme.secondary_container
                    } else {
                        theme.surface_lowest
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
            .gap(px(8.0))
            .py(px(11.0))
            .px(px(14.0))
            .when(edge.has_divider(), |row| {
                row.border_b_1().border_color(theme.divider)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(choice.label()),
                    )
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(choice_description(choice)),
                    ),
            )
            .child(buttons)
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
                detail.push_str("CSS theme in .painit/themes/");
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
                Some("Installed in .painit/themes/"),
                Some(self.settings_control_button(
                    "appearance-themes-rescan",
                    "Rescan",
                    ControlTone::Secondary,
                    cx.listener(|this, _event, _window, cx| {
                        this.rescan_themes(cx);
                    }),
                )),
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
                            .child("No CSS snippets in .painit/snippets/"),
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
                        .py(px(10.0))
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
                                        .child(format!(".painit/snippets/{snippet}.css")),
                                ),
                        )
                        .child(self.render_toggle_switch(
                            SharedString::from(format!("appearance-snippet-toggle-{snippet}")),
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
            Some((
                "CSS snippets",
                Some("Custom properties from .painit/snippets/"),
                None,
            )),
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
            .child(typography_section)
            .into_any_element()
    }

    /// Renders the accent color presets and custom hex controls.
    fn render_accent_color_section(
        &self,
        active_accent: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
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
                            .child("Saved as accentColor in .painit/appearance.json"),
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
                        .w(px(2.5))
                        .rounded(px(2.0))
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

    /// Sets a custom accent colour override (`None` restores the theme default).
    pub(super) fn set_accent_color(&mut self, value: Option<&str>, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change accent color".to_owned();
            cx.notify();
            return;
        };
        let normalized = match value.map(str::trim).filter(|raw| !raw.is_empty()) {
            None => String::new(),
            Some(raw) => match crate::theme::normalize_hex_color(raw) {
                Some(hex) => hex,
                None => {
                    self.status = "Accent color must be a hex color like #3B82F6".to_owned();
                    cx.notify();
                    return;
                }
            },
        };
        let current = settings
            .appearance
            .accent_color
            .as_deref()
            .and_then(crate::theme::normalize_hex_color)
            .unwrap_or_default();
        if current == normalized {
            return;
        }
        let appearance = painit_core::AppearanceConfig {
            accent_color: Some(normalized.clone()),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_theme_to_inputs(cx);
                self.status = if normalized.is_empty() {
                    "Using the theme's default accent color".to_owned()
                } else {
                    format!("Accent color set to {normalized}")
                };
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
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

/// What the user agrees to by starting a plugin that runs code.
fn plugin_consent(plugin: &PluginSummary) -> String {
    let mut text = if plugin.needs_permission {
        "This vault wants to run this plugin. It is new or changed, and it stays off until you allow it."
    } else {
        "This plugin runs code."
    }
    .to_owned();
    let rights: Vec<&str> = plugin
        .capabilities
        .iter()
        .map(|capability| match capability {
            Capability::VaultRead => "read notes",
            Capability::VaultWrite => "change notes",
            Capability::IndexQuery => "search notes",
            Capability::CommandsRegister => "add commands",
            Capability::UiPanel => "show a panel",
            Capability::MarkdownTransform => "change how Markdown is shown",
            Capability::KeymapOverride => "change shortcuts",
        })
        .collect();
    if !rights.is_empty() {
        text.push_str(" It may ");
        text.push_str(&rights.join(", "));
        text.push('.');
    }
    text
}
