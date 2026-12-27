//! Reads and writes a vault's `graph.json` in its configuration directory.
//!
//! The view reads the file itself and saves it through the backend; the
//! document format is
//! [`painit_core::graph::GraphConfig`]. Writes merge into the file on disk, so
//! unknown keys and unchanged bytes survive.

use std::path::{Path, PathBuf};

use painit_core::graph::{GRAPH_FILE, GraphConfig, parse_graph_config};
use painit_core::settings::{render_config, write_config};

use crate::vault_files::VaultFiles;

/// One vault's `graph.json` location.
#[derive(Debug, Clone)]
pub struct GraphStore {
    files: VaultFiles,
    path: PathBuf,
}

impl GraphStore {
    /// Returns the store for a vault root.
    #[must_use]
    pub fn for_vault(files: &VaultFiles) -> Self {
        Self {
            files: files.clone(),
            path: files.config_path(GRAPH_FILE),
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
        crate::vault_files::read_regular_text(
            self.files.root(),
            &self.path,
            crate::vault_files::MAX_CONFIG_BYTES,
        )
        .and_then(|text| parse_graph_config(&text).ok())
        .unwrap_or_default()
    }

    /// Writes `config`, creating the configuration directory and merging into
    /// an existing file.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the directory or file cannot be written.
    pub fn save(&self, config: &GraphConfig) -> Result<(), String> {
        let existing = crate::vault_files::read_regular_text(
            self.files.root(),
            &self.path,
            crate::vault_files::MAX_CONFIG_BYTES,
        );
        let rendered = match existing.as_deref() {
            Some(text) => write_config(Some(text), config).map_err(|error| error.to_string())?,
            None => render_config(&config.full_document()).map_err(|error| error.to_string())?,
        };
        self.files.replace(&self.path, rendered.as_bytes())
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
        let store = GraphStore::for_vault(&crate::session::test_support::files_in(&directory));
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

    #[cfg(unix)]
    #[test]
    fn symlinked_graph_config_is_not_read_or_merged() {
        let directory = tempfile::tempdir().expect("vault");
        let files = crate::session::test_support::files_in(directory.path());
        std::fs::create_dir_all(directory.path().join(".painit")).expect("config dir");
        let target = directory.path().join(".painit/real.json");
        std::fs::write(&target, r#"{"showTags":true}"#).expect("target config");
        let store = GraphStore::for_vault(&files);
        std::os::unix::fs::symlink(&target, store.path()).expect("graph.json symlink");

        assert_eq!(store.load(), painit_core::graph::GraphConfig::default());
        assert_eq!(
            std::fs::read_to_string(&target).expect("target unchanged"),
            r#"{"showTags":true}"#
        );
    }

    #[test]
    fn an_obsidian_vault_reads_and_writes_dot_obsidian_graph_json() {
        let directory = tempfile::tempdir().expect("vault");
        std::fs::create_dir_all(directory.path().join(".obsidian")).expect("config dir");
        std::fs::write(
            directory.path().join(".obsidian/graph.json"),
            r#"{"showTags":true,"futureKey":1}"#,
        )
        .expect("seed graph.json");
        let store =
            GraphStore::for_vault(&crate::session::test_support::files_in(directory.path()));
        assert_eq!(store.path(), directory.path().join(".obsidian/graph.json"));

        let mut config = store.load();
        assert!(config.show_tags());
        config.show_arrow = Some(true);
        store.save(&config).expect("graph.json writes");
        let written =
            std::fs::read_to_string(directory.path().join(".obsidian/graph.json")).expect("read");
        assert!(written.contains("\"showArrow\": true"));
        assert!(written.contains("\"futureKey\": 1"));
        assert!(!directory.path().join(".painit").exists());
    }
}
