// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Reads and writes a vault's `.painit/graph.json`.
//!
//! The UI owns this file's I/O because it is the only layer that knows the
//! open vault root; the document format itself is
//! [`painit_core::graph::GraphConfig`]. Writes merge into the file on disk, so
//! unknown keys and unchanged bytes survive.

use std::fs;
use std::path::{Path, PathBuf};

use painit_core::graph::{GRAPH_FILE, GraphConfig, parse_graph_config};
use painit_core::settings::{DEFAULT_CONFIG_DIR, render_config, write_config};

/// One vault's `graph.json` location.
#[derive(Debug, Clone)]
pub struct GraphStore {
    path: PathBuf,
}

impl GraphStore {
    /// Returns the store for a vault root.
    #[must_use]
    pub fn for_vault(root: &Path) -> Self {
        Self {
            path: root.join(DEFAULT_CONFIG_DIR).join(GRAPH_FILE),
        }
    }

    /// Returns the path of the document.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the config, falling back to defaults for a missing or malformed
    /// document.
    #[must_use]
    pub fn load(&self) -> GraphConfig {
        fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| parse_graph_config(&text).ok())
            .unwrap_or_default()
    }

    /// Writes `config`, creating `.painit/` and merging into an existing file.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the directory or file cannot be written.
    pub fn save(&self, config: &GraphConfig) -> Result<(), String> {
        let directory = self
            .path
            .parent()
            .ok_or_else(|| "graph.json has no parent directory".to_owned())?;
        fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        let existing = fs::read_to_string(&self.path).ok();
        let rendered = match existing.as_deref() {
            Some(text) => write_config(Some(text), config).map_err(|error| error.to_string())?,
            None => render_config(&config.full_document()).map_err(|error| error.to_string())?,
        };
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, rendered).map_err(|error| error.to_string())?;
        fs::rename(&temporary, &self.path).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::GraphStore;

    #[test]
    fn an_existing_document_merges_and_round_trips() {
        let directory =
            std::env::temp_dir().join(format!("painit-graph-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let store = GraphStore::for_vault(&directory);
        assert_eq!(store.load(), painit_core::graph::GraphConfig::default());

        std::fs::create_dir_all(store.path().parent().expect("a parent")).expect("temp vault");
        let existing = r##"{
            "collapse-filter": true,
            "showTags": true,
            "colorGroups": [{"query": "#p", "color": {"a": 1.0, "rgb": 65280}}]
        }"##;
        std::fs::write(store.path(), existing).expect("seed graph.json");
        let config = store.load();
        assert!(config.show_tags());
        assert_eq!(config.color_groups.len(), 1);

        store.save(&config).expect("graph.json writes");
        let contents = std::fs::read_to_string(store.path()).expect("written file");
        assert!(contents.contains("\"showTags\": true"));
        assert!(contents.contains("\"colorGroups\""));
        assert!(contents.contains("\"collapse-filter\": true"));
        assert_eq!(store.load(), config);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
