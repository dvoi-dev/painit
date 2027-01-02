//! GPUI workspace shell: vault flow, sidebars, tabs, split panes, editor,
//! Command Palette, plugin manager, and conflict resolution.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::channel::mpsc;
use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable,
    HighlightStyle, IntoElement, ParentElement, Role, SharedString, Styled, StyledText,
    Subscription, Task, Window, actions, div, prelude::*, px, uniform_list,
};
use painit_core::composer::Placement;
use painit_core::git::{
    DiffLineKind, FileDiff, GitChangeKind, GitCommit, GitStatus, GitStatusEntry,
};
use painit_core::graph::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE, is_graph_view_note};
use painit_core::settings::Period;
use painit_core::suggest::{
    self, Accept as SuggestAcceptKind, LinkFormat, Options as SuggestOptions, Suggestion,
    Vault as SuggestVault,
};
use painit_core::update_notes::{UPDATE_NOTES_NOTE_ID, is_update_notes_note};
use painit_core::{
    Backlink, CaseSensitivity, CommandId, DeclarativeUiNode, FloatingWindowState, FullTextQuery,
    NoteId, NotePath, Pane, PaneId, PaneNode, PluginId, ResyncRequirement, SearchField,
    SearchResult, SplitAxis, SwitcherKind, Tab, TabDirection, TabId, UiEvent, UiPanel, VaultChange,
    VaultChangeBatch, VaultIndex, VaultWindowState, ViewMode, WindowGeometry, Workspace,
    switcher_create_target,
};
use serde_json::{Value, json};

