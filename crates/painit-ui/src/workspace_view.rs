//! GPUI workspace shell: vault flow, sidebars, tabs, split panes, editor,
//! Command Palette, plugin manager, and conflict resolution.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Datelike as _, Timelike as _};
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable,
    HighlightStyle, IntoElement, ParentElement, SharedString, Styled, StyledText, Subscription,
    Task, Window, actions, div, prelude::*, px, rgba, uniform_list,
};
use painit_core::suggest::{
    self, Accept as SuggestAcceptKind, LinkFormat, Options as SuggestOptions, Suggestion,
    Vault as SuggestVault,
};
use painit_core::{
    Backlink, CommandId, DeclarativeUiNode, FullTextQuery, NoteId, NotePath, Pane, PaneId,
    PaneNode, PluginId, ResyncRequirement, SearchField, SearchResult, SplitAxis, Tab, TabDirection,
    TabId, UiEvent, UiPanel, VaultChangeBatch, ViewMode, Workspace,
};
use serde_json::{Value, json};

use crate::backend::{PluginTier, PluginToggle, UiBackend};
use crate::declarative::{DeclarativeCallbacks, render_node};
use crate::icons::{IconName, icon};
use crate::panes::{
    BookmarkRow, MentionMatch, MentionSection, OutlineEntry, PropertyRow, TagNode, bookmark_rows,
    outline, property_rows, tag_tree, unlinked_incoming, unlinked_outgoing,
};
use crate::preview::{
    EmbedResolver, LinkHandler, ParsedMarkdown, parse_markdown, render_parsed_markdown_scaled,
    render_parsed_markdown_with,
};
use crate::session::{
    ConflictKind, ConflictNotice, ConflictResolution, SaveMode, SaveOutcome, Session, SessionError,
    VaultCacheKey, VaultSnapshot, load_vault,
};
use crate::suggest_popover::SuggestPopover;
use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent, TextAreaHistory};
use crate::theme::{
    CONTENT_MAX_WIDTH, FONT_TEXT, FONT_UI_SMALL, FONT_UI_SMALLER, HEADER_HEIGHT,
    LINE_HEIGHT_NORMAL, RADIUS_L, RADIUS_M, RADIUS_S, RAIL_WIDTH, ROW_GAP, ROW_HEIGHT,
    SIDEBAR_WIDTH, SUBHEADER_HEIGHT, TAB_HEIGHT, TAB_MAX_WIDTH, TAB_MIN_WIDTH, TREE_INDENT, Theme,
};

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
        ShowBookmarks,
        OpenGraph,
        RenameActiveNote,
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
    ]
);

/// Window startup options owned by the composition root.
#[derive(Debug, Clone, Default)]
pub struct AppOptions {
    /// Vault opened automatically after the window appears.
    pub initial_vault: Option<PathBuf>,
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
    Plugins,
}

impl NotePane {
    const fn title(self) -> &'static str {
        match self {
            Self::Outline => "Outline",
            Self::Backlinks => "Backlinks",
            Self::Outgoing => "Outgoing links",
            Self::Properties => "Properties",
            Self::Plugins => "Plugins",
        }
    }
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
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .bg(self.theme.surface_high)
            .border_1()
            .border_color(self.theme.accent)
            .text_size(px(FONT_UI_SMALL))
            .text_color(self.theme.foreground)
            .child(self.label.clone())
    }
}

/// Resolves reading-view embeds against the open vault.
struct PreviewEmbedResolver<'a> {
    index: &'a painit_core::VaultIndex,
    root: &'a std::path::Path,
    source: Option<&'a str>,
}

impl EmbedResolver for PreviewEmbedResolver<'_> {
    fn resolve(&self, target: &str) -> Option<String> {
        self.source
            .and_then(|source| NotePath::parse(source).ok())
            .and_then(|source| self.index.resolve_link_from(target, &source))
            .map(|resolved| resolved.path().to_owned())
            .or_else(|| (self.root.join(target).is_file()).then(|| target.to_owned()))
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(path)).ok()
    }

    fn absolute(&self, path: &str) -> Option<PathBuf> {
        Some(self.root.join(path))
    }

    fn render_pdf_embed(&self, target: &str, theme: &Theme) -> Option<AnyElement> {
        Some(crate::rich::pdf_view::embed_in_vault(
            self.root.to_path_buf(),
            target,
            *theme,
        ))
    }
}

impl SettingsTab {
    const ALL: [Self; 10] = [
        Self::General,
        Self::Appearance,
        Self::Editor,
        Self::Files,
        Self::Hotkeys,
        Self::CorePlugins,
        Self::CommunityPlugins,
        Self::DailyNotes,
        Self::UniqueNotes,
        Self::FileRecovery,
    ];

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
}

impl AppToggle {
    const EDITOR: [Self; 14] = [
        Self::AutoPairBrackets,
        Self::AutoPairMarkdown,
        Self::SmartIndentList,
        Self::VimMode,
        Self::ShowInlineTitle,
        Self::ReadableLineLength,
        Self::StrictLineBreaks,
        Self::FoldHeading,
        Self::FoldIndent,
        Self::ShowLineNumber,
        Self::ShowIndentGuide,
        Self::RightToLeft,
        Self::LivePreview,
        Self::FocusNewTab,
    ];

    const FILES: [Self; 4] = [
        Self::PromptDelete,
        Self::AlwaysUpdateLinks,
        Self::UseMarkdownLinks,
        Self::ShowUnsupportedFiles,
    ];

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
        }
    }

    fn value(self, app: &painit_core::settings::AppConfig) -> bool {
        match self {
            Self::AutoPairBrackets => app.auto_pair_brackets.unwrap_or(true),
            Self::AutoPairMarkdown => app.auto_pair_markdown.unwrap_or(true),
            Self::SmartIndentList => app.smart_indent_list.unwrap_or(true),
            Self::VimMode => app.vim_mode.unwrap_or(false),
            Self::ShowInlineTitle => app.show_inline_title.unwrap_or(true),
            Self::ReadableLineLength => app.readable_line_length.unwrap_or(true),
            Self::StrictLineBreaks => app.strict_line_breaks.unwrap_or(false),
            Self::FoldHeading => app.fold_heading.unwrap_or(true),
            Self::FoldIndent => app.fold_indent.unwrap_or(true),
            Self::ShowLineNumber => app.show_line_number.unwrap_or(false),
            Self::ShowIndentGuide => app.show_indent_guide.unwrap_or(true),
            Self::RightToLeft => app.right_to_left.unwrap_or(false),
            Self::LivePreview => app.live_preview.unwrap_or(true),
            Self::FocusNewTab => app.focus_new_tab.unwrap_or(false),
            Self::PromptDelete => app.prompt_delete.unwrap_or(true),
            Self::AlwaysUpdateLinks => app.always_update_links.unwrap_or(true),
            Self::UseMarkdownLinks => app.use_markdown_links.unwrap_or(false),
            Self::ShowUnsupportedFiles => app.show_unsupported_files.unwrap_or(false),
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
    const FILES: [Self; 3] = [
        Self::NewFileLocation,
        Self::TrashOption,
        Self::NewLinkFormat,
    ];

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
                ("visible", "Visible"),
                ("hidden", "Hidden"),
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
}

impl SettingText {
    const DAILY: [Self; 3] = [Self::DailyFormat, Self::DailyFolder, Self::DailyTemplate];
    const UNIQUE: [Self; 3] = [Self::UniqueFormat, Self::UniqueFolder, Self::UniqueTemplate];
    const fn label(self) -> &'static str {
        match self {
            Self::DailyFormat => "Date format",
            Self::DailyFolder | Self::UniqueFolder => "New file location",
            Self::UniqueFormat => "Unique prefix format",
            Self::DailyTemplate | Self::UniqueTemplate => "Template file location",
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
        }
    }
}

/// Palette query mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaletteMode {
    Commands,
    Notes,
}

/// Modal overlay currently displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Overlay {
    None,
    Welcome,
    Palette(PaletteMode),
    Graph,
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
    },
    SidebarMenu {
        folder: Option<String>,
        position: gpui::Point<gpui::Pixels>,
    },
    ConfirmDelete(NoteId),
    ConfirmDeleteFolder(String),
    Recovery,
    Slides,
    Help,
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
    NewFolder,
    NewFolderIn(String),
    Move(NoteId),
    Duplicate(NoteId),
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
    Find,
    Replace,
    Settings,
    Conflict,
    ConfirmUnsaved,
    FileTree,
    Graph,
    External,
    Slides,
}

/// Maximum retained watcher diagnostics.
const MAX_WATCHER_DIAGNOSTICS: usize = 32;

/// Debounce interval for sidebar search input updates.
const SEARCH_DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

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

