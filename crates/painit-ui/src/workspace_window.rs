//! Secondary workspace windows: full tabbed workspaces beside the main window.
//!
//! Each secondary window owns a [`Workspace`] layout (tabs and split panes)
//! tracked by the main [`WorkspaceView`], while note drafts, saving, conflicts,
//! and external reloads stay shared through the main session. Tabs can be moved
//! between the main window and every secondary window. Only Markdown notes open
//! here; canvas, Bases, PDF, and slide views stay in the main window.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, HighlightStyle,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, StyledText, Subscription, WeakEntity,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use painit_core::{
    ContentDigest, CursorPosition, NoteId, PaneId, SplitAxis, TabDirection, TabId, ViewMode,
    WindowGeometry,
};

use crate::preview::{
    EmbedResolver, LinkHandler, ParsedMarkdown, parse_note, render_parsed_markdown_scaled,
    render_parsed_markdown_with,
};
use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent, TextAreaHistory};
use crate::theme::{
    FONT_UI_SMALL, FONT_UI_SMALLER, HEADER_HEIGHT, LINE_HEIGHT_NORMAL, RADIUS_L, RADIUS_M,
    RADIUS_S, TAB_HEIGHT, TAB_MAX_WIDTH, TAB_MIN_WIDTH, Theme,
};
use crate::workspace_view::{
    ActualSize, CloseOverlay, CloseTab, CloseWorkspaceWindow, EditorOptions, FocusNext,
    FocusPrevious, NextTab, PaletteDown, PaletteUp, PreviousTab, QuickSwitch, SaveNote, SplitDown,
    SplitRight, ToggleAlwaysOnTop, TogglePreview, WindowFlag, WorkspaceView, ZoomIn, ZoomOut,
    clamp_context_menu_position, single_line_input_colors,
};

mod render;

#[cfg(test)]
mod tests;

/// Default inner size of a secondary workspace window in logical pixels.
pub const WORKSPACE_WINDOW_SIZE: (f32, f32) = (1024.0, 800.0);

/// Initial placement and window flags for a secondary workspace window.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct WorkspaceWindowPlacement {
    /// Restored desktop geometry, or `None` to center the window.
    pub(crate) geometry: Option<WindowGeometry>,
    /// Whether the restored window was maximized.
    pub(crate) maximized: bool,
    /// Whether the window stays above other windows.
    pub(crate) always_on_top: bool,
    /// Vault zoom level applied before the first frame.
    pub(crate) zoom: f32,
}

/// Width of the secondary window tab context menu.
const WINDOW_MENU_WIDTH: f32 = 224.0;

/// Whether a note's shared draft has unsaved edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirtyFlag {
    /// The draft matches the saved note.
    Clean,
    /// The draft has unsaved edits.
    Modified,
}

impl From<bool> for DirtyFlag {
    fn from(modified: bool) -> Self {
        if modified {
            Self::Modified
        } else {
            Self::Clean
        }
    }
}

/// Outcome of saving a note through the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PopoutSaveOutcome {
    /// The note was written to disk.
    Saved,
    /// The note changed or was removed on disk.
    Conflict(String),
    /// The write failed for another reason.
    Error(String),
}

/// Theme and editor settings shared by the main editor and every secondary window.
#[derive(Clone)]
pub(crate) struct PopoutEditorConfig {
    /// Active theme.
    pub(crate) theme: Theme,
    /// Base body font size in logical pixels.
    pub(crate) base_font_size: f32,
    /// Editor options from `.painit/app.json`.
    pub(crate) options: EditorOptions,
    /// Vault-backed resolver for Live Preview embeds.
    pub(crate) embed_source: Option<Rc<dyn EmbedResolver>>,
    /// Active spellchecker, when spellcheck is on.
    pub(crate) spellcheck: Option<Arc<painit_core::spellcheck::SpellChecker>>,
    /// Reads the clipboard formats GPUI does not expose.
    pub(crate) clipboard: Option<Arc<dyn Fn() -> crate::backend::NativeClipboard + Send + Sync>>,
}

impl std::fmt::Debug for PopoutEditorConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PopoutEditorConfig")
            .field("base_font_size", &self.base_font_size)
            .field("options", &self.options)
            .field("has_embed_source", &self.embed_source.is_some())
            .field("has_spellcheck", &self.spellcheck.is_some())
            .field("has_clipboard", &self.clipboard.is_some())
            .finish_non_exhaustive()
    }
}

/// One tab row in a secondary window's layout snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowTabState {
    /// Tab identifier local to the window workspace.
    pub(crate) id: TabId,
    /// Note shown by the tab.
    pub(crate) note: NoteId,
    /// Current display title.
    pub(crate) title: String,
    /// Whether the shared draft has unsaved edits.
    pub(crate) dirty: bool,
    /// Source or preview presentation.
    pub(crate) view: ViewMode,
}

/// One leaf pane in a secondary window's layout snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowPaneState {
    /// Pane identifier.
    pub(crate) id: PaneId,
    /// Tabs in display order.
    pub(crate) tabs: Vec<WindowTabState>,
    /// Active tab identifier.
    pub(crate) active: Option<TabId>,
    /// Note of the active tab.
    pub(crate) active_note: Option<NoteId>,
    /// Title of the active tab.
    pub(crate) active_title: String,
    /// Shared draft body of the active tab.
    pub(crate) active_content: Option<String>,
    /// Whether the active note has unsaved edits.
    pub(crate) active_dirty: bool,
    /// Presentation of the active tab.
    pub(crate) active_view: ViewMode,
}

/// Layout tree snapshot rendered by a secondary window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WindowLayoutState {
    /// One leaf pane.
    Leaf(WindowPaneState),
    /// Two panes split horizontally or vertically.
    Split {
        /// Split direction.
        direction: SplitAxis,
        /// First pane fraction in basis points.
        ratio_basis_points: u16,
        /// First subtree.
        first: Box<WindowLayoutState>,
        /// Second subtree.
        second: Box<WindowLayoutState>,
    },
}

impl WindowLayoutState {
    fn find_pane(&self, id: PaneId) -> Option<&WindowPaneState> {
        match self {
            Self::Leaf(pane) => (pane.id == id).then_some(pane),
            Self::Split { first, second, .. } => {
                first.find_pane(id).or_else(|| second.find_pane(id))
            }
        }
    }

    fn collect_tabs<'a>(&'a self, out: &mut Vec<&'a WindowTabState>) {
        match self {
            Self::Leaf(pane) => out.extend(pane.tabs.iter()),
            Self::Split { first, second, .. } => {
                first.collect_tabs(out);
                second.collect_tabs(out);
            }
        }
    }

    fn active_tab(&self, focused: PaneId) -> Option<&WindowTabState> {
        let pane = self.find_pane(focused)?;
        let active = pane.active?;
        pane.tabs.iter().find(|tab| tab.id == active)
    }

    fn collect_pane_ids(&self, out: &mut HashSet<PaneId>) {
        match self {
            Self::Leaf(pane) => {
                let _inserted = out.insert(pane.id);
            }
            Self::Split { first, second, .. } => {
                first.collect_pane_ids(out);
                second.collect_pane_ids(out);
            }
        }
    }
}