use crate::backend::{AppUpdateInfo, BackendError, PluginTier, PluginToggle, UiBackend};
use crate::declarative::{DeclarativeCallbacks, render_node};
use crate::icons::{IconName, icon};
use crate::panes::{
    BookmarkRow, CanvasBacklink, MentionMatch, MentionSection, OutlineEntry, PropertyRow, TagNode,
    TagSortOrder, VaultPropertyEntry, bookmark_rows, filter_tag_tree, flatten_tag_tree,
    line_context, link_for_mention, outline, property_rows_with_types, sort_tag_tree, tag_tree,
    unlinked_incoming_with_context,
};
use crate::preview::{
    CanvasEmbed, EmbedCache, EmbedResolver, FootnoteSummary, LinkHandler, LinkHoverHandler,
    ParsedMarkdown, ReadingOptions, parse_markdown, parse_note_with_callouts,
    render_hover_preview_editing, render_hover_preview_with, render_parsed_markdown_hover,
    render_parsed_markdown_with_hover,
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
mod audio_actions;
mod autosave;
mod backlinks_model;
mod backup_actions;
mod click_actions;
mod composer_actions;
mod core_command;
mod dialog_actions;
mod document_backlinks;
mod editor_commands;
mod editor_menu;
mod external_folders;
mod file_tree;
mod git_actions;
mod graph_actions;
mod helpers;
mod hotkeys;
mod html_export;
mod keybinding_actions;
mod note_actions;
mod overlay_dialogs;
mod overlay_menus;
mod overlay_palette;
mod overlays;
mod page_preview;
mod palette_actions;
mod pane_cache;
mod pane_options;
mod pdf_export;
mod plugin_actions;
mod popout_actions;
mod preview_embeds;
mod refactor_actions;
mod search_actions;
mod security;
mod settings;
mod settings_actions;
mod settings_appearance;
mod settings_callouts;
mod settings_hotkeys;
mod settings_keychain;
mod settings_options;
mod settings_pages;
mod settings_plugins;
mod settings_widgets;
mod shell;
mod shell_panes;
mod sidebar_backlinks;
mod sidebar_bookmarks;
mod sidebar_cache;
mod sidebar_calendar;
mod sidebar_chrome;
mod sidebar_file_tree;
mod sidebar_note_panes;
mod sidebar_outline;
mod sidebar_properties;
mod sidebar_search;
mod sidebar_tags;
mod slash_actions;
mod spellcheck;
mod tab_actions;
mod tab_switcher;
mod update_actions;
mod vault_actions;
mod view_state;
mod web_clip;
mod welcome;
mod widgets;
mod window_actions;
mod window_commands;
mod window_tabs;

pub(crate) use hotkeys::core_command_action_for;

#[cfg(test)]
mod a11y_tests;
#[cfg(test)]
mod backup_tests;
#[cfg(test)]
mod command_catalog_tests;
#[cfg(test)]
mod data_safety_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod editor_key_tests;
#[cfg(test)]
mod git_tests;
#[cfg(test)]
mod render_tests;
#[cfg(test)]
mod save_tests;
#[cfg(test)]
mod security_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod workflow_tests;

use core_command::{CoreCommand, core_command_for};
use file_tree::{
    FileSortOrder, build_file_tree_rows_sorted, collect_ancestor_folders, is_hidden_vault_path,
};
#[cfg(test)]
use helpers::collect_preview_notes;
use helpers::{
    BookmarkTarget, ExternalKind, TabDirty, add_days, add_minutes, collect_preview_notes_for,
    collect_text_inputs, ellipsis_label, external_kind, focus_target_for_view, git_time,
    has_markdown_extension, heading_at_line, highlighted_text, join_folder_child, link_written,
    local_now, now_millis, obsidian_open_url, overlay_focus_target, plugin_input_value_changed,
    plugin_panel_epoch_matches, property_icon, prune_plugin_input_maps, rank_command_entries,
    recovery_time, remap_folder_entry, remap_folder_note_id, remap_note_map,
    resolve_bookmark_target, resolve_file_selection, resolve_inline_folder_target,
    restore_workspace_node, search_field_label, stamp_from, status_statistics_labels,
    step_list_selection, strip_markdown_extension, subpath_line, system_path, with_toggled_task,
    workspace_node_value,
};
use page_preview::{PagePreview, PagePreviewTarget};
use pane_cache::{
    BacklinkCacheKey, BacklinkGroupsKey, BacklinkTimes, CachedCommandAvailability,
    CachedMarkdownTransform, CachedPreview, CalendarCacheKey, DocBacklinkCache,
    DocBacklinkCacheKey, FileTreeCacheKey, FileTreeRow, FootnoteCacheKey, IndexCacheKey,
    MarkdownTransformCache, MarkdownTransformKey, MarkdownTransformLookup, MentionCache,
    MentionCacheKey, PaletteCache, PaletteCacheKey, PaneDocument, PanelState,
    PluginCommandAvailability, PluginCommandAvailabilityKey, SearchCacheKey, SidebarCache,
    SidebarJobSnapshot, StatusStatistics,
};
use pane_options::{BacklinkPaneState, DocBacklinkState};
use preview_embeds::PreviewEmbedResolver;
use settings_options::{
    AppChoice, AppToggle, CanvasChoice, CanvasToggle, SettingText, SettingsTab, SwitcherToggle,
};
use view_state::{
    CalloutField, ComposerPick, ComposerPickKind, ComposerPrompt, DialogMode, FocusTarget,
    InlineRename, InlineRenameLocation, MenuSubmenu, OpenTarget, Overlay, PaletteAction,
    PaletteEntry, PaletteMode, PaneFocusState, PropertyEdit, PropertyEditTarget, RefactorInputKind,
    RefactorPrompt, ReplaceAllRequest, UnsavedAction,
};

#[cfg(test)]
use file_tree::build_file_tree_rows;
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
        PaletteCreate,
        TabSwitcherUp,
        TabSwitcherDown,
        TabSwitcherConfirm,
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
        FocusNext,
        FocusPrevious,
        FocusNextRegion,
        FocusPreviousRegion,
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
#[derive(Default)]
pub struct AppOptions {
    /// Vault opened automatically after the window appears.
    pub initial_vault: Option<PathBuf>,
    /// Notified after a vault finishes opening or switching.
    pub vault_listener: Option<crate::startup::VaultListener>,
    /// Structured queries from the local CLI or MCP server.
    pub agent_queue: Option<crate::agent::AgentQueue>,
    /// Wakes the UI thread when a request is queued from another thread.
    pub wakeup: Option<crate::wakeup::WakeupReceiver>,
}

impl std::fmt::Debug for AppOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppOptions")
            .field("initial_vault", &self.initial_vault)
            .field("vault_listener", &self.vault_listener.is_some())
            .field("agent_queue", &self.agent_queue.is_some())
            .field("wakeup", &self.wakeup.is_some())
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
    Calendar,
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
    LocalGraph,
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
            Self::LocalGraph => "Local graph",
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

/// The small corner prompt that asks whether to install an available update.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UpdatePrompt {
    /// No prompt is shown.
    Hidden,
    /// A newer release is available and the user has not answered yet.
    Available(AppUpdateInfo),
    /// The user chose to install; the download is running.
    Installing {
        /// Version being installed.
        version: String,
    },
    /// The update is installed and waiting for a restart.
    Installed {
        /// Version now on disk.
        version: String,
    },
    /// The install failed; the prompt shows the error until dismissed.
    Failed {
        /// Human-readable failure message.
        message: String,
    },
}

