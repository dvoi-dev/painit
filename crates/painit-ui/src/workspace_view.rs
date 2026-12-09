//! GPUI workspace shell: vault flow, sidebars, tabs, split panes, editor,
//! Command Palette, plugin manager, and conflict resolution.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable, IntoElement,
    ParentElement, SharedString, Styled, Subscription, Task, Window, actions, div, prelude::*, px,
    rgba, uniform_list,
};
use painit_core::{
    Backlink, CommandId, DeclarativeUiNode, NoteId, NotePath, Pane, PaneId, PaneNode, PluginId,
    ResyncRequirement, SearchHit, SearchQuery, SplitAxis, Tab, TabDirection, TabId, UiEvent,
    UiPanel, VaultChangeBatch, ViewMode, Workspace,
};

use crate::backend::{PluginTier, PluginToggle, UiBackend};
use crate::declarative::{DeclarativeCallbacks, render_node};
use crate::preview::{LinkHandler, ParsedMarkdown, parse_markdown, render_parsed_markdown};
use crate::session::{
    ConflictKind, ConflictNotice, ConflictResolution, SaveMode, SaveOutcome, Session, SessionError,
    VaultCacheKey, VaultSnapshot, load_vault,
};
use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent, TextAreaHistory};
use crate::theme::{
    FONT_UI_SMALL, FONT_UI_SMALLER, HEADER_HEIGHT, RADIUS_M, RADIUS_S, ROW_GAP, ROW_HEIGHT,
    SIDEBAR_WIDTH, TAB_CURVE, TAB_HEIGHT, Theme,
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
        AcceptLink,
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
    Settings,
    Conflict,
    Dialog(DialogMode),
    CreateLink(String),
    ConfirmUnsaved(UnsavedAction),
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
    Rename(NoteId),
}

/// Where keyboard focus should move after the next render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    Workspace,
    Editor,
    Welcome,
    Palette,
    Dialog,
    Search,
    Find,
    Replace,
    Settings,
    Conflict,
    ConfirmUnsaved,
    FileTree,
}

/// Maximum retained watcher diagnostics.
const MAX_WATCHER_DIAGNOSTICS: usize = 32;

/// Debounce interval for sidebar search input updates.
const SEARCH_DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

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
}

impl CoreCommand {
    const ALL: [Self; 16] = [
        Self::OpenVault,
        Self::NewNote,
        Self::SaveNote,
        Self::TogglePreview,
        Self::Find,
        Self::Replace,
        Self::ToggleLeftSidebar,
        Self::ToggleRightSidebar,
        Self::SplitRight,
        Self::SplitDown,
        Self::CloseTab,
        Self::NextTab,
        Self::PreviousTab,
        Self::Settings,
        Self::RenameActiveNote,
        Self::FocusFileTree,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::OpenVault => "Vault: Open or create",
            Self::NewNote => "Note: New",
            Self::SaveNote => "Note: Save",
            Self::TogglePreview => "View: Toggle preview",
            Self::Find => "Find in note",
            Self::Replace => "Find and replace",
            Self::ToggleLeftSidebar => "View: Toggle left sidebar",
            Self::ToggleRightSidebar => "View: Toggle right sidebar",
            Self::SplitRight => "Pane: Split right",
            Self::SplitDown => "Pane: Split down",
            Self::CloseTab => "Tab: Close",
            Self::NextTab => "Tab: Next",
            Self::PreviousTab => "Tab: Previous",
            Self::Settings => "Settings: Plugins",
            Self::RenameActiveNote => "Note: Rename",
            Self::FocusFileTree => "Focus: Files",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Self::OpenVault => "Ctrl+Shift+O",
            Self::NewNote => "Ctrl+N",
            Self::SaveNote => "Ctrl+S",
            Self::TogglePreview => "Ctrl+E",
            Self::Find => "Ctrl+F",
            Self::Replace => "Ctrl+H",
            Self::ToggleLeftSidebar => "Ctrl+B",
            Self::ToggleRightSidebar => "Ctrl+Alt+B",
            Self::SplitRight => "Ctrl+\\",
            Self::SplitDown => "Ctrl+Shift+\\",
            Self::CloseTab => "Ctrl+W",
            Self::NextTab => "Ctrl+Tab",
            Self::PreviousTab => "Ctrl+Shift+Tab",
            Self::Settings => "Ctrl+,",
            Self::RenameActiveNote => "F2",
            Self::FocusFileTree => "Ctrl+G",
        }
    }
}

/// Command Palette entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PaletteEntry {
    title: String,
    detail: String,
    action: PaletteAction,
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

#[derive(Debug, Default)]
struct FileTreeCache {
    key: Option<IndexCacheKey>,
    rows: Vec<FileTreeRow>,
}

