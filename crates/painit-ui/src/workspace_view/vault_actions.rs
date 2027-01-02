use super::*;

/// Vault-relative paths touched by a watcher batch.
fn changed_vault_paths(changes: &[VaultChange]) -> Vec<String> {
    let mut paths = Vec::new();
    for change in changes {
        match change {
            VaultChange::Created { path }
            | VaultChange::Modified { path }
            | VaultChange::Removed { path } => paths.push(path.as_str().to_owned()),
            VaultChange::Renamed { from, to } => {
                paths.push(from.as_str().to_owned());
                paths.push(to.as_str().to_owned());
            }
        }
    }
    paths
}

impl WorkspaceView {
    /// Answers structured CLI and MCP queries against the live session.
    ///
    /// Bases scans read files from disk, so they are handed to the background
    /// executor and reply through their channel once the scan finishes; every
    /// other method still answers inline on the UI thread.
    pub(crate) fn drain_agent_requests(
        &mut self,
        queue: &crate::agent::AgentQueue,
        cx: &mut Context<Self>,
    ) -> usize {
        let outcome =
            crate::agent::drain_with_background_and_changes(queue, &mut self.session, |query| {
                let worker = query.clone();
                let task = cx.background_spawn(async move { worker.answer() });
                cx.spawn(async move |_this, _cx| {
                    let response = task.await;
                    query.reply(response);
                })
                .detach();
            });
        if !outcome.changed_paths.is_empty() {
            let mut reload_active = false;
            for path in &outcome.changed_paths {
                if let Ok(note_path) = painit_core::NotePath::parse(path) {
                    let note = painit_core::NoteId::from_path(&note_path);
                    self.preview_cache.remove(&note);
                    if self.session.active_note() == Some(&note) {
                        reload_active = true;
                    }
                }
            }
            self.invalidate_canvas_previews(&outcome.changed_paths, cx);
            if reload_active {
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
            }
            self.status = self.session.status().to_owned();
            self.sync_file_selection();
            self.sync_workspace_windows_from_session(cx);
            self.schedule_index_cache_flush(cx);
            cx.notify();
        }
        outcome.handled
    }

    /// The note editor's auto-pair toggles from `app.json`, defaulting to on.
    pub(super) fn editor_pairing(
        app: &painit_core::settings::AppConfig,
    ) -> painit_core::text::Pairing {
        painit_core::text::Pairing {
            brackets: app.auto_pair_brackets.unwrap_or(true),
            markdown: app.auto_pair_markdown.unwrap_or(true),
        }
    }

    /// Opens a vault supplied by the composition root at startup.
    pub fn open_initial_vault(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.begin_open_vault(path, cx);
    }

    /// Sets the callback that rebinds per-vault handover after a vault opens.
    pub(crate) fn set_vault_listener(&mut self, listener: Option<crate::startup::VaultListener>) {
        self.vault_listener = listener;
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
        if request.daily {
            self.open_daily_note(0, cx);
        }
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
        if let Some(edit) = request.edit {
            if self.block_for_overlay(cx) {
                self.status = format!(
                    "A link asked to change {}; close this dialog and open it again",
                    edit.note.as_str()
                );
                return;
            }
            self.pending_focus = Some(FocusTarget::Workspace);
            self.overlay = Overlay::ConfirmLinkEdit(edit);
            cx.notify();
        }
    }

