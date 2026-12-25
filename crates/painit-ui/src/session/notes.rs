use super::{
    BackendError, ConflictError, ConflictKind, ConflictResolution, ContentDigest, Document, Draft,
    Note, NoteId, SaveMode, SaveOutcome, Session, SessionError, SystemTime, Tab, TabId, UNIX_EPOCH,
};

impl Session {
    /// Opens a note in the focused pane, loading its draft if necessary.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteNotFound`] when the note is not indexed, or
    /// [`SessionError::Backend`] when reading an unloaded note fails.
    pub fn open_note(&mut self, note: NoteId) -> Result<TabId, SessionError> {
        let title = self.prepare_note_open(&note)?;
        let tab = self.workspace.open_note(note.clone(), title)?;
        self.sync_tab_dirty(tab, &note);
        self.status = "Note opened".to_owned();
        Ok(tab)
    }

    /// Navigates the focused pane to a note by replacing its active tab.
    ///
    /// Existing tabs in the pane are kept; when the pane already shows the
    /// note, its tab is activated instead.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteNotFound`] when the note is not indexed, or
    /// [`SessionError::Backend`] when reading an unloaded note fails.
    pub fn open_note_in_active_tab(&mut self, note: NoteId) -> Result<TabId, SessionError> {
        let title = self.prepare_note_open(&note)?;
        let tab = self.workspace.navigate_note(note.clone(), title)?;
        self.sync_tab_dirty(tab, &note);
        self.status = "Note opened".to_owned();
        Ok(tab)
    }

