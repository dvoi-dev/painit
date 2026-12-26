//! Read-only listing of community plugin manifests.
//!
//! painit runs its own plugin host, so third-party community plugins are not
//! loaded. Their manifests under the vault's plugin directory (`*/manifest.json`)
//! are listed in Settings for reference, without changing anything in the vault.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::fs_vault::VaultLayout;

/// Directory holding community plugin manifests inside a vault.
pub const OBSIDIAN_PLUGINS_DIRECTORY: &str = ".obsidian/plugins";

/// Largest `manifest.json` read for one community plugin.
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// One community plugin manifest, as Settings lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObsidianPluginManifest {
    /// The plugin folder name under the plugin directory.
    pub folder: String,
    /// The manifest `id`, or the folder name when the manifest omits it.
    pub id: String,
    /// The manifest display `name`, or the id when the manifest omits it.
    pub name: String,
    /// The manifest `version`, empty when omitted.
    pub version: String,
    /// Minimum app version the plugin asks for.
    pub min_app_version: Option<String>,
    /// The manifest description.
    pub description: Option<String>,
    /// The manifest author.
    pub author: Option<String>,
    /// The author's link.
    pub author_url: Option<String>,
    /// Whether the manifest declares desktop only.
    pub is_desktop_only: bool,
}

/// Lists the community plugin manifests in `vault_root`'s plugin directory.
///
/// The list is sorted by display name (case-insensitively) then folder. A
/// missing directory, malformed manifest, or non-directory entry is skipped.
#[must_use]
pub fn list_obsidian_plugin_manifests(vault_root: &Path) -> Vec<ObsidianPluginManifest> {
    let Ok(layout) = VaultLayout::new(vault_root) else {
        return Vec::new();
    };
    let directory = layout.root().join(OBSIDIAN_PLUGINS_DIRECTORY);
    if layout.ensure_inside(&directory).is_err() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut manifests = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if layout.ensure_inside(&path).is_err() {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            continue;
        }
        let Some(folder) = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        let manifest_path = path.join("manifest.json");
        if layout.ensure_inside(&manifest_path).is_err() {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&manifest_path) else {
            continue;
        };
        if metadata.file_type().is_symlink()
            || !metadata.is_file()
            || metadata.len() > MAX_MANIFEST_BYTES
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(Value::Object(object)) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let id = clean_string(object.get("id")).unwrap_or_else(|| folder.clone());
        let name = clean_string(object.get("name")).unwrap_or_else(|| id.clone());
        manifests.push(ObsidianPluginManifest {
            folder,
            id,
            name,
            version: clean_string(object.get("version")).unwrap_or_default(),
            min_app_version: clean_string(object.get("minAppVersion")),
            description: clean_string(object.get("description")),
            author: clean_string(object.get("author")),
            author_url: clean_string(object.get("authorUrl")),
            is_desktop_only: object
                .get("isDesktopOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    manifests.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.folder.cmp(&right.folder))
    });
    manifests
}

/// A non-empty trimmed string field, or `None` when absent or another type.
fn clean_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
#[allow(
    clippy::assert_is_empty,
    clippy::indexing_slicing,
    reason = "tests index the fixtures they construct and assert on short lists"
)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{ObsidianPluginManifest, list_obsidian_plugin_manifests};

    #[test]
    fn lists_sorted_manifests_and_skips_malformed_ones() {
        let vault = TempDir::new().expect("vault");
        let plugins = vault.path().join(".obsidian/plugins");
        fs::create_dir_all(plugins.join("dataview")).expect("dataview");
        fs::write(
            plugins.join("dataview/manifest.json"),
            r#"{
                "id": "dataview",
                "name": "Dataview",
                "version": "0.5.67",
                "minAppVersion": "0.13.11",
                "description": "Complex data views",
                "author": "Michael Brenan",
                "authorUrl": "https://github.com/blacksmithgu",
                "isDesktopOnly": true
            }"#,
        )
        .expect("manifest");
        fs::create_dir_all(plugins.join("calendar")).expect("calendar");
        fs::write(
            plugins.join("calendar/manifest.json"),
            r#"{"id": "calendar", "name": "Calendar", "version": "1.5.10", "isDesktopOnly": false}"#,
        )
        .expect("manifest");
        fs::create_dir_all(plugins.join("minimal")).expect("minimal");
        fs::write(
            plugins.join("minimal/manifest.json"),
            r#"{"name": "  ", "version": 3}"#,
        )
        .expect("manifest");
        fs::create_dir_all(plugins.join("broken")).expect("broken");
        fs::write(plugins.join("broken/manifest.json"), "{").expect("manifest");
        fs::write(plugins.join("notes.txt"), "not a plugin").expect("file");

        let manifests = list_obsidian_plugin_manifests(vault.path());
        assert_eq!(manifests.len(), 3);
        assert_eq!(manifests[0].name, "Calendar");
        assert_eq!(manifests[0].id, "calendar");
        assert_eq!(manifests[0].version, "1.5.10");
        assert_eq!(manifests[0].min_app_version, None);
        assert!(!manifests[0].is_desktop_only);
        assert_eq!(manifests[1].name, "Dataview");
        assert_eq!(
            manifests[1],
            ObsidianPluginManifest {
                folder: "dataview".to_owned(),
                id: "dataview".to_owned(),
                name: "Dataview".to_owned(),
                version: "0.5.67".to_owned(),
                min_app_version: Some("0.13.11".to_owned()),
                description: Some("Complex data views".to_owned()),
                author: Some("Michael Brenan".to_owned()),
                author_url: Some("https://github.com/blacksmithgu".to_owned()),
                is_desktop_only: true,
            }
        );
        assert_eq!(manifests[2].folder, "minimal");
        assert_eq!(manifests[2].id, "minimal");
        assert_eq!(manifests[2].name, "minimal");
        assert!(manifests[2].version.is_empty());
    }

    #[test]
    fn a_vault_without_obsidian_plugins_lists_nothing() {
        let vault = TempDir::new().expect("vault");
        assert!(list_obsidian_plugin_manifests(vault.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_manifests_and_plugin_folders_are_ignored() {
        use std::os::unix::fs::symlink;

        let vault = TempDir::new().expect("vault");
        let outside = TempDir::new().expect("outside");
        let plugins = vault.path().join(".obsidian/plugins");
        fs::create_dir_all(plugins.join("good")).expect("good plugin");
        fs::write(
            plugins.join("good/manifest.json"),
            r#"{"id": "good", "name": "Good"}"#,
        )
        .expect("good manifest");

        let external_folder = outside.path().join("external-plugin");
        fs::create_dir_all(&external_folder).expect("external plugin");
        fs::write(
            external_folder.join("manifest.json"),
            r#"{"id": "external", "name": "External"}"#,
        )
        .expect("external manifest");
        symlink(&external_folder, plugins.join("linked-folder")).expect("folder symlink");

        fs::create_dir_all(plugins.join("linked-manifest")).expect("linked manifest folder");
        let external_manifest = outside.path().join("manifest.json");
        fs::write(&external_manifest, r#"{"id": "linked", "name": "Linked"}"#)
            .expect("external manifest");
        symlink(
            &external_manifest,
            plugins.join("linked-manifest/manifest.json"),
        )
        .expect("manifest symlink");

        let manifests = list_obsidian_plugin_manifests(vault.path());
        assert_eq!(manifests.len(), 1);
        assert_eq!(
            manifests.first().map(|manifest| manifest.folder.as_str()),
            Some("good")
        );
    }
}
