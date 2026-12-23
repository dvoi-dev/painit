use std::path::PathBuf;
use std::sync::Arc;

use painit_core::git::{FileDiff, GitCommit, GitStatus};

use super::{NoteId, Session, SessionError, UiBackend};

/// Git for the vault that is open. It runs a program for every call, so it is
/// made to be moved to a background thread.
#[derive(Clone)]
pub struct GitRepository {
    backend: Arc<dyn UiBackend>,
    root: PathBuf,
}

impl std::fmt::Debug for GitRepository {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GitRepository")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl GitRepository {
    /// Returns the Git status of the vault, or `None` when it is not inside a
    /// Git repository.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when Git cannot be run.
    pub fn status(&self) -> Result<Option<GitStatus>, SessionError> {
        self.backend
            .git_status(&self.root)
            .map_err(SessionError::Backend)
    }

    /// Initializes a Git repository in the vault.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when Git cannot create the repository.
    pub fn init(&self) -> Result<(), SessionError> {
        self.backend
            .git_init(&self.root)
            .map_err(SessionError::Backend)
    }

    /// Stages every vault change and commits it with `message`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::InvalidRequest`] for an empty message, and
    /// [`SessionError::Backend`] when Git cannot create the commit.
    pub fn commit(&self, message: &str) -> Result<GitCommit, SessionError> {
        let message = message.trim();
        if message.is_empty() {
            return Err(SessionError::InvalidRequest(
                "Enter a commit message".to_owned(),
            ));
        }
        self.backend
            .git_commit(&self.root, message)
            .map_err(SessionError::Backend)
    }

    /// Lists the commits that changed the note at `path`, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the history cannot be read.
    pub fn history(&self, path: &str) -> Result<Vec<GitCommit>, SessionError> {
        self.backend
            .git_file_history(&self.root, path)
            .map_err(SessionError::Backend)
    }

    /// Diffs the note at `path` against the working tree (`None`) or against a
    /// commit's parent (`Some(commit)`).
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the diff cannot be produced.
    pub fn diff(&self, path: &str, revision: Option<&str>) -> Result<FileDiff, SessionError> {
        self.backend
            .git_file_diff(&self.root, path, revision)
            .map_err(SessionError::Backend)
    }

    /// Reads the note at `path` as it was at `revision`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the revision cannot be read.
    pub fn version(&self, path: &str, revision: &str) -> Result<Option<String>, SessionError> {
        self.backend
            .git_file_at_revision(&self.root, path, revision)
            .map_err(SessionError::Backend)
    }
}

impl Session {
    /// Git for the vault that is open.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault.
    pub fn git(&self) -> Result<GitRepository, SessionError> {
        Ok(GitRepository {
            backend: Arc::clone(&self.backend),
            root: self
                .vault_root()
                .ok_or(SessionError::NoVault)?
                .to_path_buf(),
        })
    }

    /// The vault path Git knows `note` by.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteNotFound`] when the note is not indexed.
    pub fn git_note_path(&self, note: &NoteId) -> Result<String, SessionError> {
        self.note_path(note)
            .map(|path| path.as_str().to_owned())
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))
    }
}
