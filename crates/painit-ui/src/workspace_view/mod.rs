//! GPUI workspace shell: vault flow, sidebars, tabs, split panes, editor,
//! Command Palette, plugin manager, and conflict resolution.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable,
    HighlightStyle, IntoElement, ParentElement, SharedString, Styled, StyledText, Subscription,
    Task, Window, actions, div, prelude::*, px, uniform_list,
};
use painit_core::composer::Placement;
use painit_core::git::{
    DiffLineKind, FileDiff, GitChangeKind, GitCommit, GitStatus, GitStatusEntry,
};
use painit_core::graph::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE, is_graph_view_note};
use painit_core::suggest::{
    self, Accept as SuggestAcceptKind, LinkFormat, Options as SuggestOptions, Suggestion,
    Vault as SuggestVault,
};
use painit_core::{
    Backlink, CaseSensitivity, CommandId, DeclarativeUiNode, FloatingWindowState, FullTextQuery,
    NoteId, NotePath, Pane, PaneId, PaneNode, PluginId, ResyncRequirement, SearchField,
    SearchResult, SplitAxis, Tab, TabDirection, TabId, UiEvent, UiPanel, VaultChangeBatch,
    VaultWindowState, ViewMode, WindowGeometry, Workspace,
};
use serde_json::{Value, json};

use crate::backend::{AppUpdateInfo, BackendError, PluginTier, PluginToggle, UiBackend};
use crate::declarative::{DeclarativeCallbacks, render_node};
use crate::icons::{IconName, icon};
use crate::panes::{
    BookmarkRow, MentionMatch, MentionSection, OutlineEntry, PropertyRow, TagNode,
    VaultPropertyEntry, bookmark_rows, line_context, link_for_mention, outline, property_rows,
    tag_tree, unlinked_incoming_with_context, unlinked_outgoing_with_context,
};
use crate::preview::{
    EmbedResolver, FootnoteSummary, LinkHandler, ParsedMarkdown, parse_markdown,
    render_parsed_markdown_scaled, render_parsed_markdown_with,
};
use crate::session::{
    ConflictKind, ConflictNotice, ConflictResolution, SaveMode, SaveOutcome, Session, SessionError,
    VaultCacheKey, VaultSnapshot, load_vault,
};
use crate::slash_popover::SlashPopover;
use crate::suggest_popover::SuggestPopover;
use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent, TextAreaHistory};
use crate::theme::{
    FONT_TEXT, FONT_UI_SMALL, FONT_UI_SMALLER, HEADER_HEIGHT, LINE_HEIGHT_NORMAL, RADIUS_L,
    RADIUS_M, RADIUS_S, RAIL_WIDTH, ROW_GAP, ROW_HEIGHT, SIDEBAR_WIDTH, SUBHEADER_HEIGHT,
    TAB_HEIGHT, TAB_MAX_WIDTH, TAB_MIN_WIDTH, TREE_INDENT, Theme,
};
use crate::zoom;

mod attachments;
mod autosave;
mod click_actions;
mod composer_actions;
mod dialog_actions;
mod editor_commands;
mod editor_menu;
mod git_actions;
mod graph_actions;
mod helpers;
mod hotkeys;
pub(crate) use hotkeys::core_command_action_for;
mod keybinding_actions;
mod note_actions;
mod overlays;
mod palette_actions;
mod plugin_actions;
mod popout_actions;
mod search_actions;
mod security;
mod settings;
mod shell;
mod sidebar_bookmarks;
mod sidebar_cache;
mod sidebar_chrome;
mod sidebar_file_tree;
mod sidebar_note_panes;
mod slash_actions;
mod tab_actions;
mod update_actions;
mod vault_actions;
mod window_actions;
mod window_commands;

#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod render_tests;
#[cfg(test)]
mod save_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod tests;

use helpers::{
    BookmarkTarget, ExternalKind, FileSortOrder, TabDirty, add_days, add_minutes,
    build_file_tree_rows_sorted, collect_ancestor_folders, collect_preview_notes,
    collect_text_inputs, ellipsis_label, external_kind, focus_target_for_view, git_time,
    has_markdown_extension, heading_at_line, highlighted_text, is_hidden_vault_path,
    join_folder_child, link_written, local_now, now_millis, obsidian_open_url,
    overlay_focus_target, plugin_panel_epoch_matches, property_icon, prune_plugin_input_maps,
    rank_command_entries, recovery_time, remap_folder_entry, remap_folder_note_id, remap_note_map,
    resolve_bookmark_target, resolve_file_selection, resolve_inline_folder_target,
    restore_workspace_node, search_field_label, stamp_from, status_statistics_labels,
    step_list_selection, subpath_line, system_path, with_toggled_task, workspace_node_value,
};

#[cfg(test)]
use helpers::build_file_tree_rows;
use search_actions::{SearchLinkStyle, SearchListPrefix, SearchSortOrder, sort_search_results};

/// Builds single-line input colors seated on the recessed lowest surface.
pub(crate) fn single_line_input_colors(theme: &Theme) -> TextAreaColors {
    helpers::single_line_input_colors(theme)
}

pub(crate) use editor_commands::{EditorCommand, editor_command_for};

actions!(
    painit_workspace,
    [
        CommandPalette,
        QuickSwitch,
        SaveNote,
        TogglePreview,
        ToggleLeftSidebar,
        ToggleRightSidebar,
        NewNote,
        SplitRight,
        SplitDown,
        CloseTab,
        CloseWorkspaceWindow,
        OpenSettings,
        FindInNote,
        ReplaceInNote,
        CloseOverlay,
        OpenVault,
        NextTab,
        PreviousTab,
        PaletteUp,
        PaletteDown,
        SuggestAccept,
        SuggestAcceptInside,
        SuggestTyped,
        SuggestUp,
        SuggestDown,
        BookmarkActive,
        RemoveBookmark,
        ShowBacklinks,
        ShowOutline,
        ShowTags,
        ShowProperties,
        ShowAllProperties,
        ShowBookmarks,
        ShowFootnotes,
        ToggleFocusMode,
        ToggleTypewriterMode,
        InsertCurrentDate,
        InsertCurrentTime,
        OpenGraph,
        RenameActiveNote,
        MergeFile,
        ExtractSelection,
        ExtractHeading,
        TogglePlugins,
        ConflictReload,
        ConflictKeepLocal,
        ConflictSaveCopy,
        SettingsUp,
        SettingsDown,
        ToggleSelectedPlugin,
        FocusFileTree,
        FileTreeUp,
        FileTreeDown,
        FileTreeOpen,
        SidebarListUp,
        SidebarListDown,
        SidebarListOpen,
        TogglePin,
        ToggleStackedTabs,
        OpenHelp,
        GotoTab1,
        GotoTab2,
        GotoTab3,
        GotoTab4,
        GotoTab5,
        GotoTab6,
        GotoTab7,
        GotoTab8,
        VaultDiagnostics,
        EncryptCurrentNote,
        EncryptFolder,
        ShowEncryptedFiles,
        ZoomIn,
        ZoomOut,
        ActualSize,
        ReloadApp,
        ToggleAlwaysOnTop,
    ]
);

/// A catalog editor formatting command triggered from a hotkey or the palette.
#[derive(Clone, PartialEq, Eq, Debug, gpui::Action)]
#[action(namespace = painit_workspace, no_json)]
pub(crate) struct EditorCommandAction {
    /// The mapped editor operation.
    pub(crate) command: EditorCommand,
}

/// Window startup options owned by the composition root.
#[derive(Clone, Default)]
pub struct AppOptions {
    /// Vault opened automatically after the window appears.
    pub initial_vault: Option<PathBuf>,
    /// Notified after a vault finishes opening or switching.
    pub vault_listener: Option<crate::startup::VaultListener>,
    /// Structured queries from the local CLI or MCP server.
    pub agent_queue: Option<crate::agent::AgentQueue>,
}

impl std::fmt::Debug for AppOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppOptions")
            .field("initial_vault", &self.initial_vault)
            .field("vault_listener", &self.vault_listener.is_some())
            .field("agent_queue", &self.agent_queue.is_some())
            .finish()
    }
}

/// Sidebar pane currently displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Files,
    Search,
    Tags,
    Bookmarks,
}

/// Pane currently displayed in the right sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotePane {
    Outline,
    Backlinks,
    Outgoing,
    Properties,
    AllProperties,
    Footnotes,
    Plugins,
}

impl NotePane {
    const fn title(self) -> &'static str {
        match self {
            Self::Outline => "Outline",
            Self::Backlinks => "Backlinks",
            Self::Outgoing => "Outgoing links",
            Self::Properties => "Properties",
            Self::AllProperties => "All properties",
            Self::Footnotes => "Footnotes",
            Self::Plugins => "Plugins",
        }
    }
}

/// Repository state shown in the Git manager modal.
#[derive(Debug, Clone, PartialEq, Eq)]
enum GitRepoView {
    /// The vault is not inside a Git repository yet.
    NotRepository,
    /// The vault shares an initialized repository.
    Repository(GitStatus),
}

/// What Git is doing in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitActivity {
    Idle,
    /// A newer request may replace this one.
    Reading,
    /// Other requests wait until this one is done.
    Writing,
}

