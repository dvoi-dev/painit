use super::audio_actions::CloseRoute;
use super::autosave::SaveTrigger;
use super::*;

/// `names` as one line, shortened after the first few.
fn list_names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    const SHOWN: usize = 5;
    let names: Vec<&str> = names.collect();
    let shown = names
        .iter()
        .take(SHOWN)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().checked_sub(SHOWN) {
        Some(rest) if rest > 0 => format!("{shown} and {rest} more"),
        _ => shown,
    }
}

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

    /// Returns the vault-relative path of a note or attachment shown in the tree.
    pub(super) fn tree_path_for_note(&self, note: &NoteId) -> Option<String> {
        if is_graph_view_note(note) {
            return None;
        }
        if let Some(path) = self.session.note_path(note) {
            return Some(path.as_str().to_owned());
        }
        let external = note.as_str();
        external_kind(std::path::Path::new(external)).map(|_| external.to_owned())
    }

    /// Returns the active file's vault-relative path when it is shown in the tree.
    pub(super) fn active_tree_path(&self) -> Option<String> {
        let note = self.session.active_note()?;
        self.tree_path_for_note(note)
    }

    /// Copies text to the clipboard and closes any open menu.
    fn copy_path_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        self.status = format!("Copied {label}");
        cx.notify();
    }

    /// Copies `relative` as a vault-relative path.
    pub(super) fn copy_vault_path(&mut self, relative: &str, cx: &mut Context<Self>) {
        self.copy_path_text(relative.to_owned(), "vault path", cx);
    }

    /// Copies `relative` as a vault URL.
    pub(super) fn copy_obsidian_url(&mut self, relative: &str, cx: &mut Context<Self>) {
        let Some(vault) = self.session.vault().map(|vault| vault.name().to_owned()) else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        let url = obsidian_open_url(&vault, relative);
        self.copy_path_text(url, "Obsidian URL", cx);
    }

    /// Copies `relative` as an absolute system path.
    pub(super) fn copy_system_path(&mut self, relative: &str, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        let path = system_path(&root, relative);
        self.copy_path_text(path, "system path", cx);
    }

    /// Opens `relative` in the operating system's default app.
    pub(super) fn open_path_in_default_app(&mut self, relative: &str, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        self.overlay = Overlay::None;
        match self.backend.open_in_default_app(&root, relative) {
            Ok(()) => self.status = format!("Opened {relative} in default app"),
            Err(error) => self.status = error.to_string(),
        }
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    /// Reveals `relative` in the operating system's file manager.
    pub(super) fn show_path_in_system_explorer(&mut self, relative: &str, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        self.overlay = Overlay::None;
        match self.backend.show_in_system_explorer(&root, relative) {
            Ok(()) => self.status = format!("Showing {relative} in system explorer"),
            Err(error) => self.status = error.to_string(),
        }
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    /// Returns whether any visible note, attachment, or folder already uses `path`.
    pub(super) fn vault_path_is_taken(&self, path: &str) -> bool {
        if self.all_folder_paths().contains(path) {
            return true;
        }
        if self
            .session
            .vault_root()
            .is_some_and(|root| self.backend.vault_entry_exists(root, path))
        {
            return true;
        }
        if self
            .session
            .note_paths()
            .iter()
            .any(|note| note.as_str() == path)
        {
            return true;
        }
        self.session.index().is_some_and(|index| {
            index.attachments().any(|attachment| attachment == path)
                || index.notes().any(|note| note.path().as_str() == path)
        })
    }

    /// Creates an `Untitled` folder in `parent` and starts inline renaming it.
    pub(super) fn create_folder_and_rename(
        &mut self,
        parent: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        let parent = parent.unwrap_or_default();
        let parent = parent.trim_matches('/').to_owned();
        let path = painit_core::paste::unique_name("Untitled", "", |candidate| {
            self.vault_path_is_taken(&join_folder_child(&parent, candidate))
        });
        let folder_path = join_folder_child(&parent, &path);
        match self.session.create_folder(&folder_path) {
            Ok(()) => {
                self.record_created_folder(&folder_path);
                self.expand_folder_and_ancestors(&parent);
                self.start_inline_rename_folder(folder_path, cx);
            }
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
            }
        }
    }

    /// Creates a new canvas or base in `parent` and opens it.
    pub(super) fn create_external_in_folder(
        &mut self,
        kind: ExternalKind,
        parent: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        let parent = parent.unwrap_or_default();
        let parent = parent.trim_matches('/').to_owned();
        let (stem, extension, bytes) = match kind {
            ExternalKind::Canvas => (
                "Untitled",
                "canvas",
                painit_core::settings::Canvas::default()
                    .to_json()
                    .into_bytes(),
            ),
            ExternalKind::Bases => ("Untitled", "base", Vec::new()),
            ExternalKind::Pdf | ExternalKind::Unsupported => return,
        };
        let name = painit_core::paste::unique_name(stem, extension, |candidate| {
            self.vault_path_is_taken(&join_folder_child(&parent, candidate))
        });
        let path = join_folder_child(&parent, &name);
        match self.session.create_vault_file(&path, &bytes) {
            Ok(()) => {
                if !parent.is_empty() {
                    self.expand_folder_and_ancestors(&parent);
                }
                self.open_external(PathBuf::from(path), cx);
                self.sidebar_cache.file_tree.key = None;
                cx.notify();
            }
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
            }
        }
    }

    /// Turns automatic reveal of the active file on or off.
    pub(super) fn toggle_auto_reveal(&mut self, cx: &mut Context<Self>) {
        self.auto_reveal_active_file = !self.auto_reveal_active_file;
        if self.auto_reveal_active_file {
            self.revealed_active_note = None;
            self.status = "Auto reveal enabled".to_owned();
        } else {
            self.status = "Auto reveal disabled".to_owned();
        }
        cx.notify();
    }

    /// Selects one of the six file-explorer sort orders.
    pub(super) fn set_file_sort(&mut self, order: FileSortOrder, cx: &mut Context<Self>) {
        if self.file_sort != order {
            self.file_sort = order;
            self.sidebar_cache.file_tree.key = None;
            self.status = format!("Sort order: {}", order.label());
            cx.notify();
        }
    }

    /// Expands the active file's folder and scrolls it into view.
    pub(super) fn reveal_active_file(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(path) = self.tree_path_for_note(&note) else {
            return;
        };
        if let Some(parent) = std::path::Path::new(&path).parent() {
            let parent = parent.to_string_lossy().replace('\\', "/");
            if !parent.is_empty() {
                self.expand_folder_and_ancestors(&parent);
            }
        }
        self.left_visible = true;
        self.sidebar_tab = SidebarTab::Files;
        self.file_selection = Some(note.clone());
        self.pending_file_tree_scroll = Some(note.clone());
        self.revealed_active_note = Some(note);
        self.folder_state_version = self.folder_state_version.wrapping_add(1);
        cx.notify();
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

    pub(super) fn expand_all_folders(&mut self, cx: &mut Context<Self>) {
        let folders = self.all_folder_paths();
        if folders.is_empty() {
            return;
        }
        if folders
            .iter()
            .all(|folder| self.expanded_folders.contains(folder))
        {
            return;
        }
        self.expanded_folders.extend(folders);
        self.folder_state_version = self.folder_state_version.wrapping_add(1);
        cx.notify();
    }

    pub(super) fn collapse_all_folders(&mut self, cx: &mut Context<Self>) {
        if self.expanded_folders.is_empty() {
            return;
        }
        self.expanded_folders.clear();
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
            SidebarTab::Calendar => self.sidebar_calendar_clicked(window, cx),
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

    pub(super) fn sidebar_calendar_clicked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Calendar;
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
        self.close_settings_window(cx);
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    pub(super) fn close_settings_clicked_for_backdrop(&mut self, cx: &mut Context<Self>) {
        self.cancel_hotkey_recording(cx);
        self.close_settings_window(cx);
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
        if matches!(self.overlay, Overlay::Dialog(DialogMode::Secret(_))) {
            self.clear_secret_dialog_inputs(cx);
        }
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
                                path: path.as_str().to_owned(),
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
            UnsavedAction::CloseTabs { tabs, close_pane } => {
                self.save_and_close_tabs(tabs, close_pane, cx);
            }
            UnsavedAction::CloseWindow => {
                if self.save_recordings_before_close(CloseRoute::Window, cx)
                    && self.flush_pending_edits(cx)
                {
                    self.close_workspace_windows(cx);
                    self.flush_index_cache_now();
                    window.remove_window();
                }
            }
            UnsavedAction::OpenVault(path) => {
                if self.flush_pending_edits(cx) {
                    self.start_open_vault(path, cx);
                }
            }
        }
        if self.conflict.is_none() && self.pending_focus.is_none() {
            self.pending_focus = Some(self.note_focus_target());
        }
        self.sync_workspace_windows_from_session(cx);
        cx.notify();
    }

    /// Writes every dirty view and note, going on past failures.
    ///
    /// `blocked` notes are not attempted, and `failed` holds the notes that
    /// already failed with their errors.
    pub(super) fn save_all_dirty_notes(
        &mut self,
        trigger: SaveTrigger,
        blocked: &[NoteId],
        mut failed: Vec<(NoteId, String)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let skip: BTreeSet<NoteId> = blocked
            .iter()
            .chain(failed.iter().map(|(note, _)| note))
            .cloned()
            .collect();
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
            if !skip.contains(&note) && !self.save_external(&note, cx) {
                failed.push((note, self.status.clone()));
            }
        }
        for note in self.session.dirty_notes() {
            if !skip.contains(&note) && !self.save_note_draft(&note, trigger, cx) {
                failed.push((note, self.status.clone()));
            }
        }
        // A conflict has its own dialog and message.
        if self.conflict.is_none()
            && let Some((_, error)) = failed.first()
        {
            let names = list_names(failed.iter().map(|(note, _)| note.as_str()));
            self.status = format!("Could not save {names}: {error}");
        }
        let clean = self.conflict.is_none() && failed.is_empty() && !self.has_unsaved_changes();
        self.sync_workspace_windows_from_session(cx);
        clean
    }

    /// The files that still hold unsaved edits, for messages.
    pub(super) fn unsaved_names(&self) -> String {
        let notes: BTreeSet<NoteId> = self
            .session
            .dirty_notes()
            .into_iter()
            .chain(self.dirty_externals.iter().cloned())
            .collect();
        list_names(notes.iter().map(NoteId::as_str))
    }

    /// Drops the unsaved edits of canvases and other file views, showing what
    /// is on disk again.
    fn discard_external_edits(&mut self, cx: &mut Context<Self>) {
        let dirty: Vec<_> = self
            .canvas_views
            .iter()
            .filter(|(note, view)| self.dirty_externals.contains(*note) || view.read(cx).is_dirty())
            .map(|(note, view)| (note.clone(), view.clone()))
            .collect();
        for (note, view) in dirty {
            view.update(cx, crate::canvas_view::CanvasView::reload_from_disk);
            self.set_note_tabs_dirty(&note, TabDirty::Clean);
        }
        self.dirty_externals.clear();
    }

    /// Closes the window without saving notes. A recording is still saved
    /// first; returns whether the window was removed.
    pub(super) fn close_discarding_notes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.save_recordings_before_close(CloseRoute::DiscardingNotes, cx) {
            return false;
        }
        self.session.discard_all_drafts();
        self.note_histories.clear();
        self.preview_cache.clear();
        self.conflict = None;
        self.pending_conflicts.clear();
        self.close_workspace_windows(cx);
        self.flush_index_cache_now();
        window.remove_window();
        true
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
            UnsavedAction::CloseTabs { tabs, close_pane } => {
                for note in self.notes_closed_by_tabs(&tabs) {
                    self.session.discard_draft(&note);
                    self.note_histories.remove(&note);
                    self.preview_cache.remove(&note);
                }
                self.finish_close_tabs(tabs, close_pane, cx);
                self.status = "Discarded changes and closed tabs".to_owned();
            }
            UnsavedAction::CloseWindow => {
                if !self.close_discarding_notes(window, cx) {
                    return;
                }
            }
            UnsavedAction::OpenVault(path) => {
                self.session.discard_all_drafts();
                self.discard_external_edits(cx);
                self.note_histories.clear();
                self.preview_cache.clear();
                self.start_open_vault(path, cx);
            }
        }
        if self.conflict.is_none() && self.pending_focus.is_none() {
            self.pending_focus = Some(self.note_focus_target());
        }
        self.sync_workspace_windows_from_session(cx);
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

    /// Flushes pending edits and answers whether the window may close now.
    ///
    /// When a conflict or write error leaves edits unsaved, the confirmation
    /// dialog stays available as a fallback.
    pub fn request_close_window(&mut self, cx: &mut Context<Self>) -> bool {
        if self.conflict.is_some() {
            let _ = self.block_for_conflict(cx);
            return false;
        }
        if self.block_while_replacing(cx) {
            return false;
        }
        if !self.save_recordings_before_close(CloseRoute::Window, cx) {
            return false;
        }
        if self.flush_pending_edits(cx) {
            self.flush_window_state_now(cx);
            self.close_workspace_windows(cx);
            self.flush_index_cache_now();
            return true;
        }
        if self.conflict.is_some() {
            self.sync_workspace_windows_from_session(cx);
            cx.notify();
            return false;
        }
        self.overlay = Overlay::ConfirmUnsaved(UnsavedAction::CloseWindow);
        self.pending_focus = Some(FocusTarget::ConfirmUnsaved);
        self.status = format!(
            "Save changes before closing? Unsaved: {}",
            self.unsaved_names()
        );
        self.sync_workspace_windows_from_session(cx);
        cx.notify();
        false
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
        match NotePath::parse(&self.new_note_path(&candidate)) {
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

    pub(super) fn find_previous_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_previous(cx);
    }

    pub(super) fn find_all_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_all(cx);
    }

    pub(super) fn toggle_find_regex_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_regex = !self.find_regex;
        cx.notify();
    }

    pub(super) fn toggle_find_case_clicked(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_case_sensitive = !self.find_case_sensitive;
        cx.notify();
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
