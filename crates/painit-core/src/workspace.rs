//! Workspace tabs, split panes, focus state, and snapshot undo/redo.
//!
//! The workspace model is pure data: it knows how notes are arranged but performs
//! no rendering or I/O. Every mutating operation records a snapshot so the UI can
//! offer undo/redo without duplicating layout logic.

use std::collections::VecDeque;
use std::fmt;

use crate::error::WorkspaceError;
use crate::note::NoteId;

/// Identifier assigned to a workspace pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneId(u64);

impl PaneId {
    /// Returns the numeric pane identifier.
    #[must_use]
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl fmt::Display for PaneId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// Identifier assigned to a workspace tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TabId(u64);

impl TabId {
    /// Returns the numeric tab identifier.
    #[must_use]
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl fmt::Display for TabId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// Whether a tab has unsaved in-memory edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DirtyState {
    /// The tab matches the last saved content.
    #[default]
    Clean,
    /// The tab has unsaved edits.
    Modified,
}

/// Editor presentation mode for a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// Raw Markdown source editing.
    #[default]
    Source,
    /// Rendered or live preview.
    Preview,
}

/// Direction in which a pane is divided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    /// Panes sit side by side (a vertical divider).
    Horizontal,
    /// Panes stack top to bottom (a horizontal divider).
    Vertical,
}

/// Direction for moving focus across workspace tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabDirection {
    /// Move forward in pane-tree tab order, wrapping around.
    Next,
    /// Move backward in pane-tree tab order, wrapping around.
    Previous,
}

/// One-based cursor position inside a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CursorPosition {
    /// One-based line number.
    pub line: u32,
    /// One-based column number.
    pub column: u32,
}

/// An open note tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    id: TabId,
    note: NoteId,
    title: String,
    dirty: DirtyState,
    view: ViewMode,
    cursor: Option<CursorPosition>,
    link: Option<String>,
}

impl Tab {
    /// Returns the tab identifier.
    #[must_use]
    pub const fn id(&self) -> TabId {
        self.id
    }

    /// Returns the note displayed by the tab.
    #[must_use]
    pub const fn note(&self) -> &NoteId {
        &self.note
    }

    /// Returns the tab title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns whether the tab has unsaved edits.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty == DirtyState::Modified
    }

    /// Returns the current presentation mode.
    #[must_use]
    pub const fn view(&self) -> ViewMode {
        self.view
    }

    /// Returns the last known cursor position.
    #[must_use]
    pub const fn cursor(&self) -> Option<CursorPosition> {
        self.cursor
    }

    /// Returns the link id shared with other linked tabs, when any.
    #[must_use]
    pub fn link(&self) -> Option<&str> {
        self.link.as_deref()
    }

    /// Sets or clears the tab's link id.
    pub fn set_link(&mut self, link: Option<String>) {
        self.link = link;
    }

    /// Updates the display title.
    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = title.into();
    }

    /// Retargets the tab to a different note while keeping its presentation.
    pub fn retarget(&mut self, note: NoteId, title: impl Into<String>) {
        self.note = note;
        self.title = title.into();
    }

    /// Navigates the tab to a different note, discarding state that belonged
    /// to the previous note.
    pub fn navigate_to(&mut self, note: NoteId, title: impl Into<String>) {
        self.note = note;
        self.title = title.into();
        self.dirty = DirtyState::Clean;
        self.cursor = None;
    }

    /// Updates the presentation mode.
    pub const fn set_view(&mut self, view: ViewMode) {
        self.view = view;
    }

    /// Marks the tab as having unsaved edits.
    pub const fn mark_modified(&mut self) {
        self.dirty = DirtyState::Modified;
    }

    /// Marks the tab as saved.
    pub const fn mark_clean(&mut self) {
        self.dirty = DirtyState::Clean;
    }

    /// Records the cursor position.
    pub const fn set_cursor(&mut self, cursor: Option<CursorPosition>) {
        self.cursor = cursor;
    }
}

/// A leaf pane containing tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    id: PaneId,
    tabs: Vec<Tab>,
    active: Option<TabId>,
}

impl Pane {
    /// Returns the pane identifier.
    #[must_use]
    pub const fn id(&self) -> PaneId {
        self.id
    }

    /// Returns the tabs hosted by this pane in display order.
    #[must_use]
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Returns the active tab identifier.
    #[must_use]
    pub const fn active_tab_id(&self) -> Option<TabId> {
        self.active
    }

    /// Returns the active tab.
    #[must_use]
    pub fn active_tab(&self) -> Option<&Tab> {
        let active = self.active?;
        self.tabs.iter().find(|tab| tab.id == active)
    }

    /// Returns a tab by identifier.
    #[must_use]
    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Creates an empty placeholder pane used during tree rewrites.
    const fn placeholder() -> Self {
        Self {
            id: PaneId(u64::MAX),
            tabs: Vec::new(),
            active: None,
        }
    }
}

/// A node in the split-pane tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneNode {
    /// A leaf pane.
    Leaf(Pane),
    /// A split containing two child subtrees.
    Split(SplitContainer),
}

impl PaneNode {
    /// Returns the leaf pane when this node is a leaf.
    #[must_use]
    pub const fn as_leaf(&self) -> Option<&Pane> {
        match self {
            Self::Leaf(pane) => Some(pane),
            Self::Split(_) => None,
        }
    }
}

/// A split between two pane subtrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitContainer {
    /// Split direction.
    pub direction: SplitAxis,
    /// First pane size in basis points (1/100 of a percent); defaults to 5000.
    pub ratio_basis_points: u16,
    /// Top or left subtree.
    pub first: Box<PaneNode>,
    /// Bottom or right subtree.
    pub second: Box<PaneNode>,
}

/// Snapshot of the layout state tracked by undo/redo.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkspaceState {
    root: PaneNode,
    focused: PaneId,
    last_active: Option<TabId>,
}

/// Bounded snapshot history with undo and redo stacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditHistory<T> {
    past: VecDeque<T>,
    future: VecDeque<T>,
    limit: usize,
}

impl<T> EditHistory<T> {
    /// Creates a history that retains at most `limit` snapshots.
    ///
    /// A limit of zero disables history entirely.
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self {
            past: VecDeque::new(),
            future: VecDeque::new(),
            limit,
        }
    }

    /// Records the state that preceded a mutation.
    ///
    /// Any redo stack is discarded because the timeline has branched.
    pub fn record(&mut self, state: T) {
        if self.limit == 0 {
            return;
        }
        if self.past.len() >= self.limit {
            self.past.pop_front();
        }
        self.past.push_back(state);
        self.future.clear();
    }

    /// Restores the previous state, pushing `current` onto the redo stack.
    pub fn undo(&mut self, current: T) -> Option<T> {
        let previous = self.past.pop_back()?;
        self.future.push_back(current);
        Some(previous)
    }

    /// Restores the next state, pushing `current` back onto the undo stack.
    pub fn redo(&mut self, current: T) -> Option<T> {
        let next = self.future.pop_back()?;
        self.past.push_back(current);
        Some(next)
    }

    /// Returns whether an undo snapshot is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    /// Returns whether a redo snapshot is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Returns the number of undo snapshots retained.
    #[must_use]
    pub fn len(&self) -> usize {
        self.past.len()
    }

    /// Returns whether no undo snapshots are retained.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.past.is_empty()
    }

    /// Discards all undo and redo snapshots.
    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
    }
}

