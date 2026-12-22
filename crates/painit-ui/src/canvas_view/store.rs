// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Reads and writes a vault's `.painit/canvas.json`.
//!
//! The UI owns this file's I/O because it is the only layer that knows the
//! open vault root; the document format itself is
//! [`painit_core::canvas::options::CanvasConfig`]. Writes merge into the file
//! on disk, so unknown keys and unchanged bytes survive.

use std::fs;
use std::path::{Path, PathBuf};

use painit_core::canvas::options::CanvasConfig;
use painit_core::settings::{DEFAULT_CONFIG_DIR, parse_config, render_config, write_config};

/// Name of the Canvas plugin settings document inside the config directory.
const CANVAS_CONFIG_FILE: &str = "canvas.json";

/// One vault's `canvas.json` location.
#[derive(Debug, Clone)]
pub(super) struct CanvasStore {
    path: PathBuf,
}

impl CanvasStore {
    /// Returns the store for a vault root.
    #[must_use]
    pub(super) fn for_vault(root: &Path) -> Self {
        Self {
            path: root.join(DEFAULT_CONFIG_DIR).join(CANVAS_CONFIG_FILE),
        }
    }

    /// Returns the path of the document.
    #[cfg(test)]
    #[must_use]
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the config, falling back to defaults for a missing or malformed
    /// document.
    #[must_use]
    pub(super) fn load(&self) -> CanvasConfig {
        fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| parse_config::<CanvasConfig>(&text).ok())
            .unwrap_or_default()
    }

    /// Writes `config`, creating `.painit/` and merging into an existing file.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when an existing file is not valid JSON or the
    /// directory or file cannot be written.
    pub(super) fn save(&self, config: &CanvasConfig) -> Result<(), String> {
        let directory = self
            .path
            .parent()
            .ok_or_else(|| "canvas.json has no parent directory".to_owned())?;
        fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        let existing = fs::read_to_string(&self.path).ok();
        let rendered = match existing.as_deref() {
            Some(text) => write_config(Some(text), config).map_err(|error| error.to_string())?,
            None => render_config(config).map_err(|error| error.to_string())?,
        };
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, rendered).map_err(|error| error.to_string())?;
        fs::rename(&temporary, &self.path).map_err(|error| error.to_string())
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
        let store = CanvasStore::for_vault(&directory);
        assert_eq!(store.load(), CanvasConfig::default());
        assert_eq!(Options::from_config(&store.load()), Options::default());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn saving_merges_unknown_keys_and_round_trips() {
        let directory =
            std::env::temp_dir().join(format!("painit-canvas-store-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let store = CanvasStore::for_vault(&directory);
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
}
