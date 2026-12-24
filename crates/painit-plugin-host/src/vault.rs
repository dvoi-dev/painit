//! Vault access supplied to WebAssembly plugin imports.
//!
//! The host checks capabilities, notes budgets, and valid note paths before it
//! calls a [`PluginVault`]. The composition root supplies a platform-backed
//! adapter; tests and standalone hosts use [`MemoryVault`].

use std::collections::BTreeMap;
use std::sync::Mutex;

/// Failure reported by a [`PluginVault`] write.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PluginVaultError {
    /// The requested path is not a valid vault-relative Markdown note path.
    #[error("invalid note path `{path}`")]
    InvalidPath {
        /// The rejected path.
        path: String,
    },
    /// The platform rejected the write or failed to persist it.
    #[error("could not write the note: {message}")]
    WriteFailed {
        /// Platform error text shown in plugin diagnostics.
        message: String,
    },
}

/// Vault storage visible to the capability-checked plugin imports.
pub trait PluginVault: std::fmt::Debug + Send + Sync {
    /// Reads the raw UTF-8 note at `path`, or `None` when it does not exist.
    ///
    /// Implementations return the stored bytes without normalizing line
    /// endings or removing a byte order mark.
    fn read(&self, path: &str) -> Option<String>;

    /// Writes `content` to the note at `path`, preserving the bytes exactly.
    ///
    /// # Errors
    ///
    /// Returns [`PluginVaultError`] when the path is invalid or the write
    /// fails.
    fn write(&self, path: &str, content: &str) -> Result<(), PluginVaultError>;

    /// Lists the vault-relative Markdown paths available to plugins.
    fn list(&self) -> Vec<String>;
}

/// In-memory vault used by tests and hosts without a real vault.
#[derive(Debug, Default)]
pub struct MemoryVault {
    notes: Mutex<BTreeMap<String, String>>,
}

impl MemoryVault {
    /// Creates an empty in-memory vault.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces a note directly, bypassing plugin budgets.
    pub fn insert(&self, path: impl Into<String>, content: impl Into<String>) {
        if let Ok(mut notes) = self.notes.lock() {
            notes.insert(path.into(), content.into());
        }
    }
}

impl PluginVault for MemoryVault {
    fn read(&self, path: &str) -> Option<String> {
        self.notes.lock().ok()?.get(path).cloned()
    }

    fn write(&self, path: &str, content: &str) -> Result<(), PluginVaultError> {
        self.notes
            .lock()
            .map_err(|_| PluginVaultError::WriteFailed {
                message: "plugin vault lock was poisoned".to_owned(),
            })?
            .insert(path.to_owned(), content.to_owned());
        Ok(())
    }

    fn list(&self) -> Vec<String> {
        self.notes
            .lock()
            .map_or_else(|_| Vec::new(), |notes| notes.keys().cloned().collect())
    }
}
