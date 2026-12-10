//! Ports implemented by platform and storage adapters.
//!
//! These traits keep filesystem, watcher, and OS-standard-directory concerns out
//! of the domain layer. `painit-platform` supplies concrete implementations;
//! `painit-core` tests use the in-memory storage in this module's test suite.

use std::path::PathBuf;
use std::time::SystemTime;

use thiserror::Error;

use crate::error::VaultError;
use crate::note::{ContentDigest, NoteContent, NotePath};

/// Errors raised while resolving OS-standard directories.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PathError {
    /// The operating system did not expose a directory of the requested kind.
    #[error("the operating system did not expose a {kind} directory")]
    Unavailable {
        /// Directory kind that could not be resolved.
        kind: &'static str,
    },
}

/// Resolves OS-standard directories used by the application.
///
/// Implementations live in `painit-platform`; `painit-core` only defines the port
/// so domain logic can stay platform-agnostic.
pub trait PlatformPaths: std::fmt::Debug + Send + Sync {
    /// Returns the directory that stores user configuration.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::Unavailable`] when the operating system does not
    /// expose a configuration directory.
    fn config_dir(&self) -> Result<PathBuf, PathError>;

    /// Returns the directory that stores application data.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::Unavailable`] when the operating system does not
    /// expose a data directory.
    fn data_dir(&self) -> Result<PathBuf, PathError>;
}

/// Metadata observed for a note file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteFileMetadata {
    /// Digest of the bytes currently on disk.
    pub digest: ContentDigest,
    /// File size in bytes.
    pub len: u64,
    /// Last modification time when the platform exposes one.
    pub modified: Option<SystemTime>,
}

/// Reads and writes notes with crash-safe semantics.
///
/// Implementations must write through a temporary file followed by a flush and
/// atomic rename. Methods are synchronous so adapters can run them on a blocking
/// worker thread; callers must not invoke them inside UI render callbacks.
pub trait VaultStorage: std::fmt::Debug + Send + Sync {
    /// Reads a note from disk.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when the note does not exist,
    /// [`VaultError::NotUtf8`] when the file is not valid UTF-8, and
    /// [`VaultError::Io`] for any other I/O failure.
    fn read(&self, path: &NotePath) -> Result<NoteContent, VaultError>;

    /// Atomically writes a note and returns the new digest.
    ///
    /// This is a create-or-replace operation: missing parent directories are
    /// created and any existing file content is overwritten unconditionally.
    /// Implementations perform no conflict or digest check; callers that need
    /// optimistic concurrency must compare [`Self::metadata`] digests first.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::Io`] when the temporary file, flush, or rename
    /// fails.
    fn write_atomically(
        &self,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, VaultError>;

    /// Deletes a note.
    ///
    /// Deletion is not idempotent: removing a missing note is an error.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when the note does not exist and
    /// [`VaultError::Io`] when the file cannot be removed.
    fn remove(&self, path: &NotePath) -> Result<(), VaultError>;

    /// Moves a note to a new path, refusing to overwrite an existing note.
    ///
    /// Missing parent directories of `to` are created. When `to` already
    /// exists, `from` is left untouched and the call fails.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when `from` does not exist,
    /// [`VaultError::AlreadyExists`] when `to` is occupied, and
    /// [`VaultError::Io`] for other failures.
    fn rename(&self, from: &NotePath, to: &NotePath) -> Result<(), VaultError>;

    /// Returns metadata for the note currently on disk.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when the note does not exist and
    /// [`VaultError::Io`] when metadata cannot be read.
    fn metadata(&self, path: &NotePath) -> Result<NoteFileMetadata, VaultError>;
}

/// Enumerates the Markdown notes in a vault.
pub trait VaultScanner: std::fmt::Debug + Send + Sync {
    /// Returns every note path discovered under the vault root.
    ///
    /// Implementations must guard against symlink cycles and surface
    /// permission errors through [`VaultError::Io`].
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::Io`] when traversal fails and
    /// [`VaultError::NotFound`] when the vault root is missing.
    fn scan(&self) -> Result<Vec<NotePath>, VaultError>;
}

/// A change observed in the vault directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultChange {
    /// A note was created.
    Created {
        /// Path of the created note.
        path: NotePath,
    },
    /// A note's contents changed.
    Modified {
        /// Path of the modified note.
        path: NotePath,
    },
    /// A note was deleted.
    Removed {
        /// Path of the removed note.
        path: NotePath,
    },
    /// A note was renamed or moved.
    Renamed {
        /// Previous path.
        from: NotePath,
        /// New path.
        to: NotePath,
    },
}

/// Whether drained changes are complete enough to apply incrementally.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResyncRequirement {
    /// The drained batch is complete.
    #[default]
    None,
    /// Events were dropped or a rescan signal was observed; callers must
    /// rescan the vault instead of trusting the incremental batch.
    Required,
}

/// One drained batch of filesystem changes and diagnostics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultChangeBatch {
    /// Coalesced changes observed since the previous drain.
    pub changes: Vec<VaultChange>,
    /// Non-fatal watcher diagnostics retained for the UI.
    pub errors: Vec<String>,
    /// Whether the incremental result must be replaced by a full rescan.
    pub resync: ResyncRequirement,
}

impl VaultChangeBatch {
    /// Returns whether the batch carries neither changes nor diagnostics.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.errors.is_empty()
    }
}

/// Buffered source of filesystem change events.
///
/// Platform watchers may push events from a background thread and buffer them
/// internally. The UI thread drains the buffer at a safe point and applies the
/// changes to [`crate::index::VaultIndex`].
pub trait VaultChangeSource: std::fmt::Debug + Send + Sync {
    /// Drains all changes observed since the previous call.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::Io`] when the underlying watcher reports a terminal
    /// failure.
    fn drain_changes(&self) -> Result<VaultChangeBatch, VaultError>;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::{NoteFileMetadata, VaultStorage};
    use crate::error::VaultError;
    use crate::note::{ContentDigest, NoteContent, NotePath};