impl<T> Default for EditHistory<T> {
    fn default() -> Self {
        Self::new(100)
    }
}

/// Tabs and split panes for one vault window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    root: PaneNode,
    focused: PaneId,
    last_active: Option<TabId>,
    next_pane: u64,
    next_tab: u64,
    next_link: u64,
    history: EditHistory<WorkspaceState>,
}

impl Workspace {
    /// Creates an empty workspace with one focused pane and default history.
    #[must_use]
    pub const fn new() -> Self {
        Self::with_history_limit(100)
    }

    /// Creates an empty workspace retaining at most `history_limit` undo states.
    #[must_use]
    pub const fn with_history_limit(history_limit: usize) -> Self {
        let root = PaneNode::Leaf(Pane {
            id: PaneId(1),
            tabs: Vec::new(),
            active: None,
        });
        Self {
            root,
            focused: PaneId(1),
            last_active: None,
            next_pane: 2,
            next_tab: 1,
            next_link: 1,
            history: EditHistory::new(history_limit),
        }
    }

    /// Returns the root of the pane tree.
    #[must_use]
    pub const fn root(&self) -> &PaneNode {
        &self.root
    }

    /// Returns the focused pane identifier.
    #[must_use]
    pub const fn focused_pane_id(&self) -> PaneId {
        self.focused
    }

    /// Returns the focused pane.
    #[must_use]
    pub fn focused_pane(&self) -> Option<&Pane> {
        self.pane(self.focused)
    }

    /// Returns the active tab in the focused pane.
    #[must_use]
    pub fn focused_tab(&self) -> Option<&Tab> {
        self.focused_pane().and_then(Pane::active_tab)
    }

    /// Returns the tab that was active before the focused tab, when it is still
    /// open and differs from the focused tab.
    #[must_use]
    pub fn last_active_tab(&self) -> Option<TabId> {
        let previous = self.last_active?;
        if self.focused_tab().map(Tab::id) == Some(previous) {
            return None;
        }
        self.tab(previous).map(Tab::id)
    }

