//! The settings the Settings window offers, with their labels and stored values.

use super::*;
use painit_core::canvas::options::{
    CanvasConfig, CardLabels, ModDrag, Options, SnapTarget, WheelBehavior,
};

/// Settings navigation tabs that map to `.painit` configuration painit models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsTab {
    General,
    Appearance,
    Editor,
    Files,
    Hotkeys,
    Keychain,
    CorePlugins,
    CommunityPlugins,
    Callouts,
    Backlinks,
    CommandPalette,
    QuickSwitcher,
    Canvas,
    DailyNotes,
    Templates,
    UniqueNotes,
    FileRecovery,
    About,
}

impl SettingsTab {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Files => "Files & links",
            Self::Hotkeys => "Hotkeys",
            Self::Keychain => "Keychain",
            Self::CorePlugins => "Core plugins",
            Self::CommunityPlugins => "Community plugins",
            Self::Callouts => "Callouts",
            Self::Backlinks => "Backlinks",
            Self::CommandPalette => "Command palette",
            Self::QuickSwitcher => "Quick switcher",
            Self::Canvas => "Canvas",
            Self::DailyNotes => "Daily notes",
            Self::Templates => "Templates",
            Self::UniqueNotes => "Unique note creator",
            Self::FileRecovery => "File recovery",
            Self::About => "About",
        }
    }

    pub(super) const fn description(self) -> &'static str {
        match self {
            Self::General => "Vault information and diagnostics",
            Self::Appearance => "Reading and editor appearance",
            Self::Editor => "Editing, Live Preview, and Vim",
            Self::Files => "Files, links, and attachments",
            Self::Hotkeys => "Record, reset, or remove command shortcuts",
            Self::Keychain => "Secrets that plugins can use",
            Self::CorePlugins => "Built-in features you can turn on or off",
            Self::CommunityPlugins => "Plugins discovered in this vault and user plugin folder",
            Self::Callouts => "Custom callout types, palettes, and fallback style",
            Self::Backlinks => "How backlinks are shown in notes",
            Self::CommandPalette => "Commands pinned to the top of the palette",
            Self::QuickSwitcher => "What the quick switcher lists and creates",
            Self::Canvas => "Canvas card, snapping, and pointer behavior",
            Self::DailyNotes => "Where daily notes live and how they are named",
            Self::Templates => "Where templates live and how dates and times are formatted",
            Self::UniqueNotes => "Unique note prefixes and folders",
            Self::FileRecovery => "Local snapshot interval and history",
            Self::About => "Version and application updates",
        }
    }
}

/// Boolean `switcher.json` settings rendered by the Quick switcher tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SwitcherToggle {
    ExistingOnly,
    Attachments,
    AllFileTypes,
}

impl SwitcherToggle {
    pub(super) const ALL: [Self; 3] = [Self::ExistingOnly, Self::Attachments, Self::AllFileTypes];

    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::ExistingOnly => "existing-only",
            Self::Attachments => "attachments",
            Self::AllFileTypes => "all-file-types",
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::ExistingOnly => "Show existing only",
            Self::Attachments => "Show attachments",
            Self::AllFileTypes => "Show all file types",
        }
    }

    pub(super) const fn description(self) -> &'static str {
        match self {
            Self::ExistingOnly => {
                "List only files that already exist, hiding unresolved link targets."
            }
            Self::Attachments => {
                "List non-Markdown files such as canvases, PDFs, images, and audio."
            }
            Self::AllFileTypes => {
                "Also list attachment types outside the common note, PDF, image, audio, and video kinds."
            }
        }
    }

    pub(super) fn value(self, config: &painit_core::settings::SwitcherConfig) -> bool {
        match self {
            Self::ExistingOnly => config.show_existing_only(),
            Self::Attachments => config.show_attachments(),
            Self::AllFileTypes => config.show_all_file_types(),
        }
    }

    pub(super) fn set(self, config: &mut painit_core::settings::SwitcherConfig, state: OnOff) {
        match self {
            Self::ExistingOnly => config.show_existing_only = Some(state.is_on()),
            Self::Attachments => config.show_attachments = Some(state.is_on()),
            Self::AllFileTypes => config.show_all_file_types = Some(state.is_on()),
        }
    }
}

/// Boolean `canvas.json` settings rendered by the Canvas tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CanvasToggle {
    Grid,
    Objects,
}

