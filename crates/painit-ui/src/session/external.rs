use super::{
    ConflictKind, ConflictNotice, ContentDigest, Document, ExternalUpdate, Note, NoteId, NotePath,
    Session, SessionError, Tab, TabId, VaultChange,
};

impl Session {
    /// Applies external filesystem changes to the index and drafts.
    #[must_use]
    pub fn apply_external_changes(&mut self, changes: Vec<VaultChange>) -> ExternalUpdate {
        let mut update = ExternalUpdate::default();
        for change in changes {
            let result = match change {
                VaultChange::Created { path } | VaultChange::Modified { path } => {
                    self.apply_modified(&path, &mut update)
                }
                VaultChange::Removed { path } => {
                    self.apply_removed(&path, &mut update);
                    Ok(())
                }
                VaultChange::Renamed { from, to } => {
                    self.apply_renamed(&from, &to, &mut update);
                    Ok(())
                }
            };
            if let Err(error) = result {
                update.diagnostics.push(error.to_string());
            }
        }
        if !update.is_empty() {
            self.status = "Vault changed on disk".to_owned();
        }
        update
    }

    pub(super) fn apply_modified(
        &mut self,
        path: &NotePath,
        update: &mut ExternalUpdate,
    ) -> Result<(), SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let content = self
            .backend
            .read_note(&root, path)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note = Note::new(path.clone(), content.clone());
        let note_id = note.id().clone();
        let mut conflict = None;
        // The watcher also reports this session's own writes. Reloading those
        // would drop the editor's undo history after every save.
        let mut own_write = false;
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note, &document)?;
            context.cache_meta.remove(&note_id);
            if let Some(draft) = context.drafts.get_mut(&note_id) {
                if draft.digest == content.digest() {
                    own_write = true;
                } else if draft.is_modified() {
                    conflict = Some((draft.digest, content.digest()));
                } else {
                    draft.reload(content.clone());
                    context.conflicts.record_loaded(&note_id, note.digest());
                }
            }
        }
        if let Some((expected, observed)) = conflict {
            update.conflicts.push(ConflictNotice {
                note: note_id,
                path: path.as_str().to_owned(),
                kind: ConflictKind::Modified,
                expected,
                observed,
            });
        } else if !own_write {
            self.retitle_tabs(&note_id, &document.title);
            update.reloaded.push(note_id);
        }
        Ok(())
    }

    pub(super) fn apply_removed(&mut self, path: &NotePath, update: &mut ExternalUpdate) {
        let note_id = NoteId::from_path(path);
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        if let Some(draft) = context.drafts.get(&note_id)
            && draft.is_modified()
        {
            update.conflicts.push(ConflictNotice {
                note: note_id,
                path: path.as_str().to_owned(),
                kind: ConflictKind::Deleted,
                expected: draft.digest,
                observed: ContentDigest::of(b""),
            });
            return;
        }
        let _removed = context.index.remove_note(&note_id);
        let _cache = context.cache_meta.remove(&note_id);
        let _draft = context.drafts.remove(&note_id);
        let _forgotten = context.conflicts.forget(&note_id);
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == &note_id)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            let _removed = self.workspace.close_tab(tab);
        }
        update.removed.push(note_id);
    }

    pub(super) fn apply_renamed(
        &mut self,
        from: &NotePath,
        to: &NotePath,
        update: &mut ExternalUpdate,
    ) {
        let root = match self.vault.as_ref() {
            Some(context) => context.vault.root().to_path_buf(),
            None => return,
        };
        let old_id = NoteId::from_path(from);
        let already_applied = self.vault.as_ref().is_some_and(|context| {
            !context.index.contains(&old_id) && !context.drafts.contains_key(&old_id)
        });
        if already_applied {
            // This session renamed the note itself, or never knew it.
            if let Err(error) = self.apply_modified(to, update) {
                update.diagnostics.push(error.to_string());
            }
            return;
        }
        let content = match self.backend.read_note(&root, to) {
            Ok(content) => content,
            Err(error) => {
                update.diagnostics.push(error.to_string());
                return;
            }
        };
        let document = Document::parse(content.as_str(), to.title());
        let note = Note::new(to.clone(), content.clone());
        let new_id = note.id().clone();
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        let _removed = context.index.remove_note(&old_id);
        let _cache = context.cache_meta.remove(&old_id);
        let upsert = context.index.upsert_note(&note, &document);
        context.cache_meta.remove(&new_id);
        if let Err(error) = upsert {
            update.diagnostics.push(error.to_string());
        }
        let mut conflict = None;
        if let Some(mut draft) = context.drafts.remove(&old_id) {
            if draft.is_modified() && draft.digest != note.digest() {
                conflict = Some((draft.digest, note.digest()));
            } else if !draft.is_modified() {
                draft.reload(content);
            }
            context.drafts.insert(new_id.clone(), draft);
        }
        context.conflicts.forget(&old_id);
        if let Some((expected, observed)) = conflict {
            context.conflicts.record_loaded(&new_id, expected);
            update.conflicts.push(ConflictNotice {
                note: new_id.clone(),
                path: to.as_str().to_owned(),
                kind: ConflictKind::Modified,
                expected,
                observed,
            });
        } else {
            context.conflicts.record_loaded(&new_id, note.digest());
        }

        // Notes without a tab stay closed: moving a folder reports one rename
        // for every note in it.
        let _retargeted = self
            .workspace
            .retarget_tabs(&old_id, &new_id, &document.title);
        if conflict.is_none() {
            update.reloaded.push(new_id);
        }
    }
}
