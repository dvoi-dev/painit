use super::*;

/// Where plugin command availability comes from while the palette is built.
enum CommandAvailabilitySource<'a> {
    /// The background check finished for the current vault and active path.
    Cached(&'a PluginCommandAvailability),
    /// The background check is still running; keep plugin commands visible.
    Pending,
    /// Callers without a context, such as tests, ask the backend directly.
    #[cfg(test)]
    Synchronous,
}

impl WorkspaceView {
    pub(super) fn open_palette(&mut self, mode: PaletteMode, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.select_palette_row(0);
        self.palette_cache.key = None;
        self.palette_input
            .update(cx, |input, cx| input.load_content(String::new(), cx));
        self.overlay = Overlay::Palette(mode);
        self.pending_focus = Some(FocusTarget::Palette);
        cx.notify();
    }

    /// Selects a palette row and scrolls it into view.
    pub(super) fn select_palette_row(&mut self, index: usize) {
        self.palette_selection = index;
        self.palette_scroll.scroll_to_item(index);
    }

    pub(super) fn on_palette_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
        match event {
            TextAreaEvent::Changed { .. } => {
                self.select_palette_row(0);
                cx.notify();
            }
            TextAreaEvent::Submitted { .. } => self.execute_palette_selection(cx),
            TextAreaEvent::LinkActivated { .. }
            | TextAreaEvent::LinkHovered { .. }
            | TextAreaEvent::ContextMenuRequested { .. }
            | TextAreaEvent::PasteImage { .. }
            | TextAreaEvent::PasteFiles { .. }
            | TextAreaEvent::PasteDropped => {}
        }
    }

    pub(super) fn ensure_palette_entries(&mut self, cx: &mut Context<Self>) -> &[PaletteEntry] {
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
        if mode == PaletteMode::Commands {
            self.sync_command_availability(cx);
        }
        if self.palette_cache.key.as_ref() != Some(&key) {
            let entries = match (mode, self.current_command_availability()) {
                (PaletteMode::Commands, Some(availability)) => self.build_palette_entries_with(
                    mode,
                    &key.query,
                    CommandAvailabilitySource::Cached(availability.as_ref()),
                ),
                _ => self.build_palette_entries_with(
                    mode,
                    &key.query,
                    CommandAvailabilitySource::Pending,
                ),
            };
            self.palette_cache.key = Some(key);
            self.palette_cache.entries = entries;
        }
        &self.palette_cache.entries
    }

    #[cfg(test)]
    pub(super) fn build_palette_entries(
        &self,
        mode: PaletteMode,
        query: &str,
    ) -> Vec<PaletteEntry> {
        if let Some(availability) = self.current_command_availability() {
            return self.build_palette_entries_with(
                mode,
                query,
                CommandAvailabilitySource::Cached(availability.as_ref()),
            );
        }
        self.build_palette_entries_with(mode, query, CommandAvailabilitySource::Synchronous)
    }

    fn build_palette_entries_with(
        &self,
        mode: PaletteMode,
        query: &str,
        commands: CommandAvailabilitySource<'_>,
    ) -> Vec<PaletteEntry> {
        match mode {
            PaletteMode::Notes => self
                .session
                .quick_switch_items(query, 40)
                .into_iter()
                .filter_map(|item| match item.kind {
                    SwitcherKind::Unresolved => Some(PaletteEntry {
                        title: item.label,
                        detail: "not created".to_owned(),
                        action: PaletteAction::CreateNote(item.path),
                        ranges: item.ranges,
                        command_id: None,
                        pinned: false,
                    }),
                    SwitcherKind::File | SwitcherKind::Alias => {
                        let path = NotePath::parse(item.path.as_str()).ok()?;
                        let note = NoteId::from_path(&path);
                        Some(PaletteEntry {
                            title: item.label,
                            detail: item.path,
                            action: PaletteAction::OpenNote(note),
                            ranges: item.ranges,
                            command_id: None,
                            pinned: false,
                        })
                    }
                })
                .collect(),
            PaletteMode::Commands => {
                let pinned: Vec<String> = self
                    .session
                    .vault_settings()
                    .and_then(|settings| settings.command_palette.as_ref())
                    .map_or_else(Vec::new, |config| config.pinned.clone());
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
                        let pinned = pinned.iter().any(|id| id == &command.id);
                        Some(PaletteEntry {
                            title: command.name.clone(),
                            detail,
                            action: PaletteAction::Core(action),
                            ranges: Vec::new(),
                            command_id: Some(command.id.clone()),
                            pinned,
                        })
                    })
                    .collect();
                #[cfg(test)]
                let active_path = self
                    .session
                    .active_note()
                    .and_then(|note| self.session.note_path(note))
                    .map(|path| path.as_str().to_owned());
                for plugin in self
                    .session
                    .plugins()
                    .plugins
                    .iter()
                    .filter(|plugin| plugin.enabled)
                {
                    for command in &plugin.commands {
                        let available = match &commands {
                            CommandAvailabilitySource::Cached(availability) => availability
                                .get(&plugin.id)
                                .and_then(|plugin_commands| plugin_commands.get(&command.id))
                                .copied()
                                .unwrap_or(true),
                            CommandAvailabilitySource::Pending => true,
                            #[cfg(test)]
                            CommandAvailabilitySource::Synchronous => self
                                .backend
                                .check_plugin_command(
                                    &plugin.id,
                                    &command.id,
                                    active_path.as_deref(),
                                )
                                .unwrap_or(true),
                        };
                        if !available {
                            continue;
                        }
                        let command_id = command.id.as_str().to_owned();
                        let pinned_entry = pinned.iter().any(|id| id == &command_id);
                        entries.push(PaletteEntry {
                            title: command.title.clone(),
                            detail: format!("{} · {}", plugin.name, command.id.as_str()),
                            action: PaletteAction::Plugin {
                                plugin: plugin.id.clone(),
                                command: command.id.clone(),
                            },
                            ranges: Vec::new(),
                            command_id: Some(command_id),
                            pinned: pinned_entry,
                        });
                    }
                }
                rank_command_entries(query, entries, &pinned, &self.recent_commands)
            }
        }
    }

    /// Identifies the vault, plugin catalog, and active note path that plugin
    /// command availability depends on.
    fn command_availability_key(&self) -> PluginCommandAvailabilityKey {
        let active_path = self
            .session
            .active_note()
            .and_then(|note| self.session.note_path(note))
            .map(|path| path.as_str().to_owned());
        let cache_key = self.session.cache_key();
        PluginCommandAvailabilityKey {
            vault_epoch: cache_key.vault_epoch,
            plugin_generation: cache_key.plugin_generation,
            active_path,
        }
    }

    fn current_command_availability(&self) -> Option<Arc<PluginCommandAvailability>> {
        let key = self.command_availability_key();
        self.palette_cache
            .command_availability
            .as_ref()
            .filter(|cached| cached.key == key)
            .map(|cached| Arc::clone(&cached.availability))
    }

    /// Starts a background check when the cached availability is missing or
    /// was computed for another vault, plugin generation, or active path.
    fn sync_command_availability(&mut self, cx: &mut Context<Self>) {
        let key = self.command_availability_key();
        let current = self
            .palette_cache
            .command_availability
            .as_ref()
            .is_some_and(|cached| cached.key == key);
        if current || self.palette_cache.command_availability_pending.as_ref() == Some(&key) {
            return;
        }
        self.palette_cache.key = None;
        let commands: Vec<(PluginId, CommandId)> = self
            .session
            .plugins()
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled)
            .flat_map(|plugin| {
                plugin
                    .commands
                    .iter()
                    .map(move |command| (plugin.id.clone(), command.id.clone()))
            })
            .collect();
        let active_path = key.active_path.clone();
        let backend = Arc::clone(&self.backend);
        self.palette_cache.command_availability_pending = Some(key.clone());
        let task = cx.background_spawn(async move {
            let mut availability = PluginCommandAvailability::new();
            for (plugin, command) in commands {
                let available = backend
                    .check_plugin_command(&plugin, &command, active_path.as_deref())
                    .unwrap_or(true);
                availability
                    .entry(plugin)
                    .or_default()
                    .insert(command, available);
            }
            (key, availability)
        });
        cx.spawn(async move |this, cx| {
            let (key, availability) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.palette_cache.command_availability_pending.as_ref() != Some(&key) {
                    return;
                }
                this.palette_cache.command_availability_pending = None;
                this.palette_cache.command_availability = Some(CachedCommandAvailability {
                    key,
                    availability: Arc::new(availability),
                });
                this.palette_cache.key = None;
                if matches!(this.overlay, Overlay::Palette(PaletteMode::Commands)) {
                    let _ = this.ensure_palette_entries(cx);
                }
                cx.notify();
            });
        })
        .detach();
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
            self.record_recent_command(entry.command_id);
            self.execute_action(entry.action, cx);
        }
    }

    pub(super) fn execute_palette_index(&mut self, index: usize, cx: &mut Context<Self>) {
        let entry = self.ensure_palette_entries(cx).get(index).cloned();
        if let Some(entry) = entry {
            self.overlay = Overlay::None;
            self.record_recent_command(entry.command_id);
            self.execute_action(entry.action, cx);
        }
    }

    /// Records a command the palette ran, most recent first, up to 20 entries.
    fn record_recent_command(&mut self, command_id: Option<String>) {
        let Some(id) = command_id else {
            return;
        };
        self.recent_commands.retain(|existing| existing != &id);
        self.recent_commands.insert(0, id);
        self.recent_commands.truncate(20);
    }

    /// Creates the note named by the quick switcher query on Shift+Enter.
    ///
    /// The typed name is trimmed and gets a `.md` extension when missing. An
    /// existing note at that path opens instead of failing with a duplicate,
    /// while the selected row is ignored so a fuzzy match never redirects the
    /// typed name.
    pub(super) fn create_palette_note_from_query(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.overlay, Overlay::Palette(PaletteMode::Notes)) {
            return;
        }
        let content = self.palette_input.read(cx).content().to_owned();
        let Some(target) = switcher_create_target(&content) else {
            self.status = "Enter a name".to_owned();
            cx.notify();
            return;
        };
        let path = match switcher_note_path(&target) {
            Ok(path) => path,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        self.overlay = Overlay::None;
        self.open_or_create_switcher_note(path, cx);
    }

    /// Creates or opens the note named by an unresolved quick-switcher row.
    pub(super) fn create_switcher_note(&mut self, target: &str, cx: &mut Context<Self>) {
        let Some(target) = switcher_create_target(target) else {
            self.status = "Enter a name".to_owned();
            cx.notify();
            return;
        };
        match switcher_note_path(&target) {
            Ok(path) => self.open_or_create_switcher_note(path, cx),
            Err(error) => {
                self.status = error;
                cx.notify();
            }
        }
    }

    fn open_or_create_switcher_note(&mut self, path: NotePath, cx: &mut Context<Self>) {
        if self
            .session
            .index()
            .is_some_and(|index| index.contains_path(&path))
        {
            let note = NoteId::from_path(&path);
            self.open_note(note, cx);
            return;
        }
        // Only a note about to be created moves to the configured location.
        let path = match NotePath::parse(&self.new_note_path(path.as_str())) {
            Ok(path) => path,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        if self
            .session
            .index()
            .is_some_and(|index| index.contains_path(&path))
        {
            self.open_note(NoteId::from_path(&path), cx);
            return;
        }
        self.create_note(path, cx);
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
            PaletteAction::CreateNote(target) => self.create_switcher_note(&target, cx),
            PaletteAction::Plugin { plugin, command } => {
                let epoch = self.plugin_epoch;
                let catalog_epoch = self.plugin_catalog_epoch;
                let backend = Arc::clone(&self.backend);
                let notices_backend = Arc::clone(&self.backend);
                let task_plugin = plugin.clone();
                let notices_plugin = plugin.clone();
                let task_command = command.clone();
                self.status = format!("Running {}…", command.as_str());
                self.pending_focus = Some(self.note_focus_target());
                let task = cx.background_spawn(async move {
                    let result = backend.run_plugin_command(&task_plugin, &task_command);
                    let notices = if result.is_ok() {
                        notices_backend.take_plugin_notices(&notices_plugin)
                    } else {
                        Vec::new()
                    };
                    (result, notices)
                });
                cx.spawn(async move |this, cx| {
                    let (result, notices) = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.plugin_epoch != epoch || this.plugin_catalog_epoch != catalog_epoch
                        {
                            return;
                        }
                        match result {
                            Ok(()) => {
                                this.status = if notices.is_empty() {
                                    format!("Ran {}", command.as_str())
                                } else {
                                    notices.join(" · ")
                                };
                                this.refresh_plugin_panels(PanelRefreshScope::Plugin(plugin), cx);
                            }
                            Err(error) => {
                                this.status = error.to_string();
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
            CoreCommand::SearchVault => self.open_search_sidebar(FocusTarget::Search, cx),
            CoreCommand::VaultReplace => {
                self.open_search_sidebar(FocusTarget::VaultReplace, cx);
            }
            CoreCommand::RenameTag => self.open_refactor_tag(cx),
            CoreCommand::RenameProperty => self.open_refactor_property(cx),
            CoreCommand::RegexReplace => self.open_refactor_regex(cx),
            CoreCommand::RenameHeading => self.open_rename_heading(cx),
            CoreCommand::FormatNote => self.format_active_note(cx),
            CoreCommand::DownloadAttachments => self.download_attachments(cx),
            CoreCommand::ToggleFormatOnSave => self.toggle_format_on_save(cx),
            CoreCommand::ToggleSpellcheck => self.toggle_spellcheck(cx),
            CoreCommand::ShowFootnotes => self.show_note_pane(NotePane::Footnotes, cx),
            CoreCommand::ToggleFocusMode => self.toggle_focus_mode(cx),
            CoreCommand::ToggleTypewriterMode => self.toggle_typewriter_mode(cx),
            CoreCommand::TogglePlugins | CoreCommand::Settings => self.open_settings(cx),
            CoreCommand::InsertCurrentDate => self.insert_current_date(cx),
            CoreCommand::InsertCurrentTime => self.insert_current_time(cx),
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
            CoreCommand::ToggleRibbon => {
                let enabled = self
                    .session
                    .vault_settings()
                    .is_none_or(|settings| settings.appearance.show_ribbon.unwrap_or(true));
                self.set_appearance_toggle(
                    super::settings_appearance::AppearanceToggle::ShowRibbon,
                    OnOff::from(!enabled),
                    cx,
                );
            }
            CoreCommand::SplitRight => self.split_pane(SplitAxis::Horizontal, cx),
            CoreCommand::SplitDown => self.split_pane(SplitAxis::Vertical, cx),
            CoreCommand::CloseTab => self.close_focused_tab(cx),
            CoreCommand::CloseOtherTabs => self.close_other_tabs(cx),
            CoreCommand::CloseTabGroup => self.close_focused_tab_group(cx),
            CoreCommand::CloseOthersInGroup => self.close_other_tabs_in_group(cx),
            CoreCommand::NextTab => self.cycle_tab(TabDirection::Next, cx),
            CoreCommand::PreviousTab => self.cycle_tab(TabDirection::Previous, cx),
            CoreCommand::RenameActiveNote => self.open_rename_dialog(cx),
            CoreCommand::FocusFileTree => self.prepare_file_tree_focus(cx),
            CoreCommand::BookmarkActive => self.bookmark_active_note(cx),
            CoreCommand::BookmarkSearch => self.bookmark_current_search(cx),
            CoreCommand::RemoveActiveBookmark => self.remove_active_bookmark(cx),
            CoreCommand::ShowBacklinks => {
                self.show_note_pane(NotePane::Backlinks, cx);
                // Without an open note the pane renders no list to focus.
                if self.session.active_note().is_some() {
                    self.pending_focus = Some(FocusTarget::BacklinkList);
                }
            }
            CoreCommand::ShowOutgoing => self.show_note_pane(NotePane::Outgoing, cx),
            CoreCommand::ShowLocalGraph => self.show_note_pane(NotePane::LocalGraph, cx),
            CoreCommand::ShowOutline => self.show_note_pane(NotePane::Outline, cx),
            CoreCommand::ShowProperties => self.show_note_pane(NotePane::Properties, cx),
            CoreCommand::ShowAllProperties => self.show_note_pane(NotePane::AllProperties, cx),
            CoreCommand::ToggleBacklinksInDocument => self.toggle_backlinks_in_document(cx),
            CoreCommand::ShowTags => {
                self.left_visible = true;
                self.sidebar_tab = SidebarTab::Tags;
                self.pending_focus = Some(FocusTarget::TagList);
                cx.notify();
            }
            CoreCommand::ShowBookmarks => {
                self.left_visible = true;
                self.sidebar_tab = SidebarTab::Bookmarks;
                self.pending_focus = Some(FocusTarget::Workspace);
                cx.notify();
            }
            CoreCommand::OpenGraph => self.open_graph(cx),
            CoreCommand::GraphOpenLocal => self.open_local_graph(cx),
            CoreCommand::GraphAnimate => self.animate_graph(cx),
            CoreCommand::TogglePin => self.toggle_active_pin(cx),
            CoreCommand::ToggleStackedTabs => self.toggle_stacked_tabs(cx),
            CoreCommand::SaveWorkspace => self.save_workspace(cx),
            CoreCommand::LoadWorkspace | CoreCommand::ManageWorkspaces => {
                self.open_workspaces_modal(cx);
            }
            CoreCommand::DailyNote => self.open_daily_note(0, cx),
            CoreCommand::DailyPrevious => self.open_daily_step(PeriodStep::Previous, cx),
            CoreCommand::DailyNext => self.open_daily_step(PeriodStep::Next, cx),
            CoreCommand::WeeklyNote => self.open_periodic_today(Period::Weekly, cx),
            CoreCommand::WeeklyPrevious => {
                self.open_periodic_step(Period::Weekly, PeriodStep::Previous, cx);
            }
            CoreCommand::WeeklyNext => {
                self.open_periodic_step(Period::Weekly, PeriodStep::Next, cx);
            }
            CoreCommand::MonthlyNote => self.open_periodic_today(Period::Monthly, cx),
            CoreCommand::MonthlyPrevious => {
                self.open_periodic_step(Period::Monthly, PeriodStep::Previous, cx);
            }
            CoreCommand::MonthlyNext => {
                self.open_periodic_step(Period::Monthly, PeriodStep::Next, cx);
            }
            CoreCommand::ShowCalendar => {
                self.left_visible = true;
                self.sidebar_tab = SidebarTab::Calendar;
                self.pending_focus = Some(FocusTarget::Workspace);
                cx.notify();
            }
            CoreCommand::RandomNote => self.open_random_note(cx),
            CoreCommand::UniqueNote => self.create_unique_note(cx),
            CoreCommand::FileRecovery => self.open_recovery(cx),
            CoreCommand::AudioRecordStart => self.start_audio_recording(cx),
            CoreCommand::AudioRecordStop => self.stop_audio_recording(cx),
            CoreCommand::OpenGit | CoreCommand::GitFileHistory => self.open_git(cx),
            CoreCommand::GitInit => self.init_git(cx),
            CoreCommand::GitCommit => self.open_git_commit(cx),
            CoreCommand::VaultDiagnostics => self.open_diagnostics(cx),
            CoreCommand::EncryptCurrentNote => self.encrypt_current_note(cx),
            CoreCommand::EncryptFolder => self.open_encrypt_folder_dialog(cx),
            CoreCommand::ShowEncryptedFiles => self.open_encrypted_files(cx),
            CoreCommand::SlidesStart => self.open_slides(cx),
            CoreCommand::PopoutActive => self.open_popout(cx),
            CoreCommand::NewWindow => self.open_new_workspace_window(cx),
            CoreCommand::MoveToNewWindow => self.move_active_tab_to_new_window(cx),
            CoreCommand::NewFolder => self.create_folder_and_rename(None, cx),
            CoreCommand::NewCanvas => {
                self.create_external_in_folder(ExternalKind::Canvas, None, cx);
            }
            CoreCommand::NewBase => {
                self.create_external_in_folder(ExternalKind::Bases, None, cx);
            }
            CoreCommand::ExportCanvasImage => self.export_active_canvas(cx),
            CoreCommand::ExportPdf => self.export_active_pdf(cx),
            CoreCommand::ExportHtml => self.export_active_html(cx),
            CoreCommand::BackupVault => self.open_backup_vault_dialog(cx),
            CoreCommand::RestoreBackup => self.open_restore_backup_dialog(cx),
            CoreCommand::ExportVaultHtml => self.open_export_vault_html_dialog(cx),
            CoreCommand::WebClip => self.clip_web_note(cx),
            CoreCommand::RevealActiveFile => self.reveal_active_file(cx),
            CoreCommand::CopyVaultPath => {
                if let Some(path) = self.active_tree_path() {
                    self.copy_vault_path(&path, cx);
                } else {
                    self.status = "No note is open".to_owned();
                    cx.notify();
                }
            }
            CoreCommand::CopySystemPath => {
                if let Some(path) = self.active_tree_path() {
                    self.copy_system_path(&path, cx);
                } else {
                    self.status = "No note is open".to_owned();
                    cx.notify();
                }
            }
            CoreCommand::CopyObsidianUrl => {
                if let Some(path) = self.active_tree_path() {
                    self.copy_obsidian_url(&path, cx);
                } else {
                    self.status = "No note is open".to_owned();
                    cx.notify();
                }
            }
            CoreCommand::OpenInDefaultApp => {
                if let Some(path) = self.active_tree_path() {
                    self.open_path_in_default_app(&path, cx);
                } else {
                    self.status = "No note is open".to_owned();
                    cx.notify();
                }
            }
            CoreCommand::ShowInSystemExplorer => {
                if let Some(path) = self.active_tree_path() {
                    self.show_path_in_system_explorer(&path, cx);
                } else {
                    self.status = "No note is open".to_owned();
                    cx.notify();
                }
            }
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
            CoreCommand::LastTab => self.goto_last_tab(cx),
            CoreCommand::TabSwitcher => self.open_tab_switcher(cx),
            CoreCommand::DebugInfo => self.open_debug_info(cx),
            CoreCommand::GotoTab(index) => self.goto_tab(index, cx),
            CoreCommand::MergeFile => self.open_composer_merge(cx),
            CoreCommand::ExtractSelection => self.open_composer_extract_selection(cx),
            CoreCommand::ExtractHeading => self.open_composer_extract_heading(cx),
            CoreCommand::ZoomIn => self.zoom_in(cx),
            CoreCommand::ZoomOut => self.zoom_out(cx),
            CoreCommand::ResetZoom => self.reset_zoom(cx),
            CoreCommand::ReloadApp => self.reload_app(cx),
            CoreCommand::ToggleAlwaysOnTop => {
                self.status = "Run Toggle window always on top from a workspace window".to_owned();
                cx.notify();
            }
            CoreCommand::Editor(command) => self.execute_editor_command(command, cx),
        }
    }
}

/// Normalizes a quick-switcher typed name to a `.md` note path.
fn switcher_note_path(target: &str) -> Result<NotePath, String> {
    let candidate = if has_markdown_extension(target) {
        target.to_owned()
    } else {
        format!("{target}.md")
    };
    NotePath::parse(&candidate).map_err(|error| error.to_string())
}
