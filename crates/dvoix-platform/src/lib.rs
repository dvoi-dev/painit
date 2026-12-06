//! Operating-system and desktop adapters for `dvoix`.

use std::path::PathBuf;

use directories::ProjectDirs;
use dvoix_core::{PathError, PlatformPaths as CorePlatformPaths};
use thiserror::Error;

/// Errors raised while resolving platform-specific resources.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PlatformError {
    /// The operating system did not expose a user home directory.
    #[error("could not determine OS-standard project directories")]
    ProjectDirsUnavailable,
}

/// Concrete XDG, Windows, and macOS path resolver.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlatformPaths;

impl PlatformPaths {
    /// Resolves the platform path set for `dvoix`.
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
}

impl CorePlatformPaths for PlatformPaths {
    fn config_dir(&self) -> Result<PathBuf, PathError> {
        project_dirs()
            .map(|dirs| dirs.config_dir().to_path_buf())
            .ok_or(PathError::Unavailable {
                kind: "configuration",
            })
    }

    fn data_dir(&self) -> Result<PathBuf, PathError> {
        project_dirs()
            .map(|dirs| dirs.data_dir().to_path_buf())
            .ok_or(PathError::Unavailable { kind: "data" })
    }
}

fn project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("dev", "dvoi", "dvoix")
}

#[cfg(test)]
mod tests {
    use super::PlatformPaths;
    use dvoix_core::PlatformPaths as CorePlatformPaths;

    #[test]
    fn platform_paths_detect_and_resolve() {
        let paths = PlatformPaths::detect().expect("platform path detection should succeed");

        assert!(paths.config_dir().is_ok());
        assert!(paths.data_dir().is_ok());
    }
}