impl CanvasToggle {
    pub(super) const ALL: [Self; 2] = [Self::Grid, Self::Objects];

    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::Grid => "snap-grid",
            Self::Objects => "snap-objects",
        }
    }

    pub(super) const fn target(self) -> SnapTarget {
        match self {
            Self::Grid => SnapTarget::Grid,
            Self::Objects => SnapTarget::Objects,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Grid => "Snap to grid",
            Self::Objects => "Snap to objects",
        }
    }

    pub(super) const fn description(self) -> &'static str {
        match self {
            Self::Grid => "Snap cards to the canvas grid while moving or resizing them.",
            Self::Objects => "Snap cards to other cards' edges and centres.",
        }
    }

    pub(super) fn value(self, config: &CanvasConfig) -> bool {
        let options = Options::from_config(config);
        match self {
            Self::Grid => options.snap_to_grid,
            Self::Objects => options.snap_to_objects,
        }
    }

    pub(super) fn set(self, config: &mut CanvasConfig, state: OnOff) {
        if self.value(config) != state.is_on() {
            *config = config.toggled(self.target());
        }
    }
}

const CANVAS_CARD_LABELS: [(&str, &str); 3] = [
    ("always", "Always"),
    ("hover", "On hover"),
    ("never", "Never"),
];
const CANVAS_MOD_DRAG: [(&str, &str); 6] = [
    ("menu", "Show menu"),
    ("card", "Add card"),
    ("note", "Add note from vault"),
    ("media", "Add media from vault"),
    ("webpage", "Add web page"),
    ("group", "Create group"),
];

/// Choice settings in `canvas.json` rendered by the Canvas tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CanvasChoice {
    Wheel,
    CardLabels,
    ModDrag,
}

impl CanvasChoice {
    pub(super) const ALL: [Self; 3] = [Self::Wheel, Self::CardLabels, Self::ModDrag];

    pub(super) const fn prev_id(self) -> &'static str {
        match self {
            Self::Wheel => "canvas-wheel-previous",
            Self::CardLabels => "canvas-card-labels-previous",
            Self::ModDrag => "canvas-mod-drag-previous",
        }
    }

    pub(super) const fn next_id(self) -> &'static str {
        match self {
            Self::Wheel => "canvas-wheel-next",
            Self::CardLabels => "canvas-card-labels-next",
            Self::ModDrag => "canvas-mod-drag-next",
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Wheel => "Default mouse wheel behavior",
            Self::CardLabels => "Show card names",
            Self::ModDrag => "Default Ctrl + Drag behavior",
        }
    }

    pub(super) const fn description(self) -> &'static str {
        match self {
            Self::Wheel => "What a plain scroll does on a canvas; Ctrl or Cmd swaps pan and zoom.",
            Self::CardLabels => "When a file or link card's name is drawn.",
            Self::ModDrag => {
                "What dragging a rectangle on the canvas background with Ctrl or Cmd does."
            }
        }
    }

    pub(super) fn value_label(self, config: &CanvasConfig) -> &'static str {
        let options = Options::from_config(config);
        match self {
            Self::Wheel => match options.wheel {
                WheelBehavior::Pan => "Pan",
                WheelBehavior::Zoom => "Zoom",
            },
            Self::CardLabels => CANVAS_CARD_LABELS
                .get(card_labels_index(options.card_labels))
                .map_or("Always", |(_, label)| *label),
            Self::ModDrag => CANVAS_MOD_DRAG
                .get(mod_drag_index(options.mod_drag))
                .map_or("Show menu", |(_, label)| *label),
        }
    }

    pub(super) fn step(self, config: &mut CanvasConfig, direction: i32) {
        let options = Options::from_config(config);
        match self {
            Self::Wheel => {
                let current = usize::from(options.wheel == WheelBehavior::Zoom);
                let next = if step_index(current, 2, direction) == 0 {
                    WheelBehavior::Pan
                } else {
                    WheelBehavior::Zoom
                };
                config.default_wheel_behavior = Some(next.file_value().to_owned());
            }
            Self::CardLabels => {
                let next = step_index(card_labels_index(options.card_labels), 3, direction);
                config.card_label_visibility = CANVAS_CARD_LABELS
                    .get(next)
                    .map(|(value, _)| (*value).to_owned());
            }
            Self::ModDrag => {
                let next = step_index(mod_drag_index(options.mod_drag), 6, direction);
                config.default_mod_drag_behavior = CANVAS_MOD_DRAG
                    .get(next)
                    .map(|(value, _)| (*value).to_owned());
            }
        }
    }
}