/// The read-only release notes tab shown after an installed update.
#[derive(Debug, Clone)]
struct UpdateNotesView {
    /// Version whose release notes are shown.
    version: String,
    /// Parsed Markdown of the release notes.
    parsed: ParsedMarkdown,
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

/// Direction for periodic-note stepping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PeriodStep {
    Next,
    Previous,
}

/// A note being dragged from the file explorer.
#[derive(Debug, Clone)]
struct FileDrag {
    note: NoteId,
    label: SharedString,
}

/// A tab being dragged to another pane or a pane edge.
#[derive(Debug, Clone)]
struct TabDrag {
    tab: TabId,
    label: SharedString,
}

/// The floating label shown while a tab is dragged.
#[derive(Debug)]
struct TabDragGhost {
    label: SharedString,
    theme: Theme,
}

impl gpui::Render for TabDragGhost {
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
    tag_search_input: Entity<TextArea>,
    property_input: Entity<TextArea>,
    vault_replace_input: Entity<TextArea>,
    palette_input: Entity<TextArea>,
    dialog_input: Entity<TextArea>,
    dialog_second_input: Entity<TextArea>,
    git_message_input: Entity<TextArea>,
    inline_rename_input: Entity<TextArea>,
    find_input: Entity<TextArea>,
    replace_input: Entity<TextArea>,
    plugin_inputs: BTreeMap<String, Entity<TextArea>>,
    plugin_input_values: BTreeMap<String, String>,
    plugin_subscriptions: BTreeMap<String, Subscription>,
    subscriptions: Vec<Subscription>,
    overlay: Overlay,
    /// Whether the vault regex replace dialog matches case-sensitively.
    refactor_case_sensitive: bool,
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
    /// The text in the Tags pane's search filter field.
    tag_search: String,
    /// How the Tags pane orders its rows.
    tag_sort: TagSortOrder,
    /// Whether the Tags pane shows nested tags as a tree or a flat list.
    tag_show_nested: bool,
    /// Scroll position of the outline pane list.
    outline_scroll: gpui::ScrollHandle,
    sidebar_tab: SidebarTab,
    /// First day of the month the Calendar pane shows.
    calendar_month: jiff::civil::Date,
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
    /// Selected row of the tab switcher overlay.
    tab_switcher_selection: usize,
    /// Scroll position of the tab switcher list.
    tab_switcher_scroll: gpui::ScrollHandle,
    /// Command ids the palette ran this session, most recent first.
    recent_commands: Vec<String>,
    /// The index state the embeds in Live Preview were read for.
    live_embeds_key: Option<IndexCacheKey>,
    /// What embeds read, loaded off the UI thread.
    embed_cache: Rc<EmbedCache>,
    backlink_times: RefCell<BacklinkTimes>,
    /// Built pane backlinks rows reused between frames until an input changes.
    backlink_groups_cache: RefCell<Option<(BacklinkGroupsKey, backlinks_model::BacklinkGroups)>>,
    /// Built in-document backlinks rows by note.
    doc_backlink_groups_cache:
        RefCell<HashMap<NoteId, (BacklinkGroupsKey, backlinks_model::BacklinkGroups)>>,
    suggest_popover: SuggestPopover,
    slash_popover: SlashPopover,
    /// The open page preview popover, if any.
    page_preview: Option<PagePreview>,
    /// A hovered target waiting for the preview delay.
    page_preview_pending: Option<PagePreviewTarget>,
    /// Pointer position where the pending preview was requested.
    page_preview_position: gpui::Point<gpui::Pixels>,
    /// Timer that opens the pending page preview.
    page_preview_show_task: Option<Task<()>>,
    /// Timer that closes the page preview after the pointer leaves.
    page_preview_hide_task: Option<Task<()>>,
    /// Whether the pointer is over the open page preview card.
    page_preview_hovered: bool,
    /// Editor used for editing inside the page preview popover.
    page_preview_editor: Entity<TextArea>,
    /// Generation of the content loaded into the page preview editor.
    page_preview_editor_generation: u64,
    /// Last pointer position seen by the workspace root.
    pointer_position: gpui::Point<gpui::Pixels>,
    focus_mode: bool,
    typewriter: bool,
    status_stats: Option<StatusStatistics>,
    find_visible: bool,
    /// Whether the find bar reads its query as a regular expression.
    find_regex: bool,
    /// Whether the find bar requires an exact case match.
    find_case_sensitive: bool,
    loading: bool,
    /// Counts vault opens, so that an answer to an older one is dropped.
    vault_open_generation: u64,
    status: String,
    conflict: Option<ConflictNotice>,
    pending_conflicts: VecDeque<ConflictNotice>,
    settings_focus: FocusHandle,
    tab_switcher_focus: FocusHandle,
    settings_window: Option<gpui::WindowHandle<crate::settings_window::SettingsWindowView>>,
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
    plugin_watcher_generation: u64,
    plugin_epoch: u64,
    plugin_catalog_epoch: u64,
    plugin_panel_epochs: BTreeMap<PluginId, u64>,
    plugin_event_epochs: BTreeMap<PluginId, u64>,
    /// One FIFO worker sender per plugin that has received UI events.
    plugin_event_senders:
        BTreeMap<PluginId, mpsc::UnboundedSender<plugin_actions::QueuedPluginEvent>>,
    loaded_note: Option<NoteId>,
    loaded_tab: Option<TabId>,
    /// The last Markdown note the editor showed, for inserting a PDF quote
    /// while an external file tab is active.
    last_markdown_note: Option<NoteId>,
    editor_generation: u64,
    /// Undo history of notes not in the editor, with the draft revision each
    /// one was recorded on.
    note_histories: HashMap<NoteId, (u64, TextAreaHistory)>,
    preview_cache: HashMap<NoteId, CachedPreview>,
    /// Plugin-transformed Markdown computed off the UI thread.
    markdown_transforms: MarkdownTransformCache,
    /// A task box click waiting for the transform its preview line came from.
    pending_task_toggle: Option<PendingTaskToggle>,
    palette_cache: PaletteCache,
    sidebar_cache: SidebarCache,
    search_debounce_task: Option<Task<()>>,
    autosave_task: Option<Task<()>>,
    /// Set while a vault-wide replacement runs in the background.
    replace_progress: Option<Task<()>>,
    cache_flush_task: Option<Task<()>>,
    last_flushed_cache_key: Option<IndexCacheKey>,
    resync_state: ResyncState,
    /// Resolved main window handle for zoom changes after the first frame.
    main_window: Option<gpui::AnyWindowHandle>,
    /// Vault window zoom level; `0.0` is 100%.
    zoom_level: f32,
    /// Debounced writer for the per-vault window state file.
    window_state_save_task: Option<Task<()>>,
    /// Whether the vault's workspace layout has been restored, so saving the
    /// layout cannot overwrite an Obsidian workspace before it is read.
    workspace_layout_ready: bool,
    /// The last workspace layout written to the vault, so an unchanged layout
    /// does not rewrite an Obsidian `workspace.json`.
    last_saved_workspace_layout: Option<serde_json::Value>,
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
    local_graph_view: Option<Entity<crate::graph_view::GraphView>>,
    local_graph_subscription: Option<Subscription>,
    local_graph_source_key: Option<IndexCacheKey>,
    slides_view: Option<Entity<crate::slides_view::SlidesView>>,
    slides_subscription: Option<Subscription>,
    canvas_views: HashMap<NoteId, Entity<crate::canvas_view::CanvasView>>,
    bases_views: HashMap<NoteId, Entity<crate::bases_view::BasesView>>,
    /// Interactive bases views mounted by `.base` embeds, keyed by note and
    /// resolved base path.
    base_embeds: RefCell<HashMap<(NoteId, String), Entity<crate::bases_view::BasesView>>>,
    /// Audio players mounted by audio embeds, keyed by note and resolved path.
    audio_players: RefCell<HashMap<(NoteId, String), Entity<crate::audio_view::AudioPlayerView>>>,
    /// The running audio recording and those still to be written.
    audio: audio_actions::Recorder,
    pdf_views: HashMap<NoteId, Entity<crate::rich::pdf_view::PdfView>>,
    external_subscriptions: HashMap<NoteId, ExternalSubscription>,
    dirty_externals: BTreeSet<NoteId>,
    pinned_tabs: BTreeSet<TabId>,
    /// The tab waiting for a click on its link partner, when picking.
    linking_source: Option<TabId>,
    stacked_tabs: bool,
    settings_tab: SettingsTab,
    update_state: UpdateState,
    /// The small corner prompt asking whether to install an available update.
    update_prompt: UpdatePrompt,
    /// Release notes of the installed update, shown in a read-only tab.
    update_notes: Option<UpdateNotesView>,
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
    recovery_path: Option<String>,
    recovery_entries: Vec<crate::backend::RecoverySnapshot>,
    recovery_selection: usize,
    recovery_preview: String,
    recovery_diff: Option<painit_core::git::FileDiff>,
    git_repo: Option<GitRepoView>,
    /// Counts Git requests, so that an answer to an older one is dropped.
    git_request: u64,
    git_activity: GitActivity,
    git_note: Option<NoteId>,
    git_history: Vec<GitCommit>,
    git_history_selection: Option<usize>,
    git_diff: Option<FileDiff>,
    composer_dont_ask_again: bool,
    workspace_windows: Vec<SecondaryWindow>,
    next_window_key: u64,
    /// Hunspell dictionaries and the active spellchecker.
    spellcheck: spellcheck::SpellcheckState,
}