/// Where a tab can be moved from a secondary window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowMoveTarget {
    /// The main application window.
    Main,
    /// Another secondary window identified by its key.
    Secondary(u64),
}

/// Menu entry describing one other window a tab can move to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowTargetChoice {
    /// Destination window.
    pub(crate) target: WindowMoveTarget,
    /// Human-readable menu label.
    pub(crate) label: String,
}

/// Complete state snapshot pushed from the main workspace to a secondary window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceWindowState {
    /// Stable key assigned by the main window.
    pub(crate) key: u64,
    /// Window or active-tab title.
    pub(crate) title: String,
    /// Focused leaf pane.
    pub(crate) focused_pane: PaneId,
    /// Split-pane layout root.
    pub(crate) root: WindowLayoutState,
    /// Other windows a tab can move to.
    pub(crate) move_targets: Vec<WindowTargetChoice>,
    /// Dirty notes in this window that no other window shows.
    pub(crate) closing_unsaved: Vec<NoteId>,
}

impl WorkspaceWindowState {
    /// Returns a leaf pane by identifier.
    #[cfg(test)]
    pub(crate) fn pane(&self, id: PaneId) -> Option<&WindowPaneState> {
        self.root.find_pane(id)
    }

    /// Returns the focused leaf pane.
    pub(crate) fn focused_pane(&self) -> Option<&WindowPaneState> {
        self.root.find_pane(self.focused_pane)
    }

    /// Returns every tab in pane-tree order.
    pub(crate) fn tabs(&self) -> Vec<&WindowTabState> {
        let mut tabs = Vec::new();
        self.root.collect_tabs(&mut tabs);
        tabs
    }

    /// Returns the active tab of the focused pane.
    pub(crate) fn focused_tab(&self) -> Option<&WindowTabState> {
        self.root.active_tab(self.focused_pane)
    }

    /// Returns the notes currently open in this window, in tab order.
    #[cfg(test)]
    pub(crate) fn open_notes(&self) -> Vec<NoteId> {
        let mut notes = Vec::new();
        for tab in self.tabs() {
            if !notes.iter().any(|note| note == &tab.note) {
                notes.push(tab.note.clone());
            }
        }
        notes
    }

    /// Returns whether any tab has unsaved edits.
    #[cfg(test)]
    pub(crate) fn has_dirty_tabs(&self) -> bool {
        self.tabs().iter().any(|tab| tab.dirty)
    }

    /// Updates the text of every pane showing `note`.
    fn set_local_content(&mut self, note: &NoteId, content: &str) {
        self.root.set_content(note, content);
    }

    /// Marks every tab showing `note` with the given dirty flag.
    fn set_local_dirty(&mut self, note: &NoteId, dirty: DirtyFlag) {
        self.root.set_dirty(note, dirty);
    }
}

impl WindowLayoutState {
    fn set_content(&mut self, note: &NoteId, content: &str) {
        match self {
            Self::Leaf(pane) => {
                if pane.active_note.as_ref() == Some(note) {
                    pane.active_content = Some(content.to_owned());
                }
            }
            Self::Split { first, second, .. } => {
                first.set_content(note, content);
                second.set_content(note, content);
            }
        }
    }

    fn set_dirty(&mut self, note: &NoteId, dirty: DirtyFlag) {
        let modified = dirty == DirtyFlag::Modified;
        match self {
            Self::Leaf(pane) => {
                for tab in &mut pane.tabs {
                    if &tab.note == note {
                        tab.dirty = modified;
                    }
                }
                if pane.active_note.as_ref() == Some(note) {
                    pane.active_dirty = modified;
                }
            }
            Self::Split { first, second, .. } => {
                first.set_dirty(note, dirty);
                second.set_dirty(note, dirty);
            }
        }
    }
}

/// One keyboard-selectable row in the secondary window note switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowSwitcherRow {
    /// Note opened by the row.
    pub(crate) note: NoteId,
    /// Display title.
    pub(crate) title: String,
    /// Vault-relative path shown as detail.
    pub(crate) path: String,
    /// Matched character ranges in the title.
    pub(crate) ranges: Vec<Range<usize>>,
}

/// Outcome of closing a tab inside a secondary window.
pub(crate) enum WindowTabCloseOutcome {
    /// The tab was removed; `window_closed` is true when the window is now empty.
    Closed {
        /// Whether the window has no tabs left and should close.
        window_closed: bool,
    },
    /// The tab has unsaved edits and is the last open copy; ask first.
    NeedsConfirmation,
}

/// Outcome of moving a tab from a secondary window to another window.
pub(crate) enum WindowMoveOutcome {
    /// The tab moved; `source_closed` is true when the source window is now empty.
    Moved {
        /// Whether the source window should close.
        source_closed: bool,
    },
}

/// Modal prompt shown inside a secondary window.
#[derive(Debug, Clone, PartialEq, Eq)]
enum WindowPrompt {
    /// Save, discard, or cancel before closing a dirty tab.
    CloseTab {
        /// Tab identifier.
        tab: TabId,
        /// Note shown by the tab.
        note: NoteId,
    },
    /// Save, discard, or cancel before closing the window.
    CloseWindow {
        /// Dirty notes that would lose their only open copy.
        notes: Vec<NoteId>,
    },
}

/// Context menu opened from a tab in a secondary window.
#[derive(Debug, Clone)]
struct WindowTabMenu {
    tab: TabId,
    note: NoteId,
    position: gpui::Point<gpui::Pixels>,
}

/// Visual tone for buttons in secondary-window prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowButton {
    Primary,
    Secondary,
    Danger,
}

/// Visual tone for a secondary window context-menu row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowMenuItemTone {
    Normal,
    Danger,
}

/// One secondary workspace window view.
pub struct WorkspaceWindowView {
    key: u64,
    workspace: WeakEntity<WorkspaceView>,
    focus_handle: FocusHandle,
    pub(crate) editor: Entity<TextArea>,
    editor_generation: u64,
    loaded_note: Option<NoteId>,
    loaded_tab: Option<TabId>,
    /// Undo history of the notes this window showed before, with the digest of
    /// the text it belongs to.
    histories: HashMap<NoteId, (ContentDigest, TextAreaHistory)>,
    picker_input: Entity<TextArea>,
    picker_open: bool,
    picker_selection: usize,
    picker_rows: Vec<WindowSwitcherRow>,
    menu: Option<WindowTabMenu>,
    prompt: Option<WindowPrompt>,
    state: WorkspaceWindowState,
    theme: Theme,
    base_font_size: f32,
    options: EditorOptions,
    embed_source: Option<Rc<dyn EmbedResolver>>,
    preview_cache: RefCell<PreviewParseCache>,
    status: String,
    window_title: String,
    focus_editor_pending: bool,
    always_on_top: bool,
    _subscription: Subscription,
    _picker_subscription: Subscription,
    #[allow(
        dead_code,
        reason = "holds the window activation observer subscription for the view lifetime"
    )]
    activation_subscription: Option<Subscription>,
    #[allow(
        dead_code,
        reason = "holds the window geometry observer subscription for the view lifetime"
    )]
    bounds_subscription: Option<Subscription>,
}