fn clamp_context_menu_position(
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
    Find,
    Replace,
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
    RemoveActiveBookmark,
    ShowBacklinks,
    ShowOutline,
    ShowTags,
    ShowProperties,
    ShowBookmarks,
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
    SlidesStart,
    PopoutActive,
    NewFolder,
    MoveFile,
    DuplicateFile,
    Help,
    GotoTab(usize),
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
        "bookmarks:unbookmark-current-view" => CoreCommand::RemoveActiveBookmark,
        "backlink:open" | "backlink:open-backlinks" => CoreCommand::ShowBacklinks,
        "outline:open" | "outline:open-for-current" => CoreCommand::ShowOutline,
        "tag-pane:open" => CoreCommand::ShowTags,
        "properties:open" | "properties:open-local" => CoreCommand::ShowProperties,
        "bookmarks:open" => CoreCommand::ShowBookmarks,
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
        "slides:start" => CoreCommand::SlidesStart,
        "workspace:open-in-new-window" | "editor:open-link-in-new-window" => {
            CoreCommand::PopoutActive
        }
        "file-explorer:new-folder" => CoreCommand::NewFolder,
        "file-explorer:move-file" => CoreCommand::MoveFile,
        "file-explorer:duplicate-file" => CoreCommand::DuplicateFile,
        _ => return None,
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
        canvas: bool,
        depth: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SearchCacheKey {
    index: IndexCacheKey,
    query: String,
    tag_filter: Option<String>,
}

#[derive(Debug, Default)]
struct SearchCache {
    key: Option<SearchCacheKey>,
    hits: Vec<SearchResult>,
}

#[derive(Debug, Default)]
struct TagsCache {
    key: Option<IndexCacheKey>,
    tags: Vec<(String, usize)>,
    tree: Vec<TagNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MentionCacheKey {
    index: IndexCacheKey,
    note: NoteId,
    revision: u64,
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

#[derive(Debug, Default)]
struct SidebarCache {
    file_tree: FileTreeCache,
    search: SearchCache,
    tags: TagsCache,
    backlinks: BacklinkCache,
    mentions: MentionCache,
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
    parsed: ParsedMarkdown,
}

/// Root GPUI view for the painit desktop application.
pub struct WorkspaceView {
    backend: Arc<dyn UiBackend>,
    session: Session,
    theme: Theme,
    editor: Entity<TextArea>,
    welcome_input: Entity<TextArea>,
    search_input: Entity<TextArea>,
    palette_input: Entity<TextArea>,
    dialog_input: Entity<TextArea>,
    inline_rename_input: Entity<TextArea>,
    find_input: Entity<TextArea>,
    replace_input: Entity<TextArea>,
    plugin_inputs: BTreeMap<String, Entity<TextArea>>,
    plugin_subscriptions: BTreeMap<String, Subscription>,
    _subscriptions: Vec<Subscription>,
    overlay: Overlay,
    inline_rename: Option<InlineRename>,
    pending_focus: Option<FocusTarget>,
    left_visible: bool,
    right_visible: bool,
    note_pane: NotePane,
    collapsed_groups: BTreeSet<NotePaneGroup>,
    /// Source line of the outline entry the caret is under.
    active_heading: Option<u32>,
    sidebar_tab: SidebarTab,
    search_query: String,
    tag_filter: Option<String>,
    palette_selection: usize,
    suggest_popover: SuggestPopover,
    find_visible: bool,
    loading: bool,
    status: String,
    conflict: Option<ConflictNotice>,
    pending_conflicts: VecDeque<ConflictNotice>,
    settings_focus: FocusHandle,
    conflict_focus: FocusHandle,
    file_tree_focus: FocusHandle,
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
    note_histories: HashMap<NoteId, TextAreaHistory>,
    preview_cache: HashMap<NoteId, CachedPreview>,
    palette_cache: PaletteCache,
    sidebar_cache: SidebarCache,
    search_debounce_task: Option<Task<()>>,
    resync_state: ResyncState,
    text_scale: f32,
    left_sidebar_width: f32,
    right_sidebar_width: f32,
    sidebar_resize: Option<SidebarResize>,
    expanded_folders: HashSet<String>,
    folder_state_version: u64,
    created_folders: BTreeSet<String>,
    bookmark_collapsed: BTreeSet<String>,
    pane_document: Option<PaneDocument>,
    graph_view: Option<Entity<crate::graph_view::GraphView>>,
    graph_subscription: Option<Subscription>,
    slides_view: Option<Entity<crate::slides_view::SlidesView>>,
    slides_subscription: Option<Subscription>,
    canvas_views: HashMap<NoteId, Entity<crate::canvas_view::CanvasView>>,
    bases_views: HashMap<NoteId, Entity<crate::bases_view::BasesView>>,
    pdf_views: HashMap<NoteId, Entity<crate::rich::pdf_view::PdfView>>,
    external_subscriptions: HashMap<NoteId, Subscription>,
    dirty_externals: BTreeSet<NoteId>,
    pinned_tabs: BTreeSet<TabId>,
    stacked_tabs: bool,
    settings_tab: SettingsTab,
    pending_startup: Option<crate::startup::StartupRequest>,
    pending_note: Option<String>,
    recovery_note: Option<NoteId>,
    recovery_entries: Vec<crate::backend::RecoverySnapshot>,
    recovery_selection: usize,
    recovery_preview: String,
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
        let theme = Theme::from_definition(session.theme());
        let colors = TextAreaColors::from_theme(&theme);
        let input_colors = single_line_input_colors(&theme);
        let editor = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::MultiLine, "Start writing Markdown…", colors);
            area.set_key_context("Editor");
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
                TextAreaEvent::LinkActivated { .. } => {}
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
            theme,
            editor,
            welcome_input,
            search_input,
            palette_input,
            dialog_input,
            inline_rename_input,
            find_input,
            replace_input,
            plugin_inputs: BTreeMap::new(),
            plugin_subscriptions: BTreeMap::new(),
            _subscriptions: subscriptions,
            overlay: Overlay::Welcome,
            inline_rename: None,
            pending_focus: Some(FocusTarget::Welcome),
            left_visible: true,
            right_visible: true,
            note_pane: NotePane::Outline,
            collapsed_groups: BTreeSet::new(),
            active_heading: None,
            sidebar_tab: SidebarTab::Files,
            search_query: String::new(),
            tag_filter: None,
            palette_selection: 0,
            suggest_popover: SuggestPopover::new(),
            find_visible: false,
            loading: false,
            status: "Ready".to_owned(),
            conflict: None,
            pending_conflicts: VecDeque::new(),
            settings_focus: cx.focus_handle(),
            conflict_focus: cx.focus_handle(),
            file_tree_focus: cx.focus_handle(),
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
            resync_state: ResyncState::Idle,
            text_scale: 1.0,
            left_sidebar_width: SIDEBAR_WIDTH,
            right_sidebar_width: SIDEBAR_WIDTH,
            sidebar_resize: None,
            expanded_folders: HashSet::new(),
            folder_state_version: 0,
            created_folders: BTreeSet::new(),
            bookmark_collapsed: BTreeSet::new(),
            pane_document: None,
            graph_view: None,
            graph_subscription: None,
            slides_view: None,
            slides_subscription: None,
            canvas_views: HashMap::new(),
            bases_views: HashMap::new(),
            pdf_views: HashMap::new(),
            external_subscriptions: HashMap::new(),
            dirty_externals: BTreeSet::new(),
            pinned_tabs: BTreeSet::new(),
            stacked_tabs: false,
            settings_tab: SettingsTab::General,
            pending_startup: None,
            pending_note: None,
            recovery_note: None,
            recovery_entries: Vec::new(),
            recovery_selection: 0,
            recovery_preview: String::new(),
        }
    }

    // ------------------------------------------------------------------
    // Session and vault flow
    // ------------------------------------------------------------------

    /// Opens a vault supplied by the composition root at startup.
    pub fn open_initial_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.begin_open_vault(path, cx);
    }

    /// Applies a CLI, URI, or single-instance startup request.
    pub fn apply_startup_request(
        &mut self,
        request: crate::startup::StartupRequest,
        cx: &mut Context<Self>,
    ) {
        let vault_matches = request.vault.as_ref().is_none_or(|root| {
            self.session
                .vault_root()
                .is_some_and(|current| current == root.as_path())
        });
        if !vault_matches {
            if let Some(root) = request.vault.clone() {
                self.pending_startup = Some(request);
                self.begin_open_vault(root, cx);
                return;
            }
        }
        self.apply_startup_action(request, cx);
    }

    fn apply_startup_action(
        &mut self,
        request: crate::startup::StartupRequest,
        cx: &mut Context<Self>,
    ) {
        if let Some(note) = request.note {
            self.open_note_at_path(&note, cx);
        }
        if let Some(search) = request.search {
            self.left_visible = true;
            self.sidebar_tab = SidebarTab::Search;
            self.search_query.clone_from(&search);
            self.search_input
                .update(cx, |input, cx| input.set_content(search, cx));
            self.pending_focus = Some(FocusTarget::Search);
            cx.notify();
        }
    }

    /// Opens a vault-relative note path, or a note name the index resolves.
    ///
    /// When no vault is loaded yet the path is remembered and applied once the
    /// initial vault finishes loading.
    pub fn open_note_at_path(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.session.index().is_none() {
            self.pending_note = Some(path.to_owned());
            return;
        }
        let trimmed = path.trim().trim_start_matches('/');
        if trimmed.is_empty() {
            return;
        }
        if let Ok(note_path) = NotePath::parse(trimmed) {
            let note = NoteId::from_path(&note_path);
            if self
                .session
                .index()
                .is_some_and(|index| index.contains(&note))
            {
                self.open_note(note, cx);
                return;
            }
        }
        let resolved = self
            .session
            .index()
            .and_then(|index| index.resolve_link(trimmed));
        if let Some(note) = resolved {
            self.open_note(note, cx);
            return;
        }
        if external_kind(std::path::Path::new(trimmed)).is_some() {
            self.open_external(PathBuf::from(trimmed), cx);
            return;
        }
        self.status = format!("No note found for {trimmed}");
        cx.notify();
    }

    fn begin_open_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path.as_os_str().is_empty() {
            self.status = "Enter a vault directory".to_owned();
            cx.notify();
            return;
        }
        if self.has_unsaved_changes() {
            self.overlay = Overlay::ConfirmUnsaved(UnsavedAction::OpenVault(path));
            self.pending_focus = Some(FocusTarget::ConfirmUnsaved);
            self.status = "Save changes before switching vaults?".to_owned();
            cx.notify();
            return;
        }
        self.start_open_vault(path, cx);
    }

    fn start_open_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.exists()
            && let Err(error) = self.backend.create_vault(&path)
        {
            self.status = format!("Could not create vault: {error}");
            self.overlay = Overlay::Welcome;
            self.pending_focus = Some(FocusTarget::Welcome);
            cx.notify();
            return;
        }
        self.loading = true;
        self.status = format!("Opening {}…", path.display());
        self.overlay = Overlay::None;
        self.inline_rename = None;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { load_vault(backend.as_ref(), path) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_open_vault(result, cx));
        })
        .detach();
        cx.notify();
    }

    fn finish_open_vault(
        &mut self,
        result: Result<VaultSnapshot, SessionError>,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        self.watcher_diagnostics.clear();
        match result {
            Ok(snapshot) => {
                if let Err(error) = self.session.apply_snapshot(snapshot) {
                    self.status = format!("Could not initialize vault: {error}");
                    self.overlay = Overlay::Welcome;
                    self.pending_focus = Some(FocusTarget::Welcome);
                    cx.notify();
                    return;
                }
                self.note_histories.clear();
                self.preview_cache.clear();
                self.palette_cache = PaletteCache::default();
                self.sidebar_cache = SidebarCache::default();
                self.expanded_folders.clear();
                self.folder_state_version = 0;
                self.created_folders.clear();
                self.suggest_popover.clear();
                self.search_debounce_task = None;
                self.inline_rename = None;
                self.loaded_note = None;
                self.loaded_tab = None;
                self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
                self.plugin_event_epochs.clear();
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_vault_settings(cx);
                self.apply_theme_to_inputs(cx);
                self.left_visible = true;
                self.right_visible = true;
                self.sidebar_tab = SidebarTab::Files;
                self.status = self.session.status().to_owned();
                self.refresh_plugin_panels(PanelRefreshScope::All, cx);
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                if self.session.active_note().is_some() {
                    self.pending_focus = Some(self.note_focus_target());
                } else {
                    self.prepare_file_tree_focus(cx);
                }
                self.start_watcher(cx);
                let saved_workspace = self
                    .session
                    .vault_settings()
                    .and_then(|settings| settings.workspaces.as_ref())
                    .is_some_and(|workspaces| workspaces.active.is_some());
                if saved_workspace && self.session.workspace().tab_count() == 0 {
                    self.load_workspace(cx);
                }
                if let Some(request) = self.pending_startup.take() {
                    self.apply_startup_action(request, cx);
                } else if let Some(note) = self.pending_note.take() {
                    self.open_note_at_path(&note, cx);
                }
            }
            Err(error) => {
                self.status = format!("Could not open vault: {error}");
                self.overlay = Overlay::Welcome;
                self.pending_focus = Some(FocusTarget::Welcome);
            }
        }
        cx.notify();
    }

    /// Applies the configuration loaded from `<vault>/.painit/`.
    ///
    /// `appearance.json` controls the editor body size, `app.json` controls
    /// indentation, and a non-empty `hotkeys.json` becomes a user keymap layer
    /// added after the built-in bindings so it takes precedence.
    fn apply_vault_settings(&mut self, cx: &mut Context<Self>) {
        let settings = self.session.vault_settings().cloned();
        for diagnostic in settings
            .as_ref()
            .map_or_else(Vec::new, |settings| settings.diagnostics.clone())
        {
            self.record_watcher_diagnostic(format!("Settings: {diagnostic}"));
        }
        let (base_font_size, indent) = settings.as_ref().map_or_else(
            || (FONT_TEXT, "    ".to_owned()),
            |settings| {
                let base = settings
                    .base_font_size()
                    .filter(|size| (10.0..=32.0).contains(size))
                    .unwrap_or(FONT_TEXT);
                (base, settings.editor_indent())
            },
        );
        self.text_scale = base_font_size / FONT_TEXT;
        let vim = settings
            .as_ref()
            .and_then(|settings| settings.app.vim_mode)
            .unwrap_or(false);
        let app = settings.as_ref().map(|settings| &settings.app);
        let chrome = app
            .map(crate::editor_preview::EditorChrome::from_app)
            .unwrap_or_default();
        let live_preview = app.is_some_and(crate::editor_preview::EditorChrome::live_preview);
        let fold_options = app
            .map(crate::editor_fold::FoldOptions::from_app)
            .unwrap_or_default();
        let editor = self.editor.clone();
        let theme = self.theme;
        let resolver = self.live_embed_resolver();
        editor.update(cx, |area, cx| {
            area.set_font_metrics(
                px(base_font_size),
                px(base_font_size * LINE_HEIGHT_NORMAL),
                cx,
            );
            area.set_indent(indent, cx);
            area.set_vim_enabled(vim, cx);
            area.set_chrome(chrome, cx);
            area.set_live_preview(live_preview, cx);
            area.set_fold_options(fold_options, cx);
            area.set_theme(theme, cx);
            area.set_embed_source(resolver, cx);
        });
        crate::bind_vault_hotkeys(cx, Some(self.session.commands()));
    }

    /// The vault-backed embed resolver Live Preview widgets read images and
    /// nested notes through.
    fn live_embed_resolver(&self) -> Option<Rc<dyn crate::preview::EmbedResolver>> {
        let root = self.session.vault_root()?.to_path_buf();
        let index = self.session.index()?;
        let notes = index
            .notes()
            .map(|note| note.path().as_str().to_owned())
            .collect();
        let attachments = index.attachments().map(ToOwned::to_owned).collect();
        Some(Rc::new(crate::editor_widgets::LiveEmbedResolver::new(
            root,
            notes,
            attachments,
        )))
    }

    fn start_watcher(&mut self, cx: &mut Context<Self>) {
        // Invalidate older watcher tasks before the feed lookup can fail so a
        // stale task never keeps polling the previous vault.
        self.watcher_generation = self.watcher_generation.wrapping_add(1);
        let generation = self.watcher_generation;
        let Some(feed) = self.session.change_feed() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                let feed = Arc::clone(&feed);
                let drained = cx
                    .background_spawn(async move { feed.wait_changed(Duration::from_secs(30)) })
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.watcher_generation != generation {
                            return false;
                        }
                        match drained {
                            Ok(batch) => this.handle_change_batch(batch, cx),
                            Err(error) => {
                                this.record_watcher_diagnostic(format!("Watcher error: {error}"));
                                this.status = format!("Watcher error: {error}");
                                cx.notify();
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_change_batch(&mut self, batch: VaultChangeBatch, cx: &mut Context<Self>) {
        let resync = batch.resync == ResyncRequirement::Required;
        let had_errors = !batch.errors.is_empty();
        for diagnostic in batch.errors {
            self.record_watcher_diagnostic(diagnostic);
        }
        let update = self.session.apply_external_changes(batch.changes);
        if update.is_empty() {
            if had_errors {
                self.status = "Vault watcher reported an issue".to_owned();
                cx.notify();
            }
            if resync {
                self.request_resync(cx);
            }
            return;
        }
        for diagnostic in update.diagnostics {
            self.record_watcher_diagnostic(diagnostic);
        }
        self.status = self.session.status().to_owned();
        for note in update.reloaded.iter().chain(&update.removed) {
            self.note_histories.remove(note);
            self.preview_cache.remove(note);
        }
        let active = self.session.active_note().cloned();
        if active
            .as_ref()
            .is_some_and(|note| update.reloaded.contains(note) || update.removed.contains(note))
        {
            self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        } else if self.loaded_note.as_ref() != active.as_ref() {
            self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        }
        self.sync_file_selection();
        for conflict in update.conflicts {
            self.queue_conflict(conflict, cx);
        }
        if resync {
            self.request_resync(cx);
        }
        cx.notify();
    }

    fn request_resync(&mut self, cx: &mut Context<Self>) {
        if self.resync_state == ResyncState::Running {
            self.resync_state = ResyncState::PendingFollowup;
            return;
        }
        let Some(root) = self.session.vault().map(|vault| vault.root().to_path_buf()) else {
            self.resync_state = ResyncState::Idle;
            return;
        };
        self.resync_state = ResyncState::Running;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { load_vault(backend.as_ref(), root) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_resync(result, cx));
        })
        .detach();
    }

    fn finish_resync(
        &mut self,
        result: Result<VaultSnapshot, SessionError>,
        cx: &mut Context<Self>,
    ) {
        let followup = self.resync_state == ResyncState::PendingFollowup;
        self.resync_state = ResyncState::Idle;
        match result {
            Ok(snapshot) => match self.session.apply_resync_snapshot(snapshot) {
                Ok(update) => {
                    for diagnostic in update.diagnostics {
                        self.record_watcher_diagnostic(diagnostic);
                    }
                    self.status = self.session.status().to_owned();
                    for note in update.reloaded.iter().chain(&update.removed) {
                        self.note_histories.remove(note);
                        self.preview_cache.remove(note);
                    }
                    let active = self.session.active_note().cloned();
                    if active.as_ref().is_some_and(|note| {
                        update.reloaded.contains(note) || update.removed.contains(note)
                    }) {
                        self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                    } else if self.loaded_note.as_ref() != active.as_ref() {
                        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                    }
                    self.sync_file_selection();
                    for conflict in update.conflicts {
                        self.queue_conflict(conflict, cx);
                    }
                }
                Err(error) => self.record_watcher_diagnostic(format!("Resync failed: {error}")),
            },
            Err(error) => self.record_watcher_diagnostic(format!("Resync failed: {error}")),
        }
        if followup {
            self.request_resync(cx);
        }
        cx.notify();
    }

    /// Records one watcher diagnostic, deduplicating and capping the history.
    fn record_watcher_diagnostic(&mut self, message: impl Into<SharedString>) {
        let message = message.into();
        if self.watcher_diagnostics.contains(&message) {
            return;
        }
        if self.watcher_diagnostics.len() >= MAX_WATCHER_DIAGNOSTICS {
            let _dropped = self.watcher_diagnostics.pop_front();
        }
        self.watcher_diagnostics.push_back(message);
    }

    fn queue_conflict(&mut self, conflict: ConflictNotice, cx: &mut Context<Self>) {
        self.pending_conflicts.push_back(conflict);
        self.show_next_conflict(cx);
    }

    fn block_for_conflict(&mut self, cx: &mut Context<Self>) -> bool {
        if self.conflict.is_some() {
            self.overlay = Overlay::Conflict;
            self.pending_focus = Some(FocusTarget::Conflict);
            self.status = "Resolve the external edit first".to_owned();
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Blocks workspace-level shortcuts while an overlay owns the window,
    /// restoring focus to the overlay's input so the key cannot act behind it.
    fn block_for_overlay(&mut self, cx: &mut Context<Self>) -> bool {
        if self.conflict.is_some() {
            return self.block_for_conflict(cx);
        }
        let Some(target) = overlay_focus_target(&self.overlay) else {
            return false;
        };
        self.pending_focus = Some(target);
        cx.notify();
        true
    }

    fn show_next_conflict(&mut self, cx: &mut Context<Self>) {
        if self.conflict.is_some() {
            return;
        }
        if let Some(next) = self.pending_conflicts.pop_front() {
            self.status = format!("External edit detected in {}", next.path.as_str());
            self.conflict = Some(next);
            self.overlay = Overlay::Conflict;
            self.pending_focus = Some(FocusTarget::Conflict);
        } else {
            self.overlay = Overlay::None;
            self.sync_file_selection();
            if self.session.active_note().is_some() {
                self.pending_focus = Some(self.note_focus_target());
            } else {
                self.prepare_file_tree_focus(cx);
            }
        }
    }

    /// Repaints the outline when the caret enters another section.
    fn track_active_heading(&mut self, cx: &mut Context<Self>) {
        let caret = self.editor.read(cx).cursor_position().line;
        let active = self
            .pane_document
            .as_ref()
            .and_then(|document| heading_at_line(&document.outline, caret));
        if self.active_heading != active {
            self.active_heading = active;
            if self.right_visible && self.note_pane == NotePane::Outline {
                cx.notify();
            }
        }
    }

    fn on_editor_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
        if let TextAreaEvent::LinkActivated { target } = event {
            self.open_link(target.clone(), cx);
            return;
        }
        if let TextAreaEvent::Changed { generation } = event {
            if *generation != self.editor_generation {
                return;
            }
            let Some(loaded) = self.loaded_note.clone() else {
                return;
            };
            if self.session.active_note() != Some(&loaded) {
                return;
            }
            let content = self.editor.read(cx).content().to_owned();
            let modified = self.session.set_note_content(&loaded, content);
            let next_status = if modified {
                "Unsaved changes"
            } else {
                self.session.status()
            };
            let status_changed = self.status != next_status;
            if status_changed {
                self.status = next_status.to_owned();
            }
            // The editor repaints itself. Notify the workspace only when it has
            // something new to show, avoiding a full shell render per keystroke.
            self.refresh_suggestions(cx);
            let note_pane_follows_text = self.right_visible
                && matches!(self.note_pane, NotePane::Outline | NotePane::Properties);
            if status_changed
                || note_pane_follows_text
                || !self.suggest_popover.is_empty()
                || self.has_visible_preview()
            {
                cx.notify();
            }
        }
    }

    fn commit_active_preedit(&mut self, cx: &mut Context<Self>) {
        if self.loaded_note.is_some() {
            self.editor.update(cx, TextArea::commit_preedit);
        }
    }

    fn sync_editor(&mut self, mode: EditorSyncMode, cx: &mut Context<Self>) {
        if let Some(tab_id) = self.loaded_tab
            && let Some(tab) = self.session.workspace_mut().tab_mut(tab_id)
        {
            let cursor = self.editor.read(cx).cursor_position();
            tab.set_cursor(Some(cursor));
        }
        let next_tab = self
            .session
            .workspace()
            .focused_tab()
            .map(|tab| (tab.id(), tab.cursor()));
        let next_tab_id = next_tab.map(|(tab, _)| tab);
        let next_note = self.session.active_note().cloned();

        if mode == EditorSyncMode::PreserveIfUnchanged {
            if self.loaded_tab == next_tab_id && self.loaded_note == next_note {
                return;
            }
            if self.loaded_note == next_note {
                self.loaded_tab = next_tab_id;
                if let Some((_, Some(cursor))) = next_tab {
                    self.editor
                        .update(cx, |editor, cx| editor.set_cursor_position(cursor, cx));
                }
                return;
            }
            if let Some(outgoing) = self.loaded_note.take() {
                let history = self.editor.update(cx, |editor, _cx| editor.take_history());
                if history.is_empty() {
                    self.note_histories.remove(&outgoing);
                } else {
                    self.note_histories.insert(outgoing, history);
                }
            }
        } else if let Some(active) = &next_note {
            self.note_histories.remove(active);
            self.preview_cache.remove(active);
        }

        let content = next_note
            .as_ref()
            .and_then(|note| self.session.note_content(note).map(ToOwned::to_owned))
            .unwrap_or_default();
        self.loaded_note = next_note.clone();
        self.loaded_tab = next_tab_id;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        let generation = self.editor_generation;
        let restored_history = next_note
            .as_ref()
            .and_then(|note| self.note_histories.remove(note));
        let colors = TextAreaColors::from_theme(&self.theme);
        self.editor.update(cx, |editor, cx| {
            editor.set_colors(colors, cx);
            editor.load_content_with_generation(content, generation, cx);
            if let Some(history) = restored_history {
                editor.restore_history(history);
            }
            if let Some((_, Some(cursor))) = next_tab {
                editor.set_cursor_position(cursor, cx);
            }
        });
    }

    fn apply_theme_to_inputs(&mut self, cx: &mut Context<Self>) {
        let colors = TextAreaColors::from_theme(&self.theme);
        self.editor
            .update(cx, |area, cx| area.set_colors(colors, cx));
        let input_colors = single_line_input_colors(&self.theme);
        for input in [
            self.welcome_input.clone(),
            self.search_input.clone(),
            self.palette_input.clone(),
            self.dialog_input.clone(),
            self.inline_rename_input.clone(),
            self.find_input.clone(),
            self.replace_input.clone(),
        ] {
            input.update(cx, |area, cx| area.set_colors(input_colors, cx));
        }
        for input in self.plugin_inputs.values() {
            input.update(cx, |area, cx| area.set_colors(input_colors, cx));
        }
        let theme = self.theme;
        for view in self.canvas_views.values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
        for view in self.bases_views.values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
        for view in self.pdf_views.values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
    }

    fn open_note(&mut self, note: NoteId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.commit_active_preedit(cx);
        let selection = note.clone();
        match self.session.open_note(note) {
            Ok(tab) => {
                self.apply_default_view(tab);
                self.file_selection = Some(selection);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn activate_tab(&mut self, tab: TabId, note: NoteId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.loaded_tab == Some(tab) && self.loaded_note.as_ref() == Some(&note) {
            self.overlay = Overlay::None;
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
            return;
        }
        self.commit_active_preedit(cx);
        if let Err(error) = self.session.workspace_mut().activate_tab(tab) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        self.session.ensure_draft(&note);
        self.file_selection = Some(note);
        self.overlay = Overlay::None;
        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        self.pending_focus = Some(self.note_focus_target());
        self.status = self.session.status().to_owned();
        cx.notify();
    }

    fn focus_pane(&mut self, pane_id: PaneId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.workspace().focused_pane_id() == pane_id {
            return;
        }
        self.commit_active_preedit(cx);
        if let Err(error) = self.session.workspace_mut().focus_pane(pane_id) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        if let Some(note) = self.session.active_note().cloned() {
            self.session.ensure_draft(&note);
        }
        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        self.sync_file_selection();
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    fn close_tab(&mut self, tab: TabId, note: &NoteId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.pinned_tabs.contains(&tab) {
            self.status = "Unpin the tab before closing it".to_owned();
            cx.notify();
            return;
        }
        let closed_kind = if self.loaded_tab == Some(tab) {
            self.commit_active_preedit(cx);
            ClosedTabKind::Active
        } else {
            ClosedTabKind::Background
        };
        let external_dirty = self
            .canvas_views
            .get(note)
            .is_some_and(|view| view.read(cx).is_dirty())
            || self
                .bases_views
                .get(note)
                .is_some_and(|view| view.read(cx).is_dirty());
        if (external_dirty || self.session.is_dirty(note))
            && self.session.workspace().find_tabs_by_note(note).len() <= 1
        {
            self.overlay = Overlay::ConfirmUnsaved(UnsavedAction::CloseTab {
                tab,
                note: note.clone(),
            });
            self.pending_focus = Some(FocusTarget::ConfirmUnsaved);
            self.status = "Save changes before closing?".to_owned();
            cx.notify();
            return;
        }
        if let Err(error) = self.session.close_tab(tab) {
            self.status = error.to_string();
        } else {
            self.pinned_tabs.remove(&tab);
            self.finish_close_tab(note, closed_kind, cx);
            self.status = "Tab closed".to_owned();
        }
        cx.notify();
    }

    fn finish_close_tab(
        &mut self,
        note: &NoteId,
        closed_kind: ClosedTabKind,
        cx: &mut Context<Self>,
    ) {
        let still_open = self
            .session
            .workspace()
            .tabs()
            .any(|candidate| candidate.note() == note);
        if !still_open {
            self.note_histories.remove(note);
            self.preview_cache.remove(note);
            self.canvas_views.remove(note);
            self.bases_views.remove(note);
            self.pdf_views.remove(note);
            self.external_subscriptions.remove(note);
            self.dirty_externals.remove(note);
        }
        if closed_kind == ClosedTabKind::Active {
            self.loaded_tab = None;
            if !still_open {
                self.loaded_note = None;
            }
            self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
            if self.session.active_note().is_some() {
                self.pending_focus = Some(self.note_focus_target());
            } else {
                self.prepare_file_tree_focus(cx);
            }
        }
        self.sync_file_selection();
    }

    fn save_active(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        if self.canvas_views.contains_key(&note) || self.bases_views.contains_key(&note) {
            let _saved = self.save_external(&note, cx);
            cx.notify();
            return;
        }
        if self.pdf_views.contains_key(&note) {
            self.status = "PDF is read-only".to_owned();
            cx.notify();
            return;
        }
        // Commit any open IME composition before the draft is written.
        self.editor.update(cx, TextArea::commit_preedit);
        let _snapshotted = self.session.save_recovery_snapshot(&note);
        match self.session.save_note(&note, SaveMode::CheckConflict) {
            Ok(SaveOutcome::Saved(_digest)) => {
                self.status = self.session.status().to_owned();
            }
            Ok(SaveOutcome::Conflict {
                path,
                kind,
                expected,
                observed,
            }) => {
                self.queue_conflict(
                    ConflictNotice {
                        note,
                        path,
                        kind,
                        expected,
                        observed,
                    },
                    cx,
                );
                self.status = match kind {
                    ConflictKind::Modified => "The note changed on disk".to_owned(),
                    ConflictKind::Deleted => "The note was deleted on disk".to_owned(),
                };
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn resolve_conflict(&mut self, resolution: ConflictResolution, cx: &mut Context<Self>) {
        let Some(conflict) = self.conflict.take() else {
            self.overlay = Overlay::None;
            cx.notify();
            return;
        };
        match self
            .session
            .resolve_conflict(&conflict.note, resolution, conflict.kind)
        {
            Ok(copy) => {
                self.status = self.session.status().to_owned();
                if let Some(copy) = copy {
                    self.status = format!("Preserved conflict copy at {}", copy.as_str());
                }
                let mutating_content = !matches!(resolution, ConflictResolution::KeepLocal);
                if mutating_content {
                    self.note_histories.remove(&conflict.note);
                    self.preview_cache.remove(&conflict.note);
                }
                if mutating_content && self.loaded_note.as_ref() == Some(&conflict.note) {
                    self.loaded_note = None;
                    self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                } else if self.loaded_note.as_ref() != self.session.active_note() {
                    self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                }
                self.show_next_conflict(cx);
            }
            Err(error) => {
                self.status = error.to_string();
                self.conflict = Some(conflict);
                // Restore the overlay as well: the conflict invariant is that a
                // present notice always owns the window.
                self.overlay = Overlay::Conflict;
            }
        }
        cx.notify();
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(tab) = self.session.workspace_mut().tab_mut(tab) else {
            return;
        };
        let next = match tab.view() {
            ViewMode::Source => ViewMode::Preview,
            ViewMode::Preview => ViewMode::Source,
        };
        tab.set_view(next);
        if matches!(self.overlay, Overlay::None) {
            self.pending_focus = Some(match next {
                ViewMode::Source => FocusTarget::Editor,
                ViewMode::Preview => FocusTarget::Workspace,
            });
        }
        cx.notify();
    }

    fn create_note(&mut self, path: NotePath, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        let parent = path.parent().map(str::to_owned);
        match self.session.create_note(path) {
            Ok(note) => {
                if let Some(parent) = parent.as_deref() {
                    self.expand_folder_and_ancestors(parent);
                }
                if let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) {
                    self.apply_default_view(tab);
                }
                self.file_selection = Some(note);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn rename_note(&mut self, note: &NoteId, path: NotePath, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        match self.session.rename_note(note, path) {
            Ok(new_id) => {
                self.preview_cache.remove(note);
                if self.loaded_note.as_ref() == Some(note) {
                    self.loaded_note = Some(new_id.clone());
                } else if let Some(history) = self.note_histories.remove(note) {
                    self.note_histories.insert(new_id.clone(), history);
                }
                self.file_selection = Some(new_id);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn duplicate_note(&mut self, note: &NoteId, path: NotePath, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        match self.session.duplicate_note(note, path) {
            Ok(copy) => {
                if let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) {
                    self.apply_default_view(tab);
                }
                self.file_selection = Some(copy);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn delete_note(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        match self.session.delete_note(note) {
            Ok(path) => {
                self.note_histories.remove(note);
                self.preview_cache.remove(note);
                if self.loaded_note.as_ref() == Some(note) {
                    self.loaded_note = None;
                    self.loaded_tab = None;
                }
                if self.file_selection.as_ref() == Some(note) {
                    self.file_selection = None;
                }
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.sync_file_selection();
                self.pending_focus = Some(self.note_focus_target());
                self.status = format!("Deleted {}", path.as_str());
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn delete_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        let normalized = folder.trim_matches('/');
        let prefix = format!("{normalized}/");
        match self.session.delete_folder(normalized) {
            Ok(_removed) => {
                self.created_folders
                    .retain(|entry| entry != normalized && !entry.starts_with(&prefix));
                self.expanded_folders
                    .retain(|entry| entry != normalized && !entry.starts_with(&prefix));
                self.folder_state_version = self.folder_state_version.wrapping_add(1);
                self.note_histories
                    .retain(|note, _| !note.as_str().starts_with(&prefix));
                self.preview_cache
                    .retain(|note, _| !note.as_str().starts_with(&prefix));
                if self
                    .loaded_note
                    .as_ref()
                    .is_some_and(|note| note.as_str().starts_with(&prefix))
                {
                    self.loaded_note = None;
                    self.loaded_tab = None;
                }
                if self
                    .file_selection
                    .as_ref()
                    .is_some_and(|note| note.as_str().starts_with(&prefix))
                {
                    self.file_selection = None;
                }
                self.overlay = Overlay::None;
                self.sync_file_selection();
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => {
                self.status = error.to_string();
                self.overlay = Overlay::None;
            }
        }
        cx.notify();
    }

    fn rename_folder(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        let from_norm = from.trim_matches('/');
        let to_norm = to.trim_matches('/');
        let from_prefix = format!("{from_norm}/");
        let to_prefix = format!("{to_norm}/");
        match self.session.rename_folder(from_norm, to_norm) {
            Ok(_moved) => {
                self.expanded_folders = self
                    .expanded_folders
                    .iter()
                    .map(|entry| {
                        remap_folder_entry(entry, from_norm, to_norm, &from_prefix, &to_prefix)
                    })
                    .collect();
                self.created_folders = self
                    .created_folders
                    .iter()
                    .map(|entry| {
                        remap_folder_entry(entry, from_norm, to_norm, &from_prefix, &to_prefix)
                    })
                    .collect();
                if let Some((parent, _)) = to_norm.rsplit_once('/') {
                    self.expand_folder_and_ancestors(parent);
                }
                self.folder_state_version = self.folder_state_version.wrapping_add(1);
                remap_note_map(&mut self.preview_cache, &from_prefix, &to_prefix);
                remap_note_map(&mut self.note_histories, &from_prefix, &to_prefix);
                if let Some(loaded) = self.loaded_note.as_ref()
                    && let Some(next_id) = remap_folder_note_id(loaded, &from_prefix, &to_prefix)
                {
                    self.loaded_note = Some(next_id);
                }
                if let Some(selected) = self.file_selection.as_ref()
                    && let Some(next_id) = remap_folder_note_id(selected, &from_prefix, &to_prefix)
                {
                    self.file_selection = Some(next_id);
                }
                self.overlay = Overlay::None;
                self.sync_file_selection();
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn toggle_task_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(content) = self
            .session
            .note_content(&note)
            .or_else(|| self.session.saved_content(&note))
            .map(ToOwned::to_owned)
        else {
            return;
        };
        let Some(index) = line.checked_sub(1) else {
            return;
        };
        let mut lines: Vec<String> = content
            .split_inclusive('\n')
            .map(ToOwned::to_owned)
            .collect();
        let Some(target) = lines.get_mut(index) else {
            self.status = format!("No line {line} in the active note");
            cx.notify();
            return;
        };
        if let Some(position) = target.find("[ ]") {
            target.replace_range(position..position + 3, "[x]");
        } else if let Some(position) = target.find("[x]").or_else(|| target.find("[X]")) {
            target.replace_range(position..position + 3, "[ ]");
        } else {
            return;
        }
        let updated = lines.concat();
        let _modified = self.session.set_note_content(&note, updated);
        self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        self.save_active(cx);
    }

    fn move_note_to_directory(&mut self, note: &NoteId, directory: &str, cx: &mut Context<Self>) {
        let Some(current) = self.session.note_path(note).cloned() else {
            self.status = "Select a note to move".to_owned();
            cx.notify();
            return;
        };
        if current.parent() == Some(directory) {
            return;
        }
        let stem = current.file_stem();
        let candidate = if directory.is_empty() {
            format!("{stem}.md")
        } else {
            format!("{directory}/{stem}.md")
        };
        match NotePath::parse(&candidate) {
            Ok(path) => self.rename_note(note, path, cx),
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
            }
        }
    }

    fn open_link(&mut self, target: String, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if let Some(line) = crate::preview::task_toggle_line(target.trim()) {
            self.toggle_task_line(line, cx);
            return;
        }
        let full = target.trim();
        if ["https://", "http://", "mailto:"]
            .iter()
            .any(|scheme| full.starts_with(scheme))
        {
            cx.open_url(full);
            return;
        }
        let target = full.split('#').next().unwrap_or_default();
        if target.is_empty() {
            return;
        }
        if crate::rich::pdf_view::handles(std::path::Path::new(target)) {
            self.open_external(PathBuf::from(full), cx);
            return;
        }
        let resolved = self
            .session
            .index()
            .and_then(|index| index.resolve_link(target));
        match resolved {
            Some(note) => self.open_note(note, cx),
            None => {
                self.overlay = Overlay::CreateLink(target.to_owned());
                self.pending_focus = Some(FocusTarget::Workspace);
                self.status = format!("No note matches [[{target}]]");
                cx.notify();
            }
        }
    }

    fn split_pane(&mut self, axis: SplitAxis, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.commit_active_preedit(cx);
        let note = self.session.active_note().and_then(|note| {
            self.session
                .note_title(note)
                .map(|title| (note.clone(), title.to_owned()))
        });
        match self.session.workspace_mut().split(axis, note) {
            Ok(_pane) => {
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = "Pane split".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn close_focused_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.session.workspace().focused_tab().cloned() else {
            self.status = "No tab is focused".to_owned();
            cx.notify();
            return;
        };
        self.close_tab(tab.id(), tab.note(), cx);
    }

    fn open_daily_note(&mut self, day_offset: i64, cx: &mut Context<Self>) {
        let path = match self.daily_note_path(day_offset) {
            Ok(path) => path,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let note = NoteId::from_path(&path);
        if self
            .session
            .index()
            .is_some_and(|index| index.contains(&note))
        {
            self.open_note(note, cx);
            return;
        }
        let template = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::daily_notes)
            .unwrap_or_default()
            .template()
            .to_owned();
        let source = self.expand_template(&template, path.title());
        match self.session.create_note_with_content(path, source) {
            Ok(note) => {
                self.file_selection = Some(note.clone());
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn open_daily_step(&mut self, step: DailyStep, cx: &mut Context<Self>) {
        let Some(index) = self.session.index() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        for distance in 1..=3660_i64 {
            let offset = if step == DailyStep::Next {
                distance
            } else {
                -distance
            };
            let Ok(path) = self.daily_note_path(offset) else {
                break;
            };
            if index.contains(&NoteId::from_path(&path)) {
                self.open_note(NoteId::from_path(&path), cx);
                return;
            }
        }
        self.status = match step {
            DailyStep::Next => "No next daily note".to_owned(),
            DailyStep::Previous => "No previous daily note".to_owned(),
        };
        cx.notify();
    }

    fn daily_note_path(&self, day_offset: i64) -> Result<NotePath, String> {
        let options = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::daily_notes)
            .unwrap_or_default();
        let at = chrono::Local::now() + chrono::Duration::days(day_offset);
        let stamp = stamp_from(&at);
        let name = painit_core::templates::format(options.format(), &stamp);
        let folder = options.folder().trim_matches('/');
        let candidate = if folder.is_empty() {
            format!("{name}.md")
        } else {
            format!("{folder}/{name}.md")
        };
        NotePath::parse(&candidate).map_err(|error| error.to_string())
    }

    fn expand_template(&self, template: &str, title: &str) -> String {
        if template.is_empty() {
            return String::new();
        }
        let template_path = if has_markdown_extension(template) {
            template.to_owned()
        } else {
            format!("{template}.md")
        };
        let Some(content) = NoteId::new(template_path.clone())
            .ok()
            .and_then(|note| self.session.index()?.note(&note))
            .map(|indexed| indexed.content().as_str().to_owned())
        else {
            return String::new();
        };
        let stamp = stamp_from(&chrono::Local::now());
        painit_core::templates::expand(
            &content,
            &painit_core::templates::Context {
                at: stamp,
                date_format: painit_core::templates::DEFAULT_DATE_FORMAT,
                time_format: painit_core::templates::DEFAULT_TIME_FORMAT,
                title,
            },
        )
    }

    fn open_random_note(&mut self, cx: &mut Context<Self>) {
        let paths = self.session.note_paths();
        if paths.is_empty() {
            return;
        }
        let active = self.session.active_note().cloned();
        let candidates: Vec<NotePath> = paths
            .into_iter()
            .filter(|path| active.as_ref() != Some(&NoteId::from_path(path)))
            .collect();
        if candidates.is_empty() {
            return;
        }
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.subsec_nanos());
        let index = usize::try_from(seed).unwrap_or(0) % candidates.len();
        let Some(path) = candidates.into_iter().nth(index) else {
            return;
        };
        self.open_note(NoteId::from_path(&path), cx);
    }

    fn create_unique_note(&mut self, cx: &mut Context<Self>) {
        let options = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::zk_prefixer)
            .unwrap_or_default();
        let folder = options.folder().trim_matches('/');
        let template = options.template().to_owned();
        let Some(index) = self.session.index() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        let mut created = None;
        for offset in 0..=1440_i64 {
            let at = chrono::Local::now() + chrono::Duration::minutes(offset);
            let name = painit_core::templates::format(options.format(), &stamp_from(&at));
            let candidate = if folder.is_empty() {
                format!("{name}.md")
            } else {
                format!("{folder}/{name}.md")
            };
            let Ok(path) = NotePath::parse(&candidate) else {
                continue;
            };
            if !index.contains(&NoteId::from_path(&path)) {
                created = Some(path);
                break;
            }
        }
        let Some(path) = created else {
            self.status = "Could not find a free unique note name".to_owned();
            cx.notify();
            return;
        };
        let source = self.expand_template(&template, path.title());
        match self.session.create_note_with_content(path, source) {
            Ok(note) => {
                self.file_selection = Some(note);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn open_slides(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note to start slides".to_owned();
            cx.notify();
            return;
        };
        let path = self
            .session
            .note_path(&note)
            .map_or_else(|| note.as_str().to_owned(), |path| path.as_str().to_owned());
        let source = self
            .session
            .note_content(&note)
            .or_else(|| self.session.saved_content(&note))
            .unwrap_or_default()
            .to_owned();
        if source.trim().is_empty() {
            self.status = "The active note is empty".to_owned();
            cx.notify();
            return;
        }
        self.slides_view = None;
        self.slides_subscription = None;
        let theme = self.theme;
        let view = cx.new(|cx| crate::slides_view::SlidesView::new(&source, path, theme, cx));
        let subscription = cx.subscribe(
            &view,
            |this: &mut Self,
             _entity,
             event: &crate::slides_view::SlidesEvent,
             cx: &mut Context<Self>| match event {
                crate::slides_view::SlidesEvent::Close => {
                    this.overlay = Overlay::None;
                    this.slides_view = None;
                    this.slides_subscription = None;
                    this.pending_focus = Some(this.note_focus_target());
                    cx.notify();
                }
            },
        );
        self.slides_view = Some(view);
        self.slides_subscription = Some(subscription);
        self.overlay = Overlay::Slides;
        self.pending_focus = Some(FocusTarget::Slides);
        self.status = "Slides started".to_owned();
        cx.notify();
    }

    fn open_popout(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note to pop it out".to_owned();
            cx.notify();
            return;
        };
        let title = self
            .session
            .note_title(&note)
            .map_or_else(|| note.as_str().to_owned(), ToOwned::to_owned);
        let source = self
            .session
            .note_content(&note)
            .or_else(|| self.session.saved_content(&note))
            .unwrap_or_default()
            .to_owned();
        let theme = self.theme;
        cx.defer(move |cx| {
            crate::popout::open_note_window(cx, title, source, theme);
        });
        self.status = "Opened note in a new window".to_owned();
        cx.notify();
    }

    fn open_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note to see its local history".to_owned();
            cx.notify();
            return;
        };
        match self.session.recovery_snapshots(&note) {
            Ok(entries) => {
                self.recovery_note = Some(note.clone());
                self.recovery_entries = entries;
                self.recovery_selection = 0;
                self.recovery_preview = self
                    .recovery_entries
                    .first()
                    .and_then(|entry| self.session.read_recovery_snapshot(&note, &entry.id).ok())
                    .unwrap_or_default();
                self.overlay = Overlay::Recovery;
                self.pending_focus = Some(FocusTarget::Workspace);
                if self.recovery_entries.is_empty() {
                    self.status = "No local history for this note yet".to_owned();
                }
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn select_recovery(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(note) = self.recovery_note.clone() else {
            return;
        };
        let Some(entry) = self.recovery_entries.get(index) else {
            return;
        };
        self.recovery_selection = index;
        self.recovery_preview = self
            .session
            .read_recovery_snapshot(&note, &entry.id)
            .unwrap_or_default();
        cx.notify();
    }

    fn restore_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.recovery_note.clone() else {
            return;
        };
        let Some(entry) = self.recovery_entries.get(self.recovery_selection) else {
            return;
        };
        match self.session.read_recovery_snapshot(&note, &entry.id) {
            Ok(content) => {
                let _modified = self.session.set_note_content(&note, content);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = "Restored local history into the editor".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn delete_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.recovery_note.clone() else {
            return;
        };
        let Some(entry) = self.recovery_entries.get(self.recovery_selection).cloned() else {
            return;
        };
        match self.session.delete_recovery_snapshot(&note, &entry.id) {
            Ok(()) => {
                match self.session.recovery_snapshots(&note) {
                    Ok(entries) => {
                        self.recovery_entries = entries;
                        self.recovery_selection = self
                            .recovery_selection
                            .min(self.recovery_entries.len().saturating_sub(1));
                        self.recovery_preview = self
                            .recovery_entries
                            .get(self.recovery_selection)
                            .and_then(|entry| {
                                self.session.read_recovery_snapshot(&note, &entry.id).ok()
                            })
                            .unwrap_or_default();
                    }
                    Err(error) => self.status = error.to_string(),
                }
                self.status = "Snapshot deleted".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn toggle_active_pin(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) else {
            self.status = "No tab is focused".to_owned();
            cx.notify();
            return;
        };
        self.toggle_tab_pin(tab, cx);
    }

    fn toggle_tab_pin(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self.pinned_tabs.remove(&tab) {
            self.status = "Tab unpinned".to_owned();
        } else {
            self.pinned_tabs.insert(tab);
            self.status = "Tab pinned".to_owned();
        }
        cx.notify();
    }

    fn save_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to save a workspace".to_owned();
            cx.notify();
            return;
        };
        let mut saved = settings.workspaces.clone().unwrap_or_default();
        let name = saved.active.clone().unwrap_or_else(|| "default".to_owned());
        let pinned: Vec<String> = self
            .pinned_tabs
            .iter()
            .filter_map(|tab| self.session.workspace().tab(*tab))
            .map(|tab| tab.note().as_str().to_owned())
            .collect();
        let layout = json!({
            "root": workspace_node_value(self.session.workspace().root()),
            "stacked": self.stacked_tabs,
            "pinned": pinned,
        });
        saved.insert(name.clone(), layout);
        saved.active = Some(name.clone());
        settings.workspaces = Some(saved);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = format!("Saved workspace {name}"),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn load_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to load a workspace".to_owned();
            cx.notify();
            return;
        };
        let saved = settings.workspaces.clone().unwrap_or_default();
        let name = saved.active.clone().unwrap_or_else(|| "default".to_owned());
        let Some(layout) = saved.get(&name).cloned() else {
            self.status = format!("No saved workspace named {name}");
            cx.notify();
            return;
        };
        let Some(root) = layout.get("root") else {
            self.status = "Saved workspace has no layout".to_owned();
            cx.notify();
            return;
        };
        let mut workspace = Workspace::new();
        let first = workspace.focused_pane_id();
        if let Err(error) = restore_workspace_node(&mut workspace, first, root) {
            self.status = error;
            cx.notify();
            return;
        }
        self.stacked_tabs = layout
            .get("stacked")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.pinned_tabs.clear();
        if let Some(pinned) = layout.get("pinned").and_then(Value::as_array) {
            for note in pinned.iter().filter_map(Value::as_str) {
                if let Ok(note) = NoteId::new(note.to_owned()) {
                    self.pinned_tabs.extend(workspace.find_tabs_by_note(&note));
                }
            }
        }
        let notes: Vec<NoteId> = workspace.tabs().map(|tab| tab.note().clone()).collect();
        self.session.replace_workspace(workspace);
        for note in notes {
            self.session.ensure_draft(&note);
        }
        self.loaded_note = None;
        self.loaded_tab = None;
        self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        self.pending_focus = Some(self.note_focus_target());
        self.status = format!("Loaded workspace {name}");
        cx.notify();
    }

    fn toggle_stacked_tabs(&mut self, cx: &mut Context<Self>) {
        self.stacked_tabs = !self.stacked_tabs;
        self.status = if self.stacked_tabs {
            "Stacked tabs".to_owned()
        } else {
            "Tabs".to_owned()
        };
        cx.notify();
    }

    fn toggle_pin_action(&mut self, _: &TogglePin, _window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_active_pin(cx);
    }

    fn toggle_stacked_action(
        &mut self,
        _: &ToggleStackedTabs,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_stacked_tabs(cx);
    }

    fn open_help_action(&mut self, _: &OpenHelp, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_help(cx);
    }

    fn goto_tab1_action(&mut self, _: &GotoTab1, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(1, cx);
    }

    fn goto_tab2_action(&mut self, _: &GotoTab2, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(2, cx);
    }

    fn goto_tab3_action(&mut self, _: &GotoTab3, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(3, cx);
    }

    fn goto_tab4_action(&mut self, _: &GotoTab4, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(4, cx);
    }

    fn goto_tab5_action(&mut self, _: &GotoTab5, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(5, cx);
    }

    fn goto_tab6_action(&mut self, _: &GotoTab6, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(6, cx);
    }

    fn goto_tab7_action(&mut self, _: &GotoTab7, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(7, cx);
    }

    fn goto_tab8_action(&mut self, _: &GotoTab8, _window: &mut Window, cx: &mut Context<Self>) {
        self.goto_tab(8, cx);
    }

    fn cycle_tab(&mut self, direction: TabDirection, cx: &mut Context<Self>) {
        if self.session.workspace().tab_count() == 0 {
            self.status = "No tab is open".to_owned();
            cx.notify();
            return;
        }
        let workspace = self.session.workspace();
        let Some(tab) = workspace.adjacent_tab(direction) else {
            return;
        };
        if let Some(note) = workspace.tab(tab).map(|tab| tab.note().clone()) {
            self.activate_tab(tab, note, cx);
        }
    }

    // ------------------------------------------------------------------
    // Palette and dialogs
    // ------------------------------------------------------------------

    fn open_palette(&mut self, mode: PaletteMode, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.palette_selection = 0;
        self.palette_cache.key = None;
        self.palette_input
            .update(cx, |input, cx| input.load_content(String::new(), cx));
        self.overlay = Overlay::Palette(mode);
        self.pending_focus = Some(FocusTarget::Palette);
        cx.notify();
    }

    fn on_palette_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
        match event {
            TextAreaEvent::Changed { .. } => {
                self.palette_selection = 0;
                cx.notify();
            }
            TextAreaEvent::Submitted { .. } => self.execute_palette_selection(cx),
            TextAreaEvent::LinkActivated { .. } => {}
        }
    }

    fn ensure_palette_entries(&mut self, cx: &Context<Self>) -> &[PaletteEntry] {
        let mode = match self.overlay {
            Overlay::Palette(mode) => mode,
            _ => {
                self.palette_cache.key = None;
                self.palette_cache.entries.clear();
                return &self.palette_cache.entries;
            }
        };
        let query = self.palette_input.read(cx).content().trim().to_owned();
        let key = PaletteCacheKey {
            vault: self.session.cache_key(),
            mode,
            query,
        };
        if self.palette_cache.key.as_ref() != Some(&key) {
            let entries = self.build_palette_entries(mode, &key.query);
            self.palette_cache.key = Some(key);
            self.palette_cache.entries = entries;
        }
        &self.palette_cache.entries
    }

    fn build_palette_entries(&self, mode: PaletteMode, query: &str) -> Vec<PaletteEntry> {
        match mode {
            PaletteMode::Notes => self
                .session
                .quick_switch_items(query, 40)
                .into_iter()
                .filter_map(|item| {
                    let path = NotePath::parse(item.path.as_str()).ok()?;
                    let note = NoteId::from_path(&path);
                    Some(PaletteEntry {
                        title: item.label,
                        detail: item.path,
                        action: PaletteAction::OpenNote(note),
                        ranges: item.ranges,
                    })
                })
                .collect(),
            PaletteMode::Commands => {
                let mut entries: Vec<PaletteEntry> = self
                    .session
                    .commands()
                    .named()
                    .filter_map(|command| {
                        let action = core_command_for(&command.id)?;
                        let detail = command
                            .hotkeys
                            .first()
                            .map(painit_core::commands::hotkey_label)
                            .unwrap_or_default();
                        Some(PaletteEntry {
                            title: command.name.clone(),
                            detail,
                            action: PaletteAction::Core(action),
                            ranges: Vec::new(),
                        })
                    })
                    .collect();
                for plugin in self
                    .session
                    .plugins()
                    .plugins
                    .iter()
                    .filter(|plugin| plugin.enabled)
                {
                    for command in &plugin.commands {
                        entries.push(PaletteEntry {
                            title: command.title.clone(),
                            detail: format!("{} · {}", plugin.name, command.id.as_str()),
                            action: PaletteAction::Plugin {
                                plugin: plugin.id.clone(),
                                command: command.id.clone(),
                            },
                            ranges: Vec::new(),
                        });
                    }
                }
                rank_command_entries(query, entries)
            }
        }
    }

    fn execute_palette_selection(&mut self, cx: &mut Context<Self>) {
        let selection = self.palette_selection;
        let entry = {
            let entries = self.ensure_palette_entries(cx);
            if entries.is_empty() {
                return;
            }
            let index = selection.min(entries.len().saturating_sub(1));
            entries.get(index).cloned()
        };
        if let Some(entry) = entry {
            self.overlay = Overlay::None;
            self.execute_action(entry.action, cx);
        }
    }

    fn execute_palette_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let entry = self.ensure_palette_entries(cx).get(index).cloned();
        if let Some(entry) = entry {
            self.overlay = Overlay::None;
            self.execute_action(entry.action, cx);
        }
    }

    fn execute_action(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
        // A conflict owns the window. Palette execution clears the overlay
        // before dispatching, so re-check the invariant here rather than relying
        // on every routing path to do it.
        if self.conflict.is_some() {
            self.block_for_conflict(cx);
            return;
        }
        match action {
            PaletteAction::Core(command) => self.execute_core(command, cx),
            PaletteAction::OpenNote(note) => self.open_note(note, cx),
            PaletteAction::Plugin { plugin, command } => {
                let epoch = self.plugin_epoch;
                let catalog_epoch = self.plugin_catalog_epoch;
                let backend = Arc::clone(&self.backend);
                let task_plugin = plugin.clone();
                let task_command = command.clone();
                self.status = format!("Running {}…", command.as_str());
                self.pending_focus = Some(self.note_focus_target());
                let task = cx.background_spawn(async move {
                    backend.run_plugin_command(&task_plugin, &task_command)
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.plugin_epoch != epoch || this.plugin_catalog_epoch != catalog_epoch
                        {
                            return;
                        }
                        match result {
                            Ok(()) => {
                                this.status = format!("Ran {}", command.as_str());
                                this.refresh_plugin_panels(PanelRefreshScope::Plugin(plugin), cx);
                            }
                            Err(error) => {
                                this.status = error;
                                cx.notify();
                            }
                        }
                    });
                })
                .detach();
                cx.notify();
            }
        }
    }

    fn execute_core(&mut self, command: CoreCommand, cx: &mut Context<Self>) {
        match command {
            CoreCommand::OpenVault => self.open_welcome(cx),
            CoreCommand::NewNote => self.open_dialog(DialogMode::NewNote, cx),
            CoreCommand::SaveNote => self.save_active(cx),
            CoreCommand::TogglePreview => self.toggle_preview(cx),
            CoreCommand::Find => self.open_find(FindFocus::Find, cx),
            CoreCommand::Replace => self.open_find(FindFocus::Replace, cx),
            CoreCommand::ToggleLeftSidebar => {
                self.left_visible = !self.left_visible;
                self.pending_focus = Some(self.note_focus_target());
                cx.notify();
            }
            CoreCommand::ToggleRightSidebar => {
                self.right_visible = !self.right_visible;
                self.pending_focus = Some(self.note_focus_target());
                cx.notify();
            }
            CoreCommand::SplitRight => self.split_pane(SplitAxis::Horizontal, cx),
            CoreCommand::SplitDown => self.split_pane(SplitAxis::Vertical, cx),
            CoreCommand::CloseTab => self.close_focused_tab(cx),
            CoreCommand::NextTab => self.cycle_tab(TabDirection::Next, cx),
            CoreCommand::PreviousTab => self.cycle_tab(TabDirection::Previous, cx),
            CoreCommand::Settings => self.open_settings(cx),
            CoreCommand::RenameActiveNote => self.open_rename_dialog(cx),
            CoreCommand::FocusFileTree => self.prepare_file_tree_focus(cx),
            CoreCommand::BookmarkActive => self.bookmark_active_note(cx),
            CoreCommand::RemoveActiveBookmark => self.remove_active_bookmark(cx),
            CoreCommand::ShowBacklinks => self.show_note_pane(NotePane::Backlinks, cx),
            CoreCommand::ShowOutline => self.show_note_pane(NotePane::Outline, cx),
            CoreCommand::ShowProperties => self.show_note_pane(NotePane::Properties, cx),
            CoreCommand::ShowTags => {
                self.left_visible = true;
                self.sidebar_tab = SidebarTab::Tags;
                self.pending_focus = Some(FocusTarget::Workspace);
                cx.notify();
            }
            CoreCommand::ShowBookmarks => {
                self.left_visible = true;
                self.sidebar_tab = SidebarTab::Bookmarks;
                self.pending_focus = Some(FocusTarget::Workspace);
                cx.notify();
            }
            CoreCommand::OpenGraph => self.open_graph(cx),
            CoreCommand::TogglePin => self.toggle_active_pin(cx),
            CoreCommand::ToggleStackedTabs => self.toggle_stacked_tabs(cx),
            CoreCommand::SaveWorkspace => self.save_workspace(cx),
            CoreCommand::LoadWorkspace => self.load_workspace(cx),
            CoreCommand::DailyNote => self.open_daily_note(0, cx),
            CoreCommand::DailyPrevious => self.open_daily_step(DailyStep::Previous, cx),
            CoreCommand::DailyNext => self.open_daily_step(DailyStep::Next, cx),
            CoreCommand::RandomNote => self.open_random_note(cx),
            CoreCommand::UniqueNote => self.create_unique_note(cx),
            CoreCommand::FileRecovery => self.open_recovery(cx),
            CoreCommand::SlidesStart => self.open_slides(cx),
            CoreCommand::PopoutActive => self.open_popout(cx),
            CoreCommand::NewFolder => self.open_dialog(DialogMode::NewFolder, cx),
            CoreCommand::MoveFile => {
                if let Some(note) = self.session.active_note().cloned() {
                    self.open_dialog(DialogMode::Move(note), cx);
                }
            }
            CoreCommand::DuplicateFile => {
                if let Some(note) = self.session.active_note().cloned() {
                    self.open_dialog(DialogMode::Duplicate(note), cx);
                }
            }
            CoreCommand::Help => self.open_help(cx),
            CoreCommand::GotoTab(index) => self.goto_tab(index, cx),
        }
    }

    fn open_welcome(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let current = self
            .session
            .vault_root()
            .map(|root| root.display().to_string())
            .unwrap_or_default();
        self.welcome_input
            .update(cx, |input, cx| input.load_content(current, cx));
        self.overlay = Overlay::Welcome;
        self.pending_focus = Some(FocusTarget::Welcome);
        cx.notify();
    }

    fn open_dialog(&mut self, mode: DialogMode, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let initial = match &mode {
            DialogMode::NewNote => "Untitled.md".to_owned(),
            DialogMode::NewNoteIn(dir) => {
                if dir.is_empty() {
                    "Untitled.md".to_owned()
                } else {
                    format!("{dir}/Untitled.md")
                }
            }
            DialogMode::NewFolder => "New folder".to_owned(),
            DialogMode::NewFolderIn(dir) => {
                if dir.is_empty() {
                    "New folder".to_owned()
                } else {
                    format!("{dir}/New folder")
                }
            }
            DialogMode::Move(note) => self
                .session
                .note_path(note)
                .map_or_else(String::new, |path| path.as_str().to_owned()),
            DialogMode::Duplicate(note) => {
                self.session
                    .note_path(note)
                    .map_or_else(String::new, |path| {
                        let stem = format!("{} copy", path.file_stem());
                        path.with_file_stem(&stem).map_or_else(
                            |_| path.as_str().to_owned(),
                            |copy| copy.as_str().to_owned(),
                        )
                    })
            }
            DialogMode::SettingText(field) => self
                .session
                .vault_settings()
                .map_or_else(String::new, |settings| field.value(settings)),
        };
        self.dialog_input
            .update(cx, |input, cx| input.load_content(initial, cx));
        self.overlay = Overlay::Dialog(mode);
        self.pending_focus = Some(FocusTarget::Dialog);
        cx.notify();
    }

    fn open_rename_dialog(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        self.start_inline_rename_note(note, InlineRenameLocation::PaneHeader, cx);
    }

    fn start_inline_rename_note(
        &mut self,
        note: NoteId,
        location: InlineRenameLocation,
        cx: &mut Context<Self>,
    ) {
        if self.conflict.is_some() {
            let _ = self.block_for_conflict(cx);
            return;
        }
        let Some(indexed) = self.session.index().and_then(|index| index.note(&note)) else {
            return;
        };
        let stem = indexed.path().file_stem().to_owned();
        let parent = indexed.path().parent().map(str::to_owned);
        if location == InlineRenameLocation::FileTree {
            self.left_visible = true;
            self.sidebar_tab = SidebarTab::Files;
            if let Some(parent) = parent.as_deref() {
                self.expand_folder_and_ancestors(parent);
            }
        }
        self.overlay = Overlay::None;
        self.inline_rename_input.update(cx, |input, cx| {
            input.load_content(stem, cx);
            input.select_all_text(cx);
        });
        self.inline_rename = Some(InlineRename::Note { note, location });
        self.pending_focus = Some(FocusTarget::InlineRename);
        cx.notify();
    }

    fn start_inline_rename_folder(&mut self, path: String, cx: &mut Context<Self>) {
        if self.conflict.is_some() {
            let _ = self.block_for_conflict(cx);
            return;
        }
        let current = path.trim_matches('/');
        let leaf = current.rsplit('/').next().unwrap_or(current).to_owned();
        self.left_visible = true;
        self.sidebar_tab = SidebarTab::Files;
        if let Some((parent, _)) = current.rsplit_once('/') {
            self.expand_folder_and_ancestors(parent);
        }
        self.overlay = Overlay::None;
        self.inline_rename_input.update(cx, |input, cx| {
            input.load_content(leaf, cx);
            input.select_all_text(cx);
        });
        self.inline_rename = Some(InlineRename::Folder { path });
        self.pending_focus = Some(FocusTarget::InlineRename);
        cx.notify();
    }

    fn cancel_inline_rename(&mut self, cx: &mut Context<Self>) {
        if self.inline_rename.take().is_some() {
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
        }
    }

    fn commit_inline_rename(&mut self, raw: &str, cx: &mut Context<Self>) {
        let Some(target) = self.inline_rename.take() else {
            return;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
            return;
        }
        match target {
            InlineRename::Note { note, .. } => {
                let stem = trimmed
                    .rsplit_once('.')
                    .filter(|(_, extension)| extension.eq_ignore_ascii_case("md"))
                    .map_or(trimmed, |(stem, _)| stem);
                let Some(current_path) = self
                    .session
                    .index()
                    .and_then(|index| index.note(&note))
                    .map(|indexed| indexed.path().clone())
                else {
                    self.pending_focus = Some(self.note_focus_target());
                    cx.notify();
                    return;
                };
                if stem == current_path.file_stem() {
                    self.pending_focus = Some(self.note_focus_target());
                    cx.notify();
                    return;
                }
                let Ok(new_path) = current_path.with_file_stem(stem) else {
                    self.status = "Invalid note name".to_owned();
                    self.pending_focus = Some(self.note_focus_target());
                    cx.notify();
                    return;
                };
                self.rename_note(&note, new_path, cx);
            }
            InlineRename::Folder { path } => {
                let Some(next_path) = resolve_inline_folder_target(&path, trimmed) else {
                    self.pending_focus = Some(self.note_focus_target());
                    cx.notify();
                    return;
                };
                self.rename_folder(&path, &next_path, cx);
            }
        }
    }

    fn render_inline_rename_box(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("inline-rename-box")
            .flex_1()
            .min_w(px(0.0))
            .px(px(5.0))
            .py(px(1.0))
            .rounded(px(RADIUS_S))
            .bg(self.theme.surface_lowest)
            .border_1()
            .border_color(self.theme.accent)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            )
            .child(self.inline_rename_input.clone())
            .into_any_element()
    }

    fn apply_default_view(&mut self, tab: TabId) {
        let view = if self
            .session
            .vault_settings()
            .and_then(|settings| settings.app.default_view_mode.as_deref())
            == Some("preview")
        {
            ViewMode::Preview
        } else {
            ViewMode::Source
        };
        if let Some(tab) = self.session.workspace_mut().tab_mut(tab) {
            tab.set_view(view);
        }
    }

    fn open_help(&mut self, cx: &mut Context<Self>) {
        if self.block_for_conflict(cx) {
            return;
        }
        self.overlay = Overlay::Help;
        self.pending_focus = Some(FocusTarget::Workspace);
        cx.notify();
    }

    fn goto_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let pane = self.session.workspace().focused_pane();
        let Some(tab) = pane
            .and_then(|pane| pane.tabs().get(index.saturating_sub(1)))
            .map(Tab::id)
        else {
            self.status = format!("No tab #{index}");
            cx.notify();
            return;
        };
        let Some(note) = self
            .session
            .workspace()
            .tab(tab)
            .map(|tab| tab.note().clone())
        else {
            return;
        };
        self.activate_tab(tab, note, cx);
    }

    fn render_help(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let handler: crate::help::HelpHandler = Rc::new(move |target: String, app: &mut App| {
            let _ = weak.update(app, move |this: &mut Self, cx| {
                this.status = if target == crate::help::SANDBOX_TARGET {
                    "Sandbox vaults are not implemented yet".to_owned()
                } else {
                    format!("Help: {target}")
                };
                cx.notify();
            });
        });
        crate::help::render_help(&self.theme, &handler)
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.block_for_conflict(cx) {
            return;
        }
        let plugin_count = self.session.plugins().plugins.len();
        self.plugin_selection = self.plugin_selection.min(plugin_count.saturating_sub(1));
        self.overlay = Overlay::Settings;
        self.pending_focus = Some(FocusTarget::Settings);
        self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
        let catalog_epoch = self.plugin_catalog_epoch;
        let roots = self.session.plugin_roots();
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { backend.discover_plugins(&roots) });
        cx.spawn(async move |this, cx| {
            let catalog = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_catalog_epoch != catalog_epoch {
                    return;
                }
                this.session.apply_plugin_catalog(catalog);
                let count = this.session.plugins().plugins.len();
                this.plugin_selection = this.plugin_selection.min(count.saturating_sub(1));
                this.theme = Theme::from_definition(this.session.theme());
                this.apply_theme_to_inputs(cx);
                this.refresh_plugin_panels(PanelRefreshScope::All, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn open_graph(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.graph_view = None;
        self.graph_subscription = None;
        let Some(index) = self.session.index() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        let source = painit_core::graph::GraphSource::capture(index);
        let root = self.session.vault_root().map(std::path::Path::to_path_buf);
        let current = self
            .session
            .active_note()
            .and_then(|note| index.note(note))
            .map(|note| note.path().as_str().to_owned());
        let theme = self.theme;
        let view = cx.new(|cx| {
            crate::graph_view::GraphView::new(cx, source, root.as_deref(), current, theme)
        });
        let subscription = cx.subscribe(
            &view,
            |this: &mut Self,
             _entity,
             event: &crate::graph_view::GraphEvent,
             cx: &mut Context<Self>| match event {
                crate::graph_view::GraphEvent::OpenNote(path) => {
                    this.overlay = Overlay::None;
                    match NotePath::parse(path) {
                        Ok(path) => this.open_note(NoteId::from_path(&path), cx),
                        Err(error) => {
                            this.status = error.to_string();
                            cx.notify();
                        }
                    }
                }
                crate::graph_view::GraphEvent::Close => {
                    this.overlay = Overlay::None;
                    this.pending_focus = Some(this.note_focus_target());
                    this.status = this.session.status().to_owned();
                    cx.notify();
                }
            },
        );
        self.graph_view = Some(view);
        self.graph_subscription = Some(subscription);
        self.overlay = Overlay::Graph;
        self.pending_focus = Some(FocusTarget::Graph);
        cx.notify();
    }

    fn open_graph_action(&mut self, _: &OpenGraph, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_graph(cx);
    }

    fn open_external(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        let raw = path.to_string_lossy();
        let file = raw.split_once('#').map_or_else(
            || raw.as_ref().to_owned(),
            |(file, _fragment)| file.to_owned(),
        );
        let file_path = PathBuf::from(&file);
        let Some(kind) = external_kind(&file_path) else {
            self.status = "Unsupported file type".to_owned();
            cx.notify();
            return;
        };
        let note = match NoteId::new(file.clone()) {
            Ok(note) => note,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        let title = file_path.file_stem().map_or_else(
            || note.as_str().to_owned(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        let tab = match self.session.workspace_mut().open_note(note.clone(), title) {
            Ok(tab) => tab,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        match kind {
            ExternalKind::Canvas => {
                if !self.canvas_views.contains_key(&note) {
                    let event_note = note.clone();
                    let entity = cx.new(|cx| {
                        crate::canvas_view::CanvasView::new(cx, file_path.clone(), root.clone())
                    });
                    let subscription = cx.subscribe(
                        &entity,
                        move |this: &mut Self,
                              _entity,
                              event: &crate::canvas_view::CanvasEvent,
                              cx: &mut Context<Self>| match event {
                            crate::canvas_view::CanvasEvent::Dirty(dirty) => {
                                let change = TabDirty::from(*dirty);
                                this.set_note_tabs_dirty(&event_note, change);
                                this.track_external_dirty(&event_note, change);
                                cx.notify();
                            }
                            crate::canvas_view::CanvasEvent::RequestSave => {
                                let _saved = this.save_external(&event_note, cx);
                            }
                            crate::canvas_view::CanvasEvent::Close => {
                                this.close_tab(tab, &event_note, cx);
                            }
                        },
                    );
                    self.canvas_views.insert(note.clone(), entity);
                    self.external_subscriptions
                        .insert(note.clone(), subscription);
                }
            }
            ExternalKind::Bases => {
                if !self.bases_views.contains_key(&note) {
                    let event_note = note.clone();
                    let entity = cx.new(|cx| {
                        crate::bases_view::BasesView::new(cx, file_path.clone(), root.clone())
                    });
                    let subscription = cx.subscribe(
                        &entity,
                        move |this: &mut Self,
                              _entity,
                              event: &crate::bases_view::BasesEvent,
                              cx: &mut Context<Self>| match event {
                            crate::bases_view::BasesEvent::Dirty(dirty) => {
                                let change = TabDirty::from(*dirty);
                                this.set_note_tabs_dirty(&event_note, change);
                                this.track_external_dirty(&event_note, change);
                                cx.notify();
                            }
                            crate::bases_view::BasesEvent::RequestSave => {
                                let _saved = this.save_external(&event_note, cx);
                            }
                            crate::bases_view::BasesEvent::Close => {
                                this.close_tab(tab, &event_note, cx);
                            }
                        },
                    );
                    self.bases_views.insert(note.clone(), entity);
                    self.external_subscriptions
                        .insert(note.clone(), subscription);
                }
            }
            ExternalKind::Pdf => {
                if !self.pdf_views.contains_key(&note) {
                    let entity = cx.new(|cx| {
                        crate::rich::pdf_view::PdfView::new(cx, path.clone(), root.clone())
                    });
                    self.pdf_views.insert(note.clone(), entity);
                }
                if let Some(view) = self.pdf_views.get(&note).cloned()
                    && let Some((_, fragment)) = path.to_string_lossy().split_once('#')
                    && let Some(page) = painit_rich::pdf::parse_subpath(fragment).page
                {
                    view.update(cx, |view, cx| view.goto_page(page, cx));
                }
            }
        }
        self.file_selection = Some(note.clone());
        self.overlay = Overlay::None;
        self.pending_focus = Some(FocusTarget::External);
        self.status = match kind {
            ExternalKind::Canvas => "Canvas opened".to_owned(),
            ExternalKind::Bases => "Base opened".to_owned(),
            ExternalKind::Pdf => "PDF opened".to_owned(),
        };
        cx.notify();
    }

    fn save_external(&mut self, note: &NoteId, cx: &mut Context<Self>) -> bool {
        let result = if let Some(view) = self.canvas_views.get(note) {
            view.update(cx, crate::canvas_view::CanvasView::save)
        } else if let Some(view) = self.bases_views.get(note) {
            view.update(cx, crate::bases_view::BasesView::save)
        } else {
            return false;
        };
        match result {
            Ok(()) => {
                self.set_note_tabs_dirty(note, TabDirty::Clean);
                self.track_external_dirty(note, TabDirty::Clean);
                self.status = "Saved".to_owned();
                true
            }
            Err(error) => {
                self.status = error;
                false
            }
        }
    }

    fn set_note_tabs_dirty(&mut self, note: &NoteId, change: TabDirty) {
        let tab_ids = self.session.workspace().find_tabs_by_note(note);
        for tab in tab_ids {
            if let Some(tab) = self.session.workspace_mut().tab_mut(tab) {
                if change.is_dirty() {
                    tab.mark_modified();
                } else {
                    tab.mark_clean();
                }
            }
        }
    }

    fn track_external_dirty(&mut self, note: &NoteId, change: TabDirty) {
        if change.is_dirty() {
            self.dirty_externals.insert(note.clone());
        } else {
            self.dirty_externals.remove(note);
        }
    }

    fn render_external(&self, note: &NoteId) -> Option<AnyElement> {
        self.canvas_views
            .get(note)
            .map(|view| view.clone().into_any_element())
            .or_else(|| {
                self.bases_views
                    .get(note)
                    .map(|view| view.clone().into_any_element())
            })
            .or_else(|| {
                self.pdf_views
                    .get(note)
                    .map(|view| view.clone().into_any_element())
            })
            .map(|content| {
                div()
                    .id(SharedString::from(format!("external-{}", note.as_str())))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(content)
                    .into_any_element()
            })
    }

    fn submit_dialog(&mut self, content: String, cx: &mut Context<Self>) {
        if let Overlay::CreateLink(target) = self.overlay.clone() {
            self.create_link_note(target, cx);
            return;
        }
        let value = content.trim().to_owned();
        if value.is_empty() {
            self.status = "Enter a name".to_owned();
            cx.notify();
            return;
        }
        match self.overlay.clone() {
            Overlay::Dialog(DialogMode::NewNote | DialogMode::NewNoteIn(_)) => {
                let candidate = if has_markdown_extension(&value) {
                    value
                } else {
                    format!("{value}.md")
                };
                match NotePath::parse(&candidate) {
                    Ok(path) => self.create_note(path, cx),
                    Err(error) => {
                        self.status = error.to_string();
                        cx.notify();
                    }
                }
            }
            Overlay::Dialog(DialogMode::NewFolder | DialogMode::NewFolderIn(_)) => {
                self.overlay = Overlay::None;
                match self.session.create_folder(&value) {
                    Ok(()) => {
                        self.record_created_folder(&value);
                        self.status = format!("Created folder {value}");
                        self.pending_focus = Some(self.note_focus_target());
                    }
                    Err(error) => self.status = error.to_string(),
                }
                cx.notify();
            }
            Overlay::Dialog(DialogMode::Move(note)) => match NotePath::parse(&value) {
                Ok(path) => self.rename_note(&note, path, cx),
                Err(error) => {
                    self.status = error.to_string();
                    cx.notify();
                }
            },
            Overlay::Dialog(DialogMode::Duplicate(note)) => match NotePath::parse(&value) {
                Ok(path) => self.duplicate_note(&note, path, cx),
                Err(error) => {
                    self.status = error.to_string();
                    cx.notify();
                }
            },
            Overlay::Dialog(DialogMode::SettingText(field)) => {
                self.overlay = Overlay::None;
                let Some(mut settings) = self.session.vault_settings().cloned() else {
                    self.status = "Open a vault to change settings".to_owned();
                    cx.notify();
                    return;
                };
                field.apply(&mut settings, value);
                match self.session.update_vault_settings(settings) {
                    Ok(()) => self.status = "Settings saved".to_owned(),
                    Err(error) => self.status = error.to_string(),
                }
                self.pending_focus = Some(self.note_focus_target());
                cx.notify();
            }
            Overlay::None
            | Overlay::Welcome
            | Overlay::Palette(_)
            // Handled before this match so the stored link target, not the
            // dialog text, is the value used to create the note.
            | Overlay::CreateLink(_)
            | Overlay::Graph
            | Overlay::Settings
            | Overlay::Conflict
            | Overlay::ConfirmUnsaved(_)
            | Overlay::FileMenu { .. }
            | Overlay::SidebarMenu { .. }
            | Overlay::ConfirmDelete(_)
            | Overlay::ConfirmDeleteFolder(_)
            | Overlay::Recovery
            | Overlay::Slides
            | Overlay::Help => {}
        }
    }

    fn open_find(&mut self, focus: FindFocus, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.find_visible = true;
        self.pending_focus = Some(match focus {
            FindFocus::Find => FocusTarget::Find,
            FindFocus::Replace => FocusTarget::Replace,
        });
        cx.notify();
    }

    fn find_next(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        if query.is_empty() {
            return;
        }
        self.editor
            .update(cx, |editor, cx| editor.select_next_match(&query, cx));
        cx.notify();
    }

    fn replace_current(&mut self, cx: &mut Context<Self>) {
        let replacement = self.replace_input.read(cx).content().to_owned();
        self.editor
            .update(cx, |editor, cx| editor.replace_selection(&replacement, cx));
        cx.notify();
    }

    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        let replacement = self.replace_input.read(cx).content().to_owned();
        let count = self.editor.update(cx, |editor, cx| {
            editor.replace_all(&query, &replacement, cx)
        });
        self.status = format!("Replaced {count} occurrences");
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Plugin panels
    // ------------------------------------------------------------------

    fn refresh_plugin_panels(&mut self, scope: PanelRefreshScope, cx: &mut Context<Self>) {
        let targets: Vec<(PluginId, u64)> = match scope {
            PanelRefreshScope::All => {
                self.plugin_panels.clear();
                self.plugin_diagnostics.clear();
                self.plugin_inputs.clear();
                self.plugin_subscriptions.clear();
                self.plugin_panel_epochs.clear();
                self.plugin_epoch = self.plugin_epoch.wrapping_add(1);
                let targets: Vec<(PluginId, u64)> = self
                    .session
                    .plugins()
                    .plugins
                    .iter()
                    .filter(|plugin| plugin.enabled && plugin.tier == PluginTier::Wasm)
                    .map(|plugin| (plugin.id.clone(), 1))
                    .collect();
                for (id, per_plugin_epoch) in &targets {
                    self.plugin_panel_epochs
                        .insert(id.clone(), *per_plugin_epoch);
                }
                targets
            }
            PanelRefreshScope::Plugin(id) => {
                let enabled_wasm = self
                    .session
                    .plugins()
                    .plugin(&id)
                    .is_some_and(|plugin| plugin.enabled && plugin.tier == PluginTier::Wasm);
                if enabled_wasm {
                    let next_per_plugin = self
                        .plugin_panel_epochs
                        .get(&id)
                        .copied()
                        .unwrap_or(0)
                        .wrapping_add(1);
                    self.plugin_panel_epochs.insert(id.clone(), next_per_plugin);
                    vec![(id, next_per_plugin)]
                } else {
                    self.remove_plugin_panel_state(&id);
                    Vec::new()
                }
            }
        };
        let epoch = self.plugin_epoch;
        for (id, per_plugin_epoch) in targets {
            self.spawn_plugin_panel(id, epoch, per_plugin_epoch, cx);
        }
        cx.notify();
    }

    fn remove_plugin_panel_state(&mut self, plugin: &PluginId) {
        self.plugin_panels.retain(|panel| &panel.plugin != plugin);
        let prefix = format!("{}:", plugin.as_str());
        self.plugin_diagnostics
            .retain(|diagnostic| !diagnostic.starts_with(&prefix));
        self.plugin_panel_epochs.remove(plugin);
        prune_plugin_input_maps(
            &mut self.plugin_inputs,
            &mut self.plugin_subscriptions,
            plugin,
            &BTreeSet::new(),
        );
    }

    fn spawn_plugin_panel(
        &self,
        plugin: PluginId,
        epoch: u64,
        per_plugin_epoch: u64,
        cx: &mut Context<Self>,
    ) {
        let backend = Arc::clone(&self.backend);
        let task_id = plugin.clone();
        let task = cx.background_spawn(async move { backend.render_plugin_panel(&task_id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.apply_plugin_panel(plugin, epoch, per_plugin_epoch, result, cx);
            });
        })
        .detach();
    }

    fn apply_plugin_panel(
        &mut self,
        plugin: PluginId,
        epoch: u64,
        per_plugin_epoch: u64,
        result: Result<UiPanel, String>,
        cx: &mut Context<Self>,
    ) {
        if !plugin_panel_epoch_matches(
            self.plugin_epoch,
            self.plugin_panel_epochs.get(&plugin).copied(),
            epoch,
            per_plugin_epoch,
        ) {
            return;
        }
        let still_enabled = self
            .session
            .plugins()
            .plugin(&plugin)
            .is_some_and(|summary| summary.enabled && summary.tier == PluginTier::Wasm);
        if !still_enabled {
            self.remove_plugin_panel_state(&plugin);
            cx.notify();
            return;
        }
        self.plugin_panels.retain(|panel| panel.plugin != plugin);
        let prefix = format!("{}:", plugin.as_str());
        self.plugin_diagnostics
            .retain(|diagnostic| !diagnostic.starts_with(&prefix));
        match result {
            Ok(panel) => {
                let theme = self.theme;
                self.ensure_plugin_inputs(&plugin, &panel.root, &theme, cx);
                self.plugin_panels.push(PanelState { plugin, panel });
            }
            Err(error) => {
                prune_plugin_input_maps(
                    &mut self.plugin_inputs,
                    &mut self.plugin_subscriptions,
                    &plugin,
                    &BTreeSet::new(),
                );
                self.plugin_diagnostics.push(format!("{prefix} {error}"));
            }
        }
        cx.notify();
    }

    fn ensure_plugin_inputs(
        &mut self,
        plugin: &PluginId,
        node: &DeclarativeUiNode,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) {
        let mut inputs = Vec::new();
        collect_text_inputs(node, &mut inputs);
        let active_keys: BTreeSet<String> = inputs
            .iter()
            .map(|(input_id, _, _)| format!("{}:{input_id}", plugin.as_str()))
            .collect();
        prune_plugin_input_maps(
            &mut self.plugin_inputs,
            &mut self.plugin_subscriptions,
            plugin,
            &active_keys,
        );
        for (input_id, value, placeholder) in inputs {
            let key = format!("{}:{input_id}", plugin.as_str());
            if self.plugin_inputs.contains_key(&key) {
                continue;
            }
            let colors = single_line_input_colors(theme);
            let entity = cx.new(|cx| {
                let mut area = TextArea::new(
                    cx,
                    InputMode::SingleLine,
                    placeholder.unwrap_or_default(),
                    colors,
                );
                area.set_key_context("PluginInput");
                area.load_content(value, cx);
                area
            });
            let plugin_id = plugin.clone();
            let subscription = cx.subscribe(
                &entity,
                move |this: &mut Self, entity, event: &TextAreaEvent, cx| {
                    if let TextAreaEvent::Changed { .. } = event {
                        let content = entity.read(cx).content().to_owned();
                        this.dispatch_plugin_input(
                            plugin_id.clone(),
                            input_id.clone(),
                            content,
                            cx,
                        );
                    }
                },
            );
            self.plugin_subscriptions.insert(key.clone(), subscription);
            self.plugin_inputs.insert(key, entity);
        }
    }

    fn dispatch_plugin_input(
        &mut self,
        plugin: PluginId,
        input_id: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let event = UiEvent::TextInputChanged {
            id: input_id,
            value,
        };
        self.spawn_plugin_event(plugin, event, PluginEventFeedback::SilentOnOk, cx);
    }

    fn handle_plugin_event(&mut self, plugin: PluginId, event: UiEvent, cx: &mut Context<Self>) {
        self.spawn_plugin_event(plugin, event, PluginEventFeedback::StatusOnOk, cx);
    }

    fn spawn_plugin_event(
        &mut self,
        plugin: PluginId,
        event: UiEvent,
        feedback: PluginEventFeedback,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.plugin_epoch;
        let catalog_epoch = self.plugin_catalog_epoch;
        let event_seq = self
            .plugin_event_epochs
            .get(&plugin)
            .copied()
            .unwrap_or(0)
            .wrapping_add(1);
        self.plugin_event_epochs.insert(plugin.clone(), event_seq);
        let backend = Arc::clone(&self.backend);
        let task_plugin = plugin.clone();
        let task =
            cx.background_spawn(async move { backend.dispatch_plugin_event(&task_plugin, &event) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_epoch != epoch || this.plugin_catalog_epoch != catalog_epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        if this.plugin_event_epochs.get(&plugin).copied() == Some(event_seq) {
                            if feedback == PluginEventFeedback::StatusOnOk {
                                this.status =
                                    format!("Plugin {} handled an interaction", plugin.as_str());
                            }
                            this.refresh_plugin_panels(PanelRefreshScope::Plugin(plugin), cx);
                        }
                    }
                    Err(error) => {
                        this.status = error;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn toggle_plugin(&mut self, plugin: PluginId, toggle: PluginToggle, cx: &mut Context<Self>) {
        self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
        let catalog_epoch = self.plugin_catalog_epoch;
        let roots = self.session.plugin_roots();
        let backend = Arc::clone(&self.backend);
        let task_plugin = plugin.clone();
        self.status = match toggle {
            PluginToggle::Enable => format!("Enabling plugin {plugin}…"),
            PluginToggle::Disable => format!("Disabling plugin {plugin}…"),
        };
        let task = cx.background_spawn(async move {
            backend.toggle_plugin_and_discover(&task_plugin, toggle, &roots)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_catalog_epoch != catalog_epoch {
                    return;
                }
                match result {
                    Ok(catalog) => {
                        this.session.finish_plugin_toggle(&plugin, toggle, catalog);
                        this.status = this.session.status().to_owned();
                        let count = this.session.plugins().plugins.len();
                        this.plugin_selection = this.plugin_selection.min(count.saturating_sub(1));
                        this.theme = Theme::from_definition(this.session.theme());
                        this.apply_theme_to_inputs(cx);
                        this.refresh_plugin_panels(PanelRefreshScope::All, cx);
                    }
                    Err(error) => {
                        this.status = error;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Focus and key actions
    // ------------------------------------------------------------------

    fn flush_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.pending_focus.take() else {
            return;
        };
        let handle = match target {
            FocusTarget::Workspace | FocusTarget::ConfirmUnsaved => self.workspace_focus.clone(),
            FocusTarget::Editor => self.editor.read(cx).focus_handle(cx),
            FocusTarget::Welcome => self.welcome_input.read(cx).focus_handle(cx),
            FocusTarget::Palette => self.palette_input.read(cx).focus_handle(cx),
            FocusTarget::Dialog => self.dialog_input.read(cx).focus_handle(cx),
            FocusTarget::InlineRename => self.inline_rename_input.read(cx).focus_handle(cx),
            FocusTarget::Search => self.search_input.read(cx).focus_handle(cx),
            FocusTarget::Find => self.find_input.read(cx).focus_handle(cx),
            FocusTarget::Replace => self.replace_input.read(cx).focus_handle(cx),
            FocusTarget::Settings => self.settings_focus.clone(),
            FocusTarget::Conflict => self.conflict_focus.clone(),
            FocusTarget::FileTree => self.file_tree_focus.clone(),
            FocusTarget::Graph => self.graph_view.as_ref().map_or_else(
                || self.workspace_focus.clone(),
                |view| view.read(cx).focus_handle(cx),
            ),
            FocusTarget::External => self
                .session
                .active_note()
                .and_then(|note| {
                    self.canvas_views
                        .get(note)
                        .map(|view| view.read(cx).focus_handle(cx))
                        .or_else(|| {
                            self.bases_views
                                .get(note)
                                .map(|view| view.read(cx).focus_handle(cx))
                        })
                        .or_else(|| {
                            self.pdf_views
                                .get(note)
                                .map(|view| view.read(cx).focus_handle(cx))
                        })
                })
                .unwrap_or_else(|| self.workspace_focus.clone()),
            FocusTarget::Slides => self.slides_view.as_ref().map_or_else(
                || self.workspace_focus.clone(),
                |view| view.read(cx).focus_handle(cx),
            ),
        };
        window.focus(&handle, cx);
    }

    fn command_palette(
        &mut self,
        _: &CommandPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette(PaletteMode::Commands, cx);
    }

    fn quick_switch(&mut self, _: &QuickSwitch, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Notes, cx);
    }

    fn save_note_action(&mut self, _: &SaveNote, _window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(cx);
    }

    fn toggle_preview_action(
        &mut self,
        _: &TogglePreview,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_preview(cx);
    }

    fn toggle_left(&mut self, _: &ToggleLeftSidebar, window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.left_visible = !self.left_visible;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    /// Moves focus out of a sidebar pane that stopped rendering so that
    /// workspace shortcuts keep dispatching.
    fn redirect_sidebar_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(focused) = window.focused(cx) else {
            self.pending_focus = Some(self.note_focus_target());
            return;
        };
        let file_tree_hidden = !self.left_visible || self.sidebar_tab != SidebarTab::Files;
        let search_hidden = !self.left_visible || self.sidebar_tab != SidebarTab::Search;
        let search_focus = self.search_input.read(cx).focus_handle(cx);
        if (file_tree_hidden && focused == self.file_tree_focus)
            || (search_hidden && focused == search_focus)
        {
            self.sync_file_selection();
            self.pending_focus = Some(self.note_focus_target());
        }
    }

    /// Focus target for the active note: the source editor, or the workspace
    /// root when the focused tab renders a non-editable preview.
    fn note_focus_target(&self) -> FocusTarget {
        if self
            .session
            .active_note()
            .is_some_and(|note| external_kind(std::path::Path::new(note.as_str())).is_some())
        {
            return FocusTarget::External;
        }
        focus_target_for_view(self.session.workspace().focused_tab().map(Tab::view))
    }

    /// Returns whether any pane currently renders parsed Markdown.
    ///
    /// Source editing does not need a workspace repaint per keystroke unless a
    /// preview (focused or in an unfocused split) is on screen.
    fn has_visible_preview(&self) -> bool {
        let workspace = self.session.workspace();
        let focused = workspace.focused_pane_id();
        let mut stack = vec![workspace.root()];
        while let Some(node) = stack.pop() {
            match node {
                PaneNode::Leaf(pane) => {
                    if let Some(tab) = pane.active_tab()
                        && (pane.id() != focused || tab.view() == ViewMode::Preview)
                    {
                        return true;
                    }
                }
                PaneNode::Split(split) => {
                    stack.push(&split.first);
                    stack.push(&split.second);
                }
            }
        }
        false
    }

    fn toggle_right(
        &mut self,
        _: &ToggleRightSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.right_visible = !self.right_visible;
        self.redirect_right_sidebar_focus(window, cx);
        cx.notify();
    }

    /// Moves focus out of plugin controls that stop rendering with the right
    /// sidebar.
    fn redirect_right_sidebar_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.right_visible {
            return;
        }
        let Some(focused) = window.focused(cx) else {
            self.pending_focus = Some(self.note_focus_target());
            return;
        };
        let plugin_focused = self
            .plugin_inputs
            .values()
            .any(|input| input.read(cx).focus_handle(cx) == focused);
        if plugin_focused {
            self.pending_focus = Some(self.note_focus_target());
        }
    }

    fn new_note_action(&mut self, _: &NewNote, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(DialogMode::NewNote, cx);
    }

    fn split_right(&mut self, _: &SplitRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.split_pane(SplitAxis::Horizontal, cx);
    }

    fn split_down(&mut self, _: &SplitDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.split_pane(SplitAxis::Vertical, cx);
    }

    fn close_tab_action(&mut self, _: &CloseTab, _window: &mut Window, cx: &mut Context<Self>) {
        self.close_focused_tab(cx);
    }

    fn open_settings_action(
        &mut self,
        _: &OpenSettings,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.open_settings(cx);
    }

    fn find_action(&mut self, _: &FindInNote, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(FindFocus::Find, cx);
    }

    fn replace_action(&mut self, _: &ReplaceInNote, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(FindFocus::Replace, cx);
    }

    fn close_overlay_action(
        &mut self,
        _: &CloseOverlay,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_rename.is_some() {
            self.cancel_inline_rename(cx);
            return;
        }
        if matches!(self.overlay, Overlay::Conflict) {
            self.pending_focus = Some(FocusTarget::Conflict);
            self.status = "Choose how to resolve the external edit".to_owned();
            cx.notify();
            return;
        }
        if !matches!(self.overlay, Overlay::None) {
            if self.conflict.is_some() {
                let _ = self.block_for_conflict(cx);
                return;
            }
            self.overlay = Overlay::None;
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
        }
    }

    fn conflict_reload_action(
        &mut self,
        _: &ConflictReload,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.overlay, Overlay::Conflict) {
            self.resolve_conflict(ConflictResolution::ReloadDisk, cx);
        }
    }

    fn conflict_keep_local_action(
        &mut self,
        _: &ConflictKeepLocal,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.overlay, Overlay::Conflict) {
            self.resolve_conflict(ConflictResolution::KeepLocal, cx);
        }
    }

    fn conflict_save_copy_action(
        &mut self,
        _: &ConflictSaveCopy,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.overlay, Overlay::Conflict) {
            self.resolve_conflict(ConflictResolution::SaveCopy, cx);
        }
    }

    fn settings_up(&mut self, _: &SettingsUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.plugin_selection = self.plugin_selection.saturating_sub(1);
        cx.notify();
    }

    fn settings_down(&mut self, _: &SettingsDown, _window: &mut Window, cx: &mut Context<Self>) {
        let count = self.session.plugins().plugins.len();
        if count > 0 {
            self.plugin_selection = self
                .plugin_selection
                .saturating_add(1)
                .min(count.saturating_sub(1));
        }
        cx.notify();
    }

    fn toggle_selected_plugin(
        &mut self,
        _: &ToggleSelectedPlugin,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(plugin) = self.session.plugins().plugins.get(self.plugin_selection) else {
            self.status = "No plugin is selected".to_owned();
            cx.notify();
            return;
        };
        let id = plugin.id.clone();
        let toggle = if plugin.enabled {
            PluginToggle::Disable
        } else {
            PluginToggle::Enable
        };
        self.toggle_plugin(id, toggle, cx);
    }

    fn focus_file_tree(&mut self, _: &FocusFileTree, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.prepare_file_tree_focus(cx);
    }

    fn prepare_file_tree_focus(&mut self, cx: &mut Context<Self>) {
        if self.session.vault().is_none() {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        }
        self.left_visible = true;
        self.sidebar_tab = SidebarTab::Files;
        self.sync_file_selection();
        self.pending_focus = Some(FocusTarget::FileTree);
        cx.notify();
    }

    fn file_tree_up(&mut self, _: &FileTreeUp, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.move_file_selection(FileTreeStep::Previous);
        cx.notify();
    }

    fn file_tree_down(&mut self, _: &FileTreeDown, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.move_file_selection(FileTreeStep::Next);
        cx.notify();
    }

    fn file_tree_open(&mut self, _: &FileTreeOpen, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let note = self
            .file_selection
            .clone()
            .or_else(|| self.session.active_note().cloned());
        if let Some(note) = note {
            if external_kind(std::path::Path::new(note.as_str())).is_some() {
                self.open_external(PathBuf::from(note.as_str()), cx);
            } else {
                self.open_note(note, cx);
            }
        }
    }

    fn ordered_note_ids(&mut self) -> &[NoteId] {
        let key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.file_order_key != Some(key) {
            let mut notes: Vec<NoteId> = self
                .session
                .note_paths()
                .iter()
                .map(NoteId::from_path)
                .collect();
            // Sorting explicitly keeps keyboard order independent of the
            // index's internal map ordering.
            notes.sort();
            self.file_order = notes;
            self.file_order_key = Some(key);
        }
        &self.file_order
    }

    fn sync_file_selection(&mut self) {
        let selected = self.file_selection.clone();
        let active = self.session.active_note().cloned();
        let notes = self.ordered_note_ids();
        let next = resolve_file_selection(selected.as_ref(), active.as_ref(), notes);
        self.file_selection = next;
    }

    fn move_file_selection(&mut self, step: FileTreeStep) {
        let selected = self.file_selection.clone();
        let active = self.session.active_note().cloned();
        let notes = self.ordered_note_ids();
        if notes.is_empty() {
            self.file_selection = None;
            return;
        }
        let current = selected
            .as_ref()
            .and_then(|selected| notes.iter().position(|note| note == selected))
            .or_else(|| {
                active
                    .as_ref()
                    .and_then(|active| notes.iter().position(|note| note == active))
            })
            .unwrap_or(0);
        let next = match step {
            FileTreeStep::Next => (current + 1) % notes.len(),
            FileTreeStep::Previous => (current + notes.len() - 1) % notes.len(),
        };
        let next_note = notes.get(next).cloned();
        self.file_selection = next_note;
    }

    fn open_vault_action(&mut self, _: &OpenVault, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_welcome(cx);
    }

    fn next_tab_action(&mut self, _: &NextTab, _window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(TabDirection::Next, cx);
    }

    fn previous_tab_action(
        &mut self,
        _: &PreviousTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_tab(TabDirection::Previous, cx);
    }

    fn palette_up(&mut self, _: &PaletteUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.palette_selection = self.palette_selection.saturating_sub(1);
        cx.notify();
    }

    fn palette_down(&mut self, _: &PaletteDown, _window: &mut Window, cx: &mut Context<Self>) {
        let count = self.ensure_palette_entries(cx).len();
        if count > 0 {
            self.palette_selection = self
                .palette_selection
                .saturating_add(1)
                .min(count.saturating_sub(1));
        }
        cx.notify();
    }

    fn rename_active_note(
        &mut self,
        _: &RenameActiveNote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.file_tree_focus.is_focused(window)
            && let Some(selected) = self.file_selection.clone()
        {
            self.start_inline_rename_note(selected, InlineRenameLocation::FileTree, cx);
            return;
        }
        self.open_rename_dialog(cx);
    }

    fn toggle_plugins(&mut self, _: &TogglePlugins, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.open_settings(cx);
    }

    fn suggest_accept(&mut self, _: &SuggestAccept, _window: &mut Window, cx: &mut Context<Self>) {
        self.accept_suggestion(SuggestAcceptKind::Whole, cx);
    }

    fn suggest_accept_inside(
        &mut self,
        _: &SuggestAcceptInside,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_suggestion(SuggestAcceptKind::Inside, cx);
    }

    fn suggest_typed(&mut self, _: &SuggestTyped, _window: &mut Window, cx: &mut Context<Self>) {
        self.accept_suggestion(SuggestAcceptKind::Typed, cx);
    }

    fn suggest_up(&mut self, _: &SuggestUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_suggestion(-1, cx);
    }

    fn suggest_down(&mut self, _: &SuggestDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_suggestion(1, cx);
    }

    fn bookmark_active_action(
        &mut self,
        _: &BookmarkActive,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bookmark_active_note(cx);
    }

    fn remove_bookmark_action(
        &mut self,
        _: &RemoveBookmark,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_active_bookmark(cx);
    }

    fn show_backlinks_action(
        &mut self,
        _: &ShowBacklinks,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowBacklinks, cx);
    }

    fn show_outline_action(
        &mut self,
        _: &ShowOutline,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowOutline, cx);
    }

    fn show_tags_action(&mut self, _: &ShowTags, _window: &mut Window, cx: &mut Context<Self>) {
        self.execute_core(CoreCommand::ShowTags, cx);
    }

    fn show_properties_action(
        &mut self,
        _: &ShowProperties,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowProperties, cx);
    }

    fn show_bookmarks_action(
        &mut self,
        _: &ShowBookmarks,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowBookmarks, cx);
    }

    /// Returns the cursor's line, its byte offset in the note, and the cursor
    /// column on that line.
    fn suggest_line(&self, cx: &App) -> Option<(String, usize, usize)> {
        if self.session.workspace().focused_tab().map(Tab::view) != Some(ViewMode::Source) {
            return None;
        }
        let editor = self.editor.read(cx);
        let content = editor.content();
        let cursor = editor.cursor_offset();
        let line_start = content
            .get(..cursor)
            .and_then(|before| before.rfind('\n'))
            .map_or(0, |index| index.saturating_add(1));
        let line_end = content
            .get(cursor..)
            .and_then(|after| after.find('\n'))
            .map_or(content.len(), |index| cursor.saturating_add(index));
        let line = content.get(line_start..line_end)?.to_owned();
        Some((line, line_start, cursor.saturating_sub(line_start)))
    }

    /// Recomputes the `[[`, `![[` or `#` suggestion list for the caret.
    fn refresh_suggestions(&mut self, cx: &Context<Self>) {
        match self.compute_suggestions(cx) {
            Some(next) => self.suggest_popover.set_rows(next),
            None => self.suggest_popover.clear(),
        }
    }

    /// Returns the suggestion rows for the caret, if a suggester fired.
    fn compute_suggestions(&self, cx: &Context<Self>) -> Option<Vec<Suggestion>> {
        let (line, _, column) = self.suggest_line(cx)?;
        let triggered = suggest::trigger(&line, column)?;
        let index = self.session.index()?;
        let source = self
            .session
            .active_note()
            .and_then(|note| index.note(note))
            .map(|note| note.path().clone())?;
        let vault = SuggestVault {
            index,
            source: &source,
        };
        Some(suggest::suggestions(&triggered, &vault))
    }

    /// Accepts the selected suggestion, or performs the key's normal editor
    /// action when no suggestion popup is open.
    fn accept_suggestion(&mut self, accept: SuggestAcceptKind, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.suggest_popover.is_empty() {
            let text = match accept {
                SuggestAcceptKind::Inside => self.session.vault_settings().map_or_else(
                    || "    ".to_owned(),
                    crate::backend::VaultSettings::editor_indent,
                ),
                SuggestAcceptKind::Whole | SuggestAcceptKind::Typed => "\n".to_owned(),
            };
            self.editor
                .update(cx, |editor, cx| editor.insert_text(&text, cx));
            return;
        }
        self.accept_suggestion_at(self.suggest_popover.selected(), accept, cx);
    }

    /// Accepts the suggestion at `index`.
    fn accept_suggestion_at(
        &mut self,
        index: usize,
        accept: SuggestAcceptKind,
        cx: &mut Context<Self>,
    ) {
        let Some((line, line_start, column)) = self.suggest_line(cx) else {
            return;
        };
        let Some(triggered) = suggest::trigger(&line, column) else {
            return;
        };
        let Some(item) = self.suggest_popover.row(index).map(|row| row.item.clone()) else {
            return;
        };
        let Some(vault_index) = self.session.index() else {
            return;
        };
        let Some(source) = self
            .session
            .active_note()
            .and_then(|note| vault_index.note(note))
            .map(|note| note.path().clone())
        else {
            return;
        };
        let settings = self.session.vault_settings();
        let options = SuggestOptions {
            format: LinkFormat::from_config(
                settings.and_then(|settings| settings.app.new_link_format.as_deref()),
            ),
            markdown_links: settings
                .and_then(|settings| settings.app.use_markdown_links)
                .unwrap_or(false),
        };
        let vault = SuggestVault {
            index: vault_index,
            source: &source,
        };
        let insertion = suggest::insert(&triggered, &item, accept, &vault, options);
        let start = line_start.saturating_add(triggered.range.start);
        let end = line_start
            .saturating_add(triggered.range.end)
            .saturating_add(insertion.consume);
        let cursor = start.saturating_add(insertion.cursor);
        self.editor.update(cx, |editor, cx| {
            editor.replace_text_at(start..end, &insertion.text, cx);
            editor.set_selection(cursor, cursor, cx);
        });
        self.suggest_popover.clear();
        cx.notify();
    }

    /// Moves the selected suggestion, or the caret when no popup is open.
    fn move_suggestion(&mut self, delta: i32, cx: &mut Context<Self>) {
        if self.suggest_popover.is_empty() {
            self.move_caret_vertically(delta, cx);
            return;
        }
        self.suggest_popover.select(delta);
        cx.notify();
    }

    /// Moves the caret one line up or down.
    fn move_caret_vertically(&mut self, delta: i32, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let position = editor.cursor_position();
        let content = editor.content();
        let line_count = u32::try_from(content.lines().count().max(1)).unwrap_or(u32::MAX);
        let line = if delta < 0 {
            position.line.saturating_sub(1).max(1)
        } else {
            position.line.saturating_add(1).min(line_count)
        };
        let target = content
            .lines()
            .nth(usize::try_from(line.saturating_sub(1)).unwrap_or(0))
            .unwrap_or_default();
        let column = u32::try_from(target.chars().count().saturating_add(1))
            .unwrap_or(u32::MAX)
            .min(position.column.max(1));
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(painit_core::CursorPosition { line, column }, cx);
        });
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Click handlers
    // ------------------------------------------------------------------

    fn open_vault_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let path = self.welcome_input.read(cx).content().to_owned();
        self.begin_open_vault(PathBuf::from(path), cx);
    }

    fn save_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(cx);
    }

    fn preview_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_preview(cx);
    }

    fn palette_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteMode::Commands, cx);
    }

    fn quick_switch_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette(PaletteMode::Notes, cx);
    }

    fn settings_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(cx);
    }

    fn new_note_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(DialogMode::NewNote, cx);
    }

    fn find_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(FindFocus::Find, cx);
    }

    fn toggle_folder_expanded(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.expanded_folders.remove(path) {
            self.expanded_folders.insert(path.to_owned());
        }
        self.folder_state_version = self.folder_state_version.wrapping_add(1);
        cx.notify();
    }

    fn all_folder_paths(&self) -> BTreeSet<String> {
        let mut folders = BTreeSet::new();
        for path in self.session.note_paths() {
            if is_hidden_vault_path(path.as_str()) {
                continue;
            }
            if let Some(parent) = path.parent() {
                collect_ancestor_folders(parent, &mut folders);
            }
        }
        if let Some(index) = self.session.index() {
            for attachment in index.attachments() {
                if is_hidden_vault_path(attachment) {
                    continue;
                }
                let path = std::path::Path::new(attachment);
                if external_kind(path).is_none() {
                    continue;
                }
                if let Some(parent) = path.parent() {
                    let parent_str = parent.to_string_lossy().replace('\\', "/");
                    collect_ancestor_folders(&parent_str, &mut folders);
                }
            }
        }
        for folder in &self.created_folders {
            if is_hidden_vault_path(folder) {
                continue;
            }
            collect_ancestor_folders(folder, &mut folders);
        }
        folders
    }

    fn any_folder_expanded(&self) -> bool {
        self.all_folder_paths()
            .into_iter()
            .any(|folder| self.expanded_folders.contains(&folder))
    }

    fn toggle_all_folders(&mut self, cx: &mut Context<Self>) {
        let folders = self.all_folder_paths();
        if folders.is_empty() {
            return;
        }
        if folders
            .iter()
            .any(|folder| self.expanded_folders.contains(folder))
        {
            self.expanded_folders.clear();
        } else {
            self.expanded_folders.extend(folders);
        }
        self.folder_state_version = self.folder_state_version.wrapping_add(1);
        cx.notify();
    }

    fn expand_folder_and_ancestors(&mut self, folder: &str) {
        let mut prefix = String::new();
        let mut changed = false;
        for segment in folder
            .replace('\\', "/")
            .split('/')
            .filter(|part| !part.is_empty())
        {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(segment);
            if self.expanded_folders.insert(prefix.clone()) {
                changed = true;
            }
        }
        if changed {
            self.folder_state_version = self.folder_state_version.wrapping_add(1);
        }
    }

    fn record_created_folder(&mut self, folder: &str) {
        let mut prefix = String::new();
        for segment in folder
            .replace('\\', "/")
            .split('/')
            .filter(|part| !part.is_empty())
        {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(segment);
            self.created_folders.insert(prefix.clone());
        }
        self.expand_folder_and_ancestors(folder);
        self.folder_state_version = self.folder_state_version.wrapping_add(1);
    }

    fn rail_sidebar_clicked(
        &mut self,
        tab: SidebarTab,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.left_visible && self.sidebar_tab == tab {
            self.left_visible = false;
            self.redirect_sidebar_focus(window, cx);
            cx.notify();
            return;
        }
        self.left_visible = true;
        match tab {
            SidebarTab::Files => self.sidebar_files_clicked(event, window, cx),
            SidebarTab::Search => self.sidebar_search_clicked(event, window, cx),
            SidebarTab::Tags => self.sidebar_tags_clicked(event, window, cx),
            SidebarTab::Bookmarks => self.sidebar_bookmarks_clicked(event, window, cx),
        }
    }

    fn sidebar_files_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Files;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    fn sidebar_search_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Search;
        self.pending_focus = Some(FocusTarget::Search);
        cx.notify();
    }

    fn sidebar_tags_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Tags;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    fn sidebar_bookmarks_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Bookmarks;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    fn close_settings_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    fn cancel_dialog_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    fn confirm_unsaved_save(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = self.pending_unsaved_action() else {
            return;
        };
        self.commit_active_preedit(cx);
        self.overlay = Overlay::None;
        match action {
            UnsavedAction::CloseTab { tab, note } => {
                if self.canvas_views.contains_key(&note) || self.bases_views.contains_key(&note) {
                    if self.save_external(&note, cx) {
                        let closed_kind = if self.loaded_tab == Some(tab) {
                            ClosedTabKind::Active
                        } else {
                            ClosedTabKind::Background
                        };
                        let _removed = self.session.close_tab(tab);
                        self.finish_close_tab(&note, closed_kind, cx);
                        self.status = "Saved and closed tab".to_owned();
                    }
                    if self.pending_focus.is_none() {
                        self.pending_focus = Some(self.note_focus_target());
                    }
                    cx.notify();
                    return;
                }
                let _snapshotted = self.session.save_recovery_snapshot(&note);
                match self.session.save_note(&note, SaveMode::CheckConflict) {
                    Ok(SaveOutcome::Saved(_)) => {
                        let closed_kind = if self.loaded_tab == Some(tab) {
                            ClosedTabKind::Active
                        } else {
                            ClosedTabKind::Background
                        };
                        let _removed = self.session.close_tab(tab);
                        self.finish_close_tab(&note, closed_kind, cx);
                        self.status = "Saved and closed tab".to_owned();
                    }
                    Ok(SaveOutcome::Conflict {
                        path,
                        kind,
                        expected,
                        observed,
                    }) => {
                        self.queue_conflict(
                            ConflictNotice {
                                note,
                                path,
                                kind,
                                expected,
                                observed,
                            },
                            cx,
                        );
                    }
                    Err(error) => self.status = error.to_string(),
                }
            }
            UnsavedAction::CloseWindow => {
                if self.save_all_dirty_notes(cx) {
                    window.remove_window();
                }
            }
            UnsavedAction::OpenVault(path) => {
                if self.save_all_dirty_notes(cx) {
                    self.start_open_vault(path, cx);
                }
            }
        }
        if self.conflict.is_none() && self.pending_focus.is_none() {
            self.pending_focus = Some(self.note_focus_target());
        }
        cx.notify();
    }

    fn save_all_dirty_notes(&mut self, cx: &mut Context<Self>) -> bool {
        let dirty_external: Vec<NoteId> = self
            .canvas_views
            .iter()
            .filter(|(_, view)| view.read(cx).is_dirty())
            .map(|(note, _)| note.clone())
            .chain(
                self.bases_views
                    .iter()
                    .filter(|(_, view)| view.read(cx).is_dirty())
                    .map(|(note, _)| note.clone()),
            )
            .collect();
        for note in dirty_external {
            if !self.save_external(&note, cx) {
                return false;
            }
        }
        for note in self.session.dirty_notes() {
            let _snapshotted = self.session.save_recovery_snapshot(&note);
            match self.session.save_note(&note, SaveMode::CheckConflict) {
                Ok(SaveOutcome::Saved(_)) => {}
                Ok(SaveOutcome::Conflict {
                    path,
                    kind,
                    expected,
                    observed,
                }) => {
                    self.queue_conflict(
                        ConflictNotice {
                            note,
                            path,
                            kind,
                            expected,
                            observed,
                        },
                        cx,
                    );
                    return false;
                }
                Err(error) => {
                    self.status = error.to_string();
                    return false;
                }
            }
        }
        !self.has_unsaved_changes()
    }

    fn confirm_unsaved_discard(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = self.pending_unsaved_action() else {
            return;
        };
        self.overlay = Overlay::None;
        match action {
            UnsavedAction::CloseTab { tab, note } => {
                self.session.discard_draft(&note);
                self.note_histories.remove(&note);
                self.preview_cache.remove(&note);
                let closed_kind = if self.loaded_tab == Some(tab) {
                    ClosedTabKind::Active
                } else {
                    ClosedTabKind::Background
                };
                let _removed = self.session.close_tab(tab);
                self.finish_close_tab(&note, closed_kind, cx);
                self.status = "Discarded changes and closed tab".to_owned();
            }
            UnsavedAction::CloseWindow => {
                self.session.discard_all_drafts();
                self.note_histories.clear();
                self.preview_cache.clear();
                self.conflict = None;
                self.pending_conflicts.clear();
                window.remove_window();
            }
            UnsavedAction::OpenVault(path) => {
                self.session.discard_all_drafts();
                self.note_histories.clear();
                self.preview_cache.clear();
                self.start_open_vault(path, cx);
            }
        }
        if self.conflict.is_none() && self.pending_focus.is_none() {
            self.pending_focus = Some(self.note_focus_target());
        }
        cx.notify();
    }

    fn confirm_unsaved_cancel(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_conflict(cx) {
            return;
        }
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        self.status = self.session.status().to_owned();
        cx.notify();
    }

    fn pending_unsaved_action(&self) -> Option<UnsavedAction> {
        match self.overlay.clone() {
            Overlay::ConfirmUnsaved(action) => Some(action),
            _ => None,
        }
    }

    /// Returns whether any open draft has unsaved edits.
    #[must_use]
    pub fn has_unsaved_changes(&self) -> bool {
        self.session.has_dirty_notes() || !self.dirty_externals.is_empty()
    }

    /// Returns whether an external-edit conflict dialog is currently active.
    #[must_use]
    pub const fn has_active_conflict(&self) -> bool {
        self.conflict.is_some()
    }

    /// Shows the confirmation dialog before the window is closed.
    pub fn request_close_window(&mut self, cx: &mut Context<Self>) {
        if self.block_for_conflict(cx) {
            return;
        }
        if !self.has_unsaved_changes() {
            return;
        }
        self.overlay = Overlay::ConfirmUnsaved(UnsavedAction::CloseWindow);
        self.pending_focus = Some(FocusTarget::ConfirmUnsaved);
        self.status = "Save changes before closing?".to_owned();
        cx.notify();
    }

    fn confirm_dialog_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let content = self.dialog_input.read(cx).content().to_owned();
        self.submit_dialog(content, cx);
    }

    fn confirm_create_link_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = match self.overlay.clone() {
            Overlay::CreateLink(target) => target,
            _ => return,
        };
        self.create_link_note(target, cx);
    }

    fn create_link_note(&mut self, target: String, cx: &mut Context<Self>) {
        let candidate = if has_markdown_extension(&target) {
            target
        } else {
            format!("{target}.md")
        };
        match NotePath::parse(&candidate) {
            Ok(path) => self.create_note(path, cx),
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
            }
        }
    }

    fn close_find_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.find_visible = false;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    fn find_next_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.find_next(cx);
    }

    fn replace_one_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_current(cx);
    }

    fn replace_all_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_all(cx);
    }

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
                .hover(|style| style.bg(theme.surface_high).text_color(theme.foreground)),
            ButtonTone::Secondary => button
                .bg(theme.panel_alt)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.foreground)
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground)),
            ButtonTone::Primary => button
                .bg(theme.primary_container)
                .text_color(theme.on_primary_container)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| style.bg(theme.accent).text_color(theme.on_primary)),
            ButtonTone::Danger => button
                .bg(theme.danger)
                .text_color(theme.on_danger)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| style.bg(theme.danger.opacity(0.9))),
            ButtonTone::Active => button
                .bg(theme.secondary_container)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.primary)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| {
                    style
                        .bg(theme.secondary_container)
                        .text_color(theme.foreground)
                }),
        }
        .into_any_element()
    }

    fn recessed_input_well(&self, input: impl IntoElement) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(RADIUS_S))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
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
            .w(px(40.0))
            .h(px(22.0))
            .rounded_full()
            .cursor_pointer()
            .on_click(handler);
        let thumb = div().size(px(16.0)).rounded_full().bg(if enabled {
            theme.on_primary
        } else {
            theme.muted
        });
        if enabled {
            pill = pill
                .px(px(3.0))
                .justify_end()
                .bg(theme.accent)
                .hover(|style| style.bg(theme.accent_hover))
                .child(thumb);
        } else {
            pill = pill
                .px(px(2.0))
                .justify_start()
                .bg(theme.surface_highest)
                .border_1()
                .border_color(theme.border)
                .hover(|style| style.bg(theme.hover))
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
        let color = if active {
            theme.foreground
        } else {
            theme.muted
        };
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
            button = button.bg(theme.surface_high).border_color(theme.border);
        } else {
            button = button
                .bg(theme.panel)
                .border_color(theme.panel)
                .hover(|style| style.bg(theme.hover));
        }
        button.into_any_element()
    }

    fn render_indent_guides(&self, depth: usize) -> Vec<AnyElement> {
        let guide_color = self.theme.border.opacity(0.4);
        (0..depth)
            .map(|level| {
                let level_f32 = f32::from(u16::try_from(level).unwrap_or(u16::MAX));
                div()
                    .absolute()
                    .left(px(f32::mul_add(level_f32, TREE_INDENT, 12.0)))
                    .top_0()
                    .bottom_0()
                    .w(px(1.0))
                    .bg(guide_color)
                    .into_any_element()
            })
            .collect()
    }

    fn file_tree_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.sidebar_cache.file_tree.rows.get(index) else {
            return div().into_any_element();
        };
        match row {
            FileTreeRow::Directory {
                path,
                name,
                depth,
                collapsed,
            } => self.render_directory_row(path, name, *depth, OnOff::from(*collapsed), cx),
            FileTreeRow::Note {
                path,
                note,
                title,
                depth,
            } => self.render_note_row(path, note, title, *depth, cx),
            FileTreeRow::External {
                path,
                note,
                title,
                canvas,
                depth,
            } => self.render_external_row(
                path,
                note,
                title,
                if *canvas {
                    IconName::LayoutGrid
                } else {
                    IconName::Table
                },
                *depth,
                cx,
            ),
        }
    }

    fn render_directory_row(
        &self,
        path: &str,
        name: &str,
        depth: usize,
        collapsed_state: OnOff,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let toggle_target = path.to_owned();
        let menu_target = path.to_owned();
        let drop_target = path.to_owned();
        let (chevron, folder_icon) = if collapsed_state.is_on() {
            (IconName::ChevronRight, IconName::Folder)
        } else {
            (IconName::ChevronDown, IconName::FolderOpen)
        };
        let menu_active = matches!(
            &self.overlay,
            Overlay::SidebarMenu {
                folder: Some(active),
                ..
            } | Overlay::ConfirmDeleteFolder(active)
                | Overlay::Dialog(DialogMode::NewNoteIn(active) | DialogMode::NewFolderIn(active))
                if active == path
        );
        let renaming = matches!(
            &self.inline_rename,
            Some(InlineRename::Folder { path: active }) if active == path
        );
        let row_active = menu_active || renaming;
        div()
            .id(SharedString::from(format!("file-dir-{path}")))
            .relative()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .mb(px(ROW_GAP))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pl(px(f32::mul_add(depth_f32, TREE_INDENT, 6.0)))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if row_active {
                theme.foreground
            } else {
                theme.muted
            })
            .cursor_pointer()
            .when(row_active, |row| {
                row.bg(theme.secondary_container)
                    .border_1()
                    .border_color(theme.accent)
            })
            .when(!row_active, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .when(!renaming, |row| {
                row.on_click(cx.listener(move |this, _event, _window, cx| {
                    this.toggle_folder_expanded(&toggle_target, cx);
                }))
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.overlay = Overlay::SidebarMenu {
                        folder: Some(menu_target.clone()),
                        position: event.position,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(move |this, drag: &FileDrag, _window, cx| {
                this.move_note_to_directory(&drag.note, &drop_target, cx);
            }))
            .drag_over::<FileDrag>(move |style, _drag, _window, _cx| style.bg(theme.hover))
            .when(row_active, |row| {
                row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(5.0))
                        .bottom(px(5.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                )
            })
            .children(self.render_indent_guides(depth))
            .child(
                div()
                    .w(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(chevron, 12.0, theme.outline)),
            )
            .child(icon(
                folder_icon,
                14.0,
                if row_active {
                    theme.primary
                } else {
                    theme.muted
                },
            ))
            .child(if renaming {
                self.render_inline_rename_box(cx)
            } else {
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name.to_owned())
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_note_row(
        &self,
        path: &NotePath,
        note: &NoteId,
        title: &str,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let target = note.clone();
        let menu_target = note.clone();
        let drag_target = note.clone();
        let selected = self.file_selection.as_ref() == Some(note);
        let menu_active = matches!(
            &self.overlay,
            Overlay::FileMenu { note: active, .. }
                | Overlay::ConfirmDelete(active)
                | Overlay::Dialog(DialogMode::Move(active) | DialogMode::Duplicate(active))
                if active == note
        );
        let renaming = matches!(
            &self.inline_rename,
            Some(InlineRename::Note {
                note: active,
                location: InlineRenameLocation::FileTree,
            }) if active == note
        );
        let highlighted = selected || menu_active || renaming;
        let mut row = div()
            .id(SharedString::from(format!("file-{}", path.as_str())))
            .relative()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .mb(px(ROW_GAP))
            .flex()
            .flex_row()
            .items_center()
            .pl(px(f32::mul_add(depth_f32, TREE_INDENT, 20.0)))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .text_color(if highlighted {
                theme.foreground
            } else {
                theme.muted
            })
            .bg(if highlighted {
                theme.secondary_container
            } else {
                theme.panel
            })
            .when(menu_active || renaming, |row| {
                row.border_1().border_color(theme.accent)
            })
            .cursor_pointer()
            .when(!highlighted, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .when(!renaming, |row| {
                row.on_click(cx.listener(move |this, _event, window, cx| {
                    this.file_selection = Some(target.clone());
                    window.focus(&this.file_tree_focus, cx);
                    this.open_note(target.clone(), cx);
                }))
                .on_drag(
                    FileDrag {
                        note: drag_target,
                        label: title.to_owned().into(),
                    },
                    move |drag, _offset, _window, cx| {
                        cx.new(|_| FileDragGhost {
                            label: drag.label.clone(),
                            theme,
                        })
                    },
                )
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.file_selection = Some(menu_target.clone());
                    this.overlay = Overlay::FileMenu {
                        note: menu_target.clone(),
                        tab: None,
                        position: event.position,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            )
            .children(self.render_indent_guides(depth));
        if highlighted {
            row = row.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(2.0))
                    .rounded(px(1.0))
                    .bg(theme.accent),
            );
        }
        row.child(if renaming {
            self.render_inline_rename_box(cx)
        } else {
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title.to_owned())
                .into_any_element()
        })
        .into_any_element()
    }

    fn render_external_row(
        &self,
        path: &str,
        note: &NoteId,
        title: &str,
        icon_name: IconName,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let target = note.clone();
        let file = PathBuf::from(path);
        let selected = self.file_selection.as_ref() == Some(note);
        let text_color = if selected {
            theme.foreground
        } else {
            theme.muted
        };
        let mut row = div()
            .id(SharedString::from(format!("file-{path}")))
            .relative()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .mb(px(ROW_GAP))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .pl(px(f32::mul_add(depth_f32, TREE_INDENT, 20.0)))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .text_color(text_color)
            .bg(if selected {
                theme.secondary_container
            } else {
                theme.panel
            })
            .cursor_pointer()
            .when(!selected, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.file_selection = Some(target.clone());
                window.focus(&this.file_tree_focus, cx);
                this.open_external(file.clone(), cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .children(self.render_indent_guides(depth));
        if selected {
            row = row.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(2.0))
                    .rounded(px(1.0))
                    .bg(theme.accent),
            );
        }
        row.child(icon(icon_name, 13.0, text_color))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title.to_owned()),
            )
            .into_any_element()
    }

    /// The button that shows or hides a sidebar. Only its icon colour follows
    /// the state, because it is a switch and not a selected destination.
    fn sidebar_toggle(
        id: &'static str,
        icon_name: IconName,
        color: gpui::Hsla,
        theme: &Theme,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let hover = theme.hover;
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.0))
            .flex_shrink_0()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(on_click)
            .child(icon(icon_name, 15.0, color))
            .into_any_element()
    }

    fn render_activity_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let tab_state = |tab: SidebarTab| {
            if self.left_visible && self.sidebar_tab == tab {
                TabState::Active
            } else {
                TabState::Inactive
            }
        };
        div()
            .id("activity-rail")
            .flex()
            .flex_col()
            .items_center()
            .w(px(RAIL_WIDTH))
            .h_full()
            .pb(px(6.0))
            .gap(px(2.0))
            .bg(theme.surface_lowest)
            .border_r_1()
            .border_color(theme.divider)
            .child(
                div()
                    .w_full()
                    .h(px(HEADER_HEIGHT))
                    .flex_shrink_0()
                    .mb(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Self::sidebar_toggle(
                        "rail-toggle-sidebar",
                        IconName::PanelLeft,
                        if self.left_visible {
                            theme.primary
                        } else {
                            theme.muted
                        },
                        &theme,
                        cx.listener(|this, _event, window, cx| {
                            this.left_visible = !this.left_visible;
                            this.redirect_sidebar_focus(window, cx);
                            cx.notify();
                        }),
                    )),
            )
            .child(self.rail_button(
                "rail-quick-switch",
                IconName::QuickSwitch,
                if matches!(self.overlay, Overlay::Palette(PaletteMode::Notes)) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::quick_switch_clicked),
            ))
            .child(self.rail_button(
                "rail-palette",
                IconName::Terminal,
                if matches!(self.overlay, Overlay::Palette(PaletteMode::Commands)) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::palette_clicked),
            ))
            .child(self.rail_button(
                "rail-search",
                IconName::Search,
                tab_state(SidebarTab::Search),
                cx.listener(|this, event, window, cx| {
                    this.rail_sidebar_clicked(SidebarTab::Search, event, window, cx);
                }),
            ))
            .child(self.rail_button(
                "rail-graph",
                IconName::Graph,
                if matches!(self.overlay, Overlay::Graph) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(|this, _event, _window, cx| {
                    this.open_graph(cx);
                }),
            ))
            .child(self.rail_button(
                "rail-tags",
                IconName::Hash,
                tab_state(SidebarTab::Tags),
                cx.listener(|this, event, window, cx| {
                    this.rail_sidebar_clicked(SidebarTab::Tags, event, window, cx);
                }),
            ))
            .child(self.rail_button(
                "rail-bookmarks",
                IconName::Bookmark,
                tab_state(SidebarTab::Bookmarks),
                cx.listener(|this, event, window, cx| {
                    this.rail_sidebar_clicked(SidebarTab::Bookmarks, event, window, cx);
                }),
            ))
            .child(div().flex_1())
            .child(self.rail_button(
                "rail-help",
                IconName::HelpCircle,
                if matches!(self.overlay, Overlay::Help) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(|this, _event, _window, cx| {
                    this.open_help(cx);
                }),
            ))
            .child(self.rail_button(
                "rail-settings",
                IconName::Settings,
                if matches!(self.overlay, Overlay::Settings) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::settings_clicked),
            ))
            .into_any_element()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut body = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(theme.background)
            .child(self.render_activity_rail(cx));
        if self.left_visible {
            body = body.child(self.render_left_sidebar(cx));
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(200.0))
                .min_h(px(0.0))
                .child(self.render_pane_tree(cx)),
        );
        if self.right_visible {
            body = body.child(self.render_right_sidebar(cx));
        }
        body.into_any_element()
    }

    fn on_workspace_mouse_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.sidebar_resize else {
            return;
        };
        if event.pressed_button != Some(gpui::MouseButton::Left) {
            self.sidebar_resize = None;
            cx.notify();
            return;
        }
        let delta = f32::from(event.position.x) - drag.start_x;
        let width = resized_sidebar_width(drag.edge, drag.start_width, delta);
        match drag.edge {
            SidebarEdge::Left => self.left_sidebar_width = width,
            SidebarEdge::Right => self.right_sidebar_width = width,
        }
        cx.notify();
    }

    fn on_workspace_mouse_down(
        &mut self,
        _event: &gpui::MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_rename.is_some() {
            let value = self.inline_rename_input.read(cx).content().to_owned();
            self.commit_inline_rename(&value, cx);
        }
    }

    fn on_workspace_mouse_up(
        &mut self,
        _event: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_resize.take().is_some() {
            cx.notify();
        }
    }

    fn render_sidebar_resize_handle(
        &self,
        edge: SidebarEdge,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let id = match edge {
            SidebarEdge::Left => "left-sidebar-resize",
            SidebarEdge::Right => "right-sidebar-resize",
        };
        let active = self.sidebar_resize.is_some_and(|drag| drag.edge == edge);
        let mut handle = div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(SIDEBAR_RESIZE_HANDLE_WIDTH))
            .cursor(gpui::CursorStyle::ResizeLeftRight);
        handle = match edge {
            SidebarEdge::Left => handle.right_0(),
            SidebarEdge::Right => handle.left_0(),
        };
        if active {
            handle = handle.bg(theme.accent.opacity(0.35));
        } else {
            handle = handle.hover(|style| style.bg(theme.accent.opacity(0.28)));
        }
        handle
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    if event.click_count >= 2 {
                        match edge {
                            SidebarEdge::Left => this.left_sidebar_width = SIDEBAR_WIDTH,
                            SidebarEdge::Right => this.right_sidebar_width = SIDEBAR_WIDTH,
                        }
                        this.sidebar_resize = None;
                    } else {
                        let start_width = match edge {
                            SidebarEdge::Left => this.left_sidebar_width,
                            SidebarEdge::Right => this.right_sidebar_width,
                        };
                        this.sidebar_resize = Some(SidebarResize {
                            edge,
                            start_x: f32::from(event.position.x),
                            start_width,
                        });
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn render_left_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_left_drag = self
            .sidebar_resize
            .is_some_and(|drag| drag.edge == SidebarEdge::Left);
        let mut sidebar = div()
            .relative()
            .flex()
            .flex_col()
            .w(px(self.left_sidebar_width))
            .min_w(px(MIN_SIDEBAR_WIDTH))
            .max_w(px(MAX_SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_hidden()
            .bg(theme.panel)
            .border_r_1()
            .border_color(if active_left_drag {
                theme.accent
            } else {
                theme.divider
            })
            .child(self.render_left_sidebar_header(cx));
        if self.sidebar_tab == SidebarTab::Files {
            sidebar = sidebar.child(self.render_explorer_strip(cx));
        }
        let content = match self.sidebar_tab {
            SidebarTab::Files => self.render_file_tree(cx),
            SidebarTab::Search => self.render_search(cx),
            SidebarTab::Tags => self.render_tags(cx),
            SidebarTab::Bookmarks => self.render_bookmarks(cx),
        };
        sidebar
            .child(content)
            .child(self.render_vault_footer(cx))
            .child(self.render_sidebar_resize_handle(SidebarEdge::Left, cx))
            .into_any_element()
    }

    fn render_left_sidebar_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(8.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(self.sidebar_tab_button(
                "sidebar-files",
                IconName::Folder,
                if self.sidebar_tab == SidebarTab::Files {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_files_clicked),
            ))
            .child(self.sidebar_tab_button(
                "sidebar-search",
                IconName::Search,
                if self.sidebar_tab == SidebarTab::Search {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_search_clicked),
            ))
            .child(self.sidebar_tab_button(
                "sidebar-tags",
                IconName::Hash,
                if self.sidebar_tab == SidebarTab::Tags {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_tags_clicked),
            ))
            .child(self.sidebar_tab_button(
                "sidebar-bookmarks",
                IconName::Bookmark,
                if self.sidebar_tab == SidebarTab::Bookmarks {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_bookmarks_clicked),
            ))
            .child(div().flex_1())
            .child(
                div()
                    .id("sidebar-collapse")
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.left_visible = false;
                        this.redirect_sidebar_focus(window, cx);
                        cx.notify();
                    }))
                    .child(icon(IconName::PanelLeftClose, 15.0, theme.outline)),
            )
            .into_any_element()
    }

    fn render_explorer_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let collapse_icon = if self.any_folder_expanded() {
            IconName::ChevronsDownUp
        } else {
            IconName::ChevronsUpDown
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(SUBHEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(8.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(self.explorer_icon_button(
                "explorer-new-note",
                IconName::FilePlus,
                cx.listener(|this, _event, _window, cx| {
                    this.open_dialog(DialogMode::NewNote, cx);
                }),
            ))
            .child(self.explorer_icon_button(
                "explorer-new-folder",
                IconName::FolderPlus,
                cx.listener(|this, _event, _window, cx| {
                    this.open_dialog(DialogMode::NewFolder, cx);
                }),
            ))
            .child(self.explorer_icon_button(
                "explorer-collapse-all",
                collapse_icon,
                cx.listener(|this, _event, _window, cx| {
                    this.toggle_all_folders(cx);
                }),
            ))
            .into_any_element()
    }

    fn explorer_icon_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(id)
            .size(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(handler)
            .child(icon(icon_name, 14.0, theme.muted))
            .into_any_element()
    }

    fn render_vault_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let vault = self
            .session
            .vault()
            .map_or_else(|| "No vault".to_owned(), |vault| vault.name().to_owned());
        div()
            .h(px(34.0))
            .px(px(8.0))
            .bg(theme.surface_lowest)
            .border_t_1()
            .border_color(theme.divider)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .id("vault-switcher")
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.open_welcome(cx);
                    }))
                    .child(
                        div()
                            .size(px(8.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(theme.accent),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(vault),
                    )
                    .child(icon(IconName::ChevronsUpDown, 12.0, theme.muted)),
            )
            .child(
                div()
                    .id("sidebar-settings")
                    .size(px(24.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(Self::settings_clicked))
                    .child(icon(IconName::Settings, 14.0, theme.muted)),
            )
            .into_any_element()
    }

    fn schedule_search_debounce(&mut self, query: String, cx: &mut Context<Self>) {
        if query.is_empty() {
            self.commit_search_query(query, cx);
            return;
        }
        self.search_debounce_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.search_query = query;
                this.search_debounce_task = None;
                cx.notify();
            });
        }));
    }

    fn commit_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_debounce_task = None;
        if self.search_query != query {
            self.search_query = query;
            cx.notify();
        }
    }

    fn refresh_sidebar_cache(&mut self) {
        let index_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.left_visible {
            match self.sidebar_tab {
                SidebarTab::Files => {
                    let tree_key = FileTreeCacheKey {
                        index: index_key,
                        collapsed_version: self.folder_state_version,
                    };
                    if self.sidebar_cache.file_tree.key != Some(tree_key) {
                        let notes = self
                            .session
                            .note_paths()
                            .into_iter()
                            .map(|path| {
                                let note = NoteId::from_path(&path);
                                let title = self
                                    .session
                                    .index()
                                    .and_then(|index| index.note(&note))
                                    .map_or_else(
                                        || path.file_stem().to_owned(),
                                        |indexed| indexed.title().to_owned(),
                                    );
                                (path, note, title)
                            })
                            .collect::<Vec<_>>();
                        let mut externals = Vec::new();
                        if let Some(index) = self.session.index() {
                            for attachment in index.attachments() {
                                let path = std::path::Path::new(attachment);
                                let Some(kind) = external_kind(path) else {
                                    continue;
                                };
                                let Ok(note) = NoteId::new(attachment.to_owned()) else {
                                    continue;
                                };
                                let title = path.file_stem().map_or_else(
                                    || attachment.to_owned(),
                                    |stem| stem.to_string_lossy().into_owned(),
                                );
                                externals.push((
                                    attachment.to_owned(),
                                    note,
                                    title,
                                    kind == ExternalKind::Canvas,
                                ));
                            }
                        }
                        self.sidebar_cache.file_tree.rows = build_file_tree_rows(
                            notes,
                            externals,
                            &self.created_folders,
                            &self.expanded_folders,
                        );
                        self.sidebar_cache.file_tree.key = Some(tree_key);
                    }
                }
                SidebarTab::Search => {
                    let search_key = SearchCacheKey {
                        index: index_key,
                        query: self.search_query.clone(),
                        tag_filter: self.tag_filter.clone(),
                    };
                    if self.sidebar_cache.search.key.as_ref() != Some(&search_key) {
                        let mut query = FullTextQuery::new(search_key.query.clone()).with_limit(50);
                        if let Some(tag) = &search_key.tag_filter {
                            query = query.with_tag(tag);
                        }
                        self.sidebar_cache.search.hits = self.session.search_full_text(&query);
                        self.sidebar_cache.search.key = Some(search_key);
                    }
                }
                SidebarTab::Tags => {
                    if self.sidebar_cache.tags.key != Some(index_key) {
                        let tags = self.session.tags();
                        self.sidebar_cache.tags.tree = tag_tree(tags.iter().cloned());
                        self.sidebar_cache.tags.tags = tags;
                        self.sidebar_cache.tags.key = Some(index_key);
                    }
                }
                SidebarTab::Bookmarks => {}
            }
        }

        let active = self.session.active_note().cloned();
        match active.as_ref() {
            Some(note) => {
                let key = BacklinkCacheKey {
                    index: index_key,
                    note: note.clone(),
                };
                if self.sidebar_cache.backlinks.key.as_ref() != Some(&key) {
                    self.sidebar_cache.backlinks.backlinks = self.session.backlinks(note);
                    self.sidebar_cache.backlinks.key = Some(key);
                }
                let revision = self.session.note_revision(note);
                let mention_key = MentionCacheKey {
                    index: index_key,
                    note: note.clone(),
                    revision,
                };
                if self.sidebar_cache.mentions.key.as_ref() != Some(&mention_key) {
                    if let Some(index) = self.session.index() {
                        self.sidebar_cache.mentions.incoming = unlinked_incoming(index, note);
                        self.sidebar_cache.mentions.outgoing = unlinked_outgoing(index, note);
                    }
                    self.sidebar_cache.mentions.key = Some(mention_key);
                }
                let stale_document = self
                    .pane_document
                    .as_ref()
                    .is_none_or(|cached| cached.note != *note || cached.revision != revision);
                if stale_document && let Some(content) = self.session.note_content(note) {
                    let title = self
                        .session
                        .note_title(note)
                        .unwrap_or_else(|| note.as_str());
                    let document = painit_core::Document::parse(content, title);
                    self.pane_document = Some(PaneDocument {
                        note: note.clone(),
                        revision,
                        rows: property_rows(&document.frontmatter),
                        outline: outline(&document),
                    });
                }
            }
            None => {
                self.sidebar_cache.backlinks.key = None;
                self.sidebar_cache.backlinks.backlinks.clear();
                self.sidebar_cache.mentions.key = None;
                self.sidebar_cache.mentions.incoming = MentionSection::default();
                self.sidebar_cache.mentions.outgoing.clear();
                self.pane_document = None;
            }
        }
    }

    fn refresh_preview_cache(&mut self) {
        self.preview_cache
            .retain(|note, _| self.session.note_revision(note) != 0);
        let mut visible_notes = Vec::new();
        collect_preview_notes(self.session.workspace(), &mut visible_notes);
        for note in visible_notes {
            let revision = self.session.note_revision(&note);
            if revision == 0 {
                continue;
            }
            let needs_parse = self
                .preview_cache
                .get(&note)
                .is_none_or(|cached| cached.revision != revision);
            if needs_parse && let Some(content) = self.session.note_content(&note) {
                let parsed = parse_markdown(content);
                self.preview_cache
                    .insert(note, CachedPreview { revision, parsed });
            }
        }
    }

    fn render_file_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let rows = &self.sidebar_cache.file_tree.rows;
        let mut tree = div()
            .id("file-tree")
            .track_focus(&self.file_tree_focus)
            .key_context("FileTree")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .px(px(8.0))
            .py(px(6.0))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                    this.overlay = Overlay::SidebarMenu {
                        folder: None,
                        position: event.position,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            );
        if rows.is_empty() {
            tree = tree.child(
                div()
                    .p(px(8.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No Markdown notes"),
            );
        } else {
            let row_count = rows.len();
            tree = tree.child(
                uniform_list(
                    "file-tree-list",
                    row_count,
                    cx.processor(
                        |this: &mut Self, range: std::ops::Range<usize>, _window, cx| {
                            let mut items = Vec::with_capacity(range.len());
                            for index in range {
                                items.push(this.file_tree_row(index, cx));
                            }
                            items
                        },
                    ),
                )
                .flex_1()
                .min_h(px(0.0)),
            );
        }
        tree.into_any_element()
    }

    fn render_search(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let hits = &self.sidebar_cache.search.hits;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .p(px(8.0))
            .gap(px(6.0))
            .child(self.recessed_input_well(self.search_input.clone()));
        if let Some(tag) = &self.tag_filter {
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_high)
                            .border_1()
                            .border_color(theme.border)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.primary)
                            .child(format!("#{tag}")),
                    )
                    .child(
                        div()
                            .id("clear-tag")
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .cursor_pointer()
                            .hover(|style| style.text_color(theme.foreground))
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.tag_filter = None;
                                cx.notify();
                            }))
                            .child("clear"),
                    ),
            );
        }
        let mut results = div()
            .id("search-results")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .gap(px(2.0));
        if hits.is_empty() {
            results = results.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(
                        if self.search_query.is_empty() && self.tag_filter.is_none() {
                            "Type to search the vault"
                        } else {
                            "No matches"
                        },
                    ),
            );
        }
        for hit in hits {
            let note = hit.id.clone();
            let title = hit.title.clone();
            let name_ranges = hit.name_ranges.clone();
            let lines = hit.lines.clone();
            let field = search_field_label(hit.matched_field);
            let mut row = div()
                .id(SharedString::from(format!("search-{}", note.as_str())))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .p(px(5.0))
                .rounded(px(RADIUS_M))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.open_note(note.clone(), cx);
                }))
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.foreground)
                        .child(highlighted_text(&title, &name_ranges, theme.primary)),
                )
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(field),
                );
            for line in lines {
                row = row.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(format!("{}:", line.line))
                        .child(highlighted_text(&line.snippet, &line.ranges, theme.link)),
                );
            }
            results = results.child(row);
        }
        panel = panel.child(results);
        panel.into_any_element()
    }

    fn render_tags(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let tree = &self.sidebar_cache.tags.tree;
        let mut list = div()
            .id("tag-list")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .p(px(6.0))
            .gap(px(2.0));
        if tree.is_empty() {
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No tags yet"),
            );
        }
        for node in tree {
            list = list.children(self.render_tag_node(node, 0, cx));
        }
        list.into_any_element()
    }

    /// Renders one tag tree node and its children.
    fn render_tag_node(
        &self,
        node: &TagNode,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = self.theme;
        let full = node.full.clone();
        let mut rows = vec![
            div()
                .id(SharedString::from(format!("tag-{}", node.full)))
                .flex()
                .flex_row()
                .justify_between()
                .pl(px(f32::mul_add(
                    f32::from(u16::try_from(depth).unwrap_or(0)),
                    12.0,
                    6.0,
                )))
                .pr(px(6.0))
                .py(px(3.0))
                .rounded(px(RADIUS_M))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.tag_filter = Some(full.clone());
                    this.sidebar_tab = SidebarTab::Search;
                    this.pending_focus = Some(FocusTarget::Search);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.primary)
                        .child(format!("#{}", node.name)),
                )
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.outline)
                        .child(node.count.to_string()),
                )
                .into_any_element(),
        ];
        for child in &node.children {
            rows.extend(self.render_tag_node(child, depth.saturating_add(1), cx));
        }
        rows
    }

    fn render_bookmarks(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let items = self
            .session
            .vault_settings()
            .map_or_else(Vec::new, |settings| settings.bookmarks.items.clone());
        let rows = bookmark_rows(&items, &self.bookmark_collapsed, "");
        let mut list = div()
            .id("bookmark-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .gap(px(1.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pb(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.outline)
                            .child("Bookmarks"),
                    )
                    .child(self.action_button(
                        "bookmark-active",
                        "Bookmark note",
                        cx.listener(|this, _event, _window, cx| {
                            this.bookmark_active_note(cx);
                        }),
                    )),
            );
        if rows.is_empty() {
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("Bookmark the active note to keep it here"),
            );
        }
        for row in &rows {
            list = list.child(self.render_bookmark_row(row, cx));
        }
        list.into_any_element()
    }

    /// Renders one bookmark row.
    fn render_bookmark_row(&self, row: &BookmarkRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let depth = f32::from(u16::try_from(row.depth).unwrap_or(0));
        let item = row.item.clone();
        let at = row.at.clone();
        let key = row.key.clone();
        let group = item.kind() == "group";
        let label = item.display_title();
        let mut line = div()
            .id(SharedString::from(format!("bookmark-{}", row.key)))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pl(px(f32::mul_add(depth, 12.0, 6.0)))
            .pr(px(4.0))
            .py(px(3.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover));
        let row_icon = if group {
            if row.collapsed {
                icon(IconName::ChevronRight, 12.0, theme.muted)
            } else {
                icon(IconName::ChevronDown, 12.0, theme.muted)
            }
        } else {
            let kind_icon = match item.kind() {
                "file" => IconName::FileText,
                "folder" => IconName::Folder,
                "search" => IconName::Search,
                "graph" => IconName::Graph,
                _ => IconName::Bookmark,
            };
            icon(kind_icon, 13.0, theme.muted)
        };
        line = line.child(
            div()
                .w(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(row_icon),
        );
        if group {
            line = line
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    if this.bookmark_collapsed.contains(&key) {
                        this.bookmark_collapsed.remove(&key);
                    } else {
                        this.bookmark_collapsed.insert(key.clone());
                    }
                    cx.notify();
                }))
                .child(div().flex_1().text_color(theme.foreground).child(label));
        } else {
            line = line.child(
                div()
                    .id(SharedString::from(format!("bookmark-open-{}", row.key)))
                    .flex_1()
                    .text_color(theme.foreground)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.open_bookmark(&item, cx);
                    }))
                    .child(label),
            );
            line = line.child(
                div()
                    .id(SharedString::from(format!("bookmark-remove-{}", row.key)))
                    .size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.remove_bookmark_at(&at, cx);
                    }))
                    .child(icon(IconName::X, 12.0, theme.faint)),
            );
        }
        line.into_any_element()
    }

    /// Adds the active note to `bookmarks.json`.
    fn bookmark_active_note(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(path) = self
            .session
            .index()
            .and_then(|index| index.note(&note))
            .map(|index| index.path().as_str().to_owned())
        else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        if self
            .session
            .vault_settings()
            .is_some_and(|settings| settings.bookmarks.has_file(&path))
        {
            self.status = "This note is already bookmarked".to_owned();
            cx.notify();
            return;
        }
        let bookmark = painit_core::Bookmark::file(&path, None, None, now_millis());
        self.mutate_bookmarks(move |bookmarks| bookmarks.push(bookmark), cx);
    }

    /// Removes the active note's bookmark.
    fn remove_active_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .session
            .active_note()
            .and_then(|note| self.session.index().and_then(|index| index.note(note)))
            .map(|index| index.path().as_str().to_owned())
        else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        self.mutate_bookmarks(
            move |bookmarks| {
                let _removed = bookmarks.remove_last_file(&path);
            },
            cx,
        );
    }

    /// Removes the bookmark at an index path.
    fn remove_bookmark_at(&mut self, at: &[usize], cx: &mut Context<Self>) {
        let at = at.to_vec();
        self.mutate_bookmarks(
            move |bookmarks| {
                let _removed = bookmarks.remove_at(&at);
            },
            cx,
        );
    }

    /// Applies one bookmark change and writes `bookmarks.json`.
    fn mutate_bookmarks(
        &mut self,
        mutate: impl FnOnce(&mut painit_core::Bookmarks),
        cx: &mut Context<Self>,
    ) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        mutate(&mut settings.bookmarks);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = "Saved bookmarks".to_owned(),
            Err(error) => self.status = format!("Could not save bookmarks: {error}"),
        }
        cx.notify();
    }

    /// Opens a bookmark's target.
    fn open_bookmark(&mut self, bookmark: &painit_core::Bookmark, cx: &mut Context<Self>) {
        match bookmark.kind() {
            "file" => {
                let Some(path) = bookmark.path().and_then(|path| NotePath::parse(path).ok()) else {
                    self.status = "Bookmark path is invalid".to_owned();
                    cx.notify();
                    return;
                };
                self.open_note(NoteId::from_path(&path), cx);
            }
            "search" => {
                let query = bookmark.query().unwrap_or_default().to_owned();
                self.search_input
                    .update(cx, |input, cx| input.load_content(query.clone(), cx));
                self.search_query = query;
                self.sidebar_tab = SidebarTab::Search;
                self.left_visible = true;
                self.pending_focus = Some(FocusTarget::Search);
                cx.notify();
            }
            "url" => {
                self.status = format!("Bookmarked URL: {}", bookmark.url().unwrap_or_default());
                cx.notify();
            }
            "folder" => {
                self.status = format!("Bookmarked folder: {}", bookmark.path().unwrap_or_default());
                cx.notify();
            }
            "graph" => {
                self.status = "Graph view is not available yet".to_owned();
                cx.notify();
            }
            _ => {}
        }
    }

    /// Opens the right sidebar on `pane`.
    fn show_note_pane(&mut self, pane: NotePane, cx: &mut Context<Self>) {
        self.right_visible = true;
        self.note_pane = pane;
        cx.notify();
    }

    fn render_right_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_right_drag = self
            .sidebar_resize
            .is_some_and(|drag| drag.edge == SidebarEdge::Right);
        let has_plugins = !self.plugin_panels.is_empty() || !self.plugin_diagnostics.is_empty();
        let pane = if self.note_pane == NotePane::Plugins && !has_plugins {
            NotePane::Outline
        } else {
            self.note_pane
        };
        let (count, body) = match pane {
            NotePane::Outline => self.render_outline(cx),
            NotePane::Backlinks => self.render_backlinks(cx),
            NotePane::Outgoing => self.render_outgoing(cx),
            NotePane::Properties => self.render_properties(),
            NotePane::Plugins => self.render_plugins(cx),
        };
        let content = div()
            .id("right-sidebar")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .px(px(8.0))
            .py(px(8.0))
            .child(body)
            .children(self.watcher_diagnostics.iter().map(|diagnostic| {
                div()
                    .px(px(8.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone())
            }));
        let mut tabs = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(8.0))
            .border_b_1()
            .border_color(theme.divider);
        for (id, icon_name, target) in [
            ("note-pane-outline", IconName::List, NotePane::Outline),
            (
                "note-pane-backlinks",
                IconName::Backlink,
                NotePane::Backlinks,
            ),
            ("note-pane-outgoing", IconName::Outgoing, NotePane::Outgoing),
            (
                "note-pane-properties",
                IconName::Properties,
                NotePane::Properties,
            ),
            ("note-pane-plugins", IconName::Puzzle, NotePane::Plugins),
        ] {
            if target == NotePane::Plugins && !has_plugins {
                continue;
            }
            let state = if pane == target {
                TabState::Active
            } else {
                TabState::Inactive
            };
            tabs = tabs.child(self.sidebar_tab_button(
                id,
                icon_name,
                state,
                cx.listener(move |this, _event, _window, cx| this.show_note_pane(target, cx)),
            ));
        }
        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(SUBHEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(16.0))
            .border_b_1()
            .border_color(theme.divider)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .child(pane.title())
            .children(count.filter(|count| *count > 0).map(|count| {
                div()
                    .text_color(theme.outline)
                    .child(SharedString::from(count.to_string()))
            }));
        div()
            .relative()
            .flex()
            .flex_col()
            .w(px(self.right_sidebar_width))
            .min_w(px(MIN_SIDEBAR_WIDTH))
            .max_w(px(MAX_SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_hidden()
            .bg(theme.panel)
            .border_l_1()
            .border_color(if active_right_drag {
                theme.accent
            } else {
                theme.divider
            })
            .child(tabs)
            .child(title)
            .child(content)
            .child(self.render_sidebar_resize_handle(SidebarEdge::Right, cx))
            .into_any_element()
    }

    /// The centred message of a pane with nothing to list.
    fn empty_note_pane(&self, icon_name: IconName, message: &'static str) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .py(px(32.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(icon(icon_name, 22.0, theme.border))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.outline)
                    .child(message),
            )
            .into_any_element()
    }

    fn render_plugins(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let mut content = div().flex().flex_col().gap(px(10.0));
        for panel in &self.plugin_panels {
            content = content.child(self.render_plugin_panel(panel, cx));
        }
        content = content.children(self.plugin_diagnostics.iter().map(|diagnostic| {
            div()
                .px(px(8.0))
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.danger)
                .child(diagnostic.clone())
        }));
        (Some(self.plugin_panels.len()), content.into_any_element())
    }

    fn render_properties(&self) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let rows = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.rows.as_slice());
        if rows.is_empty() {
            let empty = self.empty_note_pane(IconName::Properties, "No properties in this note");
            return (None, empty);
        }
        let mut list = div().flex().flex_col();
        for row in rows {
            let separator = if row.kind == "tags" { " " } else { ", " };
            let value = if matches!(row.kind, "tags" | "list") {
                div().flex().flex_row().flex_wrap().gap(px(4.0)).children(
                    row.value.split(separator).map(|item| {
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(theme.surface_high)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.primary)
                            .child(item.trim_start_matches('#').to_owned())
                    }),
                )
            } else {
                div().text_color(theme.foreground).child(row.value.clone())
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("property-{}", row.key)))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.0))
                    .min_h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .hover(|style| style.bg(theme.hover))
                    .child(div().flex_shrink_0().pt(px(3.0)).child(icon(
                        property_icon(row),
                        14.0,
                        theme.outline,
                    )))
                    .child(
                        div()
                            .w(px(84.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(theme.muted)
                            .child(row.key.clone()),
                    )
                    .child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(value)),
            );
        }
        (Some(rows.len()), list.into_any_element())
    }

    fn render_outline(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let entries = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.outline.as_slice());
        let Some(top_level) = entries.iter().map(|entry| entry.level).min() else {
            return (
                None,
                self.empty_note_pane(IconName::List, "No headings in this note"),
            );
        };
        let mut list = div().flex().flex_col();
        for entry in entries {
            let line = entry.line;
            let depth = entry.level.saturating_sub(top_level);
            let active = self.active_heading == Some(line);
            list = list.child(
                div()
                    .id(SharedString::from(format!("outline-{line}")))
                    .relative()
                    .w_full()
                    .min_h(px(ROW_HEIGHT))
                    .flex()
                    .flex_row()
                    .items_center()
                    .pl(px(f32::from(depth).mul_add(TREE_INDENT, 8.0)))
                    .pr(px(8.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(if active { theme.primary } else { theme.muted })
                    .when(active, |row| row.bg(theme.surface_high))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.jump_to_heading(line, cx);
                    }))
                    .children(self.render_indent_guides(usize::from(depth)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(entry.text.clone()),
                    ),
            );
        }
        (Some(entries.len()), list.into_any_element())
    }

    /// Moves the editor caret to a one-based source line.
    fn jump_to_heading(&mut self, line: u32, cx: &mut Context<Self>) {
        if let Some(tab) = self.session.workspace().focused_tab().map(Tab::id)
            && let Some(tab) = self.session.workspace_mut().tab_mut(tab)
            && tab.view() != ViewMode::Source
        {
            tab.set_view(ViewMode::Source);
        }
        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(painit_core::CursorPosition { line, column: 1 }, cx);
        });
        self.pending_focus = Some(FocusTarget::Editor);
        cx.notify();
    }

    /// A group header that folds the rows below it.
    fn note_pane_group(
        &self,
        group: NotePaneGroup,
        label: &'static str,
        count: usize,
        rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let collapsed = self.collapsed_groups.contains(&group);
        let header = div()
            .id(label)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .min_h(px(ROW_HEIGHT))
            .px(px(4.0))
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .text_size(px(FONT_UI_SMALLER))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme.muted)
            .on_click(cx.listener(move |this, _event, _window, cx| {
                if !this.collapsed_groups.remove(&group) {
                    this.collapsed_groups.insert(group);
                }
                cx.notify();
            }))
            .child(icon(
                if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                },
                12.0,
                theme.outline,
            ))
            .child(div().flex_1().child(label))
            .child(
                div()
                    .pr(px(4.0))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(theme.outline)
                    .child(SharedString::from(count.to_string())),
            );
        let mut section = div().flex().flex_col().pb(px(8.0)).child(header);
        if !collapsed {
            if rows.is_empty() {
                section = section.child(
                    div()
                        .pl(px(20.0))
                        .py(px(4.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.outline)
                        .child("None"),
                );
            }
            section = section.children(rows);
        }
        section.into_any_element()
    }

    fn render_backlinks(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        if self.session.active_note().is_none() {
            return (
                None,
                self.empty_note_pane(IconName::Backlink, "No note is open"),
            );
        }
        let backlinks = &self.sidebar_cache.backlinks.backlinks;
        let mentions = &self.sidebar_cache.mentions.incoming;
        let mut linked = Vec::new();
        let mut previous: Option<(&NoteId, u32)> = None;
        for backlink in backlinks {
            let place = (&backlink.source, backlink.line);
            // Several links on one line share one excerpt.
            if previous == Some(place) {
                continue;
            }
            if previous.map(|(source, _)| source) != Some(&backlink.source) {
                let title = self
                    .session
                    .note_title(&backlink.source)
                    .unwrap_or_else(|| backlink.source_path.as_str())
                    .to_owned();
                let id = format!("backlink-{}", backlink.source.as_str());
                linked.push(self.linked_note_row(id, title, backlink.source.clone(), cx));
            }
            previous = Some(place);
            linked.push(self.snippet_row(
                format!("backlink-{}:{}", backlink.source.as_str(), backlink.line),
                &backlink.snippet,
                &[],
                backlink.source.clone(),
                cx,
            ));
        }
        let mut unlinked = Vec::new();
        for group in &mentions.groups {
            let id = format!("mentions-{}", group.note.as_str());
            unlinked.push(self.linked_note_row(id, group.label.clone(), group.note.clone(), cx));
            for mention in &group.matches {
                unlinked.push(self.mention_row(&group.note, mention, cx));
            }
        }
        let content = div()
            .flex()
            .flex_col()
            .child(self.note_pane_group(
                NotePaneGroup::Linked,
                "Linked mentions",
                backlinks.len(),
                linked,
                cx,
            ))
            .child(self.note_pane_group(
                NotePaneGroup::UnlinkedIncoming,
                "Unlinked mentions",
                mentions.count,
                unlinked,
                cx,
            ));
        (Some(backlinks.len()), content.into_any_element())
    }

    fn render_outgoing(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let Some(note) = self.session.active_note() else {
            return (
                None,
                self.empty_note_pane(IconName::Outgoing, "No note is open"),
            );
        };
        let links = self
            .session
            .index()
            .and_then(|index| index.outgoing_links(note).ok())
            .unwrap_or_default();
        let mut linked = Vec::new();
        for (link, target) in &links {
            let written = link_written(link);
            let title = target.and_then(|note| self.session.note_title(note));
            let resolved = title.is_some();
            let label = title.map_or_else(|| link.target.clone(), ToOwned::to_owned);
            let (icon_name, color) = if resolved {
                (IconName::FileText, theme.muted)
            } else {
                (IconName::FilePlus, theme.outline)
            };
            linked.push(
                self.note_pane_row(format!("outgoing-{}:{}", link.line, link.column))
                    .text_color(color)
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.open_link(written.clone(), cx);
                    }))
                    .child(icon(icon_name, 14.0, theme.outline))
                    .child(ellipsis_label(label))
                    .into_any_element(),
            );
        }
        let mentions = &self.sidebar_cache.mentions.outgoing;
        let mut unlinked = Vec::new();
        for mention in mentions {
            let Some(target) = &mention.target else {
                continue;
            };
            let title = self
                .session
                .note_title(target)
                .unwrap_or_else(|| target.as_str())
                .to_owned();
            let id = format!("unlinked-{}", mention.offset);
            unlinked.push(self.linked_note_row(id, title, target.clone(), cx));
            unlinked.push(self.mention_row(target, mention, cx));
        }
        let content = div()
            .flex()
            .flex_col()
            .child(self.note_pane_group(NotePaneGroup::Links, "Links", links.len(), linked, cx))
            .child(self.note_pane_group(
                NotePaneGroup::UnlinkedOutgoing,
                "Unlinked mentions",
                unlinked.len() / 2,
                unlinked,
                cx,
            ));
        (Some(links.len()), content.into_any_element())
    }

    /// The shared look of a clickable right sidebar row.
    fn note_pane_row(&self, id: String) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        div()
            .id(SharedString::from(id))
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .pl(px(20.0))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.muted)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
    }

    /// The title row of a note other rows belong to.
    fn linked_note_row(
        &self,
        id: String,
        title: String,
        note: NoteId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.note_pane_row(id)
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_note(note.clone(), cx);
            }))
            .child(icon(IconName::FileText, 14.0, self.theme.outline))
            .child(ellipsis_label(title))
            .into_any_element()
    }

    /// The text around a mention, set below its note.
    fn snippet_row(
        &self,
        id: String,
        text: &str,
        ranges: &[Range<usize>],
        note: NoteId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(SharedString::from(id))
            .ml(px(40.0))
            .mr(px(8.0))
            .mb(px(4.0))
            .px(px(8.0))
            .py(px(5.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .rounded(px(RADIUS_S))
            .bg(theme.background)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_note(note.clone(), cx);
            }))
            .child(highlighted_text(text, ranges, theme.primary))
            .into_any_element()
    }

    /// One unlinked mention row.
    fn mention_row(
        &self,
        source: &NoteId,
        mention: &MentionMatch,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.snippet_row(
            format!("mention-{}:{}", source.as_str(), mention.offset),
            &mention.text,
            &mention.ranges,
            source.clone(),
            cx,
        )
    }

    fn render_plugin_panel(&self, panel: &PanelState, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let weak = cx.weak_entity();
        let plugin = panel.plugin.clone();
        let on_event: Rc<dyn Fn(UiEvent, &mut App)> = Rc::new(move |event, app| {
            let plugin = plugin.clone();
            let _ = weak.update(app, move |this: &mut Self, cx| {
                this.handle_plugin_event(plugin.clone(), event.clone(), cx);
            });
        });
        let inputs = self.plugin_inputs.clone();
        let prefix = format!("{}:", panel.plugin.as_str());
        let render_input: Rc<dyn Fn(&str, &str, Option<&str>) -> AnyElement> =
            Rc::new(move |id, value, _placeholder| {
                let key = format!("{prefix}{id}");
                let inner = inputs.get(&key).map_or_else(
                    || {
                        div()
                            .child(SharedString::from(value.to_owned()))
                            .into_any_element()
                    },
                    |entity| entity.clone().into_any_element(),
                );
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .child(inner)
                    .into_any_element()
            });
        let callbacks = DeclarativeCallbacks {
            on_event,
            render_input,
        };
        div()
            .id(SharedString::from(format!(
                "plugin-panel-{}",
                panel.plugin.as_str()
            )))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.muted)
                    .child(panel.panel.title.clone()),
            )
            .child(render_node(&panel.panel.root, &theme, &callbacks))
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Panes, tabs, and editor
    // ------------------------------------------------------------------

    fn render_pane_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        self.render_pane_node(self.session.workspace().root(), cx)
    }

    fn render_pane_node(&self, node: &PaneNode, cx: &mut Context<Self>) -> AnyElement {
        match node {
            PaneNode::Leaf(pane) => self.render_leaf_pane(pane, cx),
            PaneNode::Split(split) => {
                let theme = self.theme;
                let first = self.render_pane_node(&split.first, cx);
                let second = self.render_pane_node(&split.second, cx);
                let container = div()
                    .flex()
                    .flex_1()
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .gap(px(1.0))
                    .bg(theme.divider);
                match split.direction {
                    SplitAxis::Horizontal => container
                        .flex_row()
                        .child(first)
                        .child(second)
                        .into_any_element(),
                    SplitAxis::Vertical => container
                        .flex_col()
                        .child(first)
                        .child(second)
                        .into_any_element(),
                }
            }
        }
    }

    fn render_leaf_pane(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let focused = pane.id() == self.session.workspace().focused_pane_id();
        let pane_id = pane.id();
        let tabs = self.render_tabs(pane, cx);
        let pane_focus = if focused {
            PaneFocusState::Focused
        } else {
            PaneFocusState::Unfocused
        };
        let view_header = pane
            .active_tab()
            .map(|tab| self.render_pane_view_header(tab, pane_focus, cx));
        let content = if self.stacked_tabs {
            self.render_stacked_pane(pane, cx)
        } else if focused {
            self.render_editor_area(cx)
        } else {
            self.render_static_pane(pane, cx)
        };
        let mut container = div()
            .id(SharedString::from(format!("pane-{}", pane.id().value())))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(160.0))
            .min_h(px(0.0))
            .bg(theme.background)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _event: &gpui::MouseDownEvent, _window, cx| {
                    this.focus_pane(pane_id, cx);
                }),
            )
            .child(tabs);
        if let Some(header) = view_header {
            container = container.child(header);
        }
        container.child(content).into_any_element()
    }

    fn render_pane_view_header(
        &self,
        tab: &Tab,
        pane_focus: PaneFocusState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let folder = self
            .session
            .note_path(tab.note())
            .and_then(|path| path.parent().map(ToOwned::to_owned))
            .or_else(|| {
                std::path::Path::new(tab.note().as_str())
                    .parent()
                    .map(|parent| parent.to_string_lossy().replace('\\', "/"))
                    .filter(|parent| !parent.is_empty())
            })
            .unwrap_or_default();
        let mut breadcrumb = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .text_size(px(FONT_UI_SMALLER));
        if !folder.is_empty() {
            breadcrumb = breadcrumb.child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(theme.outline)
                    .child(format!("{} / ", folder.replace('/', " / "))),
            );
        }
        let tab_note = tab.note().clone();
        let is_indexed = self
            .session
            .index()
            .is_some_and(|index| index.note(&tab_note).is_some());
        let renaming = pane_focus == PaneFocusState::Focused
            && matches!(
                &self.inline_rename,
                Some(InlineRename::Note {
                    note: active,
                    location: InlineRenameLocation::PaneHeader,
                }) if active == tab.note()
            );
        if renaming {
            breadcrumb = breadcrumb.child(
                div()
                    .flex_1()
                    .max_w(px(360.0))
                    .min_w(px(120.0))
                    .child(self.render_inline_rename_box(cx)),
            );
        } else {
            let mut title_pill = div()
                .id("pane-title-rename")
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(RADIUS_S))
                .overflow_hidden();
            if is_indexed {
                title_pill = title_pill
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.start_inline_rename_note(
                            tab_note.clone(),
                            InlineRenameLocation::PaneHeader,
                            cx,
                        );
                    }));
            }
            title_pill = title_pill.child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(tab.title().to_owned()),
            );
            if is_indexed {
                title_pill =
                    title_pill.child(div().flex_shrink_0().flex().items_center().child(icon(
                        IconName::Pencil,
                        12.0,
                        theme.muted,
                    )));
            }
            breadcrumb = breadcrumb.child(title_pill);
        }
        let previewing = tab.view() == ViewMode::Preview;
        let mut controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0();
        if tab.is_dirty() {
            controls = controls.child(
                div()
                    .id("tool-save")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.primary_container)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.on_primary_container)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.accent).text_color(theme.on_primary))
                    .on_click(cx.listener(Self::save_clicked))
                    .child(icon(IconName::Save, 13.0, theme.on_primary_container))
                    .child("Save"),
            );
        }
        let (preview_icon, preview_label) = if previewing {
            (IconName::BookOpen, "Reading")
        } else {
            (IconName::Pencil, "Editing")
        };
        let preview_color = if previewing {
            theme.primary
        } else {
            theme.muted
        };
        controls = controls
            .child(
                div()
                    .id("tool-preview")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(if previewing {
                        theme.border
                    } else {
                        theme.divider
                    })
                    .bg(if previewing {
                        theme.secondary_container
                    } else {
                        theme.panel_alt
                    })
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(preview_color)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(Self::preview_clicked))
                    .child(icon(preview_icon, 13.0, preview_color))
                    .child(preview_label),
            )
            .child(
                div()
                    .id("tool-find")
                    .size(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(Self::find_clicked))
                    .child(icon(
                        IconName::Search,
                        14.0,
                        if self.find_visible {
                            theme.primary
                        } else {
                            theme.muted
                        },
                    )),
            );
        div()
            .h(px(SUBHEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(16.0))
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.divider)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(breadcrumb)
            .child(controls)
            .into_any_element()
    }

    fn render_stacked_pane(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let focused = pane.id() == self.session.workspace().focused_pane_id();
        let theme = self.theme;
        if pane.tabs().is_empty() {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(theme.muted)
                .child("Empty pane")
                .into_any_element();
        }
        let active = pane.active_tab_id();
        let mut row = div()
            .id(SharedString::from(format!("stacked-{}", pane.id().value())))
            .flex()
            .flex_row()
            .flex_1()
            .min_h(px(0.0))
            .overflow_x_scroll();
        for tab in pane.tabs() {
            let is_active = active == Some(tab.id());
            let body = if focused && is_active {
                self.render_editor_area(cx)
            } else {
                self.render_static_tab(tab, cx)
            };
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "stacked-tab-{}",
                        tab.id().value()
                    )))
                    .flex()
                    .flex_col()
                    .w(px(380.0))
                    .min_w(px(260.0))
                    .min_h(px(0.0))
                    .border_r_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(5.0))
                            .border_b_1()
                            .border_color(theme.divider)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(if is_active {
                                theme.foreground
                            } else {
                                theme.muted
                            })
                            .bg(if is_active {
                                theme.secondary_container
                            } else {
                                theme.panel
                            })
                            .child(tab.title().to_owned()),
                    )
                    .child(body),
            );
        }
        row.into_any_element()
    }

    fn render_tabs(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .overflow_hidden()
            .px(px(8.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.divider);
        for tab in pane.tabs() {
            let active = pane.active_tab_id() == Some(tab.id());
            let tab_id = tab.id();
            let note = tab.note().clone();
            let menu_note = note.clone();
            let close_note = note.clone();
            let pinned = self.pinned_tabs.contains(&tab_id);
            let dirty = tab.is_dirty();
            let mut pill = div()
                .id(SharedString::from(format!("tab-{}", tab_id.value())))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(TAB_HEIGHT - 4.0))
                .min_w(px(TAB_MIN_WIDTH))
                .max_w(px(TAB_MAX_WIDTH))
                .overflow_hidden()
                .px(px(10.0))
                .rounded(px(6.0))
                .text_size(px(FONT_UI_SMALL))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.activate_tab(tab_id, note.clone(), cx);
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        this.overlay = Overlay::FileMenu {
                            note: menu_note.clone(),
                            tab: Some(tab_id),
                            position: event.position,
                        };
                        this.pending_focus = Some(FocusTarget::Workspace);
                        cx.notify();
                    }),
                );
            if active {
                pill = pill
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .text_color(theme.foreground)
                    .font_weight(gpui::FontWeight::MEDIUM);
            } else {
                pill = pill
                    .text_color(theme.muted)
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground));
            }
            if pinned {
                pill = pill.child(
                    div()
                        .id(SharedString::from(format!("pin-{}", tab_id.value())))
                        .size(px(14.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.toggle_tab_pin(tab_id, cx);
                        }))
                        .child(icon(IconName::Pin, 11.0, theme.primary)),
                );
            }
            if dirty {
                pill = pill.child(
                    div()
                        .size(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(theme.accent),
                );
            }
            let title = div()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(tab.title().to_owned());
            pill = pill.child(title).when(!pinned, |tab| {
                tab.child(
                    div()
                        .id(SharedString::from(format!("close-{}", tab_id.value())))
                        .size(px(16.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .hover(|style| style.bg(theme.hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            this.close_tab(tab_id, &close_note, cx);
                        }))
                        .child(icon(IconName::X, 12.0, theme.muted)),
                )
            });
            bar = bar.child(pill);
        }
        bar = bar
            .child(
                div()
                    .id("new-tab")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(26.0))
                    .flex_shrink_0()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(Self::new_note_clicked))
                    .child(icon(IconName::Plus, 14.0, theme.muted)),
            )
            .child(div().flex_1())
            .child(Self::sidebar_toggle(
                "toggle-right-sidebar",
                IconName::PanelRight,
                if self.right_visible {
                    theme.primary
                } else {
                    theme.muted
                },
                &theme,
                cx.listener(|this, _event, window, cx| {
                    this.right_visible = !this.right_visible;
                    this.redirect_right_sidebar_focus(window, cx);
                    cx.notify();
                }),
            ));
        bar.into_any_element()
    }

    fn render_editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(note) = self.session.active_note().cloned() else {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .bg(theme.background)
                .text_color(theme.muted)
                .child("Select a note or create a new one")
                .into_any_element();
        };
        if let Some(external) = self.render_external(&note) {
            return external;
        }
        let view = self
            .session
            .workspace()
            .focused_tab()
            .map_or(ViewMode::Source, Tab::view);
        let mut area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .bg(theme.background);
        if self.find_visible {
            area = area.child(self.render_find_bar(cx));
        }
        let content = match view {
            ViewMode::Source => {
                let scroll = self.editor.read(cx).scroll_handle().clone();
                div()
                    .id("editor-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .bg(theme.background)
                    .child(
                        div()
                            .w_full()
                            .max_w(px(CONTENT_MAX_WIDTH))
                            .mx_auto()
                            .px(px(32.0))
                            .py(px(24.0))
                            .child(self.editor.clone()),
                    )
                    .into_any_element()
            }
            ViewMode::Preview => {
                let weak = cx.weak_entity();
                let on_link: LinkHandler = Rc::new(move |target, app| {
                    let _ = weak.update(app, |this: &mut Self, cx| this.open_link(target, cx));
                });
                let empty = ParsedMarkdown::default();
                let parsed = self
                    .preview_cache
                    .get(&note)
                    .map_or(&empty, |cached| &cached.parsed);
                div()
                    .id("preview-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .bg(theme.background)
                    .child(
                        div()
                            .w_full()
                            .max_w(px(CONTENT_MAX_WIDTH))
                            .mx_auto()
                            .px(px(32.0))
                            .py(px(24.0))
                            .child(self.render_preview_markdown(parsed, &note, &theme, &on_link)),
                    )
                    .into_any_element()
            }
        };
        let mut viewport = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .child(content);
        if !self.suggest_popover.is_empty() {
            viewport = viewport.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left(px(32.0))
                    .w(px(380.0))
                    .max_w(px(380.0))
                    .rounded(px(RADIUS_M))
                    .overflow_hidden()
                    .shadow_lg()
                    .child(self.suggest_popover.render(&self.theme, {
                        let weak = cx.weak_entity();
                        Rc::new(move |index: usize, app: &mut App| {
                            let _ = weak.update(app, move |this: &mut Self, cx| {
                                this.accept_suggestion_at(index, SuggestAcceptKind::Whole, cx);
                            });
                        })
                    })),
            );
        }
        area.child(viewport).into_any_element()
    }

    fn render_static_pane(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(tab) = pane.active_tab() else {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(theme.muted)
                .child("Empty pane")
                .into_any_element();
        };
        self.render_static_tab(tab, cx)
    }

    fn render_static_tab(&self, tab: &Tab, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        if let Some(external) = self.render_external(tab.note()) {
            return external;
        }
        let weak = cx.weak_entity();
        let on_link: LinkHandler = Rc::new(move |target, app| {
            let _ = weak.update(app, |this: &mut Self, cx| this.open_link(target, cx));
        });
        let empty = ParsedMarkdown::default();
        let parsed = self
            .preview_cache
            .get(tab.note())
            .map_or(&empty, |cached| &cached.parsed);
        div()
            .id(SharedString::from(format!(
                "static-pane-{}",
                tab.id().value()
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .bg(theme.background)
            .child(
                div()
                    .w_full()
                    .max_w(px(CONTENT_MAX_WIDTH))
                    .mx_auto()
                    .px(px(24.0))
                    .py(px(16.0))
                    .child(self.render_preview_markdown(parsed, tab.note(), &theme, &on_link)),
            )
            .into_any_element()
    }

    fn render_preview_markdown(
        &self,
        parsed: &ParsedMarkdown,
        note: &NoteId,
        theme: &Theme,
        on_link: &LinkHandler,
    ) -> AnyElement {
        let body_size = FONT_TEXT * self.text_scale;
        let (Some(index), Some(root)) = (self.session.index(), self.session.vault_root()) else {
            return render_parsed_markdown_scaled(parsed, theme, body_size, on_link);
        };
        let resolver = PreviewEmbedResolver {
            index,
            root,
            source: Some(note.as_str()),
        };
        render_parsed_markdown_with(parsed, theme, body_size, on_link, &resolver)
    }

    fn render_find_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(6.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .w(px(200.0))
                    .child(self.recessed_input_well(self.find_input.clone())),
            )
            .child(
                div()
                    .w(px(200.0))
                    .child(self.recessed_input_well(self.replace_input.clone())),
            )
            .child(self.styled_button(
                "find-next",
                "Next",
                ButtonTone::Secondary,
                cx.listener(Self::find_next_clicked),
            ))
            .child(self.styled_button(
                "replace-one",
                "Replace",
                ButtonTone::Secondary,
                cx.listener(Self::replace_one_clicked),
            ))
            .child(self.styled_button(
                "replace-all",
                "All",
                ButtonTone::Secondary,
                cx.listener(Self::replace_all_clicked),
            ))
            .child(div().flex_1())
            .child(self.action_button("find-close", "Close", cx.listener(Self::close_find_clicked)))
            .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let vault = self
            .session
            .vault()
            .map_or_else(|| "No vault".to_owned(), |vault| vault.name().to_owned());
        let note_count = self.session.index().map_or(0, painit_core::VaultIndex::len);
        let view = self
            .session
            .workspace()
            .focused_tab()
            .map_or("—", |tab| match tab.view() {
                ViewMode::Source if self.editor.read(cx).live_preview_enabled() => "Live Preview",
                ViewMode::Source => "Source",
                ViewMode::Preview => "Reading",
            });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(24.0))
            .px(px(12.0))
            .bg(theme.surface_lowest)
            .border_t_1()
            .border_color(theme.divider)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.outline)
            .child(div().text_color(theme.muted).child(self.status.clone()))
            .child(div().flex_1())
            .child(format!("{note_count} notes"))
            .child(div().text_color(theme.divider).child("·"))
            .child(
                div()
                    .text_color(theme.primary)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(view),
            )
            .child(div().text_color(theme.divider).child("·"))
            .child(vault)
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Overlays
    // ------------------------------------------------------------------

    fn render_overlay(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let overlay = self.overlay.clone();
        if matches!(overlay, Overlay::Graph) {
            return self.graph_view.clone().map_or_else(
                || div().into_any_element(),
                |view| {
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .child(view)
                        .into_any_element()
                },
            );
        }
        if matches!(overlay, Overlay::Slides) {
            return self.slides_view.clone().map_or_else(
                || div().into_any_element(),
                |view| {
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .child(view)
                        .into_any_element()
                },
            );
        }
        if let Overlay::FileMenu {
            note,
            tab,
            position,
        } = &overlay
        {
            let menu_height = if tab.is_some() { 258.0 } else { 220.0 };
            let (menu_x, menu_y) = clamp_context_menu_position(
                *position,
                window.viewport_size(),
                CONTEXT_MENU_WIDTH,
                menu_height,
            );
            return Self::render_context_menu_layer(
                menu_x,
                menu_y,
                self.render_file_menu(note, *tab, cx),
                cx,
            );
        }
        if let Overlay::SidebarMenu { folder, position } = &overlay {
            let menu_height = if folder.is_some() { 160.0 } else { 130.0 };
            let (menu_x, menu_y) = clamp_context_menu_position(
                *position,
                window.viewport_size(),
                CONTEXT_MENU_WIDTH,
                menu_height,
            );
            return Self::render_context_menu_layer(
                menu_x,
                menu_y,
                self.render_sidebar_menu(folder.as_deref(), cx),
                cx,
            );
        }
        let content = match overlay {
            Overlay::None => return div().into_any_element(),
            Overlay::Welcome if self.session.vault().is_none() => return div().into_any_element(),
            Overlay::Welcome => self.render_welcome(cx),
            Overlay::Palette(mode) => self.render_palette(mode, cx),
            Overlay::Settings => self.render_settings(cx),
            Overlay::Conflict => self.render_conflict(cx),
            Overlay::ConfirmUnsaved(action) => self.render_confirm_unsaved(&action, cx),
            Overlay::Dialog(mode) => self.render_dialog(&mode, cx),
            Overlay::CreateLink(target) => self.render_create_link(&target, cx),
            Overlay::Graph
            | Overlay::Slides
            | Overlay::FileMenu { .. }
            | Overlay::SidebarMenu { .. } => div().into_any_element(),
            Overlay::ConfirmDelete(note) => self.render_confirm_delete(&note, cx),
            Overlay::ConfirmDeleteFolder(folder) => self.render_confirm_delete_folder(&folder, cx),
            Overlay::Recovery => self.render_recovery(cx),
            Overlay::Help => self.render_help(cx),
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(70.0))
            .bg(rgba(0x180B_08B8))
            .child(content)
            .into_any_element()
    }

    fn render_context_menu_layer(
        menu_x: f32,
        menu_y: f32,
        menu: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("context-menu-dismiss")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.overlay = Overlay::None;
                    this.pending_focus = Some(this.note_focus_target());
                    cx.notify();
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.overlay = Overlay::None;
                    this.pending_focus = Some(this.note_focus_target());
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(menu_x))
                    .top(px(menu_y))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                    )
                    .child(menu),
            )
            .into_any_element()
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let current = self
            .session
            .vault()
            .map_or_else(String::new, |vault| vault.name().to_owned());
        self.style_modal_card(div().id("welcome-card"), 560.0)
            .gap(px(12.0))
            .p(px(24.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().size(px(10.0)).rounded_full().bg(theme.accent))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("painit"),
                    ),
            )
            .child(div().text_size(px(FONT_UI_SMALL)).text_color(theme.muted).child(
                "Local-first Markdown notes. Open an existing vault folder or create a new one.",
            ))
            .child(div().h(px(2.0)))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child(if current.is_empty() {
                        "Vault directory".to_owned()
                    } else {
                        format!("Current vault: {current}")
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
                        "welcome-settings",
                        "Plugins",
                        ButtonTone::Secondary,
                        cx.listener(Self::settings_clicked),
                    )),
            )
            .into_any_element()
    }

    fn render_palette(&self, mode: PaletteMode, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let entries = &self.palette_cache.entries;
        let selected = self.palette_selection.min(entries.len().saturating_sub(1));
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(px(360.0))
            .overflow_y_scroll()
            .gap(px(2.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .p(px(10.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No matches"),
            );
        }
        for (index, entry) in entries.iter().enumerate() {
            let active = index == selected;
            let action_index = index;
            let mut row = div()
                .id(SharedString::from(format!("palette-entry-{index}")))
                .relative()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(RADIUS_M))
                .bg(if active {
                    theme.secondary_container
                } else {
                    theme.surface_high
                })
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.execute_palette_index(action_index, cx);
                }))
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.foreground)
                        .child(highlighted_text(&entry.title, &entry.ranges, theme.primary)),
                )
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(if active {
                            theme.foreground
                        } else {
                            theme.outline
                        })
                        .child(entry.detail.clone()),
                );
            if active {
                row = row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(5.0))
                        .bottom(px(5.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                );
            }
            list = list.child(row);
        }
        self.style_modal_card(div().id("palette-card"), 640.0)
            .gap(px(8.0))
            .p(px(12.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child(match mode {
                        PaletteMode::Commands => "Command Palette",
                        PaletteMode::Notes => "Quick Note Switcher",
                    }),
            )
            .child(self.recessed_input_well(self.palette_input.clone()))
            .child(list)
            .into_any_element()
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut nav = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(184.0))
            .gap(px(2.0))
            .pr(px(10.0))
            .border_r_1()
            .border_color(theme.divider);
        for tab in SettingsTab::ALL {
            let active = self.settings_tab == tab;
            let mut item = div()
                .id(SharedString::from(format!("settings-tab-{}", tab.label())))
                .relative()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(RADIUS_S))
                .text_size(px(FONT_UI_SMALL))
                .text_color(if active {
                    theme.foreground
                } else {
                    theme.muted
                })
                .bg(if active {
                    theme.secondary_container
                } else {
                    theme.surface_high
                })
                .cursor_pointer()
                .when(!active, |item| {
                    item.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                })
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.settings_tab = tab;
                    cx.notify();
                }))
                .child(tab.label());
            if active {
                item = item.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(5.0))
                        .bottom(px(5.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                );
            }
            nav = nav.child(item);
        }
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
        };
        self.style_modal_card(div().id("settings-card"), 860.0)
            .track_focus(&self.settings_focus)
            .key_context("Settings")
            .overflow_hidden()
            .gap(px(12.0))
            .h(px(620.0))
            .p(px(16.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(12.0))
                    .pb(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child(format!("Settings · {}", self.settings_tab.label())),
                    )
                    .child(div().flex_shrink_0().child(self.styled_button(
                        "settings-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(Self::close_settings_clicked),
                    ))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(nav)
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
                            .px(px(16.0))
                            .gap(px(6.0))
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    fn render_general_settings(&self, _cx: &mut Context<Self>) -> AnyElement {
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

    fn render_editor_settings(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_files_settings(&self, cx: &mut Context<Self>) -> AnyElement {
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
        if let Some(folder) = app
            .new_file_folder_path
            .as_deref()
            .filter(|path| !path.is_empty())
        {
            pane = pane.child(self.settings_text_row("New note folder", folder));
        }
        if let Some(folder) = app
            .attachment_folder_path
            .as_deref()
            .filter(|path| !path.is_empty())
        {
            pane = pane.child(self.settings_text_row("Attachment folder", folder));
        }
        pane.child(self.settings_text_row(
            "Excluded files",
            &format!("{} rule(s)", app.ignore_filters().len()),
        ))
        .into_any_element()
    }

    fn render_text_settings(&self, fields: &[SettingText], cx: &mut Context<Self>) -> AnyElement {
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

    fn render_recovery_settings(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_hotkey_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut list = div().w_full().min_w(px(0.0)).flex().flex_col();
        let commands: Vec<(String, Vec<String>)> = self
            .session
            .commands()
            .named()
            .filter(|command| command.is_named())
            .map(|command| {
                let keys = command
                    .hotkeys
                    .iter()
                    .map(painit_core::commands::hotkey_label)
                    .collect();
                (command.name.clone(), keys)
            })
            .collect();
        for (index, (name, keys)) in commands.into_iter().enumerate() {
            let right = if keys.is_empty() {
                div()
                    .flex_shrink_0()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.faint)
                    .child("Unbound")
            } else {
                let mut badges = div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.0));
                for key in keys {
                    badges = badges.child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_highest)
                            .border_1()
                            .border_color(theme.border)
                            .text_size(px(11.0))
                            .text_color(theme.foreground)
                            .child(key),
                    );
                }
                badges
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
        let _ = cx;
        list.into_any_element()
    }

    fn render_core_plugin_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let settings = self
            .session
            .vault_settings()
            .and_then(|settings| settings.core_plugins.as_ref());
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
        }
        list.into_any_element()
    }

    fn render_community_plugins(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn settings_text_row(&self, label: &str, value: &str) -> AnyElement {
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

    fn settings_toggle_row(&self, toggle: AppToggle, cx: &mut Context<Self>) -> AnyElement {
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

    fn settings_choice_row(&self, choice: AppChoice, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_tab_size_settings(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn set_app_toggle(&mut self, toggle: AppToggle, cx: &mut Context<Self>) {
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

    fn set_app_choice(&mut self, choice: AppChoice, value: &str, cx: &mut Context<Self>) {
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

    fn adjust_recovery(&mut self, interval_delta: f64, days_delta: i32, cx: &mut Context<Self>) {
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

    fn adjust_tab_size(&mut self, delta: i32, cx: &mut Context<Self>) {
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

    fn apply_app_settings(
        &mut self,
        app: &painit_core::settings::AppConfig,
        cx: &mut Context<Self>,
    ) {
        let indent = if app.use_tab == Some(true) {
            "\t".to_owned()
        } else {
            " ".repeat(usize::from(app.tab_size.unwrap_or(4).clamp(1, 8)))
        };
        let vim = app.vim_mode.unwrap_or(false);
        self.editor.update(cx, |area, cx| {
            area.set_indent(indent, cx);
            area.set_vim_enabled(vim, cx);
        });
    }

    fn set_core_plugin(&mut self, id: &str, state: OnOff, cx: &mut Context<Self>) {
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
    fn render_appearance_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let base = self
            .session
            .vault_settings()
            .and_then(crate::backend::VaultSettings::base_font_size)
            .unwrap_or(FONT_TEXT);
        div()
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
            )
            .into_any_element()
    }

    /// Changes the vault base font size and writes `appearance.json`.
    fn adjust_base_font_size(&mut self, delta: i32, cx: &mut Context<Self>) {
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
                self.status = format!("Base font size set to {next}px");
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }

    fn render_conflict(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(conflict) = self.conflict.clone() else {
            return div().into_any_element();
        };
        let (title, description, reload_label, keep_label) = match conflict.kind {
            ConflictKind::Modified => (
                "External modification detected",
                format!(
                    "{} changed on disk while local edits were unsaved. Choose how to preserve both versions.",
                    conflict.path.as_str()
                ),
                "Reload disk version (Ctrl+1)",
                "Keep local and overwrite (Ctrl+2)",
            ),
            ConflictKind::Deleted => (
                "External deletion detected",
                format!(
                    "{} was deleted on disk while local edits were unsaved. Choose how to preserve the local draft.",
                    conflict.path.as_str()
                ),
                "Discard local draft (Ctrl+1)",
                "Recreate local version (Ctrl+2)",
            ),
        };
        self.style_modal_card(div().id("conflict-card"), 560.0)
            .track_focus(&self.conflict_focus)
            .key_context("Conflict")
            .gap(px(10.0))
            .p(px(20.0))
            .border_color(theme.danger)
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.danger)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(description),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "conflict-reload",
                        reload_label,
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::ReloadDisk, cx);
                        }),
                    ))
                    .child(self.styled_button(
                        "conflict-keep",
                        keep_label,
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::KeepLocal, cx);
                        }),
                    ))
                    .child(self.styled_button(
                        "conflict-copy",
                        "Save conflict copy (Ctrl+3)",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::SaveCopy, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn context_menu_card(
        &self,
        id: impl Into<ElementId>,
        header: impl Into<SharedString>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        div()
            .id(id)
            .flex()
            .flex_col()
            .w(px(CONTEXT_MENU_WIDTH))
            .p(px(4.0))
            .gap(px(2.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(
                div()
                    .min_w(px(0.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.0))
                    .text_color(theme.outline)
                    .child(header.into()),
            )
    }

    fn context_menu_divider(&self) -> AnyElement {
        div()
            .h(px(1.0))
            .my(px(2.0))
            .bg(self.theme.divider)
            .into_any_element()
    }

    fn context_menu_item(
        &self,
        id: impl Into<ElementId>,
        glyph: IconName,
        label: impl Into<SharedString>,
        tone: MenuItemTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let (text_color, icon_color, hover_bg) = match tone {
            MenuItemTone::Normal => (theme.foreground, theme.muted, theme.hover),
            MenuItemTone::Danger => (theme.danger, theme.danger, theme.danger.opacity(0.14)),
        };
        div()
            .id(id)
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(RADIUS_S))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(FONT_UI_SMALL))
            .text_color(text_color)
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(handler)
            .child(icon(glyph, 14.0, icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label.into()),
            )
            .into_any_element()
    }

    fn render_file_menu(
        &self,
        note: &NoteId,
        tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = self
            .session
            .note_path(note)
            .map_or_else(String::new, |path| path.as_str().to_owned());
        let parent = self
            .session
            .note_path(note)
            .and_then(|note_path| note_path.parent())
            .filter(|dir| !dir.is_empty())
            .map(ToOwned::to_owned);
        let target = note.clone();
        let rename = note.clone();
        let move_note = note.clone();
        let duplicate = note.clone();
        let delete = note.clone();
        let mut card = self.context_menu_card("file-menu-card", path);
        if let Some(tab) = tab {
            let label = if self.pinned_tabs.contains(&tab) {
                "Unpin tab"
            } else {
                "Pin tab"
            };
            card = card
                .child(self.context_menu_item(
                    "file-menu-pin",
                    IconName::Pin,
                    label,
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.toggle_tab_pin(tab, cx);
                    }),
                ))
                .child(self.context_menu_divider());
        }
        card.child(self.context_menu_item(
            "file-menu-new-note",
            IconName::FilePlus,
            "New note",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                let mode = match &parent {
                    Some(dir) => DialogMode::NewNoteIn(dir.clone()),
                    None => DialogMode::NewNote,
                };
                this.open_dialog(mode, cx);
            }),
        ))
        .child(self.context_menu_item(
            "file-menu-open",
            IconName::FileText,
            "Open",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.open_note(target.clone(), cx);
            }),
        ))
        .child(self.context_menu_item(
            "file-menu-rename",
            IconName::Pencil,
            "Rename",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.start_inline_rename_note(rename.clone(), InlineRenameLocation::FileTree, cx);
            }),
        ))
        .child(self.context_menu_item(
            "file-menu-move",
            IconName::Folder,
            "Move to...",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.open_dialog(DialogMode::Move(move_note.clone()), cx);
            }),
        ))
        .child(self.context_menu_item(
            "file-menu-duplicate",
            IconName::Plus,
            "Duplicate",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.open_dialog(DialogMode::Duplicate(duplicate.clone()), cx);
            }),
        ))
        .child(self.context_menu_divider())
        .child(self.context_menu_item(
            "file-menu-delete",
            IconName::X,
            "Delete",
            MenuItemTone::Danger,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::ConfirmDelete(delete.clone());
                this.pending_focus = Some(FocusTarget::Workspace);
                cx.notify();
            }),
        ))
        .into_any_element()
    }

    fn render_sidebar_menu(&self, folder: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let header = folder.unwrap_or("Vault").to_owned();
        let mut card = self.context_menu_card("sidebar-menu-card", header);
        if let Some(dir) = folder {
            let note_dir = dir.to_owned();
            let folder_dir = dir.to_owned();
            let rename_dir = dir.to_owned();
            let delete_dir = dir.to_owned();
            card = card
                .child(self.context_menu_item(
                    "sidebar-menu-new-note",
                    IconName::FilePlus,
                    "New note",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewNoteIn(note_dir.clone()), cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-folder",
                    IconName::FolderPlus,
                    "New folder",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewFolderIn(folder_dir.clone()), cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-rename-folder",
                    IconName::Pencil,
                    "Rename folder",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.start_inline_rename_folder(rename_dir.clone(), cx);
                    }),
                ))
                .child(self.context_menu_divider())
                .child(self.context_menu_item(
                    "sidebar-menu-delete-folder",
                    IconName::X,
                    "Delete folder",
                    MenuItemTone::Danger,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::ConfirmDeleteFolder(delete_dir.clone());
                        this.pending_focus = Some(FocusTarget::Workspace);
                        cx.notify();
                    }),
                ));
        } else {
            let (toggle_label, toggle_icon) = if self.any_folder_expanded() {
                ("Collapse all folders", IconName::ChevronsDownUp)
            } else {
                ("Expand all folders", IconName::ChevronsUpDown)
            };
            card = card
                .child(self.context_menu_item(
                    "sidebar-menu-new-note",
                    IconName::FilePlus,
                    "New note",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewNote, cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-folder",
                    IconName::FolderPlus,
                    "New folder",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewFolder, cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-toggle-all",
                    toggle_icon,
                    toggle_label,
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.pending_focus = Some(this.note_focus_target());
                        this.toggle_all_folders(cx);
                    }),
                ));
        }
        card.into_any_element()
    }

    fn render_recovery(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let note = self
            .recovery_note
            .as_ref()
            .map_or_else(String::new, |note| note.as_str().to_owned());
        let mut list = div()
            .id("recovery-list")
            .flex()
            .flex_col()
            .w(px(260.0))
            .gap(px(2.0))
            .pr(px(8.0))
            .border_r_1()
            .border_color(theme.divider)
            .overflow_y_scroll();
        if self.recovery_entries.is_empty() {
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("No snapshots yet. Save a note to start its history."),
            );
        }
        for (index, entry) in self.recovery_entries.iter().enumerate() {
            let active = index == self.recovery_selection;
            let row = div()
                .id(SharedString::from(format!("recovery-{}", entry.id)))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(RADIUS_S))
                .bg(if active {
                    theme.secondary_container
                } else {
                    theme.surface_high
                })
                .text_size(px(FONT_UI_SMALLER))
                .text_color(if active {
                    theme.foreground
                } else {
                    theme.muted
                })
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.select_recovery(index, cx);
                }))
                .child(recovery_time(entry.created_ms));
            list = list.child(row);
        }
        let preview = div()
            .id("recovery-preview")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .ml(px(10.0))
            .p(px(12.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
            .overflow_y_scroll()
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.foreground)
            .child(self.recovery_preview.clone());
        self.style_modal_card(div().id("recovery-card"), 860.0)
            .gap(px(10.0))
            .h(px(560.0))
            .p(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .pb(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child(format!("File recovery · {note}")),
                    )
                    .child(self.styled_button(
                        "recovery-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(list)
                    .child(preview),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(self.styled_button(
                        "recovery-delete",
                        "Delete snapshot",
                        ButtonTone::Danger,
                        cx.listener(|this, _event, _window, cx| this.delete_recovery(cx)),
                    ))
                    .child(self.styled_button(
                        "recovery-restore",
                        "Restore",
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| this.restore_recovery(cx)),
                    )),
            )
            .into_any_element()
    }

    fn render_confirm_delete(&self, note: &NoteId, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let path = self
            .session
            .note_path(note)
            .map_or_else(|| note.as_str().to_owned(), |path| path.as_str().to_owned());
        let target = note.clone();
        self.style_modal_card(div().id("confirm-delete-card"), 460.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Delete note?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(format!("{path} will be removed from the vault.")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "confirm-delete-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-delete-yes",
                        "Delete",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.delete_note(&target, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_confirm_delete_folder(&self, folder: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let prefix = format!("{folder}/");
        let count = self.session.index().map_or(0, |index| {
            index
                .notes()
                .filter(|indexed| indexed.path().as_str().starts_with(&prefix))
                .count()
        });
        let message = if count > 0 {
            let noun = if count == 1 { "note" } else { "notes" };
            format!("Delete folder '{folder}' and {count} {noun} inside it? This cannot be undone.")
        } else {
            format!("Delete folder '{folder}'? This cannot be undone.")
        };
        let target = folder.to_owned();
        self.style_modal_card(div().id("confirm-delete-folder-card"), 460.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Delete folder?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(message),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "cancel-delete-folder",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-delete-folder",
                        "Delete folder",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.delete_folder(&target, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_confirm_unsaved(&self, action: &UnsavedAction, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let description = match action {
            UnsavedAction::CloseTab { note, .. } => format!(
                "{} has unsaved changes. Save before closing this tab?",
                self.session
                    .note_title(note)
                    .unwrap_or_else(|| note.as_str())
            ),
            UnsavedAction::CloseWindow => {
                "The window has unsaved notes. Save them before closing?".to_owned()
            }
            UnsavedAction::OpenVault(_) => {
                "The vault has unsaved notes. Save them before switching vaults?".to_owned()
            }
        };
        self.style_modal_card(div().id("confirm-unsaved-card"), 520.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Unsaved changes"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(description),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "unsaved-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::confirm_unsaved_cancel),
                    ))
                    .child(self.styled_button(
                        "unsaved-discard",
                        "Discard",
                        ButtonTone::Danger,
                        cx.listener(Self::confirm_unsaved_discard),
                    ))
                    .child(self.styled_button(
                        "unsaved-save",
                        "Save",
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_unsaved_save),
                    )),
            )
            .into_any_element()
    }

    fn render_dialog(&self, mode: &DialogMode, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let (title, prompt) = match mode {
            DialogMode::NewNote | DialogMode::NewNoteIn(_) => (
                "New note",
                "Path relative to the vault (for example notes/idea.md)",
            ),
            DialogMode::NewFolder | DialogMode::NewFolderIn(_) => {
                ("New folder", "Folder path relative to the vault")
            }
            DialogMode::Move(_) => ("Move note", "New vault-relative path for the note"),
            DialogMode::Duplicate(_) => ("Duplicate note", "Vault-relative path for the copy"),
            DialogMode::SettingText(field) => (field.label(), "Leave empty to use the default"),
        };
        self.style_modal_card(div().id("dialog-card"), 480.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(prompt),
            )
            .child(self.recessed_input_well(self.dialog_input.clone()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "dialog-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "dialog-confirm",
                        match mode {
                            DialogMode::NewNote | DialogMode::NewNoteIn(_) => "Create",
                            DialogMode::NewFolder | DialogMode::NewFolderIn(_) => "Create folder",
                            DialogMode::Move(_) => "Move",
                            DialogMode::Duplicate(_) => "Duplicate",
                            DialogMode::SettingText(_) => "Save",
                        },
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_dialog_clicked),
                    )),
            )
            .into_any_element()
    }

    fn render_create_link(&self, target: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        self.style_modal_card(div().id("create-link-card"), 480.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Create missing note?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(format!("No note matches [[{target}]]. Create it now?")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "create-link-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "create-link-confirm",
                        "Create note",
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_create_link_clicked),
                    )),
            )
            .into_any_element()
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_focus(window, cx);
        if self.session.vault().is_some() {
            self.refresh_sidebar_cache();
            self.refresh_preview_cache();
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
            .on_action(cx.listener(Self::show_bookmarks_action))
            .on_action(cx.listener(Self::open_graph_action))
            .on_action(cx.listener(Self::toggle_pin_action))
            .on_action(cx.listener(Self::toggle_stacked_action))
            .on_action(cx.listener(Self::open_help_action))
            .on_action(cx.listener(Self::goto_tab1_action))
            .on_action(cx.listener(Self::goto_tab2_action))
            .on_action(cx.listener(Self::goto_tab3_action))
            .on_action(cx.listener(Self::goto_tab4_action))
            .on_action(cx.listener(Self::goto_tab5_action))
            .on_action(cx.listener(Self::goto_tab6_action))
            .on_action(cx.listener(Self::goto_tab7_action))
            .on_action(cx.listener(Self::goto_tab8_action))
            .on_action(cx.listener(Self::rename_active_note))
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
                    .flex()
                    .justify_center()
                    .items_center()
                    .bg(rgba(0x180B_08B8))
                    .child(
                        div()
                            .px(px(16.0))
                            .py(px(10.0))
                            .rounded(px(RADIUS_L))
                            .bg(theme.surface_high)
                            .border_1()
                            .border_color(theme.border)
                            .shadow_lg()
                            .text_color(theme.foreground)
                            .child("Opening vault…"),
                    ),
            );
        }

        root.child(self.render_overlay(window, cx))
    }
}

