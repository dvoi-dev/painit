//! Reads and writes a vault's `canvas.json` in its configuration directory.
//!
//! The view reads the file itself and saves it through the backend; the
//! document format is [`painit_core::canvas::options::CanvasConfig`]. Writes
//! merge into the file on disk, so unknown keys and unchanged bytes survive.

use std::path::PathBuf;

use painit_core::canvas::options::CanvasConfig;
use painit_core::settings::{parse_config, render_config, write_config};

use crate::vault_files::VaultFiles;

/// Name of the Canvas plugin settings document inside the config directory.
const CANVAS_CONFIG_FILE: &str = "canvas.json";

/// One vault's `canvas.json` location.
#[derive(Debug, Clone)]
pub(super) struct CanvasStore {
    files: VaultFiles,
    path: PathBuf,
}

impl CanvasStore {
    /// Returns the store for a vault root.
    #[must_use]
    pub(super) fn for_vault(files: &VaultFiles) -> Self {
        Self {
            files: files.clone(),
            path: files.config_path(CANVAS_CONFIG_FILE),
        }
    }

    /// Returns the path of the document.
    #[cfg(test)]
    #[must_use]
    pub(super) fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Loads the config, falling back to defaults for a missing or malformed
    /// document.
    #[must_use]
    pub(super) fn load(&self) -> CanvasConfig {
        crate::vault_files::read_regular_text(
            self.files.root(),
            &self.path,
            crate::vault_files::MAX_CONFIG_BYTES,
        )
        .and_then(|text| parse_config::<CanvasConfig>(&text).ok())
        .unwrap_or_default()
    }

    /// Writes `config`, creating the configuration directory and merging into
    /// an existing file.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when an existing file is not valid JSON or the
    /// directory or file cannot be written.
    pub(super) fn save(&self, config: &CanvasConfig) -> Result<(), String> {
        let existing = crate::vault_files::read_regular_text(
            self.files.root(),
            &self.path,
            crate::vault_files::MAX_CONFIG_BYTES,
        );
        let rendered = match existing.as_deref() {
            Some(text) => write_config(Some(text), config).map_err(|error| error.to_string())?,
            None => render_config(config).map_err(|error| error.to_string())?,
        };
        self.files.replace(&self.path, rendered.as_bytes())
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, reason = "tests index fixed fixture paths")]
mod tests {
    use super::CanvasStore;
    use painit_core::canvas::options::{CanvasConfig, Options, SnapTarget, WheelBehavior};

    #[test]
    fn a_missing_file_is_defaults() {
        let directory =
            std::env::temp_dir().join(format!("painit-canvas-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let store = CanvasStore::for_vault(&crate::session::test_support::files_in(&directory));
        assert_eq!(store.load(), CanvasConfig::default());
        assert_eq!(Options::from_config(&store.load()), Options::default());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn saving_merges_unknown_keys_and_round_trips() {
        let directory =
            std::env::temp_dir().join(format!("painit-canvas-store-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let store = CanvasStore::for_vault(&crate::session::test_support::files_in(&directory));
        std::fs::create_dir_all(store.path().parent().expect("a parent")).expect("temp vault");
        std::fs::write(
            store.path(),
            r#"{"customKey":{"kept":true},"zoomBreakpoint":0.25}"#,
        )
        .expect("seed canvas.json");

        let config = store
            .load()
            .toggled(SnapTarget::Grid)
            .with_wheel_behavior(WheelBehavior::Zoom)
            .with_snap_keys();
        store.save(&config).expect("canvas.json writes");
        let contents = std::fs::read_to_string(store.path()).expect("written file");
        assert!(contents.contains("\"customKey\": {"));
        assert!(contents.contains("\"kept\": true"));
        assert!(contents.contains("\"zoomBreakpoint\": 0.25"));
        assert!(contents.contains("\"snapToGrid\": false"));
        assert!(contents.contains("\"defaultWheelBehavior\": \"zoom\""));
        let loaded = store.load();
        assert!(!Options::from_config(&loaded).snap_to_grid);
        assert_eq!(Options::from_config(&loaded).wheel, WheelBehavior::Zoom);
        assert!(loaded.extra.contains_key("customKey"));
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_canvas_config_is_not_read() {
        let directory = tempfile::tempdir().expect("vault");
        let files = crate::session::test_support::files_in(directory.path());
        std::fs::create_dir_all(directory.path().join(".painit")).expect("config dir");
        let target = directory.path().join(".painit/real.json");
        std::fs::write(&target, r#"{"snapToGrid":true}"#).expect("target config");
        let store = CanvasStore::for_vault(&files);
        std::os::unix::fs::symlink(&target, store.path()).expect("canvas.json symlink");

        assert_eq!(store.load(), CanvasConfig::default());
        assert_eq!(
            std::fs::read_to_string(&target).expect("target unchanged"),
            r#"{"snapToGrid":true}"#
        );
    }

    #[test]
    fn an_obsidian_vault_reads_and_writes_dot_obsidian_canvas_json() {
        let directory = tempfile::tempdir().expect("vault");
        std::fs::create_dir_all(directory.path().join(".obsidian")).expect("config dir");
        std::fs::write(
            directory.path().join(".obsidian/canvas.json"),
            r#"{"snapToGrid":true,"customKey":1}"#,
        )
        .expect("seed canvas.json");
        let store =
            CanvasStore::for_vault(&crate::session::test_support::files_in(directory.path()));
        assert_eq!(store.path(), directory.path().join(".obsidian/canvas.json"));

        let config = store.load();
        assert_eq!(config.snap_to_grid, Some(true));
        store.save(&config).expect("canvas.json writes");
        let written =
            std::fs::read_to_string(directory.path().join(".obsidian/canvas.json")).expect("read");
        assert!(written.contains("\"snapToGrid\": true"));
        assert!(written.contains("\"customKey\": 1"));
        assert!(!directory.path().join(".painit").exists());
    }
}