    /// Applies a link's change after the user agreed to it. The old text goes
    /// into file recovery first.
    pub(super) fn apply_link_edit(
        &mut self,
        edit: &crate::startup::LinkEdit,
        cx: &mut Context<Self>,
    ) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        let note = NoteId::from_path(&edit.note);
        self.editor.update(cx, TextArea::commit_preedit);
        self.sync_active_editor_draft(cx);
        self.session.ensure_draft(&note);
        let replaced = self
            .session
            .snapshot_before_replacing(&note)
            .map_err(|error| error.to_string())
            .and_then(|()| {
                self.session
                    .note_content(&note)
                    .map(|current| edit.applied_to(current))
                    .ok_or_else(|| format!("{} could not be read", edit.note.as_str()))
            });
        match replaced {
            Ok(text) => {
                let _modified = self.session.set_note_content(&note, text);
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                self.sync_workspace_windows_from_session(cx);
                if self.save_note_draft(&note, super::autosave::SaveTrigger::Requested, cx) {
                    self.status = format!("Changed {}", edit.note.as_str());
                }
            }
            Err(error) => self.status = format!("Could not change the note: {error}"),
        }
        cx.notify();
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
        if self.block_while_replacing(cx) {
            return;
        }
        if !self.flush_pending_edits(cx) {
            if self.conflict.is_none() {
                self.overlay = Overlay::ConfirmUnsaved(UnsavedAction::OpenVault(path));
                self.pending_focus = Some(FocusTarget::ConfirmUnsaved);
                self.status = "Save changes before switching vaults?".to_owned();
            }
            self.sync_workspace_windows_from_session(cx);
            cx.notify();
            return;
        }
        self.pending_reload = None;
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
        self.vault_open_generation = self.vault_open_generation.wrapping_add(1);
        self.plugin_watcher_generation = self.plugin_watcher_generation.wrapping_add(1);
        let generation = self.vault_open_generation;
        self.status = format!("Opening {}…", path.display());
        self.overlay = Overlay::None;
        self.inline_rename = None;
        self.flush_window_state_now(cx);
        // The next vault may hold a note with the same id.
        self.close_page_preview(cx);
        self.workspace_layout_ready = false;
        self.last_saved_workspace_layout = None;
        self.cancel_autosave();
        self.cache_flush_task = None;
        let prev_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        let pending_flush = if self.last_flushed_cache_key == Some(prev_key) {
            None
        } else {
            self.session
                .index_cache_snapshot()
                .map(|(root, _generation, snapshot)| (root, snapshot))
        };
        let backend = Arc::clone(&self.backend);
        let state_root = path.clone();
        let task = cx.background_spawn(async move {
            if let Some((prev_root, snapshot)) = pending_flush
                && let Err(error) = backend.save_index_cache(&prev_root, &snapshot)
            {
                tracing::warn!(%error, root = %prev_root.display(), "failed to save index cache");
            }
            let window_state = backend.load_window_state(&state_root);
            // Watch first: what changes while the vault is read is reported.
            let feed = backend.watch_vault(&path).ok();
            let result = load_vault(backend.as_ref(), path);
            let feed = result
                .as_ref()
                .ok()
                .map(|snapshot| snapshot.vault.root().to_path_buf())
                .zip(feed);
            (result, window_state, feed)
        });
        cx.spawn(async move |this, cx| {
            let (result, window_state, feed) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault_open_generation != generation {
                    return;
                }
                if let Some((root, feed)) = feed {
                    this.session.set_ready_feed(root, feed);
                }
                this.apply_open_vault_result(generation, result, window_state, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Applies a loaded vault unless a newer open request replaced it.
    pub(super) fn apply_open_vault_result(
        &mut self,
        generation: u64,
        result: Result<VaultSnapshot, SessionError>,
        window_state: VaultWindowState,
        cx: &mut Context<Self>,
    ) {
        if self.vault_open_generation != generation {
            return;
        }
        self.finish_open_vault(result, window_state, cx);
    }

    pub(super) fn finish_open_vault(
        &mut self,
        result: Result<VaultSnapshot, SessionError>,
        window_state: VaultWindowState,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        // Other windows stay editable while a vault loads. What was typed there
        // belongs to the vault that is still open. Reloading the app is the
        // exception: it discards unsaved edits by design.
        if self.pending_reload.is_none() && self.has_unsaved_changes() {
            let next = result
                .as_ref()
                .ok()
                .map(|snapshot| snapshot.vault.root().to_path_buf());
            if !self.flush_pending_edits(cx) {
                "Changes made while loading could not be saved. The vault was not switched."
                    .clone_into(&mut self.status);
                cx.notify();
                return;
            }
            if let Some(root) = next
                && self.session.vault_root() == Some(root.as_path())
            {
                // The same vault again: the loaded copy predates the save above.
                self.start_open_vault(root, cx);
                return;
            }
        }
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
                self.resync_state = ResyncState::Idle;
                self.close_workspace_windows(cx);
                if let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) {
                    if let Some(listener) = self.vault_listener.as_ref() {
                        listener(&root);
                    }
                    if let Err(error) = self.backend.record_recent_vault(&root) {
                        tracing::warn!(%error, vault = %root.display(), "could not record recent vault");
                    }
                    self.refresh_recent_vaults();
                }
                self.canvas_views.clear();
                self.bases_views.clear();
                self.pdf_views.clear();
                self.base_embeds.borrow_mut().clear();
                self.embed_cache.clear();
                self.release_audio_players(|_| true, cx);
                self.external_subscriptions.clear();
                self.dirty_externals.clear();
                self.note_histories.clear();
                self.preview_cache.clear();
                self.palette_cache = PaletteCache::default();
                self.sidebar_cache = SidebarCache::default();
                self.pane_document = None;
                self.status_stats = None;
                self.backlink_groups_cache = RefCell::default();
                self.doc_backlink_groups_cache = RefCell::default();
                self.expanded_folders.clear();
                self.folder_state_version = 0;
                self.created_folders.clear();
                self.search_folder = None;
                self.suggest_popover.clear();
                self.search_debounce_task = None;
                self.cancel_autosave();
                self.cache_flush_task = None;
                self.last_flushed_cache_key =
                    Some(IndexCacheKey::from_vault_key(self.session.cache_key()));
                self.inline_rename = None;
                self.loaded_note = None;
                self.loaded_tab = None;
                self.pinned_tabs.clear();
                self.reset_graph_views();
                self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
                self.plugin_event_epochs.clear();
                self.plugin_event_senders.clear();
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_vault_settings(cx);
                self.load_pending_update_notes();
                self.apply_theme_to_inputs(cx);
                self.left_visible = true;
                self.right_visible = true;
                self.sidebar_tab = SidebarTab::Files;
                self.calendar_month = painit_core::periodic::month_start(local_now().date());
                let reload = self.pending_reload.take();
                let reloading = reload.is_some();
                let floating = if let Some(reload) = reload {
                    self.zoom_level = reload.zoom.clamp(zoom::MIN_LEVEL, zoom::MAX_LEVEL);
                    self.restore_main_workspace_layout(
                        &reload.layout,
                        WindowFlag::from(reload.stacked_tabs),
                        reload.pinned,
                        cx,
                    );
                    self.left_visible = reload.left_visible;
                    self.right_visible = reload.right_visible;
                    self.sidebar_tab = reload.sidebar_tab;
                    self.search_query = reload.search_query;
                    self.search_folder = reload.search_folder;
                    self.search_sort = reload.search_sort;
                    self.note_pane = reload.note_pane;
                    let query = self.search_query.clone();
                    self.search_input
                        .update(cx, |input, cx| input.set_content(query, cx));
                    reload.floating
                } else {
                    self.zoom_level = window_state.zoom.clamp(zoom::MIN_LEVEL, zoom::MAX_LEVEL);
                    window_state.floating
                };
                self.apply_zoom_to_windows(cx);
                self.status = self.session.status().to_owned();
                self.refresh_plugin_panels(PanelRefreshScope::All, cx);
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                if self.session.active_note().is_some() {
                    self.pending_focus = Some(self.note_focus_target());
                } else {
                    self.prepare_file_tree_focus(cx);
                }
                self.start_watcher(cx);
                self.start_plugin_watcher(cx);
                self.recover_recordings(cx);
                if !reloading && self.session.workspace().tab_count() == 0 {
                    let obsidian_layout = self
                        .session
                        .vault_settings()
                        .and_then(|settings| settings.workspace.as_ref())
                        .and_then(|workspace| {
                            let main = workspace.extra.get("main")?;
                            let active = workspace
                                .extra
                                .get("active")
                                .and_then(serde_json::Value::as_str);
                            painit_core::settings::obsidian_workspace_main_layout(main, active)
                        });
                    if let Some(layout) = obsidian_layout {
                        self.restore_main_workspace_layout(
                            &layout,
                            WindowFlag::from(false),
                            Vec::new(),
                            cx,
                        );
                    } else {
                        let saved_workspace = self
                            .session
                            .vault_settings()
                            .and_then(|settings| settings.workspaces.as_ref())
                            .is_some_and(|workspaces| workspaces.active.is_some());
                        if saved_workspace {
                            self.load_workspace(cx);
                        }
                    }
                }
                self.workspace_layout_ready = true;
                self.last_saved_workspace_layout =
                    Some(workspace_node_value(self.session.workspace().root()));
                self.restore_floating_windows(&floating, cx);
                let had_startup_request =
                    self.pending_startup.is_some() || self.pending_note.is_some();
                if let Some(request) = self.pending_startup.take() {
                    self.apply_startup_action(request, cx);
                } else if let Some(note) = self.pending_note.take() {
                    self.open_note_at_path(&note, cx);
                }
                self.open_update_notes_tab(had_startup_request, cx);
                self.spawn_body_hydration(cx);
            }
            Err(error) => {
                self.pending_reload = None;
                self.status = format!("Could not open vault: {error}");
                self.overlay = Overlay::Welcome;
                self.pending_focus = Some(FocusTarget::Welcome);
            }
        }
        cx.notify();
    }

