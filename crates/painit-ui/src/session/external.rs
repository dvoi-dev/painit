use super::{
    ConflictKind, ConflictNotice, ContentDigest, Document, ExternalUpdate, Note, NoteContent,
    NoteId, NotePath, Session, SessionError, Tab, TabId, VaultChange,
};
use crate::vault_files::is_hidden_vault_path;

impl Session {
    /// Applies external filesystem changes to the index and drafts.
    #[must_use]
    pub fn apply_external_changes(&mut self, changes: Vec<VaultChange>) -> ExternalUpdate {
        let mut update = ExternalUpdate::default();
        for (position, change) in changes.iter().enumerate() {
            let result = match change {
                VaultChange::Created { path } | VaultChange::Modified { path } => {
                    if is_hidden_vault_path(path.as_str()) {
                        continue;
                    }
                    self.apply_modified(path, &mut update)
                }
                VaultChange::Removed { path } => {
                    if is_hidden_vault_path(path.as_str()) {
                        continue;
                    }
                    self.apply_removed(path, &mut update);
                    Ok(())
                }
                VaultChange::Renamed { from, to } => {
                    let later = changes
                        .get(position.saturating_add(1)..)
                        .unwrap_or_default();
                    let target = final_path(later, to);
                    let from_hidden = is_hidden_vault_path(from.as_str());
                    if is_hidden_vault_path(to.as_str()) || is_hidden_vault_path(target.as_str()) {
                        if !from_hidden {
                            self.apply_removed(from, &mut update);
                        }
                        Ok(())
                    } else if from_hidden {
                        self.apply_modified(target, &mut update)
                    } else {
                        self.apply_renamed(from, to, target, &mut update);
                        Ok(())
                    }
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
        if self.defer_while_replacing(path) {
            return Ok(());
        }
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
        self.apply_content(path, content, update)
    }

    /// Takes the text now on disk at `path` into the index and its draft.
    fn apply_content(
        &mut self,
        path: &NotePath,
        content: NoteContent,
        update: &mut ExternalUpdate,
    ) -> Result<(), SessionError> {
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
        let removed_index = context.index.remove_note(&note_id).is_ok();
        let _cache = context.cache_meta.remove(&note_id);
        let removed_draft = context.drafts.remove(&note_id).is_some();
        let _forgotten = context.conflicts.forget(&note_id);
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == &note_id)
            .map(Tab::id)
            .collect();
        let closed_tabs = !tab_ids.is_empty();
        for tab in tab_ids {
            let _removed = self.workspace.close_tab(tab);
        }
        if removed_index || removed_draft || closed_tabs {
            update.removed.push(note_id);
        }
    }

    /// Moves a note's index entry, draft and tabs after an external rename.
    ///
    /// Renames arrive in event order, so `to` may already be gone again:
    /// `content_at` is where its file is once the later renames are applied.
    /// Unsaved edits at either path are never replaced or rebased.
    fn apply_renamed(
        &mut self,
        from: &NotePath,
        to: &NotePath,
        content_at: &NotePath,
        update: &mut ExternalUpdate,
    ) {
        let old_id = NoteId::from_path(from);
        let new_id = NoteId::from_path(to);
        let Some(context) = self.vault.as_ref() else {
            return;
        };
        let root = context.vault.root().to_path_buf();
        if !context.index.contains(&old_id) && !context.drafts.contains_key(&old_id) {
            // This session renamed the note itself, or never knew it. A file
            // that moved on again is reported by the later rename.
            if content_at == to
                && let Err(error) = self.apply_modified(to, update)
            {
                update.diagnostics.push(error.to_string());
            }
            return;
        }
        let incoming = match self.backend.read_note(&root, content_at) {
            Ok(content) => Some(content),
            Err(error) => {
                update.diagnostics.push(error.to_string());
                None
            }
        };
        let dirty_target = old_id != new_id && self.is_dirty(&new_id);
        if dirty_target {
            // Keeping the local version would overwrite the file that moved
            // here, so it goes to local history first.
            if let Some(content) = &incoming
                && let Err(error) = self.snapshot_text(to, content.as_str())
            {
                update.diagnostics.push(error.to_string());
            }
            if self.is_dirty(&old_id) {
                // Two sets of unsaved edits and one path: the moved note's
                // edits stay where they are, as a deleted file's would.
                self.apply_removed(from, update);
                if let Some(content) = incoming
                    && let Err(error) = self.apply_content(to, content, update)
                {
                    update.diagnostics.push(error.to_string());
                }
                return;
            }
        }
        update.conflicts.retain(|conflict| conflict.note != old_id);
        update.reloaded.retain(|note| *note != old_id);
        if let Err(error) = self.move_note(&old_id, to, incoming, update) {
            update.diagnostics.push(error.to_string());
        }
        update.renamed.push((old_id, new_id));
    }

    fn move_note(
        &mut self,
        old_id: &NoteId,
        to: &NotePath,
        incoming: Option<NoteContent>,
        update: &mut ExternalUpdate,
    ) -> Result<(), SessionError> {
        let new_id = NoteId::from_path(to);
        let dirty_target = *old_id != new_id && self.is_dirty(&new_id);
        // A clean draft at the target is the last copy of the text the rename
        // destroyed.
        if !dirty_target
            && *old_id != new_id
            && let Some(replaced) = self.saved_content(&new_id)
            && let Err(error) = self.snapshot_text(to, replaced)
        {
            update.diagnostics.push(error.to_string());
        }
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        let content = incoming.or_else(|| {
            context
                .drafts
                .get(old_id)
                .map(|draft| draft.saved.clone())
                .or_else(|| context.index.content(old_id).map(NoteContent::new))
        });
        let _removed = context.index.remove_note(old_id);
        let _cache = context.cache_meta.remove(old_id);
        let _cache = context.cache_meta.remove(&new_id);
        let source = context.drafts.remove(old_id);
        let _forgotten = context.conflicts.forget(old_id);
        let mut title = to.title().to_owned();
        let mut conflict = None;
        let mut upserted = Ok(());
        if let Some(content) = content {
            let document = Document::parse(content.as_str(), to.title());
            title.clone_from(&document.title);
            let note = Note::new(to.clone(), content.clone());
            upserted = context.index.upsert_note(&note, &document);
            let digest = content.digest();
            if dirty_target {
                // The target's draft and baseline stay as they are.
                conflict = context
                    .drafts
                    .get(&new_id)
                    .filter(|draft| draft.digest != digest)
                    .map(|draft| (draft.digest, digest));
            } else if let Some(mut draft) = source {
                let mut baseline = digest;
                if !draft.is_modified() {
                    draft.reload(content);
                } else if draft.digest != digest {
                    baseline = draft.digest;
                    conflict = Some((draft.digest, digest));
                }
                context.drafts.insert(new_id.clone(), draft);
                context.conflicts.record_loaded(&new_id, baseline);
            } else {
                if let Some(draft) = context.drafts.get_mut(&new_id) {
                    draft.reload(content);
                }
                context.conflicts.record_loaded(&new_id, digest);
            }
        }

        // Notes without a tab stay closed: moving a folder reports one rename
        // for every note in it.
        let _retargeted = self.workspace.retarget_tabs(old_id, &new_id, &title);
        self.sync_dirty_markers(&new_id);
        if let Some((expected, observed)) = conflict {
            update.conflicts.push(ConflictNotice {
                note: new_id,
                path: to.as_str().to_owned(),
                kind: ConflictKind::Modified,
                expected,
                observed,
            });
        } else if !dirty_target {
            update.reloaded.push(new_id);
        }
        upserted.map_err(SessionError::from)
    }
}

/// Where the file renamed to `to` is after the renames in `later`.
fn final_path<'a>(later: &'a [VaultChange], to: &'a NotePath) -> &'a NotePath {
    later.iter().fold(to, |current, change| match change {
        VaultChange::Renamed { from, to } if from == current => to,
        _ => current,
    })
}
