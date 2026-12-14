use super::*;

impl WorkspaceView {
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

    pub(super) fn apply_startup_action(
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

    pub(super) fn begin_open_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    pub(super) fn start_open_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    pub(super) fn finish_open_vault(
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
    pub(super) fn apply_vault_settings(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn live_embed_resolver(&self) -> Option<Rc<dyn crate::preview::EmbedResolver>> {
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

    pub(super) fn start_watcher(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn handle_change_batch(&mut self, batch: VaultChangeBatch, cx: &mut Context<Self>) {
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

    pub(super) fn request_resync(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn finish_resync(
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
    pub(super) fn record_watcher_diagnostic(&mut self, message: impl Into<SharedString>) {
        let message = message.into();
        if self.watcher_diagnostics.contains(&message) {
            return;
        }
        if self.watcher_diagnostics.len() >= MAX_WATCHER_DIAGNOSTICS {
            let _dropped = self.watcher_diagnostics.pop_front();
        }
        self.watcher_diagnostics.push_back(message);
    }

    pub(super) fn queue_conflict(&mut self, conflict: ConflictNotice, cx: &mut Context<Self>) {
        self.pending_conflicts.push_back(conflict);
        self.show_next_conflict(cx);
    }

    pub(super) fn block_for_conflict(&mut self, cx: &mut Context<Self>) -> bool {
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
    pub(super) fn block_for_overlay(&mut self, cx: &mut Context<Self>) -> bool {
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

    pub(super) fn show_next_conflict(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn track_active_heading(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn on_editor_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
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

    pub(super) fn commit_active_preedit(&mut self, cx: &mut Context<Self>) {
        if self.loaded_note.is_some() {
            self.editor.update(cx, TextArea::commit_preedit);
        }
    }

    pub(super) fn sync_editor(&mut self, mode: EditorSyncMode, cx: &mut Context<Self>) {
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

    pub(super) fn apply_theme_to_inputs(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_note(&mut self, note: NoteId, cx: &mut Context<Self>) {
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

    pub(super) fn activate_tab(&mut self, tab: TabId, note: NoteId, cx: &mut Context<Self>) {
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

    pub(super) fn focus_pane(&mut self, pane_id: PaneId, cx: &mut Context<Self>) {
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

    pub(super) fn close_tab(&mut self, tab: TabId, note: &NoteId, cx: &mut Context<Self>) {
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

    pub(super) fn finish_close_tab(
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

    pub(super) fn save_active(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn resolve_conflict(
        &mut self,
        resolution: ConflictResolution,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn toggle_preview(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn create_note(&mut self, path: NotePath, cx: &mut Context<Self>) {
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

    pub(super) fn rename_note(&mut self, note: &NoteId, path: NotePath, cx: &mut Context<Self>) {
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

    pub(super) fn duplicate_note(&mut self, note: &NoteId, path: NotePath, cx: &mut Context<Self>) {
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

    pub(super) fn delete_note(&mut self, note: &NoteId, cx: &mut Context<Self>) {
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

    pub(super) fn delete_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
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

    pub(super) fn rename_folder(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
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

    pub(super) fn toggle_task_line(&mut self, line: usize, cx: &mut Context<Self>) {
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

    pub(super) fn move_note_to_directory(
        &mut self,
        note: &NoteId,
        directory: &str,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn open_link(&mut self, target: String, cx: &mut Context<Self>) {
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

    pub(super) fn split_pane(&mut self, axis: SplitAxis, cx: &mut Context<Self>) {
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

    pub(super) fn close_focused_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.session.workspace().focused_tab().cloned() else {
            self.status = "No tab is focused".to_owned();
            cx.notify();
            return;
        };
        self.close_tab(tab.id(), tab.note(), cx);
    }

    pub(super) fn open_daily_note(&mut self, day_offset: i64, cx: &mut Context<Self>) {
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

    pub(super) fn open_daily_step(&mut self, step: DailyStep, cx: &mut Context<Self>) {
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

    pub(super) fn daily_note_path(&self, day_offset: i64) -> Result<NotePath, String> {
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

    pub(super) fn expand_template(&self, template: &str, title: &str) -> String {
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

    pub(super) fn open_random_note(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn create_unique_note(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_slides(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_popout(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_recovery(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn select_recovery(&mut self, index: usize, cx: &mut Context<Self>) {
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

    pub(super) fn restore_recovery(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn delete_recovery(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn toggle_active_pin(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) else {
            self.status = "No tab is focused".to_owned();
            cx.notify();
            return;
        };
        self.toggle_tab_pin(tab, cx);
    }

    pub(super) fn toggle_tab_pin(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self.pinned_tabs.remove(&tab) {
            self.status = "Tab unpinned".to_owned();
        } else {
            self.pinned_tabs.insert(tab);
            self.status = "Tab pinned".to_owned();
        }
        cx.notify();
    }

    pub(super) fn save_workspace(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn load_workspace(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn toggle_stacked_tabs(&mut self, cx: &mut Context<Self>) {
        self.stacked_tabs = !self.stacked_tabs;
        self.status = if self.stacked_tabs {
            "Stacked tabs".to_owned()
        } else {
            "Tabs".to_owned()
        };
        cx.notify();
    }

    pub(super) fn toggle_pin_action(
        &mut self,
        _: &TogglePin,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_active_pin(cx);
    }

    pub(super) fn toggle_stacked_action(
        &mut self,
        _: &ToggleStackedTabs,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_stacked_tabs(cx);
    }

    pub(super) fn open_help_action(
        &mut self,
        _: &OpenHelp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_help(cx);
    }

    pub(super) fn goto_tab1_action(
        &mut self,
        _: &GotoTab1,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(1, cx);
    }

    pub(super) fn goto_tab2_action(
        &mut self,
        _: &GotoTab2,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(2, cx);
    }

    pub(super) fn goto_tab3_action(
        &mut self,
        _: &GotoTab3,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(3, cx);
    }

    pub(super) fn goto_tab4_action(
        &mut self,
        _: &GotoTab4,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(4, cx);
    }

    pub(super) fn goto_tab5_action(
        &mut self,
        _: &GotoTab5,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(5, cx);
    }

    pub(super) fn goto_tab6_action(
        &mut self,
        _: &GotoTab6,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(6, cx);
    }

    pub(super) fn goto_tab7_action(
        &mut self,
        _: &GotoTab7,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(7, cx);
    }

    pub(super) fn goto_tab8_action(
        &mut self,
        _: &GotoTab8,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto_tab(8, cx);
    }

    pub(super) fn cycle_tab(&mut self, direction: TabDirection, cx: &mut Context<Self>) {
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

    pub(super) fn open_palette(&mut self, mode: PaletteMode, cx: &mut Context<Self>) {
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

    pub(super) fn on_palette_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
        match event {
            TextAreaEvent::Changed { .. } => {
                self.palette_selection = 0;
                cx.notify();
            }
            TextAreaEvent::Submitted { .. } => self.execute_palette_selection(cx),
            TextAreaEvent::LinkActivated { .. } => {}
        }
    }

    pub(super) fn ensure_palette_entries(&mut self, cx: &Context<Self>) -> &[PaletteEntry] {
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

    pub(super) fn build_palette_entries(
        &self,
        mode: PaletteMode,
        query: &str,
    ) -> Vec<PaletteEntry> {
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

    pub(super) fn execute_palette_selection(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn execute_palette_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let entry = self.ensure_palette_entries(cx).get(index).cloned();
        if let Some(entry) = entry {
            self.overlay = Overlay::None;
            self.execute_action(entry.action, cx);
        }
    }

    pub(super) fn execute_action(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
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

    pub(super) fn execute_core(&mut self, command: CoreCommand, cx: &mut Context<Self>) {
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

    pub(super) fn open_welcome(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_dialog(&mut self, mode: DialogMode, cx: &mut Context<Self>) {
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

    pub(super) fn open_rename_dialog(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn start_inline_rename_note(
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

    pub(super) fn start_inline_rename_folder(&mut self, path: String, cx: &mut Context<Self>) {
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

    pub(super) fn cancel_inline_rename(&mut self, cx: &mut Context<Self>) {
        if self.inline_rename.take().is_some() {
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
        }
    }

    pub(super) fn commit_inline_rename(&mut self, raw: &str, cx: &mut Context<Self>) {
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

    pub(super) fn render_inline_rename_box(&self, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn apply_default_view(&mut self, tab: TabId) {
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

    pub(super) fn open_help(&mut self, cx: &mut Context<Self>) {
        if self.block_for_conflict(cx) {
            return;
        }
        self.overlay = Overlay::Help;
        self.pending_focus = Some(FocusTarget::Workspace);
        cx.notify();
    }

    pub(super) fn goto_tab(&mut self, index: usize, cx: &mut Context<Self>) {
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

    pub(super) fn render_help(&self, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_graph(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_graph_action(
        &mut self,
        _: &OpenGraph,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_graph(cx);
    }

    pub(super) fn open_external(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    pub(super) fn save_external(&mut self, note: &NoteId, cx: &mut Context<Self>) -> bool {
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

    pub(super) fn set_note_tabs_dirty(&mut self, note: &NoteId, change: TabDirty) {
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

    pub(super) fn track_external_dirty(&mut self, note: &NoteId, change: TabDirty) {
        if change.is_dirty() {
            self.dirty_externals.insert(note.clone());
        } else {
            self.dirty_externals.remove(note);
        }
    }

    pub(super) fn render_external(&self, note: &NoteId) -> Option<AnyElement> {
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

    pub(super) fn submit_dialog(&mut self, content: String, cx: &mut Context<Self>) {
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

    pub(super) fn open_find(&mut self, focus: FindFocus, cx: &mut Context<Self>) {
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

    pub(super) fn find_next(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        if query.is_empty() {
            return;
        }
        self.editor
            .update(cx, |editor, cx| editor.select_next_match(&query, cx));
        cx.notify();
    }

    pub(super) fn replace_current(&mut self, cx: &mut Context<Self>) {
        let replacement = self.replace_input.read(cx).content().to_owned();
        self.editor
            .update(cx, |editor, cx| editor.replace_selection(&replacement, cx));
        cx.notify();
    }

    pub(super) fn replace_all(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn refresh_plugin_panels(
        &mut self,
        scope: PanelRefreshScope,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn remove_plugin_panel_state(&mut self, plugin: &PluginId) {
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

    pub(super) fn spawn_plugin_panel(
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

    pub(super) fn apply_plugin_panel(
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

    pub(super) fn ensure_plugin_inputs(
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

    pub(super) fn dispatch_plugin_input(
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

    pub(super) fn handle_plugin_event(
        &mut self,
        plugin: PluginId,
        event: UiEvent,
        cx: &mut Context<Self>,
    ) {
        self.spawn_plugin_event(plugin, event, PluginEventFeedback::StatusOnOk, cx);
    }

    pub(super) fn spawn_plugin_event(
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

    pub(super) fn toggle_plugin(
        &mut self,
        plugin: PluginId,
        toggle: PluginToggle,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn flush_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if (file_tree_hidden && focused == self.file_tree_focus)
            || (search_hidden && focused == search_focus)
        {
            self.sync_file_selection();
            self.pending_focus = Some(self.note_focus_target());
        }
    }

    /// Focus target for the active note: the source editor, or the workspace
    /// root when the focused tab renders a non-editable preview.
    pub(super) fn note_focus_target(&self) -> FocusTarget {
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
            if external_kind(std::path::Path::new(note.as_str())).is_some() {
                self.open_external(PathBuf::from(note.as_str()), cx);
            } else {
                self.open_note(note, cx);
            }
        }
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
        let notes = self.ordered_note_ids();
        let next = resolve_file_selection(selected.as_ref(), active.as_ref(), notes);
        self.file_selection = next;
    }

    pub(super) fn move_file_selection(&mut self, step: FileTreeStep) {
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
        self.palette_selection = self.palette_selection.saturating_sub(1);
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
            self.palette_selection = self
                .palette_selection
                .saturating_add(1)
                .min(count.saturating_sub(1));
        }
        cx.notify();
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
            self.start_inline_rename_note(selected, InlineRenameLocation::FileTree, cx);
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
        self.open_settings(cx);
    }

    pub(super) fn suggest_accept(
        &mut self,
        _: &SuggestAccept,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_suggestion(SuggestAcceptKind::Whole, cx);
    }

    pub(super) fn suggest_accept_inside(
        &mut self,
        _: &SuggestAcceptInside,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_suggestion(SuggestAcceptKind::Inside, cx);
    }

    pub(super) fn suggest_typed(
        &mut self,
        _: &SuggestTyped,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_suggestion(SuggestAcceptKind::Typed, cx);
    }

    pub(super) fn suggest_up(
        &mut self,
        _: &SuggestUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_suggestion(-1, cx);
    }

    pub(super) fn suggest_down(
        &mut self,
        _: &SuggestDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_suggestion(1, cx);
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

    /// Recomputes the `[[`, `![[` or `#` suggestion list for the caret.
    pub(super) fn refresh_suggestions(&mut self, cx: &Context<Self>) {
        match self.compute_suggestions(cx) {
            Some(next) => self.suggest_popover.set_rows(next),
            None => self.suggest_popover.clear(),
        }
    }

    /// Returns the suggestion rows for the caret, if a suggester fired.
    pub(super) fn compute_suggestions(&self, cx: &Context<Self>) -> Option<Vec<Suggestion>> {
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
    pub(super) fn accept_suggestion(&mut self, accept: SuggestAcceptKind, cx: &mut Context<Self>) {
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
        let cursor = start.saturating_add(insertion.cursor);
        self.editor.update(cx, |editor, cx| {
            editor.replace_text_at(start..end, &insertion.text, cx);
            editor.set_selection(cursor, cursor, cx);
        });
        self.suggest_popover.clear();
        cx.notify();
    }

    /// Moves the selected suggestion, or the caret when no popup is open.
    pub(super) fn move_suggestion(&mut self, delta: i32, cx: &mut Context<Self>) {
        if self.suggest_popover.is_empty() {
            self.move_caret_vertically(delta, cx);
            return;
        }
        self.suggest_popover.select(delta);
        cx.notify();
    }

    /// Moves the caret one line up or down.
    pub(super) fn move_caret_vertically(&mut self, delta: i32, cx: &mut Context<Self>) {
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