    pub(super) fn spawn_body_hydration(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            return;
        };
        let paths = self.session.unloaded_note_paths();
        if paths.is_empty() {
            return;
        }
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        let task = cx
            .background_executor()
            .spawn_with_priority(gpui::Priority::Low, async move {
                crate::session::read_note_bodies(backend.as_ref(), &root, paths)
            });
        cx.spawn(async move |this, cx| {
            let bodies = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                if this.session.hydrate_loaded_bodies(bodies) > 0 {
                    this.sidebar_cache.mentions = MentionCache::default();
                    this.sidebar_cache.index_snapshot = None;
                    cx.notify();
                }
            });
        })
        .detach();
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
        let base_font_size = settings
            .as_ref()
            .and_then(crate::backend::VaultSettings::base_font_size)
            .filter(|size| (10.0..=32.0).contains(size))
            .unwrap_or(FONT_TEXT);
        self.text_scale = base_font_size / FONT_TEXT;
        let app = settings.as_ref().map(|settings| &settings.app);
        let options = EditorOptions::from_app(app);
        let editor = self.editor.clone();
        let theme = self.theme;
        let resolver = self.live_embed_resolver();
        editor.update(cx, |area, cx| {
            area.set_font_metrics(
                px(base_font_size),
                px(base_font_size * LINE_HEIGHT_NORMAL),
                cx,
            );
            options.apply(area, cx);
            area.set_theme(theme, cx);
            area.set_embed_source(resolver, cx);
        });
        self.apply_editor_config_to_workspace_windows(cx);
        self.refresh_spellcheck(cx);
        crate::bind_vault_hotkeys(cx, Some(self.session.commands()));
        self.load_pane_state(
            settings
                .as_ref()
                .and_then(|settings| settings.workspace.as_ref()),
            cx,
        );
    }

    /// Restores the persisted Backlinks and Outline pane state, and in-document block state.
    fn load_pane_state(
        &mut self,
        workspace: Option<&painit_core::settings::WorkspaceConfig>,
        cx: &mut Context<Self>,
    ) {
        let pane = workspace.and_then(|workspace| workspace.pane("backlinks"));
        self.backlink_state = BacklinkPaneState::from_config(pane);
        self.doc_backlink_states.clear();
        if let Some(workspace) = workspace {
            for (key, state) in &workspace.panes {
                let Some(note) = key.strip_prefix("document:") else {
                    continue;
                };
                if let Ok(note) = NoteId::new(note.to_owned()) {
                    self.doc_backlink_states
                        .insert(note, DocBacklinkState::from_config(Some(state)));
                }
            }
        }
        self.collapsed_groups.remove(&NotePaneGroup::Linked);
        self.collapsed_groups
            .remove(&NotePaneGroup::UnlinkedIncoming);
        if self.backlink_state.linked_collapsed {
            self.collapsed_groups.insert(NotePaneGroup::Linked);
        }
        if self.backlink_state.unlinked_collapsed {
            self.collapsed_groups
                .insert(NotePaneGroup::UnlinkedIncoming);
        }
        let query = self.backlink_state.search_query.clone();
        self.backlink_filter_input
            .update(cx, |input, cx| input.load_content(query, cx));
        let outline = workspace.and_then(|workspace| workspace.pane("outline"));
        self.outline_show_search = outline.and_then(|state| state.show_search).unwrap_or(false);
        self.outline_filter = outline
            .and_then(|state| state.search_query.clone())
            .unwrap_or_default();
        let query = self.outline_filter.clone();
        self.outline_filter_input
            .update(cx, |input, cx| input.load_content(query, cx));
        let tags = workspace.and_then(|workspace| workspace.pane("tags"));
        self.tag_search = tags
            .and_then(|state| state.search_query.clone())
            .unwrap_or_default();
        self.tag_sort =
            TagSortOrder::from_config(tags.and_then(|state| state.sort_order.as_deref()));
        self.tag_show_nested = tags.and_then(|state| state.use_hierarchy).unwrap_or(true);
        let local_graph_shown = workspace
            .and_then(|workspace| workspace.pane("localgraph"))
            .and_then(|state| state.shown)
            .unwrap_or(false);
        if local_graph_shown && self.session.core_plugin_enabled("graph") {
            self.note_pane = NotePane::LocalGraph;
            self.right_visible = true;
        }
        let tag_query = self.tag_search.clone();
        self.tag_search_input
            .update(cx, |input, cx| input.load_content(tag_query, cx));
        self.backlink_selection = None;
        self.property_edit = None;
        self.tag_selection = None;
        self.sidebar_cache.backlinks.key = None;
        self.sidebar_cache.mentions = MentionCache::default();
        self.sidebar_cache.doc_backlinks.clear();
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
        Some(Rc::new(
            crate::editor_widgets::LiveEmbedResolver::new(root, notes, attachments)
                .with_cache(Rc::clone(&self.embed_cache)),
        ))
    }

    /// Reads embedded notes and images again once a note or attachment changed.
    pub(super) fn refresh_live_embeds(&mut self, cx: &mut Context<Self>) {
        let key = super::IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.live_embeds_key.replace(key) != Some(key) {
            self.refresh_embed_sources(cx);
        }
    }

    /// Rebuilds the vault embed resolver after vault files changed so new
    /// images and notes render in Live Preview and every open workspace window.
    pub(super) fn refresh_embed_sources(&mut self, cx: &mut Context<Self>) {
        self.embed_cache.invalidate_all();
        let resolver = self.live_embed_resolver();
        let editor = self.editor.clone();
        editor.update(cx, |area, cx| area.set_embed_source(resolver, cx));
        let workspace = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = workspace.update(
                cx,
                super::WorkspaceView::apply_editor_config_to_workspace_windows,
            );
        });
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
        let changed_paths = changed_vault_paths(&batch.changes);
        let update = self.session.apply_external_changes(batch.changes);
        self.invalidate_canvas_previews(&changed_paths, cx);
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
        for (old, new) in &update.renamed {
            self.follow_external_rename(old, new, cx);
        }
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
        self.sync_workspace_windows_from_session(cx);
        self.schedule_index_cache_flush(cx);
        for conflict in update.conflicts {
            self.queue_conflict(conflict, cx);
        }
        if resync {
            self.request_resync(cx);
        }
        cx.notify();
    }

    /// Points every view of a note that was renamed outside the app at its new
    /// name, before stale tabs are closed.
    fn follow_external_rename(&mut self, old: &NoteId, new: &NoteId, cx: &mut Context<Self>) {
        if let Some(history) = self.note_histories.remove(old) {
            self.note_histories.insert(new.clone(), history);
        }
        self.preview_cache.remove(old);
        if self.loaded_note.as_ref() == Some(old) {
            // Unsaved edits at the new name win over what the editor shows.
            let same = self.session.note_content(new) == Some(self.editor.read(cx).content());
            self.loaded_note = same.then(|| new.clone());
        }
        if self.file_selection.as_ref() == Some(old) {
            self.file_selection = Some(new.clone());
        }
        self.rename_graph_current_note(old, new, cx);
        self.remap_workspace_windows_note(old, new, cx);
        for conflict in self.conflict.iter_mut().chain(&mut self.pending_conflicts) {
            if conflict.note == *old {
                conflict.note = new.clone();
                new.as_str().clone_into(&mut conflict.path);
            }
        }
    }

    pub(super) fn schedule_index_cache_flush(&mut self, cx: &mut Context<Self>) {
        if self.session.vault().is_none() {
            return;
        }
        let key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.last_flushed_cache_key == Some(key) {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(INDEX_CACHE_FLUSH_DELAY)
                .await;
            let prepared = this
                .update(cx, |this, _cx| {
                    let current = IndexCacheKey::from_vault_key(this.session.cache_key());
                    if this.last_flushed_cache_key == Some(current) {
                        return None;
                    }
                    this.session
                        .index_cache_snapshot()
                        .map(|(root, _generation, snapshot)| {
                            (current, root, snapshot, Arc::clone(&this.backend))
                        })
                })
                .ok()
                .flatten();
            let Some((flushed_key, root, snapshot, backend)) = prepared else {
                return;
            };
            let saved = cx
                .background_spawn(async move { backend.save_index_cache(&root, &snapshot) })
                .await;
            let _ = this.update(cx, |this, _cx| match saved {
                Ok(()) => {
                    if IndexCacheKey::from_vault_key(this.session.cache_key()) == flushed_key {
                        this.last_flushed_cache_key = Some(flushed_key);
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "failed to flush index cache");
                }
            });
        });
        self.cache_flush_task = Some(task);
    }

    /// Immediately persists any pending index cache changes for the active vault.
    pub fn flush_index_cache_now(&mut self) {
        self.cache_flush_task = None;
        let key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.last_flushed_cache_key == Some(key) {
            return;
        }
        let Some((root, _generation, snapshot)) = self.session.index_cache_snapshot() else {
            return;
        };
        if let Err(error) = self.backend.save_index_cache(&root, &snapshot) {
            tracing::warn!(%error, root = %root.display(), "failed to save index cache");
            return;
        }
        self.last_flushed_cache_key = Some(key);
    }

    /// Has every open or embedded base read its notes again.
    fn refresh_bases(&mut self, cx: &mut Context<Self>) {
        let embeds = self.base_embeds.borrow();
        let views: Vec<_> = self
            .bases_views
            .values()
            .chain(embeds.values())
            .cloned()
            .collect();
        drop(embeds);
        for view in views {
            view.update(cx, crate::bases_view::BasesView::refresh);
        }
    }

    /// Drops file-card previews that read any of `changed` vault paths.
    pub(super) fn invalidate_canvas_previews(
        &mut self,
        changed: &[String],
        cx: &mut Context<Self>,
    ) {
        self.embed_cache.invalidate(changed);
        if !changed.is_empty() {
            self.refresh_bases(cx);
        }
        if changed.is_empty() || self.canvas_views.is_empty() {
            return;
        }
        let views: Vec<_> = self.canvas_views.values().cloned().collect();
        for view in views {
            view.update(cx, |view, cx| {
                view.invalidate_referenced_previews(changed, cx);
            });
        }
    }

    /// Drops every file-card preview after changes whose paths are unknown.
    pub(super) fn invalidate_all_canvas_previews(&mut self, cx: &mut Context<Self>) {
        self.embed_cache.invalidate_all();
        self.refresh_bases(cx);
        if self.canvas_views.is_empty() {
            return;
        }
        let views: Vec<_> = self.canvas_views.values().cloned().collect();
        for view in views {
            view.update(cx, crate::canvas_view::CanvasView::invalidate_all_previews);
        }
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
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { load_vault(backend.as_ref(), root) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                // Another vault was opened while this scan ran.
                if this.session.cache_key().vault_epoch == epoch {
                    this.finish_resync(result, cx);
                }
            });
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
                    self.invalidate_all_canvas_previews(cx);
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
                    self.sync_workspace_windows_from_session(cx);
                    self.schedule_index_cache_flush(cx);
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
        } else if let Some(note) = self.pending_note.take() {
            self.open_note_at_path(&note, cx);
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
        let mut index = 0;
        while let Some(queued) = self.pending_conflicts.get(index) {
            if self.conflict_note_is_live(&queued.note, cx) {
                index += 1;
            } else {
                let _stale = self.pending_conflicts.remove(index);
            }
        }
        if !self.conflict_note_is_live(&conflict.note, cx) {
            self.show_next_conflict(cx);
            return;
        }
        self.pending_conflicts
            .retain(|queued| queued.note != conflict.note);
        if let Some(current) = self.conflict.as_mut()
            && current.note == conflict.note
        {
            *current = conflict;
            self.overlay = Overlay::Conflict;
            self.pending_focus = Some(FocusTarget::Conflict);
            cx.notify();
            return;
        }
        self.pending_conflicts.push_back(conflict);
        self.show_next_conflict(cx);
    }

    /// Returns whether a conflict still has a draft or indexed note to resolve.
    fn conflict_note_is_live(&self, note: &NoteId, cx: &App) -> bool {
        self.session.is_dirty(note)
            || self
                .session
                .index()
                .is_some_and(|index| index.contains(note))
            || self
                .canvas_views
                .get(note)
                .is_some_and(|view| view.read(cx).is_dirty())
            || self
                .bases_views
                .get(note)
                .is_some_and(|view| view.read(cx).is_dirty())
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
        if !self.right_visible || self.note_pane != NotePane::Outline {
            return;
        }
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
        if matches!(event, TextAreaEvent::PasteDropped) {
            crate::text_area::PASTE_DROPPED_STATUS.clone_into(&mut self.status);
            cx.notify();
        }
        if let TextAreaEvent::PasteImage { extension, bytes } = event {
            self.on_pasted_image(extension, bytes, cx);
            return;
        }
        if let TextAreaEvent::PasteFiles { paths } = event {
            self.on_pasted_files(paths, cx);
            return;
        }
        if let TextAreaEvent::ContextMenuRequested {
            position,
            link_target,
            misspelling,
        } = event
        {
            if self.session.vault().is_none() {
                return;
            }
            if self.conflict.is_some() {
                let _blocked = self.block_for_conflict(cx);
                return;
            }
            self.suggest_popover.clear();
            self.slash_popover.clear();
            let suggestions = misspelling.as_ref().map_or_else(Vec::new, |misspelling| {
                self.spellcheck_suggestions(&misspelling.word)
            });
            self.overlay = Overlay::EditorMenu {
                position: *position,
                link_target: link_target.clone(),
                submenu: None,
                misspelling: misspelling.clone(),
                suggestions,
            };
            self.pending_focus = Some(FocusTarget::Workspace);
            cx.notify();
            return;
        }
        if let TextAreaEvent::LinkActivated { target } = event {
            self.open_link(target.clone(), cx);
            return;
        }
        if let TextAreaEvent::LinkHovered { target, position } = event {
            if let Some(target) = target {
                self.hover_link(target, None, true, *position, cx);
            } else {
                self.page_preview_leave(cx);
            }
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
            self.sync_page_preview_editor(&content, cx);
            let stats = painit_core::text::statistics(&content);
            let modified = self.session.set_note_content(&loaded, content);
            if self.note_open_in_windows(&loaded) {
                self.sync_workspace_windows_from_session(cx);
            }
            if modified {
                self.schedule_autosave(cx);
            }
            let revision = self.session.note_revision(&loaded);
            let vault_epoch = self.session.cache_key().vault_epoch;
            let stats_changed = self.status_stats.as_ref().is_none_or(|cached| {
                cached.vault_epoch != vault_epoch
                    || cached.note != loaded
                    || cached.revision != revision
                    || cached.stats != stats
            });
            if stats_changed {
                self.status_stats = Some(StatusStatistics {
                    vault_epoch,
                    note: loaded.clone(),
                    revision,
                    stats,
                });
            }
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
                && matches!(
                    self.note_pane,
                    NotePane::Outline | NotePane::Properties | NotePane::Footnotes
                );
            if status_changed
                || stats_changed
                || note_pane_follows_text
                || !self.suggest_popover.is_empty()
                || !self.slash_popover.is_empty()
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
        self.slash_popover.clear();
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
        if self
            .property_edit
            .as_ref()
            .is_some_and(|edit| next_note.as_ref() != Some(&edit.note))
        {
            self.property_edit = None;
        }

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
                    let revision = self.session.note_revision(&outgoing);
                    self.note_histories.insert(outgoing, (revision, history));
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
        if let Some(note) = &next_note
            && !is_graph_view_note(note)
            && !is_update_notes_note(note)
            && external_kind(std::path::Path::new(note.as_str())).is_none()
        {
            self.last_markdown_note = Some(note.clone());
        }
        self.loaded_note = next_note.clone();
        self.loaded_tab = next_tab_id;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        let generation = self.editor_generation;
        let restored_history = next_note.as_ref().and_then(|note| {
            let (revision, history) = self.note_histories.remove(note)?;
            (revision == self.session.note_revision(note)).then_some(history)
        });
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
        let callouts = self.session.callout_registry();
        self.editor.update(cx, |area, cx| {
            area.set_callouts(std::sync::Arc::clone(&callouts), cx);
        });
        let theme = self.theme;
        self.page_preview_editor.update(cx, |area, cx| {
            area.set_colors(colors, cx);
            area.set_theme(theme, cx);
            area.set_callouts(callouts, cx);
        });
        let input_colors = single_line_input_colors(&self.theme);
        for input in [
            self.welcome_input.clone(),
            self.search_input.clone(),
            self.vault_replace_input.clone(),
            self.palette_input.clone(),
            self.dialog_input.clone(),
            self.inline_rename_input.clone(),
            self.find_input.clone(),
            self.replace_input.clone(),
            self.backlink_filter_input.clone(),
            self.outline_filter_input.clone(),
            self.tag_search_input.clone(),
            self.property_input.clone(),
        ] {
            input.update(cx, |area, cx| area.set_colors(input_colors, cx));
        }
        for input in self.plugin_inputs.values() {
            input.update(cx, |area, cx| area.set_colors(input_colors, cx));
        }
        for view in self.canvas_views.values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
        for view in self.bases_views.values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
        for view in self.base_embeds.borrow().values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
        for view in self.audio_players.borrow().values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
        for view in self.pdf_views.values() {
            view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
        for entry in self.graph_views.values() {
            entry
                .entity
                .update(cx, |view, cx| view.set_theme(theme, cx));
        }
        self.apply_editor_config_to_workspace_windows(cx);
    }
}

#[cfg(test)]
mod bases_refresh_tests {
    use super::*;

    #[gpui::test]
    fn open_and_embedded_bases_follow_note_changes(cx: &mut gpui::TestAppContext) {
        use painit_core::{VaultChange, VaultChangeBatch};

        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path();
        std::fs::write(root.join("a.md"), "---\nstatus: todo\n---\n").expect("note");
        std::fs::write(
            root.join("t.base"),
            "views:\n  - type: table\n    name: T\n    filters: 'file.ext == \"md\"'\n    order: [status]\n",
        )
        .expect("base");
        let files = crate::session::test_support::files_in(root);
        let backend: Arc<dyn UiBackend> =
            Arc::new(crate::session::test_support::MemoryBackend::default());
        let base = cx.new(|cx| crate::bases_view::BasesView::new(cx, "t.base".into(), files));
        let view = cx.new(|cx| WorkspaceView::new(cx, backend));
        view.update(cx, |view, _| {
            view.base_embeds.borrow_mut().insert(
                (NoteId::new("host.md").expect("id"), "t.base".to_owned()),
                base.clone(),
            );
        });
        cx.run_until_parked();
        std::fs::write(root.join("a.md"), "---\nstatus: done\n---\n").expect("note");
        view.update(cx, |view, cx| {
            let batch = VaultChangeBatch {
                changes: vec![VaultChange::Modified {
                    path: NotePath::parse("a.md").expect("path"),
                }],
                ..VaultChangeBatch::default()
            };
            view.handle_change_batch(batch, cx);
        });
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(base.read_with(cx, |base, _| base.first_cell_text()), "done");
    }
}
