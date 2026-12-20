use painit_core::git::{FileDiff, GitCommit, GitStatus};

use super::{NoteId, Session, SessionError};

impl Session {
    fn git_root(&self) -> Result<&std::path::Path, SessionError> {
        self.vault_root().ok_or(SessionError::NoVault)
    }

    fn git_note_path(&self, note: &NoteId) -> Result<String, SessionError> {
        self.note_path(note)
            .map(|path| path.as_str().to_owned())
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))
    }

    /// Returns the Git status of the active vault, or `None` when the vault
    /// is not inside a Git repository.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when Git cannot be run.
    pub fn git_status(&self) -> Result<Option<GitStatus>, SessionError> {
        let root = self.git_root()?;
        self.backend.git_status(root).map_err(SessionError::Backend)
    }

    /// Initializes a Git repository in the active vault and returns its status.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when Git cannot create the repository.
    pub fn git_init(&mut self) -> Result<Option<GitStatus>, SessionError> {
        let root = self.git_root()?.to_path_buf();
        self.backend
            .git_init(&root)
            .map_err(SessionError::Backend)?;
        let status = self
            .backend
            .git_status(&root)
            .map_err(SessionError::Backend)?;
        self.status = "Initialized Git repository".to_owned();
        Ok(status)
    }

    /// Stages every vault change and commits it with `message`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault,
    /// [`SessionError::InvalidRequest`] for an empty message, and
    /// [`SessionError::Backend`] when Git cannot create the commit.
    pub fn git_commit(&mut self, message: &str) -> Result<GitCommit, SessionError> {
        let root = self.git_root()?.to_path_buf();
        let message = message.trim();
        if message.is_empty() {
            return Err(SessionError::InvalidRequest(
                "Enter a commit message".to_owned(),
            ));
        }
        let commit = self
            .backend
            .git_commit(&root, message)
            .map_err(SessionError::Backend)?;
        self.status = format!("Committed {}", commit.short_id());
        Ok(commit)
    }

    /// Lists the commits that changed `note`, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the history cannot be read.
    pub fn git_history(&self, note: &NoteId) -> Result<Vec<GitCommit>, SessionError> {
        let root = self.git_root()?;
        let path = self.git_note_path(note)?;
        self.backend
            .git_file_history(root, &path)
            .map_err(SessionError::Backend)
    }

    /// Diffs `note` against the working tree (`None`) or against a commit's
    /// parent (`Some(commit)`).
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the diff cannot be produced.
    pub fn git_diff(
        &self,
        note: &NoteId,
        revision: Option<&str>,
    ) -> Result<FileDiff, SessionError> {
        let root = self.git_root()?;
        let path = self.git_note_path(note)?;
        self.backend
            .git_file_diff(root, &path, revision)
            .map_err(SessionError::Backend)
    }

    /// Reads `note` as it was at `revision`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the revision cannot be read.
    pub fn git_version_content(
        &self,
        note: &NoteId,
        revision: &str,
    ) -> Result<Option<String>, SessionError> {
        let root = self.git_root()?;
        let path = self.git_note_path(note)?;
        self.backend
            .git_file_at_revision(root, &path, revision)
            .map_err(SessionError::Backend)
    }
}