/// Collects every declarative text input in a plugin panel tree.
fn collect_text_inputs(node: &DeclarativeUiNode, out: &mut Vec<(String, String, Option<String>)>) {
    match node {
        DeclarativeUiNode::TextInput {
            id,
            value,
            placeholder,
            ..
        } => out.push((id.clone(), value.clone(), placeholder.clone())),
        DeclarativeUiNode::List { items, .. } => {
            for item in items {
                collect_text_inputs(item, out);
            }
        }
        DeclarativeUiNode::Stack { children, .. } => {
            for child in children {
                collect_text_inputs(child, out);
            }
        }
        DeclarativeUiNode::Text { .. }
        | DeclarativeUiNode::Button { .. }
        | DeclarativeUiNode::Table { .. } => {}
    }
}

/// Collects every note currently displayed in a preview or unfocused split pane.
fn collect_preview_notes(workspace: &Workspace, out: &mut Vec<NoteId>) {
    let focused_pane = workspace.focused_pane_id();
    let mut stack = vec![workspace.root()];
    while let Some(node) = stack.pop() {
        match node {
            PaneNode::Leaf(pane) => {
                if let Some(tab) = pane.active_tab()
                    && (pane.id() != focused_pane || tab.view() == ViewMode::Preview)
                {
                    out.push(tab.note().clone());
                }
            }
            PaneNode::Split(split) => {
                stack.push(&split.second);
                stack.push(&split.first);
            }
        }
    }
}

