use super::*;
use crate::canvas_view::CanvasSaveError;

impl WorkspaceView {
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
        self.refresh_recent_vaults();
        self.overlay = Overlay::Welcome;
        self.pending_focus = Some(FocusTarget::Welcome);
        cx.notify();
    }

    pub(super) fn open_dialog(&mut self, mode: DialogMode, cx: &mut Context<Self>) {
        let from_workspace_manager = matches!(self.overlay, Overlay::Workspaces)
            && matches!(mode, DialogMode::SaveWorkspace);
        let from_settings = matches!(self.overlay, Overlay::Settings)
            && matches!(
                mode,
                DialogMode::InstallPlugin(_)
                    | DialogMode::CalloutField { .. }
                    | DialogMode::NewCallout
                    | DialogMode::CalloutFallback
                    | DialogMode::CalloutImport
            );
        if !from_workspace_manager && !from_settings && self.block_for_overlay(cx) {
            return;
        }
        let initial = match &mode {
            DialogMode::NewNote => self.new_note_path("Untitled.md"),
            DialogMode::NewNoteIn(dir) => {
                if dir.is_empty() {
                    "Untitled.md".to_owned()
                } else {
                    format!("{dir}/Untitled.md")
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
            DialogMode::EncryptFolder => self
                .session
                .active_note()
                .and_then(|note| {
                    self.session
                        .note_path(note)
                        .map(|path| path.parent().unwrap_or("").to_owned())
                })
                .unwrap_or_default(),
            DialogMode::SaveWorkspace => self
                .session
                .vault_settings()
                .and_then(|settings| settings.workspaces.as_ref())
                .and_then(|workspaces| workspaces.active.clone())
                .unwrap_or_else(|| "default".to_owned()),
            DialogMode::SettingText(field) => self
                .session
                .vault_settings()
                .map_or_else(String::new, |settings| field.value(settings)),
            DialogMode::CalloutField { id, field } => self
                .session
                .callout_config()
                .registry()
                .definition(id)
                .map_or_else(String::new, |definition| field.value(definition)),
            DialogMode::NewCallout | DialogMode::CalloutImport | DialogMode::Secret(_) => {
                String::new()
            }
            DialogMode::CalloutFallback => self
                .session
                .callout_config()
                .fallback
                .unwrap_or_else(|| "note".to_owned()),
            DialogMode::InstallPlugin(_) | DialogMode::RestoreBackup(None) => String::new(),
            DialogMode::BackupVault => self
                .session
                .vault_root()
                .map_or_else(String::new, super::backup_actions::default_backup_path),
            DialogMode::RestoreBackup(Some(archive)) => {
                super::backup_actions::default_restore_target(std::path::Path::new(archive))
            }
            DialogMode::ExportVaultHtml => self
                .session
                .vault_root()
                .map_or_else(String::new, super::backup_actions::default_export_path),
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
        if raw.trim().is_empty() {
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
            return;
        }
        match target {
            InlineRename::Note { note, .. } => {
                let stem = raw
                    .rsplit_once('.')
                    .filter(|(_, extension)| extension.eq_ignore_ascii_case("md"))
                    .map_or(raw, |(stem, _)| stem);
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
                let new_path = match current_path.with_file_stem(stem) {
                    Ok(new_path) => new_path,
                    Err(error) => {
                        self.status = error.to_string();
                        self.pending_focus = Some(self.note_focus_target());
                        cx.notify();
                        return;
                    }
                };
                self.rename_note(&note, new_path, cx);
            }
            InlineRename::Folder { path } => {
                let Some(next_path) = resolve_inline_folder_target(&path, raw) else {
                    self.pending_focus = Some(self.note_focus_target());
                    cx.notify();
                    return;
                };
                if let Err(error) = painit_core::validate_folder_path(&next_path) {
                    self.status = error.to_string();
                    self.pending_focus = Some(self.note_focus_target());
                    cx.notify();
                    return;
                }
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

    pub(super) fn open_debug_info(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.overlay = Overlay::DebugInfo;
        self.pending_focus = Some(FocusTarget::Workspace);
        cx.notify();
    }

    /// Returns the text the debug info modal shows and copies.
    pub(super) fn debug_info_text(&self) -> String {
        let settings = self.session.vault_settings();
        let live_preview = settings
            .and_then(|settings| settings.app.live_preview)
            .unwrap_or(true);
        let base_theme = settings.and_then(|settings| settings.appearance.theme.clone());
        let community_theme = settings.and_then(|settings| settings.appearance.css_theme.clone());
        let snippets = settings
            .and_then(|settings| settings.appearance.enabled_css_snippets.as_ref())
            .map_or(0, Vec::len);
        let plugins = self
            .session
            .plugins()
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled)
            .count();
        let info = crate::debug_info::SystemInfo {
            version: painit_core::AppMetadata::current().version().to_owned(),
            os: crate::debug_info::operating_system(),
            live_preview,
            base_theme,
            community_theme,
            snippets,
            plugins,
            vault: self
                .session
                .vault_root()
                .map(|root| root.display().to_string()),
        };
        crate::debug_info::debug_text(&info)
    }

    pub(super) fn render_debug_info(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let text = self.debug_info_text();
        let copy = text.clone();
        self.dialog_card("debug-info-card", "Debug info", 720.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Debug info"),
            )
            .child(
                div()
                    .id("debug-info-text")
                    .w_full()
                    .min_w(px(0.0))
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .p(px(12.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .font_family(crate::fonts::mono())
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.foreground)
                    .whitespace_normal()
                    .child(text),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(self.styled_button(
                        "debug-info-done",
                        "Done",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "debug-info-copy",
                        "Copy to clipboard",
                        ButtonTone::Primary,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()));
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            this.status = "Debug info copied".to_owned();
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn goto_last_tab(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(tab) = self.session.workspace().last_active_tab() else {
            self.status = "No previous tab".to_owned();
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
            let dispatch = crate::help::classify_target(&target);
            let _ = weak.update(app, move |this: &mut Self, cx| {
                this.status = match dispatch {
                    crate::help::HelpDispatch::OpenUrl => {
                        cx.open_url(&target);
                        format!("Opening {target}")
                    }
                    crate::help::HelpDispatch::Unsupported => format!("Help: {target}"),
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
        let popout = self.settings_popout_enabled();
        let plugin_count = self.session.plugins().plugins.len();
        self.plugin_selection = self.plugin_selection.min(plugin_count.saturating_sub(1));
        if popout {
            self.overlay = Overlay::None;
        } else {
            self.overlay = Overlay::Settings;
            self.pending_focus = Some(FocusTarget::Settings);
        }
        self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
        let catalog_epoch = self.plugin_catalog_epoch;
        let roots = self.session.plugin_roots();
        let vault_root = self.session.vault_root().map(std::path::Path::to_path_buf);
        let backend = Arc::clone(&self.backend);
        let task =
            cx.background_spawn(
                async move { backend.discover_plugins(vault_root.as_deref(), &roots) },
            );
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
        if popout {
            self.open_settings_popout(cx);
        }
        self.refresh_spellcheck(cx);
        cx.notify();
    }

    pub(super) fn vault_files(&self, root: &std::path::Path) -> crate::vault_files::VaultFiles {
        crate::vault_files::VaultFiles::new(
            root.to_path_buf(),
            std::sync::Arc::clone(&self.backend),
        )
    }

    pub(super) fn open_external(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_external_with_target(path, OpenTarget::ActiveTab, cx);
    }

    pub(super) fn open_external_in_new_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_external_with_target(path, OpenTarget::NewTab, cx);
    }

    fn open_external_with_target(
        &mut self,
        path: PathBuf,
        target: OpenTarget,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        let behind = self.tab_to_return_to(target);
        let target = self.effective_open_target(target);
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        let raw = path.to_string_lossy();
        // `#` starts a page or heading, unless it is part of the file name.
        let file = raw
            .split_once('#')
            .filter(|_| !root.join(&path).is_file())
            .map_or_else(|| raw.as_ref().to_owned(), |(file, _)| file.to_owned());
        let file_path = PathBuf::from(&file);
        if crate::vault_files::resolve(&root, &file_path).is_none() {
            self.status = format!("{file} is outside the vault");
            cx.notify();
            return;
        }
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
        let opened = match target {
            OpenTarget::ActiveTab => self
                .session
                .workspace_mut()
                .navigate_note(note.clone(), title),
            OpenTarget::NewTab => self.session.workspace_mut().open_note(note.clone(), title),
        };
        let tab = match opened {
            Ok(tab) => tab,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        self.ensure_external_view(&note, tab, kind, &file_path, &root, cx);
        if let Some(view) = self.pdf_views.get(&note).cloned()
            && let Some((_, fragment)) = path.to_string_lossy().split_once('#')
        {
            view.update(cx, |view, cx| view.apply_subpath(fragment, cx));
        }
        self.return_to_tab(behind, tab);
        self.file_selection = Some(note.clone());
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        self.status = match kind {
            ExternalKind::Canvas => "Canvas opened".to_owned(),
            ExternalKind::Bases => "Base opened".to_owned(),
            ExternalKind::Pdf => "PDF opened".to_owned(),
            ExternalKind::Unsupported => String::new(),
        };
        cx.notify();
    }

    /// Creates the view behind an external file tab, unless it exists already.
    fn ensure_external_view(
        &mut self,
        note: &NoteId,
        tab: TabId,
        kind: ExternalKind,
        file_path: &std::path::Path,
        root: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let files = self.vault_files(root);
        match kind {
            ExternalKind::Canvas => {
                if !self.canvas_views.contains_key(note) {
                    let entity = cx.new(|cx| {
                        crate::canvas_view::CanvasView::new(
                            cx,
                            file_path.to_path_buf(),
                            files.clone(),
                        )
                    });
                    let subscription =
                        super::external_folders::subscribe_canvas(cx, &entity, note.clone(), tab);
                    self.canvas_views.insert(note.clone(), entity);
                    self.external_subscriptions.insert(
                        note.clone(),
                        ExternalSubscription {
                            tab,
                            _subscription: subscription,
                        },
                    );
                }
            }
            ExternalKind::Bases => {
                if !self.bases_views.contains_key(note) {
                    let entity = cx.new(|cx| {
                        crate::bases_view::BasesView::new(
                            cx,
                            file_path.to_path_buf(),
                            files.clone(),
                        )
                    });
                    let subscription =
                        super::external_folders::subscribe_bases(cx, &entity, note.clone(), tab);
                    self.bases_views.insert(note.clone(), entity);
                    self.external_subscriptions.insert(
                        note.clone(),
                        ExternalSubscription {
                            tab,
                            _subscription: subscription,
                        },
                    );
                }
            }
            ExternalKind::Pdf => {
                if !self.pdf_views.contains_key(note) {
                    let weak = cx.weak_entity();
                    let inserter: Rc<dyn Fn(String, &mut App)> = Rc::new(move |text, app| {
                        let _ = weak.update(app, |this: &mut Self, cx| {
                            this.insert_pdf_quote(text, cx);
                        });
                    });
                    let entity = cx.new(|cx| {
                        crate::rich::pdf_view::PdfView::new(
                            cx,
                            file_path.to_path_buf(),
                            root.to_path_buf(),
                        )
                        .with_files(files.clone())
                        .with_note_inserter(inserter)
                    });
                    self.pdf_views.insert(note.clone(), entity);
                }
            }
            ExternalKind::Unsupported => {}
        }
    }

    /// Closes the tabs of a saved layout that have nothing to show: only the
    /// graph, indexed notes and existing canvas, base and PDF files are kept.
    pub(super) fn drop_unrestorable_tabs(&self, workspace: &mut Workspace) {
        let root = self.session.vault_root();
        let stale: Vec<TabId> = workspace
            .tabs()
            .filter(|tab| {
                let note = tab.note();
                let indexed = self
                    .session
                    .index()
                    .is_some_and(|index| index.contains(note));
                let file = std::path::Path::new(note.as_str());
                let external = external_kind(file).is_some()
                    && root
                        .and_then(|root| crate::vault_files::resolve(root, file))
                        .is_some_and(|path| path.is_file());
                let update_notes = is_update_notes_note(note) && self.update_notes.is_some();
                !(indexed || external || is_graph_view_note(note) || update_notes)
            })
            .map(Tab::id)
            .collect();
        for tab in stale {
            let _ = workspace.close_tab(tab);
        }
    }

    /// Creates the views of the main workspace's external file tabs.
    pub(super) fn restore_external_views(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            return;
        };
        let tabs: Vec<(TabId, NoteId)> = self
            .session
            .workspace()
            .tabs()
            .map(|tab| (tab.id(), tab.note().clone()))
            .collect();
        for (tab, note) in tabs {
            let file = PathBuf::from(note.as_str());
            if self
                .session
                .index()
                .is_some_and(|index| index.contains(&note))
            {
                continue;
            }
            if let Some(kind) = external_kind(&file) {
                self.ensure_external_view(&note, tab, kind, &file, &root, cx);
            }
        }
    }

    pub(super) fn save_external(&mut self, note: &NoteId, cx: &mut Context<Self>) -> bool {
        let canvas = self.canvas_views.contains_key(note);
        let result = if let Some(view) = self.canvas_views.get(note).cloned() {
            let before = view
                .read(cx)
                .is_dirty()
                .then(|| view.read(cx).saved_text().to_owned());
            if let Some(before) = before.as_deref() {
                let _snapshotted = self
                    .session
                    .save_file_recovery_snapshot(note.as_str(), before);
            }
            match view.update(cx, crate::canvas_view::CanvasView::save) {
                Ok(()) => Ok(()),
                Err(CanvasSaveError::Failed(error)) => Err(error),
                Err(CanvasSaveError::Conflict {
                    kind,
                    expected,
                    observed,
                }) => {
                    self.queue_conflict(
                        ConflictNotice {
                            note: note.clone(),
                            path: note.as_str().to_owned(),
                            kind,
                            expected,
                            observed,
                        },
                        cx,
                    );
                    Err(match kind {
                        ConflictKind::Modified => "The canvas changed on disk".to_owned(),
                        ConflictKind::Deleted => "The canvas was deleted on disk".to_owned(),
                    })
                }
            }
        } else if let Some(view) = self.bases_views.get(note) {
            view.update(cx, crate::bases_view::BasesView::save)
        } else {
            return false;
        };
        match result {
            Ok(()) => {
                if canvas {
                    self.session.invalidate_canvas_search(note);
                }
                self.set_note_tabs_dirty(note, TabDirty::Clean);
                self.track_external_dirty(note, TabDirty::Clean);
                self.invalidate_canvas_previews(&[note.as_str().to_owned()], cx);
                self.status = "Saved".to_owned();
                true
            }
            Err(error) => {
                self.status = error;
                false
            }
        }
    }

    /// Applies the user's choice for a canvas that changed on disk.
    pub(super) fn resolve_canvas_conflict(
        &mut self,
        conflict: ConflictNotice,
        view: &Entity<crate::canvas_view::CanvasView>,
        resolution: ConflictResolution,
        cx: &mut Context<Self>,
    ) {
        let resolved = match resolution {
            ConflictResolution::KeepLocal => {
                let before = view.read(cx).saved_text().to_owned();
                let _snapshotted = self
                    .session
                    .save_file_recovery_snapshot(conflict.note.as_str(), &before);
                view.update(cx, crate::canvas_view::CanvasView::save_over_disk)
                    .map(|()| "Saved".to_owned())
            }
            ConflictResolution::ReloadDisk => Ok("Reloaded canvas from disk".to_owned()),
            ConflictResolution::SaveCopy => {
                let text = view.read(cx).text();
                self.save_canvas_conflict_copy(&conflict.note, &text)
                    .map(|copy| format!("Preserved conflict copy at {copy}"))
            }
        };
        match resolved {
            Ok(status) => {
                if conflict.note.as_str().ends_with(".canvas") {
                    self.session.invalidate_canvas_search(&conflict.note);
                }
                if resolution != ConflictResolution::KeepLocal {
                    view.update(cx, crate::canvas_view::CanvasView::reload_from_disk);
                }
                self.set_note_tabs_dirty(&conflict.note, TabDirty::Clean);
                self.track_external_dirty(&conflict.note, TabDirty::Clean);
                if conflict.kind == ConflictKind::Deleted
                    && resolution != ConflictResolution::KeepLocal
                {
                    self.close_external_tabs(&conflict.note, cx);
                }
                self.show_next_conflict(cx);
                if self.conflict.is_none() {
                    self.status = status;
                }
            }
            Err(error) => {
                self.status = error;
                self.conflict = Some(conflict);
                self.overlay = Overlay::Conflict;
            }
        }
        cx.notify();
    }

    /// Writes `text` as a new canvas beside `note` and returns its path.
    fn save_canvas_conflict_copy(&mut self, note: &NoteId, text: &str) -> Result<String, String> {
        let (parent, name) = note
            .as_str()
            .rsplit_once('/')
            .unwrap_or(("", note.as_str()));
        let stem = name.strip_suffix(".canvas").unwrap_or(name);
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let copy = painit_core::paste::unique_name(
            &format!("{stem}.conflict-{seconds}"),
            "canvas",
            |candidate| self.vault_path_is_taken(&join_folder_child(parent, candidate)),
        );
        let path = join_folder_child(parent, &copy);
        self.session
            .create_vault_file(&path, text.as_bytes())
            .map_err(|error| error.to_string())?;
        self.sidebar_cache.file_tree.key = None;
        Ok(path)
    }

    /// Closes every tab of an external view whose file is gone.
    fn close_external_tabs(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        for tab in self.session.workspace().find_tabs_by_note(note) {
            let closed_kind = if self.loaded_tab == Some(tab) {
                ClosedTabKind::Active
            } else {
                ClosedTabKind::Background
            };
            self.pinned_tabs.remove(&tab);
            if let Err(error) = self.session.close_tab(tab) {
                tracing::warn!(%error, "could not close the tab of a deleted canvas");
            }
            self.finish_close_tab(note, closed_kind, cx);
        }
    }

    /// `canvas:export-as-image`: writes the active canvas as a PNG beside it.
    pub(super) fn export_active_canvas(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a canvas to export it".to_owned();
            cx.notify();
            return;
        };
        let Some(view) = self.canvas_views.get(&note).cloned() else {
            self.status = "Open a canvas to export it".to_owned();
            cx.notify();
            return;
        };
        let request = view.read_with(cx, |view, _| view.export_request());
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        self.status = "Exporting canvas image…".to_owned();
        cx.notify();
        let task = cx.background_spawn(async move {
            let bytes = crate::canvas_view::export_png(
                &request.canvas,
                request.theme,
                &request.root,
            )?;
            request.files.replace(&request.target, &bytes)?;
            Ok::<PathBuf, String>(request.target)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(path) => format!("Exported {}", path.display()),
                    Err(error) => error,
                };
                cx.notify();
            });
        })
        .detach();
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
        if let Overlay::Refactor(RefactorPrompt::Input(kind)) = self.overlay.clone() {
            if kind.needs_second_field() {
                self.pending_focus = Some(FocusTarget::DialogSecond);
                cx.notify();
            } else {
                self.submit_refactor_input(cx);
            }
            return;
        }
        if matches!(self.overlay, Overlay::Composer(ComposerPrompt::Pick(_))) {
            self.submit_composer_pick(content, Placement::Append, cx);
            return;
        }
        let value = content.trim().to_owned();
        if value.is_empty()
            && !matches!(
                self.overlay,
                Overlay::Dialog(
                    DialogMode::SettingText(_)
                        | DialogMode::CalloutField { .. }
                        | DialogMode::CalloutFallback
                        | DialogMode::EncryptFolder
                        | DialogMode::InstallPlugin(_)
                )
            )
        {
            self.status = if matches!(
                self.overlay,
                Overlay::Dialog(
                    DialogMode::BackupVault
                        | DialogMode::RestoreBackup(_)
                        | DialogMode::ExportVaultHtml
                )
            ) {
                "Enter a path".to_owned()
            } else {
                "Enter a name".to_owned()
            };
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
            Overlay::Dialog(DialogMode::EncryptFolder) => {
                self.overlay = Overlay::None;
                self.start_encrypt_folder(value, cx);
            }
            Overlay::Dialog(DialogMode::SaveWorkspace) => {
                self.save_workspace_named(&value, cx);
                self.overlay = Overlay::Workspaces;
                self.pending_focus = Some(FocusTarget::Workspace);
            }
            Overlay::Dialog(DialogMode::SettingText(SettingText::AccentColor)) => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    self.set_accent_color(None, cx);
                    self.overlay = Overlay::Settings;
                    self.pending_focus = Some(FocusTarget::Settings);
                } else if let Some(normalized) = crate::theme::normalize_hex_color(trimmed) {
                    self.set_accent_color(Some(&normalized), cx);
                    self.overlay = Overlay::Settings;
                    self.pending_focus = Some(FocusTarget::Settings);
                } else {
                    self.status = "Accent color must be a hex color like #3B82F6".to_owned();
                }
                cx.notify();
            }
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
            Overlay::Dialog(DialogMode::CalloutField { id, field }) => {
                self.overlay = Overlay::Settings;
                self.pending_focus = Some(FocusTarget::Settings);
                self.apply_callout_field(&id, field, value, cx);
            }
            Overlay::Dialog(DialogMode::NewCallout) => {
                self.overlay = Overlay::Settings;
                self.pending_focus = Some(FocusTarget::Settings);
                self.create_callout(&value, cx);
            }
            Overlay::Dialog(DialogMode::Secret(existing)) => {
                let secret_value = self.dialog_second_input.read(cx).content().to_owned();
                self.save_secret(existing.as_deref(), &value, &secret_value, cx);
            }
            Overlay::Dialog(DialogMode::CalloutFallback) => {
                self.overlay = Overlay::Settings;
                self.pending_focus = Some(FocusTarget::Settings);
                self.set_callout_fallback(&value, cx);
            }
            Overlay::Dialog(DialogMode::CalloutImport) => {
                self.overlay = Overlay::Settings;
                self.pending_focus = Some(FocusTarget::Settings);
                self.import_callout_json(&value, cx);
            }
            Overlay::Dialog(DialogMode::InstallPlugin(expected)) => {
                if value.is_empty() {
                    self.status = "Enter a plugin folder, ZIP archive, or URL".to_owned();
                    cx.notify();
                    return;
                }
                self.overlay = Overlay::Settings;
                self.pending_focus = Some(FocusTarget::Settings);
                self.install_plugin_source(value, expected, cx);
            }
            Overlay::Dialog(DialogMode::BackupVault) => {
                self.start_backup_vault(value, cx);
            }
            Overlay::Dialog(DialogMode::RestoreBackup(None)) => {
                let archive = PathBuf::from(&value);
                if !archive.is_file() {
                    self.status = format!("Backup archive not found: {}", archive.display());
                    cx.notify();
                    return;
                }
                let target = super::backup_actions::default_restore_target(&archive);
                self.dialog_input
                    .update(cx, |input, cx| input.load_content(target, cx));
                self.overlay = Overlay::Dialog(DialogMode::RestoreBackup(Some(value)));
                self.pending_focus = Some(FocusTarget::Dialog);
                cx.notify();
            }
            Overlay::Dialog(DialogMode::RestoreBackup(Some(archive))) => {
                self.start_restore_backup(PathBuf::from(archive), PathBuf::from(value), cx);
            }
            Overlay::Dialog(DialogMode::ExportVaultHtml) => {
                self.start_export_vault_html(PathBuf::from(value), cx);
            }
            Overlay::None
            | Overlay::Welcome
            | Overlay::Palette(_)
            // Handled before this match so the stored link target, not the
            // dialog text, is the value used to create the note.
            | Overlay::CreateLink(_)
            | Overlay::Settings
            | Overlay::Conflict
            | Overlay::ConfirmUnsaved(_)
            | Overlay::FileMenu { .. }
            | Overlay::SidebarMenu { .. }
            | Overlay::EditorMenu { .. }
            | Overlay::PreviewMenu { .. }
            | Overlay::ConfirmDelete(_)
            | Overlay::ConfirmDeleteFolder(_)
 | Overlay::ConfirmReplaceAll(_)
            | Overlay::Refactor(_)
            | Overlay::ConfirmLinkEdit(_)
            | Overlay::Recovery
            | Overlay::ConfirmClearHistory
            | Overlay::ConfirmDiscardRecording(_)
            | Overlay::Git
            | Overlay::Workspaces
            | Overlay::ThemeBrowser
            | Overlay::Slides
            | Overlay::Help
            | Overlay::DebugInfo
            | Overlay::TabSwitcher
            | Overlay::Diagnostics
            | Overlay::EncryptedFiles
            | Overlay::CopySearchResults
            | Overlay::Composer(_) => {}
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

    pub(super) fn find_options(&self) -> painit_core::text::FindOptions {
        painit_core::text::FindOptions {
            regex: self.find_regex,
            case_sensitive: self.find_case_sensitive,
        }
    }

    pub(super) fn find_next(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        if query.is_empty() {
            return;
        }
        let options = self.find_options();
        match self.editor.update(cx, |editor, cx| {
            editor.select_next_match_with(&query, options, cx)
        }) {
            Ok(Some(index)) => {
                let summary = self.editor.read(cx).find_summary(&query, options);
                self.status = format!("Match {} of {}", index.saturating_add(1), summary.total);
            }
            Ok(None) => self.status = "No matches".to_owned(),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn find_previous(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        if query.is_empty() {
            return;
        }
        let options = self.find_options();
        match self.editor.update(cx, |editor, cx| {
            editor.select_previous_match_with(&query, options, cx)
        }) {
            Ok(Some(index)) => {
                let summary = self.editor.read(cx).find_summary(&query, options);
                self.status = format!("Match {} of {}", index.saturating_add(1), summary.total);
            }
            Ok(None) => self.status = "No matches".to_owned(),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Turns every match of the current find query into a cursor.
    pub(super) fn find_all(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        if query.is_empty() {
            return;
        }
        let options = self.find_options();
        match self.editor.update(cx, |editor, cx| {
            editor.select_all_matches(&query, options, cx)
        }) {
            Ok(count) => self.status = format!("{count} matches selected"),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn replace_current(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        let replacement = self.replace_input.read(cx).content().to_owned();
        let options = self.find_options();
        let replaced = self.editor.update(cx, |editor, cx| {
            editor.replace_current_match(&query, &replacement, options, cx)
        });
        self.status = if replaced {
            "Replaced match".to_owned()
        } else {
            "No matches".to_owned()
        };
        cx.notify();
    }

    pub(super) fn replace_all(&mut self, cx: &mut Context<Self>) {
        let query = self.find_input.read(cx).content().to_owned();
        let replacement = self.replace_input.read(cx).content().to_owned();
        let options = self.find_options();
        match self.editor.update(cx, |editor, cx| {
            editor.replace_all_with(&query, &replacement, options, cx)
        }) {
            Ok(count) => self.status = format!("Replaced {count} occurrences"),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }
}
