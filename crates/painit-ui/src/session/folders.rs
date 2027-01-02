use super::{
    BTreeSet, BackendError, ConflictError, Document, Draft, DraftRetention, Note, NoteContent,
    NoteId, NotePath, NoteUpdate, Path, RenamePlan, Session, SessionError, Tab, TabId,
    notes_linking_into, notes_linking_to, plan_folder_move, plan_rename,
};
use painit_core::{canvas_update_for_folder_move, canvas_update_for_rename};

impl Session {
    /// Creates a new note, populates it with a heading, and opens it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteExists`] when the path is already indexed and
    /// [`SessionError::Backend`] when the write fails.
    pub fn create_note(&mut self, path: NotePath) -> Result<NoteId, SessionError> {
        let source = format!("# {}\n", path.title());
        self.create_note_with_content(path, source)
    }

    /// Creates a new note with exactly `source` and opens it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteExists`] when a note or an unindexed file is
    /// already there and [`SessionError::Backend`] when the write fails.
    pub fn create_note_with_content(
        &mut self,
        path: NotePath,
        source: String,
    ) -> Result<NoteId, SessionError> {
        painit_core::validate_visible_note_path(&path)?;
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        if self
            .vault
            .as_ref()
            .is_some_and(|context| context.index.contains_path(&path))
        {
            return Err(SessionError::NoteExists(path.as_str().to_owned()));
        }
        self.refuse_existing_file(&root, &path)?;
        let content = NoteContent::new(source);
        self.backend
            .write_note(&root, &path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note = Note::new(path.clone(), content);
        let note_id = note.id().clone();
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note, &document)?;
            context.cache_meta.remove(&note_id);
            context
                .drafts
                .insert(note_id.clone(), Draft::new(note.content().clone()));
            context.conflicts.record_loaded(&note_id, note.digest());
        }
        self.workspace
            .open_note(note_id.clone(), document.title.clone())?;
        self.status = format!("Created {}", path.as_str());
        Ok(note_id)
    }

    /// Fails when a file is at `path`. The index can lag the disk, so a path it
    /// does not know may still be taken.
    pub(super) fn refuse_existing_file(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<(), SessionError> {
        let on_disk = self
            .backend
            .note_metadata(root, path)
            .map_err(SessionError::Backend)?;
        if on_disk.is_some() {
            return Err(SessionError::NoteExists(path.as_str().to_owned()));
        }
        Ok(())
    }

    /// Creates a folder inside the open vault.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without a vault and
    /// [`SessionError::Backend`] when the directory cannot be created.
    pub fn create_folder(&mut self, path: &str) -> Result<(), SessionError> {
        painit_core::validate_folder_path(path)?;
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        self.backend
            .create_folder(context.vault.root(), path)
            .map_err(SessionError::Backend)?;
        self.status = format!("Created folder {path}");
        Ok(())
    }

    /// Deletes a folder and all notes and attachments inside it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault,
    /// [`SessionError::DirtyDelete`] when any note inside the folder has
    /// unsaved edits, [`SessionError::Backend`] when `path` is empty or the
    /// directory cannot be removed, and [`SessionError::Index`] when the index
    /// update fails.
    pub fn delete_folder(&mut self, path: &str) -> Result<usize, SessionError> {
        let normalized = path.trim_matches('/');
        if normalized.is_empty() {
            return Err(SessionError::Backend(BackendError::InvalidPath {
                message: "folder path cannot be empty".to_owned(),
            }));
        }
        let prefix = format!("{normalized}/");
        let (root, affected_notes) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let root = context.vault.root().to_path_buf();
            let notes: Vec<NoteId> = context
                .index
                .notes()
                .filter(|indexed| indexed.path().as_str().starts_with(&prefix))
                .map(|indexed| indexed.id().clone())
                .collect();
            (root, notes)
        };
        for note_id in &affected_notes {
            if self.is_dirty(note_id) {
                return Err(SessionError::DirtyDelete(note_id.clone()));
            }
        }
        self.backend
            .delete_folder(&root, normalized)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.index.remove_notes(&affected_notes)?;
            for note_id in &affected_notes {
                let _cache = context.cache_meta.remove(note_id);
                let _draft = context.drafts.remove(note_id);
                let _forgotten = context.conflicts.forget(note_id);
            }
            let affected_attachments: Vec<String> = context
                .index
                .attachments()
                .filter(|attachment| attachment.starts_with(&prefix))
                .map(ToOwned::to_owned)
                .collect();
            for attachment in affected_attachments {
                let _removed = context.index.remove_attachment(&attachment);
            }
        }
        for note_id in &affected_notes {
            let tabs = self.workspace.find_tabs_by_note(note_id);
            for tab in tabs {
                let _closed = self.workspace.close_tab(tab);
            }
        }
        let tabs: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note().as_str().starts_with(&prefix))
            .map(Tab::id)
            .collect();
        for tab in tabs {
            let _closed = self.workspace.close_tab(tab);
        }
        let removed_count = affected_notes.len();
        self.status = format!("Deleted folder {normalized}");
        Ok(removed_count)
    }

    /// Renames a folder, rewrites the links that name it, and remaps all indexed
    /// notes, drafts, conflict states, attachments, and open workspace tabs
    /// under it. A failed link write moves everything back.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault,
    /// [`SessionError::DirtyRename`] when a note inside the folder or one that
    /// links into it has unsaved edits, [`SessionError::Conflict`] when such a
    /// note changed on disk, [`SessionError::Backend`] when `from` or `to` is invalid
    /// or the directory cannot be renamed, [`SessionError::Vault`] when a
    /// remapped note path is invalid, and [`SessionError::Index`] when the
    /// index update fails.
    pub fn rename_folder(&mut self, from: &str, to: &str) -> Result<usize, SessionError> {
        let from_norm = from.trim_matches('/');
        let to_norm = to.trim_matches('/');
        if from_norm.is_empty() || to_norm.is_empty() {
            return Err(SessionError::Backend(BackendError::InvalidPath {
                message: "folder path cannot be empty".to_owned(),
            }));
        }
        if to_norm == from_norm {
            return Err(SessionError::Backend(BackendError::InvalidPath {
                message: "new folder path must differ from the current path".to_owned(),
            }));
        }
        painit_core::validate_folder_path(to_norm)?;
        let from_prefix = format!("{from_norm}/");
        if to_norm.starts_with(&from_prefix) {
            return Err(SessionError::Backend(BackendError::InvalidPath {
                message: "cannot move a folder inside itself".to_owned(),
            }));
        }
        let to_prefix = format!("{to_norm}/");

        let (root, targets) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let root = context.vault.root().to_path_buf();
            let mut targets = Vec::new();
            for indexed in context.index.notes() {
                if let Some(rest) = indexed.path().as_str().strip_prefix(&from_prefix) {
                    let next_path = NotePath::parse(&format!("{to_prefix}{rest}"))?;
                    targets.push((indexed.id().clone(), next_path));
                }
            }
            (root, targets)
        };

        for (note_id, _) in &targets {
            if self.is_dirty(note_id) {
                return Err(SessionError::DirtyRename(note_id.clone()));
            }
        }

        let mut affected_notes = Vec::with_capacity(targets.len());
        for (note_id, next_path) in targets {
            let content = self.ensure_note_loaded_with_error(&note_id)?;
            affected_notes.push((note_id, next_path, content));
        }

        let updates_links = self.updates_links();
        let linking = self
            .vault
            .as_ref()
            .filter(|_| updates_links)
            .map(|context| notes_linking_into(&context.index, &from_prefix, &to_prefix))
            .unwrap_or_default();
        for note in &linking {
            let _content = self.ensure_note_loaded_with_error(note)?;
        }
        let updates = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            if updates_links {
                plan_folder_move(&context.index, &from_prefix, &to_prefix)
            } else {
                Vec::new()
            }
        };
        self.check_updates_apply(&root, &updates)?;
        let canvas_updates = if updates_links {
            self.plan_canvas_folder_move(&root, &from_prefix, &to_prefix)?
        } else {
            Vec::new()
        };
        self.apply_canvas_updates(&root, &canvas_updates)?;

        if let Err(error) = self.backend.rename_folder(&root, from_norm, to_norm) {
            self.restore_canvas_updates(&root, &canvas_updates);
            return Err(SessionError::Backend(error));
        }
        let moved_path = |note: &NoteId| {
            note.as_str().strip_prefix(&from_prefix).map_or_else(
                || NotePath::parse(note.as_str()),
                |rest| NotePath::parse(&format!("{to_prefix}{rest}")),
            )
        };
        for (done, update) in updates.iter().enumerate() {
            let path = moved_path(&update.note)?;
            if let Err(error) = self.backend.write_note(&root, &path, &update.rewritten) {
                for written in updates.iter().take(done) {
                    if let Ok(path) = moved_path(&written.note) {
                        let _ = self.backend.write_note(&root, &path, &written.original);
                    }
                }
                let _ = self.backend.rename_folder(&root, to_norm, from_norm);
                self.restore_canvas_updates(&root, &canvas_updates);
                return Err(SessionError::Backend(error));
            }
        }
        let (inside, outside): (Vec<_>, Vec<_>) = updates
            .into_iter()
            .partition(|update| update.note.as_str().starts_with(&from_prefix));
        for update in inside {
            if let Some((_, _, content)) = affected_notes
                .iter_mut()
                .find(|(note, _, _)| *note == update.note)
            {
                *content = update.rewritten;
            }
        }

        let moved_count = affected_notes.len();
        let remapped_tabs =
            self.apply_folder_rename_updates(affected_notes, &from_prefix, &to_prefix)?;
        self.commit_note_updates(outside.iter())?;
        for (old_id, new_id, title) in &remapped_tabs {
            let _retargeted = self.workspace.retarget_tabs(old_id, new_id, title);
        }
        let external_tabs: Vec<(NoteId, NoteId, String)> = self
            .workspace
            .tabs()
            .filter_map(|tab| {
                let rest = tab.note().as_str().strip_prefix(&from_prefix)?;
                let next = NoteId::new(format!("{to_prefix}{rest}")).ok()?;
                Some((tab.note().clone(), next, tab.title().to_owned()))
            })
            .collect();
        for (old_id, new_id, title) in external_tabs {
            let _retargeted = self.workspace.retarget_tabs(&old_id, &new_id, &title);
        }
        self.status = format!("Renamed folder {from_norm} to {to_norm}");
        Ok(moved_count)
    }

    fn apply_folder_rename_updates(
        &mut self,
        affected_notes: Vec<(NoteId, NotePath, NoteContent)>,
        from_prefix: &str,
        to_prefix: &str,
    ) -> Result<Vec<(NoteId, NoteId, String)>, SessionError> {
        let mut remapped_tabs = Vec::with_capacity(affected_notes.len());
        let Some(context) = self.vault.as_mut() else {
            return Ok(remapped_tabs);
        };
        let (old_ids, moved): (Vec<NoteId>, Vec<(Note, Document)>) = affected_notes
            .into_iter()
            .map(|(old_id, new_path, content)| {
                let note = Note::new(new_path.clone(), content);
                let document = Document::parse(note.content().as_str(), new_path.title());
                (old_id, (note, document))
            })
            .unzip();
        context.index.update_batch(&old_ids, &moved)?;
        for old_id in &old_ids {
            let _cache = context.cache_meta.remove(old_id);
        }
        for (old_id, (note, document)) in old_ids.into_iter().zip(moved) {
            let new_id = note.id().clone();
            let title = document.title;
            let _cache = context.cache_meta.remove(&new_id);
            if let Some(mut draft) = context.drafts.remove(&old_id) {
                if draft.saved != *note.content() {
                    draft.reload(note.content().clone());
                }
                context.drafts.insert(new_id.clone(), draft);
            }
            if context.conflicts.forget(&old_id) {
                context.conflicts.record_loaded(&new_id, note.digest());
            }
            remapped_tabs.push((old_id, new_id, title));
        }
        let affected_attachments: Vec<(String, String)> = context
            .index
            .attachments()
            .filter_map(|attachment| {
                attachment
                    .strip_prefix(from_prefix)
                    .map(|rest| (attachment.to_owned(), format!("{to_prefix}{rest}")))
            })
            .collect();
        for (old_attachment, new_attachment) in affected_attachments {
            let _removed = context.index.remove_attachment(&old_attachment);
            let _inserted = context.index.insert_attachment(&new_attachment);
        }
        Ok(remapped_tabs)
    }

    /// Renames a note and rewrites incoming `[[wikilinks]]` atomically.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::DirtyRename`] when an affected note has unsaved
    /// changes, [`SessionError::Conflict`] when the rename cannot be planned, or
    /// [`SessionError::Backend`] when a write or rename fails.
    ///
    /// The file rename happens before link rewrites, and a failed link write
    /// triggers a best-effort rollback. If the backend also fails during that
    /// rollback, the watcher reconciles the remaining disk state on its next
    /// pass.
    pub fn rename_note(
        &mut self,
        from: &NoteId,
        new_path: NotePath,
    ) -> Result<NoteId, SessionError> {
        painit_core::validate_visible_note_path(&new_path)?;
        let (root, from_path, plan) = self.prepare_rename_plan(from, &new_path)?;
        let canvas_updates = if self.updates_links() {
            self.plan_canvas_rename(&root, from_path.as_str(), new_path.as_str())?
        } else {
            Vec::new()
        };

        self.backend
            .rename_note(&root, &from_path, &new_path)
            .map_err(SessionError::Backend)?;

        let mut applied: Vec<&NoteUpdate> = Vec::new();
        for update in &plan.updates {
            let path = if update.note == *from {
                new_path.clone()
            } else {
                let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
                context
                    .index
                    .note(&update.note)
                    .ok_or_else(|| SessionError::NoteNotFound(update.note.clone()))?
                    .path()
                    .clone()
            };
            if let Err(error) = self.backend.write_note(&root, &path, &update.rewritten) {
                self.rollback_rename(&root, from, &from_path, &new_path, &applied);
                return Err(SessionError::Backend(error));
            }
            applied.push(update);
        }
        if let Err(error) = self.apply_canvas_updates(&root, &canvas_updates) {
            self.rollback_rename(&root, from, &from_path, &new_path, &applied);
            return Err(error);
        }

        let (new_id, title) = self.commit_rename_updates(from, &new_path, &plan)?;
        if self.workspace.retarget_tabs(from, &new_id, &title) == 0 {
            self.workspace.open_note(new_id.clone(), title)?;
        }
        self.status = format!("Renamed note to {}", new_path.as_str());
        Ok(new_id)
    }

    /// Whether the vault wants links rewritten when a file gets another path.
    fn updates_links(&self) -> bool {
        self.vault_settings()
            .is_none_or(|settings| settings.app.updates_links())
    }

    fn prepare_rename_plan(
        &mut self,
        from: &NoteId,
        new_path: &NotePath,
    ) -> Result<(std::path::PathBuf, NotePath, RenamePlan), SessionError> {
        let (root, from_path, targets) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let from_entry = context
                .index
                .note(from)
                .ok_or_else(|| ConflictError::NoteNotFound(from.clone()))?;
            let new_id = NoteId::from_path(new_path);
            if new_id != *from && context.index.contains_path(new_path) {
                return Err(ConflictError::TargetExists(new_path.as_str().to_owned()).into());
            }
            let from_path = from_entry.path().clone();
            let sources = if self.updates_links() {
                notes_linking_to(&context.index, from, new_path)
            } else {
                Vec::new()
            };
            let mut seen = BTreeSet::new();
            let mut targets = Vec::with_capacity(sources.len().saturating_add(1));
            seen.insert(from.clone());
            targets.push((from.clone(), from_path.clone(), from_entry.content_digest()));
            for source in sources {
                if seen.insert(source.clone())
                    && let Some(entry) = context.index.note(&source)
                {
                    targets.push((source, entry.path().clone(), entry.content_digest()));
                }
            }
            (context.vault.root().to_path_buf(), from_path, targets)
        };

        for (note_id, _, _) in &targets {
            if self.is_dirty(note_id) {
                return Err(SessionError::DirtyRename(note_id.clone()));
            }
        }

        // Abort before touching the filesystem when any affected note was
        // edited or deleted externally since it was indexed, so a rename can
        // never silently overwrite someone else's work.
        for (note_id, path, expected) in &targets {
            let metadata = self
                .backend
                .note_metadata(&root, path)
                .map_err(SessionError::Backend)?
                .ok_or_else(|| SessionError::NoteNotFound(note_id.clone()))?;
            if metadata.digest != *expected {
                return Err(SessionError::Conflict(
                    ConflictError::ExternalModification {
                        note: note_id.clone(),
                        expected: *expected,
                        observed: metadata.digest,
                    },
                ));
            }
        }

        for (note_id, _, expected) in &targets {
            let loaded = self.ensure_note_loaded_with_error(note_id)?;
            if loaded.digest() != *expected {
                return Err(SessionError::Conflict(
                    ConflictError::ExternalModification {
                        note: note_id.clone(),
                        expected: *expected,
                        observed: loaded.digest(),
                    },
                ));
            }
        }

        let plan = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let mut plan = plan_rename(&context.index, from, new_path)?;
            if !self.updates_links() {
                plan.updates.clear();
            }
            plan
        };
        Ok((root, from_path, plan))
    }

    /// Checks that every note a rename would rewrite is saved and unchanged on
    /// disk, before anything is written.
    fn check_updates_apply(&self, root: &Path, updates: &[NoteUpdate]) -> Result<(), SessionError> {
        for update in updates {
            if self.is_dirty(&update.note) {
                return Err(SessionError::DirtyRename(update.note.clone()));
            }
            let path = self
                .note_path(&update.note)
                .ok_or_else(|| SessionError::NoteNotFound(update.note.clone()))?;
            let metadata = self
                .backend
                .note_metadata(root, path)
                .map_err(SessionError::Backend)?
                .ok_or_else(|| SessionError::NoteNotFound(update.note.clone()))?;
            update.verify_disk_digest(metadata.digest)?;
        }
        Ok(())
    }

    /// Takes link rewrites that are already on disk into the index and drafts.
    fn commit_note_updates<'a>(
        &mut self,
        updates: impl Iterator<Item = &'a NoteUpdate>,
    ) -> Result<(), SessionError> {
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        for update in updates {
            if let Some(indexed) = context.index.note(&update.note) {
                let path = indexed.path().clone();
                let note = Note::new(path, update.rewritten.clone());
                let document = Document::parse(note.content().as_str(), note.title());
                context.index.upsert_note(&note, &document)?;
                let _meta = context.cache_meta.remove(&update.note);
                if let Some(draft) = context.drafts.get_mut(&update.note) {
                    draft.reload(update.rewritten.clone());
                }
                if context.conflicts.is_tracking(&update.note) {
                    context
                        .conflicts
                        .acknowledge_save(&update.note, update.rewritten.digest());
                }
            }
        }
        Ok(())
    }

    fn commit_rename_updates(
        &mut self,
        from: &NoteId,
        new_path: &NotePath,
        plan: &RenamePlan,
    ) -> Result<(NoteId, String), SessionError> {
        let (new_id, title, renamed_note, renamed_document) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let content = plan
                .update_for(from)
                .map(|update| update.rewritten.clone())
                .or_else(|| {
                    context
                        .index
                        .content(from)
                        .map(|source| NoteContent::new(source.to_owned()))
                })
                .ok_or_else(|| SessionError::NoteNotFound(from.clone()))?;
            let note = Note::new(new_path.clone(), content.clone());
            let document = Document::parse(content.as_str(), new_path.title());
            (note.id().clone(), document.title.clone(), note, document)
        };

        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        let _removed = context.index.remove_note(from);
        context
            .index
            .upsert_note(&renamed_note, &renamed_document)?;
        let _old_meta = context.cache_meta.remove(from);
        let _new_meta = context.cache_meta.remove(&new_id);
        self.commit_note_updates(plan.updates.iter().filter(|update| update.note != *from))?;
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        let renamed_content = renamed_note.content().clone();
        if let Some(mut draft) = context.drafts.remove(from) {
            // The rename may have rewritten the note's links to itself.
            draft.reload(renamed_content.clone());
            context.drafts.insert(new_id.clone(), draft);
        } else {
            // Renaming an unopened note opens it, so it needs a draft.
            context
                .drafts
                .insert(new_id.clone(), Draft::new(renamed_content.clone()));
        }
        context.conflicts.forget(from);
        context
            .conflicts
            .record_loaded(&new_id, renamed_note.digest());
        Ok((new_id, title))
    }

    /// Deletes a note and closes every tab that showed it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::DirtyDelete`] when the note has unsaved edits,
    /// [`SessionError::NoteNotFound`] for an unindexed note, and
    /// [`SessionError::Backend`] when the file cannot be removed.
    pub fn delete_note(&mut self, note: &NoteId) -> Result<NotePath, SessionError> {
        let path = self
            .note_path(note)
            .cloned()
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        if self.is_dirty(note) {
            return Err(SessionError::DirtyDelete(note.clone()));
        }
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.backend
            .remove_note(&root, &path)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.index.remove_note(note)?;
            let _meta = context.cache_meta.remove(note);
            let _draft = context.drafts.remove(note);
            let _forgotten = context.conflicts.forget(note);
        }
        let tabs = self.workspace.find_tabs_by_note(note);
        for tab in tabs {
            let _closed = self.workspace.close_tab(tab);
        }
        self.status = format!("Deleted {}", path.as_str());
        Ok(path)
    }

    /// Copies a note to `path` and opens the copy.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteExists`] when `path` is already indexed,
    /// [`SessionError::NoteNotFound`] for an unindexed source, and
    /// [`SessionError::Backend`] when the copy cannot be written.
    pub fn duplicate_note(
        &mut self,
        note: &NoteId,
        path: NotePath,
    ) -> Result<NoteId, SessionError> {
        painit_core::validate_visible_note_path(&path)?;
        if self
            .vault
            .as_ref()
            .is_some_and(|context| context.index.contains_path(&path))
        {
            return Err(SessionError::NoteExists(path.as_str().to_owned()));
        }
        let draft = self
            .vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .map(Draft::file_contents);
        let content = match draft {
            Some(content) => content,
            None => self.ensure_note_loaded_with_error(note)?,
        };
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.refuse_existing_file(&root, &path)?;
        self.backend
            .write_note(&root, &path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let copied = Note::new(path.clone(), content);
        let copied_id = copied.id().clone();
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&copied, &document)?;
            let _meta = context.cache_meta.remove(&copied_id);
            context
                .drafts
                .insert(copied_id.clone(), Draft::new(copied.content().clone()));
            context.conflicts.record_loaded(&copied_id, copied.digest());
        }
        self.workspace
            .open_note(copied_id.clone(), document.title.clone())?;
        self.status = format!("Duplicated to {}", path.as_str());
        Ok(copied_id)
    }

    /// Plans rewrites of `.canvas` cards that point at a renamed note.
    fn plan_canvas_rename(
        &self,
        root: &Path,
        from: &str,
        to: &str,
    ) -> Result<Vec<(String, String, String)>, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let mut updates = Vec::new();
        for attachment in context.index.attachments() {
            if !attachment.ends_with(".canvas") {
                continue;
            }
            let Some(text) = self
                .backend
                .read_attachment_text(root, attachment)
                .map_err(SessionError::Backend)?
            else {
                continue;
            };
            if let Some(rewritten) =
                canvas_update_for_rename(&text, &context.index, attachment, from, to)
            {
                updates.push((attachment.to_owned(), text, rewritten));
            }
        }
        Ok(updates)
    }

    /// Plans rewrites of `.canvas` cards after a folder move.
    fn plan_canvas_folder_move(
        &self,
        root: &Path,
        from_prefix: &str,
        to_prefix: &str,
    ) -> Result<Vec<(String, String, String)>, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let mut updates = Vec::new();
        for attachment in context.index.attachments() {
            if !attachment.ends_with(".canvas") {
                continue;
            }
            let Some(text) = self
                .backend
                .read_attachment_text(root, attachment)
                .map_err(SessionError::Backend)?
            else {
                continue;
            };
            if let Some(rewritten) = canvas_update_for_folder_move(
                &text,
                &context.index,
                attachment,
                from_prefix,
                to_prefix,
            ) {
                updates.push((attachment.to_owned(), text, rewritten));
            }
        }
        Ok(updates)
    }

    /// Writes planned canvas rewrites after checking each file is unchanged
    /// since it was read. On failure, earlier rewrites are put back.
    fn apply_canvas_updates(
        &self,
        root: &Path,
        updates: &[(String, String, String)],
    ) -> Result<(), SessionError> {
        for (done, (path, original, rewritten)) in updates.iter().enumerate() {
            let current = self
                .backend
                .read_attachment_text(root, path)
                .map_err(SessionError::Backend)?;
            if current.as_deref() != Some(original.as_str()) {
                let expected = NoteContent::new(original.clone()).digest();
                let observed = NoteContent::new(current.unwrap_or_default()).digest();
                let note = NoteId::new(path.clone()).map_err(|error| {
                    SessionError::Backend(BackendError::InvalidPath {
                        message: error.to_string(),
                    })
                })?;
                if let Some(previous) = updates.get(..done) {
                    self.restore_canvas_updates(root, previous);
                }
                return Err(SessionError::Conflict(
                    ConflictError::ExternalModification {
                        note,
                        expected,
                        observed,
                    },
                ));
            }
            if let Err(error) = self.backend.replace_file(root, path, rewritten.as_bytes()) {
                if let Some(previous) = updates.get(..done) {
                    self.restore_canvas_updates(root, previous);
                }
                return Err(SessionError::Backend(error));
            }
        }
        Ok(())
    }

    fn restore_canvas_updates(&self, root: &Path, updates: &[(String, String, String)]) {
        for (path, original, _) in updates.iter().rev() {
            let _ = self.backend.replace_file(root, path, original.as_bytes());
        }
    }

    pub(super) fn rollback_rename(
        &self,
        root: &Path,
        from: &NoteId,
        from_path: &NotePath,
        new_path: &NotePath,
        applied: &[&NoteUpdate],
    ) {
        for update in applied.iter().rev() {
            let path = if update.note == *from {
                new_path.clone()
            } else {
                let path = self
                    .vault
                    .as_ref()
                    .and_then(|context| context.index.note(&update.note))
                    .map(|indexed| indexed.path().clone());
                let Some(path) = path else {
                    continue;
                };
                path
            };
            let _ = self.backend.write_note(root, &path, &update.original);
        }
        let _ = self.backend.rename_note(root, new_path, from_path);
    }

    /// Closes a tab.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Workspace`] when the tab does not exist.
    pub fn close_tab(&mut self, tab: TabId) -> Result<(), SessionError> {
        self.close_tab_with(tab, DraftRetention::DropIfUnused)
    }

    /// Closes a main-window tab, optionally keeping its shared draft.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Workspace`] when the tab does not exist.
    pub fn close_tab_with(
        &mut self,
        tab: TabId,
        retention: DraftRetention,
    ) -> Result<(), SessionError> {
        let removed = self.workspace.close_tab(tab)?;
        if retention == DraftRetention::DropIfUnused
            && !self
                .workspace
                .tabs()
                .any(|candidate| candidate.note() == removed.note())
        {
            if let Some(context) = self.vault.as_mut() {
                let _draft = context.drafts.remove(removed.note());
                let _forgotten = context.conflicts.forget(removed.note());
            }
        }
        Ok(())
    }
}