const fn card_labels_index(labels: CardLabels) -> usize {
    match labels {
        CardLabels::Always => 0,
        CardLabels::Hover => 1,
        CardLabels::Never => 2,
    }
}

const fn mod_drag_index(drag: ModDrag) -> usize {
    match drag {
        ModDrag::Menu => 0,
        ModDrag::Card => 1,
        ModDrag::Note => 2,
        ModDrag::Media => 3,
        ModDrag::Webpage => 4,
        ModDrag::Group => 5,
    }
}

fn step_index(current: usize, len: usize, direction: i32) -> usize {
    match direction.cmp(&0) {
        std::cmp::Ordering::Less => current
            .checked_sub(1)
            .unwrap_or_else(|| len.saturating_sub(1)),
        std::cmp::Ordering::Greater => {
            let next = current.saturating_add(1);
            if next >= len { 0 } else { next }
        }
        std::cmp::Ordering::Equal => current,
    }
}

/// Boolean `app.json` settings rendered by the Editor and Files tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppToggle {
    AutoPairBrackets,
    AutoPairMarkdown,
    SmartIndentList,
    VimMode,
    ShowInlineTitle,
    ReadableLineLength,
    StrictLineBreaks,
    FoldHeading,
    FoldIndent,
    ShowLineNumber,
    ShowIndentGuide,
    RightToLeft,
    LivePreview,
    FocusNewTab,
    PromptDelete,
    AlwaysUpdateLinks,
    UseMarkdownLinks,
    ShowUnsupportedFiles,
    FormatOnSave,
    Spellcheck,
    CliAccess,
    CliWriteAccess,
    SettingsPopoutWindow,
}

