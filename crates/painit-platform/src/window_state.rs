//! Per-vault window state in the application configuration directory.
//!
//! The zoom level and floating window geometry are machine-local, so they
//! live beside the recent-vault list rather than inside the vault. The file
//! is keyed by the canonical vault path, the same scheme the encryption keys
//! use, and written atomically.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use painit_core::{ContentDigest, VaultWindowState};

use crate::error::PlatformError;

/// Directory under the application configuration directory holding window
/// state files.
pub const WINDOW_STATE_DIRECTORY: &str = "window";

/// Returns the configuration-directory path for `vault_root`'s window state.
#[must_use]
pub fn window_state_path(config_dir: &Path, vault_root: &Path) -> PathBuf {
    let canonical = fs::canonicalize(vault_root).unwrap_or_else(|_| vault_root.to_path_buf());
    let digest = ContentDigest::of(canonical.to_string_lossy().as_bytes());
    config_dir
        .join(WINDOW_STATE_DIRECTORY)
        .join(format!("{}.json", digest.to_hex()))
}

/// Loads the saved window state for `vault_root`, or the default when none
/// exists.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the file exists but cannot be read and
/// [`PlatformError::Config`] when it is not valid JSON.
pub fn load_window_state(
    config_dir: &Path,
    vault_root: &Path,
) -> Result<VaultWindowState, PlatformError> {
    let path = window_state_path(config_dir, vault_root);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(VaultWindowState::default());
        }
        Err(error) => return Err(PlatformError::io("read vault window state", &error)),
    };
    serde_json::from_str(&text).map_err(|error| PlatformError::Config {
        message: error.to_string(),
    })
}

/// Saves `state` for `vault_root`, creating the directory when needed.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the directory or temporary file cannot
/// be created and [`PlatformError::Config`] when the state cannot be rendered.
pub fn save_window_state(
    config_dir: &Path,
    vault_root: &Path,
    state: &VaultWindowState,
) -> Result<(), PlatformError> {
    let path = window_state_path(config_dir, vault_root);
    let Some(directory) = path.parent() else {
        return Err(PlatformError::Config {
            message: format!("window state path `{}` has no parent", path.display()),
        });
    };
    fs::create_dir_all(directory)
        .map_err(|error| PlatformError::io("create window state directory", &error))?;
    let rendered = serde_json::to_string_pretty(state).map_err(|error| PlatformError::Config {
        message: error.to_string(),
    })?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)
        .map_err(|error| PlatformError::io("create temporary window state", &error))?;
    temporary
        .write_all(rendered.as_bytes())
        .map_err(|error| PlatformError::io("write window state", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush window state", &error))?;
    temporary
        .persist(&path)
        .map_err(|error| PlatformError::io("replace window state", &error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{load_window_state, save_window_state, window_state_path};
    use painit_core::{FloatingWindowState, VaultWindowState, WindowGeometry};

    #[test]
    fn window_state_round_trips_outside_the_vault() {
        let config = tempfile::tempdir().expect("config dir");
        let vault = tempfile::tempdir().expect("vault dir");
        let path = window_state_path(config.path(), vault.path());
        assert!(path.starts_with(config.path().join("window")));
        assert_eq!(
            load_window_state(config.path(), vault.path()).expect("load default"),
            VaultWindowState::default()
        );

        let state = VaultWindowState {
            zoom: 1.5,
            floating: vec![FloatingWindowState {
                geometry: Some(WindowGeometry {
                    x: 10,
                    y: 20,
                    width: 800,
                    height: 600,
                }),
                maximized: false,
                always_on_top: true,
                layout: serde_json::json!({"type": "leaf", "tabs": []}),
            }],
        };
        save_window_state(config.path(), vault.path(), &state).expect("save state");
        assert_eq!(
            load_window_state(config.path(), vault.path()).expect("load state"),
            state
        );
        assert_eq!(
            std::fs::read_dir(vault.path()).expect("vault dir").count(),
            0
        );
    }
}
