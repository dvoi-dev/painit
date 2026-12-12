//! XDG-first, cross-platform resolution of application directories.
//!
//! On Linux the [`directories`] crate honours the XDG Base Directory
//! specification (`XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`). On
//! Windows and macOS it maps to the native roaming, cache, and application
//! support locations.

use std::path::PathBuf;

use directories::ProjectDirs;
use painit_core::{PathError, PlatformPaths as CorePlatformPaths};

use crate::error::PlatformError;

/// Concrete XDG, Windows, and macOS path resolver.
///
/// Directory lookups are intentionally live: each call re-reads the current
/// environment, so a process that changes `XDG_*` variables sees the new roots
/// rather than a stale snapshot taken at [`Self::detect`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PlatformPaths;

impl PlatformPaths {
    /// Resolves the platform path set for `painit`.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::ProjectDirsUnavailable`] when the operating
    /// system does not expose a home directory.
    pub fn detect() -> Result<Self, PlatformError> {
        if project_dirs().is_some() {
            Ok(Self)
        } else {
            Err(PlatformError::ProjectDirsUnavailable)
        }
    }

    /// Returns the directory that stores disposable caches.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::Unavailable`] when the operating system does not
    /// expose a cache directory.
    pub fn cache_dir(&self) -> Result<PathBuf, PathError> {
        resolve_cache_dir()
    }

    /// Returns the global directory that stores installed plugins.
    ///
    /// Vault-local plugins live under `<vault>/.painit/plugins` instead; see
    /// [`crate::VaultLayout::plugins_dir`].
    ///
    /// # Errors
    ///
    /// Returns [`PathError::Unavailable`] when the operating system does not
    /// expose a data directory.
    pub fn plugins_dir(&self) -> Result<PathBuf, PathError> {
        CorePlatformPaths::data_dir(self).map(|dir| dir.join("plugins"))
    }
}

impl CorePlatformPaths for PlatformPaths {
    fn config_dir(&self) -> Result<PathBuf, PathError> {
        resolve_config_dir()
    }

    fn data_dir(&self) -> Result<PathBuf, PathError> {
        resolve_data_dir()
    }
}

fn project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("dev", "dvoi", "painit")
}

fn resolve_config_dir() -> Result<PathBuf, PathError> {
    project_dirs()
        .map(|dirs| dirs.config_dir().to_path_buf())
        .ok_or(PathError::Unavailable {
            kind: "configuration",
        })
}

fn resolve_data_dir() -> Result<PathBuf, PathError> {
    project_dirs()
        .map(|dirs| dirs.data_dir().to_path_buf())
        .ok_or(PathError::Unavailable { kind: "data" })
}

fn resolve_cache_dir() -> Result<PathBuf, PathError> {
    project_dirs()
        .map(|dirs| dirs.cache_dir().to_path_buf())
        .ok_or(PathError::Unavailable { kind: "cache" })
}

#[cfg(test)]
mod tests {
    use super::PlatformPaths;
    use painit_core::PlatformPaths as CorePlatformPaths;

    #[test]
    fn platform_paths_detect_and_resolve() {
        let paths = PlatformPaths::detect().expect("platform path detection should succeed");

        assert!(paths.config_dir().is_ok());
        assert!(paths.cache_dir().is_ok());
        assert!(paths.data_dir().is_ok());
        let plugins = paths
            .plugins_dir()
            .expect("plugins directory should resolve");
        assert_eq!(
            plugins.file_name().and_then(|name| name.to_str()),
            Some("plugins")
        );
    }

    #[test]
    fn core_trait_resolves_config_and_data_directories() {
        let paths = PlatformPaths;

        assert!(CorePlatformPaths::config_dir(&paths).is_ok());
        assert!(CorePlatformPaths::data_dir(&paths).is_ok());
    }
}