impl AppToggle {
    pub(super) const GENERAL: [Self; 2] = [Self::CliAccess, Self::CliWriteAccess];
    pub(super) const WINDOW: [Self; 1] = [Self::SettingsPopoutWindow];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::AutoPairBrackets => "Auto pair brackets",
            Self::AutoPairMarkdown => "Auto pair Markdown syntax",
            Self::SmartIndentList => "Smart indent lists",
            Self::VimMode => "Vim key bindings",
            Self::ShowInlineTitle => "Show inline title",
            Self::ReadableLineLength => "Readable line length",
            Self::StrictLineBreaks => "Strict line breaks",
            Self::FoldHeading => "Fold headings",
            Self::FoldIndent => "Fold indented lines",
            Self::ShowLineNumber => "Show line numbers",
            Self::ShowIndentGuide => "Show indentation guides",
            Self::RightToLeft => "Right-to-left text direction",
            Self::LivePreview => "Live Preview",
            Self::FocusNewTab => "Focus new tabs",
            Self::PromptDelete => "Confirm before deleting",
            Self::AlwaysUpdateLinks => "Update links on rename",
            Self::UseMarkdownLinks => "Use Markdown links",
            Self::ShowUnsupportedFiles => "Show unsupported files",
            Self::FormatOnSave => "Format on save",
            Self::Spellcheck => "Spellcheck",
            Self::CliAccess => "Local CLI and MCP access",
            Self::CliWriteAccess => "Local CLI and MCP writes",
            Self::SettingsPopoutWindow => "Open settings in a new window",
        }
    }

    pub(super) fn value(self, app: &painit_core::settings::AppConfig) -> bool {
        match self {
            Self::AutoPairBrackets => app.auto_pair_brackets.unwrap_or(true),
            Self::AutoPairMarkdown => app.auto_pair_markdown.unwrap_or(true),
            Self::SmartIndentList => app.smart_indent_list.unwrap_or(true),
            Self::VimMode => app.vim_mode.unwrap_or(false),
            Self::ShowInlineTitle => app.show_inline_title.unwrap_or(false),
            Self::ReadableLineLength => app.readable_line_length.unwrap_or(true),
            Self::StrictLineBreaks => app.strict_line_breaks.unwrap_or(true),
            Self::FoldHeading => app.fold_heading.unwrap_or(true),
            Self::FoldIndent => app.fold_indent.unwrap_or(true),
            Self::ShowLineNumber => app.show_line_number.unwrap_or(false),
            Self::ShowIndentGuide => app.show_indent_guide.unwrap_or(true),
            Self::RightToLeft => app.right_to_left.unwrap_or(false),
            Self::LivePreview => app.live_preview.unwrap_or(true),
            Self::FocusNewTab => app.focus_new_tab.unwrap_or(true),
            Self::PromptDelete => app.prompt_delete.unwrap_or(true),
            Self::AlwaysUpdateLinks => app.updates_links(),
            Self::UseMarkdownLinks => app.use_markdown_links.unwrap_or(false),
            Self::ShowUnsupportedFiles => app.show_unsupported_files.unwrap_or(false),
            Self::FormatOnSave => app.format_on_save.unwrap_or(false),
            Self::Spellcheck => app.spellcheck_enabled(),
            Self::CliAccess => app.cli_access_enabled(),
            Self::CliWriteAccess => app.cli_write_access_enabled(),
            Self::SettingsPopoutWindow => app.settings_popout_window.unwrap_or(false),
        }
    }

    pub(super) fn set(self, app: &mut painit_core::settings::AppConfig, state: OnOff) {
        let enabled = state.is_on();
        match self {
            Self::AutoPairBrackets => app.auto_pair_brackets = Some(enabled),
            Self::AutoPairMarkdown => app.auto_pair_markdown = Some(enabled),
            Self::SmartIndentList => app.smart_indent_list = Some(enabled),
            Self::VimMode => app.vim_mode = Some(enabled),
            Self::ShowInlineTitle => app.show_inline_title = Some(enabled),
            Self::ReadableLineLength => app.readable_line_length = Some(enabled),
            Self::StrictLineBreaks => app.strict_line_breaks = Some(enabled),
            Self::FoldHeading => app.fold_heading = Some(enabled),
            Self::FoldIndent => app.fold_indent = Some(enabled),
            Self::ShowLineNumber => app.show_line_number = Some(enabled),
            Self::ShowIndentGuide => app.show_indent_guide = Some(enabled),
            Self::RightToLeft => app.right_to_left = Some(enabled),
            Self::LivePreview => app.live_preview = Some(enabled),
            Self::FocusNewTab => app.focus_new_tab = Some(enabled),
            Self::PromptDelete => app.prompt_delete = Some(enabled),
            Self::AlwaysUpdateLinks => app.always_update_links = Some(enabled),
            Self::UseMarkdownLinks => app.use_markdown_links = Some(enabled),
            Self::ShowUnsupportedFiles => app.show_unsupported_files = Some(enabled),
            Self::FormatOnSave => app.format_on_save = Some(enabled),
            Self::Spellcheck => app.spellcheck = Some(enabled),
            Self::CliAccess => app.cli_enabled = Some(enabled),
            Self::CliWriteAccess => app.cli_write_enabled = Some(enabled),
            Self::SettingsPopoutWindow => app.settings_popout_window = Some(enabled),
        }
    }
}

/// String-valued `app.json` settings rendered as radio choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppChoice {
    DefaultViewMode,
    PropertiesInDocument,
    NewFileLocation,
    TrashOption,
    NewLinkFormat,
}