/// Checks that both the global catalog/panel epoch and the per-plugin panel
/// epoch still match the in-flight render task.
fn plugin_panel_epoch_matches(
    current_global: u64,
    current_per_plugin: Option<u64>,
    task_global: u64,
    task_per_plugin: u64,
) -> bool {
    current_global == task_global && current_per_plugin == Some(task_per_plugin)
}

/// Removes stale input entities and subscriptions belonging to `plugin` that
/// are no longer present in `active_keys`.
fn prune_plugin_input_maps<V, S>(
    inputs: &mut BTreeMap<String, V>,
    subscriptions: &mut BTreeMap<String, S>,
    plugin: &PluginId,
    active_keys: &BTreeSet<String>,
) {
    let prefix = format!("{}:", plugin.as_str());
    inputs.retain(|key, _| !key.starts_with(&prefix) || active_keys.contains(key));
    subscriptions.retain(|key, _| !key.starts_with(&prefix) || active_keys.contains(key));
}

/// Scores a fuzzy subsequence match with the shared `painit-core` matcher.
///
/// Higher is better and `None` means no match. Delegating here keeps command
/// palette ranking aligned with the quick switcher and link completion.
fn fuzzy_score(needle: &str, haystack: &str) -> Option<f64> {
    painit_core::fuzzy_match(needle.trim(), haystack).map(|matched| matched.score)
}