    /// Returns a pane by identifier.
    #[must_use]
    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        find_pane(&self.root, id)
    }

    /// Collects every leaf pane in tree order.
    #[must_use]
    pub fn panes(&self) -> Vec<&Pane> {
        let mut panes = Vec::new();
        collect_panes(&self.root, &mut panes);
        panes
    }

    /// Iterates over every open tab in tree order.
    pub fn tabs(&self) -> impl Iterator<Item = &Tab> {
        TabsIter {
            stack: vec![&self.root],
            tabs: std::slice::Iter::default(),
        }
    }

    /// Returns a tab by identifier.
    #[must_use]
    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs().find(|tab| tab.id == id)
    }

    /// Returns a mutable tab by identifier.
    ///
    /// Callers are responsible for recording history when mutating presentation
    /// state that should be undoable.
    pub fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        find_tab_mut(&mut self.root, id)
    }

    /// Returns the number of open tabs across all panes.
    #[must_use]
    pub fn tab_count(&self) -> usize {
        count_tabs(&self.root)
    }

    /// Returns the first tab showing `note` in pane-tree order, if any.
    #[must_use]
    pub fn find_tab_by_note(&self, note: &NoteId) -> Option<TabId> {
        self.tabs().find(|tab| tab.note() == note).map(Tab::id)
    }

    /// Returns the tab showing `note` inside `pane`, if any.
    ///
    /// Each pane hosts at most one tab per note; the same note may appear in
    /// multiple panes.
    #[must_use]
    pub fn find_tab_in_pane(&self, pane: PaneId, note: &NoteId) -> Option<TabId> {
        self.pane(pane)?
            .tabs
            .iter()
            .find(|tab| tab.note() == note)
            .map(Tab::id)
    }

    /// Returns every tab showing `note` across all panes in tree order.
    #[must_use]
    pub fn find_tabs_by_note(&self, note: &NoteId) -> Vec<TabId> {
        self.tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect()
    }

    /// Opens a note in the focused pane.
    ///
    /// If the note is already open, its existing tab is activated instead.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::PaneNotFound`] when the focused pane vanished.
    pub fn open_note(
        &mut self,
        note: NoteId,
        title: impl Into<String>,
    ) -> Result<TabId, WorkspaceError> {
        self.open_note_in_pane(self.focused, note, title)
    }

    /// Navigates the focused pane to a note, replacing its active tab.
    ///
    /// When the pane already shows `note`, that tab is activated instead.
    /// When the pane has no active tab, a first tab is opened.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::PaneNotFound`] when the focused pane vanished.
    pub fn navigate_note(
        &mut self,
        note: NoteId,
        title: impl Into<String>,
    ) -> Result<TabId, WorkspaceError> {
        let pane_id = self.focused;
        let Some(active) = self.pane(pane_id).map(Pane::active_tab_id) else {
            return Err(WorkspaceError::PaneNotFound(pane_id));
        };
        if let Some(existing) = self.find_tab_in_pane(pane_id, &note) {
            self.activate_tab(existing)?;
            return Ok(existing);
        }
        let Some(active) = active else {
            return self.open_note_in_pane(pane_id, note, title);
        };
        self.checkpoint();
        let Some(tab) = self.tab_mut(active) else {
            return Err(WorkspaceError::TabNotFound(active));
        };
        tab.navigate_to(note, title);
        Ok(active)
    }

    /// Opens a note in a specific pane.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::PaneNotFound`] when `pane` does not exist.
    pub fn open_note_in_pane(
        &mut self,
        pane_id: PaneId,
        note: NoteId,
        title: impl Into<String>,
    ) -> Result<TabId, WorkspaceError> {
        if self.pane(pane_id).is_none() {
            return Err(WorkspaceError::PaneNotFound(pane_id));
        }
        if let Some(existing) = self.find_tab_in_pane(pane_id, &note) {
            self.activate_tab(existing)?;
            return Ok(existing);
        }

        let previous = self.focused_tab().map(Tab::id);
        self.checkpoint();
        let tab_id = TabId(self.next_tab);
        self.next_tab = self.next_tab.saturating_add(1);
        let tab = Tab {
            id: tab_id,
            note,
            title: title.into(),
            dirty: DirtyState::Clean,
            view: ViewMode::Source,
            cursor: None,
            link: None,
        };

        let Some(pane) = find_pane_mut(&mut self.root, pane_id) else {
            return Err(WorkspaceError::PaneNotFound(pane_id));
        };
        pane.tabs.push(tab);
        pane.active = Some(tab_id);
        self.focused = pane_id;
        self.remember_last_active(previous);
        Ok(tab_id)
    }

    /// Inserts a detached tab into a pane, or the focused pane when `pane` is `None`.
    ///
    /// The incoming tab receives a fresh identifier from this workspace, so a
    /// tab moved from another workspace cannot collide with an existing one.
    /// When the target pane already shows the tab's note, that existing tab is
    /// activated and returned and the incoming tab is discarded.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::PaneNotFound`] when `pane` does not exist.
    pub fn attach_tab(&mut self, tab: Tab, pane: Option<PaneId>) -> Result<TabId, WorkspaceError> {
        let pane_id = pane.unwrap_or(self.focused);
        if self.pane(pane_id).is_none() {
            return Err(WorkspaceError::PaneNotFound(pane_id));
        }
        if let Some(existing) = self.find_tab_in_pane(pane_id, tab.note()) {
            self.activate_tab(existing)?;
            return Ok(existing);
        }
        let previous = self.focused_tab().map(Tab::id);
        self.checkpoint();
        let tab_id = TabId(self.next_tab);
        self.next_tab = self.next_tab.saturating_add(1);
        let mut attached = tab;
        attached.id = tab_id;
        let Some(pane) = find_pane_mut(&mut self.root, pane_id) else {
            return Err(WorkspaceError::PaneNotFound(pane_id));
        };
        pane.tabs.push(attached);
        pane.active = Some(tab_id);
        self.focused = pane_id;
        self.remember_last_active(previous);
        Ok(tab_id)
    }

    /// Activates a tab and focuses its pane.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::TabNotFound`] when `tab` does not exist.
    pub fn activate_tab(&mut self, tab: TabId) -> Result<(), WorkspaceError> {
        let Some((pane_id, _)) = self.tab_location(tab) else {
            return Err(WorkspaceError::TabNotFound(tab));
        };
        if self.focused == pane_id
            && self
                .pane(pane_id)
                .is_some_and(|pane| pane.active == Some(tab))
        {
            return Ok(());
        }
        let previous = self.focused_tab().map(Tab::id);
        self.checkpoint();
        let Some(pane) = find_pane_mut(&mut self.root, pane_id) else {
            return Err(WorkspaceError::PaneNotFound(pane_id));
        };
        pane.active = Some(tab);
        self.focused = pane_id;
        self.remember_last_active(previous);
        Ok(())
    }

    /// Closes a tab and returns it.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::TabNotFound`] when `tab` does not exist.
    pub fn close_tab(&mut self, tab: TabId) -> Result<Tab, WorkspaceError> {
        let Some((pane_id, index)) = self.tab_location(tab) else {
            return Err(WorkspaceError::TabNotFound(tab));
        };
        self.checkpoint();
        let Some(pane) = find_pane_mut(&mut self.root, pane_id) else {
            return Err(WorkspaceError::PaneNotFound(pane_id));
        };

        let removed = pane
            .tabs
            .iter()
            .find(|candidate| candidate.id == tab)
            .cloned()
            .ok_or(WorkspaceError::TabNotFound(tab))?;

        if pane.active == Some(tab) {
            let neighbour = if index == 0 {
                pane.tabs.get(1)
            } else {
                pane.tabs.get(index.saturating_sub(1))
            };
            pane.active = neighbour.map(Tab::id);
        }
        pane.tabs.retain(|candidate| candidate.id != tab);
        let removed_link = removed.link().map(str::to_owned);
        if let Some(link) = removed_link {
            self.clear_lone_link(&link, None);
        }
        Ok(removed)
    }

    /// Links `source` with `target`, so both share one link id.
    ///
    /// When either tab already belongs to a link, the old link is dissolved
    /// first: the source takes the target's link, and the target takes a fresh
    /// one when it had none.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::TabNotFound`] when either tab does not exist.
    pub fn link_tabs(&mut self, source: TabId, target: TabId) -> Result<(), WorkspaceError> {
        if self.tab(source).is_none() {
            return Err(WorkspaceError::TabNotFound(source));
        }
        if self.tab(target).is_none() {
            return Err(WorkspaceError::TabNotFound(target));
        }
        if source == target {
            return Ok(());
        }
        let target_link = self
            .tab(target)
            .and_then(|tab| tab.link().map(str::to_owned));
        let link = target_link.unwrap_or_else(|| {
            let id = format!("link-{}", self.next_link);
            self.next_link = self.next_link.saturating_add(1);
            id
        });
        if self
            .tab(source)
            .is_some_and(|tab| tab.link() == Some(link.as_str()))
        {
            return Ok(());
        }
        self.checkpoint();
        let source_link = self
            .tab(source)
            .and_then(|tab| tab.link().map(str::to_owned));
        if let Some(source_link) = source_link
            && source_link != link
        {
            if let Some(tab) = self.tab_mut(source) {
                tab.set_link(None);
            }
            self.clear_lone_link(&source_link, None);
        }
        for id in [source, target] {
            if let Some(tab) = self.tab_mut(id) {
                tab.set_link(Some(link.clone()));
            }
        }
        Ok(())
    }

    /// Removes `tab` from its link, dissolving the link when only one tab
    /// remains.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::TabNotFound`] when `tab` does not exist.
    pub fn unlink_tab(&mut self, tab: TabId) -> Result<(), WorkspaceError> {
        let Some(link) = self.tab(tab).and_then(|tab| tab.link().map(str::to_owned)) else {
            if self.tab(tab).is_none() {
                return Err(WorkspaceError::TabNotFound(tab));
            }
            return Ok(());
        };
        self.checkpoint();
        if let Some(tab) = self.tab_mut(tab) {
            tab.set_link(None);
        }
        self.clear_lone_link(&link, None);
        Ok(())
    }

    /// Clears a link id from its only remaining tab, when one is left.
    fn clear_lone_link(&mut self, link: &str, excluding: Option<TabId>) {
        let remaining: Vec<TabId> = self
            .tabs()
            .filter(|tab| Some(tab.id()) != excluding && tab.link() == Some(link))
            .map(Tab::id)
            .collect();
        if let [last_id] = remaining.as_slice()
            && let Some(last) = self.tab_mut(*last_id)
        {
            last.set_link(None);
        }
    }

    /// Returns every tab sharing `link`, in layout order.
    #[must_use]
    pub fn link_members(&self, link: &str) -> Vec<TabId> {
        self.tabs()
            .filter(|tab| tab.link() == Some(link))
            .map(Tab::id)
            .collect()
    }

    /// Moves `tab` into `target_pane`, activating it there.
    ///
    /// When the target pane already shows the tab's note, that existing tab is
    /// activated and the moved tab is dropped, matching [`Self::attach_tab`].
    /// An emptied source pane is collapsed.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::TabNotFound`] or [`WorkspaceError::PaneNotFound`]
    /// when the tab or pane does not exist.
    pub fn move_tab_to_pane(
        &mut self,
        tab: TabId,
        target_pane: PaneId,
    ) -> Result<TabId, WorkspaceError> {
        let Some((source_pane, index)) = self.tab_location(tab) else {
            return Err(WorkspaceError::TabNotFound(tab));
        };
        if self.pane(target_pane).is_none() {
            return Err(WorkspaceError::PaneNotFound(target_pane));
        }
        if source_pane == target_pane {
            self.activate_tab(tab)?;
            return Ok(tab);
        }
        let previous = self.focused_tab().map(Tab::id);
        self.checkpoint();
        let Some(source) = find_pane_mut(&mut self.root, source_pane) else {
            return Err(WorkspaceError::PaneNotFound(source_pane));
        };
        let moved = source.tabs.remove(index);
        if source.active == Some(tab) {
            let neighbour = if index == 0 {
                source.tabs.first()
            } else {
                source.tabs.get(index.saturating_sub(1))
            };
            source.active = neighbour.map(Tab::id);
        }
        let source_empty = source.tabs.is_empty();
        if let Some(existing) = self
            .pane(target_pane)
            .and_then(|pane| {
                pane.tabs
                    .iter()
                    .find(|candidate| candidate.note() == moved.note())
            })
            .map(Tab::id)
        {
            self.activate_tab(existing)?;
            self.remember_last_active(previous);
            if source_empty {
                self.remove_empty_pane(source_pane);
            }
            return Ok(existing);
        }
        let Some(target) = find_pane_mut(&mut self.root, target_pane) else {
            return Err(WorkspaceError::PaneNotFound(target_pane));
        };
        target.tabs.push(moved);
        target.active = Some(tab);
        self.focused = target_pane;
        self.remember_last_active(previous);
        if source_empty {
            self.remove_empty_pane(source_pane);
        }
        Ok(tab)
    }

    /// Moves `tab` into a new split of `target_pane` on the chosen edge.
    ///
    /// `axis` picks a vertical divider ([`SplitAxis::Horizontal`], left or
    /// right edge) or a horizontal divider ([`SplitAxis::Vertical`], top or
    /// bottom edge); `before` puts the moved tab on the first side.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::TabNotFound`] or [`WorkspaceError::PaneNotFound`]
    /// when the tab or pane does not exist.
    pub fn move_tab_to_split(
        &mut self,
        tab: TabId,
        target_pane: PaneId,
        axis: SplitAxis,
        before: bool,
    ) -> Result<TabId, WorkspaceError> {
        let Some((source_pane, index)) = self.tab_location(tab) else {
            return Err(WorkspaceError::TabNotFound(tab));
        };
        if self.pane(target_pane).is_none() {
            return Err(WorkspaceError::PaneNotFound(target_pane));
        }
        if source_pane == target_pane
            && self
                .pane(source_pane)
                .is_some_and(|pane| pane.tabs.len() <= 1)
        {
            return Ok(tab);
        }
        let previous = self.focused_tab().map(Tab::id);
        self.checkpoint();
        let Some(source) = find_pane_mut(&mut self.root, source_pane) else {
            return Err(WorkspaceError::PaneNotFound(source_pane));
        };
        let moved = source.tabs.remove(index);
        if source.active == Some(tab) {
            let neighbour = if index == 0 {
                source.tabs.first()
            } else {
                source.tabs.get(index.saturating_sub(1))
            };
            source.active = neighbour.map(Tab::id);
        }
        let source_empty = source.tabs.is_empty();
        let new_pane_id = PaneId(self.next_pane);
        self.next_pane = self.next_pane.saturating_add(1);
        let new_pane = Pane {
            id: new_pane_id,
            tabs: vec![moved],
            active: Some(tab),
        };
        if !replace_leaf_with_split_edge(&mut self.root, target_pane, axis, new_pane, before) {
            return Err(WorkspaceError::PaneNotFound(target_pane));
        }
        self.focused = new_pane_id;
        self.remember_last_active(previous);
        if source_empty && source_pane != target_pane {
            self.remove_empty_pane(source_pane);
        }
        Ok(tab)
    }

    /// Collapses `pane` when its split parent still exists.
    fn remove_empty_pane(&mut self, pane: PaneId) {
        if self.root.as_leaf().is_some() {
            return;
        }
        let mut path = Vec::new();
        if find_pane_path(&self.root, pane, &mut path) && !path.is_empty() {
            let _ = collapse_path(&mut self.root, &path);
            if self.pane(self.focused).is_none() {
                self.focused = first_pane_id(&self.root).unwrap_or(self.focused);
            }
        }
    }

    /// Splits the focused pane and optionally opens a note in the new pane.
    ///
    /// The newly created pane becomes focused.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::PaneNotFound`] when the focused pane vanished.
    pub fn split(
        &mut self,
        direction: SplitAxis,
        note: Option<(NoteId, String)>,
    ) -> Result<PaneId, WorkspaceError> {
        let target = self.focused;
        if self.pane(target).is_none() {
            return Err(WorkspaceError::PaneNotFound(target));
        }
        let previous = self.focused_tab().map(Tab::id);
        let new_id = PaneId(self.next_pane);
        self.next_pane = self.next_pane.saturating_add(1);

        let mut new_pane = Pane {
            id: new_id,
            tabs: Vec::new(),
            active: None,
        };
        if let Some((note, title)) = note {
            let tab_id = TabId(self.next_tab);
            self.next_tab = self.next_tab.saturating_add(1);
            new_pane.tabs.push(Tab {
                id: tab_id,
                note,
                title,
                dirty: DirtyState::Clean,
                view: ViewMode::Source,
                cursor: None,
                link: None,
            });
            new_pane.active = Some(tab_id);
        }

        self.checkpoint();
        if !replace_leaf_with_split(&mut self.root, target, direction, new_pane) {
            return Err(WorkspaceError::PaneNotFound(target));
        }
        self.focused = new_id;
        self.remember_last_active(previous);
        Ok(new_id)
    }

    /// Retargets every tab showing `from` to `to` in place.
    ///
    /// Tab order, active state, view mode, and cursor are preserved. When a
    /// pane already shows `to`, the duplicate `from` tab is removed from that
    /// pane instead so the one-tab-per-note-per-pane invariant holds.
    ///
    /// Returns the number of `from` tabs that were handled (retargeted or
    /// removed), so callers can open a fresh tab only when none existed.
    pub fn retarget_tabs(&mut self, from: &NoteId, to: &NoteId, title: &str) -> usize {
        if from == to {
            return 0;
        }
        let pane_ids: Vec<PaneId> = self.panes().iter().map(|pane| pane.id()).collect();
        let mut handled: usize = 0;
        for pane_id in pane_ids {
            let has_from = self
                .pane(pane_id)
                .is_some_and(|pane| pane.tabs.iter().any(|tab| tab.note() == from));
            if !has_from {
                continue;
            }
            self.checkpoint();
            let Some(pane) = find_pane_mut(&mut self.root, pane_id) else {
                continue;
            };
            if pane.tabs.iter().any(|tab| tab.note() == to) {
                handled = handled
                    .saturating_add(pane.tabs.iter().filter(|tab| tab.note() == from).count());
                pane.tabs.retain(|tab| tab.note() != from);
                if pane
                    .active
                    .is_some_and(|active| !pane.tabs.iter().any(|tab| tab.id == active))
                {
                    pane.active = pane.tabs.first().map(Tab::id);
                }
            } else {
                for tab in &mut pane.tabs {
                    if tab.note() == from {
                        tab.retarget(to.clone(), title);
                        handled = handled.saturating_add(1);
                    }
                }
            }
        }
        handled
    }

    /// Returns the tab adjacent to the focused tab in pane-tree order.
    ///
    /// Wraps around and returns `None` when fewer than two tabs are open.
    #[must_use]
    pub fn adjacent_tab(&self, direction: TabDirection) -> Option<TabId> {
        let focused = self.focused_tab().map(Tab::id)?;
        let mut stats = TabOrderStats::default();
        walk_tab_order(&self.root, focused, &mut stats);
        if stats.count < 2 || !stats.seen {
            return None;
        }
        match direction {
            TabDirection::Next => stats.after.or(stats.first),
            TabDirection::Previous => stats.prev.or(stats.last),
        }
    }

    /// Focuses a pane.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::PaneNotFound`] when `pane` does not exist.
    pub fn focus_pane(&mut self, pane: PaneId) -> Result<(), WorkspaceError> {
        if self.pane(pane).is_none() {
            return Err(WorkspaceError::PaneNotFound(pane));
        }
        if self.focused != pane {
            self.checkpoint();
            self.focused = pane;
        }
        Ok(())
    }

    /// Closes a pane and collapses its parent split.
    ///
    /// Returns the tabs that were in the closed pane so the caller can decide
    /// what to do with unsaved drafts; the workspace itself does not save them.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::LastPane`] when only one pane remains and
    /// [`WorkspaceError::PaneNotFound`] when `pane` does not exist.
    pub fn close_pane(&mut self, pane: PaneId) -> Result<Vec<Tab>, WorkspaceError> {
        if self.root.as_leaf().is_some() {
            return Err(WorkspaceError::LastPane);
        }

        let mut path = Vec::new();
        if !find_pane_path(&self.root, pane, &mut path) {
            return Err(WorkspaceError::PaneNotFound(pane));
        }
        if path.is_empty() {
            return Err(WorkspaceError::LastPane);
        }

        let tabs = self
            .pane(pane)
            .map_or_else(Vec::new, |pane| pane.tabs.clone());
        let snapshot = self.snapshot();
        if !collapse_path(&mut self.root, &path) {
            return Err(WorkspaceError::PaneNotFound(pane));
        }
        self.history.record(snapshot);
        if self.pane(self.focused).is_none() {
            self.focused = first_pane_id(&self.root).unwrap_or(self.focused);
        }
        Ok(tabs)
    }

    /// Restores the previous workspace snapshot.
    ///
    /// Returns `true` when a snapshot was restored.
    pub fn undo(&mut self) -> bool {
        let current = self.snapshot();
        let previous = self.history.undo(current);
        previous.is_some_and(|state| {
            self.restore(state);
            true
        })
    }

    /// Restores the next workspace snapshot.
    ///
    /// Returns `true` when a snapshot was restored.
    pub fn redo(&mut self) -> bool {
        let current = self.snapshot();
        let next = self.history.redo(current);
        next.is_some_and(|state| {
            self.restore(state);
            true
        })
    }

    /// Returns whether an undo snapshot is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Returns whether a redo snapshot is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Records the layout state before a mutation.
    fn checkpoint(&mut self) {
        self.history.record(self.snapshot());
    }

    /// Captures the current layout state.
    fn snapshot(&self) -> WorkspaceState {
        WorkspaceState {
            root: self.root.clone(),
            focused: self.focused,
            last_active: self.last_active,
        }
    }

    /// Restores a captured layout state.
    fn restore(&mut self, state: WorkspaceState) {
        self.root = state.root;
        self.focused = state.focused;
        self.last_active = state.last_active;
    }

    /// Records `previous` as the tab to return to, unless it is now active.
    fn remember_last_active(&mut self, previous: Option<TabId>) {
        if let Some(previous) = previous
            && self.focused_tab().map(Tab::id) != Some(previous)
        {
            self.last_active = Some(previous);
        }
    }

    /// Finds the pane hosting a tab and the tab's display index.
    fn tab_location(&self, tab: TabId) -> Option<(PaneId, usize)> {
        find_tab_location(&self.root, tab)
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

/// Finds a leaf pane by identifier.
fn find_pane(node: &PaneNode, id: PaneId) -> Option<&Pane> {
    match node {
        PaneNode::Leaf(pane) => (pane.id == id).then_some(pane),
        PaneNode::Split(split) => {
            find_pane(&split.first, id).or_else(|| find_pane(&split.second, id))
        }
    }
}

/// Finds a mutable leaf pane by identifier.
fn find_pane_mut(node: &mut PaneNode, id: PaneId) -> Option<&mut Pane> {
    match node {
        PaneNode::Leaf(pane) => (pane.id == id).then_some(pane),
        PaneNode::Split(split) => {
            if let Some(pane) = find_pane_mut(&mut split.first, id) {
                return Some(pane);
            }
            find_pane_mut(&mut split.second, id)
        }
    }
}

/// Finds a mutable tab by identifier.
fn find_tab_mut(node: &mut PaneNode, id: TabId) -> Option<&mut Tab> {
    match node {
        PaneNode::Leaf(pane) => pane.tabs.iter_mut().find(|tab| tab.id == id),
        PaneNode::Split(split) => {
            if let Some(tab) = find_tab_mut(&mut split.first, id) {
                return Some(tab);
            }
            find_tab_mut(&mut split.second, id)
        }
    }
}

/// Finds the leaf pane and display index hosting a tab without allocating.
fn find_tab_location(node: &PaneNode, id: TabId) -> Option<(PaneId, usize)> {
    match node {
        PaneNode::Leaf(pane) => pane
            .tabs
            .iter()
            .position(|candidate| candidate.id == id)
            .map(|index| (pane.id, index)),
        PaneNode::Split(split) => {
            find_tab_location(&split.first, id).or_else(|| find_tab_location(&split.second, id))
        }
    }
}

/// Collects leaf panes in tree order.
fn collect_panes<'a>(node: &'a PaneNode, panes: &mut Vec<&'a Pane>) {
    match node {
        PaneNode::Leaf(pane) => panes.push(pane),
        PaneNode::Split(split) => {
            collect_panes(&split.first, panes);
            collect_panes(&split.second, panes);
        }
    }
}