/// One pane's parsed preview, with the note and content it belongs to.
struct CachedPreview {
    note: NoteId,
    digest: ContentDigest,
    transformed: bool,
    parsed: ParsedMarkdown,
}

/// Parsed previews for every visible pane of a secondary window.
#[derive(Default)]
struct PreviewParseCache {
    entries: HashMap<PaneId, CachedPreview>,
}

impl PreviewParseCache {
    #[cfg(test)]
    fn parsed(
        &self,
        pane: PaneId,
        note: &NoteId,
        digest: ContentDigest,
    ) -> Option<&ParsedMarkdown> {
        self.parsed_matching(pane, note, digest, None)
    }

    fn parsed_matching(
        &self,
        pane: PaneId,
        note: &NoteId,
        digest: ContentDigest,
        transformed: Option<bool>,
    ) -> Option<&ParsedMarkdown> {
        self.entries
            .get(&pane)
            .filter(|entry| {
                &entry.note == note
                    && entry.digest == digest
                    && transformed.is_none_or(|expected| entry.transformed == expected)
            })
            .map(|entry| &entry.parsed)
    }

    #[cfg(test)]
    fn store(&mut self, pane: PaneId, note: NoteId, digest: ContentDigest, parsed: ParsedMarkdown) {
        self.store_matching(pane, note, digest, parsed, false);
    }

    fn store_matching(
        &mut self,
        pane: PaneId,
        note: NoteId,
        digest: ContentDigest,
        parsed: ParsedMarkdown,
        transformed: bool,
    ) {
        self.entries.insert(
            pane,
            CachedPreview {
                note,
                digest,
                transformed,
                parsed,
            },
        );
    }

    fn forget_note(&mut self, note: &NoteId) {
        self.entries.retain(|_, entry| &entry.note != note);
    }

    fn retain_panes(&mut self, live: &HashSet<PaneId>) {
        self.entries.retain(|pane, _| live.contains(pane));
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

fn prune_preview_cache(cache: &mut PreviewParseCache, root: &WindowLayoutState) {
    let mut live = HashSet::new();
    root.collect_pane_ids(&mut live);
    cache.retain_panes(&live);
}

impl std::fmt::Debug for WorkspaceWindowView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkspaceWindowView")
            .field("key", &self.key)
            .field("title", &self.state.title)
            .field("tabs", &self.state.tabs().len())
            .finish_non_exhaustive()
    }
}

impl Focusable for WorkspaceWindowView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WorkspaceWindowView {
    /// Creates a secondary window view over the shared workspace session.
    pub(crate) fn new(
        cx: &mut Context<Self>,
        state: WorkspaceWindowState,
        config: PopoutEditorConfig,
        workspace: WeakEntity<WorkspaceView>,
        always_on_top: WindowFlag,
    ) -> Self {
        let key = state.key;
        let colors = TextAreaColors::from_theme(&config.theme);
        let input_colors = single_line_input_colors(&config.theme);
        let theme = config.theme;
        let base = config.base_font_size;
        let options = config.options.clone();
        let editor_options = options.clone();
        let embed_source = config.embed_source.clone();
        let clipboard = config.clipboard;
        let initial_content = state
            .focused_pane()
            .and_then(|pane| pane.active_content.clone())
            .unwrap_or_default();
        let editor = cx.new(move |cx| {
            let mut area = TextArea::new(cx, InputMode::MultiLine, "", colors);
            area.set_key_context("WindowEditor");
            area.set_a11y_label("Note editor");
            area.set_theme(theme, cx);
            editor_options.apply(&mut area, cx);
            area.set_font_metrics(px(base), px(base * LINE_HEIGHT_NORMAL), cx);
            area.set_embed_source(embed_source, cx);
            if let Some(reader) = clipboard {
                area.set_clipboard_reader(reader);
            }
            area.load_content_with_generation(initial_content, 1, cx);
            area
        });
        let subscription = cx.subscribe(
            &editor,
            |this: &mut Self, _editor, event: &TextAreaEvent, cx| this.on_editor_event(event, cx),
        );
        let picker_input = cx.new(|cx| {
            let mut area = TextArea::new(cx, InputMode::SingleLine, "Search notes…", input_colors);
            area.set_key_context("WindowPicker");
            area.set_a11y_label("Search notes");
            area
        });
        let picker_subscription = cx.subscribe(
            &picker_input,
            |this: &mut Self, _input, event: &TextAreaEvent, cx| this.on_picker_event(event, cx),
        );
        let focused_tab = state.focused_pane().and_then(|pane| pane.active);
        let focused_note = state
            .focused_pane()
            .and_then(|pane| pane.active_note.clone());
        let dirty = state.focused_pane().is_some_and(|pane| pane.active_dirty);
        Self {
            key,
            workspace,
            focus_handle: cx.focus_handle(),
            editor,
            editor_generation: 1,
            loaded_note: focused_note,
            loaded_tab: focused_tab,
            histories: HashMap::new(),
            picker_input,
            picker_open: false,
            picker_selection: 0,
            picker_rows: Vec::new(),
            menu: None,
            prompt: None,
            state,
            theme,
            base_font_size: base,
            options,
            embed_source: config.embed_source,
            preview_cache: RefCell::new(PreviewParseCache::default()),
            status: if dirty {
                "Unsaved changes".to_owned()
            } else {
                "Ready".to_owned()
            },
            window_title: String::new(),
            focus_editor_pending: false,
            always_on_top: always_on_top.is_on(),
            _subscription: subscription,
            _picker_subscription: picker_subscription,
            activation_subscription: None,
            bounds_subscription: None,
        }
    }

    /// Applies theme, editor options, font metrics, and embeds.
    pub(crate) fn apply_editor_config(
        &mut self,
        config: PopoutEditorConfig,
        cx: &mut Context<Self>,
    ) {
        let theme = config.theme;
        let base = config.base_font_size;
        let colors = TextAreaColors::from_theme(&theme);
        let input_colors = single_line_input_colors(&theme);
        let options = config.options;
        let embed_source = config.embed_source.clone();
        let spellcheck = config.spellcheck.clone();
        let clipboard = config.clipboard;
        self.theme = theme;
        self.base_font_size = base;
        self.options = options.clone();
        self.embed_source = config.embed_source;
        self.editor.update(cx, |area, cx| {
            area.set_colors(colors, cx);
            area.set_theme(theme, cx);
            options.apply(area, cx);
            area.set_font_metrics(px(base), px(base * LINE_HEIGHT_NORMAL), cx);
            area.set_embed_source(embed_source, cx);
            area.set_spellcheck(spellcheck.clone(), cx);
            if spellcheck.is_some() {
                area.invalidate_spellcheck(cx);
            }
            if let Some(reader) = clipboard {
                area.set_clipboard_reader(reader);
            }
        });
        self.picker_input.update(cx, |area, cx| {
            area.set_colors(input_colors, cx);
        });
        self.preview_cache.borrow_mut().clear();
        cx.notify();
    }