/// Returns whether `value` already ends in a Markdown extension, ignoring case.
fn has_markdown_extension(value: &str) -> bool {
    value
        .rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

/// Returns the label shown under a full-text result.
fn search_field_label(field: SearchField) -> &'static str {
    match field {
        SearchField::Title => "Title",
        SearchField::Alias => "Alias",
        SearchField::Tag => "Tag",
        SearchField::Path => "Path",
        SearchField::Content => "Content",
        SearchField::All => "Every note",
    }
}

/// Builds single-line input colors seated on the recessed lowest surface.
fn single_line_input_colors(theme: &Theme) -> TextAreaColors {
    let mut colors = TextAreaColors::from_theme(theme);
    colors.background = theme.surface_lowest;
    colors
}

/// Renders a wikilink as it was written in the note.
fn link_written(link: &painit_core::WikiLink) -> String {
    let mut out = link.target.clone();
    if let Some(heading) = &link.heading {
        out.push('#');
        out.push_str(heading);
    }
    if let Some(alias) = &link.alias {
        out.push('|');
        out.push_str(alias);
    }
    out
}

/// A row label that truncates instead of widening its sidebar.
fn ellipsis_label(label: String) -> gpui::Div {
    div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(label)
}

/// The line of the last outline entry at or above a one-based source line.
fn heading_at_line(outline: &[OutlineEntry], line: u32) -> Option<u32> {
    outline
        .iter()
        .map(|entry| entry.line)
        .take_while(|entry| *entry <= line)
        .last()
}