/// Lazily walks every tab in pane-tree order without collecting panes.
struct TabsIter<'a> {
    stack: Vec<&'a PaneNode>,
    tabs: std::slice::Iter<'a, Tab>,
}

impl<'a> Iterator for TabsIter<'a> {
    type Item = &'a Tab;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(tab) = self.tabs.next() {
                return Some(tab);
            }
            match self.stack.pop()? {
                PaneNode::Leaf(pane) => self.tabs = pane.tabs.iter(),
                PaneNode::Split(split) => {
                    self.stack.push(&split.second);
                    self.stack.push(&split.first);
                }
            }
        }
    }
}

/// Counts tabs in the pane tree without allocating.
fn count_tabs(node: &PaneNode) -> usize {
    match node {
        PaneNode::Leaf(pane) => pane.tabs.len(),
        PaneNode::Split(split) => {
            count_tabs(&split.first).saturating_add(count_tabs(&split.second))
        }
    }
}

/// Running tab-order statistics used by [`Workspace::adjacent_tab`].
#[derive(Debug, Default)]
struct TabOrderStats {
    count: usize,
    first: Option<TabId>,
    last: Option<TabId>,
    prev: Option<TabId>,
    after: Option<TabId>,
    seen: bool,
}

/// Walks tabs in pane-tree order without allocating.
fn walk_tab_order(node: &PaneNode, focused: TabId, stats: &mut TabOrderStats) {
    match node {
        PaneNode::Leaf(pane) => {
            for tab in &pane.tabs {
                stats.count = stats.count.saturating_add(1);
                if stats.first.is_none() {
                    stats.first = Some(tab.id);
                }
                if stats.seen {
                    if stats.after.is_none() {
                        stats.after = Some(tab.id);
                    }
                } else if tab.id == focused {
                    stats.seen = true;
                } else {
                    stats.prev = Some(tab.id);
                }
                stats.last = Some(tab.id);
            }
        }
        PaneNode::Split(split) => {
            walk_tab_order(&split.first, focused, stats);
            walk_tab_order(&split.second, focused, stats);
        }
    }
}