/// A collapsible group inside a right sidebar pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum NotePaneGroup {
    Linked,
    UnlinkedIncoming,
    Links,
    UnlinkedOutgoing,
}

/// Settings navigation tabs that map to `.painit` configuration painit models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Appearance,
    Editor,
    Files,
    Hotkeys,
    CorePlugins,
    CommunityPlugins,
    DailyNotes,
    UniqueNotes,
    FileRecovery,
    About,
}

/// Progress of the in-app application update shown in the About settings tab.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UpdateState {
    /// No check has run in this session.
    Idle,
    /// A release check is running.
    Checking,
    /// The running version is the newest published release.
    UpToDate {
        /// Newest released version.
        latest: String,
    },
    /// A newer release is available to install.
    Available(AppUpdateInfo),
    /// A release is downloading and replacing the installed copy.
    Installing {
        /// Version being installed.
        version: String,
    },
    /// The installed copy was replaced and needs a restart.
    Installed {
        /// Version now on disk.
        version: String,
        /// Path that was replaced.
        target: String,
    },
    /// The last check or install failed.
    Failed {
        /// Human-readable failure message.
        message: String,
    },
}

/// An enabled/disabled state without a boolean parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnOff {
    On,
    Off,
}

impl OnOff {
    const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

impl From<bool> for OnOff {
    fn from(enabled: bool) -> Self {
        if enabled { Self::On } else { Self::Off }
    }
}

/// Direction for daily-note stepping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DailyStep {
    Next,
    Previous,
}

/// A note being dragged from the file explorer.
#[derive(Debug, Clone)]
struct FileDrag {
    note: NoteId,
    label: SharedString,
}

/// The floating label shown while a note is dragged.
#[derive(Debug)]
struct FileDragGhost {
    label: SharedString,
    theme: Theme,
}

impl gpui::Render for FileDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(RADIUS_M))
            .bg(self.theme.surface_highest)
            .border_1()
            .border_color(self.theme.border_focus)
            .shadow_lg()
            .text_size(px(FONT_UI_SMALL))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(self.theme.foreground)
            .child(self.label.clone())
    }
}

/// Resolves reading-view embeds against the open vault.
struct PreviewEmbedResolver<'a> {
    index: &'a painit_core::VaultIndex,
    root: &'a std::path::Path,
    source: Option<&'a str>,
    /// Interactive bases views for `.base` embeds, keyed by resolved path.
    bases: HashMap<String, Entity<crate::bases_view::BasesView>>,
}

impl EmbedResolver for PreviewEmbedResolver<'_> {
    fn resolve(&self, target: &str) -> Option<String> {
        self.source
            .and_then(|source| NotePath::parse(source).ok())
            .and_then(|source| self.index.resolve_link_from(target, &source))
            .map(|resolved| resolved.path().to_owned())
            .or_else(|| {
                crate::vault_files::resolve(self.root, std::path::Path::new(target))
                    .filter(|path| path.is_file())
                    .map(|_| target.to_owned())
            })
    }

    fn read(&self, path: &str) -> Option<String> {
        crate::vault_files::read_text(
            self.root,
            std::path::Path::new(path),
            crate::vault_files::MAX_EMBED_BYTES,
        )
    }

    fn absolute(&self, path: &str) -> Option<PathBuf> {
        crate::vault_files::resolve(self.root, std::path::Path::new(path))
    }

    fn render_pdf_embed(&self, target: &str, theme: &Theme) -> Option<AnyElement> {
        Some(crate::rich::pdf_view::embed_in_vault(
            self.root.to_path_buf(),
            target,
            *theme,
        ))
    }

    fn render_base_embed(&self, target: &str, _theme: &Theme) -> Option<AnyElement> {
        let path = self.resolve(target)?;
        Some(self.bases.get(&path)?.clone().into_any_element())
    }
}

impl SettingsTab {
    const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Files => "Files and links",
            Self::Hotkeys => "Hotkeys",
            Self::CorePlugins => "Core plugins",
            Self::CommunityPlugins => "Community plugins",
            Self::DailyNotes => "Daily notes",
            Self::UniqueNotes => "Unique note creator",
            Self::FileRecovery => "File recovery",
            Self::About => "About",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::General => "Vault information and diagnostics",
            Self::Appearance => "Reading and editor appearance",
            Self::Editor => "Editing, Live Preview, and Vim",
            Self::Files => "Files, links, and attachments",
            Self::Hotkeys => "Record, reset, or remove command shortcuts",
            Self::CorePlugins => "Built-in features you can turn on or off",
            Self::CommunityPlugins => "Plugins discovered in this vault and user plugin folder",
            Self::DailyNotes => "Where daily notes live and how they are named",
            Self::UniqueNotes => "Unique note prefixes and folders",
            Self::FileRecovery => "Local snapshot interval and history",
            Self::About => "Version and application updates",
        }
    }
}

/// Boolean `app.json` settings rendered by the Editor and Files tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppToggle {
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
    CliAccess,
}

impl AppToggle {
    const GENERAL: [Self; 1] = [Self::CliAccess];

    const fn label(self) -> &'static str {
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
            Self::CliAccess => "Local CLI and MCP access",
        }
    }

    fn value(self, app: &painit_core::settings::AppConfig) -> bool {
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
            Self::CliAccess => app.cli_access_enabled(),
        }
    }

    fn set(self, app: &mut painit_core::settings::AppConfig, state: OnOff) {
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
            Self::CliAccess => app.cli_enabled = Some(enabled),
        }
    }
}

/// String-valued `app.json` settings rendered as radio choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppChoice {
    DefaultViewMode,
    PropertiesInDocument,
    NewFileLocation,
    TrashOption,
    NewLinkFormat,
}

impl AppChoice {
    const fn label(self) -> &'static str {
        match self {
            Self::DefaultViewMode => "Default view",
            Self::PropertiesInDocument => "Properties in document",
            Self::NewFileLocation => "Default location for new notes",
            Self::TrashOption => "Deleted files",
            Self::NewLinkFormat => "New link format",
        }
    }

    const fn options(self) -> &'static [(&'static str, &'static str)] {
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

    fn value(self, app: &painit_core::settings::AppConfig) -> &'static str {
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

    fn set(self, app: &mut painit_core::settings::AppConfig, value: &str) {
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
enum SettingText {
    DailyFormat,
    DailyFolder,
    DailyTemplate,
    UniqueFormat,
    UniqueFolder,
    UniqueTemplate,
    NewNoteFolder,
    AttachmentFolder,
    AccentColor,
}

impl SettingText {
    const DAILY: [Self; 3] = [Self::DailyFormat, Self::DailyFolder, Self::DailyTemplate];
    const UNIQUE: [Self; 3] = [Self::UniqueFormat, Self::UniqueFolder, Self::UniqueTemplate];
    const FILES: [Self; 2] = [Self::NewNoteFolder, Self::AttachmentFolder];
    const fn label(self) -> &'static str {
        match self {
            Self::DailyFormat => "Date format",
            Self::DailyFolder | Self::UniqueFolder => "New file location",
            Self::UniqueFormat => "Unique prefix format",
            Self::DailyTemplate | Self::UniqueTemplate => "Template file location",
            Self::NewNoteFolder => "New note folder",
            Self::AttachmentFolder => "Attachment folder",
            Self::AccentColor => "Accent color",
        }
    }

    fn value(self, settings: &crate::backend::VaultSettings) -> String {
        match self {
            Self::DailyFormat => settings.daily_notes().format().to_owned(),
            Self::DailyFolder => settings.daily_notes().folder().to_owned(),
            Self::DailyTemplate => settings.daily_notes().template().to_owned(),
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

    fn apply(self, settings: &mut crate::backend::VaultSettings, value: String) {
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
                settings.app.new_file_folder_path = (!value.trim().is_empty()).then_some(value);
            }
            Self::AttachmentFolder => {
                settings.app.attachment_folder_path = (!value.trim().is_empty()).then_some(value);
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

/// Palette query mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaletteMode {
    Commands,
    Notes,
}

/// Where opening a note or vault file puts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenTarget {
    /// Replace the focused pane's active tab, the default for normal clicks.
    ActiveTab,
    /// Add a separate tab in the focused pane.
    NewTab,
}

/// Modal overlay currently displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Overlay {
    None,
    Welcome,
    Palette(PaletteMode),
    Settings,
    Conflict,
    Dialog(DialogMode),
    CreateLink(String),
    ConfirmUnsaved(UnsavedAction),
    FileMenu {
        note: NoteId,
        /// The tab the menu was opened from, or `None` for a file-tree row.
        tab: Option<TabId>,
        position: gpui::Point<gpui::Pixels>,
        submenu: Option<MenuSubmenu>,
    },
    SidebarMenu {
        folder: Option<String>,
        position: gpui::Point<gpui::Pixels>,
        submenu: Option<MenuSubmenu>,
    },
    EditorMenu {
        position: gpui::Point<gpui::Pixels>,
        link_target: Option<String>,
        submenu: Option<editor_menu::EditorSubmenu>,
    },
    PreviewMenu {
        position: gpui::Point<gpui::Pixels>,
    },
    ConfirmDelete(NoteId),
    ConfirmDeleteFolder(String),
    ConfirmReplaceAll(ReplaceAllRequest),
    /// A link from outside the app wants to change an existing note.
    ConfirmLinkEdit(crate::startup::LinkEdit),
    Recovery,
    Git,
    Slides,
    Help,
    Diagnostics,
    EncryptedFiles,
    Composer(ComposerPrompt),
    CopySearchResults,
}

/// A vault-wide replacement waiting for the user's agreement.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplaceAllRequest {
    needle: String,
    replacement: String,
    scope: crate::session::VaultReplaceScope,
}

