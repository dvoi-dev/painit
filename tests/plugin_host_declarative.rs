//! Integration tests for Tier 1 declarative extension loading.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "integration test helpers panic on invalid fixtures by design"
)]

use std::fs;
use std::path::{Path, PathBuf};

use painit_core::PluginContractError;
use painit_plugin_host::{
    DeclarativeExtension, PluginHost, PluginHostError, PluginTier, load_descriptor,
};
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
}

#[test]
fn theme_toml_loads_into_typed_tokens() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let descriptor = load_descriptor(&fixture_root().join("theme/plugin.toml"))
        .expect("theme manifest should validate");

    assert_eq!(descriptor.tier(), PluginTier::Declarative);
    let extension = host
        .load_declarative(&descriptor)
        .expect("theme should load");

    let DeclarativeExtension::Theme(theme) = extension else {
        panic!("expected a theme extension");
    };
    assert_eq!(theme.name, "Nord");
    assert_eq!(
        theme.colors.get("background").map(String::as_str),
        Some("#2e3440")
    );
    assert_eq!(
        theme.colors.get("accent").map(String::as_str),
        Some("#88c0d0")
    );
}

#[test]
fn keymap_json_loads_into_typed_bindings() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let descriptor = load_descriptor(&fixture_root().join("keymap/plugin.toml"))
        .expect("keymap manifest should validate");

    let extension = host
        .load_declarative(&descriptor)
        .expect("keymap should load");

    let DeclarativeExtension::Keymap(keymap) = extension else {
        panic!("expected a keymap extension");
    };
    assert_eq!(keymap.bindings.len(), 2);
    assert_eq!(keymap.bindings[0].command.as_str(), "editor:save");
    assert_eq!(keymap.bindings[0].keys, ["<C-s>"]);
    assert_eq!(keymap.bindings[1].keys, ["<C-t>", "<C-n>"]);
}

fn write_keymap_plugin(dir: &Path, capabilities: &str, command: &str) {
    fs::create_dir(dir).expect("plugin directory");
    fs::write(
        dir.join("plugin.toml"),
        format!(
            "id = \"com.example.keymap\"\nname = \"Keymap\"\nversion = \"1.0.0\"\napi_version = 1\ntier = \"declarative\"\nkind = \"keymap\"\nentry_point = \"keymap.json\"\ncapabilities = [{capabilities}]\n"
        ),
    )
    .expect("manifest");
    fs::write(
        dir.join("keymap.json"),
        format!("{{\"bindings\":[{{\"command\":\"{command}\",\"keys\":[\"<C-s>\"]}}]}}"),
    )
    .expect("keymap");
}

#[test]
fn keymaps_require_the_override_capability() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let directory = TempDir::new().expect("temporary directory");
    let plugin = directory.path().join("keymap");
    write_keymap_plugin(&plugin, "\"commands:register\"", "editor:save");
    let descriptor = load_descriptor(&plugin.join("plugin.toml")).expect("manifest");
    let error = host
        .load_declarative(&descriptor)
        .expect_err("missing keymap:override must fail");
    assert!(matches!(error, PluginHostError::InvalidDeclarative { .. }));
}

#[test]
fn keymaps_reject_commands_outside_the_bindable_list() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let directory = TempDir::new().expect("temporary directory");
    let plugin = directory.path().join("keymap");
    write_keymap_plugin(
        &plugin,
        "\"commands:register\", \"keymap:override\"",
        "other:takeover",
    );
    let descriptor = load_descriptor(&plugin.join("plugin.toml")).expect("manifest");
    let error = host
        .load_declarative(&descriptor)
        .expect_err("foreign command must fail");
    assert!(matches!(error, PluginHostError::InvalidDeclarative { .. }));
}

#[test]
fn snippets_toml_loads_into_typed_pack() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let descriptor = load_descriptor(&fixture_root().join("snippets/plugin.toml"))
        .expect("snippets manifest should validate");

    let extension = host
        .load_declarative(&descriptor)
        .expect("snippets should load");

    let DeclarativeExtension::Snippets(pack) = extension else {
        panic!("expected a snippet pack");
    };
    assert_eq!(pack.snippets.len(), 2);
    assert_eq!(pack.snippets[0].trigger, ";todo");
    assert_eq!(pack.snippets[1].body, "{{date}}");
}