    /// Loads a note and ensures its draft exists, returning its display title.
    fn prepare_note_open(&mut self, note: &NoteId) -> Result<String, SessionError> {
        let content = self.ensure_note_loaded_with_error(note)?;
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        let title = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?
            .title()
            .to_owned();
        let digest = content.digest();
        let newly_opened = match context.drafts.entry(note.clone()) {
            std::collections::btree_map::Entry::Occupied(_) => false,
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Draft::new(content));
                true
            }
        };
        if newly_opened {
            context.conflicts.record_loaded(note, digest);
        }
        Ok(title)
    }

    fn sync_tab_dirty(&mut self, tab: TabId, note: &NoteId) {
        let dirty = self.is_dirty(note);
        if let Some(tab) = self.workspace.tab_mut(tab) {
            if dirty {
                tab.mark_modified();
            } else {
                tab.mark_clean();
            }
        }
    }

    /// Loads a draft for a note without opening a tab.
    pub fn ensure_draft(&mut self, note: &NoteId) {
        let Ok(content) = self.ensure_note_loaded(note) else {
            return;
        };
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        let digest = content.digest();
        context
            .drafts
            .entry(note.clone())
            .or_insert_with(|| Draft::new(content));
        if !context.conflicts.is_tracking(note) {
            context.conflicts.record_loaded(note, digest);
        }
    }

    /// Updates the in-memory draft for a note and its dirty marker.
    ///
    /// Returns whether the note now has unsaved changes, so callers do not
    /// need a second dirty check after every edit.
    pub fn set_note_content(&mut self, note: &NoteId, content: String) -> bool {
        let Some(context) = self.vault.as_mut() else {
            return false;
        };
        let modified = {
            let Some(draft) = context.drafts.get_mut(note) else {
                return false;
            };
            draft.set_content(content);
            draft.is_modified()
        };
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            if let Some(tab) = self.workspace.tab_mut(tab) {
                if modified {
                    tab.mark_modified();
                } else {
                    tab.mark_clean();
                }
            }
        }
        modified
    }

    /// Saves a note draft.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteNotOpen`] when no draft exists and
    /// [`SessionError::Backend`] when the write fails.
    pub fn save_note(
        &mut self,
        note: &NoteId,
        mode: SaveMode,
    ) -> Result<SaveOutcome, SessionError> {
        if self.is_being_replaced(note) {
            return Err(SessionError::InvalidRequest(
                "a vault-wide replacement is running; the note is saved when it ends".to_owned(),
            ));
        }
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let (path, content, digest) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let draft = context
                .drafts
                .get(note)
                .ok_or_else(|| SessionError::NoteNotOpen(note.clone()))?;
            let indexed = context
                .index
                .note(note)
                .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
            (indexed.path().clone(), draft.file_contents(), draft.digest)
        };

        if mode == SaveMode::CheckConflict {
            match self
                .backend
                .note_metadata(&root, &path)
                .map_err(SessionError::Backend)?
            {
                Some(metadata) => {
                    let conflict = self.vault.as_ref().and_then(|context| {
                        match context.conflicts.check(note, metadata.digest) {
                            Err(ConflictError::ExternalModification {
                                expected, observed, ..
                            }) => Some((expected, observed)),
                            Err(ConflictError::Untracked(_)) if metadata.digest != digest => {
                                Some((digest, metadata.digest))
                            }
                            Ok(()) | Err(_) => None,
                        }
                    });
                    if let Some((expected, observed)) = conflict {
                        return Ok(SaveOutcome::Conflict {
                            path,
                            kind: ConflictKind::Modified,
                            expected,
                            observed,
                        });
                    }
                }
                None => {
                    return Ok(SaveOutcome::Conflict {
                        path,
                        kind: ConflictKind::Deleted,
                        expected: digest,
                        observed: ContentDigest::of(b""),
                    });
                }
            }
        }

        let new_digest = self
            .backend
            .write_note(&root, &path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note_value = Note::new(path.clone(), content.clone());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note_value, &document)?;
            context.cache_meta.remove(note);
            context.conflicts.acknowledge_save(note, new_digest);
            if let Some(draft) = context.drafts.get_mut(note) {
                draft.mark_saved(content, new_digest);
            }
        }
        self.retitle_tabs(note, &document.title);
        self.mark_tabs_clean(note);
        self.status = format!("Saved {}", path.as_str());
        Ok(SaveOutcome::Saved(new_digest))
    }

    /// Reloads a note from disk, discarding local edits.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the file cannot be read.
    pub fn reload_note(&mut self, note: &NoteId) -> Result<(), SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let path = self
            .vault
            .as_ref()
            .and_then(|context| context.index.note(note))
            .map(|indexed| indexed.path().clone())
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let content = self
            .backend
            .read_note(&root, &path)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note_value = Note::new(path, content.clone());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note_value, &document)?;
            context.cache_meta.remove(note);
            if let Some(draft) = context.drafts.get_mut(note) {
                draft.reload(content);
            }
            context.conflicts.record_loaded(note, note_value.digest());
        }
        self.retitle_tabs(note, &document.title);
        self.mark_tabs_clean(note);
        self.status = "Reloaded note from disk".to_owned();
        Ok(())
    }

    /// Resolves an external-modification conflict.
    ///
    /// `SaveCopy` writes the local version next to the original note and then
    /// reloads the externally modified file, so neither version is lost.
    /// Deletion conflicts discard the draft on `ReloadDisk`, recreate the file
    /// on `KeepLocal`, and preserve the draft as a copy before discarding on
    /// `SaveCopy`.
    ///
    /// # Errors
    ///
    /// Returns a [`SessionError`] when the write, copy, or reload fails.
    pub fn resolve_conflict(
        &mut self,
        note: &NoteId,
        resolution: ConflictResolution,
        kind: ConflictKind,
    ) -> Result<Option<NoteId>, SessionError> {
        match (kind, resolution) {
            (ConflictKind::Deleted, ConflictResolution::ReloadDisk) => {
                self.discard_deleted(note)?;
                Ok(None)
            }
            (ConflictKind::Deleted | ConflictKind::Modified, ConflictResolution::KeepLocal) => {
                let _outcome = self.save_note(note, SaveMode::Force)?;
                Ok(None)
            }
            (ConflictKind::Deleted, ConflictResolution::SaveCopy) => {
                let copy = self.save_conflict_copy(note)?;
                self.discard_deleted(note)?;
                Ok(Some(copy))
            }
            (ConflictKind::Modified, ConflictResolution::ReloadDisk) => {
                self.reload_note(note)?;
                Ok(None)
            }
            (ConflictKind::Modified, ConflictResolution::SaveCopy) => {
                let copy = self.save_conflict_copy(note)?;
                self.reload_note(note)?;
                Ok(Some(copy))
            }
        }
    }

    pub(super) fn discard_deleted(&mut self, note: &NoteId) -> Result<(), SessionError> {
        let path = self
            .vault
            .as_ref()
            .and_then(|context| context.index.note(note))
            .map(|indexed| indexed.path().as_str().to_owned());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            let _removed = context.index.remove_note(note);
            let _cache = context.cache_meta.remove(note);
            let _draft = context.drafts.remove(note);
            let _forgotten = context.conflicts.forget(note);
        }
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            let _removed = self.workspace.close_tab(tab);
        }
        self.status = path.map_or_else(
            || "Discarded local draft".to_owned(),
            |path| format!("Discarded local draft for {path}"),
        );
        Ok(())
    }

    /// Writes the local draft to a unique `*.conflict-*.md` path.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the copy cannot be written.
    pub(super) fn save_conflict_copy(&mut self, note: &NoteId) -> Result<NoteId, SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let (path, content) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let draft = context
                .drafts
                .get(note)
                .ok_or_else(|| SessionError::NoteNotOpen(note.clone()))?;
            let indexed = context
                .index
                .note(note)
                .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
            (indexed.path().clone(), draft.file_contents())
        };

        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let stem = format!("{}.conflict-{seconds}", path.file_stem());
        let mut copy_path = path.with_file_stem(&stem)?;
        let mut counter = 0_u32;
        loop {
            let indexed = self
                .vault
                .as_ref()
                .is_some_and(|context| context.index.contains_path(&copy_path));
            // The index can lag the disk, so a conflict copy must never reuse a
            // path that already has an unindexed file.
            let on_disk = self
                .backend
                .note_metadata(&root, &copy_path)
                .map_err(SessionError::Backend)?
                .is_some();
            if !indexed && !on_disk {
                break;
            }
            counter = counter.checked_add(1).ok_or_else(|| {
                SessionError::Backend(BackendError::InvalidRequest {
                    message: "too many conflict copies".to_owned(),
                })
            })?;
            let candidate = format!("{stem}-{counter}");
            copy_path = path.with_file_stem(&candidate)?;
        }

        self.backend
            .write_note(&root, &copy_path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), copy_path.title());
        let copy_note = Note::new(copy_path.clone(), content);
        let copy_id = copy_note.id().clone();
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&copy_note, &document)?;
            let _meta = context.cache_meta.remove(&copy_id);
            context
                .drafts
                .insert(copy_id.clone(), Draft::new(copy_note.content().clone()));
            context
                .conflicts
                .record_loaded(&copy_id, copy_note.digest());
        }
        self.status = format!("Saved conflict copy {}", copy_path.as_str());
        Ok(copy_id)
    }
}