impl AppChoice {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::DefaultViewMode => "Default view",
            Self::PropertiesInDocument => "Properties in document",
            Self::NewFileLocation => "Default location for new notes",
            Self::TrashOption => "Deleted files",
            Self::NewLinkFormat => "New link format",
        }
    }

    pub(super) const fn options(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::DefaultViewMode => &[("source", "Editing view"), ("preview", "Reading view")],
            Self::PropertiesInDocument => &[
                ("hidden", "Hidden"),
                ("visible", "Visible"),
                ("source", "Source"),
            ],
            Self::NewFileLocation => &[
                ("root", "Vault root"),
                ("current", "Same folder as current file"),
                ("folder", "In the folder specified below"),
            ],
            Self::TrashOption => &[
                ("system", "Move to system trash"),
                ("local", "Move to vault trash"),
                ("none", "Permanently delete"),
            ],
            Self::NewLinkFormat => &[
                ("shortest", "Shortest path when possible"),
                ("relative", "Relative path to file"),
                ("absolute", "Absolute path in vault"),
            ],
        }
    }

    pub(super) fn value(self, app: &painit_core::settings::AppConfig) -> &'static str {
        let configured = match self {
            Self::DefaultViewMode => app.default_view_mode.as_deref(),
            Self::PropertiesInDocument => app.properties_in_document.as_deref(),
            Self::NewFileLocation => app.new_file_location.as_deref(),
            Self::TrashOption => app.trash_option.as_deref(),
            Self::NewLinkFormat => app.new_link_format.as_deref(),
        };
        configured
            .and_then(|value| {
                self.options()
                    .iter()
                    .find(|(key, _)| *key == value)
                    .map(|(key, _)| *key)
            })
            .or_else(|| self.options().first().map(|(key, _)| *key))
            .unwrap_or_default()
    }

    pub(super) fn set(self, app: &mut painit_core::settings::AppConfig, value: &str) {
        match self {
            Self::DefaultViewMode => app.default_view_mode = Some(value.to_owned()),
            Self::PropertiesInDocument => app.properties_in_document = Some(value.to_owned()),
            Self::NewFileLocation => app.new_file_location = Some(value.to_owned()),
            Self::TrashOption => app.trash_option = Some(value.to_owned()),
            Self::NewLinkFormat => app.new_link_format = Some(value.to_owned()),
        }
    }
}

/// A text-valued plugin setting edited through the shared dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingText {
    DailyFormat,
    DailyFolder,
    DailyTemplate,
    WeeklyFormat,
    WeeklyFolder,
    WeeklyTemplate,
    MonthlyFormat,
    MonthlyFolder,
    MonthlyTemplate,
    TemplatesFolder,
    TemplatesDateFormat,
    TemplatesTimeFormat,
    UniqueFormat,
    UniqueFolder,
    UniqueTemplate,
    NewNoteFolder,
    AttachmentFolder,
    AccentColor,
}

