//! Pure domain types, errors, and service ports for `dvoix`.
//!
//! This crate stays free of GUI, OS-GUI, and WebAssembly runtime dependencies so
//! the domain layer can be tested headlessly.

use std::fmt::Debug;
use std::path::PathBuf;

use thiserror::Error;

/// Human-readable application name shared by every crate.
pub const APP_NAME: &str = "dvoix";

/// Static application metadata shared by every `dvoix` crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppMetadata {
    name: &'static str,
    version: &'static str,
}

impl AppMetadata {
    /// Creates metadata from a static name and semantic version string.
    #[must_use]
    pub const fn new(name: &'static str, version: &'static str) -> Self {
        Self { name, version }
    }

    /// Returns the metadata for the crate currently being compiled.
    #[must_use]
    pub const fn current() -> Self {
        Self::new(APP_NAME, env!("CARGO_PKG_VERSION"))
    }

    /// Returns the application name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Returns the application version.
    #[must_use]
    pub const fn version(&self) -> &'static str {
        self.version
    }
}

impl Default for AppMetadata {
    fn default() -> Self {
        Self::current()
    }
}

/// Errors raised while resolving or loading a Markdown vault.
#[derive(Debug, Error)]
pub enum VaultError {
    /// The requested vault path was empty.
    #[error("vault path must not be empty")]
    EmptyPath,
    /// No directory exists at the requested vault path.
    #[error("vault directory `{path}` does not exist")]
    NotFound {
        /// Path that could not be found.
        path: PathBuf,
    },
    /// An operating-system I/O operation failed.
    #[error("vault I/O error: {0}")]
    Io(#[from] std::io::Error),
}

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
/// Implementations live in `dvoix-platform`; `dvoix-core` only defines the port
/// so domain logic can stay platform-agnostic.
pub trait PlatformPaths: Debug + Send + Sync {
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

#[cfg(test)]
mod tests {
    use super::{APP_NAME, AppMetadata};

    #[test]
    fn app_metadata_exposes_name_and_version() {
        let metadata = AppMetadata::current();

        assert_eq!(metadata.name(), APP_NAME);
        assert_eq!(metadata.version(), env!("CARGO_PKG_VERSION"));
    }
}
