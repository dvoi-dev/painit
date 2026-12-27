//! Release notes saved by an installed update, waiting to be shown on the
//! next start.
//!
//! The document lives in the OS data directory (`pending-update-notes.json`),
//! never inside a vault, so it does not end up in the user's Git history. It
//! is removed once the user closes the release notes tab.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::PlatformError;

/// File name of the pending update notes document in the data directory.
pub const UPDATE_NOTES_FILE: &str = "pending-update-notes.json";

/// Release notes of an installed update, waiting to be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateNotes {
    /// Version that was installed.
    pub version: String,
    /// Release notes in Markdown.
    pub notes: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct StoredUpdateNotes {
    version: String,
    #[serde(default)]
    notes: String,
}

/// Saves the release notes of an installed update.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the data directory or the document
/// cannot be written.
pub fn save_update_notes(data_dir: &Path, version: &str, notes: &str) -> Result<(), PlatformError> {
    fs::create_dir_all(data_dir)
        .map_err(|error| PlatformError::io("create data directory", &error))?;
    let stored = StoredUpdateNotes {
        version: version.to_owned(),
        notes: notes.to_owned(),
    };
    let rendered =
        serde_json::to_string_pretty(&stored).map_err(|error| PlatformError::Config {
            message: error.to_string(),
        })?;
    let path = data_dir.join(UPDATE_NOTES_FILE);
    let mut temporary = tempfile::NamedTempFile::new_in(data_dir)
        .map_err(|error| PlatformError::io("create temporary update notes file", &error))?;
    temporary
        .write_all(rendered.as_bytes())
        .map_err(|error| PlatformError::io("write update notes file", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush update notes file", &error))?;
    temporary
        .persist(&path)
        .map_err(|error| PlatformError::io("replace update notes file", &error.error))?;
    Ok(())
}

/// Loads the pending update notes, if any.
///
/// Missing, unreadable, or malformed documents produce `None`.
#[must_use]
pub fn load_update_notes(data_dir: &Path) -> Option<UpdateNotes> {
    let text = fs::read_to_string(data_dir.join(UPDATE_NOTES_FILE)).ok()?;
    let stored: StoredUpdateNotes = match serde_json::from_str(&text) {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(%error, "ignoring malformed update notes file");
            return None;
        }
    };
    if stored.version.trim().is_empty() {
        return None;
    }
    Some(UpdateNotes {
        version: stored.version,
        notes: stored.notes,
    })
}

/// Removes the pending update notes after the user closed them.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the file exists but cannot be removed.
pub fn clear_update_notes(data_dir: &Path) -> Result<(), PlatformError> {
    match fs::remove_file(data_dir.join(UPDATE_NOTES_FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PlatformError::io("remove update notes file", &error)),
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::{UPDATE_NOTES_FILE, clear_update_notes, load_update_notes, save_update_notes};

    #[test]
    fn saved_notes_load_and_clear_round_trip() {
        let directory = TempDir::new().expect("data directory");
        assert_eq!(load_update_notes(directory.path()), None);

        save_update_notes(
            directory.path(),
            "0.13.0",
            "## Fixed\n\n- Faster startup.\n",
        )
        .expect("save notes");
        let loaded = load_update_notes(directory.path()).expect("notes load");
        assert_eq!(loaded.version, "0.13.0");
        assert_eq!(loaded.notes, "## Fixed\n\n- Faster startup.\n");

        clear_update_notes(directory.path()).expect("clear notes");
        assert_eq!(load_update_notes(directory.path()), None);
        clear_update_notes(directory.path()).expect("clearing missing notes is fine");
    }

    #[test]
    fn saving_replaces_previous_notes() {
        let directory = TempDir::new().expect("data directory");
        save_update_notes(directory.path(), "0.13.0", "old notes").expect("save old notes");
        save_update_notes(directory.path(), "0.14.0", "new notes").expect("save new notes");
        let loaded = load_update_notes(directory.path()).expect("notes load");
        assert_eq!(loaded.version, "0.14.0");
        assert_eq!(loaded.notes, "new notes");
    }

    #[test]
    fn malformed_and_empty_documents_load_as_none() {
        let directory = TempDir::new().expect("data directory");
        let path = directory.path().join(UPDATE_NOTES_FILE);
        std::fs::write(&path, "{not json").expect("write malformed notes");
        assert_eq!(load_update_notes(directory.path()), None);
        std::fs::write(&path, r#"{"version":"  ","notes":"x"}"#).expect("write empty version");
        assert_eq!(load_update_notes(directory.path()), None);
    }
}