    /// Applies a state snapshot pushed by the main window.
    pub(crate) fn apply_state(&mut self, state: WorkspaceWindowState, cx: &mut Context<Self>) {
        let was_dirty = self
            .state
            .focused_pane()
            .is_some_and(|pane| pane.active_dirty);
        let is_dirty = state.focused_pane().is_some_and(|pane| pane.active_dirty);
        let previous_tab = self.loaded_tab;
        let previous_note = self.loaded_note.clone();
        let active = state.focused_pane().map(|pane| {
            (
                pane.active,
                pane.active_note.clone(),
                pane.active_content.clone().unwrap_or_default(),
            )
        });
        let next_tab = active.as_ref().and_then(|(tab, _, _)| *tab);
        let next_note = active.as_ref().and_then(|(_, note, _)| note.clone());
        let next_content = active
            .as_ref()
            .map_or_else(String::new, |(_, _, content)| content.clone());
        self.state = state;
        self.prune_preview_cache();
        if self.prompt.is_none() {
            self.status = status_after_state(&self.status, was_dirty, is_dirty);
        }
        let tab_changed = previous_tab != next_tab || previous_note != next_note;
        if tab_changed {
            if let Some(outgoing) = previous_note {
                let (digest, history) = self.editor.update(cx, |editor, _cx| {
                    let digest = ContentDigest::of(editor.content().as_bytes());
                    (digest, editor.take_history())
                });
                if history.is_empty() {
                    self.histories.remove(&outgoing);
                } else {
                    self.histories.insert(outgoing, (digest, history));
                }
            }
            self.loaded_tab = next_tab;
            self.loaded_note = next_note.clone();
            self.editor_generation = self.editor_generation.wrapping_add(1);
            let generation = self.editor_generation;
            let history = next_note
                .as_ref()
                .and_then(|note| self.histories.remove(note))
                .filter(|(digest, _)| *digest == ContentDigest::of(next_content.as_bytes()))
                .map(|(_, history)| history);
            self.editor.update(cx, |editor, cx| {
                editor.load_content_with_generation(next_content, generation, cx);
                if let Some(history) = history {
                    editor.restore_history(history);
                }
            });
        } else if self.editor.read(cx).content() != next_content {
            self.editor_generation = self.editor_generation.wrapping_add(1);
            let generation = self.editor_generation;
            self.editor.update(cx, |editor, cx| {
                editor.sync_content(&next_content, generation, cx);
            });
        }
        self.menu = None;
        cx.notify();
    }

    /// Drops cached preview parses for `note` so the next frame uses its new
    /// plugin-transformed Markdown.
    pub(crate) fn forget_preview_note(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        self.preview_cache.borrow_mut().forget_note(note);
        cx.notify();
    }

    /// Shows `message` in the secondary window's status line.
    pub(crate) fn set_status(&mut self, message: String, cx: &mut Context<Self>) {
        self.status = message;
        cx.notify();
    }

    fn prune_preview_cache(&self) {
        prune_preview_cache(&mut self.preview_cache.borrow_mut(), &self.state.root);
    }

