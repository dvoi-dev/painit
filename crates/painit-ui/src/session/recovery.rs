use super::{NoteId, Session, SessionError, unix_millis};

impl Session {
    /// Saves a local-history snapshot of a note when the configured interval
    /// has elapsed since the latest one.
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
            .note_content(note)
            .or_else(|| self.saved_content(note))
            .unwrap_or_default()
            .to_owned();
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