#[test]
fn invalid_theme_color_is_rejected() {
    let directory = TempDir::new().expect("temporary plugin directory");
    fs::write(
        directory.path().join("plugin.toml"),
        r#"
id = "com.example.invalid-theme"
name = "Invalid Theme"
version = "1.0.0"
api_version = 1
tier = "declarative"
kind = "theme"
entry_point = "theme.toml"
capabilities = []
"#,
    )
    .expect("manifest should write");
    fs::write(
        directory.path().join("theme.toml"),
        r#"
name = "Invalid"
[colors]
background = "not-a-color"
"#,
    )
    .expect("theme should write");

    let host = PluginHost::new().expect("plugin host should initialize");
    let descriptor =
        load_descriptor(&directory.path().join("plugin.toml")).expect("manifest should parse");
    let error = host
        .load_declarative(&descriptor)
        .expect_err("invalid color must be rejected");

    assert!(matches!(error, PluginHostError::InvalidDeclarative { .. }));
}

#[test]
fn parent_directory_entry_point_is_rejected() {
    let directory = TempDir::new().expect("temporary plugin directory");
    fs::write(
        directory.path().join("plugin.toml"),
        r#"
id = "com.example.escape"
name = "Escape"
version = "1.0.0"
api_version = 1
tier = "declarative"
kind = "theme"
entry_point = "../theme.toml"
capabilities = []
"#,
    )
    .expect("manifest should write");

    let error = load_descriptor(&directory.path().join("plugin.toml"))
        .expect_err("escaping entry point must be rejected");

    assert!(matches!(error, PluginHostError::EntryPointEscape { .. }));
}

#[test]
fn duplicate_snippet_triggers_are_rejected() {
    let directory = TempDir::new().expect("temporary plugin directory");
    fs::write(
        directory.path().join("plugin.toml"),
        r#"
id = "com.example.duplicate-snippets"
name = "Duplicate Snippets"
version = "1.0.0"
api_version = 1
tier = "declarative"
kind = "snippets"
entry_point = "snippets.toml"
capabilities = []
"#,
    )
    .expect("manifest should write");
    fs::write(
        directory.path().join("snippets.toml"),
        r#"
[[snippets]]
trigger = ";todo"
body = "- [ ] "

[[snippets]]
trigger = ";todo"
body = "- [x] "
"#,
    )
    .expect("snippets should write");

    let host = PluginHost::new().expect("plugin host should initialize");
    let descriptor =
        load_descriptor(&directory.path().join("plugin.toml")).expect("manifest should parse");
    let error = host
        .load_declarative(&descriptor)
        .expect_err("duplicate triggers must be rejected");

    assert!(matches!(error, PluginHostError::InvalidDeclarative { .. }));
}

#[test]
fn manifest_contract_errors_are_typed() {
    let directory = TempDir::new().expect("temporary plugin directory");
    fs::write(
        directory.path().join("plugin.toml"),
        r#"
id = "com.example.bad-version"
name = "Bad Version"
version = "one"
api_version = 1
tier = "declarative"
kind = "theme"
entry_point = "theme.toml"
capabilities = []
"#,
    )
    .expect("manifest should write");
    fs::write(
        directory.path().join("theme.toml"),
        "name = \"x\"\n[colors]\na = \"#fff\"\n",
    )
    .expect("theme should write");

    let error = load_descriptor(&directory.path().join("plugin.toml"))
        .expect_err("malformed version must be rejected");

    assert!(matches!(
        error,
        PluginHostError::Contract(PluginContractError::InvalidVersion(_))
    ));
}

#[test]
fn overlong_plugin_identifiers_are_rejected() {
    let directory = TempDir::new().expect("temporary plugin directory");
    let id = "a".repeat(129);
    fs::write(
        directory.path().join("plugin.toml"),
        format!(
            r#"
id = "{id}"
name = "Long Id"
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
        directory.path().join("theme.toml"),
        "name = \"x\"\n[colors]\na = \"#fff\"\n",
    )
    .expect("theme should write");

    let error = load_descriptor(&directory.path().join("plugin.toml"))
        .expect_err("overlong identifier must be rejected");

    assert!(matches!(
        error,
        PluginHostError::InvalidManifest { field: "id", .. }
    ));
}

#[test]
fn the_example_snippets_plugin_loads() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugins/journal-snippets/plugin.toml");
    let descriptor = load_descriptor(&path).expect("example manifest should validate");
    let extension = host
        .load_declarative(&descriptor)
        .expect("example snippet pack should load");
    let DeclarativeExtension::Snippets(pack) = extension else {
        panic!("expected a snippets extension");
    };
    assert_eq!(pack.snippets.len(), 3);
    assert_eq!(pack.snippets[0].trigger, ";todo");
}