/// Cascading submenu opened from a file or folder context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuSubmenu {
    /// Copy as Obsidian URL, vault path, or system path.
    CopyPath,
    /// The six file-explorer sort orders.
    SortOrder,
}

/// Interactive state of a Note Composer prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ComposerPrompt {
    /// Choosing the target note to merge into or extract into.
    Pick(ComposerPick),
    /// Confirming a merge that deletes the source note.
    ConfirmMerge {
        source: NoteId,
        target: NotePath,
        place: Placement,
    },
}

/// The note Composer destination prompt's action.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ComposerPick {
    source: NoteId,
    kind: ComposerPickKind,
}

/// Which Composer operation is choosing a destination note.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ComposerPickKind {
    Merge,
    Extract { range: Range<usize>, heading: bool },
}

/// Pending file action that required an unsaved-changes confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UnsavedAction {
    CloseTab { tab: TabId, note: NoteId },
    CloseWindow,
    OpenVault(PathBuf),
}

/// Input dialog purpose.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DialogMode {
    NewNote,
    NewNoteIn(String),
    Move(NoteId),
    Duplicate(NoteId),
    EncryptFolder,
    SettingText(SettingText),
}

/// Surface where an inline rename editor is anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineRenameLocation {
    FileTree,
    PaneHeader,
}

/// Active inline rename target.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InlineRename {
    Note {
        note: NoteId,
        location: InlineRenameLocation,
    },
    Folder {
        path: String,
    },
}

/// Whether a rendered pane is currently the focused workspace pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaneFocusState {
    Focused,
    Unfocused,
}

/// Where keyboard focus should move after the next render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    Workspace,
    Editor,
    Welcome,
    Palette,
    Dialog,
    InlineRename,
    Search,
    VaultReplace,
    Find,
    Replace,
    Settings,
    Conflict,
    ConfirmUnsaved,
    GitCommit,
    FileTree,
    TagList,
    BacklinkList,
    Graph,
    External,
    Slides,
}

/// Maximum retained watcher diagnostics.
const MAX_WATCHER_DIAGNOSTICS: usize = 32;

/// Debounce interval for sidebar search input updates.
const SEARCH_DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

/// Debounce interval before persisting an updated index cache snapshot to disk.
const INDEX_CACHE_FLUSH_DELAY: Duration = Duration::from_secs(2);

/// Minimum resizable width for left and right sidebars.
const MIN_SIDEBAR_WIDTH: f32 = 180.0;

/// Maximum resizable width for left and right sidebars.
const MAX_SIDEBAR_WIDTH: f32 = 560.0;

/// Interactive hit-target width for sidebar resize dividers.
const SIDEBAR_RESIZE_HANDLE_WIDTH: f32 = 6.0;

/// Width of compact cursor-anchored context menus.
const CONTEXT_MENU_WIDTH: f32 = 210.0;

/// Visual tone for a compact context-menu action row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuItemTone {
    Normal,
    Danger,
}

/// Which sidebar edge a resize handle controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarEdge {
    Left,
    Right,
}

/// Active pointer-drag state while resizing a sidebar.
#[derive(Debug, Clone, Copy)]
struct SidebarResize {
    edge: SidebarEdge,
    start_x: f32,
    start_width: f32,
}

fn clamp_sidebar_width(width: f32) -> f32 {
    width.clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
}

fn resized_sidebar_width(edge: SidebarEdge, start_width: f32, delta_x: f32) -> f32 {
    let raw = match edge {
        SidebarEdge::Left => start_width + delta_x,
        SidebarEdge::Right => start_width - delta_x,
    };
    clamp_sidebar_width(raw)
}

pub(crate) fn clamp_context_menu_position(
    position: gpui::Point<gpui::Pixels>,
    viewport: gpui::Size<gpui::Pixels>,
    menu_width: f32,
    menu_height: f32,
) -> (f32, f32) {
    let margin = 8.0;
    let max_x = (f32::from(viewport.width) - menu_width - margin).max(margin);
    let max_y = (f32::from(viewport.height) - menu_height - margin).max(margin);
    let x = f32::from(position.x).clamp(margin, max_x);
    let y = f32::from(position.y).clamp(margin, max_y);
    (x, y)
}

/// Which plugin panels a refresh should rebuild.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PanelRefreshScope {
    All,
    Plugin(PluginId),
}

/// How [`WorkspaceView::sync_editor`] should treat the currently loaded note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorSyncMode {
    PreserveIfUnchanged,
    ForceReloadActive,
}

/// Whether a closed tab was currently loaded in the shared editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClosedTabKind {
    Active,
    Background,
}

/// Status update mode when an async plugin UI event completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginEventFeedback {
    SilentOnOk,
    StatusOnOk,
}

/// State of the resync state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResyncState {
    Idle,
    Running,
    PendingFollowup,
}

/// Direction of file-tree selection movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileTreeStep {
    Next,
    Previous,
}

/// Which find/replace input should receive focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindFocus {
    Find,
    Replace,
}

/// Visual tone for shell buttons and modal CTAs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonTone {
    Ghost,
    Secondary,
    Primary,
    Danger,
    Active,
}

/// Visual state of a sidebar tab button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabState {
    Active,
    Inactive,
}

/// Built-in workspace commands exposed in the Command Palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoreCommand {
    OpenVault,
    NewNote,
    SaveNote,
    TogglePreview,
    ToggleBacklinksInDocument,
    Find,
    Replace,
    SearchVault,
    VaultReplace,
    FormatNote,
    DownloadAttachments,
    ToggleFormatOnSave,
    ToggleLeftSidebar,
    ToggleRightSidebar,
    SplitRight,
    SplitDown,
    CloseTab,
    NextTab,
    PreviousTab,
    Settings,
    RenameActiveNote,
    FocusFileTree,
    BookmarkActive,
    BookmarkSearch,
    RemoveActiveBookmark,
    ShowBacklinks,
    ShowOutline,
    ShowTags,
    ShowProperties,
    ShowAllProperties,
    ShowBookmarks,
    ShowFootnotes,
    ToggleFocusMode,
    ToggleTypewriterMode,
    TogglePlugins,
    InsertCurrentDate,
    InsertCurrentTime,
    OpenGraph,
    TogglePin,
    ToggleStackedTabs,
    SaveWorkspace,
    LoadWorkspace,
    DailyNote,
    DailyPrevious,
    DailyNext,
    RandomNote,
    UniqueNote,
    FileRecovery,
    OpenGit,
    GitFileHistory,
    GitInit,
    GitCommit,
    VaultDiagnostics,
    EncryptCurrentNote,
    EncryptFolder,
    ShowEncryptedFiles,
    SlidesStart,
    PopoutActive,
    NewWindow,
    MoveToNewWindow,
    NewFolder,
    NewCanvas,
    NewBase,
    ExportCanvasImage,
    MoveFile,
    DuplicateFile,
    RevealActiveFile,
    CopyVaultPath,
    CopySystemPath,
    CopyObsidianUrl,
    OpenInDefaultApp,
    ShowInSystemExplorer,
    Help,
    GotoTab(usize),
    MergeFile,
    ExtractSelection,
    ExtractHeading,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    ReloadApp,
    ToggleAlwaysOnTop,
    Editor(EditorCommand),
}