/// Whether a property value starts with an ISO date.
fn looks_like_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 10
        && bytes.iter().take(10).enumerate().all(|(index, byte)| {
            if matches!(index, 4 | 7) {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// The glyph a property row shows for its type.
fn property_icon(row: &PropertyRow) -> IconName {
    match row.kind {
        "tags" => IconName::Hash,
        "list" | "object" => IconName::List,
        "bool" => IconName::CheckCircle,
        _ if looks_like_date(&row.value) => IconName::Calendar,
        _ => IconName::FileText,
    }
}

/// Returns the current Unix time in milliseconds for bookmark `ctime`.
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Renders `text` with `ranges` highlighted in `color`.
///
/// Ranges outside the text or on a non-character boundary are dropped rather
/// than handed to GPUI, whose debug assertions reject them.
fn highlighted_text(text: &str, ranges: &[Range<usize>], color: gpui::Hsla) -> AnyElement {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = ranges
        .iter()
        .filter(|range| {
            range.start < range.end
                && range.end <= text.len()
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end)
        })
        .map(|range| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(color),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    if highlights.is_empty() {
        return div()
            .child(SharedString::from(text.to_owned()))
            .into_any_element();
    }
    StyledText::new(text.to_owned())
        .with_highlights(highlights)
        .into_any_element()
}

/// Decorates each matching palette entry with its fuzzy score once, sorts by
/// score descending (then title ascending), and strips the scores.
fn rank_command_entries(query: &str, entries: Vec<PaletteEntry>) -> Vec<PaletteEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return entries;
    }
    let mut scored: Vec<(f64, PaletteEntry)> = entries
        .into_iter()
        .filter_map(|entry| {
            let title_score = fuzzy_score(trimmed, &entry.title);
            let detail_score = fuzzy_score(trimmed, &entry.detail);
            let best = match (title_score, detail_score) {
                (Some(title), Some(detail)) => (title + 4.0).max(detail),
                (Some(title), None) => title,
                (None, Some(detail)) => detail,
                (None, None) => return None,
            };
            Some((best, entry))
        })
        .collect();
    scored.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.title.cmp(&right.1.title))
    });
    scored.into_iter().map(|(_, entry)| entry).collect()
}

