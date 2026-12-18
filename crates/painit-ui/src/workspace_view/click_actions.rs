use super::*;

impl WorkspaceView {
    pub(super) fn open_vault_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self.welcome_input.read(cx).content().to_owned();
        self.begin_open_vault(PathBuf::from(path), cx);
    }

    pub(super) fn save_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_active(cx);
    }

    pub(super) fn preview_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_preview(cx);
    }

    pub(super) fn palette_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette(PaletteMode::Commands, cx);
    }

    pub(super) fn quick_switch_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette(PaletteMode::Notes, cx);
    }

    pub(super) fn settings_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(cx);
    }

    pub(super) fn new_note_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_dialog(DialogMode::NewNote, cx);
    }

    pub(super) fn find_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_find(FindFocus::Find, cx);
    }

    pub(super) fn toggle_folder_expanded(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.expanded_folders.remove(path) {
            self.expanded_folders.insert(path.to_owned());
        }
        self.folder_state_version = self.folder_state_version.wrapping_add(1);
        cx.notify();
    }

    pub(super) fn all_folder_paths(&self) -> BTreeSet<String> {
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

    pub(super) fn any_folder_expanded(&self) -> bool {
        self.all_folder_paths()
            .into_iter()
            .any(|folder| self.expanded_folders.contains(&folder))
    }

    pub(super) fn toggle_all_folders(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn expand_folder_and_ancestors(&mut self, folder: &str) {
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

    pub(super) fn record_created_folder(&mut self, folder: &str) {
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

    pub(super) fn rail_sidebar_clicked(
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

    pub(super) fn sidebar_files_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Files;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    pub(super) fn sidebar_search_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Search;
        self.pending_focus = Some(FocusTarget::Search);
        cx.notify();
    }

    /// Opens the left sidebar on search and focuses one of its inputs.
    pub(super) fn open_search_sidebar(&mut self, target: FocusTarget, cx: &mut Context<Self>) {
        self.left_visible = true;
        self.sidebar_tab = SidebarTab::Search;
        self.pending_focus = Some(target);
        cx.notify();
    }

    pub(super) fn sidebar_tags_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Tags;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    pub(super) fn sidebar_bookmarks_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_tab = SidebarTab::Bookmarks;
        self.redirect_sidebar_focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_settings_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_hotkey_recording(cx);
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    pub(super) fn close_settings_clicked_for_backdrop(&mut self, cx: &mut Context<Self>) {
        self.cancel_hotkey_recording(cx);
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    pub(super) fn cancel_dialog_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    pub(super) fn confirm_unsaved_save(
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
                        self.schedule_index_cache_flush(cx);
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
                    self.close_popout_windows(cx);
                    self.flush_index_cache_now();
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
        self.sync_popouts_from_session(cx);
        cx.notify();
    }

    pub(super) fn save_all_dirty_notes(&mut self, cx: &mut Context<Self>) -> bool {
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
                self.sync_popouts_from_session(cx);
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
                    self.sync_popouts_from_session(cx);
                    return false;
                }
                Err(error) => {
                    self.status = error.to_string();
                    self.sync_popouts_from_session(cx);
                    return false;
                }
            }
        }
        let clean = !self.has_unsaved_changes();
        self.sync_popouts_from_session(cx);
        clean
    }

    pub(super) fn confirm_unsaved_discard(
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
                self.close_popout_windows(cx);
                self.flush_index_cache_now();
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
        self.sync_popouts_from_session(cx);
        cx.notify();
    }

    pub(super) fn confirm_unsaved_cancel(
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

    pub(super) fn pending_unsaved_action(&self) -> Option<UnsavedAction> {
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

    pub(super) fn confirm_dialog_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let content = self.dialog_input.read(cx).content().to_owned();
        self.submit_dialog(content, cx);
    }

    pub(super) fn confirm_create_link_clicked(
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

    pub(super) fn create_link_note(&mut self, target: String, cx: &mut Context<Self>) {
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

    pub(super) fn close_find_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_visible = false;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    pub(super) fn find_next_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_next(cx);
    }

    pub(super) fn replace_one_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_current(cx);
    }

    pub(super) fn replace_all_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_all(cx);
    }
}