    /// The text every pane of this window holds, in layout order.
    #[cfg(test)]
    pub(crate) fn pane_contents(&self) -> Vec<String> {
        let mut ids = HashSet::new();
        self.state.root.collect_pane_ids(&mut ids);
        let mut ids: Vec<PaneId> = ids.into_iter().collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| self.state.pane(id)?.active_content.clone())
            .collect()
    }

    /// Sets the note identifier tracked after a rename.
    pub(crate) fn remap_note(&mut self, old: &NoteId, new: &NoteId) {
        if self.loaded_note.as_ref() == Some(old) {
            self.loaded_note = Some(new.clone());
        }
        if let Some(history) = self.histories.remove(old) {
            self.histories.insert(new.clone(), history);
        }
    }

    /// Clears undo history for a note whose shared draft was discarded.
    pub(crate) fn discard_history(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        self.histories.remove(note);
        if self.loaded_note.as_ref() == Some(note) {
            self.editor.update(cx, |editor, _cx| {
                let _ = editor.take_history();
            });
        }
        cx.notify();
    }

    fn refresh_from_workspace(&mut self, cx: &mut Context<Self>) {
        let key = self.key;
        let workspace = self.workspace.clone();
        let state = workspace.read_with(cx, |ws, _cx| ws.window_state(key));
        if let Ok(Some(state)) = state {
            self.apply_state(state, cx);
        }
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.editor.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    fn focus_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    fn focus_editor_click(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_none() && !self.picker_open {
            self.focus_editor(window, cx);
        }
    }

    fn focus_pane_click(
        &mut self,
        pane: PaneId,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() || self.picker_open {
            return;
        }
        let key = self.key;
        let result = self
            .workspace
            .update(cx, |ws, cx| ws.window_focus_pane(key, pane, cx));
        if result.is_ok() {
            self.refresh_from_workspace(cx);
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    fn on_editor_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
        match event {
            TextAreaEvent::Changed { generation } => {
                if *generation != self.editor_generation {
                    return;
                }
                let Some(note) = self.loaded_note.clone() else {
                    return;
                };
                let content = self.editor.read(cx).content().to_owned();
                let key = self.key;
                match self.workspace.update(cx, |ws, cx| {
                    ws.window_content_changed(key, &note, content.clone(), cx)
                }) {
                    Ok(Ok(modified)) => {
                        // The main window skips this window when it pushes the
                        // edit, so other panes showing the note update here.
                        self.state.set_local_content(&note, &content);
                        self.state.set_local_dirty(&note, DirtyFlag::from(modified));
                        self.status = if modified {
                            "Unsaved changes".to_owned()
                        } else {
                            "Ready".to_owned()
                        };
                    }
                    Ok(Err(message)) => self.status = message,
                    Err(_) => {
                        self.status = "The vault workspace is no longer available".to_owned();
                    }
                }
                cx.notify();
            }
            TextAreaEvent::LinkActivated { target } => {
                if ["https://", "http://", "mailto:"]
                    .iter()
                    .any(|scheme| target.starts_with(scheme))
                {
                    cx.open_url(target);
                } else {
                    self.open_link(target.clone(), cx);
                }
            }
            TextAreaEvent::PasteImage { extension, bytes } => {
                self.paste_image(extension, bytes, cx);
            }
            TextAreaEvent::PasteFiles { paths } => {
                self.paste_files(paths, cx);
            }
            TextAreaEvent::PasteDropped => {
                crate::text_area::PASTE_DROPPED_STATUS.clone_into(&mut self.status);
                cx.notify();
            }
            TextAreaEvent::Submitted { .. }
            | TextAreaEvent::LinkHovered { .. }
            | TextAreaEvent::ContextMenuRequested { .. } => {}
        }
    }

    fn open_link(&mut self, target: String, cx: &mut Context<Self>) {
        let key = self.key;
        let result = self
            .workspace
            .update(cx, |ws, cx| ws.window_open_link(key, target, cx));
        match result {
            Ok(Ok(line)) => {
                self.refresh_from_workspace(cx);
                self.focus_editor_pending = true;
                if let Some(line) = line {
                    self.editor.update(cx, |editor, cx| {
                        editor.set_cursor_position(CursorPosition { line, column: 1 }, cx);
                    });
                }
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn paste_image(&mut self, extension: &str, bytes: &[u8], cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            return;
        }
        let Some(note) = self.loaded_note.clone() else {
            self.status = "Open a note to paste an image into".to_owned();
            cx.notify();
            return;
        };
        let result = match self.workspace.update(cx, |ws, cx| {
            ws.paste_image_embed(&note, extension, bytes, cx)
        }) {
            Ok(result) => result,
            Err(_) => Err("The vault workspace is no longer available".to_owned()),
        };
        self.apply_attachment_result(result, cx);
    }

    fn paste_files(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            return;
        }
        let Some(note) = self.loaded_note.clone() else {
            self.status = "Open a note to attach files to".to_owned();
            cx.notify();
            return;
        };
        let result = match self
            .workspace
            .update(cx, |ws, cx| ws.paste_files_embed(&note, paths, cx))
        {
            Ok(result) => result,
            Err(_) => Err("The vault workspace is no longer available".to_owned()),
        };
        self.apply_attachment_result(result, cx);
    }

    fn apply_attachment_result(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        match result {
            Ok(embeds) if !embeds.is_empty() => {
                self.editor
                    .update(cx, |editor, cx| editor.insert_text(&embeds, cx));
            }
            Ok(_) => {}
            Err(message) => self.status = format!("Could not attach: {message}"),
        }
        cx.notify();
    }

    fn on_external_paths_drop(
        &mut self,
        paths: &gpui::ExternalPaths,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() {
            return;
        }
        let paths: Vec<std::path::PathBuf> = paths.paths().to_vec();
        if !paths.is_empty() {
            self.paste_files(&paths, cx);
        }
    }

    fn on_picker_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
        match event {
            TextAreaEvent::Changed { .. } => {
                self.picker_selection = 0;
                self.refresh_picker_rows(cx);
                cx.notify();
            }
            TextAreaEvent::Submitted { .. } => self.execute_picker_selection(cx),
            TextAreaEvent::LinkActivated { .. }
            | TextAreaEvent::LinkHovered { .. }
            | TextAreaEvent::ContextMenuRequested { .. }
            | TextAreaEvent::PasteImage { .. }
            | TextAreaEvent::PasteFiles { .. }
            | TextAreaEvent::PasteDropped => {}
        }
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            return;
        }
        self.picker_open = true;
        self.picker_selection = 0;
        self.menu = None;
        self.picker_input
            .update(cx, |input, cx| input.load_content(String::new(), cx));
        self.refresh_picker_rows(cx);
        let handle = self.picker_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_open = false;
        self.picker_rows.clear();
        if self.prompt.is_none() {
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    fn refresh_picker_rows(&mut self, cx: &mut Context<Self>) {
        let key = self.key;
        let query = self.picker_input.read(cx).content().to_owned();
        let rows = self
            .workspace
            .read_with(cx, |ws, _cx| ws.window_switcher_rows(key, &query));
        self.picker_rows = rows.unwrap_or_default();
        if self.picker_selection >= self.picker_rows.len() {
            self.picker_selection = self.picker_rows.len().saturating_sub(1);
        }
    }

    fn execute_picker_selection(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.picker_rows.get(self.picker_selection).cloned() else {
            return;
        };
        self.open_note_from_picker(row.note, cx);
    }

    fn open_note_from_picker(&mut self, note: NoteId, cx: &mut Context<Self>) {
        let key = self.key;
        let result = self
            .workspace
            .update(cx, |ws, cx| ws.window_open_note(key, note, cx));
        match result {
            Ok(Ok(())) => {
                self.picker_open = false;
                self.picker_rows.clear();
                self.refresh_from_workspace(cx);
                self.focus_editor_pending = true;
                self.status = "Note opened".to_owned();
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn close_picker_click(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_picker(window, cx);
    }

    fn picker_row_click(&mut self, note: NoteId, _event: &ClickEvent, cx: &mut Context<Self>) {
        self.open_note_from_picker(note, cx);
    }

    fn save_note_for(&mut self, note: &NoteId, cx: &mut Context<Self>) -> PopoutSaveOutcome {
        if self.loaded_note.as_ref() == Some(note) {
            self.editor.update(cx, TextArea::commit_preedit);
            let content = self.editor.read(cx).content().to_owned();
            let key = self.key;
            let _ = self.workspace.update(cx, |ws, cx| {
                ws.window_content_changed(key, note, content, cx)
            });
        }
        let key = self.key;
        let outcome = self
            .workspace
            .update(cx, |ws, cx| ws.window_save_note(key, note, cx));
        match outcome {
            Ok(PopoutSaveOutcome::Saved) => {
                self.state.set_local_dirty(note, DirtyFlag::Clean);
                self.status = "Saved".to_owned();
                self.refresh_from_workspace(cx);
                PopoutSaveOutcome::Saved
            }
            Ok(outcome) => {
                if let PopoutSaveOutcome::Conflict(message) | PopoutSaveOutcome::Error(message) =
                    &outcome
                {
                    self.status = message.clone();
                }
                outcome
            }
            Err(_) => {
                let message = "The vault workspace is no longer available".to_owned();
                self.status = message.clone();
                PopoutSaveOutcome::Error(message)
            }
        }
    }

    fn save_active(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(note) = self
            .state
            .focused_pane()
            .and_then(|pane| pane.active_note.clone())
        else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return false;
        };
        let saved = matches!(self.save_note_for(&note, cx), PopoutSaveOutcome::Saved);
        cx.notify();
        saved
    }

    fn save_action(&mut self, _action: &SaveNote, _window: &mut Window, cx: &mut Context<Self>) {
        let _saved = self.save_active(cx);
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        let key = self.key;
        let result = self
            .workspace
            .update(cx, |ws, cx| ws.window_toggle_preview(key, cx));
        match result {
            Ok(Ok(())) => self.refresh_from_workspace(cx),
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn toggle_preview_action(
        &mut self,
        _: &TogglePreview,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_preview(cx);
    }

    fn split(&mut self, axis: SplitAxis, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key;
        match self
            .workspace
            .update(cx, |ws, cx| ws.window_split(key, axis, cx))
        {
            Ok(Ok(())) => {
                self.refresh_from_workspace(cx);
                self.focus_editor(window, cx);
                self.status = "Pane split".to_owned();
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn split_right_action(&mut self, _: &SplitRight, window: &mut Window, cx: &mut Context<Self>) {
        self.split(SplitAxis::Horizontal, window, cx);
    }

    fn split_down_action(&mut self, _: &SplitDown, window: &mut Window, cx: &mut Context<Self>) {
        self.split(SplitAxis::Vertical, window, cx);
    }

    fn cycle_tab(&mut self, direction: TabDirection, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key;
        let result = self
            .workspace
            .update(cx, |ws, cx| ws.window_cycle_tab(key, direction, cx));
        match result {
            Ok(Ok(())) => {
                self.refresh_from_workspace(cx);
                self.focus_editor(window, cx);
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn next_tab_action(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(TabDirection::Next, window, cx);
    }

    fn previous_tab_action(
        &mut self,
        _: &PreviousTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_tab(TabDirection::Previous, window, cx);
    }

    fn quick_switch_action(
        &mut self,
        _: &QuickSwitch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_open {
            self.close_picker(window, cx);
        } else {
            self.open_picker(window, cx);
        }
    }

    fn activate_tab(
        &mut self,
        tab: TabId,
        note: NoteId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() {
            return;
        }
        let key = self.key;
        let result = self
            .workspace
            .update(cx, |ws, cx| ws.window_activate_tab(key, tab, &note, cx));
        match result {
            Ok(Ok(())) => {
                self.refresh_from_workspace(cx);
                self.focus_editor(window, cx);
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn begin_close_tab(
        &mut self,
        tab: TabId,
        note: NoteId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() {
            return;
        }
        if self.loaded_tab == Some(tab) {
            self.editor.update(cx, TextArea::commit_preedit);
            let content = self.editor.read(cx).content().to_owned();
            let key = self.key;
            let _ = self.workspace.update(cx, |ws, cx| {
                ws.window_content_changed(key, &note, content, cx)
            });
        }
        let key = self.key;
        let outcome = self
            .workspace
            .update(cx, |ws, cx| ws.window_close_tab(key, tab, &note, cx));
        match outcome {
            Ok(Ok(WindowTabCloseOutcome::Closed { window_closed })) => {
                if window_closed {
                    self.notify_window_closed(cx);
                    window.remove_window();
                } else {
                    self.refresh_from_workspace(cx);
                    self.status = "Tab closed".to_owned();
                }
            }
            Ok(Ok(WindowTabCloseOutcome::NeedsConfirmation)) => {
                self.prompt = Some(WindowPrompt::CloseTab { tab, note });
                self.status = "Save changes before closing?".to_owned();
                self.focus_root(window, cx);
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => {
                self.status = "The vault workspace is no longer available".to_owned();
            }
        }
        cx.notify();
    }

    fn close_tab_action(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.state.focused_tab() else {
            return;
        };
        let (tab_id, note) = (tab.id, tab.note.clone());
        self.begin_close_tab(tab_id, note, window, cx);
    }

    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            return;
        }
        if self.flush_window_edits(cx) {
            self.notify_window_closed(cx);
            window.remove_window();
            return;
        }
        self.refresh_from_workspace(cx);
        let notes = self.state.closing_unsaved.clone();
        if notes.is_empty() {
            self.notify_window_closed(cx);
            window.remove_window();
        } else {
            self.prompt = Some(WindowPrompt::CloseWindow { notes });
            self.status = "Save changes before closing this window?".to_owned();
            self.focus_root(window, cx);
            cx.notify();
        }
    }

    fn close_window_action(
        &mut self,
        _: &CloseWorkspaceWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_window(window, cx);
    }

    fn close_window_click(
        &mut self,
        _event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_window(window, cx);
    }

    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.prompt.is_some() {
            return false;
        }
        if self.flush_window_edits(cx) {
            self.notify_window_closed(cx);
            return true;
        }
        self.refresh_from_workspace(cx);
        let notes = self.state.closing_unsaved.clone();
        if notes.is_empty() {
            self.notify_window_closed(cx);
            true
        } else {
            self.prompt = Some(WindowPrompt::CloseWindow { notes });
            self.status = "Save changes before closing this window?".to_owned();
            self.focus_root(window, cx);
            cx.notify();
            false
        }
    }

    fn notify_window_closed(&mut self, cx: &mut Context<Self>) {
        let key = self.key;
        let _ = self
            .workspace
            .update(cx, |ws, cx| ws.window_closed(key, cx));
    }

    fn sync_active_editor_to_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.loaded_note.clone() else {
            return;
        };
        self.editor.update(cx, TextArea::commit_preedit);
        let content = self.editor.read(cx).content().to_owned();
        let key = self.key;
        let _ = self.workspace.update(cx, |ws, cx| {
            ws.window_content_changed(key, &note, content, cx)
        });
    }

    fn watch_window_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.flush_on_focus_loss(cx);
            }
        });
        self.activation_subscription = Some(subscription);
    }

    fn watch_window_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = cx.observe_window_bounds(window, |this, window, cx| {
            let geometry = window_geometry(window);
            let maximized = WindowFlag::from(window.is_maximized());
            let key = this.key;
            let _ = this.workspace.update(cx, |ws, cx| {
                ws.window_geometry_changed(key, geometry, maximized, cx);
            });
        });
        self.bounds_subscription = Some(subscription);
    }

    fn zoom_in_action(&mut self, _: &ZoomIn, _window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, WorkspaceView::zoom_in);
    }

    fn zoom_out_action(&mut self, _: &ZoomOut, _window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, WorkspaceView::zoom_out);
    }

    fn actual_size_action(&mut self, _: &ActualSize, _window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, WorkspaceView::reset_zoom);
    }

    fn toggle_always_on_top_action(
        &mut self,
        _: &ToggleAlwaysOnTop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_always_on_top(window, cx);
    }

    fn toggle_always_on_top_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_always_on_top(window, cx);
    }

    fn toggle_always_on_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = !self.always_on_top;
        self.always_on_top = on;
        let applied = crate::zoom::set_always_on_top(window, crate::zoom::OnTop::from(on));
        let key = self.key;
        let _ = self.workspace.update(cx, |ws, cx| {
            ws.window_always_on_top_changed(key, WindowFlag::from(on), cx);
        });
        self.status = if !applied {
            "This desktop does not let a window keep itself on top".to_owned()
        } else if on {
            "Always on top".to_owned()
        } else {
            "No longer always on top".to_owned()
        };
        cx.notify();
    }

    fn flush_on_focus_loss(&mut self, cx: &mut Context<Self>) {
        self.sync_active_editor_to_workspace(cx);
        let _ = self.workspace.update(cx, |ws, cx| {
            let _clean = ws.flush_pending_edits(cx);
        });
        self.refresh_from_workspace(cx);
        cx.notify();
    }

    fn flush_window_edits(&mut self, cx: &mut Context<Self>) -> bool {
        self.sync_active_editor_to_workspace(cx);
        let mut notes = Vec::new();
        for tab in self.state.tabs() {
            if !notes.contains(&tab.note) {
                notes.push(tab.note.clone());
            }
        }
        let key = self.key;
        matches!(
            self.workspace
                .update(cx, |ws, cx| ws.window_save_notes(key, &notes, cx)),
            Ok(Ok(()))
        )
    }

    fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        let dirty = self.state.focused_tab().is_some_and(|tab| tab.dirty);
        self.status = if dirty {
            "Unsaved changes".to_owned()
        } else {
            "Ready".to_owned()
        };
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn confirm_cancel(&mut self, _event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_prompt(window, cx);
    }

    fn confirm_discard(
        &mut self,
        _event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.prompt.clone() else {
            return;
        };
        match prompt {
            WindowPrompt::CloseTab { tab, note } => {
                let key = self.key;
                let _ = self
                    .workspace
                    .update(cx, |ws, cx| ws.window_discard_note(key, &note, cx));
                self.discard_history(&note, cx);
                let outcome = self
                    .workspace
                    .update(cx, |ws, cx| ws.window_close_tab_force(key, tab, &note, cx));
                self.prompt = None;
                match outcome {
                    Ok(Ok(true)) => {
                        self.notify_window_closed(cx);
                        window.remove_window();
                    }
                    Ok(Ok(false)) => {
                        self.refresh_from_workspace(cx);
                        self.status = "Discarded changes and closed tab".to_owned();
                    }
                    Ok(Err(message)) => self.status = message,
                    Err(_) => {
                        self.status = "The vault workspace is no longer available".to_owned();
                    }
                }
            }
            WindowPrompt::CloseWindow { notes } => {
                let key = self.key;
                let _ = self
                    .workspace
                    .update(cx, |ws, cx| ws.window_discard_notes(key, &notes, cx));
                for note in &notes {
                    self.discard_history(note, cx);
                }
                self.prompt = None;
                self.notify_window_closed(cx);
                window.remove_window();
            }
        }
        cx.notify();
    }

    fn confirm_save(&mut self, _event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.prompt.clone() else {
            return;
        };
        match prompt {
            WindowPrompt::CloseTab { tab, note } => {
                let outcome = self.save_note_for(&note, cx);
                self.prompt = None;
                match outcome {
                    PopoutSaveOutcome::Saved => {
                        let key = self.key;
                        let outcome = self
                            .workspace
                            .update(cx, |ws, cx| ws.window_close_tab_force(key, tab, &note, cx));
                        match outcome {
                            Ok(Ok(true)) => {
                                self.notify_window_closed(cx);
                                window.remove_window();
                            }
                            Ok(Ok(false)) => {
                                self.refresh_from_workspace(cx);
                                self.status = "Saved and closed tab".to_owned();
                            }
                            Ok(Err(message)) => self.status = message,
                            Err(_) => {
                                self.status =
                                    "The vault workspace is no longer available".to_owned();
                            }
                        }
                    }
                    PopoutSaveOutcome::Conflict(_) | PopoutSaveOutcome::Error(_) => {
                        self.focus_editor(window, cx);
                    }
                }
            }
            WindowPrompt::CloseWindow { notes } => {
                self.prompt = None;
                if let Some(note) = self.loaded_note.clone() {
                    self.editor.update(cx, TextArea::commit_preedit);
                    let content = self.editor.read(cx).content().to_owned();
                    let key = self.key;
                    let _ = self.workspace.update(cx, |ws, cx| {
                        ws.window_content_changed(key, &note, content, cx)
                    });
                }
                let key = self.key;
                let result = self
                    .workspace
                    .update(cx, |ws, cx| ws.window_save_notes(key, &notes, cx));
                match result {
                    Ok(Ok(())) => {
                        self.notify_window_closed(cx);
                        window.remove_window();
                    }
                    Ok(Err(message)) => {
                        self.refresh_from_workspace(cx);
                        self.status = message;
                        self.focus_editor(window, cx);
                    }
                    Err(_) => {
                        self.status = "The vault workspace is no longer available".to_owned();
                        self.focus_editor(window, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    fn close_overlay_action(
        &mut self,
        _: &CloseOverlay,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt.is_some() {
            self.cancel_prompt(window, cx);
        } else if self.picker_open {
            self.close_picker(window, cx);
        } else if self.menu.take().is_some() {
            cx.notify();
        } else {
            // Nothing to close: Escape belongs to the focused editor.
            cx.propagate();
        }
    }

    fn palette_up_action(&mut self, _: &PaletteUp, _window: &mut Window, cx: &mut Context<Self>) {
        if self.picker_open {
            self.picker_selection = self.picker_selection.saturating_sub(1);
            cx.notify();
        }
    }

    fn palette_down_action(
        &mut self,
        _: &PaletteDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_open {
            let last = self.picker_rows.len().saturating_sub(1);
            self.picker_selection = self.picker_selection.saturating_add(1).min(last);
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            if self.prompt.is_some() {
                self.cancel_prompt(window, cx);
            } else if self.picker_open {
                self.close_picker(window, cx);
            } else if self.menu.take().is_some() {
                cx.notify();
            }
        }
    }

    fn move_tab(
        &mut self,
        tab: TabId,
        target: WindowMoveTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let key = self.key;
        let outcome = self
            .workspace
            .update(cx, |ws, cx| ws.window_move_tab(key, tab, target, cx));
        match outcome {
            Ok(Ok(WindowMoveOutcome::Moved { source_closed })) => {
                if source_closed {
                    window.remove_window();
                } else {
                    self.refresh_from_workspace(cx);
                    self.focus_editor(window, cx);
                    self.status = "Tab moved".to_owned();
                }
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn move_tab_to_new_window(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let key = self.key;
        let outcome = self
            .workspace
            .update(cx, |ws, cx| ws.window_move_tab_to_new_window(key, tab, cx));
        match outcome {
            Ok(Ok(WindowMoveOutcome::Moved { source_closed })) => {
                if source_closed {
                    window.remove_window();
                } else {
                    self.refresh_from_workspace(cx);
                    self.focus_editor(window, cx);
                    self.status = "Moved tab to a new window".to_owned();
                }
            }
            Ok(Err(message)) => self.status = message,
            Err(_) => self.status = "The vault workspace is no longer available".to_owned(),
        }
        cx.notify();
    }

    fn open_tab_menu(
        &mut self,
        tab: TabId,
        note: NoteId,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.picker_open = false;
        self.menu = Some(WindowTabMenu {
            tab,
            note,
            position: event.position,
        });
        cx.notify();
    }

    fn close_menu_click(
        &mut self,
        _event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    fn menu_split(&mut self, axis: SplitAxis, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.split(axis, window, cx);
    }

    fn menu_close_tab(&mut self, _event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        self.begin_close_tab(menu.tab, menu.note, window, cx);
    }

    fn focus_initial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loaded_note.is_some() {
            self.focus_editor(window, cx);
        } else {
            self.focus_root(window, cx);
        }
    }
}

impl gpui::Render for WorkspaceWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_editor_pending && self.prompt.is_none() && !self.picker_open {
            self.focus_editor_pending = false;
            if self.loaded_note.is_some() {
                self.focus_editor(window, cx);
            }
        }
        let desired_title = if self.state.title.trim().is_empty() {
            "painit".to_owned()
        } else {
            self.state.title.clone()
        };
        if self.window_title != desired_title {
            window.set_window_title(&desired_title);
            self.window_title = desired_title;
        }
        let theme = self.theme;
        let status = self.status.clone();
        let root_state = self.state.root.clone();
        let mut root = div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-root-{}",
                self.key
            )))
            .role(gpui::Role::Application)
            .aria_label("painit")
            .key_context("WorkspaceWindow")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(Self::save_action))
            .on_action(cx.listener(Self::close_tab_action))
            .on_action(cx.listener(Self::close_window_action))
            .on_action(cx.listener(Self::quick_switch_action))
            .on_action(cx.listener(Self::next_tab_action))
            .on_action(cx.listener(Self::previous_tab_action))
            .on_action(cx.listener(Self::toggle_preview_action))
            .on_action(cx.listener(Self::split_right_action))
            .on_action(cx.listener(Self::split_down_action))
            .on_action(cx.listener(Self::close_overlay_action))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| {
                window.focus_prev(cx);
            }))
            .on_action(cx.listener(Self::palette_up_action))
            .on_action(cx.listener(Self::palette_down_action))
            .on_action(cx.listener(Self::zoom_in_action))
            .on_action(cx.listener(Self::zoom_out_action))
            .on_action(cx.listener(Self::actual_size_action))
            .on_action(cx.listener(Self::toggle_always_on_top_action))
            .on_drop(cx.listener(Self::on_external_paths_drop))
            .flex()
            .flex_col()
            .size_full()
            .font_family(crate::fonts::UI_FONT)
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(self.render_pane_node(&root_state, cx)),
            )
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .bg(theme.surface_lowest)
                    .border_t_1()
                    .border_color(theme.divider)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(status)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id(gpui::SharedString::from(format!(
                                        "workspace-window-always-on-top-{}",
                                        self.key
                                    )))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(RADIUS_S))
                                    .cursor_pointer()
                                    .text_color(if self.always_on_top {
                                        theme.primary
                                    } else {
                                        theme.outline
                                    })
                                    .hover(|style| style.bg(theme.hover))
                                    .on_click(cx.listener(Self::toggle_always_on_top_clicked))
                                    .child("Always on top"),
                            )
                            .child(
                                div()
                                    .text_color(theme.outline)
                                    .child(format!("Window {}", self.key + 1)),
                            ),
                    ),
            );
        if let Some(prompt) = self.prompt.clone() {
            root = root.child(self.render_prompt(&prompt, cx));
        }
        if self.picker_open {
            root = root.child(self.render_picker(cx));
        }
        if let Some(menu) = self.menu.clone() {
            root = root.child(self.render_tab_menu(&menu, window, cx));
        }
        root
    }
}