/// Returns the first leaf pane identifier in the tree.
fn first_pane_id(node: &PaneNode) -> Option<PaneId> {
    match node {
        PaneNode::Leaf(pane) => Some(pane.id),
        PaneNode::Split(split) => {
            first_pane_id(&split.first).or_else(|| first_pane_id(&split.second))
        }
    }
}

/// Records the path of left/right choices to a leaf pane.
fn find_pane_path(node: &PaneNode, target: PaneId, path: &mut Vec<bool>) -> bool {
    match node {
        PaneNode::Leaf(pane) => pane.id == target,
        PaneNode::Split(split) => {
            path.push(true);
            if find_pane_path(&split.first, target, path) {
                return true;
            }
            path.pop();
            path.push(false);
            if find_pane_path(&split.second, target, path) {
                return true;
            }
            path.pop();
            false
        }
    }
}

/// Finds a mutable leaf node by pane identifier.
fn find_leaf_node_mut(node: &mut PaneNode, target: PaneId) -> Option<&mut PaneNode> {
    match node {
        PaneNode::Leaf(pane) if pane.id == target => Some(node),
        PaneNode::Leaf(_) => None,
        PaneNode::Split(split) => {
            if let Some(found) = find_leaf_node_mut(&mut split.first, target) {
                return Some(found);
            }
            find_leaf_node_mut(&mut split.second, target)
        }
    }
}

