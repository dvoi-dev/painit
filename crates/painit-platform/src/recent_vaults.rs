//! Remembered vaults: the last opened vault and a most-recently-used list.
//!
//! The list lives in the OS configuration directory (`recent-vaults.json`), never
//! inside a vault, so opening a vault never writes a local-state file that
//! would end up in the user's Git history. Loading is tolerant: a missing or
//! corrupt file behaves like an empty list, and entries whose folder no longer
//! exists are dropped.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::PlatformError;

/// File name of the recent-vaults document in the configuration directory.
pub const RECENT_VAULTS_FILE: &str = "recent-vaults.json";

/// Maximum number of vaults kept in the recent list.
pub const MAX_RECENT_VAULTS: usize = 12;

/// The last opened vault and the recently opened vaults, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecentVaults {
    last: Option<PathBuf>,
    recent: Vec<PathBuf>,
}

impl RecentVaults {
    /// Returns the vault to reopen on a bare startup, if one still exists.
    #[must_use]
    pub fn last(&self) -> Option<&Path> {
        self.last.as_deref()
    }

    /// Returns the recent vaults, newest first.
    #[must_use]
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    /// Returns whether no vault is remembered.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.recent.is_empty()
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct StoredVaults {
    #[serde(default)]
    last: Option<String>,
    #[serde(default)]
    recent: Vec<String>,
}

/// Loads the remembered vaults from `config_dir`.
///
/// Missing, unreadable, or malformed documents produce an empty list; entries
/// whose folder no longer exists are omitted.
#[must_use]
pub fn load_recent_vaults(config_dir: &Path) -> RecentVaults {
    let Ok(text) = fs::read_to_string(config_dir.join(RECENT_VAULTS_FILE)) else {
        return RecentVaults::default();
    };
    let stored: StoredVaults = match serde_json::from_str(&text) {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(%error, "ignoring malformed vault recall file");
            return RecentVaults::default();
        }
    };
    let mut recent = Vec::new();
    for raw in stored.recent {
        let path = PathBuf::from(raw);
        if path.is_dir() && !recent.contains(&path) {
            recent.push(path);
        }
        if recent.len() >= MAX_RECENT_VAULTS {
            break;
        }
    }
    let last = stored
        .last
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .filter(|path| recent.contains(path))
        .or_else(|| recent.first().cloned());
    RecentVaults { last, recent }
}

/// Returns the vault a bare startup should reopen, if one is remembered and
/// still exists.
#[must_use]
pub fn open_default_vault(config_dir: &Path) -> Option<PathBuf> {
    load_recent_vaults(config_dir).last().map(Path::to_path_buf)
}

/// Records `vault` as the most recently opened vault and persists the list.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the configuration directory or the
/// document cannot be written.
pub fn record_recent_vault(config_dir: &Path, vault: &Path) -> Result<RecentVaults, PlatformError> {
    let mut current = load_recent_vaults(config_dir);
    let normalized = fs::canonicalize(vault).unwrap_or_else(|_| vault.to_path_buf());
    current.recent.retain(|entry| entry != &normalized);
    current.recent.insert(0, normalized.clone());
    current.recent.truncate(MAX_RECENT_VAULTS);
    current.last = Some(normalized);
    write_recent_vaults(config_dir, &current)?;
    Ok(current)
}

/// Writes one recent-vaults document atomically.
fn write_recent_vaults(config_dir: &Path, vaults: &RecentVaults) -> Result<(), PlatformError> {
    fs::create_dir_all(config_dir)
        .map_err(|error| PlatformError::io("create configuration directory", &error))?;
    let stored = StoredVaults {
        last: vaults
            .last
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        recent: vaults
            .recent
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    };
    let rendered =
        serde_json::to_string_pretty(&stored).map_err(|error| PlatformError::Config {
            message: error.to_string(),
        })?;
    let path = config_dir.join(RECENT_VAULTS_FILE);
    let mut temporary = tempfile::NamedTempFile::new_in(config_dir)
        .map_err(|error| PlatformError::io("create temporary vault recall file", &error))?;
    temporary
        .write_all(rendered.as_bytes())
        .map_err(|error| PlatformError::io("write vault recall file", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush vault recall file", &error))?;
    temporary
        .persist(&path)
        .map_err(|error| PlatformError::io("replace vault recall file", &error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{MAX_RECENT_VAULTS, load_recent_vaults, open_default_vault, record_recent_vault};

    fn vault(directory: &TempDir, name: &str) -> std::path::PathBuf {
        let path = directory.path().join(name);
        fs::create_dir_all(&path).expect("vault directory");
        path
    }

    #[test]
    fn recording_puts_the_vault_first_and_reopens_it_by_default() {
        let config = TempDir::new().expect("config directory");
        let workspace = TempDir::new().expect("workspace");
        let alpha = vault(&workspace, "Alpha");
        let beta = vault(&workspace, "Beta");

        record_recent_vault(config.path(), &alpha).expect("record alpha");
        record_recent_vault(config.path(), &beta).expect("record beta");

        let loaded = load_recent_vaults(config.path());
        let alpha = fs::canonicalize(&alpha).expect("canonical alpha");
        let beta = fs::canonicalize(&beta).expect("canonical beta");
        assert_eq!(loaded.recent(), [beta.clone(), alpha.clone()]);
        assert_eq!(loaded.last(), Some(beta.as_path()));
        assert_eq!(open_default_vault(config.path()), Some(beta.clone()));

        record_recent_vault(config.path(), &alpha).expect("reopen alpha");
        let loaded = load_recent_vaults(config.path());
        assert_eq!(loaded.recent(), [alpha.clone(), beta]);
        assert_eq!(loaded.last(), Some(alpha.as_path()));
    }

    #[test]
    fn missing_folders_are_dropped_and_corrupt_files_load_empty() {
        let config = TempDir::new().expect("config directory");
        let workspace = TempDir::new().expect("workspace");
        let existing = vault(&workspace, "Existing");
        let removed = workspace.path().join("Removed");
        fs::create_dir_all(&removed).expect("removed vault");
        record_recent_vault(config.path(), &existing).expect("record existing");
        record_recent_vault(config.path(), &removed).expect("record removed");
        fs::remove_dir_all(&removed).expect("remove vault");

        let loaded = load_recent_vaults(config.path());
        assert_eq!(loaded.recent().len(), 1);
        assert_eq!(loaded.recent().first(), Some(&existing));
        assert_eq!(loaded.last(), Some(existing.as_path()));

        fs::write(config.path().join(super::RECENT_VAULTS_FILE), "{not json")
            .expect("corrupt file");
        assert!(load_recent_vaults(config.path()).is_empty());
        assert_eq!(open_default_vault(config.path()), None);
    }

    #[test]
    fn the_list_is_bounded_and_deduplicated() {
        let config = TempDir::new().expect("config directory");
        let workspace = TempDir::new().expect("workspace");
        for index in 0..(MAX_RECENT_VAULTS + 3) {
            let path = vault(&workspace, &format!("Vault{index}"));
            record_recent_vault(config.path(), &path).expect("record vault");
        }
        let loaded = load_recent_vaults(config.path());
        assert_eq!(loaded.recent().len(), MAX_RECENT_VAULTS);
        let mut unique = loaded.recent().to_vec();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), loaded.recent().len());
    }
}