/// Reads a window's desktop geometry in whole logical pixels.
#[allow(
    clippy::cast_possible_truncation,
    reason = "window bounds are whole logical pixels well within i32 range"
)]
pub(crate) fn window_geometry(window: &Window) -> WindowGeometry {
    let bounds = window.window_bounds().get_bounds();
    WindowGeometry {
        x: f32::from(bounds.origin.x).round() as i32,
        y: f32::from(bounds.origin.y).round() as i32,
        width: f32::from(bounds.size.width).round() as i32,
        height: f32::from(bounds.size.height).round() as i32,
    }
}

/// The status line after the focused pane's dirty flag moves from
/// `was_dirty` to `is_dirty`.
fn status_after_state(status: &str, was_dirty: bool, is_dirty: bool) -> String {
    if is_dirty {
        "Unsaved changes".to_owned()
    } else if was_dirty {
        "Saved".to_owned()
    } else if status == "Unsaved changes" {
        "Ready".to_owned()
    } else {
        status.to_owned()
    }
}

/// Converts a recorded logical-pixel coordinate to GPUI pixels.
#[allow(
    clippy::cast_precision_loss,
    reason = "desktop window coordinates are far smaller than f32's 24-bit exact integer range"
)]
fn geometry_pixels(value: i32) -> gpui::Pixels {
    px(value as f32)
}

