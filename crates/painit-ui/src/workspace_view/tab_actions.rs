use painit_core::index::ResolvedTarget;

use super::*;

/// Where a followed link leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LinkDestination {
    /// The link names nothing.
    Nowhere,
    /// A note, and the heading or block in it.
    Note {
        note: NoteId,
        subpath: Option<String>,
    },
    /// A vault file such as a canvas or PDF, with its `#page` part.
    File(String),
    /// No file has this name.
    Missing(String),
}

/// Whether a link opens outside painit.
pub(super) fn is_web_link(target: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| target.starts_with(scheme))
}

impl WorkspaceView {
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
        self.open_link_from(None, target, cx);
    }

    /// The link handler a surface showing `owner` uses, so a click there
    /// follows and toggles against the note the surface shows.
    ///
    /// `None` is for surfaces that always show the active note.
    #[allow(
        clippy::unused_self,
        reason = "call sites read naturally as view.link_handler(...)"
    )]
    pub(super) fn link_handler(
        &self,
        owner: Option<NoteId>,
        cx: &mut Context<Self>,
    ) -> LinkHandler {
        let weak = cx.weak_entity();
        Rc::new(move |target, app| {
            let owner = owner.clone();
            let _ = weak.update(app, |this: &mut Self, cx| {
                this.open_link_from(owner.as_ref(), target, cx);
            });
        })
    }

    /// Follows a link or task box clicked in a surface showing `owner`; `None`
    /// means the surface shows the active note.
    pub(super) fn open_link_from(
        &mut self,
        owner: Option<&NoteId>,
        target: String,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.close_page_preview(cx);
        let target = target.trim();
        if let Some(task) = crate::preview::task_toggle(target) {
            self.toggle_link_task(owner, task, cx);
            return;
        }
        if is_web_link(target) {
            cx.open_url(target);
            return;
        }
        let source = owner
            .cloned()
            .or_else(|| self.session.active_note().cloned());
        match self.link_destination(target, source.as_ref()) {
            LinkDestination::Nowhere => {}
            LinkDestination::Note { note, subpath } => {
                self.open_note(note.clone(), cx);
                self.jump_in_note(&note, subpath.as_deref(), cx);
            }
            LinkDestination::File(path) => self.open_external(PathBuf::from(path), cx),
            LinkDestination::Missing(name) => {
                self.status = format!("No note matches [[{name}]]");
                self.overlay = Overlay::CreateLink(name);
                self.pending_focus = Some(FocusTarget::Workspace);
                cx.notify();
            }
        }
    }

    /// Flips the task box a click in a surface showing `owner` landed on.
    ///
    /// A hover card or a stacked tab can show a note that is not the active
    /// one, and its boxes belong to the note it shows.
    fn toggle_link_task(
        &mut self,
        owner: Option<&NoteId>,
        task: crate::preview::TaskToggle<'_>,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = task.embedded {
            if let Err(message) = self.toggle_embedded_task(path, task.line, cx) {
                self.status = message;
            }
            cx.notify();
            return;
        }
        let other = owner.filter(|note| self.session.active_note() != Some(*note));
        let Some(note) = other else {
            self.toggle_task_line(task.line, cx);
            return;
        };
        if let Err(message) = self.toggle_preview_task(note, task.line, cx) {
            self.status = message;
        }
        cx.notify();
    }

    /// Where a link written in `source` leads. The folder of `source` decides
    /// between files of the same name and anchors relative paths.
    pub(super) fn link_destination(
        &self,
        target: &str,
        source: Option<&NoteId>,
    ) -> LinkDestination {
        let (name, subpath) = match target.split_once('#') {
            Some((name, subpath)) => (name, Some(subpath).filter(|sub| !sub.is_empty())),
            None => (target, None),
        };
        if name.is_empty() && subpath.is_none() {
            return LinkDestination::Nowhere;
        }
        let resolved = self.session.index().and_then(|index| {
            source
                .and_then(|note| NotePath::parse(note.as_str()).ok())
                .map_or_else(
                    || index.resolve_link(name).map(ResolvedTarget::Note),
                    |source| index.resolve_link_from(name, &source),
                )
        });
        match resolved {
            Some(ResolvedTarget::Note(note)) => LinkDestination::Note {
                note,
                subpath: subpath.map(ToOwned::to_owned),
            },
            Some(ResolvedTarget::Attachment(path)) => LinkDestination::File(
                subpath.map_or_else(|| path.clone(), |subpath| format!("{path}#{subpath}")),
            ),
            None if external_kind(std::path::Path::new(name)).is_some() => {
                LinkDestination::File(target.to_owned())
            }
            None if name.is_empty() => LinkDestination::Nowhere,
            None => LinkDestination::Missing(name.to_owned()),
        }
    }

    /// Moves to the heading or block a followed link names.
    fn jump_in_note(&mut self, note: &NoteId, subpath: Option<&str>, cx: &mut Context<Self>) {
        let Some(subpath) = subpath else {
            return;
        };
        if self.session.active_note() != Some(note) {
            return;
        }
        let line = self
            .session
            .note_content(note)
            .and_then(|content| subpath_line(content, subpath));
        match line {
            Some(line) => self.jump_to_heading(line, cx),
            None => self.status = format!("Subpath not found: {subpath}"),
        }
        cx.notify();
    }

    /// Opens an internal link target in a horizontal split to the right.
    pub(super) fn open_link_to_right(&mut self, target: String, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let source = self.session.active_note().cloned();
        match self.link_destination(target.trim(), source.as_ref()) {
            LinkDestination::Nowhere => return,
            LinkDestination::File(path) => {
                self.open_external(PathBuf::from(path), cx);
                return;
            }
            LinkDestination::Note { note, subpath } => {
                let title = self.session.note_title(&note).map(ToOwned::to_owned);
                self.commit_active_preedit(cx);
                match self.session.workspace_mut().split(
                    SplitAxis::Horizontal,
                    title.map(|title| (note.clone(), title)),
                ) {
                    Ok(pane) => {
                        if let Some(tab_id) = self
                            .session
                            .workspace()
                            .pane(pane)
                            .and_then(Pane::active_tab_id)
                        {
                            self.apply_default_view(tab_id);
                        }
                        self.session.ensure_draft(&note);
                        let opened = note.clone();
                        self.file_selection = Some(note);
                        self.overlay = Overlay::None;
                        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                        self.pending_focus = Some(self.note_focus_target());
                        self.status = "Opened link in a split".to_owned();
                        self.jump_in_note(&opened, subpath.as_deref(), cx);
                    }
                    Err(error) => self.status = error.to_string(),
                }
            }
            LinkDestination::Missing(name) => {
                self.status = format!("No note matches [[{name}]]");
                self.overlay = Overlay::CreateLink(name);
                self.pending_focus = Some(FocusTarget::Workspace);
            }
        }
        cx.notify();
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
        let date = add_days(local_now(), day_offset).date();
        self.open_periodic_note(Period::Daily, date, cx);
    }

    /// Opens the note for `period` containing `date`, creating it when it does
    /// not exist yet.
    pub(super) fn open_periodic_note(
        &mut self,
        period: Period,
        date: jiff::civil::Date,
        cx: &mut Context<Self>,
    ) {
        let path = match self.periodic_note_path(period, date) {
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
            .periodic_template(period)
            .to_owned();
        let source =
            match self.expand_template_at(&template, path.title(), Self::periodic_stamp(date)) {
                Ok(source) => source,
                Err(error) => {
                    self.status = error;
                    cx.notify();
                    return;
                }
            };
        match self.session.create_note_with_content(path, source) {
            Ok(note) => {
                self.file_selection = Some(note.clone());
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Opens the current note for `period`.
    pub(super) fn open_periodic_today(&mut self, period: Period, cx: &mut Context<Self>) {
        self.open_periodic_note(period, local_now().date(), cx);
    }

    /// The template stamp for a periodic note dated `date`, keeping the
    /// current clock time for `{{time}}`.
    fn periodic_stamp(date: jiff::civil::Date) -> painit_core::templates::Stamp {
        let now = stamp_from(&local_now());
        let mut at = painit_core::periodic::stamp_for_date(date, now.offset_seconds);
        at.hour = now.hour;
        at.minute = now.minute;
        at.second = now.second;
        at
    }

    pub(super) fn open_daily_step(&mut self, step: PeriodStep, cx: &mut Context<Self>) {
        self.open_periodic_step(Period::Daily, step, cx);
    }

    pub(super) fn open_periodic_step(
        &mut self,
        period: Period,
        step: PeriodStep,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.session.index() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        // A format that cannot be rendered is reported, not searched.
        let today = local_now().date();
        if let Err(error) = self.periodic_note_path(period, today) {
            self.status = error;
            cx.notify();
            return;
        }
        let limit = match period {
            Period::Daily => 3660_i64,
            Period::Weekly => 1040_i64,
            Period::Monthly => 1200_i64,
        };
        for distance in 1..=limit {
            let offset = if step == PeriodStep::Next {
                distance
            } else {
                -distance
            };
            let Some(date) = painit_core::periodic::shift_date(today, period, offset) else {
                break;
            };
            let Ok(path) = self.periodic_note_path(period, date) else {
                break;
            };
            if index.contains(&NoteId::from_path(&path)) {
                self.open_note(NoteId::from_path(&path), cx);
                return;
            }
        }
        self.status = match step {
            PeriodStep::Next => format!("No next {} note", period.label()),
            PeriodStep::Previous => format!("No previous {} note", period.label()),
        };
        cx.notify();
    }

    pub(super) fn periodic_note_path(
        &self,
        period: Period,
        date: jiff::civil::Date,
    ) -> Result<NotePath, String> {
        let options = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::daily_notes)
            .unwrap_or_default();
        let offset = stamp_from(&local_now()).offset_seconds;
        let stamp = painit_core::periodic::stamp_for_date(date, offset);
        painit_core::periodic::note_path(&options, period, &stamp)
            .map_err(|error| error.to_string())
    }

    /// Where a new note named `name` goes. A name that already says its
    /// folder is kept; a bare one goes to the configured location.
    pub(super) fn new_note_path(&self, name: &str) -> String {
        if name.contains('/') {
            return name.to_owned();
        }
        match self.configured_new_note_folder() {
            Some(folder) if !folder.is_empty() => format!("{folder}/{name}"),
            _ => name.to_owned(),
        }
    }

    /// The configured folder for new notes, `None` when none is configured.
    pub(super) fn configured_new_note_folder(&self) -> Option<String> {
        let current = self
            .session
            .active_note()
            .filter(|note| !is_graph_view_note(note))
            .map(NoteId::as_str);
        self.session
            .vault_settings()?
            .app
            .new_note_folder(current)
            .map(|folder| folder.trim_matches('/').to_owned())
    }

    /// Returns the note template's expansion, empty when there is none to read,
    /// or the reason it cannot be expanded.
    pub(super) fn expand_template(
        &mut self,
        template: &str,
        title: &str,
    ) -> Result<String, String> {
        let stamp = stamp_from(&local_now());
        self.expand_template_at(template, title, stamp)
    }

    pub(super) fn expand_template_at(
        &mut self,
        template: &str,
        title: &str,
        stamp: painit_core::templates::Stamp,
    ) -> Result<String, String> {
        if template.is_empty() {
            return Ok(String::new());
        }
        let template_path = if has_markdown_extension(template) {
            template.to_owned()
        } else {
            format!("{template}.md")
        };
        let Ok(note) = NoteId::new(template_path) else {
            return Ok(String::new());
        };
        let Some(cached_content) = self
            .session
            .index()
            .and_then(|index| index.note(&note))
            .map(|indexed| indexed.content().map(|body| body.as_str().to_owned()))
        else {
            return Ok(String::new());
        };
        let content = match cached_content {
            Some(content) => content,
            None => match self.session.ensure_note_loaded(&note) {
                Ok(content) => content.into_string(),
                Err(_) => return Ok(String::new()),
            },
        };
        let formats = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::templates)
            .unwrap_or_default();
        painit_core::templates::try_expand(
            &content,
            &painit_core::templates::Context {
                at: stamp,
                date_format: formats.date_format(),
                time_format: formats.time_format(),
                title,
            },
        )
        .map_err(|error| error.to_string())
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
        if let Err(error) =
            painit_core::templates::try_format(options.format(), &stamp_from(&local_now()))
        {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        let mut created = None;
        for offset in 0..=1440_i64 {
            let at = add_minutes(local_now(), offset);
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
        let source = match self.expand_template(&template, path.title()) {
            Ok(source) => source,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        match self.session.create_note_with_content(path, source) {
            Ok(note) => {
                self.file_selection = Some(note);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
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
        let embeds = self.live_embed_resolver();
        let view = cx.new(|cx| crate::slides_view::SlidesView::new(&source, embeds, theme, cx));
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

    pub(super) fn open_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note to see its local history".to_owned();
            cx.notify();
            return;
        };
        let Some(path) = self.recovery_target_path(&note) else {
            self.status = "Local history is only available for notes and canvases".to_owned();
            cx.notify();
            return;
        };
        match self.session.recovery_snapshots_for_path(&path) {
            Ok(entries) => {
                self.recovery_note = Some(note.clone());
                self.recovery_path = Some(path);
                self.recovery_entries = entries;
                self.recovery_selection = 0;
                self.load_recovery_selection(cx);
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
        if self.recovery_entries.get(index).is_none() {
            return;
        }
        self.recovery_selection = index;
        self.load_recovery_selection(cx);
        cx.notify();
    }

    pub(super) fn restore_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.recovery_note.clone() else {
            return;
        };
        let Some(entry) = self.recovery_entries.get(self.recovery_selection) else {
            return;
        };
        let Some(path) = self.recovery_path.clone() else {
            return;
        };
        let content = match self
            .session
            .read_recovery_snapshot_for_path(&path, &entry.id)
        {
            Ok(content) => content,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        let restored = if let Some(view) = self.canvas_views.get(&note).cloned() {
            let snapshot = {
                let canvas = view.read(cx);
                self.session
                    .snapshot_file_text(&path, &canvas.text())
                    .map_err(|error| error.to_string())
            };
            match snapshot {
                Ok(()) => view.update(cx, |view, cx| view.restore_text(&content, cx)),
                Err(error) => Err(error),
            }
        } else {
            self.restore_note_text(&note, content, cx)
                .map_err(|error| error.to_string())
        };
        match restored {
            Ok(()) => {
                self.overlay = Overlay::None;
                self.pending_focus = Some(self.note_focus_target());
                self.status = "Restored local history into the editor".to_owned();
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }

    pub(super) fn delete_recovery(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.recovery_path.clone() else {
            return;
        };
        let Some(entry) = self.recovery_entries.get(self.recovery_selection).cloned() else {
            return;
        };
        match self
            .session
            .delete_recovery_snapshot_for_path(&path, &entry.id)
        {
            Ok(()) => {
                match self.session.recovery_snapshots_for_path(&path) {
                    Ok(entries) => {
                        self.recovery_entries = entries;
                        self.recovery_selection = self
                            .recovery_selection
                            .min(self.recovery_entries.len().saturating_sub(1));
                        self.load_recovery_selection(cx);
                    }
                    Err(error) => self.status = error.to_string(),
                }
                self.status = "Snapshot deleted".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn clear_recovery_history(&mut self, cx: &mut Context<Self>) {
        match self.session.clear_recovery_history() {
            Ok(()) => {
                self.recovery_entries.clear();
                self.recovery_selection = 0;
                self.recovery_preview.clear();
                self.recovery_diff = None;
                if self.overlay == Overlay::ConfirmClearHistory {
                    self.overlay = Overlay::Recovery;
                }
                self.status = "Local history cleared".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    fn recovery_target_path(&self, note: &NoteId) -> Option<String> {
        if self.canvas_views.contains_key(note) {
            Some(note.as_str().to_owned())
        } else {
            self.session
                .note_path(note)
                .map(|path| path.as_str().to_owned())
        }
    }

    fn recovery_current_text(&self, note: &NoteId, cx: &App) -> Option<String> {
        if let Some(view) = self.canvas_views.get(note) {
            return Some(view.read(cx).text());
        }
        self.session.note_content(note).map(ToOwned::to_owned)
    }

    fn load_recovery_selection(&mut self, cx: &App) {
        let Some(note) = self.recovery_note.clone() else {
            return;
        };
        let Some(path) = self.recovery_path.clone() else {
            return;
        };
        let Some(entry) = self.recovery_entries.get(self.recovery_selection) else {
            self.recovery_preview.clear();
            self.recovery_diff = None;
            return;
        };
        let snapshot = self
            .session
            .read_recovery_snapshot_for_path(&path, &entry.id)
            .unwrap_or_default();
        self.recovery_diff = self.recovery_current_text(&note, cx).map(|current| {
            painit_core::git::diff_text(
                &path,
                Some(&snapshot),
                Some(&current),
                "snapshot",
                "current",
            )
        });
        self.recovery_preview = snapshot;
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

    /// Moves a dragged tab into `pane_id`.
    pub(super) fn drop_tab_on_pane(&mut self, tab: TabId, pane_id: PaneId, cx: &mut Context<Self>) {
        match self.session.workspace_mut().move_tab_to_pane(tab, pane_id) {
            Ok(active) => {
                self.linking_source = None;
                self.pinned_tabs = self
                    .pinned_tabs
                    .iter()
                    .copied()
                    .filter(|id| self.session.workspace().tab(*id).is_some())
                    .collect();
                let _ = active;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.status = "Tab moved".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Moves a dragged tab to a new split on `pane_id`'s chosen edge.
    pub(super) fn drop_tab_on_pane_edge(
        &mut self,
        tab: TabId,
        pane_id: PaneId,
        axis: SplitAxis,
        before: bool,
        cx: &mut Context<Self>,
    ) {
        match self
            .session
            .workspace_mut()
            .move_tab_to_split(tab, pane_id, axis, before)
        {
            Ok(_) => {
                self.linking_source = None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.status = "Tab moved to a split".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Starts picking the tab to link with `source`.
    pub(super) fn begin_linking_tab(&mut self, source: TabId, cx: &mut Context<Self>) {
        self.linking_source = Some(source);
        self.overlay = Overlay::None;
        self.pending_focus = Some(FocusTarget::Workspace);
        self.status = "Click a tab to link with".to_owned();
        cx.notify();
    }

    /// Links the picked source tab with the clicked `target` tab.
    pub(super) fn finish_linking_tab(&mut self, target: TabId, cx: &mut Context<Self>) {
        let Some(source) = self.linking_source.take() else {
            return;
        };
        if source == target {
            self.status = "Choose another tab".to_owned();
            cx.notify();
            return;
        }
        match self.session.workspace_mut().link_tabs(source, target) {
            Ok(()) => {
                self.status = "Tabs linked".to_owned();
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Removes `tab` from its link.
    pub(super) fn unlink_tab_action(&mut self, tab: TabId, cx: &mut Context<Self>) {
        match self.session.workspace_mut().unlink_tab(tab) {
            Ok(()) => self.status = "Tab unlinked".to_owned(),
            Err(error) => self.status = error.to_string(),
        }
        self.linking_source = None;
        cx.notify();
    }

    /// Navigates every linked note tab to the note `leader` opened.
    pub(super) fn follow_linked_tabs(&mut self, leader: TabId, note: &NoteId) {
        if is_graph_view_note(note) {
            return;
        }
        let Some(link) = self
            .session
            .workspace()
            .tab(leader)
            .and_then(|tab| tab.link().map(str::to_owned))
        else {
            return;
        };
        let Some(title) = self.session.note_title(note).map(str::to_owned) else {
            return;
        };
        let followers: Vec<TabId> = self
            .session
            .workspace()
            .tabs()
            .filter(|tab| {
                tab.id() != leader
                    && self.pane_of_tab(tab.id()) != self.pane_of_tab(leader)
                    && tab.link() == Some(link.as_str())
                    && !is_graph_view_note(tab.note())
                    && tab.note() != note
            })
            .map(Tab::id)
            .collect();
        for id in followers {
            if let Some(tab) = self.session.workspace_mut().tab_mut(id) {
                tab.navigate_to(note.clone(), title.clone());
            }
        }
    }

    pub(super) fn save_workspace(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.vault_settings().is_none() {
            self.status = "Open a vault to save a workspace".to_owned();
            cx.notify();
            return;
        }
        self.open_dialog(DialogMode::SaveWorkspace, cx);
    }

    pub(super) fn save_workspace_named(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            self.status = "Enter a workspace name".to_owned();
            cx.notify();
            return;
        }
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to save a workspace".to_owned();
            cx.notify();
            return;
        };
        let mut saved = settings.workspaces.clone().unwrap_or_default();
        let pinned: Vec<String> = self
            .pinned_tabs
            .iter()
            .filter_map(|tab| self.session.workspace().tab(*tab))
            .map(|tab| tab.note().as_str().to_owned())
            .collect();
        let root = workspace_node_value(self.session.workspace().root());
        let active = self
            .session
            .active_note()
            .map(|note| note.as_str().to_owned());
        let obsidian =
            painit_core::settings::update_obsidian_workspace(None, &root, active.as_deref());
        let mut layout = json!({
            "root": root,
            "stacked": self.stacked_tabs,
            "pinned": pinned,
        });
        if let Some(object) = layout.as_object_mut() {
            for key in ["main", "active", "lastOpenFiles"] {
                if let Some(value) = obsidian.get(key) {
                    object.insert(key.to_owned(), value.clone());
                }
            }
        }
        saved.insert(name.to_owned(), layout);
        saved.active = Some(name.to_owned());
        settings.workspaces = Some(saved);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = format!("Saved workspace {name}"),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn open_workspaces_modal(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.vault_settings().is_none() {
            self.status = "Open a vault to manage workspaces".to_owned();
            cx.notify();
            return;
        }
        self.overlay = Overlay::Workspaces;
        self.pending_focus = Some(FocusTarget::Workspace);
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
        self.load_workspace_named(&name, cx);
    }

    pub(super) fn load_workspace_named(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to load a workspace".to_owned();
            cx.notify();
            return;
        };
        let saved = settings.workspaces.clone().unwrap_or_default();
        let Some(layout) = saved.get(name).cloned() else {
            self.status = format!("No saved workspace named {name}");
            cx.notify();
            return;
        };
        let root = layout
            .get("root")
            .cloned()
            .or_else(|| painit_core::settings::obsidian_workspace_layout(&layout));
        let Some(root) = root else {
            self.status = "Saved workspace has no layout".to_owned();
            cx.notify();
            return;
        };
        let mut workspace = Workspace::new();
        let first = workspace.focused_pane_id();
        if let Err(error) = restore_workspace_node(&mut workspace, first, &root) {
            self.status = error;
            cx.notify();
            return;
        }
        // The layout's file views are built anew, so their edits go to disk
        // first.
        let dirty: Vec<NoteId> = self.dirty_externals.iter().cloned().collect();
        for note in dirty {
            if !self.save_external(&note, cx) {
                cx.notify();
                return;
            }
        }
        self.drop_unrestorable_tabs(&mut workspace);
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
        self.graph_views.clear();
        self.graph_source_key = None;
        self.graph_current = None;
        self.session.replace_workspace(workspace);
        for note in notes {
            if !is_graph_view_note(&note) && !is_update_notes_note(&note) {
                self.session.ensure_draft(&note);
            }
        }
        self.canvas_views.clear();
        self.bases_views.clear();
        self.pdf_views.clear();
        self.external_subscriptions.clear();
        self.restore_external_views(cx);
        self.loaded_note = None;
        self.loaded_tab = None;
        self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        self.pending_focus = Some(self.note_focus_target());
        self.overlay = Overlay::None;
        self.status = format!("Loaded workspace {name}");
        cx.notify();
    }

    pub(super) fn delete_workspace_named(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to manage workspaces".to_owned();
            cx.notify();
            return;
        };
        let mut saved = settings.workspaces.clone().unwrap_or_default();
        if saved.remove(name).is_none() {
            self.status = format!("No saved workspace named {name}");
            cx.notify();
            return;
        }
        if saved.active.as_deref() == Some(name) {
            saved.active = None;
        }
        settings.workspaces = Some(saved);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = format!("Deleted workspace {name}"),
            Err(error) => self.status = error.to_string(),
        }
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
}