    #[derive(Debug, Default)]
    struct MemoryStorage {
        notes: Mutex<BTreeMap<String, NoteContent>>,
    }

    impl VaultStorage for MemoryStorage {
        fn read(&self, path: &NotePath) -> Result<NoteContent, VaultError> {
            let notes = self
                .notes
                .lock()
                .map_err(|_| VaultError::Io(std::io::Error::other("poisoned")))?;
            notes
                .get(path.as_str())
                .cloned()
                .ok_or_else(|| VaultError::NotFound {
                    path: path.to_path_buf(),
                })
        }

        fn write_atomically(
            &self,
            path: &NotePath,
            content: &NoteContent,
        ) -> Result<ContentDigest, VaultError> {
            let _previous = self
                .notes
                .lock()
                .map_err(|_| VaultError::Io(std::io::Error::other("poisoned")))?
                .insert(path.as_str().to_owned(), content.clone());
            Ok(content.digest())
        }

        fn remove(&self, path: &NotePath) -> Result<(), VaultError> {
            let previous = self
                .notes
                .lock()
                .map_err(|_| VaultError::Io(std::io::Error::other("poisoned")))?
                .remove(path.as_str());
            previous.map(|_| ()).ok_or_else(|| VaultError::NotFound {
                path: path.to_path_buf(),
            })
        }

        fn rename(&self, from: &NotePath, to: &NotePath) -> Result<(), VaultError> {
            let mut notes = self
                .notes
                .lock()
                .map_err(|_| VaultError::Io(std::io::Error::other("poisoned")))?;
            if !notes.contains_key(from.as_str()) {
                return Err(VaultError::NotFound {
                    path: from.to_path_buf(),
                });
            }
            if notes.contains_key(to.as_str()) {
                return Err(VaultError::AlreadyExists {
                    path: to.to_path_buf(),
                });
            }
            let content = notes
                .remove(from.as_str())
                .ok_or_else(|| VaultError::NotFound {
                    path: from.to_path_buf(),
                })?;
            let previous = notes.insert(to.as_str().to_owned(), content);
            debug_assert!(previous.is_none(), "target existence was checked above");
            drop(notes);
            Ok(())
        }

        fn metadata(&self, path: &NotePath) -> Result<NoteFileMetadata, VaultError> {
            let content = self.read(path)?;
            Ok(NoteFileMetadata {
                digest: content.digest(),
                len: u64::try_from(content.as_str().len()).unwrap_or(u64::MAX),
                modified: None,
            })
        }
    }

    #[test]
    fn storage_port_round_trips_notes() {
        let storage = MemoryStorage::default();
        let path = NotePath::parse("notes/alpha.md").expect("path");
        let content = NoteContent::new("# Alpha\n");

        let digest = storage
            .write_atomically(&path, &content)
            .expect("write should succeed");
        assert_eq!(storage.read(&path).expect("read should succeed"), content);
        assert_eq!(digest, content.digest());

        let metadata = storage.metadata(&path).expect("metadata should succeed");
        assert_eq!(metadata.digest, digest);

        let target = NotePath::parse("notes/beta.md").expect("path");
        storage
            .rename(&path, &target)
            .expect("rename should succeed");
        assert!(storage.read(&path).is_err());
        assert_eq!(storage.read(&target).expect("target should exist"), content);

        storage.remove(&target).expect("remove should succeed");
        assert!(storage.read(&target).is_err());
    }

    #[test]
    fn memory_storage_reports_contract_violations() {
        let storage = MemoryStorage::default();
        let alpha = NotePath::parse("alpha.md").expect("path");
        let beta = NotePath::parse("beta.md").expect("path");
        let content = NoteContent::new("# Alpha\n");

        assert!(matches!(
            storage.remove(&alpha),
            Err(VaultError::NotFound { .. })
        ));
        assert!(matches!(
            storage.rename(&alpha, &beta),
            Err(VaultError::NotFound { .. })
        ));
        assert!(matches!(
            storage.metadata(&alpha),
            Err(VaultError::NotFound { .. })
        ));

        storage
            .write_atomically(&alpha, &content)
            .expect("write should succeed");
        storage
            .write_atomically(&beta, &content)
            .expect("second write should succeed");
        assert!(matches!(
            storage.rename(&alpha, &beta),
            Err(VaultError::AlreadyExists { .. })
        ));
        assert!(matches!(
            storage.rename(&alpha, &alpha),
            Err(VaultError::AlreadyExists { .. })
        ));
        assert_eq!(
            storage.read(&alpha).expect("source must stay intact"),
            content
        );
    }
}