/// Maps an Obsidian command id to the workspace command painit implements.
fn core_command_for(command: &str) -> Option<CoreCommand> {
    if command == "app:open-help" {
        return Some(CoreCommand::Help);
    }
    if let Some(rest) = command.strip_prefix("workspace:goto-tab-")
        && let Ok(index) = rest.parse::<usize>()
        && (1..=8).contains(&index)
    {
        return Some(CoreCommand::GotoTab(index));
    }
    Some(match command {
        "app:open-vault" => CoreCommand::OpenVault,
        "file-explorer:new-file" => CoreCommand::NewNote,
        "editor:save-file" => CoreCommand::SaveNote,
        "markdown:toggle-preview" => CoreCommand::TogglePreview,
        "editor:open-search" => CoreCommand::Find,
        "editor:open-search-replace" => CoreCommand::Replace,
        "editor:format-note" => CoreCommand::FormatNote,
        "editor:download-attachments" => CoreCommand::DownloadAttachments,
        "editor:toggle-format-on-save" => CoreCommand::ToggleFormatOnSave,
        "global-search:open" => CoreCommand::SearchVault,
        "global-search:open-replace" => CoreCommand::VaultReplace,
        "app:toggle-left-sidebar" => CoreCommand::ToggleLeftSidebar,
        "app:toggle-right-sidebar" => CoreCommand::ToggleRightSidebar,
        "workspace:split-vertical" => CoreCommand::SplitRight,
        "workspace:split-horizontal" => CoreCommand::SplitDown,
        "workspace:close" => CoreCommand::CloseTab,
        "workspace:next-tab" => CoreCommand::NextTab,
        "workspace:previous-tab" => CoreCommand::PreviousTab,
        "app:open-settings" => CoreCommand::Settings,
        "workspace:edit-file-title" => CoreCommand::RenameActiveNote,
        "file-explorer:focus" => CoreCommand::FocusFileTree,
        "bookmarks:bookmark-current-view" => CoreCommand::BookmarkActive,
        "bookmarks:bookmark-current-search" => CoreCommand::BookmarkSearch,
        "bookmarks:unbookmark-current-view" => CoreCommand::RemoveActiveBookmark,
        "backlink:open" | "backlink:open-backlinks" => CoreCommand::ShowBacklinks,
        "backlink:toggle-backlinks-in-document" => CoreCommand::ToggleBacklinksInDocument,
        "outline:open" | "outline:open-for-current" => CoreCommand::ShowOutline,
        "tag-pane:open" => CoreCommand::ShowTags,
        "properties:open" => CoreCommand::ShowAllProperties,
        "properties:open-local" => CoreCommand::ShowProperties,
        "bookmarks:open" => CoreCommand::ShowBookmarks,
        "footnotes:open" => CoreCommand::ShowFootnotes,
        "insert-current-date" => CoreCommand::InsertCurrentDate,
        "insert-current-time" => CoreCommand::InsertCurrentTime,
        "graph:open" => CoreCommand::OpenGraph,
        "workspace:toggle-pin" => CoreCommand::TogglePin,
        "workspace:toggle-stacked-tabs" => CoreCommand::ToggleStackedTabs,
        "workspaces:save" => CoreCommand::SaveWorkspace,
        "workspaces:load" => CoreCommand::LoadWorkspace,
        "daily-notes" => CoreCommand::DailyNote,
        "daily-notes:goto-prev" => CoreCommand::DailyPrevious,
        "daily-notes:goto-next" => CoreCommand::DailyNext,
        "random-note" => CoreCommand::RandomNote,
        "zk-prefixer" => CoreCommand::UniqueNote,
        "file-recovery:open" => CoreCommand::FileRecovery,
        "git:open" => CoreCommand::OpenGit,
        "git:show-file-history" => CoreCommand::GitFileHistory,
        "git:init" => CoreCommand::GitInit,
        "git:commit" => CoreCommand::GitCommit,
        "painit:vault-diagnostics" => CoreCommand::VaultDiagnostics,
        "painit:encrypt-note" => CoreCommand::EncryptCurrentNote,
        "painit:encrypt-folder" => CoreCommand::EncryptFolder,
        "painit:show-encrypted" => CoreCommand::ShowEncryptedFiles,
        "painit:toggle-focus-mode" => CoreCommand::ToggleFocusMode,
        "painit:toggle-typewriter-mode" => CoreCommand::ToggleTypewriterMode,
        "painit:toggle-plugins" => CoreCommand::TogglePlugins,
        "slides:start" => CoreCommand::SlidesStart,
        "workspace:open-in-new-window" | "editor:open-link-in-new-window" => {
            CoreCommand::PopoutActive
        }
        "workspace:new-window" => CoreCommand::NewWindow,
        "workspace:move-to-new-window" => CoreCommand::MoveToNewWindow,
        "file-explorer:new-folder" => CoreCommand::NewFolder,
        "file-explorer:reveal-active-file" => CoreCommand::RevealActiveFile,
        "canvas:new-file" => CoreCommand::NewCanvas,
        "bases:new-file" => CoreCommand::NewBase,
        "canvas:export-as-image" => CoreCommand::ExportCanvasImage,
        "workspace:copy-path" => CoreCommand::CopyVaultPath,
        "workspace:copy-full-path" => CoreCommand::CopySystemPath,
        "workspace:copy-url" => CoreCommand::CopyObsidianUrl,
        "open-with-default-app:open" => CoreCommand::OpenInDefaultApp,
        "open-with-default-app:show" => CoreCommand::ShowInSystemExplorer,
        "file-explorer:move-file" => CoreCommand::MoveFile,
        "file-explorer:duplicate-file" => CoreCommand::DuplicateFile,
        "note-composer:merge-file" => CoreCommand::MergeFile,
        "note-composer:split-file" => CoreCommand::ExtractSelection,
        "note-composer:extract-heading" => CoreCommand::ExtractHeading,
        "window:zoom-in" => CoreCommand::ZoomIn,
        "window:zoom-out" => CoreCommand::ZoomOut,
        "window:reset-zoom" => CoreCommand::ResetZoom,
        "app:reload" => CoreCommand::ReloadApp,
        "window:toggle-always-on-top" => CoreCommand::ToggleAlwaysOnTop,
        _ => return editor_command_for(command).map(CoreCommand::Editor),
    })
}

/// Command Palette entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PaletteEntry {
    title: String,
    detail: String,
    action: PaletteAction,
    ranges: Vec<Range<usize>>,
}

/// Action selected in the Command Palette.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PaletteAction {
    Core(CoreCommand),
    OpenNote(NoteId),
    Plugin {
        plugin: PluginId,
        command: CommandId,
    },
}

