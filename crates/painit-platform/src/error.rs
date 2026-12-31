//! Typed errors surfaced by platform adapters.
//!
//! Adapter methods that implement [`painit_core`] storage ports return the
//! domain [`painit_core::VaultError`] instead. This enum covers adapter
//! construction and desktop-integration failures that are not part of the
//! domain contract.

use std::path::PathBuf;

use thiserror::Error;

/// Errors raised while constructing or using platform adapters.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PlatformError {
    /// The operating system did not expose a home directory.
    #[error("could not determine OS-standard project directories")]
    ProjectDirsUnavailable,
    /// The supplied vault root was empty, missing, or not a directory.
    #[error("vault root `{path}` is invalid: {reason}")]
    InvalidVaultRoot {
        /// Root path supplied by the caller.
        path: PathBuf,
        /// Static explanation of the violated invariant.
        reason: &'static str,
    },
    /// A path resolved outside the vault root, usually through a symlink.
    #[error("path `{path}` escapes the vault root")]
    VaultPathEscape {
        /// Canonical path that escaped the vault.
        path: PathBuf,
    },
    /// A vault-relative path broke a naming, visibility, or entry-type rule
    /// without leaving the vault.
    #[error("invalid vault path `{path}`: {reason}")]
    InvalidVaultPath {
        /// Vault-relative or candidate path that was refused.
        path: PathBuf,
        /// Static explanation of the violated rule.
        reason: &'static str,
    },
    /// A required filesystem operation failed.
    #[error("failed to {context}: {message}")]
    Io {
        /// Short description of the operation that failed.
        context: &'static str,
        /// Operating-system error message.
        message: String,
    },
    /// A per-vault configuration document could not be parsed or rendered.
    #[error("invalid vault configuration: {message}")]
    Config {
        /// Underlying configuration error message.
        message: String,
    },
    /// A persisted index cache file could not be read, decoded, or written.
    #[error("invalid index cache: {message}")]
    IndexCache {
        /// Underlying cache error message.
        message: String,
    },
    /// The operating system watcher could not be created or started.
    #[error("filesystem watcher is unavailable: {message}")]
    WatcherUnavailable {
        /// Backend-provided error message.
        message: String,
    },
    /// A note could not be encrypted or decrypted.
    #[error("encryption failed: {message}")]
    Encryption {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A keychain document could not be read, rendered, or validated.
    #[error("keychain failed: {message}")]
    Keychain {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A Git repository operation failed or the `git` executable is unavailable.
    #[error("{message}")]
    Git {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A remote attachment could not be downloaded.
    #[error("could not download attachment: {message}")]
    Download {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A desktop integration is not available in the current environment.
    #[error("desktop feature `{feature}` is not available in this environment")]
    UnsupportedDesktopFeature {
        /// Human-readable feature name.
        feature: &'static str,
    },
    /// A vault backup could not be written or restored.
    #[error("{message}")]
    Backup {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A static HTML export could not be written.
    #[error("{message}")]
    VaultExport {
        /// Human-readable explanation of the failure.
        message: String,
    },
}

impl PlatformError {
    /// Wraps an operating-system error with operation context.
    #[must_use]
    pub(crate) fn io(context: &'static str, error: &std::io::Error) -> Self {
        Self::Io {
            context,
            message: error.to_string(),
        }
    }
}
