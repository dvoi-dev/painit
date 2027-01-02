use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};

use painit_core::RefactorRule;

use super::*;
use crate::preview::{ReadingOptions, parse_note_with_callouts};
use crate::session::EditOutcome;

/// Returns an index with unloaded bodies read through the backend. Runs inside
/// background jobs so a warm cache still finds mentions and properties.
pub(super) fn hydrated_snapshot_index(snapshot: &SidebarJobSnapshot) -> Cow<'_, VaultIndex> {
    let paths = snapshot.index.unloaded_note_paths();
    if paths.is_empty() {
        return Cow::Borrowed(&snapshot.index);
    }
    let mut index = snapshot.index.clone();
    if let Some(root) = snapshot.root.as_deref() {
        for path in paths {
            if let Ok(content) = snapshot.backend.read_note(root, &path) {
                let id = NoteId::from_path(&path);
                let _ = index.hydrate_content(&id, content);
            }
        }
    }
    Cow::Owned(index)
}

/// Rows the Search pane lists.
const MAX_SEARCH_ROWS: usize = 50;

/// How often the status line reports a running replacement.
const REPLACE_PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

impl WorkspaceView {
    pub(super) fn schedule_search_debounce(&mut self, query: String, cx: &mut Context<Self>) {
        if query.is_empty() {
            self.commit_search_query(query, cx);
            return;
        }
        self.search_debounce_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.search_query = query;
                this.search_debounce_task = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn commit_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_debounce_task = None;
        if self.search_query != query {
            self.search_query = query;
            self.search_collapsed.clear();
            cx.notify();
        }
    }