/// Keeps a canvas or Bases view's event subscription alive and remembers the
/// tab it was opened from, so a folder rename can resubscribe it.
struct ExternalSubscription {
    tab: TabId,
    _subscription: Subscription,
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

/// Where a task box click came from, so a deferred toggle applies to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskToggleTarget {
    Active,
    Preview,
    Window(u64),
}

/// A task click waiting for the plugin-transformed Markdown of its preview.
#[derive(Debug, Clone)]
struct PendingTaskToggle {
    key: MarkdownTransformKey,
    line: usize,
    target: TaskToggleTarget,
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
    pub(super) smart_lists: painit_core::text::SmartLists,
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
            smart_lists: painit_core::text::SmartLists::Enabled,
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
            smart_lists: if app.smart_indent_list.unwrap_or(true) {
                painit_core::text::SmartLists::Enabled
            } else {
                painit_core::text::SmartLists::Disabled
            },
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
        area.set_smart_lists(self.smart_lists);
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
        crate::code_highlight::install(cx);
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
            area.set_a11y_label("Note editor");
            let native_backend = Arc::clone(&clipboard_backend);
            area.set_clipboard_reader(Arc::new(move || native_backend.read_native_clipboard()));
            area
        });
        let page_preview_editor = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::MultiLine, "", colors);
            area.set_key_context("Editor");
            area.set_a11y_label("Note editor");
            area
        });
        let weak = cx.weak_entity();
        let link_hover: LinkHoverHandler = Rc::new(move |target, hovered, window, app| {
            let position = window.mouse_position();
            let _ = weak.update(app, |this: &mut Self, cx| {
                this.hover_link(&target, None, hovered, position, cx);
            });
        });
        editor.update(cx, |editor, cx| {
            editor.set_link_hover_handler(Some(link_hover), cx);
        });
        let welcome_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "/path/to/vault", input_colors);
            area.set_key_context("DialogInput");
            area.set_a11y_label("Vault directory");
            area
        });
        let search_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Search notes…", input_colors);
            area.set_key_context("SearchInput");
            area.set_a11y_label("Search notes");
            area
        });
        let backlink_filter_input = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::SingleLine, "Filter backlinks…", input_colors);
            area.set_key_context("SearchInput");
            area.set_a11y_label("Filter backlinks");
            area
        });
        let outline_filter_input = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::SingleLine, "Filter outline…", input_colors);
            area.set_key_context("SearchInput");
            area.set_a11y_label("Filter outline");
            area
        });
        let tag_search_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Filter tags…", input_colors);
            area.set_key_context("SearchInput");
            area.set_a11y_label("Filter tags");
            area
        });
        let property_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Value", input_colors);
            area.set_key_context("DialogInput");
            area.set_a11y_label("Property value");
            area
        });
        let vault_replace_input = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::SingleLine, "Replace in vault…", input_colors);
            area.set_key_context("SearchInput");
            area.set_a11y_label("Replace in vault");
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
            area.set_a11y_label("Command palette search");
            area
        });
        let dialog_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Name", input_colors);
            area.set_key_context("DialogInput");
            area.set_a11y_label("Name");
            area
        });
        let dialog_second_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "New name", input_colors);
            area.set_key_context("DialogInput");
            area.set_a11y_label("New name");
            area
        });
        let git_message_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Commit message", input_colors);
            area.set_key_context("DialogInput");
            area.set_a11y_label("Commit message");
            area
        });
        let inline_rename_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "", input_colors);
            area.set_key_context("InlineRename");
            area.set_a11y_label("New name");
            area
        });
        let find_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Find", input_colors);
            area.set_key_context("FindInput");
            area.set_a11y_label("Find");
            area
        });
        let replace_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Replace", input_colors);
            area.set_key_context("FindInput");
            area.set_a11y_label("Replace");
            area
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(
            &editor,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| this.on_editor_event(event, cx),
        ));
        subscriptions.push(cx.subscribe(
            &page_preview_editor,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                this.on_page_preview_editor_event(event, cx);
            },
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
                | TextAreaEvent::LinkHovered { .. }
                | TextAreaEvent::ContextMenuRequested { .. }
                | TextAreaEvent::PasteImage { .. }
                | TextAreaEvent::PasteFiles { .. }
                | TextAreaEvent::PasteDropped => {}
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
            &tag_search_input,
            |this: &mut Self, entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Changed { .. } = event {
                    let content = entity.read(cx).content().to_owned();
                    if this.tag_search != content {
                        this.tag_search = content;
                        this.tag_selection = None;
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
                    if matches!(this.overlay, Overlay::Dialog(DialogMode::Secret(_))) {
                        this.pending_focus = Some(FocusTarget::DialogSecond);
                        cx.notify();
                    } else {
                        this.submit_dialog(content.clone(), cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &dialog_second_input,
            |this: &mut Self, _entity, event: &TextAreaEvent, cx| {
                if let TextAreaEvent::Submitted { .. } = event {
                    if matches!(this.overlay, Overlay::Dialog(DialogMode::Secret(_))) {
                        let content = this.dialog_input.read(cx).content().to_owned();
                        this.submit_dialog(content, cx);
                    } else {
                        this.submit_refactor_input(cx);
                    }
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
            tag_search_input,
            property_input,
            vault_replace_input,
            palette_input,
            dialog_input,
            dialog_second_input,
            git_message_input,
            inline_rename_input,
            find_input,
            replace_input,
            plugin_inputs: BTreeMap::new(),
            plugin_input_values: BTreeMap::new(),
            plugin_subscriptions: BTreeMap::new(),
            subscriptions,
            overlay: Overlay::Welcome,
            refactor_case_sensitive: true,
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
            tag_search: String::new(),
            tag_sort: TagSortOrder::default(),
            tag_show_nested: true,
            outline_scroll: gpui::ScrollHandle::new(),
            sidebar_tab: SidebarTab::Files,
            calendar_month: painit_core::periodic::month_start(local_now().date()),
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
            tab_switcher_selection: 0,
            tab_switcher_scroll: gpui::ScrollHandle::new(),
            recent_commands: Vec::new(),
            live_embeds_key: None,
            embed_cache: Rc::new(EmbedCache::new(cx.to_async())),
            backlink_times: RefCell::default(),
            backlink_groups_cache: RefCell::default(),
            doc_backlink_groups_cache: RefCell::default(),
            suggest_popover: SuggestPopover::new(),
            slash_popover: SlashPopover::new(),
            page_preview: None,
            page_preview_pending: None,
            page_preview_position: gpui::point(px(0.0), px(0.0)),
            page_preview_show_task: None,
            page_preview_hide_task: None,
            page_preview_hovered: false,
            page_preview_editor,
            page_preview_editor_generation: 0,
            pointer_position: gpui::point(px(0.0), px(0.0)),
            focus_mode: false,
            typewriter: false,
            spellcheck: spellcheck::SpellcheckState::default(),
            status_stats: None,
            find_visible: false,
            find_regex: false,
            find_case_sensitive: true,
            loading: false,
            vault_open_generation: 0,
            status: "Ready".to_owned(),
            conflict: None,
            pending_conflicts: VecDeque::new(),
            settings_focus: cx.focus_handle(),
            tab_switcher_focus: cx.focus_handle(),
            settings_window: None,
            conflict_focus: cx.focus_handle(),
            file_tree_focus: cx.focus_handle().tab_stop(true),
            tag_list_focus: cx.focus_handle().tab_stop(true),
            tag_selection: None,
            tag_scroll: gpui::ScrollHandle::new(),
            backlink_list_focus: cx.focus_handle().tab_stop(true),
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
            plugin_watcher_generation: 0,
            plugin_epoch: 0,
            plugin_catalog_epoch: 0,
            plugin_panel_epochs: BTreeMap::new(),
            plugin_event_epochs: BTreeMap::new(),
            plugin_event_senders: BTreeMap::new(),
            loaded_note: None,
            loaded_tab: None,
            last_markdown_note: None,
            editor_generation: 0,
            note_histories: HashMap::new(),
            preview_cache: HashMap::new(),
            markdown_transforms: MarkdownTransformCache::default(),
            pending_task_toggle: None,
            palette_cache: PaletteCache::default(),
            sidebar_cache: SidebarCache::default(),
            search_debounce_task: None,
            autosave_task: None,
            replace_progress: None,
            cache_flush_task: None,
            last_flushed_cache_key: None,
            resync_state: ResyncState::Idle,
            main_window: None,
            zoom_level: 0.0,
            window_state_save_task: None,
            workspace_layout_ready: false,
            last_saved_workspace_layout: None,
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
            local_graph_view: None,
            local_graph_subscription: None,
            local_graph_source_key: None,
            slides_view: None,
            slides_subscription: None,
            canvas_views: HashMap::new(),
            bases_views: HashMap::new(),
            base_embeds: RefCell::new(HashMap::new()),
            audio_players: RefCell::new(HashMap::new()),
            audio: audio_actions::Recorder::default(),
            pdf_views: HashMap::new(),
            external_subscriptions: HashMap::new(),
            dirty_externals: BTreeSet::new(),
            pinned_tabs: BTreeSet::new(),
            linking_source: None,
            stacked_tabs: false,
            settings_tab: SettingsTab::General,
            update_state: UpdateState::Idle,
            update_prompt: UpdatePrompt::Hidden,
            update_notes: None,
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
            recovery_path: None,
            recovery_entries: Vec::new(),
            recovery_selection: 0,
            recovery_preview: String::new(),
            recovery_diff: None,
            git_repo: None,
            git_request: 0,
            git_activity: GitActivity::Idle,
            git_note: None,
            git_history: Vec::new(),
            git_history_selection: None,
            git_diff: None,
            composer_dont_ask_again: false,
            workspace_windows: Vec::new(),
            next_window_key: 1,
        }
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
        if self.right_visible
            && self.note_pane == NotePane::LocalGraph
            && self.session.core_plugin_enabled("graph")
        {
            self.ensure_sidebar_local_graph(cx);
        }
        self.flush_focus(window, cx);
        if self.session.vault().is_some() {
            self.refresh_live_embeds(cx);
            self.refresh_sidebar_cache_in_background(cx);
            if self.right_visible && self.note_pane == NotePane::Outline {
                self.track_active_heading(cx);
            }
            self.refresh_preview_cache(cx);
            self.refresh_status_statistics();
            self.refresh_page_preview(cx);
        }
        if !matches!(self.overlay, Overlay::None) && self.page_preview.is_some() {
            self.close_page_preview(cx);
        }
        self.refresh_suggestions(cx);
        if matches!(self.overlay, Overlay::Palette(_)) {
            let _entries = self.ensure_palette_entries(cx);
        }
        let theme = self.theme;
        let mut root = div()
            .id("painit-root")
            .role(Role::Application)
            .aria_label("painit")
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
            .on_action(cx.listener(Self::palette_create))
            .on_action(cx.listener(Self::tab_switcher_up))
            .on_action(cx.listener(Self::tab_switcher_down))
            .on_action(cx.listener(Self::tab_switcher_confirm))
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
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| {
                window.focus_prev(cx);
            }))
            .on_action(cx.listener(Self::focus_next_region_action))
            .on_action(cx.listener(Self::focus_previous_region_action))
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

        // Keep the resize cursor while a sidebar is being dragged, even after
        // the pointer leaves the thin handle it started on.
        if self.sidebar_resize.is_some() {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .cursor(gpui::CursorStyle::ResizeLeftRight),
            );
        }

        root = root.child(self.render_update_prompt(cx));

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

        root.child(self.render_page_preview(window, cx))
            .child(self.render_overlay(window, cx))
    }
}
