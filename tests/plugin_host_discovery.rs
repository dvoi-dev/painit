//! Integration tests for plugin discovery and manifest confinement.

#![allow(
    clippy::assert_is_empty,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "integration test helpers panic on invalid fixtures by design"
)]

use std::fs;
use std::path::{Path, PathBuf};

use painit_plugin_host::{PluginHostError, PluginTier, discover, load_descriptor};
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
}

#[test]
fn discovery_returns_valid_plugins_and_reports_broken_ones() {
    let report = discover(&[fixture_root()]);

    let ids: Vec<&str> = report
        .plugins()
        .iter()
        .map(|plugin| plugin.id().as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "com.example.keymap",
            "com.example.nord",
            "com.example.snippets"
        ]
    );
    assert!(
        report
            .plugins()
            .iter()
            .all(|plugin| plugin.tier() == PluginTier::Declarative)
    );

    assert_eq!(report.diagnostics().len(), 1);
    assert!(
        report.diagnostics()[0]
            .message
            .contains("escapes its plugin directory")
    );
}

#[test]
fn missing_plugin_root_is_not_an_error() {
    let directory = TempDir::new().expect("temporary directory");
    let missing = directory.path().join("does-not-exist");

    let report = discover(&[missing]);

    assert!(report.is_empty());
    assert!(report.diagnostics().is_empty());
}

#[test]
fn oversized_manifest_is_rejected_before_parsing() {
    let directory = TempDir::new().expect("temporary directory");
    let plugin = directory.path().join("huge");
    fs::create_dir(&plugin).expect("plugin directory");
    let manifest = plugin.join("plugin.toml");
    fs::write(&manifest, "#".repeat(70 * 1024)).expect("oversized manifest");

    assert!(matches!(
        load_descriptor(&manifest),
        Err(PluginHostError::FileTooLarge { .. })
    ));
}

#[cfg(unix)]
#[test]
fn discovery_does_not_follow_symlinked_plugin_directories() {
    use std::os::unix::fs::symlink;

    let root = TempDir::new().expect("temporary root");
    let outside = TempDir::new().expect("outside directory");
    let plugin = outside.path().join("linked");
    fs::create_dir(&plugin).expect("outside plugin");
    fs::write(
        plugin.join("plugin.toml"),
        "id = \"com.example.linked\"\nname = \"Linked\"\nversion = \"0.1.0\"\napi_version = 1\ntier = \"declarative\"\nkind = \"theme\"\nentry_point = \"theme.toml\"\n",
    )
    .expect("manifest");
    fs::write(plugin.join("theme.toml"), "name = \"x\"\n[colors]\n").expect("theme");
    symlink(&plugin, root.path().join("linked")).expect("plugin symlink");

    let report = discover(&[root.path().to_path_buf()]);
    assert!(
        report.is_empty(),
        "symlinked plugin directories are ignored"
    );
}

#[test]
fn duplicate_plugin_ids_keep_the_first_discovery() {
    let directory = TempDir::new().expect("temporary root");
    write_declarative_plugin(&directory.path().join("a"), "com.example.duplicate");
    write_declarative_plugin(&directory.path().join("b"), "com.example.duplicate");

    let report = discover(&[directory.path().to_path_buf()]);

    assert_eq!(report.plugins().len(), 1);
    assert!(
        report.plugins()[0].directory().ends_with("a"),
        "the lexicographically first directory should win"
    );
    assert_eq!(report.diagnostics().len(), 1);
    assert!(
        report.diagnostics()[0]
            .message
            .contains("duplicate plugin identifier")
    );
}

#[test]
fn single_plugin_directory_can_be_used_as_a_root() {
    let descriptor = load_descriptor(&fixture_root().join("theme/plugin.toml"))
        .expect("theme manifest should validate");

    let report = discover(&[descriptor.directory().to_path_buf()]);

    assert_eq!(report.plugins().len(), 1);
    assert_eq!(report.plugins()[0].id().as_str(), "com.example.nord");
}

fn write_declarative_plugin(directory: &Path, id: &str) {
    fs::create_dir_all(directory).expect("plugin directory should be created");
    fs::write(
        directory.join("plugin.toml"),
        format!(
            r#"
id = "{id}"
name = "Duplicate"
version = "1.0.0"
api_version = 1
tier = "declarative"
kind = "theme"
entry_point = "theme.toml"
capabilities = []
"#
        ),
    )
    .expect("manifest should write");
    fs::write(
        directory.join("theme.toml"),
        "name = \"Duplicate\"\n[colors]\nbackground = \"#000000\"\n",
    )
    .expect("theme should write");
}