    /// Asks before replacing the current search text across the vault. The
    /// matches are counted in the background first.
    pub(super) fn vault_replace_all(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) || self.block_while_replacing(cx) {
            return;
        }
        let query = self.search_input.read(cx).content().to_owned();
        if query.trim().is_empty() {
            self.status = "Enter a search term".to_owned();
            cx.notify();
            return;
        }
        let replacement = self.vault_replace_input.read(cx).content().to_owned();
        // Text still in an open composition belongs to the note as well.
        self.commit_active_preedit(cx);
        self.sync_active_editor_draft(cx);
        let rule = RefactorRule::literal(&query, &replacement, CaseSensitivity::Insensitive);
        let job = match self.session.edit_job(rule.clone()) {
            Ok(job) => job,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        let epoch = self.session.cache_key().vault_epoch;
        let done = self.show_replace_progress("Searching", job.total(), cx);
        let task = cx.background_spawn(async move { job.preview(&done) });
        cx.spawn(async move |this, cx| {
            let preview = task.await;
            let _ = this.update(cx, |this, cx| {
                this.replace_progress = None;
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                if preview.changes == 0 {
                    this.status = format!("No note contains \u{201c}{query}\u{201d}");
                } else if this.overlay == Overlay::None {
                    this.status = this.session.status().to_owned();
                    this.overlay = Overlay::ConfirmReplaceAll(ReplaceAllRequest { rule, preview });
                    this.pending_focus = Some(FocusTarget::Workspace);
                } else {
                    this.status = "Replace all was cancelled by another dialog".to_owned();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs a replacement the user agreed to, in the background.
    pub(super) fn apply_replace_all(
        &mut self,
        request: &ReplaceAllRequest,
        cx: &mut Context<Self>,
    ) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(FocusTarget::Search);
        if self.block_while_replacing(cx) {
            return;
        }
        self.commit_active_preedit(cx);
        self.sync_active_editor_draft(cx);
        self.apply_rule_in_background(request.rule.clone(), "Replacing in", cx);
    }

    /// Runs a rule over the vault in the background and finishes the edit
    /// when it completes.
    pub(super) fn apply_rule_in_background(
        &mut self,
        rule: RefactorRule,
        verb: &'static str,
        cx: &mut Context<Self>,
    ) {
        let job = match self.session.edit_job(rule) {
            Ok(job) => job,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        let epoch = self.session.cache_key().vault_epoch;
        self.session.begin_edit(&job);
        let done = self.show_replace_progress(verb, job.total(), cx);
        let task = cx.background_spawn(async move { job.run(&done) });
        cx.spawn(async move |this, cx| {
            let outcomes = task.await;
            let _ = this.update(cx, |this, cx| {
                this.replace_progress = None;
                if this.session.cache_key().vault_epoch == epoch {
                    this.finish_vault_edit(outcomes, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn finish_vault_edit(&mut self, outcomes: Vec<EditOutcome>, cx: &mut Context<Self>) {
        // Text typed meanwhile must be in the drafts before they are compared.
        self.commit_active_preedit(cx);
        self.sync_active_editor_draft(cx);
        let report = self.session.finish_edit(outcomes);
        if !report.changed.is_empty() {
            self.sidebar_cache.search.key = None;
            self.palette_cache.key = None;
            let active = self.session.active_note().cloned();
            if active.as_ref().is_some_and(|note| {
                report.changed.contains(note)
                    && report
                        .conflicts
                        .iter()
                        .all(|conflict| conflict.note != *note)
            }) {
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
            }
            self.sync_workspace_windows_from_session(cx);
            self.track_active_heading(cx);
            self.schedule_index_cache_flush(cx);
        }
        self.status = if report.failures.is_empty() {
            self.session.status().to_owned()
        } else {
            format!(
                "{}. Left alone: {}",
                self.session.status(),
                report.failures.join("; ")
            )
        };
        for conflict in report.conflicts {
            self.queue_conflict(conflict, cx);
        }
        // Saves were held back while the files were written.
        if self.has_unsaved_changes() {
            self.schedule_autosave(cx);
        }
        cx.notify();
    }

    /// Reports how far a background replacement pass is, until
    /// `replace_progress` is cleared. Returns the counter the job advances.
    pub(super) fn show_replace_progress(
        &mut self,
        verb: &'static str,
        total: usize,
        cx: &mut Context<Self>,
    ) -> Arc<AtomicUsize> {
        let done = Arc::new(AtomicUsize::new(0));
        self.status = format!("{verb} {total} notes\u{2026}");
        let counter = Arc::clone(&done);
        self.replace_progress = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(REPLACE_PROGRESS_INTERVAL)
                    .await;
                let finished = counter.load(Ordering::Relaxed);
                let shown = this.update(cx, |this, cx| {
                    this.status = format!("{verb} {finished}/{total} notes\u{2026}");
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        }));
        done
    }

    /// Refuses an action that would race a running vault-wide replacement.
    pub(super) fn block_while_replacing(&mut self, cx: &mut Context<Self>) -> bool {
        if self.replace_progress.is_none() {
            return false;
        }
        self.status = "Wait for the vault-wide replacement to finish".to_owned();
        cx.notify();
        true
    }

    #[cfg(test)]
    #[allow(
        clippy::cognitive_complexity,
        reason = "One cache refresh coordinates the Files, Search, Tags, Bookmarks and Calendar panes"
    )]
    pub(super) fn refresh_sidebar_cache(&mut self) {
        self.refresh_sidebar_cache_with_context(None);
    }

    /// Refreshes the sidebar caches from render, computing whole-vault panes in
    /// background tasks keyed by the index state.
    pub(super) fn refresh_sidebar_cache_in_background(&mut self, cx: &mut Context<Self>) {
        self.refresh_sidebar_cache_with_context(Some(cx));
    }

    fn refresh_sidebar_cache_with_context(&mut self, mut cx: Option<&mut Context<Self>>) {
        let index_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if !self.left_visible || self.sidebar_tab != SidebarTab::Files {
            self.revealed_active_note = None;
        }
        if self.left_visible {
            match self.sidebar_tab {
                SidebarTab::Files => self.refresh_file_tree_cache(index_key),
                SidebarTab::Search => {
                    let search_key = SearchCacheKey {
                        index: index_key,
                        query: self.search_query.clone(),
                        tag_filter: self.tag_filter.clone(),
                        folder_filter: self.search_folder.clone(),
                        sort: self.search_sort,
                        excluded: self.session.excluded_files().to_vec(),
                    };
                    if self.sidebar_cache.search.key.as_ref() != Some(&search_key) {
                        self.refresh_search_cache(&search_key);
                        self.sidebar_cache.search.key = Some(search_key);
                    }
                }
                SidebarTab::Tags => {
                    if self.sidebar_cache.tags.key != Some(index_key) {
                        let tags = self.session.tags();
                        self.sidebar_cache.tags.tree = tag_tree(tags.iter().cloned());
                        self.sidebar_cache.tags.tags = tags;
                        self.sidebar_cache.tags.key = Some(index_key);
                    }
                }
                SidebarTab::Bookmarks => {}
                SidebarTab::Calendar => {
                    let year = self.calendar_month.year();
                    let month = self.calendar_month.month();
                    let options = self
                        .session
                        .vault_settings()
                        .map(crate::backend::VaultSettings::daily_notes)
                        .unwrap_or_default();
                    let key = CalendarCacheKey {
                        index: index_key,
                        year,
                        month,
                        format: options.format().to_owned(),
                        folder: options.folder().to_owned(),
                    };
                    if self.sidebar_cache.calendar.key.as_ref() != Some(&key) {
                        let grid = painit_core::periodic::month_grid(year, month);
                        let mut existing = BTreeSet::new();
                        if let Some(grid) = &grid {
                            let index = self.session.index();
                            for cell in grid.weeks.iter().flatten() {
                                let Ok(path) = self.periodic_note_path(Period::Daily, cell.date)
                                else {
                                    continue;
                                };
                                let note = NoteId::from_path(&path);
                                if index.is_some_and(|index| index.contains(&note)) {
                                    existing.insert((
                                        cell.date.year(),
                                        cell.date.month(),
                                        cell.date.day(),
                                    ));
                                }
                            }
                        }
                        self.sidebar_cache.calendar.grid = grid;
                        self.sidebar_cache.calendar.existing = existing;
                        self.sidebar_cache.calendar.key = Some(key);
                    }
                }
            }
        }

        let active = self.session.active_note().cloned();
        match active.as_ref() {
            Some(note) => {
                self.refresh_active_backlinks(note, index_key, cx.as_deref_mut());
                let vault_epoch = index_key.vault_epoch;
                let revision = self.session.note_revision(note);
                let extra = self.backlink_state.extra_context;
                self.refresh_active_mentions(note, index_key, extra, cx.as_deref_mut());
                // The outline and properties panes are the only readers of the
                // parsed document, so a hidden sidebar does not pay for a full
                // parse on every keystroke.
                let needs_document = self.right_visible
                    && matches!(
                        self.note_pane,
                        NotePane::Outline | NotePane::Properties | NotePane::Plugins
                    );
                let stale_document = needs_document
                    && self.pane_document.as_ref().is_none_or(|cached| {
                        cached.vault_epoch != vault_epoch
                            || cached.note != *note
                            || cached.revision != revision
                    });
                if stale_document {
                    if let Some(content) = self.session.note_content(note) {
                        let title = self
                            .session
                            .note_title(note)
                            .unwrap_or_else(|| note.as_str());
                        let document = painit_core::Document::parse(content, title);
                        let types = self
                            .session
                            .vault_settings()
                            .and_then(|settings| settings.types.as_ref());
                        self.pane_document = Some(PaneDocument {
                            vault_epoch,
                            note: note.clone(),
                            revision,
                            rows: property_rows_with_types(&document.frontmatter, types),
                            outline: outline(&document),
                        });
                    } else {
                        // A graph or canvas tab is active without note content.
                        self.pane_document = None;
                    }
                }
                if self.right_visible && self.note_pane == NotePane::Footnotes {
                    let footnote_key = FootnoteCacheKey {
                        vault_epoch,
                        note: note.clone(),
                        revision,
                    };
                    if self.sidebar_cache.footnotes.key.as_ref() != Some(&footnote_key) {
                        let entries = self
                            .session
                            .note_content(note)
                            .map(|content| parse_markdown(content).footnote_summaries())
                            .unwrap_or_default();
                        self.sidebar_cache.footnotes.entries = entries;
                        self.sidebar_cache.footnotes.key = Some(footnote_key);
                    }
                }
            }
            None => {
                self.sidebar_cache.backlinks.key = None;
                self.sidebar_cache.backlinks.pending = None;
                self.sidebar_cache.backlinks.backlinks.clear();
                self.sidebar_cache.backlinks.canvas_backlinks.clear();
                self.sidebar_cache.mentions.incoming_key = None;
                self.sidebar_cache.mentions.outgoing_key = None;
                self.sidebar_cache.mentions.incoming_pending = None;
                self.sidebar_cache.mentions.outgoing_pending = None;
                self.sidebar_cache.mentions.incoming = MentionSection::default();
                self.sidebar_cache.mentions.outgoing.clear();
                self.sidebar_cache.footnotes.key = None;
                self.sidebar_cache.footnotes.entries.clear();
                self.pane_document = None;
                self.sidebar_cache.doc_backlinks.clear();
                self.sidebar_cache.doc_backlinks_pending.clear();
            }
        }
        if self.right_visible && self.note_pane == NotePane::AllProperties {
            self.refresh_all_properties(cx.as_deref_mut());
        }
        self.refresh_doc_backlinks(active.as_ref(), index_key, cx);
    }

    /// Returns the owned index snapshot background jobs read, cloning the
    /// index once per generation and reusing it for every pane.
    pub(super) fn sidebar_job_snapshot(
        &mut self,
        key: IndexCacheKey,
    ) -> Option<Arc<SidebarJobSnapshot>> {
        if let Some((cached, snapshot)) = self.sidebar_cache.index_snapshot.as_ref()
            && *cached == key
        {
            return Some(Arc::clone(snapshot));
        }
        let index = self.session.index()?.clone();
        let excluded = index
            .notes()
            .filter(|note| self.session.is_excluded(note.path().as_str()))
            .map(|note| note.id().clone())
            .collect();
        let snapshot = Arc::new(SidebarJobSnapshot {
            index,
            excluded,
            backend: Arc::clone(self.session.backend()),
            root: self.session.vault_root().map(std::path::Path::to_path_buf),
        });
        self.sidebar_cache.index_snapshot = Some((key, Arc::clone(&snapshot)));
        Some(snapshot)
    }

    /// Refreshes the active note's linked backlinks and canvas backlinks.
    fn refresh_active_backlinks(
        &mut self,
        note: &NoteId,
        index_key: IndexCacheKey,
        cx: Option<&mut Context<Self>>,
    ) {
        let key = BacklinkCacheKey {
            index: index_key,
            note: note.clone(),
        };
        let done = self.sidebar_cache.backlinks.key.as_ref() == Some(&key);
        let pending = self.sidebar_cache.backlinks.pending.as_ref() == Some(&key);
        if done || pending {
            return;
        }
        if self
            .sidebar_cache
            .backlinks
            .key
            .as_ref()
            .map(|cached| &cached.note)
            != Some(note)
        {
            // A different note lists different rows.
            self.backlink_selection = None;
            let cache = &mut self.sidebar_cache.backlinks;
            cache.key = None;
            cache.backlinks.clear();
            cache.canvas_backlinks.clear();
        }
        if let Some(cx) = cx {
            let Some(snapshot) = self.sidebar_job_snapshot(index_key) else {
                return;
            };
            let Some(root) = snapshot.root.clone() else {
                return;
            };
            self.sidebar_cache.backlinks.pending = Some(key.clone());
            let target = note.clone();
            let task = cx.background_spawn(async move {
                let backlinks = crate::session::backlinks_in(
                    &snapshot.index,
                    snapshot.backend.as_ref(),
                    &root,
                    &target,
                );
                let canvas_backlinks = crate::session::canvas_backlinks_for(
                    &snapshot.index,
                    snapshot.backend.as_ref(),
                    &root,
                    &target,
                );
                (key, backlinks, canvas_backlinks)
            });
            cx.spawn(async move |this, cx| {
                let (key, backlinks, canvas_backlinks) = task.await;
                let _ = this.update(cx, |this, cx| {
                    let cache = &mut this.sidebar_cache.backlinks;
                    if cache.pending.as_ref() != Some(&key) {
                        return;
                    }
                    cache.pending = None;
                    cache.key = Some(key);
                    cache.backlinks = backlinks;
                    cache.canvas_backlinks = canvas_backlinks;
                    cx.notify();
                });
            })
            .detach();
        } else {
            let backlinks = self.session.backlinks(note);
            let canvas_backlinks = self.session.canvas_backlinks(note);
            let cache = &mut self.sidebar_cache.backlinks;
            cache.backlinks = backlinks;
            cache.canvas_backlinks = canvas_backlinks;
            cache.key = Some(key);
        }
    }

    /// Refreshes the active Note pane's unlinked mention direction.
    fn refresh_active_mentions(
        &mut self,
        note: &NoteId,
        index_key: IndexCacheKey,
        extra: bool,
        cx: Option<&mut Context<Self>>,
    ) {
        if !self.right_visible {
            return;
        }
        let key = MentionCacheKey {
            index: index_key,
            note: note.clone(),
            extra_context: extra,
        };
        match self.note_pane {
            NotePane::Backlinks => {
                let done = self.sidebar_cache.mentions.incoming_key.as_ref() == Some(&key);
                let pending = self.sidebar_cache.mentions.incoming_pending.as_ref() == Some(&key);
                if done || pending {
                    return;
                }
                let different = self
                    .sidebar_cache
                    .mentions
                    .incoming_key
                    .as_ref()
                    .is_some_and(|cached| cached.note != *note || cached.extra_context != extra);
                if different {
                    self.sidebar_cache.mentions.incoming_key = None;
                    self.sidebar_cache.mentions.incoming = MentionSection::default();
                }
                if let Some(cx) = cx {
                    let Some(snapshot) = self.sidebar_job_snapshot(index_key) else {
                        return;
                    };
                    self.sidebar_cache.mentions.incoming_pending = Some(key.clone());
                    let target = note.clone();
                    let task = cx.background_spawn(async move {
                        let index = hydrated_snapshot_index(&snapshot);
                        let incoming =
                            unlinked_incoming_with_context(index.as_ref(), &target, extra)
                                .without(|candidate| snapshot.excluded.contains(candidate));
                        (key, incoming)
                    });
                    cx.spawn(async move |this, cx| {
                        let (key, incoming) = task.await;
                        let _ = this.update(cx, |this, cx| {
                            let cache = &mut this.sidebar_cache.mentions;
                            if cache.incoming_pending.as_ref() != Some(&key) {
                                return;
                            }
                            cache.incoming_pending = None;
                            cache.incoming_key = Some(key);
                            cache.incoming = incoming;
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    if let Some(index) = self.session.index() {
                        let excluded = |note: &NoteId| self.session.is_excluded(note.as_str());
                        self.sidebar_cache.mentions.incoming =
                            unlinked_incoming_with_context(index, note, extra).without(excluded);
                    }
                    self.sidebar_cache.mentions.incoming_key = Some(key);
                }
            }
            NotePane::Outgoing => {
                let done = self.sidebar_cache.mentions.outgoing_key.as_ref() == Some(&key);
                let pending = self.sidebar_cache.mentions.outgoing_pending.as_ref() == Some(&key);
                if done || pending {
                    return;
                }
                let different = self
                    .sidebar_cache
                    .mentions
                    .outgoing_key
                    .as_ref()
                    .is_some_and(|cached| cached.note != *note || cached.extra_context != extra);
                if different {
                    self.sidebar_cache.mentions.outgoing_key = None;
                    self.sidebar_cache.mentions.outgoing.clear();
                }
                if let Some(cx) = cx {
                    let Some(snapshot) = self.sidebar_job_snapshot(index_key) else {
                        return;
                    };
                    self.sidebar_cache.mentions.outgoing_pending = Some(key.clone());
                    let target = note.clone();
                    let task = cx.background_spawn(async move {
                        let index = hydrated_snapshot_index(&snapshot);
                        let finder = crate::panes::MentionFinder::for_all(index.as_ref());
                        let mut outgoing = crate::panes::unlinked_outgoing_with_finder(
                            index.as_ref(),
                            &target,
                            extra,
                            &finder,
                        );
                        outgoing.retain(|mention| {
                            !mention
                                .target
                                .as_ref()
                                .is_some_and(|target| snapshot.excluded.contains(target))
                        });
                        (key, outgoing)
                    });
                    cx.spawn(async move |this, cx| {
                        let (key, outgoing) = task.await;
                        let _ = this.update(cx, |this, cx| {
                            let cache = &mut this.sidebar_cache.mentions;
                            if cache.outgoing_pending.as_ref() != Some(&key) {
                                return;
                            }
                            cache.outgoing_pending = None;
                            cache.outgoing_key = Some(key);
                            cache.outgoing = outgoing;
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    if let Some(index) = self.session.index() {
                        let finder = crate::panes::MentionFinder::for_all(index);
                        let mut outgoing = crate::panes::unlinked_outgoing_with_finder(
                            index, note, extra, &finder,
                        );
                        outgoing.retain(|mention| {
                            !mention
                                .target
                                .as_ref()
                                .is_some_and(|target| self.session.is_excluded(target.as_str()))
                        });
                        self.sidebar_cache.mentions.outgoing = outgoing;
                    }
                    self.sidebar_cache.mentions.outgoing_key = Some(key);
                }
            }
            _ => {}
        }
    }

    /// Refreshes the cached backlinks sections for every note whose
    /// in-document block may be drawn this frame.
    fn refresh_doc_backlinks(
        &mut self,
        active: Option<&NoteId>,
        index_key: IndexCacheKey,
        mut cx: Option<&mut Context<Self>>,
    ) {
        let mut notes = Vec::new();
        if let Some(active) = active {
            notes.push(active.clone());
        }
        collect_preview_notes_for(self.session.workspace(), self.stacked_tabs, &mut notes);
        notes.sort();
        notes.dedup();
        for note in &notes {
            if self.session.note_revision(note) == 0 || !self.doc_backlinks_shown(note) {
                continue;
            }
            let extra = self
                .doc_backlink_states
                .get(note)
                .is_some_and(|state| state.extra_context);
            let key = DocBacklinkCacheKey {
                index: index_key,
                note: note.clone(),
                extra_context: extra,
            };
            let stale = self
                .sidebar_cache
                .doc_backlinks
                .get(note)
                .is_none_or(|cached| cached.key.as_ref() != Some(&key));
            if !stale {
                continue;
            }
            if self.sidebar_cache.doc_backlinks_pending.get(note) == Some(&key) {
                continue;
            }
            // Share the pane's result for the same note, direction, and index.
            let links_key = BacklinkCacheKey {
                index: index_key,
                note: note.clone(),
            };
            let mention_key = MentionCacheKey {
                index: index_key,
                note: note.clone(),
                extra_context: extra,
            };
            let cached_backlinks = (self.sidebar_cache.backlinks.key.as_ref() == Some(&links_key))
                .then(|| self.sidebar_cache.backlinks.backlinks.clone());
            let cached_mentions = (self.sidebar_cache.mentions.incoming_key.as_ref()
                == Some(&mention_key))
            .then(|| self.sidebar_cache.mentions.incoming.clone());
            // The Backlinks pane is already computing the same mentions; its
            // result fills this block on the next refresh.
            if cached_mentions.is_none()
                && active.is_some_and(|active| active == note)
                && self.right_visible
                && self.note_pane == NotePane::Backlinks
                && self.sidebar_cache.mentions.incoming_pending.as_ref() == Some(&mention_key)
            {
                continue;
            }
            if let (Some(backlinks), Some(mentions)) = (&cached_backlinks, &cached_mentions) {
                self.sidebar_cache.doc_backlinks.insert(
                    note.clone(),
                    DocBacklinkCache {
                        key: Some(key),
                        backlinks: backlinks.clone(),
                        mentions: mentions.clone(),
                    },
                );
                continue;
            }
            if let Some(cx) = cx.as_deref_mut() {
                let Some(snapshot) = self.sidebar_job_snapshot(index_key) else {
                    continue;
                };
                let Some(root) = snapshot.root.clone() else {
                    continue;
                };
                self.sidebar_cache
                    .doc_backlinks_pending
                    .insert(note.clone(), key.clone());
                let target = note.clone();
                let task = cx.background_spawn(async move {
                    let backlinks = cached_backlinks.unwrap_or_else(|| {
                        crate::session::backlinks_in(
                            &snapshot.index,
                            snapshot.backend.as_ref(),
                            &root,
                            &target,
                        )
                    });
                    let mentions = cached_mentions.unwrap_or_else(|| {
                        let index = hydrated_snapshot_index(&snapshot);
                        unlinked_incoming_with_context(index.as_ref(), &target, extra)
                            .without(|candidate| snapshot.excluded.contains(candidate))
                    });
                    (key, backlinks, mentions)
                });
                cx.spawn(async move |this, cx| {
                    let (key, backlinks, mentions) = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.sidebar_cache.doc_backlinks_pending.get(&key.note) != Some(&key) {
                            return;
                        }
                        this.sidebar_cache.doc_backlinks_pending.remove(&key.note);
                        this.sidebar_cache.doc_backlinks.insert(
                            key.note.clone(),
                            DocBacklinkCache {
                                key: Some(key),
                                backlinks,
                                mentions,
                            },
                        );
                        cx.notify();
                    });
                })
                .detach();
            } else {
                let backlinks = cached_backlinks.unwrap_or_else(|| self.session.backlinks(note));
                let mentions = cached_mentions.unwrap_or_else(|| {
                    self.session
                        .index()
                        .map_or_else(MentionSection::default, |index| {
                            unlinked_incoming_with_context(index, note, extra)
                                .without(|candidate| self.session.is_excluded(candidate.as_str()))
                        })
                });
                self.sidebar_cache.doc_backlinks.insert(
                    note.clone(),
                    DocBacklinkCache {
                        key: Some(key),
                        backlinks,
                        mentions,
                    },
                );
            }
        }
        self.sidebar_cache
            .doc_backlinks
            .retain(|note, _| self.session.note_revision(note) != 0);
        self.sidebar_cache
            .doc_backlinks_pending
            .retain(|note, _| self.session.note_revision(note) != 0);
        self.doc_backlink_groups_cache
            .borrow_mut()
            .retain(|note, _| self.session.note_revision(note) != 0);
    }

    /// Rebuilds the file-tree rows for the current index, expansion state, and
    /// sort order, scrolling a pending reveal into view.
    fn refresh_file_tree_cache(&mut self, index_key: IndexCacheKey) {
        self.auto_reveal_active_file_in_tree();
        let tree_key = FileTreeCacheKey {
            index: index_key,
            collapsed_version: self.folder_state_version,
            sort: self.file_sort,
            unsupported: OnOff::from(self.app_setting(AppToggle::ShowUnsupportedFiles)),
        };
        if self.sidebar_cache.file_tree.key != Some(tree_key) {
            let notes = self
                .session
                .note_paths()
                .into_iter()
                .map(|path| {
                    let note = NoteId::from_path(&path);
                    let title = self
                        .session
                        .index()
                        .and_then(|index| index.note(&note))
                        .map_or_else(
                            || path.file_stem().to_owned(),
                            |indexed| indexed.title().to_owned(),
                        );
                    (path, note, title)
                })
                .collect::<Vec<_>>();
            let mut externals = Vec::new();
            if let Some(index) = self.session.index() {
                for attachment in index.attachments() {
                    let path = std::path::Path::new(attachment);
                    let kind = match external_kind(path) {
                        Some(kind) => kind,
                        None if tree_key.unsupported.is_on() => ExternalKind::Unsupported,
                        None => continue,
                    };
                    let Ok(note) = NoteId::new(attachment.to_owned()) else {
                        continue;
                    };
                    let name = match kind {
                        ExternalKind::Unsupported => path.file_name(),
                        _ => path.file_stem(),
                    };
                    let title = name.map_or_else(
                        || attachment.to_owned(),
                        |stem| stem.to_string_lossy().into_owned(),
                    );
                    externals.push((attachment.to_owned(), note, title, kind));
                }
            }
            let mut times = HashMap::new();
            if self.file_sort.uses_times()
                && let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf)
            {
                for (path, _, _) in &notes {
                    if let Some(stamp) = self.backend.file_times(&root, path.as_str()) {
                        times.insert(path.as_str().to_owned(), stamp);
                    }
                }
                for (path, _, _, _) in &externals {
                    if let Some(stamp) = self.backend.file_times(&root, path) {
                        times.insert(path.clone(), stamp);
                    }
                }
            }
            self.sidebar_cache.file_tree.rows = build_file_tree_rows_sorted(
                notes,
                externals,
                &self.created_folders,
                &self.expanded_folders,
                self.file_sort,
                &times,
            );
            self.sidebar_cache.file_tree.key = Some(tree_key);
        }
        if let Some(note) = self.pending_file_tree_scroll.take()
            && let Some(index) = self.sidebar_cache.file_tree.rows.iter().position(|row| {
                matches!(
                    row,
                    FileTreeRow::Note { note: candidate, .. }
                        | FileTreeRow::External { note: candidate, .. }
                        if candidate == &note
                )
            })
        {
            self.file_tree_scroll
                .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
        }
    }

    /// Expands the active file's folder and queues a scroll when auto-reveal is on.
    fn auto_reveal_active_file_in_tree(&mut self) {
        let active = self.session.active_note().cloned();
        let Some(note) = active else {
            self.revealed_active_note = None;
            return;
        };
        if !self.auto_reveal_active_file || self.revealed_active_note.as_ref() == Some(&note) {
            return;
        }
        if let Some(path) = self.tree_path_for_note(&note) {
            if let Some(parent) = std::path::Path::new(&path).parent() {
                let parent = parent.to_string_lossy().replace('\\', "/");
                if !parent.is_empty() {
                    self.expand_folder_and_ancestors(&parent);
                }
            }
            self.file_selection = Some(note.clone());
            self.pending_file_tree_scroll = Some(note.clone());
        }
        self.revealed_active_note = Some(note);
    }

    /// Recomputes sorted Search hits and any query error for `key`.
    fn refresh_search_cache(&mut self, key: &SearchCacheKey) {
        let error = painit_core::search_query_error(&key.query);
        if error.is_some() {
            self.sidebar_cache.search.hits.clear();
            self.sidebar_cache.search.error = error;
            return;
        }
        let mut query = FullTextQuery::new(key.query.clone()).with_limit(0);
        if let Some(tag) = &key.tag_filter {
            query = query.with_tag(tag);
        }
        if let Some(folder) = &key.folder_filter {
            query = query.with_folder(folder.clone());
        }
        let mut hits = self.session.search_full_text(&query);
        let mut times = HashMap::new();
        if key.sort.uses_times()
            && let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf)
        {
            for hit in &hits {
                if let Some(stamp) = self.backend.file_times(&root, &hit.path) {
                    times.insert(hit.path.clone(), stamp);
                }
            }
        }
        sort_search_results(&mut hits, key.sort, &times);
        hits.truncate(MAX_SEARCH_ROWS);
        self.sidebar_cache.search.hits = hits;
        self.sidebar_cache.search.error = None;
    }

    /// Recomputes the word count, character count, and reading time for the
    /// active note when its draft revision changed.
    pub(super) fn refresh_status_statistics(&mut self) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status_stats = None;
            return;
        };
        let vault_epoch = self.session.cache_key().vault_epoch;
        let revision = self.session.note_revision(&note);
        let stale = self.status_stats.as_ref().is_none_or(|cached| {
            cached.vault_epoch != vault_epoch || cached.note != note || cached.revision != revision
        });
        if stale {
            let stats = self.session.note_content(&note).map_or_else(
                painit_core::text::TextStatistics::default,
                painit_core::text::statistics,
            );
            self.status_stats = Some(StatusStatistics {
                vault_epoch,
                note,
                revision,
                stats,
            });
        }
    }

    pub(super) fn refresh_preview_cache(&mut self, cx: &mut Context<Self>) {
        self.preview_cache
            .retain(|note, _| self.session.note_revision(note) != 0);
        self.markdown_transforms.entries.retain(|note, _| {
            self.session.note_revision(note) != 0
                || self
                    .session
                    .index()
                    .is_some_and(|index| index.contains(note))
        });
        self.markdown_transforms.pending.retain(|note, _| {
            self.session.note_revision(note) != 0
                || self
                    .session
                    .index()
                    .is_some_and(|index| index.contains(note))
        });
        let mut visible_notes = Vec::new();
        collect_preview_notes_for(
            self.session.workspace(),
            self.stacked_tabs,
            &mut visible_notes,
        );
        let options = self.reading_options();
        let cache_key = self.session.cache_key();
        let plugins = cache_key.plugin_generation;
        let vault_epoch = cache_key.vault_epoch;
        let callouts = self.session.callout_registry();
        for note in visible_notes {
            let revision = self.session.note_revision(&note);
            if revision == 0 {
                continue;
            }
            let source_path = self
                .session
                .note_path(&note)
                .map(|path| path.as_str().to_owned());
            let Some(transform_key) = self.markdown_transform_key(&note, None) else {
                continue;
            };
            let transformed = self
                .markdown_transforms
                .entries
                .get(&note)
                .filter(|cached| cached.key == transform_key)
                .map(|cached| Arc::clone(&cached.transformed));
            if transformed.is_none()
                && self.markdown_transforms.pending.get(&note) != Some(&transform_key)
                && let Some(content) = self.session.note_content(&note)
            {
                self.spawn_markdown_transform(
                    transform_key.clone(),
                    content.to_owned(),
                    source_path.clone(),
                    cx,
                );
            }
            let has_transform = transformed.is_some();
            let needs_parse = self.preview_cache.get(&note).is_none_or(|cached| {
                cached.vault_epoch != vault_epoch
                    || cached.revision != revision
                    || cached.plugins != plugins
                    || cached.options != options
                    || cached.parsed.callouts() != callouts.as_ref()
                    || cached.source_path != source_path
                    || (!cached.transformed && has_transform)
            });
            if !needs_parse {
                continue;
            }
            let source = if has_transform {
                transformed
            } else {
                self.session
                    .note_content(&note)
                    .map(|content| Arc::new(content.to_owned()))
            };
            let Some(source) = source else {
                continue;
            };
            let parsed = parse_note_with_callouts(source.as_str(), options, Arc::clone(&callouts));
            self.preview_cache.insert(
                note,
                CachedPreview {
                    vault_epoch,
                    revision,
                    plugins,
                    source_path,
                    options,
                    transformed: has_transform,
                    parsed,
                },
            );
        }
    }

    /// Computes a note's plugin-transformed Markdown off the UI thread and
    /// reparses visible previews once the result arrives.
    fn spawn_markdown_transform(
        &mut self,
        key: MarkdownTransformKey,
        source: String,
        source_path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let backend = Arc::clone(&self.backend);
        self.markdown_transforms
            .pending
            .insert(key.note.clone(), key.clone());
        let task = cx.background_spawn(async move {
            let transformed =
                transform_markdown_with(backend.as_ref(), &source, source_path.as_deref());
            (key, transformed)
        });
        cx.spawn(async move |this, cx| {
            let (key, transformed) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.markdown_transforms.pending.get(&key.note) != Some(&key) {
                    return;
                }
                this.markdown_transforms.pending.remove(&key.note);
                this.markdown_transforms.entries.insert(
                    key.note.clone(),
                    CachedMarkdownTransform {
                        key: key.clone(),
                        transformed: Arc::new(transformed),
                    },
                );
                this.refresh_preview_cache(cx);
                this.refresh_page_preview(cx);
                this.invalidate_workspace_window_previews(&key.note, cx);
                this.apply_pending_task_toggle(&key, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Identifies the transform for `note` at its current content and plugin
    /// catalog state. Notes without a draft are identified by content digest.
    pub(super) fn markdown_transform_key(
        &self,
        note: &NoteId,
        source: Option<&str>,
    ) -> Option<MarkdownTransformKey> {
        let cache_key = self.session.cache_key();
        let revision = self.session.note_revision(note);
        let content_digest = if revision == 0 {
            let source = source?;
            Some(*painit_core::ContentDigest::of(source.as_bytes()).as_bytes())
        } else {
            None
        };
        Some(MarkdownTransformKey {
            vault_epoch: cache_key.vault_epoch,
            plugin_generation: cache_key.plugin_generation,
            note: note.clone(),
            revision,
            content_digest,
            source_path: self
                .session
                .note_path(note)
                .map(|path| path.as_str().to_owned()),
        })
    }

    /// Returns the cached transform for `note` when it matches its current
    /// content and plugin catalog, and otherwise starts a background job.
    pub(crate) fn cached_or_request_markdown_transform(
        &mut self,
        note: &NoteId,
        source: &str,
        cx: &mut Context<Self>,
    ) -> Option<MarkdownTransformLookup> {
        let key = self.markdown_transform_key(note, Some(source))?;
        if let Some(cached) = self
            .markdown_transforms
            .entries
            .get(note)
            .filter(|cached| cached.key == key)
        {
            return Some(MarkdownTransformLookup {
                key,
                transformed: Some(Arc::clone(&cached.transformed)),
            });
        }
        if self.markdown_transforms.pending.get(note) != Some(&key) {
            let source_path = key.source_path.clone();
            self.spawn_markdown_transform(key.clone(), source.to_owned(), source_path, cx);
        }
        Some(MarkdownTransformLookup {
            key,
            transformed: None,
        })
    }

    /// Clears secondary-window preview parses that used a replaced transform.
    fn invalidate_workspace_window_previews(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        let handles: Vec<_> = self
            .workspace_windows
            .iter()
            .filter_map(|window| window.handle)
            .collect();
        for handle in handles {
            let _ = handle.update(cx, |view, _window, cx| {
                view.forget_preview_note(note, cx);
            });
        }
    }

    /// The value of a switch in Settings.
    pub(super) fn app_setting(&self, toggle: AppToggle) -> bool {
        toggle.value(
            &self
                .session
                .vault_settings()
                .map(|settings| settings.app.clone())
                .unwrap_or_default(),
        )
    }

    pub(super) fn reading_options(&self) -> ReadingOptions {
        self.session
            .vault_settings()
            .map(|settings| ReadingOptions::from_app(&settings.app))
            .unwrap_or_default()
    }
}

/// Applies enabled Wasm Markdown transforms and code block renderers to
/// `source`, falling back to the previous text when a plugin fails. Runs in
/// background tasks, never on the UI thread.
fn transform_markdown_with(
    backend: &dyn UiBackend,
    source: &str,
    source_path: Option<&str>,
) -> String {
    let transformed = backend
        .transform_markdown(source)
        .unwrap_or_else(|_| source.to_owned());
    backend
        .render_code_blocks(&transformed, source_path)
        .unwrap_or(transformed)
}