/// One row in the virtualized file tree.
#[derive(Debug, Clone)]
enum FileTreeRow {
    Directory(String),
    Note {
        path: NotePath,
        note: NoteId,
        title: String,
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
    hits: Vec<SearchHit>,
}

#[derive(Debug, Default)]
struct TagsCache {
    key: Option<IndexCacheKey>,
    tags: Vec<(String, usize)>,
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
struct LinkCompletionCacheKey {
    index: Option<IndexCacheKey>,
    query: String,
}

#[derive(Debug, Default)]
struct LinkCompletionCache {
    key: Option<LinkCompletionCacheKey>,
    completions: Vec<NoteId>,
}

#[derive(Debug, Default)]
struct SidebarCache {
    file_tree: FileTreeCache,
    search: SearchCache,
    tags: TagsCache,
    backlinks: BacklinkCache,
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
    find_input: Entity<TextArea>,
    replace_input: Entity<TextArea>,
    plugin_inputs: BTreeMap<String, Entity<TextArea>>,
    plugin_subscriptions: BTreeMap<String, Subscription>,
    _subscriptions: Vec<Subscription>,
    overlay: Overlay,
    pending_focus: Option<FocusTarget>,
    left_visible: bool,
    right_visible: bool,
    sidebar_tab: SidebarTab,
    search_query: String,
    tag_filter: Option<String>,
    palette_selection: usize,
    link_index: usize,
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
    link_cache: LinkCompletionCache,
    pending_link: Option<(String, usize)>,
    search_debounce_task: Option<Task<()>>,
    resync_state: ResyncState,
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
        let editor = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::MultiLine, "Start writing Markdown…", colors);
            area.set_key_context("Editor");
            area
        });
        let welcome_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "/path/to/vault", colors);
            area.set_key_context("DialogInput");
            area
        });
        let search_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Search notes…", colors);
            area.set_key_context("SearchInput");
            area
        });
        let palette_input = cx.new(|cx| {
            let mut area =
                TextArea::new(cx, InputMode::SingleLine, "Type a command or note…", colors);
            area.set_key_context("PaletteInput");
            area
        });
        let dialog_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Name", colors);
            area.set_key_context("DialogInput");
            area
        });
        let find_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Find", colors);
            area.set_key_context("FindInput");
            area
        });
        let replace_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Replace", colors);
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
            find_input,
            replace_input,
            plugin_inputs: BTreeMap::new(),
            plugin_subscriptions: BTreeMap::new(),
            _subscriptions: subscriptions,
            overlay: Overlay::Welcome,
            pending_focus: Some(FocusTarget::Welcome),
            left_visible: true,
            right_visible: true,
            sidebar_tab: SidebarTab::Files,
            search_query: String::new(),
            tag_filter: None,
            palette_selection: 0,
            link_index: 0,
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
            link_cache: LinkCompletionCache::default(),
            pending_link: None,
            search_debounce_task: None,
            resync_state: ResyncState::Idle,
        }
    }

    // ------------------------------------------------------------------
    // Session and vault flow
    // ------------------------------------------------------------------

    /// Opens a vault supplied by the composition root at startup.
    pub fn open_initial_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.begin_open_vault(path, cx);
    }

    fn begin_open_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path.as_os_str().is_empty() {
            self.status = "Enter a vault directory".to_owned();
            cx.notify();
            return;
        }
        if self.session.has_dirty_notes() {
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
                self.link_cache = LinkCompletionCache::default();
                self.pending_link = None;
                self.search_debounce_task = None;
                self.loaded_note = None;
                self.loaded_tab = None;
                self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
                self.plugin_event_epochs.clear();
                self.theme = Theme::from_definition(self.session.theme());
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
            }
            Err(error) => {
                self.status = format!("Could not open vault: {error}");
                self.overlay = Overlay::Welcome;
                self.pending_focus = Some(FocusTarget::Welcome);
            }
        }
        cx.notify();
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

    fn on_editor_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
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
            self.link_index = 0;
            // The editor repaints itself. Notify the workspace only when it has
            // something new to show, avoiding a full shell render per keystroke.
            let link_active = self.pending_link_query(cx).is_some();
            if status_changed
                || link_active
                || self.pending_link.is_some()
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
        for input in [
            self.editor.clone(),
            self.welcome_input.clone(),
            self.search_input.clone(),
            self.palette_input.clone(),
            self.dialog_input.clone(),
            self.find_input.clone(),
            self.replace_input.clone(),
        ] {
            input.update(cx, |area, cx| area.set_colors(colors, cx));
        }
        for input in self.plugin_inputs.values() {
            input.update(cx, |area, cx| area.set_colors(colors, cx));
        }
    }

    fn open_note(&mut self, note: NoteId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.commit_active_preedit(cx);
        let selection = note.clone();
        match self.session.open_note(note) {
            Ok(_tab) => {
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
        let closed_kind = if self.loaded_tab == Some(tab) {
            self.commit_active_preedit(cx);
            ClosedTabKind::Active
        } else {
            ClosedTabKind::Background
        };
        if self.session.is_dirty(note)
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
        // Commit any open IME composition before the draft is written.
        self.editor.update(cx, TextArea::commit_preedit);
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
        match self.session.create_note(path) {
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

    fn open_link(&mut self, target: String, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let target = target.split('#').next().unwrap_or_default().trim();
        if target.is_empty() {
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
                .quick_switch(query, 40)
                .into_iter()
                .filter_map(|note| {
                    let indexed = self.session.index()?.note(&note)?;
                    Some(PaletteEntry {
                        title: indexed.title().to_owned(),
                        detail: indexed.path().as_str().to_owned(),
                        action: PaletteAction::OpenNote(note),
                    })
                })
                .collect(),
            PaletteMode::Commands => {
                let mut entries: Vec<PaletteEntry> = Vec::new();
                for command in CoreCommand::ALL {
                    entries.push(PaletteEntry {
                        title: command.label().to_owned(),
                        detail: command.detail().to_owned(),
                        action: PaletteAction::Core(command),
                    });
                }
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
            DialogMode::Rename(note) => self
                .session
                .index()
                .and_then(|index| index.note(note))
                .map_or_else(String::new, |indexed| indexed.path().file_stem().to_owned()),
        };
        self.dialog_input
            .update(cx, |input, cx| input.load_content(initial, cx));
        self.overlay = Overlay::Dialog(mode);
        self.pending_focus = Some(FocusTarget::Dialog);
        cx.notify();
    }

    fn open_rename_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        self.open_dialog(DialogMode::Rename(note), cx);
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

    fn submit_dialog(&mut self, content: String, cx: &mut Context<Self>) {
        let value = content.trim().to_owned();
        if value.is_empty() {
            self.status = "Enter a name".to_owned();
            cx.notify();
            return;
        }
        match self.overlay.clone() {
            Overlay::Dialog(DialogMode::NewNote) | Overlay::CreateLink(_) => {
                let candidate = if value.ends_with(".md") {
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
            Overlay::Dialog(DialogMode::Rename(note)) => {
                let path = self
                    .session
                    .index()
                    .and_then(|index| index.note(&note))
                    .and_then(|indexed| indexed.path().with_file_stem(&value).ok());
                match path {
                    Some(path) => self.rename_note(&note, path, cx),
                    None => {
                        self.status = "Invalid note name".to_owned();
                        cx.notify();
                    }
                }
            }
            Overlay::None
            | Overlay::Welcome
            | Overlay::Palette(_)
            | Overlay::Settings
            | Overlay::Conflict
            | Overlay::ConfirmUnsaved(_) => {}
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
            let colors = TextAreaColors::from_theme(theme);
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
            FocusTarget::Search => self.search_input.read(cx).focus_handle(cx),
            FocusTarget::Find => self.find_input.read(cx).focus_handle(cx),
            FocusTarget::Replace => self.replace_input.read(cx).focus_handle(cx),
            FocusTarget::Settings => self.settings_focus.clone(),
            FocusTarget::Conflict => self.conflict_focus.clone(),
            FocusTarget::FileTree => self.file_tree_focus.clone(),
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
            self.plugin_selection = (self.plugin_selection + 1).min(count.saturating_sub(1));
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
            self.open_note(note, cx);
        }
    }

    fn ordered_note_ids(&self) -> Vec<NoteId> {
        self.session
            .note_paths()
            .iter()
            .map(NoteId::from_path)
            .collect()
    }

    fn sync_file_selection(&mut self) {
        let notes = self.ordered_note_ids();
        let selected = self.file_selection.clone();
        self.file_selection =
            resolve_file_selection(selected.as_ref(), self.session.active_note(), &notes);
    }

    fn move_file_selection(&mut self, step: FileTreeStep) {
        let notes = self.ordered_note_ids();
        if notes.is_empty() {
            self.file_selection = None;
            return;
        }
        let current = self
            .file_selection
            .as_ref()
            .and_then(|selected| notes.iter().position(|note| note == selected))
            .or_else(|| {
                self.session
                    .active_note()
                    .and_then(|active| notes.iter().position(|note| note == active))
            })
            .unwrap_or(0);
        let next = match step {
            FileTreeStep::Next => (current + 1) % notes.len(),
            FileTreeStep::Previous => (current + notes.len() - 1) % notes.len(),
        };
        self.file_selection = notes.get(next).cloned();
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
            self.palette_selection = (self.palette_selection + 1).min(count.saturating_sub(1));
        }
        cx.notify();
    }

    fn rename_active_note(
        &mut self,
        _: &RenameActiveNote,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_rename_dialog(cx);
    }

    fn toggle_plugins(&mut self, _: &TogglePlugins, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.open_settings(cx);
    }

    fn accept_link(&mut self, _: &AcceptLink, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some((query, start)) = self.pending_link_query(cx) else {
            self.editor
                .update(cx, |editor, cx| editor.insert_text("    ", cx));
            return;
        };
        let completions = self.link_completions(&query);
        let Some(note) = completions.get(self.link_index).cloned() else {
            self.editor
                .update(cx, |editor, cx| editor.insert_text("    ", cx));
            return;
        };
        let Some(target) = self
            .session
            .index()
            .and_then(|index| index.note(&note))
            .map(|indexed| indexed.path().link_target().to_owned())
        else {
            return;
        };
        let cursor = self.editor.read(cx).cursor_offset();
        let replacement = format!("[[{target}]]");
        self.editor.update(cx, |editor, cx| {
            editor.replace_text_at(start..cursor, &replacement, cx);
        });
        self.link_index = 0;
        cx.notify();
    }

    fn accept_link_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((query, start)) = self.pending_link_query(cx) else {
            return;
        };
        let completions = self.link_completions(&query);
        let Some(note) = completions.get(index).cloned() else {
            return;
        };
        let Some(target) = self
            .session
            .index()
            .and_then(|index| index.note(&note))
            .map(|indexed| indexed.path().link_target().to_owned())
        else {
            return;
        };
        let cursor = self.editor.read(cx).cursor_offset();
        let replacement = format!("[[{target}]]");
        self.editor.update(cx, |editor, cx| {
            editor.replace_text_at(start..cursor, &replacement, cx);
        });
        self.link_index = 0;
        cx.notify();
    }

    fn pending_link_query(&self, cx: &App) -> Option<(String, usize)> {
        if self.session.workspace().focused_tab().map(Tab::view) != Some(ViewMode::Source) {
            return None;
        }
        let editor = self.editor.read(cx);
        extract_pending_link_query(editor.content(), editor.cursor_offset())
            .map(|(query, start)| (query.to_owned(), start))
    }

    /// Refreshes the cached wikilink completion list for the current query.
    ///
    /// Rendering previously re-ran `quick_switch` on every frame while a
    /// `[[wikilink` was being typed, which scanned the whole note index.
    fn refresh_link_completions(&mut self, cx: &Context<Self>) {
        let Some((query, start)) = self.pending_link_query(cx) else {
            self.pending_link = None;
            if self.link_cache.key.is_some() {
                self.link_cache.key = None;
                self.link_cache.completions.clear();
            }
            return;
        };
        let key = LinkCompletionCacheKey {
            index: self
                .session
                .index()
                .map(|_| IndexCacheKey::from_vault_key(self.session.cache_key())),
            query: query.clone(),
        };
        if self.link_cache.key.as_ref() != Some(&key) {
            self.link_cache.completions = self.session.quick_switch(&key.query, 8);
            self.link_cache.key = Some(key);
        }
        self.pending_link = Some((query, start));
    }

    fn link_completions(&self, query: &str) -> Vec<NoteId> {
        self.session.quick_switch(query, 8)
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

    fn replace_clicked(&mut self, _: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(FindFocus::Replace, cx);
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
        for note in self.session.dirty_notes() {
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
        !self.session.has_dirty_notes()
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
        self.session.has_dirty_notes()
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
        if !self.session.has_dirty_notes() {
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
        let candidate = if target.ends_with(".md") {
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
        let theme = self.theme;
        div()
            .id(id)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.muted)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            .on_click(handler)
            .child(label.into())
            .into_any_element()
    }

    fn sidebar_tab_button(
        &self,
        id: &'static str,
        label: &'static str,
        state: TabState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state == TabState::Active;
        div()
            .id(id)
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .text_color(if active {
                theme.foreground
            } else {
                theme.muted
            })
            .bg(if active { theme.panel_alt } else { theme.panel })
            .cursor_pointer()
            .on_click(handler)
            .child(label)
            .into_any_element()
    }

    fn file_tree_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(row) = self.sidebar_cache.file_tree.rows.get(index) else {
            return div().into_any_element();
        };
        match row {
            FileTreeRow::Directory(directory) => div()
                .id(SharedString::from(format!("file-dir-{directory}")))
                .min_h(px(ROW_HEIGHT))
                .mb(px(ROW_GAP))
                .flex()
                .items_center()
                .py(px(4.0))
                .px(px(8.0))
                .rounded(px(RADIUS_M))
                .text_size(px(FONT_UI_SMALL))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme.muted)
                .child(directory.clone())
                .into_any_element(),
            FileTreeRow::Note { path, note, title } => {
                let target = note.clone();
                let selected = self.file_selection.as_ref() == Some(note);
                div()
                    .id(SharedString::from(format!("file-{}", path.as_str())))
                    .min_h(px(ROW_HEIGHT))
                    .mb(px(ROW_GAP))
                    .flex()
                    .items_center()
                    .pl(px(24.0))
                    .pr(px(8.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_M))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(if selected {
                        theme.foreground
                    } else {
                        theme.muted
                    })
                    .bg(if selected {
                        theme.selected
                    } else {
                        theme.panel
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        this.file_selection = Some(target.clone());
                        window.focus(&this.file_tree_focus, cx);
                        this.open_note(target.clone(), cx);
                    }))
                    .child(title.clone())
                    .into_any_element()
            }
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let vault = self
            .session
            .vault()
            .map_or_else(|| "No vault".to_owned(), |vault| vault.name().to_owned());
        let note = self
            .session
            .active_note()
            .and_then(|note| self.session.index().and_then(|index| index.note(note)))
            .map_or_else(String::new, |note| note.path().as_str().to_owned());
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(HEADER_HEIGHT))
            .px(px(12.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.accent)
                    .child("painit"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(vault),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.faint)
                    .child(note),
            )
            .child(self.action_button("tool-open", "Open", cx.listener(Self::open_vault_clicked)))
            .child(self.action_button("tool-new", "New", cx.listener(Self::new_note_clicked)))
            .child(self.action_button("tool-save", "Save", cx.listener(Self::save_clicked)))
            .child(self.action_button(
                "tool-preview",
                "Preview",
                cx.listener(Self::preview_clicked),
            ))
            .child(self.action_button(
                "tool-palette",
                "Palette",
                cx.listener(Self::palette_clicked),
            ))
            .child(self.action_button(
                "tool-switch",
                "Switch",
                cx.listener(Self::quick_switch_clicked),
            ))
            .child(self.action_button("tool-find", "Find", cx.listener(Self::find_clicked)))
            .child(self.action_button(
                "tool-replace",
                "Replace",
                cx.listener(Self::replace_clicked),
            ))
            .child(self.action_button(
                "tool-settings",
                "Settings",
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
            .bg(theme.background);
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

    fn render_left_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut sidebar = div()
            .flex()
            .flex_col()
            .w(px(SIDEBAR_WIDTH))
            .min_w(px(200.0))
            .h_full()
            .bg(theme.panel)
            .border_r_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .h(px(HEADER_HEIGHT))
                    .px(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(self.sidebar_tab_button(
                        "sidebar-files",
                        "Files",
                        if self.sidebar_tab == SidebarTab::Files {
                            TabState::Active
                        } else {
                            TabState::Inactive
                        },
                        cx.listener(Self::sidebar_files_clicked),
                    ))
                    .child(self.sidebar_tab_button(
                        "sidebar-search",
                        "Search",
                        if self.sidebar_tab == SidebarTab::Search {
                            TabState::Active
                        } else {
                            TabState::Inactive
                        },
                        cx.listener(Self::sidebar_search_clicked),
                    ))
                    .child(self.sidebar_tab_button(
                        "sidebar-tags",
                        "Tags",
                        if self.sidebar_tab == SidebarTab::Tags {
                            TabState::Active
                        } else {
                            TabState::Inactive
                        },
                        cx.listener(Self::sidebar_tags_clicked),
                    )),
            );
        let content = match self.sidebar_tab {
            SidebarTab::Files => self.render_file_tree(cx),
            SidebarTab::Search => self.render_search(cx),
            SidebarTab::Tags => self.render_tags(cx),
        };
        sidebar = sidebar.child(content);
        sidebar.into_any_element()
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
                    if self.sidebar_cache.file_tree.key != Some(index_key) {
                        let mut groups: BTreeMap<String, Vec<NotePath>> = BTreeMap::new();
                        for path in self.session.note_paths() {
                            let parent = path.parent().unwrap_or_default().to_owned();
                            groups.entry(parent).or_default().push(path);
                        }
                        let mut rows = Vec::new();
                        for (directory, paths) in groups {
                            if !directory.is_empty() {
                                rows.push(FileTreeRow::Directory(directory));
                            }
                            for path in paths {
                                let note = NoteId::from_path(&path);
                                let title = self
                                    .session
                                    .index()
                                    .and_then(|index| index.note(&note))
                                    .map_or_else(
                                        || path.file_stem().to_owned(),
                                        |indexed| indexed.title().to_owned(),
                                    );
                                rows.push(FileTreeRow::Note { path, note, title });
                            }
                        }
                        self.sidebar_cache.file_tree.rows = rows;
                        self.sidebar_cache.file_tree.key = Some(index_key);
                    }
                }
                SidebarTab::Search => {
                    let search_key = SearchCacheKey {
                        index: index_key,
                        query: self.search_query.clone(),
                        tag_filter: self.tag_filter.clone(),
                    };
                    if self.sidebar_cache.search.key.as_ref() != Some(&search_key) {
                        let mut query = SearchQuery::new(search_key.query.clone()).with_limit(50);
                        if let Some(tag) = &search_key.tag_filter {
                            query = query.with_tag(tag);
                        }
                        self.sidebar_cache.search.hits = self.session.search(&query);
                        self.sidebar_cache.search.key = Some(search_key);
                    }
                }
                SidebarTab::Tags => {
                    if self.sidebar_cache.tags.key != Some(index_key) {
                        self.sidebar_cache.tags.tags = self.session.tags();
                        self.sidebar_cache.tags.key = Some(index_key);
                    }
                }
            }
        }

        let active = self.session.active_note().cloned();
        match active {
            Some(note) => {
                let key = BacklinkCacheKey {
                    index: index_key,
                    note: note.clone(),
                };
                if self.sidebar_cache.backlinks.key.as_ref() != Some(&key) {
                    self.sidebar_cache.backlinks.backlinks = self.session.backlinks(&note);
                    self.sidebar_cache.backlinks.key = Some(key);
                }
            }
            None => {
                self.sidebar_cache.backlinks.key = None;
                self.sidebar_cache.backlinks.backlinks.clear();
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
            .py(px(6.0));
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
            .p(px(6.0))
            .gap(px(4.0))
            .child(self.search_input.clone());
        if let Some(tag) = &self.tag_filter {
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.accent)
                            .child(format!("#{tag}")),
                    )
                    .child(
                        div()
                            .id("clear-tag")
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .cursor_pointer()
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
            let note = hit.note.clone();
            let title = hit.title.clone();
            let detail = hit
                .snippet
                .clone()
                .unwrap_or_else(|| format!("{:?}", hit.matched_field));
            results = results.child(
                div()
                    .id(SharedString::from(format!("search-{}", note.as_str())))
                    .flex()
                    .flex_col()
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
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(detail),
                    ),
            );
        }
        panel = panel.child(results);
        panel.into_any_element()
    }

    fn render_tags(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let tags = &self.sidebar_cache.tags.tags;
        let mut list = div()
            .id("tag-list")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .p(px(6.0))
            .gap(px(2.0));
        if tags.is_empty() {
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No tags yet"),
            );
        }
        for (tag, count) in tags {
            let filter = tag.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("tag-{tag}")))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_M))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.tag_filter = Some(filter.clone());
                        this.sidebar_tab = SidebarTab::Search;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.accent)
                            .child(format!("#{tag}")),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(count.to_string()),
                    ),
            );
        }
        list.into_any_element()
    }

    fn render_right_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut sidebar = div()
            .id("right-sidebar")
            .flex()
            .flex_col()
            .w(px(SIDEBAR_WIDTH))
            .min_w(px(220.0))
            .h_full()
            .bg(theme.panel)
            .border_l_1()
            .border_color(theme.divider)
            .overflow_y_scroll()
            .p(px(8.0))
            .gap(px(8.0));

        let active = self.session.active_note().cloned();
        if let Some(note) = &active {
            let backlinks = &self.sidebar_cache.backlinks.backlinks;
            sidebar = sidebar.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.muted)
                    .child(format!("Backlinks ({})", backlinks.len())),
            );
            if backlinks.is_empty() {
                sidebar = sidebar.child(
                    div()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.muted)
                        .child("No incoming links"),
                );
            }
            for backlink in backlinks {
                sidebar = sidebar.child(self.backlink_row(backlink, cx));
            }
            if let Some(indexed) = self.session.index().and_then(|index| index.note(note)) {
                if !indexed.tags().is_empty() {
                    sidebar = sidebar.child(
                        div()
                            .mt(px(6.0))
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.muted)
                            .child("Tags"),
                    );
                    sidebar =
                        sidebar.child(div().flex().flex_row().flex_wrap().gap(px(4.0)).children(
                            indexed.tags().iter().map(|tag| {
                                div()
                                    .px(px(4.0))
                                    .rounded(px(RADIUS_S))
                                    .bg(theme.panel_alt)
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.accent)
                                    .child(format!("#{tag}"))
                            }),
                        ));
                }
            }
        }

        for panel in &self.plugin_panels {
            sidebar = sidebar.child(self.render_plugin_panel(panel, cx));
        }
        if !self.plugin_diagnostics.is_empty() {
            sidebar = sidebar.child(div().flex().flex_col().gap(px(2.0)).children(
                self.plugin_diagnostics.iter().map(|diagnostic| {
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.danger)
                        .child(diagnostic.clone())
                }),
            ));
        }
        if !self.watcher_diagnostics.is_empty() {
            sidebar = sidebar
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.danger)
                        .child("Vault watcher"),
                )
                .child(div().flex().flex_col().gap(px(2.0)).children(
                    self.watcher_diagnostics.iter().map(|diagnostic| {
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.danger)
                            .child(diagnostic.clone())
                    }),
                ));
        }
        sidebar.into_any_element()
    }

    fn backlink_row(&self, backlink: &Backlink, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let note = backlink.source.clone();
        div()
            .id(SharedString::from(format!(
                "backlink-{}",
                backlink.source.as_str()
            )))
            .flex()
            .flex_col()
            .p(px(4.0))
            .rounded(px(RADIUS_M))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_note(note.clone(), cx);
            }))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.accent)
                    .child(format!(
                        "{}:{}",
                        backlink.source_path.as_str(),
                        backlink.line
                    )),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(backlink.snippet.clone()),
            )
            .into_any_element()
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
                inputs.get(&key).map_or_else(
                    || {
                        div()
                            .child(SharedString::from(value.to_owned()))
                            .into_any_element()
                    },
                    |entity| entity.clone().into_any_element(),
                )
            });
        let callbacks = DeclarativeCallbacks {
            on_event,
            render_input,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .border_t_1()
            .border_color(theme.border)
            .pt(px(6.0))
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
        let content = if focused {
            self.render_editor_area(cx)
        } else {
            self.render_static_pane(pane, cx)
        };
        div()
            .id(SharedString::from(format!("pane-{}", pane.id().value())))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(160.0))
            .min_h(px(0.0))
            .bg(theme.background)
            .border_1()
            .border_color(if focused { theme.divider } else { theme.border })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _event: &gpui::MouseDownEvent, _window, cx| {
                    this.focus_pane(pane_id, cx);
                }),
            )
            .child(tabs)
            .child(content)
            .into_any_element()
    }

    fn render_tabs(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut bar = div()
            .flex()
            .flex_row()
            .items_end()
            .gap(px(2.0))
            .h(px(HEADER_HEIGHT))
            .pt(px(6.0))
            .px(px(8.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.divider);
        for tab in pane.tabs() {
            let active = pane.active_tab_id() == Some(tab.id());
            let tab_id = tab.id();
            let note = tab.note().clone();
            let close_note = note.clone();
            let title = if tab.is_dirty() {
                format!("● {}", tab.title())
            } else {
                tab.title().to_owned()
            };
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("tab-{}", tab_id.value())))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(TAB_HEIGHT))
                    .px(px(8.0))
                    .rounded_t(px(TAB_CURVE))
                    .bg(if active {
                        theme.background
                    } else {
                        theme.panel
                    })
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(if active {
                        theme.foreground
                    } else {
                        theme.faint
                    })
                    .cursor_pointer()
                    .when(!active, |tab| {
                        tab.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    })
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.activate_tab(tab_id, note.clone(), cx);
                    }))
                    .child(title)
                    .child(
                        div()
                            .id(SharedString::from(format!("close-{}", tab_id.value())))
                            .px(px(2.0))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .hover(|style| style.text_color(theme.foreground))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                this.close_tab(tab_id, &close_note, cx);
                            }))
                            .child("×"),
                    ),
            );
        }
        bar = bar.child(
            div()
                .id("new-tab")
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .mb(px(3.0))
                .rounded(px(RADIUS_S))
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.muted)
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                .on_click(cx.listener(Self::new_note_clicked))
                .child("+"),
        );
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
                .text_color(theme.muted)
                .child("Select a note or create a new one")
                .into_any_element();
        };
        let view = self
            .session
            .workspace()
            .focused_tab()
            .map_or(ViewMode::Source, Tab::view);
        let mut area = div().flex().flex_col().flex_1().min_h(px(0.0));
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
                    .p(px(16.0))
                    .child(self.editor.clone())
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
                    .child(render_parsed_markdown(parsed, &theme, &on_link))
                    .into_any_element()
            }
        };
        let mut content = content;
        if self.pending_link.is_some() && !self.link_cache.completions.is_empty() {
            content = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .child(content)
                .child(self.render_link_completions(&self.link_cache.completions, cx))
                .into_any_element();
        }
        area.child(content).into_any_element()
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
            .id("static-pane")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p(px(8.0))
            .child(render_parsed_markdown(parsed, &theme, &on_link))
            .into_any_element()
    }

    fn render_link_completions(
        &self,
        completions: &[NoteId],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let mut list = div()
            .id("link-completions")
            .flex()
            .flex_col()
            .max_h(px(180.0))
            .overflow_y_scroll()
            .bg(theme.panel)
            .border_1()
            .border_color(theme.border)
            .p(px(4.0))
            .gap(px(1.0));
        for (index, note) in completions.iter().enumerate() {
            let selected = index == self.link_index;
            let title = self
                .session
                .index()
                .and_then(|by_id| by_id.note(note))
                .map_or_else(
                    || note.as_str().to_owned(),
                    |indexed| indexed.title().to_owned(),
                );
            let detail = self
                .session
                .index()
                .and_then(|by_id| by_id.note(note))
                .map_or_else(String::new, |indexed| indexed.path().as_str().to_owned());
            list = list.child(
                div()
                    .id(SharedString::from(format!("link-completion-{index}")))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_S))
                    .bg(if selected {
                        theme.selected
                    } else {
                        theme.panel
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.accept_link_at(index, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(detail),
                    ),
            );
        }
        list.into_any_element()
    }

    fn render_find_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .p(px(6.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.border)
            .child(div().w(px(200.0)).child(self.find_input.clone()))
            .child(div().w(px(200.0)).child(self.replace_input.clone()))
            .child(self.action_button("find-next", "Next", cx.listener(Self::find_next_clicked)))
            .child(self.action_button(
                "replace-one",
                "Replace",
                cx.listener(Self::replace_one_clicked),
            ))
            .child(self.action_button("replace-all", "All", cx.listener(Self::replace_all_clicked)))
            .child(div().flex_1())
            .child(self.action_button("find-close", "Close", cx.listener(Self::close_find_clicked)))
            .into_any_element()
    }

    fn render_status_bar(&self, _cx: &mut Context<Self>) -> AnyElement {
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
                ViewMode::Source => "source",
                ViewMode::Preview => "preview",
            });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .h(px(24.0))
            .px(px(10.0))
            .bg(theme.panel)
            .border_t_1()
            .border_color(theme.divider)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .child(self.status.clone())
            .child(div().flex_1())
            .child(format!("{note_count} notes"))
            .child(format!("view: {view}"))
            .child(vault)
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Overlays
    // ------------------------------------------------------------------

    fn render_overlay(&self, cx: &mut Context<Self>) -> AnyElement {
        let overlay = self.overlay.clone();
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
            .bg(rgba(0x0000_0080))
            .child(content)
            .into_any_element()
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let current = self
            .session
            .vault()
            .map_or_else(String::new, |vault| vault.name().to_owned());
        div()
            .id("welcome-card")
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w(px(560.0))
            .p(px(24.0))
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(theme.divider)
            .shadow_lg()
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.accent)
                    .child("painit"),
            )
            .child(div().text_size(px(FONT_UI_SMALL)).text_color(theme.muted).child(
                "Local-first Markdown notes. Open an existing vault folder or create a new one.",
            ))
            .child(div().h(px(4.0)))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(if current.is_empty() {
                        "Vault directory".to_owned()
                    } else {
                        format!("Current vault: {current}")
                    }),
            )
            .child(self.welcome_input.clone())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(self.action_button(
                        "welcome-open",
                        "Open or Create Vault",
                        cx.listener(Self::open_vault_clicked),
                    ))
                    .child(self.action_button(
                        "welcome-settings",
                        "Plugins",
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
            .gap(px(1.0));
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
            list = list.child(
                div()
                    .id(SharedString::from(format!("palette-entry-{index}")))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_M))
                    .bg(if active {
                        theme.selected
                    } else {
                        theme.background
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.execute_palette_index(action_index, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.foreground)
                            .child(entry.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(entry.detail.clone()),
                    ),
            );
        }
        div()
            .id("palette-card")
            .flex()
            .flex_col()
            .gap(px(6.0))
            .w(px(640.0))
            .p(px(10.0))
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(theme.divider)
            .shadow_lg()
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(match mode {
                        PaletteMode::Commands => "Command Palette",
                        PaletteMode::Notes => "Quick Note Switcher",
                    }),
            )
            .child(self.palette_input.clone())
            .child(list)
            .into_any_element()
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut list = div()
            .id("plugin-list")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .max_h(px(440.0))
            .overflow_y_scroll()
            .p(px(4.0));
        if self.session.plugins().plugins.is_empty() {
            list = list.child(
                div()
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
                .flex()
                .flex_col()
                .gap(px(3.0))
                .p(px(8.0))
                .rounded(px(RADIUS_M))
                .bg(if index == self.plugin_selection {
                    theme.selected
                } else {
                    theme.background
                })
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALL))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(format!("{} {}", plugin.name, plugin.version)),
                        )
                        .child(
                            div()
                                .px(px(4.0))
                                .rounded(px(RADIUS_S))
                                .bg(theme.panel)
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.muted)
                                .child(plugin.tier.label()),
                        )
                        .child(div().flex_1())
                        .child(self.action_button(
                            SharedString::from(format!("plugin-toggle-{}", id.as_str())),
                            if enabled { "Disable" } else { "Enable" },
                            cx.listener(move |this, _event, _window, cx| {
                                this.toggle_plugin(id.clone(), toggle, cx);
                            }),
                        )),
                )
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(plugin.id.as_str().to_owned()),
                );
            if let Some(description) = &plugin.description {
                row = row.child(
                    div()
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
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.accent)
                        .child(format!("capabilities: {caps}")),
                );
            }
            for detail in &plugin.details {
                row = row.child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(detail.clone()),
                );
            }
            for diagnostic in &plugin.diagnostics {
                row = row.child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.danger)
                        .child(diagnostic.clone()),
                );
            }
            list = list.child(row);
        }
        let mut diagnostics = div().flex().flex_col().gap(px(2.0));
        for diagnostic in &self.session.plugins().diagnostics {
            diagnostics = diagnostics.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone()),
            );
        }
        for diagnostic in &self.plugin_diagnostics {
            diagnostics = diagnostics.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone()),
            );
        }
        for diagnostic in &self.watcher_diagnostics {
            diagnostics = diagnostics.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone()),
            );
        }
        div()
            .id("settings-card")
            .track_focus(&self.settings_focus)
            .key_context("Settings")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(720.0))
            .p(px(16.0))
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(theme.divider)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Plugins & Settings"),
                    )
                    .child(self.action_button(
                        "settings-close",
                        "Close",
                        cx.listener(Self::close_settings_clicked),
                    )),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(
                        "Declarative themes, keymaps, snippets, and sandboxed WebAssembly plugins. \
                     Enabling a plugin grants the capabilities listed on its card.",
                    ),
            )
            .child(list)
            .child(diagnostics)
            .into_any_element()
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
        div()
            .id("conflict-card")
            .track_focus(&self.conflict_focus)
            .key_context("Conflict")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w(px(560.0))
            .p(px(18.0))
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(theme.danger)
            .shadow_lg()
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
                    .gap(px(8.0))
                    .child(self.action_button(
                        "conflict-reload",
                        reload_label,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::ReloadDisk, cx);
                        }),
                    ))
                    .child(self.action_button(
                        "conflict-keep",
                        keep_label,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::KeepLocal, cx);
                        }),
                    ))
                    .child(self.action_button(
                        "conflict-copy",
                        "Save conflict copy (Ctrl+3)",
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::SaveCopy, cx);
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
        div()
            .id("confirm-unsaved-card")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w(px(520.0))
            .p(px(18.0))
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(theme.divider)
            .shadow_lg()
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
                    .child(self.action_button(
                        "unsaved-cancel",
                        "Cancel",
                        cx.listener(Self::confirm_unsaved_cancel),
                    ))
                    .child(self.action_button(
                        "unsaved-discard",
                        "Discard",
                        cx.listener(Self::confirm_unsaved_discard),
                    ))
                    .child(self.action_button(
                        "unsaved-save",
                        "Save",
                        cx.listener(Self::confirm_unsaved_save),
                    )),
            )
            .into_any_element()
    }

    fn render_dialog(&self, mode: &DialogMode, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let (title, prompt) = match mode {
            DialogMode::NewNote => (
                "New note",
                "Path relative to the vault (for example notes/idea.md)",
            ),
            DialogMode::Rename(_) => ("Rename note", "New file stem for the active note"),
        };
        div()
            .id("dialog-card")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(480.0))
            .p(px(18.0))
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(theme.divider)
            .shadow_lg()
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
            .child(self.dialog_input.clone())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(self.action_button(
                        "dialog-cancel",
                        "Cancel",
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.action_button(
                        "dialog-confirm",
                        match mode {
                            DialogMode::NewNote => "Create",
                            DialogMode::Rename(_) => "Rename",
                        },
                        cx.listener(Self::confirm_dialog_clicked),
                    )),
            )
            .into_any_element()
    }

    fn render_create_link(&self, target: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .id("create-link-card")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(480.0))
            .p(px(18.0))
            .rounded_lg()
            .bg(theme.background)
            .border_1()
            .border_color(theme.divider)
            .shadow_lg()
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
                    .child(self.action_button(
                        "create-link-cancel",
                        "Cancel",
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.action_button(
                        "create-link-confirm",
                        "Create note",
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
        self.refresh_link_completions(cx);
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
            .on_action(cx.listener(Self::accept_link))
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
            .on_action(cx.listener(Self::file_tree_open));

        if self.session.vault().is_none() {
            root = root
                .items_center()
                .justify_center()
                .child(self.render_welcome(cx));
        } else {
            root = root
                .child(self.render_toolbar(cx))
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
                    .bg(rgba(0x0000_00b0))
                    .child(div().text_color(theme.foreground).child("Opening vault…")),
            );
        }

        root.child(self.render_overlay(cx))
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

/// Maximum bytes scanned backwards for an open `[[wikilink`.
///
/// Real link targets are short; bounding the scan keeps cursor and frame work
/// independent of document size.
const LINK_QUERY_LOOKBACK: usize = 256;

/// Extracts the active `[[query` slice immediately before `cursor`.
fn extract_pending_link_query(content: &str, cursor: usize) -> Option<(&str, usize)> {
    let before = content.get(..cursor)?;
    let mut window_start = before.len().saturating_sub(LINK_QUERY_LOOKBACK);
    while window_start > 0 && !before.is_char_boundary(window_start) {
        window_start = window_start.saturating_sub(1);
    }
    let window = before.get(window_start..)?;
    let offset = window.rfind("[[")?;
    let start = window_start.saturating_add(offset);
    let between = window.get(offset.saturating_add(2)..)?;
    if between.contains(']') || between.contains('\n') {
        return None;
    }
    Some((between, start))
}

/// Scores a fuzzy subsequence match without heap allocations; higher is better
/// and `None` means no match.
fn fuzzy_score(needle: &str, haystack: &str) -> Option<u32> {
    let needle = needle.trim();
    if needle.is_empty() {
        return Some(0);
    }
    let mut score = 0_u32;
    let mut haystack_chars = haystack.chars().flat_map(char::to_lowercase).enumerate();
    let mut last_match: Option<usize> = None;
    let mut matched = 0_u32;
    for needle_char in needle.chars().flat_map(char::to_lowercase) {
        let mut found: Option<usize> = None;
        for (index, haystack_char) in haystack_chars.by_ref() {
            if haystack_char == needle_char {
                found = Some(index);
                break;
            }
        }
        let index = found?;
        score = score.saturating_add(10);
        if last_match.is_some_and(|last| last.saturating_add(1) == index) {
            score = score.saturating_add(8);
        }
        if index == 0 {
            score = score.saturating_add(20);
        }
        last_match = Some(index);
        matched = matched.saturating_add(1);
    }
    Some(score.saturating_add(matched))
}

/// Decorates each matching palette entry with its fuzzy score once, sorts by
/// score descending (then title ascending), and strips the scores.
fn rank_command_entries(query: &str, entries: Vec<PaletteEntry>) -> Vec<PaletteEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return entries;
    }
    let mut scored: Vec<(u32, PaletteEntry)> = entries
        .into_iter()
        .filter_map(|entry| {
            let title_score = fuzzy_score(trimmed, &entry.title);
            let detail_score = fuzzy_score(trimmed, &entry.detail);
            let best = match (title_score, detail_score) {
                (Some(title), Some(detail)) => title.saturating_add(4).max(detail),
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
            .cmp(&left.0)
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

/// Returns the focus target that keeps an open overlay keyboard-modal.
fn overlay_focus_target(overlay: &Overlay) -> Option<FocusTarget> {
    match overlay {
        Overlay::None => None,
        Overlay::Welcome => Some(FocusTarget::Welcome),
        Overlay::Palette(_) => Some(FocusTarget::Palette),
        Overlay::Settings => Some(FocusTarget::Settings),
        Overlay::Conflict => Some(FocusTarget::Conflict),
        Overlay::ConfirmUnsaved(_) => Some(FocusTarget::ConfirmUnsaved),
        Overlay::Dialog(_) => Some(FocusTarget::Dialog),
        Overlay::CreateLink(_) => Some(FocusTarget::Workspace),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use painit_core::{PluginId, SplitAxis, ViewMode, Workspace};

    use super::{
        CoreCommand, DialogMode, FocusTarget, IndexCacheKey, LINK_QUERY_LOOKBACK, NoteId, Overlay,
        PaletteAction, PaletteCacheKey, PaletteEntry, PaletteMode, SearchCacheKey, VaultCacheKey,
        collect_preview_notes, extract_pending_link_query, focus_target_for_view, fuzzy_score,
        overlay_focus_target, plugin_panel_epoch_matches, prune_plugin_input_maps,
        rank_command_entries, resolve_file_selection,
    };

    #[test]
    fn fuzzy_matching_prefers_prefix_and_consecutive_runs() {
        assert!(fuzzy_score("sv", "Save Note").is_some());
        let prefix = fuzzy_score("save", "Save Note").unwrap_or(0);
        let scattered = fuzzy_score("save", "Something about a very exciting note").unwrap_or(0);
        assert!(prefix > scattered);
        assert!(fuzzy_score("zzz", "Save Note").is_none());
        assert!(fuzzy_score("", "anything").is_some());
        assert!(fuzzy_score("ü", "Überblick").is_some());
    }

    #[test]
    fn command_ranking_scores_detail_matches_and_sorts_deterministically() {
        let entries = vec![
            PaletteEntry {
                title: "View: Toggle preview".to_owned(),
                detail: "Ctrl+E".to_owned(),
                action: PaletteAction::Core(CoreCommand::TogglePreview),
            },
            PaletteEntry {
                title: "Note: Save".to_owned(),
                detail: "Ctrl+S".to_owned(),
                action: PaletteAction::Core(CoreCommand::SaveNote),
            },
            PaletteEntry {
                title: "Pane: Split down".to_owned(),
                detail: "Ctrl+Shift+\\".to_owned(),
                action: PaletteAction::Core(CoreCommand::SplitDown),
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
    fn pending_link_query_handles_multibyte_cjk_and_emoji_offsets() {
        let cjk = "笔记 [[项目计划";
        assert_eq!(
            extract_pending_link_query(cjk, cjk.len()),
            Some(("项目计划", "笔记 ".len()))
        );

        let emoji = "📝🚀 [[note✨";
        assert_eq!(
            extract_pending_link_query(emoji, emoji.len()),
            Some(("note✨", "📝🚀 ".len()))
        );

        // Mid-character byte index must safely return None rather than panicking.
        assert_eq!(extract_pending_link_query(emoji, 1), None);
        assert_eq!(extract_pending_link_query("[[done]] ", 9), None);
        assert_eq!(extract_pending_link_query("[[line\nbreak", 12), None);
    }

    #[test]
    fn pending_link_query_ignores_brackets_outside_the_lookback_window() {
        let mut content = "[[stale".to_owned();
        content.push_str(&"x".repeat(LINK_QUERY_LOOKBACK));
        assert_eq!(
            extract_pending_link_query(&content, content.len()),
            None,
            "an unterminated link prefix far from the cursor must not trigger completions"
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
    fn core_commands_expose_labels_and_shortcuts() {
        for command in CoreCommand::ALL {
            assert_ne!(command.label(), "");
            assert_ne!(command.detail(), "");
        }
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
    }
}