/// Keeps the file selection on a note that still exists, preferring the active
/// note and then the first note when the previous selection disappeared.
fn resolve_file_selection(
    selected: Option<&NoteId>,
    active: Option<&NoteId>,
    notes: &[NoteId],
) -> Option<NoteId> {
    selected
        .filter(|note| notes.contains(note))
        .or_else(|| active.filter(|note| notes.contains(note)))
        .or_else(|| notes.first())
        .cloned()
}

/// Picks a focus target that corresponds to a rendered surface.
fn focus_target_for_view(view: Option<ViewMode>) -> FocusTarget {
    match view {
        Some(ViewMode::Source) => FocusTarget::Editor,
        Some(ViewMode::Preview) | None => FocusTarget::Workspace,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalKind {
    Canvas,
    Bases,
    Pdf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabDirty {
    Clean,
    Dirty,
}

impl TabDirty {
    const fn is_dirty(self) -> bool {
        matches!(self, Self::Dirty)
    }
}

impl From<bool> for TabDirty {
    fn from(dirty: bool) -> Self {
        if dirty { Self::Dirty } else { Self::Clean }
    }
}

fn recovery_time(created_ms: u64) -> String {
    let millis = i64::try_from(created_ms).unwrap_or(i64::MAX);
    chrono::DateTime::from_timestamp_millis(millis).map_or_else(
        || format!("{created_ms} ms"),
        |at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

fn stamp_from(at: &chrono::DateTime<chrono::Local>) -> painit_core::templates::Stamp {
    painit_core::templates::Stamp {
        year: i64::from(at.year()),
        month: at.month(),
        day: at.day(),
        hour: at.hour(),
        minute: at.minute(),
        second: at.second(),
    }
}

fn workspace_node_value(node: &PaneNode) -> Value {
    match node {
        PaneNode::Leaf(pane) => {
            let active = pane
                .active_tab_id()
                .and_then(|id| pane.tabs().iter().position(|tab| tab.id() == id));
            let tabs: Vec<Value> = pane
                .tabs()
                .iter()
                .map(|tab| {
                    json!({
                        "note": tab.note().as_str(),
                        "title": tab.title(),
                        "view": match tab.view() {
                            ViewMode::Source => "source",
                            ViewMode::Preview => "preview",
                        },
                    })
                })
                .collect();
            json!({"type": "leaf", "active": active, "tabs": tabs})
        }
        PaneNode::Split(split) => json!({
            "type": "split",
            "axis": match split.direction {
                SplitAxis::Horizontal => "horizontal",
                SplitAxis::Vertical => "vertical",
            },
            "first": workspace_node_value(&split.first),
            "second": workspace_node_value(&split.second),
        }),
    }
}

fn restore_workspace_node(
    workspace: &mut Workspace,
    pane: PaneId,
    value: &Value,
) -> Result<(), String> {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if kind == "split" {
        let axis = match value.get("axis").and_then(Value::as_str) {
            Some("horizontal") => SplitAxis::Horizontal,
            Some("vertical") => SplitAxis::Vertical,
            _ => return Err("Saved workspace has an invalid split axis".to_owned()),
        };
        workspace
            .focus_pane(pane)
            .map_err(|error| error.to_string())?;
        let second = workspace
            .split(axis, None)
            .map_err(|error| error.to_string())?;
        let (Some(first_value), Some(second_value)) = (value.get("first"), value.get("second"))
        else {
            return Err("Saved workspace split has no children".to_owned());
        };
        restore_workspace_node(workspace, pane, first_value)?;
        restore_workspace_node(workspace, second, second_value)?;
        return Ok(());
    }
    let Some(tabs) = value.get("tabs").and_then(Value::as_array) else {
        return Err("Saved workspace leaf has no tabs".to_owned());
    };
    let mut tab_ids = Vec::new();
    for tab in tabs {
        let Some(note) = tab.get("note").and_then(Value::as_str) else {
            continue;
        };
        let Ok(note_id) = NoteId::new(note.to_owned()) else {
            continue;
        };
        let title = tab
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(note)
            .to_owned();
        if let Ok(tab_id) = workspace.open_note_in_pane(pane, note_id, title.clone()) {
            if let Some(saved) = workspace.tab_mut(tab_id) {
                saved.set_view(
                    if tab.get("view").and_then(Value::as_str) == Some("preview") {
                        ViewMode::Preview
                    } else {
                        ViewMode::Source
                    },
                );
            }
            tab_ids.push(tab_id);
        }
    }
    if let Some(active) = value
        .get("active")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| tab_ids.get(index))
    {
        let _already_active = workspace.activate_tab(*active);
    }
    Ok(())
}

#[derive(Default)]
struct FolderTreeNode {
    subfolders: BTreeMap<String, Self>,
    files: Vec<FileTreeLeaf>,
}

enum FileTreeLeaf {
    Note {
        path: NotePath,
        note: NoteId,
        title: String,
    },
    External {
        path: String,
        note: NoteId,
        title: String,
        canvas: bool,
    },
}

impl FileTreeLeaf {
    fn title_and_path(&self) -> (&str, &str) {
        match self {
            Self::Note { path, title, .. } => (title.as_str(), path.as_str()),
            Self::External { path, title, .. } => (title.as_str(), path.as_str()),
        }
    }

    fn cmp_natural(&self, other: &Self) -> std::cmp::Ordering {
        let (left_title, left_path) = self.title_and_path();
        let (right_title, right_path) = other.title_and_path();
        natural_cmp(left_title, right_title).then_with(|| natural_cmp(left_path, right_path))
    }
}

fn natural_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    let mut left_rest = left;
    let mut right_rest = right;

    while !left_rest.is_empty() && !right_rest.is_empty() {
        let left_is_digit = left_rest.as_bytes().first().is_some_and(u8::is_ascii_digit);
        let right_is_digit = right_rest
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit);

        if left_is_digit && right_is_digit {
            let left_len = left_rest.bytes().take_while(u8::is_ascii_digit).count();
            let right_len = right_rest.bytes().take_while(u8::is_ascii_digit).count();
            let (left_run, next_left) = left_rest.split_at(left_len);
            let (right_run, next_right) = right_rest.split_at(right_len);

            let left_trimmed = left_run.trim_start_matches('0');
            let right_trimmed = right_run.trim_start_matches('0');
            let ordering = left_trimmed
                .len()
                .cmp(&right_trimmed.len())
                .then_with(|| left_trimmed.cmp(right_trimmed))
                .then_with(|| left_run.len().cmp(&right_run.len()));
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_rest = next_left;
            right_rest = next_right;
        } else {
            let mut left_chars = left_rest.chars();
            let mut right_chars = right_rest.chars();
            let Some(lc) = left_chars.next() else {
                break;
            };
            let Some(rc) = right_chars.next() else {
                break;
            };
            let ordering = lc.to_lowercase().cmp(rc.to_lowercase());
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_rest = left_chars.as_str();
            right_rest = right_chars.as_str();
        }
    }

    left_rest
        .len()
        .cmp(&right_rest.len())
        .then_with(|| left.cmp(right))
}

fn is_hidden_vault_path(path: &str) -> bool {
    path.split('/').any(|segment| segment.starts_with('.'))
}

fn collect_ancestor_folders(dir_path: &str, out: &mut BTreeSet<String>) {
    let mut prefix = String::new();
    for segment in dir_path
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
    {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(segment);
        out.insert(prefix.clone());
    }
}

fn ensure_folder_node<'a>(root: &'a mut FolderTreeNode, dir_path: &str) -> &'a mut FolderTreeNode {
    let mut current = root;
    for segment in dir_path
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
    {
        current = current.subfolders.entry(segment.to_owned()).or_default();
    }
    current
}

