use super::{NoteContent, NoteId, NotePath, Session, SessionError, unix_millis};

impl Session {
    /// Saves the text a save is about to overwrite to local history when the
    /// configured interval has elapsed since the latest snapshot.
    ///
    /// The new text is on disk after the save, so history keeps the old one.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without a vault,
    /// [`SessionError::NoteNotFound`] for an unindexed note, and
    /// [`SessionError::Backend`] when the snapshot cannot be written.
    pub fn save_recovery_snapshot(&self, note: &NoteId) -> Result<bool, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let path = indexed.path().as_str().to_owned();
        let content = self
            .saved_content(note)
            .or_else(|| indexed.content().map(NoteContent::as_str))
            .unwrap_or_default()
            .to_owned();
        if content.is_empty() || !self.is_dirty(note) {
            return Ok(false);
        }
        let config = self
            .vault_settings()
            .map(crate::backend::VaultSettings::file_recovery)
            .unwrap_or_default();
        let interval_ms = u64::try_from(
            std::time::Duration::from_secs_f64((config.interval_minutes() * 60.0).max(0.001))
                .as_millis(),
        )
        .unwrap_or(1);
        let now = unix_millis();
        if self
            .recovery_snapshots(note)
            .ok()
            .and_then(|snapshots| snapshots.first().map(|snapshot| snapshot.created_ms))
            .is_some_and(|created| now.saturating_sub(created) < interval_ms)
        {
            return Ok(false);
        }
        self.backend
            .save_recovery_snapshot(context.vault.root(), &path, &content, config.keep_days())
            .map_err(SessionError::Backend)?;
        Ok(true)
    }

    /// Keeps the note's current text in local history right before something
    /// other than typing replaces it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the snapshot cannot be written. The
    /// caller must then leave the note alone.
    pub fn snapshot_before_replacing(&mut self, note: &NoteId) -> Result<(), SessionError> {
        let content = self.ensure_note_loaded_with_error(note)?;
        let path = self
            .note_path(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let text = self
            .note_content(note)
            .unwrap_or_else(|| content.as_str());
        self.snapshot_text(path, text)
    }

    /// Keeps a note's unsaved edits in local history before another version
    /// takes their place. Does nothing for a note without unsaved edits.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteNotFound`] for an unindexed note, or
    /// [`SessionError::Backend`] when the snapshot cannot be written.
    pub fn snapshot_unsaved(&self, note: &NoteId) -> Result<(), SessionError> {
        let Some(text) = self
            .is_dirty(note)
            .then(|| self.note_content(note))
            .flatten()
        else {
            return Ok(());
        };
        let path = self
            .note_path(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        self.snapshot_text(path, text)
    }

    /// Keeps `text` in local history right before something other than typing
    /// replaces it. Unlike [`Self::save_recovery_snapshot`] this does not wait
    /// for the configured interval.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], or [`SessionError::Backend`] when the
    /// snapshot cannot be written. The caller must then leave the note alone.
    pub(super) fn snapshot_text(&self, path: &NotePath, text: &str) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        if text.is_empty() {
            return Ok(());
        }
        let keep_days = self
            .vault_settings()
            .map(crate::backend::VaultSettings::file_recovery)
            .unwrap_or_default()
            .keep_days();
        self.backend
            .save_recovery_snapshot(context.vault.root(), path.as_str(), text, keep_days)
            .map_err(SessionError::Backend)?;
        Ok(())
    }

    /// Lists local-history snapshots for a note, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the history cannot be read.
    pub fn recovery_snapshots(
        &self,
        note: &NoteId,
    ) -> Result<Vec<crate::backend::RecoverySnapshot>, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        self.backend
            .list_recovery_snapshots(context.vault.root(), indexed.path().as_str())
            .map_err(SessionError::Backend)
    }

    /// Reads one local-history snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the snapshot cannot be read.
    pub fn read_recovery_snapshot(&self, note: &NoteId, id: &str) -> Result<String, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        self.backend
            .read_recovery_snapshot(context.vault.root(), indexed.path().as_str(), id)
            .map_err(SessionError::Backend)
    }

    /// Deletes one local-history snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the snapshot cannot be removed.
    pub fn delete_recovery_snapshot(&self, note: &NoteId, id: &str) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        self.backend
            .delete_recovery_snapshot(context.vault.root(), indexed.path().as_str(), id)
            .map_err(SessionError::Backend)
    }
}
