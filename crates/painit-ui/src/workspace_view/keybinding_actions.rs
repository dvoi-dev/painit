use super::*;

impl WorkspaceView {
    pub(super) fn editor_command_action(
        &mut self,
        action: &EditorCommandAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_editor_command(action.command, cx);
    }

    pub(super) fn merge_file_action(
        &mut self,
        _: &MergeFile,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_composer_merge(cx);
    }

    pub(super) fn extract_selection_action(
        &mut self,
        _: &ExtractSelection,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_composer_extract_selection(cx);
    }

    pub(super) fn extract_heading_action(
        &mut self,
        _: &ExtractHeading,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_composer_extract_heading(cx);
    }

    pub(super) fn flush_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.pending_focus.take() else {
            return;
        };
        let handle = self.focus_handle_for_target(target, cx);
        window.focus(&handle, cx);
    }

    /// Resolves a workspace focus target to its GPUI focus handle.
    pub(super) fn focus_handle_for_target(&self, target: FocusTarget, cx: &App) -> FocusHandle {
        match target {
            FocusTarget::Workspace | FocusTarget::ConfirmUnsaved => self.workspace_focus.clone(),
            FocusTarget::Editor => self.editor.read(cx).focus_handle(cx),
            FocusTarget::Welcome => self.welcome_input.read(cx).focus_handle(cx),
            FocusTarget::Palette => self.palette_input.read(cx).focus_handle(cx),
            FocusTarget::Dialog => self.dialog_input.read(cx).focus_handle(cx),
            FocusTarget::DialogSecond => self.dialog_second_input.read(cx).focus_handle(cx),
            FocusTarget::InlineRename => self.inline_rename_input.read(cx).focus_handle(cx),
            FocusTarget::Search => self.search_input.read(cx).focus_handle(cx),
            FocusTarget::VaultReplace => self.vault_replace_input.read(cx).focus_handle(cx),
            FocusTarget::Find => self.find_input.read(cx).focus_handle(cx),
            FocusTarget::Replace => self.replace_input.read(cx).focus_handle(cx),
            FocusTarget::Settings => self.settings_focus.clone(),
            FocusTarget::Conflict => self.conflict_focus.clone(),
            FocusTarget::GitCommit => self.git_message_input.read(cx).focus_handle(cx),
            FocusTarget::FileTree => self.file_tree_focus.clone(),
            FocusTarget::TagList => self.tag_list_focus.clone(),
            FocusTarget::BacklinkList => self.backlink_list_focus.clone(),
            FocusTarget::Graph => self.focused_graph_entity().map_or_else(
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
            FocusTarget::TabSwitcher => self.tab_switcher_focus.clone(),
        }
    }

    /// Cycles focus between the visible workspace regions: the left sidebar,
    /// the note area, and the right sidebar.
    pub(super) fn focus_next_region_action(
        &mut self,
        _: &FocusNextRegion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_focus_region(1, window, cx);
    }

    /// Cycles focus between the visible workspace regions in reverse.
    pub(super) fn focus_previous_region_action(
        &mut self,
        _: &FocusPreviousRegion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_focus_region(-1, window, cx);
    }

    /// The focus target each visible region hands focus to when cycling.
    fn focus_region_targets(&self) -> Vec<FocusTarget> {
        let mut regions = Vec::new();
        if !self.focus_mode && self.left_visible {
            let left = match self.sidebar_tab {
                SidebarTab::Files => Some(FocusTarget::FileTree),
                SidebarTab::Search => Some(FocusTarget::Search),
                SidebarTab::Tags => Some(FocusTarget::TagList),
                SidebarTab::Bookmarks | SidebarTab::Calendar => None,
            };
            if let Some(target) = left {
                regions.push(target);
            }
        }
        regions.push(self.note_focus_target());
        if !self.focus_mode && self.right_visible && self.note_pane == NotePane::Backlinks {
            regions.push(FocusTarget::BacklinkList);
        }
        regions
    }

    fn cycle_focus_region(
        &mut self,
        direction: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let regions = self.focus_region_targets();
        if regions.is_empty() {
            return;
        }
        let handles: Vec<FocusHandle> = regions
            .iter()
            .map(|target| self.focus_handle_for_target(*target, cx))
            .collect();
        let focused = window.focused(cx);
        let current =
            focused.and_then(|focused| handles.iter().position(|handle| *handle == focused));
        let len = isize::try_from(handles.len()).unwrap_or(isize::MAX);
        let next = match current {
            Some(index) => {
                let index = isize::try_from(index).unwrap_or(0);
                usize::try_from((index + direction).rem_euclid(len)).unwrap_or(0)
            }
            None if direction >= 0 => 0,
            None => handles.len().saturating_sub(1),
        };
        if let Some(handle) = handles.get(next) {
            window.focus(handle, cx);
        }
    }

    pub(super) fn command_palette(
        &mut self,
        _: &CommandPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette(PaletteMode::Commands, cx);
    }

    pub(super) fn quick_switch(
        &mut self,
        _: &QuickSwitch,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette(PaletteMode::Notes, cx);
    }

    pub(super) fn save_note_action(
        &mut self,
        _: &SaveNote,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_active(cx);
    }

    pub(super) fn toggle_preview_action(
        &mut self,
        _: &TogglePreview,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_preview(cx);
    }

    pub(super) fn toggle_left(
        &mut self,
        _: &ToggleLeftSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.left_visible = !self.left_visible;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    /// Moves focus out of a sidebar pane that stopped rendering so that
    /// workspace shortcuts keep dispatching.
    pub(super) fn redirect_sidebar_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(focused) = window.focused(cx) else {
            self.pending_focus = Some(self.note_focus_target());
            return;
        };
        let file_tree_hidden = !self.left_visible || self.sidebar_tab != SidebarTab::Files;
        let search_hidden = !self.left_visible || self.sidebar_tab != SidebarTab::Search;
        let search_focus = self.search_input.read(cx).focus_handle(cx);
        let vault_replace_focus = self.vault_replace_input.read(cx).focus_handle(cx);
        let tags_hidden = !self.left_visible || self.sidebar_tab != SidebarTab::Tags;
        let backlinks_hidden = !self.right_visible || self.note_pane != NotePane::Backlinks;
        if (file_tree_hidden && focused == self.file_tree_focus)
            || (search_hidden && focused == search_focus)
            || (search_hidden && focused == vault_replace_focus)
            || (tags_hidden && focused == self.tag_list_focus)
            || (backlinks_hidden && focused == self.backlink_list_focus)
        {
            self.sync_file_selection();
            self.pending_focus = Some(self.note_focus_target());
        }
    }

    /// Focus target for the active note: the source editor, or the workspace
    /// root when the focused tab renders a non-editable preview.
    pub(super) fn note_focus_target(&self) -> FocusTarget {
        if self.active_is_graph() {
            return FocusTarget::Graph;
        }
        if self
            .session
            .workspace()
            .focused_tab()
            .is_some_and(|tab| is_update_notes_note(tab.note()))
        {
            return FocusTarget::Workspace;
        }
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
    pub(super) fn has_visible_preview(&self) -> bool {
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

    pub(super) fn toggle_right(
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
    pub(super) fn redirect_right_sidebar_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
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

    pub(super) fn new_note_action(
        &mut self,
        _: &NewNote,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_dialog(DialogMode::NewNote, cx);
    }

    pub(super) fn split_right(
        &mut self,
        _: &SplitRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_pane(SplitAxis::Horizontal, cx);
    }

    pub(super) fn split_down(
        &mut self,
        _: &SplitDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_pane(SplitAxis::Vertical, cx);
    }

    pub(super) fn close_tab_action(
        &mut self,
        _: &CloseTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_focused_tab(cx);
    }

    pub(super) fn open_settings_action(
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

    pub(super) fn find_action(
        &mut self,
        _: &FindInNote,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_find(FindFocus::Find, cx);
    }

    pub(super) fn replace_action(
        &mut self,
        _: &ReplaceInNote,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_find(FindFocus::Replace, cx);
    }

    pub(super) fn close_overlay_action(
        &mut self,
        _: &CloseOverlay,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_rename.is_some() {
            self.cancel_inline_rename(cx);
            return;
        }
        if self.linking_source.take().is_some() {
            self.status = "Tab linking cancelled".to_owned();
            cx.notify();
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
            if matches!(self.overlay, Overlay::Dialog(DialogMode::Secret(_))) {
                self.clear_secret_dialog_inputs(cx);
            }
            self.overlay = Overlay::None;
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
            return;
        }
        if self.page_preview.is_some() {
            self.close_page_preview(cx);
            return;
        }
        if !self.slash_popover.is_empty() || !self.suggest_popover.is_empty() {
            self.slash_popover.clear();
            self.suggest_popover.clear();
            cx.notify();
            return;
        }
        // Nothing to close: Escape belongs to the focused editor.
        cx.propagate();
    }

    pub(super) fn conflict_reload_action(
        &mut self,
        _: &ConflictReload,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.overlay, Overlay::Conflict) {
            self.resolve_conflict(ConflictResolution::ReloadDisk, cx);
        }
    }

    pub(super) fn conflict_keep_local_action(
        &mut self,
        _: &ConflictKeepLocal,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.overlay, Overlay::Conflict) {
            self.resolve_conflict(ConflictResolution::KeepLocal, cx);
        }
    }

    pub(super) fn conflict_save_copy_action(
        &mut self,
        _: &ConflictSaveCopy,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.overlay, Overlay::Conflict) {
            self.resolve_conflict(ConflictResolution::SaveCopy, cx);
        }
    }

    pub(super) fn settings_up(
        &mut self,
        _: &SettingsUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plugin_selection = self.plugin_selection.saturating_sub(1);
        cx.notify();
    }

    pub(super) fn settings_down(
        &mut self,
        _: &SettingsDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.session.plugins().plugins.len();
        if count > 0 {
            self.plugin_selection = self
                .plugin_selection
                .saturating_add(1)
                .min(count.saturating_sub(1));
        }
        cx.notify();
    }

    pub(super) fn toggle_selected_plugin(
        &mut self,
        _: &ToggleSelectedPlugin,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Enter starts code. It must not do so while the plugin is out of sight.
        if self.settings_tab != SettingsTab::CommunityPlugins {
            return;
        }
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

    pub(super) fn focus_file_tree(
        &mut self,
        _: &FocusFileTree,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.prepare_file_tree_focus(cx);
    }

    pub(super) fn prepare_file_tree_focus(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn file_tree_up(
        &mut self,
        _: &FileTreeUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.move_file_selection(FileTreeStep::Previous);
        cx.notify();
    }

    pub(super) fn file_tree_down(
        &mut self,
        _: &FileTreeDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.move_file_selection(FileTreeStep::Next);
        cx.notify();
    }

    pub(super) fn file_tree_open(
        &mut self,
        _: &FileTreeOpen,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        let note = self
            .file_selection
            .clone()
            .or_else(|| self.session.active_note().cloned());
        if let Some(note) = note {
            if let Some(path) = self.file_tree_directory_path(&note) {
                self.toggle_folder_expanded(&path, cx);
                return;
            }
            if external_kind(std::path::Path::new(note.as_str())).is_some() {
                self.open_external(PathBuf::from(note.as_str()), cx);
            } else {
                self.open_note(note, cx);
            }
        }
    }

    /// Returns the folder path when `selection` names a visible directory row.
    fn file_tree_directory_path(&self, selection: &NoteId) -> Option<String> {
        self.sidebar_cache
            .file_tree
            .rows
            .iter()
            .find_map(|row| match row {
                FileTreeRow::Directory { path, .. } if path == selection.as_str() => {
                    Some(path.clone())
                }
                _ => None,
            })
    }

    /// The selectable path of a visible file-tree row.
    fn file_tree_row_selection(row: &FileTreeRow) -> Option<NoteId> {
        match row {
            FileTreeRow::Directory { path, .. } => NoteId::new(path.clone()).ok(),
            FileTreeRow::Note { note, .. } | FileTreeRow::External { note, .. } => {
                Some(note.clone())
            }
        }
    }

    /// Visible selectable rows with their rendered row index.
    fn visible_file_tree_selections(&self) -> Vec<(usize, NoteId)> {
        self.sidebar_cache
            .file_tree
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                Self::file_tree_row_selection(row).map(|selection| (index, selection))
            })
            .collect()
    }

    /// Whether the cached rows were built for the current index state.
    fn file_tree_rows_current(&self) -> bool {
        let index_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        self.sidebar_cache
            .file_tree
            .key
            .as_ref()
            .is_some_and(|key| key.index == index_key)
    }

    pub(super) fn ordered_note_ids(&mut self) -> &[NoteId] {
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

    pub(super) fn sync_file_selection(&mut self) {
        let selected = self.file_selection.clone();
        let active = self.session.active_note().cloned();
        let next = if self.file_tree_rows_current() {
            let visible: Vec<NoteId> = self
                .visible_file_tree_selections()
                .into_iter()
                .map(|(_, selection)| selection)
                .collect();
            if visible.is_empty() {
                None
            } else {
                resolve_file_selection(selected.as_ref(), active.as_ref(), &visible)
            }
        } else {
            let notes = self.ordered_note_ids();
            resolve_file_selection(selected.as_ref(), active.as_ref(), notes)
        };
        self.file_selection = next;
    }

    pub(super) fn move_file_selection(&mut self, step: FileTreeStep) {
        if self.file_tree_rows_current() {
            let selections = self.visible_file_tree_selections();
            if !selections.is_empty() {
                let selected = self.file_selection.clone();
                let active = self.session.active_note().cloned();
                let current = selected
                    .as_ref()
                    .and_then(|selected| {
                        selections
                            .iter()
                            .position(|(_, candidate)| candidate == selected)
                    })
                    .or_else(|| {
                        active.as_ref().and_then(|active| {
                            selections
                                .iter()
                                .position(|(_, candidate)| candidate == active)
                        })
                    });
                let len = selections.len();
                let next = match (current, step) {
                    (Some(current), FileTreeStep::Next) => (current + 1) % len,
                    (Some(current), FileTreeStep::Previous) => (current + len - 1) % len,
                    (None, FileTreeStep::Next) => 0,
                    (None, FileTreeStep::Previous) => len - 1,
                };
                let Some((row_index, selection)) = selections.get(next).cloned() else {
                    return;
                };
                self.file_selection = Some(selection);
                self.file_tree_scroll
                    .scroll_to_item(row_index, gpui::ScrollStrategy::Nearest);
                return;
            }
        }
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

    pub(super) fn open_vault_action(
        &mut self,
        _: &OpenVault,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_welcome(cx);
    }

    pub(super) fn next_tab_action(
        &mut self,
        _: &NextTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_tab(TabDirection::Next, cx);
    }

    pub(super) fn previous_tab_action(
        &mut self,
        _: &PreviousTab,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_tab(TabDirection::Previous, cx);
    }

    pub(super) fn palette_up(
        &mut self,
        _: &PaletteUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_palette_row(self.palette_selection.saturating_sub(1));
        cx.notify();
    }

    pub(super) fn palette_down(
        &mut self,
        _: &PaletteDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.ensure_palette_entries(cx).len();
        if count > 0 {
            self.select_palette_row(
                self.palette_selection
                    .saturating_add(1)
                    .min(count.saturating_sub(1)),
            );
        }
        cx.notify();
    }

    pub(super) fn palette_create(
        &mut self,
        _: &PaletteCreate,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.create_palette_note_from_query(cx);
    }

    pub(super) fn rename_active_note(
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
            if self.file_tree_directory_path(&selected).is_some() {
                self.start_inline_rename_folder(selected.as_str().to_owned(), cx);
            } else {
                self.start_inline_rename_note(selected, InlineRenameLocation::FileTree, cx);
            }
            return;
        }
        self.open_rename_dialog(cx);
    }

    pub(super) fn toggle_plugins(
        &mut self,
        _: &TogglePlugins,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.settings_tab = SettingsTab::CommunityPlugins;
        self.open_settings(cx);
    }

    pub(super) fn suggest_accept(
        &mut self,
        _: &SuggestAccept,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_suggestion(SuggestAcceptKind::Whole, window, cx);
    }

    pub(super) fn suggest_accept_inside(
        &mut self,
        _: &SuggestAcceptInside,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_suggestion(SuggestAcceptKind::Inside, window, cx);
    }

    pub(super) fn suggest_typed(
        &mut self,
        _: &SuggestTyped,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_suggestion(SuggestAcceptKind::Typed, window, cx);
    }

    pub(super) fn suggest_up(
        &mut self,
        _: &SuggestUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_suggestion(SuggestionStep::Up, window, cx);
    }

    pub(super) fn suggest_down(
        &mut self,
        _: &SuggestDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_suggestion(SuggestionStep::Down, window, cx);
    }

    pub(super) fn bookmark_active_action(
        &mut self,
        _: &BookmarkActive,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bookmark_active_note(cx);
    }

    pub(super) fn remove_bookmark_action(
        &mut self,
        _: &RemoveBookmark,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_active_bookmark(cx);
    }

    pub(super) fn show_backlinks_action(
        &mut self,
        _: &ShowBacklinks,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowBacklinks, cx);
    }

    pub(super) fn show_outline_action(
        &mut self,
        _: &ShowOutline,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowOutline, cx);
    }

    pub(super) fn show_tags_action(
        &mut self,
        _: &ShowTags,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowTags, cx);
    }

    pub(super) fn show_properties_action(
        &mut self,
        _: &ShowProperties,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowProperties, cx);
    }

    pub(super) fn show_all_properties_action(
        &mut self,
        _: &ShowAllProperties,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowAllProperties, cx);
    }

    pub(super) fn show_bookmarks_action(
        &mut self,
        _: &ShowBookmarks,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowBookmarks, cx);
    }

    /// Returns the cursor's line, its byte offset in the note, and the cursor
    /// column on that line.
    pub(super) fn suggest_line(&self, cx: &App) -> Option<(String, usize, usize)> {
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

    /// Recomputes the `/` slash menu, or the `[[`, `![[` or `#` suggestion
    /// list, for the caret.
    pub(super) fn refresh_suggestions(&mut self, cx: &Context<Self>) {
        let Some((line, _, column)) = self.suggest_line(cx) else {
            self.slash_popover.clear();
            self.suggest_popover.clear();
            return;
        };
        if let Some(triggered) = painit_core::slash::trigger(&line, column) {
            let rows = self.slash_rows(triggered.query);
            self.slash_popover.set_rows(rows);
            self.suggest_popover.clear();
            return;
        }
        self.slash_popover.clear();
        match self.suggestions_for_line(&line, column) {
            Some(next) => self.suggest_popover.set_rows(next),
            None => self.suggest_popover.clear(),
        }
    }

    fn suggestions_for_line(&self, line: &str, column: usize) -> Option<Vec<Suggestion>> {
        let triggered = suggest::trigger(line, column)?;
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
        let callouts = self.session.callout_registry();
        Some(suggest::suggestions_with_callouts(
            &triggered,
            &vault,
            Some(callouts.as_ref()),
        ))
    }

    /// Accepts the selected suggestion, or performs the key's normal editor
    /// action when no suggestion popup is open.
    pub(super) fn accept_suggestion(
        &mut self,
        accept: SuggestAcceptKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        if !self.slash_popover.is_empty() {
            self.accept_slash_at(self.slash_popover.selected(), cx);
            return;
        }
        if self.suggest_popover.is_empty() {
            if accept == SuggestAcceptKind::Inside && self.expand_snippet_tab(cx) {
                return;
            }
            // The Editor-scoped suggestion bindings shadow the text area's
            // InsertNewline and InsertTab bindings, so re-dispatch the action
            // the editor would have received and keep its smart list,
            // indentation, and submit behavior.
            let action = editor_fallback_action(accept);
            window.dispatch_action(action, cx);
            return;
        }
        self.accept_suggestion_at(self.suggest_popover.selected(), accept, cx);
    }

    /// Accepts the suggestion at `index`.
    pub(super) fn accept_suggestion_at(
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
        self.editor.update(cx, |editor, cx| {
            let cursor = start.saturating_add(editor.insert_into_text(
                start..end,
                &insertion.text,
                insertion.cursor,
                cx,
            ));
            editor.set_selection(cursor, cursor, cx);
        });
        self.suggest_popover.clear();
        cx.notify();
    }

    /// Moves the selected suggestion, or the caret when no popup is open.
    pub(super) fn move_suggestion(
        &mut self,
        step: SuggestionStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.slash_popover.is_empty() {
            let delta = match step {
                SuggestionStep::Up => -1,
                SuggestionStep::Down => 1,
            };
            self.slash_popover.select(delta);
            cx.notify();
            return;
        }
        if self.suggest_popover.is_empty() {
            // The Editor-scoped bindings shadow the text area's MoveUp/MoveDown
            // bindings, so dispatch the real actions: they skip folded lines
            // and keep the preferred column.
            window.dispatch_action(editor_vertical_action(step), cx);
            return;
        }
        let delta = match step {
            SuggestionStep::Up => -1,
            SuggestionStep::Down => 1,
        };
        self.suggest_popover.select(delta);
        cx.notify();
    }
}

/// Direction of a suggestion-popover keyboard step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SuggestionStep {
    Up,
    Down,
}

/// The text area action an accept key performs when no suggestion is open.
pub(super) fn editor_fallback_action(accept: SuggestAcceptKind) -> Box<dyn gpui::Action> {
    match accept {
        SuggestAcceptKind::Inside => Box::new(crate::text_area::InsertTab),
        SuggestAcceptKind::Whole | SuggestAcceptKind::Typed => {
            Box::new(crate::text_area::InsertNewline)
        }
    }
}

/// The text area action an arrow key performs when no suggestion is open.
pub(super) fn editor_vertical_action(step: SuggestionStep) -> Box<dyn gpui::Action> {
    match step {
        SuggestionStep::Up => Box::new(crate::text_area::MoveUp),
        SuggestionStep::Down => Box::new(crate::text_area::MoveDown),
    }
}