/// Replaces a leaf pane with a split containing the old leaf and a new pane.
fn replace_leaf_with_split(
    node: &mut PaneNode,
    target: PaneId,
    direction: SplitAxis,
    new_pane: Pane,
) -> bool {
    let Some(leaf_node) = find_leaf_node_mut(node, target) else {
        return false;
    };
    if !matches!(leaf_node, PaneNode::Leaf(_)) {
        return false;
    }
    let PaneNode::Leaf(old) = std::mem::replace(leaf_node, PaneNode::Leaf(Pane::placeholder()))
    else {
        return false;
    };
    *leaf_node = PaneNode::Split(SplitContainer {
        direction,
        ratio_basis_points: 5000,
        first: Box::new(PaneNode::Leaf(old)),
        second: Box::new(PaneNode::Leaf(new_pane)),
    });
    true
}

/// Splits `target` into a leaf and `new_pane`, on either side.
fn replace_leaf_with_split_edge(
    node: &mut PaneNode,
    target: PaneId,
    direction: SplitAxis,
    new_pane: Pane,
    before: bool,
) -> bool {
    let Some(leaf_node) = find_leaf_node_mut(node, target) else {
        return false;
    };
    if !matches!(leaf_node, PaneNode::Leaf(_)) {
        return false;
    }
    let PaneNode::Leaf(old) = std::mem::replace(leaf_node, PaneNode::Leaf(Pane::placeholder()))
    else {
        return false;
    };
    let (first, second) = if before {
        (
            Box::new(PaneNode::Leaf(new_pane)),
            Box::new(PaneNode::Leaf(old)),
        )
    } else {
        (
            Box::new(PaneNode::Leaf(old)),
            Box::new(PaneNode::Leaf(new_pane)),
        )
    };
    *leaf_node = PaneNode::Split(SplitContainer {
        direction,
        ratio_basis_points: 5000,
        first,
        second,
    });
    true
}