/// Opens a secondary workspace window for `state`.
///
/// Window creation is asynchronous; the main workspace registers the handle
/// when GPUI finishes opening the window.
pub(crate) fn open_workspace_window(
    cx: &mut App,
    workspace: WeakEntity<WorkspaceView>,
    key: u64,
    state: WorkspaceWindowState,
    config: PopoutEditorConfig,
    vault_epoch: u64,
    placement: WorkspaceWindowPlacement,
) {
    let title = if state.title.trim().is_empty() {
        "painit".to_owned()
    } else {
        state.title.clone()
    };
    let default_size = size(px(WORKSPACE_WINDOW_SIZE.0), px(WORKSPACE_WINDOW_SIZE.1));
    let bounds = match placement.geometry {
        Some(recorded) if recorded.width > 0 && recorded.height > 0 => {
            let restored_size = size(
                geometry_pixels(recorded.width),
                geometry_pixels(recorded.height),
            );
            let origin = gpui::point(geometry_pixels(recorded.x), geometry_pixels(recorded.y));
            let on_screen = cx
                .displays()
                .iter()
                .any(|display| display.bounds().contains(&origin));
            if on_screen {
                Bounds::new(origin, restored_size)
            } else {
                Bounds::centered(None, restored_size, cx)
            }
        }
        _ => Bounds::centered(None, default_size, cx),
    };
    let window_bounds = if placement.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    let view_workspace = workspace.clone();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(window_bounds),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title.clone().into()),
                ..gpui::TitlebarOptions::default()
            }),
            app_id: Some("dev.dvoi.painit.window".to_owned()),
            window_min_size: Some(size(px(480.0), px(320.0))),
            ..WindowOptions::default()
        },
        move |window, cx| {
            let _level = crate::zoom::set_level(window, cx, placement.zoom);
            if placement.always_on_top {
                let _applied =
                    crate::zoom::set_always_on_top(window, crate::zoom::OnTop::from(true));
            }
            window.set_window_title(&title);
            let view = cx.new(|cx| {
                WorkspaceWindowView::new(
                    cx,
                    state,
                    config,
                    view_workspace,
                    WindowFlag::from(placement.always_on_top),
                )
            });
            let close_view = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                close_view
                    .update(cx, |view, cx| view.should_close(window, cx))
                    .unwrap_or(true)
            });
            view.update(cx, |view, cx| {
                view.watch_window_focus(window, cx);
                view.watch_window_bounds(window, cx);
                view.focus_initial(window, cx);
            });
            view
        },
    );
    cx.spawn(async move |cx| match task.await {
        Ok(handle) => {
            let registered = workspace.update(cx, |ws, cx| {
                ws.register_workspace_window(key, vault_epoch, handle, cx)
            });
            let registered = matches!(registered, Ok(Ok(())));
            if registered {
                let _ = handle.update(cx, |_view, window, _cx| window.activate_window());
                cx.update(|cx| cx.activate(false));
            } else {
                let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
            }
        }
        Err(error) => {
            tracing::warn!(%error, key, "could not open the workspace window");
            let _ = workspace.update(cx, |ws, cx| {
                ws.window_open_failed(key, vault_epoch, cx);
            });
        }
    })
    .detach();
}