fn flatten_folder_node(
    node: &FolderTreeNode,
    prefix: &str,
    depth: usize,
    expanded_folders: &HashSet<String>,
    rows: &mut Vec<FileTreeRow>,
) {
    let mut subfolders: Vec<(&String, &FolderTreeNode)> = node.subfolders.iter().collect();
    subfolders.sort_by(|(left, _), (right, _)| natural_cmp(left, right));
    for (name, child) in subfolders {
        let folder_path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let collapsed = !expanded_folders.contains(&folder_path);
        rows.push(FileTreeRow::Directory {
            path: folder_path.clone(),
            name: name.clone(),
            depth,
            collapsed,
        });
        if !collapsed {
            flatten_folder_node(child, &folder_path, depth + 1, expanded_folders, rows);
        }
    }
    let mut files: Vec<&FileTreeLeaf> = node.files.iter().collect();
    files.sort_by(|left, right| left.cmp_natural(right));
    for leaf in files {
        rows.push(match leaf {
            FileTreeLeaf::Note { path, note, title } => FileTreeRow::Note {
                path: path.clone(),
                note: note.clone(),
                title: title.clone(),
                depth,
            },
            FileTreeLeaf::External {
                path,
                note,
                title,
                canvas,
            } => FileTreeRow::External {
                path: path.clone(),
                note: note.clone(),
                title: title.clone(),
                canvas: *canvas,
                depth,
            },
        });
    }
}

fn build_file_tree_rows(
    notes: impl IntoIterator<Item = (NotePath, NoteId, String)>,
    externals: impl IntoIterator<Item = (String, NoteId, String, bool)>,
    created_folders: &BTreeSet<String>,
    expanded_folders: &HashSet<String>,
) -> Vec<FileTreeRow> {
    let mut root = FolderTreeNode::default();
    for (path, note, title) in notes {
        if is_hidden_vault_path(path.as_str()) {
            continue;
        }
        let parent = path.parent().unwrap_or_default().to_owned();
        ensure_folder_node(&mut root, &parent)
            .files
            .push(FileTreeLeaf::Note { path, note, title });
    }
    for (path, note, title, canvas) in externals {
        if is_hidden_vault_path(&path) {
            continue;
        }
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|dir| dir.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        ensure_folder_node(&mut root, &parent)
            .files
            .push(FileTreeLeaf::External {
                path,
                note,
                title,
                canvas,
            });
    }
    for folder in created_folders {
        if is_hidden_vault_path(folder) {
            continue;
        }
        let _ = ensure_folder_node(&mut root, folder);
    }
    let mut rows = Vec::new();
    flatten_folder_node(&root, "", 0, expanded_folders, &mut rows);
    rows
}

fn external_kind(path: &std::path::Path) -> Option<ExternalKind> {
    if crate::canvas_view::handles(path) {
        Some(ExternalKind::Canvas)
    } else if crate::bases_view::handles(path) {
        Some(ExternalKind::Bases)
    } else if crate::rich::pdf_view::handles(path) {
        Some(ExternalKind::Pdf)
    } else {
        None
    }
}

fn remap_folder_entry(
    entry: &str,
    from_norm: &str,
    to_norm: &str,
    from_prefix: &str,
    to_prefix: &str,
) -> String {
    if entry == from_norm {
        to_norm.to_owned()
    } else if let Some(rest) = entry.strip_prefix(from_prefix) {
        format!("{to_prefix}{rest}")
    } else {
        entry.to_owned()
    }
}

fn remap_folder_note_id(note: &NoteId, from_prefix: &str, to_prefix: &str) -> Option<NoteId> {
    let rest = note.as_str().strip_prefix(from_prefix)?;
    NoteId::new(format!("{to_prefix}{rest}")).ok()
}

fn remap_note_map<V>(map: &mut HashMap<NoteId, V>, from_prefix: &str, to_prefix: &str) {
    let entries: Vec<(NoteId, V)> = map
        .drain()
        .map(|(note_id, value)| {
            let next_id = remap_folder_note_id(&note_id, from_prefix, to_prefix).unwrap_or(note_id);
            (next_id, value)
        })
        .collect();
    map.extend(entries);
}

/// Resolves an inline folder rename input into a new vault-relative folder path.
fn resolve_inline_folder_target(current_path: &str, input: &str) -> Option<String> {
    let current = current_path.trim().trim_matches('/');
    let trimmed = input.trim().trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let target = if trimmed.contains('/') {
        trimmed.to_owned()
    } else {
        current.rsplit_once('/').map_or_else(
            || trimmed.to_owned(),
            |(parent, _)| format!("{parent}/{trimmed}"),
        )
    };
    if target == current {
        return None;
    }
    Some(target)
}

/// Returns the focus target that keeps an open overlay keyboard-modal.
fn overlay_focus_target(overlay: &Overlay) -> Option<FocusTarget> {
    match overlay {
        Overlay::None => None,
        Overlay::Welcome => Some(FocusTarget::Welcome),
        Overlay::Palette(_) => Some(FocusTarget::Palette),
        Overlay::Graph => Some(FocusTarget::Graph),
        Overlay::Settings => Some(FocusTarget::Settings),
        Overlay::Conflict => Some(FocusTarget::Conflict),
        Overlay::ConfirmUnsaved(_) => Some(FocusTarget::ConfirmUnsaved),
        Overlay::Dialog(_) => Some(FocusTarget::Dialog),
        Overlay::CreateLink(_)
        | Overlay::FileMenu { .. }
        | Overlay::SidebarMenu { .. }
        | Overlay::ConfirmDelete(_)
        | Overlay::ConfirmDeleteFolder(_)
        | Overlay::Recovery
        | Overlay::Help => Some(FocusTarget::Workspace),
        Overlay::Slides => Some(FocusTarget::Slides),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet, HashSet};

    use painit_core::{PluginId, SplitAxis, ViewMode, Workspace};

    use super::{
        CoreCommand, DialogMode, ExternalKind, FileTreeCacheKey, FileTreeRow, FocusTarget,
        IndexCacheKey, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, NoteId, NotePath, Overlay,
        PaletteAction, PaletteCacheKey, PaletteEntry, PaletteMode, SearchCacheKey, SidebarEdge,
        VaultCacheKey, build_file_tree_rows, clamp_context_menu_position, clamp_sidebar_width,
        collect_preview_notes, core_command_for, external_kind, focus_target_for_view, fuzzy_score,
        has_markdown_extension, is_hidden_vault_path, natural_cmp, overlay_focus_target,
        plugin_panel_epoch_matches, prune_plugin_input_maps, rank_command_entries,
        resized_sidebar_width, resolve_file_selection, resolve_inline_folder_target,
    };

    #[test]
    fn fuzzy_matching_prefers_prefix_and_consecutive_runs() {
        assert!(fuzzy_score("sv", "Save Note").is_some());
        let prefix = fuzzy_score("save", "Save Note").unwrap_or(0.0);
        let scattered = fuzzy_score("save", "saxvxe").unwrap_or(0.0);
        assert!(prefix > scattered);
        assert!(fuzzy_score("zzz", "Save Note").is_none());
        assert!(fuzzy_score("", "anything").is_some());
        assert!(fuzzy_score("ü", "Überblick").is_some());
    }

    #[test]
    fn markdown_extension_detection_ignores_case() {
        assert!(has_markdown_extension("Note.md"));
        assert!(has_markdown_extension("Note.MD"));
        assert!(has_markdown_extension("folder/Note.Md"));
        assert!(!has_markdown_extension("Note.markdown"));
        assert!(!has_markdown_extension(".md"));
        assert!(!has_markdown_extension("Note"));
    }

    #[test]
    fn command_ranking_scores_detail_matches_and_sorts_deterministically() {
        let entries = vec![
            PaletteEntry {
                title: "View: Toggle preview".to_owned(),
                detail: "Ctrl+E".to_owned(),
                action: PaletteAction::Core(CoreCommand::TogglePreview),
                ranges: Vec::new(),
            },
            PaletteEntry {
                title: "Note: Save".to_owned(),
                detail: "Ctrl+S".to_owned(),
                action: PaletteAction::Core(CoreCommand::SaveNote),
                ranges: Vec::new(),
            },
            PaletteEntry {
                title: "Pane: Split down".to_owned(),
                detail: "Ctrl+Shift+\\".to_owned(),
                action: PaletteAction::Core(CoreCommand::SplitDown),
                ranges: Vec::new(),
            },
        ];
        let ranked = rank_command_entries("ctrl+s", entries);
        assert_eq!(ranked.len(), 2);
        assert_eq!(
            ranked.first().map(|entry| entry.title.as_str()),
            Some("Note: Save")
        );
        assert_eq!(
            ranked.get(1).map(|entry| entry.title.as_str()),
            Some("Pane: Split down")
        );
    }

    #[test]
    fn cache_keys_invalidate_across_vault_index_plugin_and_filter_changes() {
        let base = VaultCacheKey {
            vault_epoch: 1,
            index_generation: 3,
            plugin_generation: 2,
        };
        let next_vault = VaultCacheKey {
            vault_epoch: 2,
            ..base
        };
        let next_index = VaultCacheKey {
            index_generation: 4,
            ..base
        };
        let next_plugin = VaultCacheKey {
            plugin_generation: 3,
            ..base
        };
        assert_ne!(
            IndexCacheKey::from_vault_key(base),
            IndexCacheKey::from_vault_key(next_vault)
        );
        assert_ne!(
            IndexCacheKey::from_vault_key(base),
            IndexCacheKey::from_vault_key(next_index)
        );
        assert_eq!(
            IndexCacheKey::from_vault_key(base),
            IndexCacheKey::from_vault_key(next_plugin)
        );
        assert_ne!(
            PaletteCacheKey {
                vault: base,
                mode: PaletteMode::Commands,
                query: "save".to_owned(),
            },
            PaletteCacheKey {
                vault: next_plugin,
                mode: PaletteMode::Commands,
                query: "save".to_owned(),
            }
        );
        assert_ne!(
            SearchCacheKey {
                index: IndexCacheKey::from_vault_key(base),
                query: "alpha".to_owned(),
                tag_filter: None,
            },
            SearchCacheKey {
                index: IndexCacheKey::from_vault_key(base),
                query: "alpha".to_owned(),
                tag_filter: Some("tag".to_owned()),
            }
        );
    }

    #[test]
    fn plugin_epoch_and_input_pruning_reject_stale_renders_and_removed_inputs() {
        assert!(plugin_panel_epoch_matches(3, Some(5), 3, 5));
        assert!(!plugin_panel_epoch_matches(4, Some(5), 3, 5));
        assert!(!plugin_panel_epoch_matches(3, Some(6), 3, 5));
        assert!(!plugin_panel_epoch_matches(3, None, 3, 5));

        let alpha = PluginId::new("alpha").unwrap();
        let beta = PluginId::new("beta").unwrap();
        let mut inputs = BTreeMap::from([
            ("alpha:keep".to_owned(), 1_u8),
            ("alpha:stale".to_owned(), 2_u8),
            ("beta:keep".to_owned(), 3_u8),
        ]);
        let mut subs = BTreeMap::from([
            ("alpha:keep".to_owned(), 1_u8),
            ("alpha:stale".to_owned(), 2_u8),
            ("beta:keep".to_owned(), 3_u8),
        ]);
        let active = BTreeSet::from(["alpha:keep".to_owned()]);
        prune_plugin_input_maps(&mut inputs, &mut subs, &alpha, &active);

        assert!(inputs.contains_key("alpha:keep"));
        assert!(!inputs.contains_key("alpha:stale"));
        assert!(inputs.contains_key("beta:keep"));
        assert_eq!(subs.len(), 2);

        prune_plugin_input_maps(&mut inputs, &mut subs, &beta, &BTreeSet::new());
        assert!(!inputs.contains_key("beta:keep"));
        assert_eq!(inputs.len(), 1);
    }

    #[test]
    fn collect_preview_notes_skips_focused_source_pane_and_includes_preview_and_unfocused_panes() {
        let mut workspace = Workspace::new();
        let alpha = NoteId::new("alpha.md").unwrap();
        let beta = NoteId::new("beta.md").unwrap();
        let _tab_a = workspace.open_note(alpha.clone(), "Alpha");
        let _pane_b = workspace
            .split(
                SplitAxis::Horizontal,
                Some((beta.clone(), "Beta".to_owned())),
            )
            .unwrap();

        // Focused pane is pane_b in Source mode; unfocused pane holds alpha.
        let mut notes = Vec::new();
        collect_preview_notes(&workspace, &mut notes);
        assert_eq!(notes, vec![alpha.clone()]);

        // Switching focused pane_b to Preview mode includes beta as well.
        let focused_tab = workspace.focused_tab().unwrap().id();
        workspace
            .tab_mut(focused_tab)
            .unwrap()
            .set_view(ViewMode::Preview);
        notes.clear();
        collect_preview_notes(&workspace, &mut notes);
        assert!(notes.contains(&alpha));
        assert!(notes.contains(&beta));
    }

    #[test]
    fn registered_command_ids_map_to_workspace_commands() {
        assert!(core_command_for("editor:save-file").is_some());
        assert!(core_command_for("backlink:open").is_some());
        assert!(core_command_for("outline:open").is_some());
        assert!(core_command_for("tag-pane:open").is_some());
        assert!(core_command_for("bookmarks:open").is_some());
        assert_eq!(core_command_for("graph:open"), Some(CoreCommand::OpenGraph));
        assert!(core_command_for("unimplemented:command").is_none());
    }

    #[test]
    fn external_kind_detects_canvas_bases_and_pdf() {
        assert_eq!(
            external_kind(std::path::Path::new("boards/idea.canvas")),
            Some(ExternalKind::Canvas)
        );
        assert_eq!(
            external_kind(std::path::Path::new("tasks/Tasks.base")),
            Some(ExternalKind::Bases)
        );
        assert_eq!(
            external_kind(std::path::Path::new("papers/doc.pdf")),
            Some(ExternalKind::Pdf)
        );
        assert_eq!(external_kind(std::path::Path::new("notes/alpha.md")), None);
    }

    #[test]
    fn file_selection_prefers_existing_notes_then_active_then_first() {
        let notes = vec![
            NoteId::new("alpha.md").unwrap(),
            NoteId::new("beta.md").unwrap(),
        ];
        let selected = NoteId::new("beta.md").unwrap();
        let active = NoteId::new("alpha.md").unwrap();
        assert_eq!(
            resolve_file_selection(Some(&selected), Some(&active), &notes),
            Some(selected)
        );

        let removed = NoteId::new("removed.md").unwrap();
        assert_eq!(
            resolve_file_selection(Some(&removed), Some(&active), &notes),
            Some(active)
        );
        assert_eq!(
            resolve_file_selection(Some(&removed), None, &notes),
            notes.first().cloned()
        );
        assert_eq!(resolve_file_selection(None, None, &[]), None);
    }

    #[test]
    fn focus_target_avoids_unrendered_editors() {
        assert_eq!(
            focus_target_for_view(Some(ViewMode::Source)),
            FocusTarget::Editor
        );
        assert_eq!(
            focus_target_for_view(Some(ViewMode::Preview)),
            FocusTarget::Workspace
        );
        assert_eq!(focus_target_for_view(None), FocusTarget::Workspace);
    }

    #[test]
    fn overlays_restore_focus_to_a_rendered_surface() {
        assert_eq!(overlay_focus_target(&Overlay::None), None);
        assert_eq!(
            overlay_focus_target(&Overlay::Palette(PaletteMode::Commands)),
            Some(FocusTarget::Palette)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::Dialog(DialogMode::NewNote)),
            Some(FocusTarget::Dialog)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::CreateLink("note".to_owned())),
            Some(FocusTarget::Workspace)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::Settings),
            Some(FocusTarget::Settings)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::Graph),
            Some(FocusTarget::Graph)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::SidebarMenu {
                folder: None,
                position: gpui::Point::default(),
            }),
            Some(FocusTarget::Workspace)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::SidebarMenu {
                folder: Some("projects".to_owned()),
                position: gpui::Point::default(),
            }),
            Some(FocusTarget::Workspace)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::ConfirmDeleteFolder("projects".to_owned())),
            Some(FocusTarget::Workspace)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::Dialog(DialogMode::NewNoteIn("notes".to_owned()))),
            Some(FocusTarget::Dialog)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::Dialog(DialogMode::NewFolderIn(
                "notes".to_owned()
            ))),
            Some(FocusTarget::Dialog)
        );
        assert_eq!(
            overlay_focus_target(&Overlay::Dialog(DialogMode::Move(NoteId::from_path(
                &NotePath::parse("projects/a.md").unwrap()
            )))),
            Some(FocusTarget::Dialog)
        );
    }

    #[test]
    fn hierarchical_file_tree_builds_nested_folders_sorted_folders_first_and_respects_collapse() {
        let make_note = |raw: &str, title: &str| {
            let path = NotePath::parse(raw).unwrap();
            let note = NoteId::from_path(&path);
            (path, note, title.to_owned())
        };
        let notes = vec![
            make_note("zeta.md", "Zeta"),
            make_note("projects/alpha/roadmap.md", "Roadmap"),
            make_note("projects/Beta/spec.md", "Spec"),
            make_note("projects/overview.md", "Overview"),
            make_note("Archive/old.md", "Old"),
        ];
        let created = BTreeSet::from(["projects/Empty".to_owned()]);
        let summarize = |rows: &[FileTreeRow]| -> Vec<(String, usize, Option<bool>)> {
            rows.iter()
                .map(|row| match row {
                    FileTreeRow::Directory {
                        name,
                        depth,
                        collapsed,
                        ..
                    } => (format!("dir:{name}"), *depth, Some(*collapsed)),
                    FileTreeRow::Note { title, depth, .. }
                    | FileTreeRow::External { title, depth, .. } => {
                        (format!("file:{title}"), *depth, None)
                    }
                })
                .collect()
        };

        // Empty expanded_folders defaults all folders to collapsed; only top-level items show.
        let mut expanded = HashSet::new();
        let default_collapsed =
            build_file_tree_rows(notes.clone(), Vec::new(), &created, &expanded);
        assert_eq!(
            summarize(&default_collapsed),
            vec![
                ("dir:Archive".to_owned(), 0, Some(true)),
                ("dir:projects".to_owned(), 0, Some(true)),
                ("file:Zeta".to_owned(), 0, None),
            ]
        );

        // Expanding `projects` reveals direct children while nested subfolders stay collapsed.
        expanded.insert("projects".to_owned());
        let projects_expanded =
            build_file_tree_rows(notes.clone(), Vec::new(), &created, &expanded);
        assert_eq!(
            summarize(&projects_expanded),
            vec![
                ("dir:Archive".to_owned(), 0, Some(true)),
                ("dir:projects".to_owned(), 0, Some(false)),
                ("dir:alpha".to_owned(), 1, Some(true)),
                ("dir:Beta".to_owned(), 1, Some(true)),
                ("dir:Empty".to_owned(), 1, Some(true)),
                ("file:Overview".to_owned(), 1, None),
                ("file:Zeta".to_owned(), 0, None),
            ]
        );

        // Expanding nested folders reveals all descendants.
        expanded.extend([
            "Archive".to_owned(),
            "projects/alpha".to_owned(),
            "projects/Beta".to_owned(),
            "projects/Empty".to_owned(),
        ]);
        let all_expanded = build_file_tree_rows(notes.clone(), Vec::new(), &created, &expanded);
        assert_eq!(
            summarize(&all_expanded),
            vec![
                ("dir:Archive".to_owned(), 0, Some(false)),
                ("file:Old".to_owned(), 1, None),
                ("dir:projects".to_owned(), 0, Some(false)),
                ("dir:alpha".to_owned(), 1, Some(false)),
                ("file:Roadmap".to_owned(), 2, None),
                ("dir:Beta".to_owned(), 1, Some(false)),
                ("file:Spec".to_owned(), 2, None),
                ("dir:Empty".to_owned(), 1, Some(false)),
                ("file:Overview".to_owned(), 1, None),
                ("file:Zeta".to_owned(), 0, None),
            ]
        );

        // Removing `projects` hides its descendants again.
        expanded.remove("projects");
        let projects_collapsed = build_file_tree_rows(notes, Vec::new(), &created, &expanded);
        assert_eq!(
            summarize(&projects_collapsed),
            vec![
                ("dir:Archive".to_owned(), 0, Some(false)),
                ("file:Old".to_owned(), 1, None),
                ("dir:projects".to_owned(), 0, Some(true)),
                ("file:Zeta".to_owned(), 0, None),
            ]
        );

        let key_a = FileTreeCacheKey {
            index: IndexCacheKey {
                vault_epoch: 1,
                index_generation: 1,
            },
            collapsed_version: 0,
        };
        let key_b = FileTreeCacheKey {
            collapsed_version: 1,
            ..key_a
        };
        assert_ne!(key_a, key_b);
    }

    #[test]
    fn natural_cmp_orders_numbered_folders_and_leading_zeros_naturally() {
        let mut names = vec![
            "10 - Archiv",
            "Excalidraw",
            "2 - Notes",
            "9 - System",
            "1 - Inbox",
        ];
        names.sort_by(|left, right| natural_cmp(left, right));
        assert_eq!(
            names,
            vec![
                "1 - Inbox",
                "2 - Notes",
                "9 - System",
                "10 - Archiv",
                "Excalidraw",
            ]
        );

        assert_eq!(
            natural_cmp("note2.md", "note10.md"),
            std::cmp::Ordering::Less
        );
        assert_eq!(natural_cmp("note02", "note10"), std::cmp::Ordering::Less);
        assert_eq!(natural_cmp("note2", "note02"), std::cmp::Ordering::Less);
        assert_eq!(
            natural_cmp(
                "item 999999999999999999999999",
                "item 1000000000000000000000000"
            ),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn build_file_tree_rows_sorts_naturally_and_hides_dot_paths() {
        let make_note = |raw: &str, title: &str| {
            let path = NotePath::parse(raw).unwrap();
            let note = NoteId::from_path(&path);
            (path, note, title.to_owned())
        };
        let notes = vec![
            make_note("10 - Archiv/note10.md", "Note 10"),
            make_note("10 - Archiv/note2.md", "Note 2"),
            make_note("2 - Notes/beta.md", "Beta"),
            make_note("9 - System/sys.md", "System"),
            make_note("1 - Inbox/alpha.md", "Alpha"),
            make_note("Excalidraw/sketch.md", "Sketch"),
            make_note(".agents/secret.md", "Secret"),
            make_note(".trash/deleted.md", "Deleted"),
            make_note("1 - Inbox/.hidden.md", "Hidden"),
        ];
        let created = BTreeSet::from([".obsidian".to_owned(), "20 - Empty".to_owned()]);
        let expanded = HashSet::from(
            [
                "1 - Inbox",
                "2 - Notes",
                "9 - System",
                "10 - Archiv",
                "Excalidraw",
            ]
            .map(str::to_owned),
        );

        assert!(is_hidden_vault_path(".agents/secret.md"));
        assert!(is_hidden_vault_path("folder/.hidden.md"));
        assert!(!is_hidden_vault_path("1 - Inbox/alpha.md"));

        let default_rows =
            build_file_tree_rows(notes.clone(), Vec::new(), &created, &HashSet::new());
        let default_summary: Vec<String> = default_rows
            .iter()
            .map(|row| match row {
                FileTreeRow::Directory { name, .. } => format!("dir:{name}"),
                FileTreeRow::Note { title, .. } | FileTreeRow::External { title, .. } => {
                    format!("file:{title}")
                }
            })
            .collect();
        assert_eq!(
            default_summary,
            vec![
                "dir:1 - Inbox",
                "dir:2 - Notes",
                "dir:9 - System",
                "dir:10 - Archiv",
                "dir:20 - Empty",
                "dir:Excalidraw",
            ]
        );

        let rows = build_file_tree_rows(notes, Vec::new(), &created, &expanded);
        let summary: Vec<String> = rows
            .iter()
            .map(|row| match row {
                FileTreeRow::Directory { name, .. } => format!("dir:{name}"),
                FileTreeRow::Note { title, .. } | FileTreeRow::External { title, .. } => {
                    format!("file:{title}")
                }
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                "dir:1 - Inbox",
                "file:Alpha",
                "dir:2 - Notes",
                "file:Beta",
                "dir:9 - System",
                "file:System",
                "dir:10 - Archiv",
                "file:Note 2",
                "file:Note 10",
                "dir:20 - Empty",
                "dir:Excalidraw",
                "file:Sketch",
            ]
        );
    }

    #[test]
    fn the_outline_follows_the_caret() {
        let entry = |line| super::OutlineEntry {
            level: 1,
            text: String::new(),
            line,
        };
        let outline = [entry(3), entry(8)];
        assert_eq!(super::heading_at_line(&outline, 2), None);
        assert_eq!(super::heading_at_line(&outline, 3), Some(3));
        assert_eq!(super::heading_at_line(&outline, 7), Some(3));
        assert_eq!(super::heading_at_line(&outline, 90), Some(8));
    }

    #[test]
    fn only_iso_dates_look_like_dates() {
        assert!(super::looks_like_date("2026-11-30"));
        assert!(super::looks_like_date("2026-11-30T10:00"));
        assert!(!super::looks_like_date("2026/11/30"));
        assert!(!super::looks_like_date("30-11-2026"));
        assert!(!super::looks_like_date(""));
    }

    #[test]
    fn sidebar_width_clamping_and_resize_direction() {
        assert!((clamp_sidebar_width(120.0) - MIN_SIDEBAR_WIDTH).abs() < f32::EPSILON);
        assert!((clamp_sidebar_width(300.0) - 300.0).abs() < f32::EPSILON);
        assert!((clamp_sidebar_width(800.0) - MAX_SIDEBAR_WIDTH).abs() < f32::EPSILON);

        // Left sidebar grows when dragged right and shrinks when dragged left.
        assert!(
            (resized_sidebar_width(SidebarEdge::Left, 300.0, 50.0) - 350.0).abs() < f32::EPSILON
        );
        assert!(
            (resized_sidebar_width(SidebarEdge::Left, 300.0, -50.0) - 250.0).abs() < f32::EPSILON
        );
        assert!(
            (resized_sidebar_width(SidebarEdge::Left, 300.0, -500.0) - MIN_SIDEBAR_WIDTH).abs()
                < f32::EPSILON
        );
        assert!(
            (resized_sidebar_width(SidebarEdge::Left, 300.0, 500.0) - MAX_SIDEBAR_WIDTH).abs()
                < f32::EPSILON
        );

        // Right sidebar grows when dragged left (negative delta_x) and shrinks when dragged right.
        assert!(
            (resized_sidebar_width(SidebarEdge::Right, 300.0, -50.0) - 350.0).abs() < f32::EPSILON
        );
        assert!(
            (resized_sidebar_width(SidebarEdge::Right, 300.0, 50.0) - 250.0).abs() < f32::EPSILON
        );
        assert!(
            (resized_sidebar_width(SidebarEdge::Right, 300.0, 500.0) - MIN_SIDEBAR_WIDTH).abs()
                < f32::EPSILON
        );
        assert!(
            (resized_sidebar_width(SidebarEdge::Right, 300.0, -500.0) - MAX_SIDEBAR_WIDTH).abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn context_menu_position_preserves_normal_and_clamps_bottom_right() {
        let viewport = gpui::size(gpui::px(1280.0), gpui::px(800.0));
        let normal = gpui::point(gpui::px(140.0), gpui::px(220.0));
        let (x, y) = clamp_context_menu_position(normal, viewport, 210.0, 200.0);
        assert!((x - 140.0).abs() < f32::EPSILON);
        assert!((y - 220.0).abs() < f32::EPSILON);

        let bottom_right = gpui::point(gpui::px(1250.0), gpui::px(770.0));
        let (clamped_x, clamped_y) =
            clamp_context_menu_position(bottom_right, viewport, 210.0, 200.0);
        assert!((clamped_x - 1062.0).abs() < f32::EPSILON);
        assert!((clamped_y - 592.0).abs() < f32::EPSILON);

        let top_left = gpui::point(gpui::px(0.0), gpui::px(2.0));
        let (min_x, min_y) = clamp_context_menu_position(top_left, viewport, 210.0, 200.0);
        assert!((min_x - 8.0).abs() < f32::EPSILON);
        assert!((min_y - 8.0).abs() < f32::EPSILON);

        let tiny_viewport = gpui::size(gpui::px(100.0), gpui::px(100.0));
        let (tiny_x, tiny_y) =
            clamp_context_menu_position(bottom_right, tiny_viewport, 210.0, 200.0);
        assert!((tiny_x - 8.0).abs() < f32::EPSILON);
        assert!((tiny_y - 8.0).abs() < f32::EPSILON);
    }

    #[test]
    fn inline_folder_rename_target_resolution() {
        assert_eq!(
            resolve_inline_folder_target("projects/alpha", "beta"),
            Some("projects/beta".to_owned())
        );
        assert_eq!(
            resolve_inline_folder_target("alpha", "beta"),
            Some("beta".to_owned())
        );
        assert_eq!(
            resolve_inline_folder_target("projects/alpha", " /archive/beta/ "),
            Some("archive/beta".to_owned())
        );
        assert_eq!(
            resolve_inline_folder_target("projects/alpha", "alpha"),
            None
        );
        assert_eq!(
            resolve_inline_folder_target("projects/alpha", "projects/alpha"),
            None
        );
        assert_eq!(resolve_inline_folder_target("projects/alpha", "   "), None);
        assert_eq!(resolve_inline_folder_target("projects/alpha", " / "), None);
    }
}