impl SettingText {
    pub(super) const DAILY: [Self; 3] = [Self::DailyFormat, Self::DailyFolder, Self::DailyTemplate];
    pub(super) const WEEKLY: [Self; 3] =
        [Self::WeeklyFormat, Self::WeeklyFolder, Self::WeeklyTemplate];
    pub(super) const MONTHLY: [Self; 3] = [
        Self::MonthlyFormat,
        Self::MonthlyFolder,
        Self::MonthlyTemplate,
    ];
    pub(super) const TEMPLATES: [Self; 3] = [
        Self::TemplatesFolder,
        Self::TemplatesDateFormat,
        Self::TemplatesTimeFormat,
    ];
    pub(super) const UNIQUE: [Self; 3] =
        [Self::UniqueFormat, Self::UniqueFolder, Self::UniqueTemplate];
    pub(super) const FILES: [Self; 2] = [Self::NewNoteFolder, Self::AttachmentFolder];
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::DailyFormat | Self::TemplatesDateFormat => "Date format",
            Self::WeeklyFormat => "Weekly date format",
            Self::MonthlyFormat => "Monthly date format",
            Self::TemplatesFolder => "Template folder location",
            Self::TemplatesTimeFormat => "Time format",
            Self::DailyFolder | Self::UniqueFolder => "New file location",
            Self::WeeklyFolder => "Weekly note folder",
            Self::MonthlyFolder => "Monthly note folder",
            Self::UniqueFormat => "Unique prefix format",
            Self::DailyTemplate | Self::UniqueTemplate => "Template file location",
            Self::WeeklyTemplate => "Weekly note template",
            Self::MonthlyTemplate => "Monthly note template",
            Self::NewNoteFolder => "New note folder",
            Self::AttachmentFolder => "Attachment folder",
            Self::AccentColor => "Accent color",
        }
    }

    pub(super) fn value(self, settings: &crate::backend::VaultSettings) -> String {
        match self {
            Self::DailyFormat => settings.daily_notes().format().to_owned(),
            Self::DailyFolder => settings.daily_notes().folder().to_owned(),
            Self::DailyTemplate => settings.daily_notes().template().to_owned(),
            Self::WeeklyFormat => settings
                .daily_notes()
                .periodic_format(Period::Weekly)
                .to_owned(),
            Self::WeeklyFolder => settings
                .daily_notes()
                .periodic_folder(Period::Weekly)
                .to_owned(),
            Self::WeeklyTemplate => settings
                .daily_notes()
                .periodic_template(Period::Weekly)
                .to_owned(),
            Self::MonthlyFormat => settings
                .daily_notes()
                .periodic_format(Period::Monthly)
                .to_owned(),
            Self::MonthlyFolder => settings
                .daily_notes()
                .periodic_folder(Period::Monthly)
                .to_owned(),
            Self::MonthlyTemplate => settings
                .daily_notes()
                .periodic_template(Period::Monthly)
                .to_owned(),
            Self::TemplatesFolder => settings.templates().folder().to_owned(),
            Self::TemplatesDateFormat => settings.templates().date_format().to_owned(),
            Self::TemplatesTimeFormat => settings.templates().time_format().to_owned(),
            Self::UniqueFormat => settings.zk_prefixer().format().to_owned(),
            Self::UniqueFolder => settings.zk_prefixer().folder().to_owned(),
            Self::UniqueTemplate => settings.zk_prefixer().template().to_owned(),
            Self::NewNoteFolder => settings
                .app
                .new_file_folder_path
                .clone()
                .unwrap_or_default(),
            Self::AttachmentFolder => settings
                .app
                .attachment_folder_path
                .clone()
                .unwrap_or_default(),
            Self::AccentColor => settings.appearance.accent_color.clone().unwrap_or_default(),
        }
    }

    pub(super) fn apply(self, settings: &mut crate::backend::VaultSettings, value: String) {
        match self {
            Self::DailyFormat => {
                let mut config = settings.daily_notes();
                config.format = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::DailyFolder => {
                let mut config = settings.daily_notes();
                config.folder = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::DailyTemplate => {
                let mut config = settings.daily_notes();
                config.template = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::WeeklyFormat => {
                let mut config = settings.daily_notes();
                config
                    .weekly
                    .get_or_insert_with(painit_core::settings::PeriodicNoteConfig::default)
                    .format = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::WeeklyFolder => {
                let mut config = settings.daily_notes();
                config
                    .weekly
                    .get_or_insert_with(painit_core::settings::PeriodicNoteConfig::default)
                    .folder = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::WeeklyTemplate => {
                let mut config = settings.daily_notes();
                config
                    .weekly
                    .get_or_insert_with(painit_core::settings::PeriodicNoteConfig::default)
                    .template = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::MonthlyFormat => {
                let mut config = settings.daily_notes();
                config
                    .monthly
                    .get_or_insert_with(painit_core::settings::PeriodicNoteConfig::default)
                    .format = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::MonthlyFolder => {
                let mut config = settings.daily_notes();
                config
                    .monthly
                    .get_or_insert_with(painit_core::settings::PeriodicNoteConfig::default)
                    .folder = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::MonthlyTemplate => {
                let mut config = settings.daily_notes();
                config
                    .monthly
                    .get_or_insert_with(painit_core::settings::PeriodicNoteConfig::default)
                    .template = Some(value);
                settings.daily_notes = Some(config);
            }
            Self::TemplatesFolder => {
                let mut config = settings.templates();
                config.folder = Some(value);
                settings.templates = Some(config);
            }
            Self::TemplatesDateFormat => {
                let mut config = settings.templates();
                config.date_format = Some(value);
                settings.templates = Some(config);
            }
            Self::TemplatesTimeFormat => {
                let mut config = settings.templates();
                config.time_format = Some(value);
                settings.templates = Some(config);
            }
            Self::UniqueFormat => {
                let mut config = settings.zk_prefixer();
                config.format = Some(value);
                settings.zk_prefixer = Some(config);
            }
            Self::UniqueFolder => {
                let mut config = settings.zk_prefixer();
                config.folder = Some(value);
                settings.zk_prefixer = Some(config);
            }
            Self::UniqueTemplate => {
                let mut config = settings.zk_prefixer();
                config.template = Some(value);
                settings.zk_prefixer = Some(config);
            }
            Self::NewNoteFolder => {
                settings.app.set_new_file_folder_path(&value);
            }
            Self::AttachmentFolder => {
                settings.app.set_attachment_folder_path(&value);
            }
            Self::AccentColor => {
                let normalized = value
                    .trim()
                    .is_empty()
                    .then_some(String::new())
                    .or_else(|| crate::theme::normalize_hex_color(&value));
                if let Some(color) = normalized {
                    settings.appearance.accent_color = Some(color);
                }
            }
        }
    }
}
