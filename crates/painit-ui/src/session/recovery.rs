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
        self.save_file_recovery_snapshot(&path, &content)
    }

    /// Saves `content` as a snapshot of a vault file that is not a Markdown
    /// note, such as a canvas, when the configured interval has elapsed since
    /// its latest snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without a vault and
    /// [`SessionError::Backend`] when the snapshot cannot be written.
    pub fn save_file_recovery_snapshot(
        &self,
        path: &str,
        content: &str,
    ) -> Result<bool, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        if content.is_empty() {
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
            .recovery_snapshots_for_path(path)
            .ok()
            .and_then(|snapshots| snapshots.first().map(|snapshot| snapshot.created_ms))
            .is_some_and(|created| now.saturating_sub(created) < interval_ms)
        {
            return Ok(false);
        }
        self.backend
            .save_recovery_snapshot(context.vault.root(), path, content, config.keep_days())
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
        let text = self.note_content(note).unwrap_or_else(|| content.as_str());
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
        self.snapshot_path_text(path.as_str(), text)
    }

    /// Keeps `text` in local history for the vault-relative `path` right
    /// before something replaces it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], or [`SessionError::Backend`] when the
    /// snapshot cannot be written.
    pub fn snapshot_file_text(&self, path: &str, text: &str) -> Result<(), SessionError> {
        self.snapshot_path_text(path, text)
    }

    fn snapshot_path_text(&self, path: &str, text: &str) -> Result<(), SessionError> {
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
            .save_recovery_snapshot(context.vault.root(), path, text, keep_days)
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
        let path = self.recovery_note_path(note)?;
        self.recovery_snapshots_for_path(path.as_str())
    }

    /// Lists local-history snapshots for the vault-relative `path`, newest
    /// first.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::Backend`] when the
    /// history cannot be read.
    pub fn recovery_snapshots_for_path(
        &self,
        path: &str,
    ) -> Result<Vec<crate::backend::RecoverySnapshot>, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        self.backend
            .list_recovery_snapshots(context.vault.root(), path)
            .map_err(SessionError::Backend)
    }

    /// Reads one local-history snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the snapshot cannot be read.
    pub fn read_recovery_snapshot(&self, note: &NoteId, id: &str) -> Result<String, SessionError> {
        let path = self.recovery_note_path(note)?;
        self.read_recovery_snapshot_for_path(path.as_str(), id)
    }

    /// Reads one local-history snapshot of the vault-relative `path`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::Backend`] when the
    /// snapshot cannot be read.
    pub fn read_recovery_snapshot_for_path(
        &self,
        path: &str,
        id: &str,
    ) -> Result<String, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        self.backend
            .read_recovery_snapshot(context.vault.root(), path, id)
            .map_err(SessionError::Backend)
    }

    /// Deletes one local-history snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the snapshot cannot be removed.
    pub fn delete_recovery_snapshot(&self, note: &NoteId, id: &str) -> Result<(), SessionError> {
        let path = self.recovery_note_path(note)?;
        self.delete_recovery_snapshot_for_path(path.as_str(), id)
    }

    /// Deletes one local-history snapshot of the vault-relative `path`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::Backend`] when the
    /// snapshot cannot be removed.
    pub fn delete_recovery_snapshot_for_path(
        &self,
        path: &str,
        id: &str,
    ) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        self.backend
            .delete_recovery_snapshot(context.vault.root(), path, id)
            .map_err(SessionError::Backend)
    }

    /// Deletes the local history of every file in the vault.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::Backend`] when the
    /// history cannot be cleared.
    pub fn clear_recovery_history(&self) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        self.backend
            .clear_recovery_history(context.vault.root())
            .map_err(SessionError::Backend)
    }

    /// Returns the vault-relative path of an indexed note for local history.
    fn recovery_note_path(&self, note: &NoteId) -> Result<NotePath, SessionError> {
        self.vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .index
            .note(note)
            .map(|indexed| indexed.path().clone())
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))
    }
}