/// One rendered declarative plugin panel.
#[derive(Debug, Clone)]
struct PanelState {
    plugin: PluginId,
    panel: UiPanel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PaletteCacheKey {
    vault: VaultCacheKey,
    mode: PaletteMode,
    query: String,
}

#[derive(Debug, Default)]
struct PaletteCache {
    key: Option<PaletteCacheKey>,
    entries: Vec<PaletteEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IndexCacheKey {
    vault_epoch: u64,
    index_generation: u64,
}

impl IndexCacheKey {
    const fn from_vault_key(key: VaultCacheKey) -> Self {
        Self {
            vault_epoch: key.vault_epoch,
            index_generation: key.index_generation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileTreeCacheKey {
    index: IndexCacheKey,
    collapsed_version: u64,
    sort: FileSortOrder,
    unsupported: OnOff,
}

#[derive(Debug, Default)]
struct FileTreeCache {
    key: Option<FileTreeCacheKey>,
    rows: Vec<FileTreeRow>,
}

/// One row in the virtualized file tree.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FileTreeRow {
    Directory {
        path: String,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    Note {
        path: NotePath,
        note: NoteId,
        title: String,
        depth: usize,
    },
    External {
        path: String,
        note: NoteId,
        title: String,
        kind: ExternalKind,
        depth: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SearchCacheKey {
    index: IndexCacheKey,
    query: String,
    tag_filter: Option<String>,
    folder_filter: Option<String>,
    sort: SearchSortOrder,
    excluded: Vec<String>,
}

#[derive(Debug, Default)]
struct SearchCache {
    key: Option<SearchCacheKey>,
    hits: Vec<SearchResult>,
    error: Option<String>,
}

#[derive(Debug, Default)]
struct TagsCache {
    key: Option<IndexCacheKey>,
    tags: Vec<(String, usize)>,
    tree: Vec<TagNode>,
}

/// File times by note, and the index state they were read for.
type BacklinkTimes = (Option<IndexCacheKey>, HashMap<NoteId, (u64, u64)>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct MentionCacheKey {
    index: IndexCacheKey,
    note: NoteId,
    extra_context: bool,
}

#[derive(Debug, Default)]
struct MentionCache {
    key: Option<MentionCacheKey>,
    incoming: MentionSection,
    outgoing: Vec<MentionMatch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BacklinkCacheKey {
    index: IndexCacheKey,
    note: NoteId,
}

#[derive(Debug, Default)]
struct BacklinkCache {
    key: Option<BacklinkCacheKey>,
    backlinks: Vec<Backlink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FootnoteCacheKey {
    note: NoteId,
    revision: u64,
}

#[derive(Debug, Default)]
struct FootnoteCache {
    key: Option<FootnoteCacheKey>,
    entries: Vec<FootnoteSummary>,
}

#[derive(Debug, Default)]
struct SidebarCache {
    file_tree: FileTreeCache,
    search: SearchCache,
    tags: TagsCache,
    backlinks: BacklinkCache,
    mentions: MentionCache,
    footnotes: FootnoteCache,
    doc_backlinks: HashMap<NoteId, DocBacklinkCache>,
    all_properties_key: Option<IndexCacheKey>,
    all_properties: Vec<VaultPropertyEntry>,
}

/// Cached note statistics shown in the status bar.
#[derive(Debug, Clone)]
struct StatusStatistics {
    note: NoteId,
    revision: u64,
    stats: painit_core::text::TextStatistics,
}

/// Persisted state of the right sidebar's Backlinks pane.
#[allow(
    clippy::struct_excessive_bools,
    reason = "The persisted pane state is a flat JSON-compatible view model"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BacklinkPaneState {
    collapse_all: bool,
    extra_context: bool,
    sort: FileSortOrder,
    show_search: bool,
    search_query: String,
    linked_collapsed: bool,
    unlinked_collapsed: bool,
}

impl BacklinkPaneState {
    fn from_config(state: Option<&painit_core::settings::PaneState>) -> Self {
        let mut out = Self::default();
        let Some(state) = state else {
            return out;
        };
        if let Some(value) = state.collapse_all {
            out.collapse_all = value;
        }
        if let Some(value) = state.extra_context {
            out.extra_context = value;
        }
        if let Some(value) = state.sort_order.as_deref().and_then(FileSortOrder::parse) {
            out.sort = value;
        }
        if let Some(value) = state.show_search {
            out.show_search = value;
        }
        if let Some(value) = &state.search_query {
            out.search_query.clone_from(value);
        }
        if let Some(value) = state.backlink_collapsed {
            out.linked_collapsed = value;
        }
        if let Some(value) = state.unlinked_collapsed {
            out.unlinked_collapsed = value;
        }
        out
    }

    fn to_config(&self) -> painit_core::settings::PaneState {
        painit_core::settings::PaneState {
            collapse_all: Some(self.collapse_all),
            extra_context: Some(self.extra_context),
            sort_order: Some(self.sort.as_str().to_owned()),
            show_search: Some(self.show_search),
            search_query: Some(self.search_query.clone()),
            backlink_collapsed: Some(self.linked_collapsed),
            unlinked_collapsed: Some(self.unlinked_collapsed),
            ..painit_core::settings::PaneState::default()
        }
    }
}

/// Persisted options of one note's in-document backlinks block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct DocBacklinkState {
    shown: Option<bool>,
    extra_context: bool,
    sort: FileSortOrder,
    linked_collapsed: bool,
    unlinked_collapsed: bool,
}

impl DocBacklinkState {
    fn from_config(state: Option<&painit_core::settings::PaneState>) -> Self {
        let mut out = Self::default();
        let Some(state) = state else {
            return out;
        };
        out.shown = state.shown;
        if let Some(value) = state.extra_context {
            out.extra_context = value;
        }
        if let Some(value) = state.sort_order.as_deref().and_then(FileSortOrder::parse) {
            out.sort = value;
        }
        if let Some(value) = state.backlink_collapsed {
            out.linked_collapsed = value;
        }
        if let Some(value) = state.unlinked_collapsed {
            out.unlinked_collapsed = value;
        }
        out
    }

    fn to_config(&self) -> painit_core::settings::PaneState {
        painit_core::settings::PaneState {
            shown: self.shown,
            extra_context: Some(self.extra_context),
            sort_order: Some(self.sort.as_str().to_owned()),
            backlink_collapsed: Some(self.linked_collapsed),
            unlinked_collapsed: Some(self.unlinked_collapsed),
            ..painit_core::settings::PaneState::default()
        }
    }
}

/// Which property the File properties pane is editing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PropertyEditTarget {
    Value { key: String, kind: &'static str },
    Key { key: String },
    New,
}

/// An open edit in the File properties pane.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PropertyEdit {
    /// The note the edit belongs to.
    note: NoteId,
    target: PropertyEditTarget,
    /// What the field held when it opened.
    initial: String,
}

/// Notes and mentions cached for in-document backlinks blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DocBacklinkCacheKey {
    index: IndexCacheKey,
    note: NoteId,
    extra_context: bool,
}

#[derive(Debug, Default)]
struct DocBacklinkCache {
    key: Option<DocBacklinkCacheKey>,
    backlinks: Vec<Backlink>,
    mentions: MentionSection,
}

/// Parsed active note used by the properties and outline panes.
#[derive(Debug, Clone)]
struct PaneDocument {
    note: NoteId,
    revision: u64,
    rows: Vec<PropertyRow>,
    outline: Vec<OutlineEntry>,
}

#[derive(Debug, Clone)]
struct CachedPreview {
    revision: u64,
    options: crate::preview::ReadingOptions,
    parsed: ParsedMarkdown,
}

/// Root GPUI view for the painit desktop application.
pub struct WorkspaceView {
    backend: Arc<dyn UiBackend>,
    session: Session,
    vault_listener: Option<crate::startup::VaultListener>,
    theme: Theme,
    editor: Entity<TextArea>,
    welcome_input: Entity<TextArea>,
    search_input: Entity<TextArea>,
    backlink_filter_input: Entity<TextArea>,
    outline_filter_input: Entity<TextArea>,
    property_input: Entity<TextArea>,
    vault_replace_input: Entity<TextArea>,
    palette_input: Entity<TextArea>,
    dialog_input: Entity<TextArea>,
    git_message_input: Entity<TextArea>,
    inline_rename_input: Entity<TextArea>,
    find_input: Entity<TextArea>,
    replace_input: Entity<TextArea>,
    plugin_inputs: BTreeMap<String, Entity<TextArea>>,
    plugin_subscriptions: BTreeMap<String, Subscription>,
    subscriptions: Vec<Subscription>,
    overlay: Overlay,
    inline_rename: Option<InlineRename>,
    pending_focus: Option<FocusTarget>,
    left_visible: bool,
    right_visible: bool,
    note_pane: NotePane,
    collapsed_groups: BTreeSet<NotePaneGroup>,
    /// Persistent options of the right sidebar's Backlinks pane.
    backlink_state: BacklinkPaneState,
    /// Options of each note's in-document backlinks block.
    doc_backlink_states: BTreeMap<NoteId, DocBacklinkState>,
    /// Which property the File properties pane is editing.
    property_edit: Option<PropertyEdit>,
    /// Debounced write of the workspace's per-pane UI state.
    workspace_state_save_task: Option<Task<()>>,
    /// Source line of the outline entry the caret is under.
    active_heading: Option<u32>,
    /// Whether the outline pane scrolls the caret's heading into view.
    outline_auto_scroll: bool,
    /// Whether the Outline pane's search filter field is on screen.
    outline_show_search: bool,
    /// The text in the Outline pane's search filter field.
    outline_filter: String,
    /// Scroll position of the outline pane list.
    outline_scroll: gpui::ScrollHandle,
    sidebar_tab: SidebarTab,
    search_query: String,
    tag_filter: Option<String>,
    /// Vault-relative folder the Search pane is currently scoped to.
    search_folder: Option<String>,
    search_sort: SearchSortOrder,
    search_explain: bool,
    search_collapse_all: bool,
    search_collapsed: HashSet<NoteId>,
    search_extra_context: bool,
    search_copy_show_path: bool,
    search_copy_link: SearchLinkStyle,
    search_copy_prefix: SearchListPrefix,
    palette_selection: usize,
    palette_scroll: gpui::ScrollHandle,
    /// The index state the embeds in Live Preview were read for.
    live_embeds_key: Option<IndexCacheKey>,
    backlink_times: RefCell<BacklinkTimes>,
    suggest_popover: SuggestPopover,
    slash_popover: SlashPopover,
    focus_mode: bool,
    typewriter: bool,
    status_stats: Option<StatusStatistics>,
    find_visible: bool,
    /// Whether the find bar reads its query as a regular expression.
    find_regex: bool,
    /// Whether the find bar requires an exact case match.
    find_case_sensitive: bool,
    loading: bool,
    status: String,
    conflict: Option<ConflictNotice>,
    pending_conflicts: VecDeque<ConflictNotice>,
    settings_focus: FocusHandle,
    conflict_focus: FocusHandle,
    file_tree_focus: FocusHandle,
    /// Focus of the tags panel list.
    tag_list_focus: FocusHandle,
    /// Keyboard-selected row in the flattened tag tree.
    tag_selection: Option<usize>,
    /// Scroll position of the tags panel list.
    tag_scroll: gpui::ScrollHandle,
    /// Focus of the backlinks pane list.
    backlink_list_focus: FocusHandle,
    /// Keyboard-selected row among the visible backlinks pane rows.
    backlink_selection: Option<usize>,
    /// Scroll position of the backlinks pane list.
    backlink_scroll: gpui::ScrollHandle,
    workspace_focus: FocusHandle,
    file_selection: Option<NoteId>,
    /// Sorted note order reused by file-tree navigation between index changes.
    file_order: Vec<NoteId>,
    file_order_key: Option<IndexCacheKey>,
    plugin_selection: usize,
    plugin_panels: Vec<PanelState>,
    plugin_diagnostics: Vec<String>,
    watcher_diagnostics: VecDeque<SharedString>,
    watcher_generation: u64,
    plugin_epoch: u64,
    plugin_catalog_epoch: u64,
    plugin_panel_epochs: BTreeMap<PluginId, u64>,
    plugin_event_epochs: BTreeMap<PluginId, u64>,
    loaded_note: Option<NoteId>,
    loaded_tab: Option<TabId>,
    editor_generation: u64,
    /// Undo history of notes not in the editor, with the draft revision each
    /// one was recorded on.
    note_histories: HashMap<NoteId, (u64, TextAreaHistory)>,
    preview_cache: HashMap<NoteId, CachedPreview>,
    palette_cache: PaletteCache,
    sidebar_cache: SidebarCache,
    search_debounce_task: Option<Task<()>>,
    autosave_task: Option<Task<()>>,
    cache_flush_task: Option<Task<()>>,
    last_flushed_cache_key: Option<IndexCacheKey>,
    resync_state: ResyncState,
    /// Resolved main window handle for zoom changes after the first frame.
    main_window: Option<gpui::AnyWindowHandle>,
    /// Vault window zoom level; `0.0` is 100%.
    zoom_level: f32,
    /// Debounced writer for the per-vault window state file.
    window_state_save_task: Option<Task<()>>,
    /// Layout and floating windows preserved across `app:reload`.
    pending_reload: Option<PendingReload>,
    text_scale: f32,
    left_sidebar_width: f32,
    right_sidebar_width: f32,
    sidebar_resize: Option<SidebarResize>,
    expanded_folders: HashSet<String>,
    folder_state_version: u64,
    /// Selected file-explorer sort order.
    file_sort: FileSortOrder,
    /// Whether opening or activating a file reveals it in the explorer.
    auto_reveal_active_file: bool,
    /// Active note the explorer last scrolled to, so auto-reveal runs once.
    revealed_active_note: Option<NoteId>,
    /// Note waiting for the next rebuilt file tree to scroll it into view.
    pending_file_tree_scroll: Option<NoteId>,
    /// Scroll handle of the virtualized file tree.
    file_tree_scroll: gpui::UniformListScrollHandle,
    created_folders: BTreeSet<String>,
    bookmark_collapsed: BTreeSet<String>,
    pane_document: Option<PaneDocument>,
    graph_views: HashMap<(PaneId, TabId), GraphTabView>,
    graph_source_key: Option<IndexCacheKey>,
    /// Vault-relative path of the note the local graph last centred on.
    graph_current: Option<String>,
    slides_view: Option<Entity<crate::slides_view::SlidesView>>,
    slides_subscription: Option<Subscription>,
    canvas_views: HashMap<NoteId, Entity<crate::canvas_view::CanvasView>>,
    bases_views: HashMap<NoteId, Entity<crate::bases_view::BasesView>>,
    /// Interactive bases views mounted by `.base` embeds, keyed by note and
    /// resolved base path.
    base_embeds: RefCell<HashMap<(NoteId, String), Entity<crate::bases_view::BasesView>>>,
    pdf_views: HashMap<NoteId, Entity<crate::rich::pdf_view::PdfView>>,
    external_subscriptions: HashMap<NoteId, Subscription>,
    dirty_externals: BTreeSet<NoteId>,
    pinned_tabs: BTreeSet<TabId>,
    stacked_tabs: bool,
    settings_tab: SettingsTab,
    update_state: UpdateState,
    hotkey_recording: Option<hotkeys::HotkeyRecording>,
    hotkey_interceptor: Option<Subscription>,
    hotkey_escape_consumed: bool,
    pending_startup: Option<crate::startup::StartupRequest>,
    pending_note: Option<String>,
    recent_vaults: Vec<PathBuf>,
    diagnostics: Option<painit_core::VaultHealth>,
    diagnostics_loading: bool,
    encrypted_files: Vec<String>,
    encrypted_loading: bool,
    recovery_note: Option<NoteId>,
    recovery_entries: Vec<crate::backend::RecoverySnapshot>,
    recovery_selection: usize,
    recovery_preview: String,
    git_repo: Option<GitRepoView>,
    /// Counts Git requests, so that an answer to an older one is dropped.
    git_request: u64,
    git_activity: GitActivity,
    git_note: Option<NoteId>,
    git_history: Vec<GitCommit>,
    git_history_selection: Option<usize>,
    git_diff: Option<FileDiff>,
    composer_dont_ask_again: bool,
    popouts: Vec<PopoutWindow>,
    pending_popouts: BTreeMap<NoteId, u64>,
    workspace_windows: Vec<SecondaryWindow>,
    next_window_key: u64,
}

/// One open editable popout window tracked by the main workspace.
#[derive(Debug, Clone)]
struct PopoutWindow {
    note: NoteId,
    handle: gpui::WindowHandle<crate::popout::PopoutView>,
}

/// One graph tab's GPUI entity and its workspace subscription.
struct GraphTabView {
    entity: Entity<crate::graph_view::GraphView>,
    _subscription: Subscription,
}

/// Main-window state kept across `app:reload` while vault data is reread.
struct PendingReload {
    layout: Value,
    stacked_tabs: bool,
    pinned: Vec<String>,
    left_visible: bool,
    right_visible: bool,
    sidebar_tab: SidebarTab,
    search_query: String,
    search_folder: Option<String>,
    search_sort: SearchSortOrder,
    note_pane: NotePane,
    floating: Vec<FloatingWindowState>,
    zoom: f32,
}

/// Explicit on/off flag passed across window-management APIs.
///
/// The workspace lints reject `bool` function parameters, so two-state
/// window properties use this enum instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowFlag {
    /// The property is off.
    Off,
    /// The property is on.
    On,
}

impl WindowFlag {
    /// Returns whether the flag is on.
    #[must_use]
    pub(crate) const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

impl From<bool> for WindowFlag {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

/// One secondary workspace window with its own tabs and split panes.
struct SecondaryWindow {
    key: u64,
    workspace: Workspace,
    handle: Option<gpui::WindowHandle<crate::workspace_window::WorkspaceWindowView>>,
    /// Last observed desktop geometry, saved for the next launch.
    geometry: Option<WindowGeometry>,
    /// Whether the window was maximized.
    maximized: bool,
    /// Whether the window stays above other windows.
    always_on_top: bool,
}

/// The `app.json` editor options applied to the shared note editor.
///
/// Vault open and live Settings toggles both go through this snapshot, so
/// every editor option is applied in the same way in both paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EditorOptions {
    pub(super) indent: String,
    pub(super) vim: bool,
    pub(super) pairing: painit_core::text::Pairing,
    pub(super) chrome: crate::editor_preview::EditorChrome,
    pub(super) live_preview: bool,
    pub(super) folds: crate::editor_fold::FoldOptions,
    pub(super) auto_convert_html: bool,
    pub(crate) reading: crate::preview::ReadingOptions,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            indent: "    ".to_owned(),
            vim: false,
            pairing: painit_core::text::Pairing::default(),
            chrome: crate::editor_preview::EditorChrome::default(),
            live_preview: false,
            folds: crate::editor_fold::FoldOptions::default(),
            auto_convert_html: true,
            reading: crate::preview::ReadingOptions::default(),
        }
    }
}

impl EditorOptions {
    /// Derives every editor option from `app.json`, using the defaults for a
    /// vault that has no settings loaded yet.
    pub(crate) fn from_app(app: Option<&painit_core::settings::AppConfig>) -> Self {
        let Some(app) = app else {
            return Self::default();
        };
        Self {
            indent: app.editor_indent(),
            vim: app.vim_mode.unwrap_or(false),
            pairing: WorkspaceView::editor_pairing(app),
            chrome: crate::editor_preview::EditorChrome::from_app(app),
            live_preview: crate::editor_preview::EditorChrome::live_preview(app),
            folds: crate::editor_fold::FoldOptions::from_app(app),
            auto_convert_html: app.auto_convert_html.unwrap_or(true),
            reading: crate::preview::ReadingOptions::from_app(app),
        }
    }

    /// Applies every option to the text area immediately.
    pub(crate) fn apply(self, area: &mut TextArea, cx: &mut Context<TextArea>) {
        area.set_indent(self.indent, cx);
        area.set_vim_enabled(self.vim, cx);
        area.set_auto_pair(self.pairing, cx);
        area.set_chrome(self.chrome, cx);
        area.set_live_preview(self.live_preview, cx);
        area.set_fold_options(self.folds, cx);
        area.set_auto_convert_html(self.auto_convert_html, cx);
    }
}

impl std::fmt::Debug for WorkspaceView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkspaceView")
            .field("vault", &self.session.vault().map(painit_core::Vault::name))
            .field("overlay", &self.overlay)
            .field("tabs", &self.session.workspace().tab_count())
            .finish_non_exhaustive()
    }
}

impl WorkspaceView {
    /// Creates the workspace root view.
    pub fn new(cx: &mut Context<Self>, backend: Arc<dyn UiBackend>) -> Self {
        let session = Session::new(Arc::clone(&backend));
        let recent_vaults = backend.recent_vaults();
        let theme = Theme::from_definition(session.theme());
        let colors = TextAreaColors::from_theme(&theme);
        let input_colors = single_line_input_colors(&theme);
        let clipboard_backend = Arc::clone(&backend);
        let editor = cx.new(move |cx| {
            let mut area =
                TextArea::new(cx, InputMode::MultiLine, "Start writing Markdown…", colors);
            area.set_key_context("Editor");
            let native_backend = Arc::clone(&clipboard_backend);
            area.set_clipboard_reader(Arc::new(move || native_backend.read_native_clipboard()));
            area
        });
        let welcome_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "/path/to/vault", input_colors);
            area.set_key_context("DialogInput");
            area
        });
        let search_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Search notes…", input_colors);
            area.set_key_context("SearchInput");
            area
        });
        let backlink_filter_input = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::SingleLine, "Filter backlinks…", input_colors);
            area.set_key_context("SearchInput");
            area
        });
        let outline_filter_input = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::SingleLine, "Filter outline…", input_colors);
            area.set_key_context("SearchInput");
            area
        });
        let property_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Value", input_colors);
            area.set_key_context("DialogInput");
            area
        });
        let vault_replace_input = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::SingleLine, "Replace in vault…", input_colors);
            area.set_key_context("SearchInput");
            area
        });
        let palette_input = cx.new(|cx| {
            let mut area = TextArea::new(
                cx,
                InputMode::SingleLine,
                "Type a command or note…",
                input_colors,
            );
            area.set_key_context("PaletteInput");
            area
        });
        let dialog_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Name", input_colors);
            area.set_key_context("DialogInput");
            area
        });
        let git_message_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Commit message", input_colors);
            area.set_key_context("DialogInput");
            area
        });
        let inline_rename_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "", input_colors);
            area.set_key_context("InlineRename");
            area
        });
        let find_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Find", input_colors);
            area.set_key_context("FindInput");
            area
        });
        let replace_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Replace", input_colors);
            area.set_key_context("FindInput");
            area
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(
            &editor,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| this.on_editor_event(event, cx),
        ));
        subscriptions.push(cx.subscribe(
            &welcome_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { content } = event {
                    this.begin_open_vault(PathBuf::from(content), cx);
                }
            },
        ));
        subscriptions.push(cx.observe(&editor, |this: &mut Self, _editor, cx| {
            this.track_active_heading(cx);
        }));
        subscriptions.push(cx.subscribe(
            &search_input,
            |this: &mut Self, entity, event: &TextAreaEvent, cx| match event {
                TextAreaEvent::Changed { .. } => {
                    let content = entity.read(cx).content().to_owned();
                    this.schedule_search_debounce(content, cx);
                }
                TextAreaEvent::Submitted { content } => {
                    this.commit_search_query(content.clone(), cx);
                }
                TextAreaEvent::LinkActivated { .. }
                | TextAreaEvent::ContextMenuRequested { .. }
                | TextAreaEvent::PasteImage { .. }
                | TextAreaEvent::PasteFiles { .. } => {}
            },
        ));
        subscriptions.push(cx.subscribe(
            &backlink_filter_input,
            |this: &mut Self, entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Changed { .. } = event {
                    let content = entity.read(cx).content().to_owned();
                    if this.backlink_state.search_query != content {
                        this.backlink_state.search_query = content;
                        this.backlink_selection = None;
                        this.schedule_workspace_state_save(cx);
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &outline_filter_input,
            |this: &mut Self, entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Changed { .. } = event {
                    let content = entity.read(cx).content().to_owned();
                    if this.outline_filter != content {
                        this.outline_filter = content;
                        this.schedule_workspace_state_save(cx);
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &property_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { content } = event {
                    this.commit_property_edit(content, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &vault_replace_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { .. } = event {
                    this.vault_replace_all(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &palette_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| this.on_palette_event(event, cx),
        ));
        subscriptions.push(cx.subscribe(
            &dialog_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { content } = event {
                    this.submit_dialog(content.clone(), cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &git_message_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { .. } = event {
                    this.submit_git_commit(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &inline_rename_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { content } = event {
                    this.commit_inline_rename(content, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &find_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { .. } = event {
                    this.find_next(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &replace_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { .. } = event {
                    this.replace_current(cx);
                }
            },
        ));

        Self {
            backend,
            session,
            vault_listener: None,
            theme,
            editor,
            welcome_input,
            search_input,
            backlink_filter_input,
            outline_filter_input,
            property_input,
            vault_replace_input,
            palette_input,
            dialog_input,
            git_message_input,
            inline_rename_input,
            find_input,
            replace_input,
            plugin_inputs: BTreeMap::new(),
            plugin_subscriptions: BTreeMap::new(),
            subscriptions,
            overlay: Overlay::Welcome,
            inline_rename: None,
            pending_focus: Some(FocusTarget::Welcome),
            left_visible: true,
            right_visible: true,
            note_pane: NotePane::Outline,
            collapsed_groups: BTreeSet::new(),
            backlink_state: BacklinkPaneState::default(),
            doc_backlink_states: BTreeMap::new(),
            property_edit: None,
            workspace_state_save_task: None,
            active_heading: None,
            outline_auto_scroll: true,
            outline_show_search: false,
            outline_filter: String::new(),
            outline_scroll: gpui::ScrollHandle::new(),
            sidebar_tab: SidebarTab::Files,
            search_query: String::new(),
            tag_filter: None,
            search_folder: None,
            search_sort: SearchSortOrder::default(),
            search_explain: false,
            search_collapse_all: false,
            search_collapsed: HashSet::new(),
            search_extra_context: false,
            search_copy_show_path: false,
            search_copy_link: SearchLinkStyle::default(),
            search_copy_prefix: SearchListPrefix::default(),
            palette_selection: 0,
            palette_scroll: gpui::ScrollHandle::new(),
            live_embeds_key: None,
            backlink_times: RefCell::default(),
            suggest_popover: SuggestPopover::new(),
            slash_popover: SlashPopover::new(),
            focus_mode: false,
            typewriter: false,
            status_stats: None,
            find_visible: false,
            find_regex: false,
            find_case_sensitive: true,
            loading: false,
            status: "Ready".to_owned(),
            conflict: None,
            pending_conflicts: VecDeque::new(),
            settings_focus: cx.focus_handle(),
            conflict_focus: cx.focus_handle(),
            file_tree_focus: cx.focus_handle(),
            tag_list_focus: cx.focus_handle(),
            tag_selection: None,
            tag_scroll: gpui::ScrollHandle::new(),
            backlink_list_focus: cx.focus_handle(),
            backlink_selection: None,
            backlink_scroll: gpui::ScrollHandle::new(),
            workspace_focus: cx.focus_handle(),
            file_selection: None,
            file_order: Vec::new(),
            file_order_key: None,
            plugin_selection: 0,
            plugin_panels: Vec::new(),
            plugin_diagnostics: Vec::new(),
            watcher_diagnostics: VecDeque::new(),
            watcher_generation: 0,
            plugin_epoch: 0,
            plugin_catalog_epoch: 0,
            plugin_panel_epochs: BTreeMap::new(),
            plugin_event_epochs: BTreeMap::new(),
            loaded_note: None,
            loaded_tab: None,
            editor_generation: 0,
            note_histories: HashMap::new(),
            preview_cache: HashMap::new(),
            palette_cache: PaletteCache::default(),
            sidebar_cache: SidebarCache::default(),
            search_debounce_task: None,
            autosave_task: None,
            cache_flush_task: None,
            last_flushed_cache_key: None,
            resync_state: ResyncState::Idle,
            main_window: None,
            zoom_level: 0.0,
            window_state_save_task: None,
            pending_reload: None,
            text_scale: 1.0,
            left_sidebar_width: SIDEBAR_WIDTH,
            right_sidebar_width: SIDEBAR_WIDTH,
            sidebar_resize: None,
            expanded_folders: HashSet::new(),
            folder_state_version: 0,
            file_sort: FileSortOrder::default(),
            auto_reveal_active_file: true,
            revealed_active_note: None,
            pending_file_tree_scroll: None,
            file_tree_scroll: gpui::UniformListScrollHandle::new(),
            created_folders: BTreeSet::new(),
            bookmark_collapsed: BTreeSet::new(),
            pane_document: None,
            graph_views: HashMap::new(),
            graph_source_key: None,
            graph_current: None,
            slides_view: None,
            slides_subscription: None,
            canvas_views: HashMap::new(),
            bases_views: HashMap::new(),
            base_embeds: RefCell::new(HashMap::new()),
            pdf_views: HashMap::new(),
            external_subscriptions: HashMap::new(),
            dirty_externals: BTreeSet::new(),
            pinned_tabs: BTreeSet::new(),
            stacked_tabs: false,
            settings_tab: SettingsTab::General,
            update_state: UpdateState::Idle,
            hotkey_recording: None,
            hotkey_interceptor: None,
            hotkey_escape_consumed: false,
            pending_startup: None,
            pending_note: None,
            recent_vaults,
            diagnostics: None,
            diagnostics_loading: false,
            encrypted_files: Vec::new(),
            encrypted_loading: false,
            recovery_note: None,
            recovery_entries: Vec::new(),
            recovery_selection: 0,
            recovery_preview: String::new(),
            git_repo: None,
            git_request: 0,
            git_activity: GitActivity::Idle,
            git_note: None,
            git_history: Vec::new(),
            git_history_selection: None,
            git_diff: None,
            composer_dont_ask_again: false,
            popouts: Vec::new(),
            pending_popouts: BTreeMap::new(),
            workspace_windows: Vec::new(),
            next_window_key: 1,
        }
    }

    // ------------------------------------------------------------------
    // Session and vault flow
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Rendering helpers
    // ------------------------------------------------------------------

    fn action_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        self.styled_button(id, label, ButtonTone::Ghost, handler)
    }

    fn styled_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        tone: ButtonTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let button = div()
            .id(id)
            .flex_shrink_0()
            .whitespace_nowrap()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .on_click(handler)
            .child(label.into());
        match tone {
            ButtonTone::Ghost => button
                .text_color(theme.muted)
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground)),
            ButtonTone::Secondary => button
                .bg(theme.panel_alt)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.foreground)
                .hover(|style| {
                    style
                        .bg(theme.surface_highest)
                        .border_color(theme.border_focus)
                        .text_color(theme.foreground)
                }),
            ButtonTone::Primary => button
                .bg(theme.accent)
                .text_color(theme.on_primary)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .hover(|style| style.bg(theme.accent_hover).text_color(theme.on_primary)),
            ButtonTone::Danger => button
                .bg(theme.danger)
                .text_color(theme.on_danger)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .hover(|style| style.bg(theme.danger.opacity(0.86))),
            ButtonTone::Active => button
                .bg(theme.secondary_container)
                .border_1()
                .border_color(theme.border_focus)
                .text_color(theme.primary)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| {
                    style
                        .bg(theme.surface_highest)
                        .border_color(theme.border_focus)
                        .text_color(theme.primary)
                }),
        }
        .into_any_element()
    }

    fn recessed_input_well(&self, input: impl IntoElement) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(RADIUS_S))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
            .hover(|style| style.border_color(theme.border_focus))
            .child(input)
            .into_any_element()
    }

    fn style_modal_card<E: Styled>(&self, card: E, width: f32) -> E {
        let theme = self.theme;
        card.flex()
            .flex_col()
            .w(px(width))
            .rounded(px(RADIUS_L))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
    }

    fn render_toggle_switch(
        &self,
        id: impl Into<ElementId>,
        state: OnOff,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let enabled = state.is_on();
        let mut pill = div()
            .id(id)
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .w(px(38.0))
            .h(px(20.0))
            .px(px(2.0))
            .rounded_full()
            .border_1()
            .cursor_pointer()
            .on_click(handler);
        let thumb = div().size(px(14.0)).rounded_full().bg(if enabled {
            theme.on_primary
        } else {
            theme.muted
        });
        if enabled {
            pill = pill
                .justify_end()
                .bg(theme.accent)
                .border_color(theme.accent)
                .hover(|style| {
                    style
                        .bg(theme.accent_hover)
                        .border_color(theme.accent_hover)
                })
                .child(thumb);
        } else {
            pill = pill
                .justify_start()
                .bg(theme.surface_lowest)
                .border_color(theme.border)
                .hover(|style| style.bg(theme.panel_alt).border_color(theme.border_focus))
                .child(thumb);
        }
        pill.into_any_element()
    }

    fn rail_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        state: TabState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state == TabState::Active;
        let color = if active { theme.primary } else { theme.outline };
        let mut button = div()
            .id(id)
            .relative()
            .w_full()
            .h(px(34.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(handler);
        if active {
            button = button
                .bg(theme.hover)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(7.0))
                        .bottom(px(7.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                )
                .child(icon(icon_name, 16.0, color));
        } else {
            button = button
                .hover(|style| style.bg(theme.hover))
                .child(icon(icon_name, 16.0, color));
        }
        button.into_any_element()
    }

    fn sidebar_tab_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        state: TabState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state == TabState::Active;
        let color = if active { theme.primary } else { theme.muted };
        let mut button = div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.0))
            .rounded(px(RADIUS_S))
            .border_1()
            .cursor_pointer()
            .on_click(handler)
            .child(icon(icon_name, 16.0, color));
        if active {
            button = button
                .bg(theme.secondary_container)
                .border_color(theme.border);
        } else {
            button = button
                .border_color(gpui::transparent_black())
                .hover(|style| style.bg(theme.hover));
        }
        button.into_any_element()
    }

    // ------------------------------------------------------------------
    // Panes, tabs, and editor
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Overlays
    // ------------------------------------------------------------------
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_graph_views(cx);
        self.flush_focus(window, cx);
        if self.session.vault().is_some() {
            self.refresh_live_embeds(cx);
            self.refresh_sidebar_cache();
            self.refresh_preview_cache();
            self.refresh_status_statistics();
        }
        self.refresh_suggestions(cx);
        if matches!(self.overlay, Overlay::Palette(_)) {
            let _entries = self.ensure_palette_entries(cx);
        }
        let theme = self.theme;
        let mut root = div()
            .id("painit-root")
            .track_focus(&self.workspace_focus)
            .key_context("Workspace")
            .flex()
            .flex_col()
            .size_full()
            .font_family(crate::fonts::UI_FONT)
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::quick_switch))
            .on_action(cx.listener(Self::save_note_action))
            .on_action(cx.listener(Self::toggle_preview_action))
            .on_action(cx.listener(Self::toggle_left))
            .on_action(cx.listener(Self::toggle_right))
            .on_action(cx.listener(Self::new_note_action))
            .on_action(cx.listener(Self::split_right))
            .on_action(cx.listener(Self::split_down))
            .on_action(cx.listener(Self::close_tab_action))
            .on_action(cx.listener(Self::open_settings_action))
            .on_action(cx.listener(Self::find_action))
            .on_action(cx.listener(Self::replace_action))
            .on_action(cx.listener(Self::close_overlay_action))
            .on_action(cx.listener(Self::open_vault_action))
            .on_action(cx.listener(Self::next_tab_action))
            .on_action(cx.listener(Self::previous_tab_action))
            .on_action(cx.listener(Self::palette_up))
            .on_action(cx.listener(Self::palette_down))
            .on_action(cx.listener(Self::suggest_accept))
            .on_action(cx.listener(Self::suggest_accept_inside))
            .on_action(cx.listener(Self::suggest_typed))
            .on_action(cx.listener(Self::suggest_up))
            .on_action(cx.listener(Self::suggest_down))
            .on_action(cx.listener(Self::bookmark_active_action))
            .on_action(cx.listener(Self::remove_bookmark_action))
            .on_action(cx.listener(Self::show_backlinks_action))
            .on_action(cx.listener(Self::show_outline_action))
            .on_action(cx.listener(Self::show_tags_action))
            .on_action(cx.listener(Self::show_properties_action))
            .on_action(cx.listener(Self::show_all_properties_action))
            .on_action(cx.listener(Self::show_bookmarks_action))
            .on_action(cx.listener(Self::show_footnotes_action))
            .on_action(cx.listener(Self::toggle_focus_mode_action))
            .on_action(cx.listener(Self::toggle_typewriter_mode_action))
            .on_action(cx.listener(Self::insert_current_date_action))
            .on_action(cx.listener(Self::insert_current_time_action))
            .on_action(cx.listener(Self::open_graph_action))
            .on_action(cx.listener(Self::toggle_pin_action))
            .on_action(cx.listener(Self::toggle_stacked_action))
            .on_action(cx.listener(Self::open_help_action))
            .on_action(cx.listener(Self::vault_diagnostics_action))
            .on_action(cx.listener(Self::encrypt_current_note_action))
            .on_action(cx.listener(Self::encrypt_folder_action))
            .on_action(cx.listener(Self::show_encrypted_files_action))
            .on_action(cx.listener(Self::goto_tab1_action))
            .on_action(cx.listener(Self::goto_tab2_action))
            .on_action(cx.listener(Self::goto_tab3_action))
            .on_action(cx.listener(Self::goto_tab4_action))
            .on_action(cx.listener(Self::goto_tab5_action))
            .on_action(cx.listener(Self::goto_tab6_action))
            .on_action(cx.listener(Self::goto_tab7_action))
            .on_action(cx.listener(Self::goto_tab8_action))
            .on_action(cx.listener(Self::rename_active_note))
            .on_action(cx.listener(Self::merge_file_action))
            .on_action(cx.listener(Self::extract_selection_action))
            .on_action(cx.listener(Self::extract_heading_action))
            .on_action(cx.listener(Self::editor_command_action))
            .on_action(cx.listener(Self::core_command_action))
            .on_action(cx.listener(Self::zoom_in_action))
            .on_action(cx.listener(Self::zoom_out_action))
            .on_action(cx.listener(Self::actual_size_action))
            .on_action(cx.listener(Self::reload_app_action))
            .on_action(cx.listener(Self::toggle_always_on_top_action))
            .on_action(cx.listener(Self::toggle_plugins))
            .on_action(cx.listener(Self::conflict_reload_action))
            .on_action(cx.listener(Self::conflict_keep_local_action))
            .on_action(cx.listener(Self::conflict_save_copy_action))
            .on_action(cx.listener(Self::settings_up))
            .on_action(cx.listener(Self::settings_down))
            .on_action(cx.listener(Self::toggle_selected_plugin))
            .on_action(cx.listener(Self::focus_file_tree))
            .on_action(cx.listener(Self::file_tree_up))
            .on_action(cx.listener(Self::file_tree_down))
            .on_action(cx.listener(Self::file_tree_open))
            .on_drop(cx.listener(Self::on_external_paths_drop))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(Self::on_workspace_mouse_down),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(Self::on_workspace_mouse_down),
            )
            .on_mouse_move(cx.listener(Self::on_workspace_mouse_move))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(Self::on_workspace_mouse_up),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(Self::on_workspace_mouse_up),
            );

        if self.session.vault().is_none() {
            root = root
                .items_center()
                .justify_center()
                .child(self.render_welcome(cx));
        } else {
            root = root
                .child(self.render_body(cx))
                .child(self.render_status_bar(cx));
        }

        if self.loading {
            root = root.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .flex()
                    .justify_center()
                    .items_center()
                    .bg(theme.surface_lowest.opacity(0.76))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(20.0))
                            .py(px(12.0))
                            .rounded(px(RADIUS_L))
                            .bg(theme.surface_high)
                            .border_1()
                            .border_color(theme.border)
                            .shadow_lg()
                            .child(div().size(px(8.0)).rounded_full().bg(theme.accent))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child("Opening vault…"),
                            ),
                    ),
            );
        }

        root.child(self.render_overlay(window, cx))
    }
}
