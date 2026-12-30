//! Rows, cards and buttons shared by the settings pages.

use super::{
    AnyElement, App, AppChoice, AppToggle, ClickEvent, Context, DialogMode, ElementId,
    FONT_UI_SMALL, FONT_UI_SMALLER, FluentBuilder, IconName, InteractiveElement, IntoElement,
    OnOff, Overlay, ParentElement, RADIUS_M, RADIUS_S, Role, SettingText, SharedString,
    StatefulInteractiveElement, Styled, Window, WorkspaceView, div, icon, px,
};
use gpui::Hsla;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowEdge {
    Middle,
    Last,
}

impl RowEdge {
    pub(super) const fn has_divider(self) -> bool {
        matches!(self, Self::Middle)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ControlTone {
    Secondary,
    Subtle,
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
        AppToggle::Spellcheck => "Underline misspelled words and offer suggestions in the editor",
        AppToggle::CliAccess => {
            "Allow local `painit search`, backlinks, frontmatter, Bases, and MCP queries while the window is open."
        }
        AppToggle::CliWriteAccess => {
            "Allow local CLI and MCP tools to create, append to, and update notes and properties in this vault. Earlier text goes to local history first."
        }
        AppToggle::SettingsPopoutWindow => {
            "Open Settings in its own window instead of a modal over the workspace"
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
        SettingText::WeeklyFormat => "Moment pattern used for weekly note filenames",
        SettingText::WeeklyFolder => "Folder inside the vault where weekly notes are saved",
        SettingText::WeeklyTemplate => "Optional template note applied to new weekly notes",
        SettingText::MonthlyFormat => "Moment pattern used for monthly note filenames",
        SettingText::MonthlyFolder => "Folder inside the vault where monthly notes are saved",
        SettingText::MonthlyTemplate => "Optional template note applied to new monthly notes",
        SettingText::TemplatesFolder => "Folder whose notes appear in the template picker",
        SettingText::TemplatesDateFormat => "Format for {{date}} in a template, such as YYYY-MM-DD",
        SettingText::TemplatesTimeFormat => "Format for {{time}} in a template, such as HH:mm",
        SettingText::UniqueFormat => "Prefix pattern generated for unique notes",
        SettingText::UniqueFolder => "Folder inside the vault where unique notes are saved",
        SettingText::UniqueTemplate => "Optional template note applied to new unique notes",
        SettingText::NewNoteFolder => "Target folder when creating notes in a fixed location",
        SettingText::AttachmentFolder => "Folder where pasted and embedded attachments are stored",
        SettingText::AccentColor => "Hex color for buttons, toggles, links, and active indicators",
    }
}

pub(super) fn edge_for(index: usize, len: usize) -> RowEdge {
    if index.saturating_add(1) < len {
        RowEdge::Middle
    } else {
        RowEdge::Last
    }
}

impl WorkspaceView {
    pub(super) fn settings_text_edit_row(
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

    pub(super) fn settings_card(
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

    pub(super) fn settings_chip(&self, text: String, text_color: Hsla) -> AnyElement {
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

    pub(super) fn settings_control_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        tone: ControlTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let label: SharedString = label.into();
        let base = div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .focusable()
            .tab_stop(true)
            .focus_visible(crate::a11y::focus_ring(theme))
            .flex_shrink_0()
            .px(px(9.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALLER))
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_pointer()
            .on_click(handler)
            .child(label);
        match tone {
            ControlTone::Secondary => base
                .bg(theme.surface_high)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.foreground)
                .hover(|style| {
                    style
                        .bg(theme.surface_highest)
                        .border_color(theme.border_focus)
                        .text_color(theme.foreground)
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
    pub(super) fn settings_stepper_row(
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

    pub(super) fn settings_empty_state(&self, icon_name: IconName, message: &str) -> AnyElement {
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

    pub(super) fn settings_diagnostics_card(
        &self,
        title: &str,
        messages: Vec<String>,
    ) -> AnyElement {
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

    pub(super) fn settings_text_row(&self, label: &str, value: &str, edge: RowEdge) -> AnyElement {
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
                    .flex_shrink_0()
                    .text_size(px(FONT_UI_SMALL))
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
                    .text_size(px(FONT_UI_SMALL))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(value.to_owned()),
            )
            .into_any_element()
    }

    pub(super) fn settings_toggle_row(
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
                            .child(toggle_description(toggle)),
                    ),
            )
            .child(self.render_toggle_switch(
                SharedString::from(format!("setting-{toggle:?}")),
                toggle.label(),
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
                    .role(Role::RadioButton)
                    .aria_label(*label)
                    .aria_selected(active)
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(theme))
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
}