/// Collapses the parent split at `path`, keeping the sibling subtree.
fn collapse_path(node: &mut PaneNode, path: &[bool]) -> bool {
    let Some((side, rest)) = path.split_first() else {
        return false;
    };

    if rest.is_empty() {
        if !matches!(node, PaneNode::Split(_)) {
            return false;
        }
        let container = match std::mem::replace(node, PaneNode::Leaf(Pane::placeholder())) {
            PaneNode::Split(container) => container,
            PaneNode::Leaf(_) => return false,
        };
        let sibling = if *side {
            *container.second
        } else {
            *container.first
        };
        *node = sibling;
        return true;
    }

    let PaneNode::Split(split) = node else {
        return false;
    };
    if *side {
        collapse_path(&mut split.first, rest)
    } else {
        collapse_path(&mut split.second, rest)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CursorPosition, EditHistory, PaneId, SplitAxis, Tab, TabDirection, ViewMode, Workspace,
    };
    use crate::error::WorkspaceError;
    use crate::note::NoteId;

    fn note(path: &str) -> NoteId {
        NoteId::new(path).expect("test note id")
    }

    #[test]
    fn opening_notes_reuses_existing_tabs() {
        let mut workspace = Workspace::new();
        let alpha = note("alpha.md");
        let first = workspace
            .open_note(alpha.clone(), "Alpha")
            .expect("open alpha");
        let second = workspace
            .open_note(alpha, "Alpha Again")
            .expect("open alpha again");

        assert_eq!(first, second);
        assert_eq!(workspace.tab_count(), 1);
        assert_eq!(workspace.focused_tab().map(Tab::title), Some("Alpha"));
    }

    #[test]
    fn tabs_can_be_activated_and_closed() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");

        assert_eq!(workspace.focused_tab().map(Tab::id), Some(beta));
        workspace.activate_tab(alpha).expect("activate alpha");
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(alpha));

        let removed = workspace.close_tab(beta).expect("close beta");
        assert_eq!(removed.title(), "Beta");
        assert_eq!(workspace.tab_count(), 1);
    }

    #[test]
    fn navigating_replaces_the_active_tab_and_resets_its_transient_state() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let tab = workspace.tab_mut(alpha).expect("alpha tab");
        tab.mark_modified();
        tab.set_view(ViewMode::Preview);
        tab.set_cursor(Some(CursorPosition { line: 4, column: 2 }));

        let beta = workspace
            .navigate_note(note("beta.md"), "Beta")
            .expect("navigate to beta");

        assert_eq!(beta, alpha);
        assert_eq!(workspace.tab_count(), 1);
        let tab = workspace.tab(beta).expect("beta tab");
        assert_eq!(tab.note(), &note("beta.md"));
        assert_eq!(tab.title(), "Beta");
        assert!(!tab.is_dirty());
        assert_eq!(tab.cursor(), None);
        assert_eq!(tab.view(), ViewMode::Preview);
        assert!(workspace.undo(), "navigation should be undoable");
        assert_eq!(
            workspace.focused_tab().map(Tab::note),
            Some(&note("alpha.md"))
        );
    }

    #[test]
    fn navigating_to_an_open_note_activates_its_existing_tab() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");

        let navigated = workspace
            .navigate_note(note("alpha.md"), "Alpha")
            .expect("navigate to alpha");

        assert_eq!(navigated, alpha);
        assert_eq!(workspace.tab_count(), 2);
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(alpha));
        assert_eq!(workspace.tab(beta).map(Tab::note), Some(&note("beta.md")));
    }

    #[test]
    fn navigating_an_empty_pane_opens_the_first_tab() {
        let mut workspace = Workspace::new();
        let tab = workspace
            .navigate_note(note("alpha.md"), "Alpha")
            .expect("navigate to alpha");

        assert_eq!(workspace.tab_count(), 1);
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(tab));
    }

    #[test]
    fn opening_another_note_with_open_note_adds_a_tab() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");

        assert_eq!(workspace.tab_count(), 2);
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(beta));
        assert_eq!(workspace.tab(alpha).map(Tab::note), Some(&note("alpha.md")));
    }

    #[test]
    fn reactivating_the_active_tab_does_not_record_history() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");

        workspace.activate_tab(alpha).expect("reactivate alpha");
        assert!(workspace.undo(), "open should still be undoable");
        assert_eq!(
            workspace.tabs().count(),
            0,
            "a no-op activation must not add a snapshot"
        );
    }

    #[test]
    fn closing_a_pane_collapses_the_split() {
        let mut workspace = Workspace::new();
        let first = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let second_pane = workspace
            .split(
                SplitAxis::Horizontal,
                Some((note("beta.md"), "Beta".to_owned())),
            )
            .expect("split");

        assert_eq!(workspace.focused_pane_id(), second_pane);
        assert_eq!(workspace.panes().len(), 2);
        let closed = workspace.close_pane(second_pane).expect("close pane");
        assert_eq!(closed.len(), 1);
        assert_eq!(
            closed.first().map(|tab| tab.note.clone()),
            Some(note("beta.md"))
        );
        assert_eq!(workspace.panes().len(), 1);
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(first));
        assert!(matches!(
            workspace.close_pane(PaneId(1)),
            Err(WorkspaceError::LastPane)
        ));
    }

    #[test]
    fn undo_and_redo_restore_layout() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        assert_eq!(workspace.tab_count(), 1);

        assert!(workspace.undo());
        assert_eq!(workspace.tab_count(), 0);
        assert!(workspace.redo());
        assert_eq!(workspace.tab_count(), 1);
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(alpha));
    }

    #[test]
    fn history_is_bounded_and_branching_clears_redo() {
        let mut history = EditHistory::new(2);
        history.record(1);
        history.record(2);
        history.record(3);
        assert_eq!(history.len(), 2);
        assert_eq!(history.undo(4), Some(3));
        assert_eq!(history.undo(3), Some(2));
        assert_eq!(history.undo(2), None);

        history.record(5);
        assert!(!history.can_redo());
        assert!(history.can_undo());
    }

    #[test]
    fn tab_state_is_mutable() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let tab = workspace.tab_mut(alpha).expect("tab should exist");
        tab.mark_modified();
        tab.set_view(ViewMode::Preview);
        tab.set_cursor(Some(CursorPosition { line: 3, column: 7 }));

        let tab = workspace.tab(alpha).expect("tab should exist");
        assert!(tab.is_dirty());
        assert_eq!(tab.view(), ViewMode::Preview);
        assert_eq!(tab.cursor(), Some(CursorPosition { line: 3, column: 7 }));
    }

    #[test]
    fn focusing_an_unknown_pane_is_a_typed_error() {
        let mut workspace = Workspace::new();
        assert!(matches!(
            workspace.focus_pane(PaneId(99)),
            Err(WorkspaceError::PaneNotFound(_))
        ));
    }

    #[test]
    fn opening_in_a_pane_is_pane_local_and_validates_the_pane() {
        let mut workspace = Workspace::new();
        let alpha = note("alpha.md");
        let first = workspace
            .open_note(alpha.clone(), "Alpha")
            .expect("open alpha");
        let pane = workspace
            .split(
                SplitAxis::Horizontal,
                Some((note("beta.md"), "Beta".to_owned())),
            )
            .expect("split");

        let second = workspace
            .open_note_in_pane(pane, alpha.clone(), "Alpha")
            .expect("open alpha in the second pane");
        assert_ne!(first, second, "split panes may show the same note");
        assert_eq!(workspace.tab_count(), 3);
        assert_eq!(workspace.find_tab_in_pane(PaneId(1), &alpha), Some(first));
        assert_eq!(workspace.find_tab_in_pane(pane, &alpha), Some(second));
        assert_eq!(workspace.find_tabs_by_note(&alpha).len(), 2);

        assert!(matches!(
            workspace.open_note_in_pane(PaneId(99), note("gamma.md"), "Gamma"),
            Err(WorkspaceError::PaneNotFound(_))
        ));
    }

    #[test]
    fn adjacent_tab_wraps_and_needs_two_tabs() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        assert_eq!(workspace.adjacent_tab(TabDirection::Next), None);

        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");
        assert_eq!(workspace.adjacent_tab(TabDirection::Next), Some(alpha));
        assert_eq!(workspace.adjacent_tab(TabDirection::Previous), Some(alpha));

        let gamma = workspace
            .open_note(note("gamma.md"), "Gamma")
            .expect("open gamma");
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(gamma));
        assert_eq!(workspace.adjacent_tab(TabDirection::Next), Some(alpha));
        assert_eq!(workspace.adjacent_tab(TabDirection::Previous), Some(beta));
    }

    #[test]
    fn last_active_tab_tracks_the_previous_tab_and_clears_when_gone() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        assert_eq!(workspace.last_active_tab(), None);

        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(beta));
        assert_eq!(workspace.last_active_tab(), Some(alpha));

        workspace.activate_tab(alpha).expect("activate alpha");
        assert_eq!(workspace.last_active_tab(), Some(beta));
        workspace.activate_tab(beta).expect("activate beta");
        assert_eq!(workspace.last_active_tab(), Some(alpha));

        // Reactivating the active tab keeps the tab to return to.
        workspace.activate_tab(beta).expect("reactivate beta");
        assert_eq!(workspace.last_active_tab(), Some(alpha));

        workspace.close_tab(alpha).expect("close alpha");
        assert_eq!(workspace.last_active_tab(), None);
    }

    #[test]
    fn last_active_tab_survives_an_empty_split_until_a_tab_opens() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let pane = workspace
            .split(SplitAxis::Horizontal, None)
            .expect("empty split");
        assert_eq!(workspace.focused_tab().map(Tab::id), None);
        assert_eq!(workspace.last_active_tab(), Some(alpha));

        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta in the empty pane");
        assert_eq!(
            workspace.find_tab_in_pane(pane, &note("beta.md")),
            Some(beta)
        );
        assert_eq!(workspace.last_active_tab(), Some(alpha));
    }

    #[test]
    fn retarget_tabs_preserves_every_pane_and_resolves_collisions() {
        let mut workspace = Workspace::new();
        let alpha = note("alpha.md");
        let gamma = note("gamma.md");
        let first = workspace
            .open_note(alpha.clone(), "Alpha")
            .expect("open alpha");
        let pane = workspace
            .split(
                SplitAxis::Horizontal,
                Some((alpha.clone(), "Alpha".to_owned())),
            )
            .expect("split");
        let second = workspace.find_tab_in_pane(pane, &alpha).expect("alpha tab");

        assert_eq!(workspace.retarget_tabs(&alpha, &gamma, "Gamma"), 2);
        assert_eq!(workspace.tab(first).map(Tab::note), Some(&gamma));
        assert_eq!(workspace.tab(second).map(Tab::note), Some(&gamma));
        assert_eq!(workspace.tab(first).map(Tab::title), Some("Gamma"));
        assert_eq!(workspace.find_tabs_by_note(&gamma).len(), 2);

        let delta = note("delta.md");
        let _extra = workspace
            .open_note_in_pane(pane, delta.clone(), "Delta")
            .expect("open delta");
        assert_eq!(
            workspace.retarget_tabs(&gamma, &delta, "Delta"),
            2,
            "the pane that already showed delta drops its duplicate"
        );
        assert_eq!(workspace.find_tabs_by_note(&delta).len(), 2);
        assert_eq!(workspace.find_tabs_by_note(&gamma).len(), 0);
    }

    #[test]
    fn a_tab_can_move_between_workspaces_with_a_fresh_identifier() {
        let mut source = Workspace::new();
        let mut target = Workspace::new();
        let _gamma = target
            .open_note(note("gamma.md"), "Gamma")
            .expect("open gamma in target");
        let alpha = note("alpha.md");
        let tab_id = source
            .open_note(alpha.clone(), "Alpha")
            .expect("open alpha");
        let _beta = source
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");
        let tab = source.close_tab(tab_id).expect("detach alpha");

        let attached = target
            .attach_tab(tab, None)
            .expect("attach alpha in target");
        assert_eq!(source.tab_count(), 1);
        assert_eq!(source.focused_tab().map(Tab::title), Some("Beta"));
        assert_eq!(target.tab_count(), 2);
        assert_eq!(target.focused_tab().map(Tab::id), Some(attached));
        assert_eq!(target.focused_tab().map(Tab::note), Some(&alpha));
        assert!(source.tabs().all(|tab| tab.note() != &alpha));
        assert_ne!(attached.value(), tab_id.value());
    }

    #[test]
    fn attaching_a_note_already_in_the_target_pane_activates_it() {
        let mut source = Workspace::new();
        let mut target = Workspace::new();
        let alpha = note("alpha.md");
        let detached = source
            .open_note(alpha.clone(), "Alpha")
            .expect("open alpha");
        let existing = target
            .open_note(alpha, "Alpha")
            .expect("open alpha in target");
        let tab = source.close_tab(detached).expect("detach alpha");

        let attached = target
            .attach_tab(tab, None)
            .expect("attach duplicate alpha");
        assert_eq!(attached, existing);
        assert_eq!(target.tab_count(), 1);
        assert_eq!(target.focused_tab().map(Tab::id), Some(existing));
    }

    #[test]
    fn attaching_into_an_unknown_pane_is_a_typed_error() {
        let mut source = Workspace::new();
        let mut target = Workspace::new();
        let tab_id = source
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let tab = source.close_tab(tab_id).expect("detach alpha");
        assert!(matches!(
            target.attach_tab(tab, Some(PaneId(99))),
            Err(WorkspaceError::PaneNotFound(_))
        ));
        assert_eq!(target.tab_count(), 0);
    }

    #[test]
    fn linked_tabs_share_a_link_and_dissolve_when_one_is_left() {
        let mut workspace = Workspace::new();
        let first = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let second = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");

        workspace.link_tabs(first, second).expect("link tabs");
        let link = workspace
            .tab(first)
            .and_then(|tab| tab.link().map(str::to_owned))
            .expect("first linked");
        assert_eq!(
            workspace.tab(second).and_then(Tab::link),
            Some(link.as_str())
        );
        assert_eq!(workspace.link_members(&link), [first, second]);

        workspace.unlink_tab(second).expect("unlink beta");
        assert!(workspace.tab(first).and_then(Tab::link).is_none());
        assert!(workspace.tab(second).and_then(Tab::link).is_none());

        workspace.link_tabs(first, second).expect("link again");
        let link = workspace
            .tab(first)
            .and_then(|tab| tab.link().map(str::to_owned))
            .expect("linked again");
        workspace.close_tab(first).expect("close alpha");
        assert!(workspace.tab(second).and_then(Tab::link).is_none());
        assert_eq!(workspace.link_members(&link), Vec::new());
    }

    #[test]
    fn moving_a_tab_moves_it_between_panes_and_collapses_the_source() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");
        let first_pane = workspace.focused_pane_id();
        workspace
            .move_tab_to_split(alpha, first_pane, SplitAxis::Horizontal, false)
            .expect("split alpha right");
        assert_eq!(workspace.panes().len(), 2);
        let second_pane = workspace.focused_pane_id();
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(alpha));

        workspace
            .move_tab_to_pane(alpha, first_pane)
            .expect("move alpha back");
        assert_eq!(workspace.panes().len(), 1);
        assert_eq!(workspace.focused_tab().map(Tab::id), Some(alpha));
        assert_eq!(workspace.tab(alpha).map(Tab::note), Some(&note("alpha.md")));
        assert_eq!(workspace.tab(beta).map(Tab::note), Some(&note("beta.md")));
        let _ = second_pane;
    }

    #[test]
    fn moving_a_tab_to_a_pane_edge_splits_that_pane_on_that_side() {
        let mut workspace = Workspace::new();
        let alpha = workspace
            .open_note(note("alpha.md"), "Alpha")
            .expect("open alpha");
        let beta = workspace
            .open_note(note("beta.md"), "Beta")
            .expect("open beta");
        let first_pane = workspace.focused_pane_id();
        workspace
            .move_tab_to_split(alpha, first_pane, SplitAxis::Vertical, true)
            .expect("split alpha above");
        let panes: Vec<_> = workspace.panes();
        assert_eq!(panes.len(), 2);
        let first_ids = panes
            .first()
            .map(|pane| pane.tabs().iter().map(Tab::id).collect::<Vec<_>>());
        let second_ids = panes
            .get(1)
            .map(|pane| pane.tabs().iter().map(Tab::id).collect::<Vec<_>>());
        assert_eq!(first_ids, Some(vec![alpha]));
        assert_eq!(second_ids, Some(vec![beta]));
    }
}
