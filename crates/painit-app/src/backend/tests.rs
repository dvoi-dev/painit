use std::fs;
use std::path::Path;

use painit_core::PluginId;
use painit_core::settings::TrashOption;
use painit_plugin_host::{EpochWatchdog, PluginHost, PluginLimits, PluginVault as _};
use painit_ui::backend::{PluginToggle, UiBackend as _};
use tempfile::TempDir;

use super::plugins::FsPluginVault;
use super::{DesktopBackend, delete_trash_option};

fn plugin_backend(workspace: &Path) -> DesktopBackend {
    let host = PluginHost::with_watchdog(EpochWatchdog::Manual).expect("plugin host");
    DesktopBackend::new(host, workspace.join("global-plugins"))
}

#[cfg(unix)]
#[test]
fn vault_recall_and_encryption_flow_through_the_desktop_backend() {
    let workspace = TempDir::new().expect("temporary workspace");
    let config = TempDir::new().expect("config directory");
    let root = workspace.path().join("vault");
    fs::create_dir_all(&root).expect("vault root");
    fs::write(root.join("secret.md"), "classified\n").expect("write note");
    let backend = plugin_backend(workspace.path()).with_config_dir(config.path().to_path_buf());

    backend
        .record_recent_vault(&root)
        .expect("record recent vault");
    assert_eq!(
        backend.recent_vaults(),
        vec![fs::canonicalize(&root).expect("canonical root")]
    );

    let locked = backend
        .encrypt_note(&root, "secret.md")
        .expect("encrypt note");
    assert_eq!(locked, "secret.md.age");
    assert!(!root.join("secret.md").exists());
    assert_eq!(
        backend.list_encrypted_notes(&root).expect("list encrypted"),
        vec!["secret.md.age".to_owned()]
    );

    let restored = backend.decrypt_note(&root, &locked).expect("decrypt note");
    assert_eq!(restored, "secret.md");
    assert_eq!(
        fs::read_to_string(root.join("secret.md")).expect("restored note"),
        "classified\n"
    );
    assert_eq!(
        backend.list_encrypted_notes(&root).expect("list encrypted"),
        Vec::<String>::new()
    );
}

#[test]
fn saving_workspace_state_keeps_a_bookmark_added_on_disk() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    fs::create_dir_all(root.join(".painit")).expect("metadata directory");
    let bookmarks_path = root.join(".painit/bookmarks.json");
    fs::write(
        &bookmarks_path,
        r#"{"items":[{"type":"file","ctime":1,"path":"Alpha.md"}]}"#,
    )
    .expect("write bookmarks");
    let backend = plugin_backend(workspace.path());
    let loaded = backend.load_vault_settings(&root);

    // Another tool adds a bookmark while the vault is open.
    let added = r#"{"items":[{"type":"file","ctime":1,"path":"Alpha.md"},{"type":"file","ctime":9,"path":"Beta.md"}]}"#;
    fs::write(&bookmarks_path, added).expect("write bookmarks");

    // Saving pane state must not write bookmarks.json back from the old copy.
    let mut next = loaded.clone();
    let mut pane_state = painit_core::settings::WorkspaceConfig::default();
    pane_state.set_pane(
        "backlinks",
        painit_core::settings::PaneState {
            show_search: Some(true),
            ..painit_core::settings::PaneState::default()
        },
    );
    next.workspace = Some(pane_state);
    let saved = backend
        .save_vault_settings(&root, &loaded, &next)
        .expect("save settings");

    assert_eq!(
        fs::read_to_string(&bookmarks_path).expect("read bookmarks"),
        added
    );
    assert_eq!(
        saved.bookmarks.items.len(),
        2,
        "the settings kept in memory carry the bookmark added on disk"
    );
}

#[test]
fn update_notes_round_trip_through_the_desktop_backend() {
    let workspace = TempDir::new().expect("temporary workspace");
    let data = TempDir::new().expect("data directory");
    let backend = plugin_backend(workspace.path()).with_data_dir(data.path().to_path_buf());

    assert_eq!(backend.pending_update_notes(), None);
    backend
        .store_update_notes("0.13.0", "## Fixed\n\n- Faster startup.\n")
        .expect("store update notes");
    let notes = backend.pending_update_notes().expect("pending notes");
    assert_eq!(notes.version, "0.13.0");
    assert_eq!(notes.notes, "## Fixed\n\n- Faster startup.\n");
    backend.clear_update_notes();
    assert_eq!(backend.pending_update_notes(), None);
}

/// Puts the theme fixture into `root` with `color` as its background.
fn write_theme_pack(root: &Path, color: &str) {
    painit_platform::VaultLayout::create(root).expect("create vault");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    let directory = root.join(".painit/plugins/nord");
    std::fs::create_dir_all(&directory).expect("plugin directory");
    std::fs::copy(fixture.join("plugin.toml"), directory.join("plugin.toml"))
        .expect("copy manifest");
    std::fs::write(
        directory.join("theme.toml"),
        format!("name = \"Nord\"\n[colors]\nbackground = {color:?}\n"),
    )
    .expect("write theme");
}

#[test]
fn toggling_a_plugin_keeps_entries_that_are_not_installed_here() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    write_theme_pack(&root, "#111111");
    std::fs::write(
        root.join(".painit/community-plugins.json"),
        r#"["com.example.elsewhere"]"#,
    )
    .expect("persisted plugins");
    let backend = plugin_backend(workspace.path());
    let id = PluginId::new("com.example.nord").expect("plugin id");
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable");
    let ids = painit_platform::load_community_plugins(&root)
        .expect("readable")
        .expect("present");
    assert_eq!(
        ids.iter().map(PluginId::as_str).collect::<Vec<_>>(),
        ["com.example.elsewhere", "com.example.nord"]
    );
}

#[test]
fn installs_and_updates_a_plugin_from_a_folder() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    let source = source.to_string_lossy().into_owned();
    let backend = plugin_backend(workspace.path());

    let installed = backend
        .install_plugin(Some(&root), &source, None)
        .expect("install plugin");
    assert_eq!(installed.id.as_str(), "com.example.nord");
    assert_eq!(installed.name, "Nord Theme");
    assert!(!installed.updated);
    let destination = root.join(".painit/plugins/com.example.nord");
    assert!(destination.join("plugin.toml").is_file());
    assert!(destination.join("theme.toml").is_file());

    let wrong = PluginId::new("com.example.other").expect("plugin id");
    let error = backend
        .install_plugin(Some(&root), &source, Some(&wrong))
        .expect_err("wrong expected plugin is rejected");
    assert!(error.to_string().contains("com.example.nord"), "{error}");

    let updated = backend
        .install_plugin(Some(&root), &source, Some(&installed.id))
        .expect("update plugin");
    assert!(updated.updated);
    assert!(destination.join("plugin.toml").is_file());

    let catalog = backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    assert!(
        catalog
            .plugins
            .iter()
            .any(|plugin| plugin.id == installed.id)
    );

    let missing = backend
        .install_plugin(None, &source, None)
        .expect_err("no vault is rejected");
    assert!(missing.to_string().contains("Open a vault"), "{missing}");
}

#[test]
fn installs_a_plugin_from_a_zip_archive_with_one_top_level_folder() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    let mut writer = painit_core::backup::ZipWriter::new(Vec::new());
    for name in ["plugin.toml", "theme.toml"] {
        let bytes = fs::read(fixture.join(name)).expect("fixture file");
        writer
            .add_file(&format!("nord-theme/{name}"), &bytes)
            .expect("add zip entry");
    }
    let archive = workspace.path().join("nord.zip");
    fs::write(&archive, writer.finish().expect("finish zip")).expect("write zip");

    let backend = plugin_backend(workspace.path());
    let installed = backend
        .install_plugin(
            Some(&root),
            archive.to_str().expect("utf8 archive path"),
            None,
        )
        .expect("install plugin from zip");
    assert_eq!(installed.id.as_str(), "com.example.nord");
    assert!(
        root.join(".painit/plugins/com.example.nord/theme.toml")
            .is_file()
    );
}

#[test]
fn installs_a_plugin_from_an_http_url() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    let mut writer = painit_core::backup::ZipWriter::new(Vec::new());
    for name in ["plugin.toml", "theme.toml"] {
        let bytes = fs::read(fixture.join(name)).expect("fixture file");
        writer.add_file(name, &bytes).expect("add zip entry");
    }
    let body = writer.finish().expect("finish zip");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
    let address = listener.local_addr().expect("listener address");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept connection");
        let mut request = [0u8; 1024];
        let _ = stream.read(&mut request);
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(headers.as_bytes());
        let _ = stream.write_all(&body);
        let _ = stream.flush();
    });
    let backend = plugin_backend(workspace.path());
    let url = format!("http://{address}/nord.zip");
    let installed = backend
        .install_plugin(Some(&root), &url, None)
        .expect("install plugin from URL");
    server.join().expect("server thread");
    assert_eq!(installed.id.as_str(), "com.example.nord");
    assert!(
        root.join(".painit/plugins/com.example.nord/theme.toml")
            .is_file()
    );
}

#[test]
fn dev_plugin_auto_enables_and_reloads_changed_wasm_without_new_permission() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let data = workspace.path().join("data");
    let dev_dir = workspace.path().join("dev-sample");
    fs::create_dir_all(&dev_dir).expect("create dev plugin folder");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wasm/sample");
    fs::copy(fixture.join("plugin.toml"), dev_dir.join("plugin.toml")).expect("copy manifest");
    let source = fs::read_to_string(fixture.join("component.wat")).expect("sample source");
    fs::write(
        dev_dir.join("component.wasm"),
        wat::parse_str(&source).expect("sample component"),
    )
    .expect("write component");

    let backend = plugin_backend(workspace.path())
        .with_data_dir(data)
        .with_dev_plugins(vec![dev_dir.clone()]);
    let roots = backend.plugin_roots(Some(&root));
    assert_eq!(roots.first(), Some(&dev_dir));
    let id = PluginId::new("com.example.sample").expect("plugin id");
    let catalog = backend.discover_plugins(Some(&root), &roots);
    let plugin = catalog.plugin(&id).expect("dev plugin discovered");
    assert!(plugin.enabled, "dev plugin is enabled on first discovery");
    assert!(!plugin.needs_permission);
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "transformed"
    );

    let reloaded = source.replace("transformed", "reloaded!!!");
    fs::write(
        dev_dir.join("component.wasm"),
        wat::parse_str(&reloaded).expect("reloaded component"),
    )
    .expect("replace component");
    let catalog = backend.discover_plugins(Some(&root), &roots);
    let plugin = catalog.plugin(&id).expect("dev plugin still discovered");
    assert!(plugin.enabled);
    assert!(!plugin.needs_permission);
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "reloaded!!!",
        "a changed dev plugin reloads automatically"
    );

    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Disable)
        .expect("disable dev plugin");
    let catalog = backend.discover_plugins(Some(&root), &roots);
    let plugin = catalog.plugin(&id).expect("dev plugin still discovered");
    assert!(!plugin.enabled, "disabling a dev plugin sticks");
    assert!(!plugin.needs_permission);
}

#[test]
fn enabled_declarative_plugin_css_styles_are_read() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let directory = root.join(".painit/plugins/styled");
    fs::create_dir_all(&directory).expect("plugin directory");
    fs::write(
        directory.join("plugin.toml"),
        "id = \"com.example.styled\"\nname = \"Styled\"\nversion = \"1.0.0\"\napi_version = 1\ntier = \"declarative\"\nkind = \"theme\"\nentry_point = \"theme.toml\"\nstyles = [\"styles.css\"]\n",
    )
    .expect("manifest");
    fs::write(
        directory.join("theme.toml"),
        "name = \"Styled\"\n[colors]\nbackground = \"#101010\"\n",
    )
    .expect("theme");
    fs::write(
        directory.join("styles.css"),
        ".theme-dark { --background-primary: #101010; }",
    )
    .expect("style");
    let backend = plugin_backend(workspace.path());
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    let id = PluginId::new("com.example.styled").expect("plugin id");
    assert_eq!(
        backend.plugin_css_sheets(),
        [".theme-dark { --background-primary: #101010; }".to_owned()]
    );
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Disable)
        .expect("disable plugin");
    assert_eq!(backend.plugin_css_sheets(), Vec::<String>::new());
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable plugin");
    assert_eq!(
        backend.plugin_css_sheets(),
        [".theme-dark { --background-primary: #101010; }".to_owned()]
    );
}

#[test]
fn a_plugin_with_the_same_id_is_reloaded_for_another_vault() {
    let workspace = TempDir::new().expect("temporary workspace");
    let first = workspace.path().join("first");
    let second = workspace.path().join("second");
    write_theme_pack(&first, "#111111");
    write_theme_pack(&second, "#222222");
    let backend = plugin_backend(workspace.path());
    backend.discover_plugins(Some(&first), &backend.plugin_roots(Some(&first)));
    let catalog = backend.discover_plugins(Some(&second), &backend.plugin_roots(Some(&second)));
    let details = format!("{:?}", catalog.plugins);
    assert!(details.contains("#222222"), "{details}");
    assert!(!details.contains("#111111"), "{details}");
}

#[test]
fn declarative_plugin_reloads_when_its_entry_file_changes() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    write_theme_pack(&root, "#111111");
    let backend = plugin_backend(workspace.path());
    let id = PluginId::new("com.example.nord").expect("plugin id");
    let roots = backend.plugin_roots(Some(&root));
    backend.discover_plugins(Some(&root), &roots);
    assert_eq!(
        backend
            .theme_for(&id)
            .expect("loaded theme")
            .color("background"),
        Some("#111111")
    );

    let entry = root.join(".painit/plugins/nord/theme.toml");
    fs::write(
        &entry,
        "name = \"Nord\"\n[colors]\nbackground = \"#222222\"\n",
    )
    .expect("change theme");
    backend.discover_plugins(Some(&root), &roots);
    assert_eq!(
        backend
            .theme_for(&id)
            .expect("reloaded theme")
            .color("background"),
        Some("#222222"),
        "a changed entry file is reloaded even when the manifest is unchanged"
    );

    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Disable)
        .expect("disable plugin");
    assert!(
        backend.theme_for(&id).is_err(),
        "disabling drops the loaded declarative extension"
    );
    fs::write(
        &entry,
        "name = \"Nord\"\n[colors]\nbackground = \"#333333\"\n",
    )
    .expect("change theme while disabled");
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable plugin");
    assert_eq!(
        backend
            .theme_for(&id)
            .expect("enabled theme")
            .color("background"),
        Some("#333333"),
        "enabling after disable loads the latest entry file"
    );
}

#[test]
fn declarative_plugin_diagnostics_clear_after_a_successful_load() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    let directory = root.join(".painit/plugins/nord");
    fs::create_dir_all(&directory).expect("plugin directory");
    fs::copy(fixture.join("plugin.toml"), directory.join("plugin.toml")).expect("copy manifest");
    let entry = directory.join("theme.toml");
    fs::write(
        &entry,
        "name = \"Nord\"\n[colors]\nbackground = \"not-a-color\"\n",
    )
    .expect("write invalid theme");
    let backend = plugin_backend(workspace.path());
    let id = PluginId::new("com.example.nord").expect("plugin id");
    let roots = backend.plugin_roots(Some(&root));
    let catalog = backend.discover_plugins(Some(&root), &roots);
    let plugin = catalog.plugin(&id).expect("plugin discovered");
    assert!(
        plugin
            .diagnostics
            .iter()
            .any(|message| message.contains("hexadecimal")),
        "{:?}",
        plugin.diagnostics
    );

    fs::write(
        &entry,
        "name = \"Nord\"\n[colors]\nbackground = \"#123456\"\n",
    )
    .expect("write valid theme");
    let catalog = backend.discover_plugins(Some(&root), &roots);
    let plugin = catalog.plugin(&id).expect("plugin discovered");
    assert!(
        plugin.diagnostics.is_empty(),
        "a successful reload clears old load diagnostics: {:?}",
        plugin.diagnostics
    );
    assert!(
        plugin
            .details
            .iter()
            .any(|detail| detail.contains("#123456")),
        "{:?}",
        plugin.details
    );
}

#[test]
fn a_wasm_plugin_transforms_markdown() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    let data = workspace.path().join("data");
    let backend = plugin_backend(workspace.path()).with_data_dir(data);
    write_wasm_plugin(&root);
    let id = PluginId::new("com.example.sample").expect("plugin id");
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable plugin");
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "transformed"
    );
}

#[test]
fn wasm_plugin_writes_land_in_the_real_vault() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    let data = workspace.path().join("data");
    let backend = plugin_backend(workspace.path()).with_data_dir(data);
    write_wasm_plugin(&root);
    let id = PluginId::new("com.example.sample").expect("plugin id");
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable plugin");
    assert_eq!(
        std::fs::read_to_string(root.join("hello.md")).expect("plugin wrote hello.md"),
        "hi"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("data.md")).expect("plugin wrote data.md"),
        "{\"count\":1}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("echo.md")).expect("plugin wrote echo.md"),
        "hi",
        "the plugin should read back the note it wrote in the real vault"
    );
}

#[test]
fn wasm_plugin_uses_the_new_vault_after_switching() {
    let workspace = TempDir::new().expect("temporary workspace");
    let first = workspace.path().join("first");
    let second = workspace.path().join("second");
    let data = workspace.path().join("data");
    write_wasm_plugin(&first);
    write_wasm_plugin(&second);
    let backend = plugin_backend(workspace.path()).with_data_dir(data);
    let id = PluginId::new("com.example.sample").expect("plugin id");

    backend.discover_plugins(Some(&first), &backend.plugin_roots(Some(&first)));
    backend
        .set_plugin_enabled(Some(&first), &id, PluginToggle::Enable)
        .expect("enable plugin");
    assert_eq!(
        std::fs::read_to_string(first.join("hello.md")).expect("first vault write"),
        "hi"
    );

    backend.discover_plugins(Some(&second), &backend.plugin_roots(Some(&second)));
    assert_eq!(
        std::fs::read_to_string(second.join("hello.md")).expect("second vault write"),
        "hi",
        "switching vaults should reload the plugin against the new vault root"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("echo.md")).expect("second vault read-back"),
        "hi"
    );
}

#[test]
fn plugin_writes_fail_when_there_is_no_vault() {
    let workspace = TempDir::new().expect("temporary workspace");
    let backend = plugin_backend(workspace.path());
    for root in [None, Some(workspace.path().join("missing"))] {
        let vault = backend.plugin_vault(root.as_deref());
        assert!(vault.write("Note.md", "lost").is_err(), "{root:?}");
        assert_eq!(vault.read("Note.md"), None);
    }
}

#[test]
fn desktop_plugins_have_no_lifetime_fuel_budget() {
    let limits = super::plugins::desktop_plugin_limits();
    assert_eq!(limits.max_cumulative_fuel, None);
    assert_eq!(limits.fuel, PluginLimits::default().fuel);
    assert_eq!(
        limits.epoch_deadline,
        PluginLimits::default().epoch_deadline
    );
    limits.validate().expect("valid limits");
}

#[test]
fn plugin_vault_adapter_preserves_bytes_and_rejects_internal_paths() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let source = "\u{feff}alpha\r\nbeta\r\n";
    std::fs::write(root.join("Note.md"), source).expect("write seed note");
    let vault = FsPluginVault::new(painit_platform::FsVault::new(&root).expect("vault"));

    assert_eq!(vault.read("Note.md").as_deref(), Some(source));
    assert_eq!(vault.list(), vec!["Note.md".to_owned()]);

    let updated = "\u{feff}alpha\r\nbeta!\r\n";
    vault.write("Note.md", updated).expect("rewrite note");
    assert_eq!(
        std::fs::read_to_string(root.join("Note.md")).expect("read rewritten note"),
        updated
    );

    assert!(vault.write("../escape.md", "x").is_err());
    assert!(vault.write(".painit/internal.md", "x").is_err());
    assert!(vault.read(".painit/internal.md").is_none());
    assert!(vault.write(".hidden/note.md", "x").is_err());
    assert!(vault.write("notes/.draft.md", "x").is_err());
    assert!(vault.write(".obsidian/note.md", "x").is_err());
    std::fs::create_dir_all(root.join(".hidden")).expect("hidden folder");
    std::fs::write(root.join(".hidden/existing.md"), "existing").expect("existing hidden note");
    assert_eq!(
        vault.read(".hidden/existing.md").as_deref(),
        Some("existing")
    );
    assert_eq!(vault.list(), vec!["Note.md".to_owned()]);
    assert!(vault.read("Note.md").is_some());
}

#[test]
fn a_wasm_plugin_renders_fenced_code_blocks() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    let data = workspace.path().join("data");
    let backend = plugin_backend(workspace.path()).with_data_dir(data);
    write_wasm_plugin(&root);
    let id = PluginId::new("com.example.sample").expect("plugin id");
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable plugin");
    let rendered = backend
        .render_code_blocks(
            "```sample\nabc\n```\n\n```other\nraw\n```\n",
            Some("note.md"),
        )
        .expect("render code blocks");
    assert_eq!(rendered.trim_end(), "processed block\n\n```other\nraw\n```");
}

#[test]
fn code_block_renderer_errors_keep_the_source_block() {
    let languages = vec!["note".to_owned()];
    let rendered = super::code_blocks::apply_code_block_renderers(
        "before\n```note\nbody\n```\nafter",
        &languages,
        |language, source| {
            assert_eq!(language, "note");
            assert_eq!(source, "body");
            Err("bad block".to_owned())
        },
    );
    assert!(rendered.starts_with("before\n"), "{rendered}");
    assert!(
        rendered.contains("> **Plugin error:** bad block"),
        "{rendered}"
    );
    assert!(rendered.contains("```note\nbody\n```"), "{rendered}");
    assert!(rendered.ends_with("\nafter"), "{rendered}");
}

#[test]
fn a_keymap_plugin_returns_its_bindings() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/keymap");
    let directory = root.join(".painit/plugins/keymap");
    fs::create_dir_all(&directory).expect("plugin directory");
    for name in ["plugin.toml", "keymap.json"] {
        fs::copy(fixture.join(name), directory.join(name)).expect("copy fixture");
    }
    fs::write(
        root.join(".painit/community-plugins.json"),
        r#"["com.example.keymap"]"#,
    )
    .expect("enable in the vault");
    let backend = plugin_backend(workspace.path());
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    let id = PluginId::new("com.example.keymap").expect("plugin id");
    let bindings = backend.keymap_for(&id).expect("keymap bindings");
    assert_eq!(bindings.len(), 2);
    assert_eq!(
        bindings.first().map(|binding| binding.command.as_str()),
        Some("editor:save")
    );
    assert_eq!(
        bindings.get(1).map(|binding| binding.keys.clone()),
        Some(vec!["<C-t>".to_owned(), "<C-n>".to_owned()])
    );
}

#[test]
fn a_snippet_plugin_returns_its_pack() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/snippets");
    let directory = root.join(".painit/plugins/snippets");
    fs::create_dir_all(&directory).expect("plugin directory");
    for name in ["plugin.toml", "snippets.toml"] {
        fs::copy(fixture.join(name), directory.join(name)).expect("copy fixture");
    }
    fs::write(
        root.join(".painit/community-plugins.json"),
        r#"["com.example.snippets"]"#,
    )
    .expect("enable in the vault");
    let backend = plugin_backend(workspace.path());
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    let id = PluginId::new("com.example.snippets").expect("plugin id");
    let snippets = backend.snippets_for(&id).expect("snippet pack");
    assert_eq!(snippets.len(), 2);
    assert_eq!(snippets.first().map(|s| s.trigger.as_str()), Some(";todo"));
    assert_eq!(snippets.first().map(|s| s.body.as_str()), Some("- [ ] "));
    assert_eq!(
        snippets.get(1).map(|s| s.description.as_deref()),
        Some(Some("Insert the current date"))
    );
}

/// Puts the Wasm fixture into the plugin folder of `root`, which lists it
/// as enabled the way a downloaded vault can.
fn write_wasm_plugin(root: &Path) -> std::path::PathBuf {
    painit_platform::VaultLayout::create(root).expect("create vault");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wasm/sample");
    let directory = root.join(".painit/plugins/sample");
    std::fs::create_dir_all(&directory).expect("plugin directory");
    std::fs::copy(fixture.join("plugin.toml"), directory.join("plugin.toml"))
        .expect("copy manifest");
    let source = std::fs::read(fixture.join("component.wat")).expect("sample source");
    let component = wat::parse_bytes(&source).expect("sample component");
    std::fs::write(directory.join("component.wasm"), component).expect("write component");
    std::fs::write(
        root.join(".painit/community-plugins.json"),
        r#"["com.example.sample"]"#,
    )
    .expect("enable in the vault");
    directory
}

/// Replaces the Wasm program with a different valid component.
fn replace_wasm_program(directory: &Path) {
    let program = directory.join("component.wasm");
    let mut bytes = std::fs::read(&program).expect("program");
    // An empty custom section: still valid, but not the same file.
    bytes.extend_from_slice(&[0, 2, 1, b'x']);
    std::fs::write(&program, bytes).expect("change program");
}

/// Whether the sample plugin runs, and whether it waits for the user.
fn sample_state(backend: &DesktopBackend, root: &Path) -> (bool, bool) {
    let catalog = backend.discover_plugins(Some(root), &backend.plugin_roots(Some(root)));
    let id = PluginId::new("com.example.sample").expect("plugin id");
    let plugin = catalog.plugin(&id).expect("plugin discovered");
    assert_eq!(plugin.enabled, !plugin.commands.is_empty());
    (plugin.enabled, plugin.needs_permission)
}

#[test]
fn a_vault_cannot_start_its_own_plugin() {
    let workspace = TempDir::new().expect("temporary workspace");
    let data = workspace.path().join("data");
    let root = workspace.path().join("vault");
    let directory = write_wasm_plugin(&root);
    let start = || plugin_backend(workspace.path()).with_data_dir(data.clone());
    let id = PluginId::new("com.example.sample").expect("plugin id");

    let backend = start();
    assert_eq!(sample_state(&backend, &root), (false, true));
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("allow");
    assert_eq!(sample_state(&backend, &root), (true, false));
    assert_eq!(sample_state(&start(), &root), (true, false));

    // The same files in another vault are already allowed.
    let copy = workspace.path().join("copy");
    write_wasm_plugin(&copy);
    assert_eq!(sample_state(&start(), &copy), (true, false));

    // A changed manifest or program needs a new permission.
    let manifest = directory.join("plugin.toml");
    let text = std::fs::read_to_string(&manifest).expect("manifest");
    std::fs::write(&manifest, format!("{text}\n# changed\n")).expect("change manifest");
    assert_eq!(sample_state(&start(), &root), (false, true));
    std::fs::write(&manifest, text).expect("restore manifest");
    assert_eq!(sample_state(&start(), &root), (true, false));
    replace_wasm_program(&directory);
    let backend = start();
    assert_eq!(sample_state(&backend, &root), (false, true));

    // Turning a waiting plugin off takes it from the vault's list.
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Disable)
        .expect("turn off");
    assert_eq!(sample_state(&backend, &root), (false, false));
}

#[test]
fn replaced_wasm_plugin_asks_for_permission_again_until_enabled() {
    let workspace = TempDir::new().expect("temporary workspace");
    let data = workspace.path().join("data");
    let root = workspace.path().join("vault");
    let directory = write_wasm_plugin(&root);
    let backend = plugin_backend(workspace.path()).with_data_dir(data);
    let id = PluginId::new("com.example.sample").expect("plugin id");
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable plugin");
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "transformed"
    );

    replace_wasm_program(&directory);
    assert_eq!(
        sample_state(&backend, &root),
        (false, true),
        "a replaced program stops until the user allows the new file"
    );
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "hi",
        "the replaced plugin must not keep running its old code"
    );

    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("allow replacement");
    assert_eq!(sample_state(&backend, &root), (true, false));
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "transformed"
    );
}

#[test]
fn replaced_wasm_plugin_reloads_when_the_new_file_is_already_allowed() {
    let workspace = TempDir::new().expect("temporary workspace");
    let data = workspace.path().join("data");
    let root = workspace.path().join("vault");
    let directory = write_wasm_plugin(&root);
    let backend = plugin_backend(workspace.path()).with_data_dir(data.clone());
    let id = PluginId::new("com.example.sample").expect("plugin id");
    backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable original plugin");
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "transformed"
    );

    let other = workspace.path().join("other");
    let other_directory = write_wasm_plugin(&other);
    replace_wasm_program(&other_directory);
    let other_backend = plugin_backend(workspace.path()).with_data_dir(data);
    other_backend.discover_plugins(Some(&other), &other_backend.plugin_roots(Some(&other)));
    other_backend
        .set_plugin_enabled(Some(&other), &id, PluginToggle::Enable)
        .expect("allow replacement bytes in another vault");

    replace_wasm_program(&directory);
    let catalog = backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    let plugin = catalog.plugin(&id).expect("plugin discovered");
    assert!(
        plugin.enabled && !plugin.needs_permission,
        "an allowed replacement reloads without asking again"
    );
    assert_eq!(
        backend.transform_markdown("hi").expect("transform"),
        "transformed"
    );
}

#[test]
fn unreadable_permissions_allow_nothing() {
    let workspace = TempDir::new().expect("temporary workspace");
    let data = workspace.path().join("data");
    let root = workspace.path().join("vault");
    write_wasm_plugin(&root);
    std::fs::create_dir_all(&data).expect("data directory");
    std::fs::write(data.join(painit_platform::PLUGIN_PERMISSIONS_FILE), "{").expect("damage");
    let backend = plugin_backend(workspace.path()).with_data_dir(data);
    assert_eq!(sample_state(&backend, &root), (false, true));
    let catalog = backend.discover_plugins(Some(&root), &backend.plugin_roots(Some(&root)));
    assert!(
        catalog
            .diagnostics
            .iter()
            .any(|message| message.contains(painit_platform::PLUGIN_PERMISSIONS_FILE))
    );
}

#[test]
fn plugin_enabled_state_persists_across_backend_restarts() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault");

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    let plugin_dir = root.join(".painit/plugins/nord");
    fs::create_dir_all(&plugin_dir).expect("plugin directory");
    fs::copy(fixture.join("plugin.toml"), plugin_dir.join("plugin.toml")).expect("copy manifest");
    fs::copy(fixture.join("theme.toml"), plugin_dir.join("theme.toml")).expect("copy theme");

    let id = PluginId::new("com.example.nord").expect("plugin id");
    let file = root.join(".painit/community-plugins.json");

    let backend = plugin_backend(workspace.path());
    let roots = backend.plugin_roots(Some(&root));
    let catalog = backend.discover_plugins(Some(&root), &roots);
    assert!(
        catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == id)
            .is_some_and(|plugin| plugin.enabled),
        "a declarative theme starts enabled without a persisted file"
    );

    backend
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Disable)
        .expect("disable plugin");
    assert_eq!(
        fs::read_to_string(&file)
            .expect("persisted plugin state")
            .trim(),
        "[]"
    );
    drop(backend);

    let restarted = plugin_backend(workspace.path());
    let catalog = restarted.discover_plugins(Some(&root), &roots);
    assert!(
        !catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == id)
            .expect("plugin discovered")
            .enabled,
        "a disabled plugin stays disabled after restart"
    );

    restarted
        .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
        .expect("enable plugin");
    assert!(
        fs::read_to_string(&file)
            .expect("persisted plugin state")
            .contains("com.example.nord")
    );
    drop(restarted);

    let restarted = plugin_backend(workspace.path());
    let catalog = restarted.discover_plugins(Some(&root), &roots);
    assert!(
        catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == id)
            .expect("plugin discovered")
            .enabled,
        "an enabled plugin is restored after restart"
    );
}

#[test]
fn delete_trash_option_reads_app_json_and_defaults_to_system() {
    let directory = TempDir::new().expect("temporary vault");
    fs::create_dir_all(directory.path().join(".painit")).expect(".painit");
    let path = directory.path().join(".painit/app.json");

    assert_eq!(delete_trash_option(directory.path()), TrashOption::System);

    fs::write(&path, r#"{"trashOption":"local"}"#).expect("write local trash option");
    assert_eq!(delete_trash_option(directory.path()), TrashOption::Local);

    fs::write(&path, r#"{"trashOption":"none"}"#).expect("write none trash option");
    assert_eq!(delete_trash_option(directory.path()), TrashOption::None);

    fs::write(&path, "not json").expect("write broken app json");
    assert_eq!(delete_trash_option(directory.path()), TrashOption::System);
}

#[test]
fn a_recording_owner_survives_being_written() {
    use super::{owner_text, parse_owner};
    use painit_ui::backend::RecordingOwner;

    for folder in [None, Some("media/\"audio\"".to_owned())] {
        let owner = RecordingOwner {
            root: "/vaults/né w".into(),
            note: painit_core::NoteId::new("daily/a.md").expect("id"),
            folder,
        };
        assert_eq!(parse_owner(&owner_text(&owner)), Some(owner));
    }
    assert_eq!(parse_owner("{}"), None);
    assert_eq!(parse_owner("cut o"), None);
}

#[test]
fn a_recording_is_not_written_into_a_vault_that_is_gone() {
    let workspace = tempfile::tempdir().expect("workspace");
    let gone = workspace.path().join("gone");
    let backend = plugin_backend(workspace.path());
    assert!(backend.write_attachment(&gone, "a.wav", b"RIFF").is_err());
    assert!(!gone.exists());
}

#[test]
fn create_vault_initializes_new_root_and_metadata_directories() {
    let directory = TempDir::new().expect("temporary parent");
    let root = directory.path().join("nested/vault");

    DesktopBackend::initialize_vault(&root).expect("create vault");

    assert!(root.is_dir());
    assert!(root.join(".painit").is_dir());
    assert!(root.join(".painit/plugins").is_dir());
}

#[cfg(unix)]
#[test]
fn create_vault_rejects_escaped_metadata_symlink() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary parent");
    let outside = TempDir::new().expect("outside directory");
    let root = directory.path().join("vault");
    fs::create_dir(&root).expect("vault root");
    symlink(outside.path(), root.join(".painit")).expect("escape symlink");

    assert!(DesktopBackend::initialize_vault(&root).is_err());
    assert_eq!(
        fs::read_dir(outside.path())
            .expect("outside directory")
            .count(),
        0
    );
}

#[cfg(unix)]
#[test]
fn plugin_discovery_ignores_a_symlinked_vault_plugin_directory() {
    use std::os::unix::fs::symlink;

    let workspace = TempDir::new().expect("workspace");
    let root = workspace.path().join("vault");
    fs::create_dir_all(root.join(".painit")).expect("metadata directory");
    let outside = TempDir::new().expect("outside directory");
    let plugin = outside.path().join("external");
    fs::create_dir_all(&plugin).expect("external plugin");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    fs::copy(fixture.join("plugin.toml"), plugin.join("plugin.toml")).expect("copy manifest");
    fs::copy(fixture.join("theme.toml"), plugin.join("theme.toml")).expect("copy theme");
    symlink(outside.path(), root.join(".painit/plugins")).expect("plugin directory symlink");

    let backend = plugin_backend(workspace.path());
    let roots = backend.plugin_roots(Some(&root));
    let catalog = backend.discover_plugins(Some(&root), &roots);
    assert!(
        catalog.plugins.is_empty(),
        "a symlinked vault plugin directory must not be discovered"
    );
    assert!(
        !catalog
            .diagnostics
            .iter()
            .any(|message| message.contains("failed to read plugin root")),
        "symlinked plugin roots are skipped silently: {:?}",
        catalog.diagnostics
    );
}

/// A link that stays inside the vault is no path escape, so only the
/// symlink check keeps it out of discovery.
#[cfg(unix)]
#[test]
fn plugin_discovery_ignores_a_vault_plugin_directory_linked_inside_the_vault() {
    use std::os::unix::fs::symlink;

    let workspace = TempDir::new().expect("workspace");
    let root = workspace.path().join("vault");
    fs::create_dir_all(root.join(".painit")).expect("metadata directory");
    let shared = root.join("shared");
    let plugin = shared.join("internal");
    fs::create_dir_all(&plugin).expect("plugin inside the vault");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
    fs::copy(fixture.join("plugin.toml"), plugin.join("plugin.toml")).expect("copy manifest");
    fs::copy(fixture.join("theme.toml"), plugin.join("theme.toml")).expect("copy theme");
    symlink(&shared, root.join(".painit/plugins")).expect("plugin directory symlink");

    let backend = plugin_backend(workspace.path());
    let roots = backend.plugin_roots(Some(&root));
    let catalog = backend.discover_plugins(Some(&root), &roots);
    assert!(
        catalog.plugins.is_empty(),
        "a symlinked vault plugin directory must not be discovered"
    );
}

#[cfg(unix)]
#[test]
fn unreadable_vault_plugin_root_is_reported_in_discovery_diagnostics() {
    use std::os::unix::fs::PermissionsExt as _;

    let workspace = TempDir::new().expect("workspace");
    let root = workspace.path().join("vault");
    painit_platform::VaultLayout::create(&root).expect("create vault layout");
    let metadata_dir = root.join(".painit");
    fs::set_permissions(&metadata_dir, fs::Permissions::from_mode(0o000))
        .expect("lock metadata directory");

    let backend = plugin_backend(workspace.path());
    let roots = backend.plugin_roots(Some(&root));
    let catalog = backend.discover_plugins(Some(&root), &roots);

    fs::set_permissions(&metadata_dir, fs::Permissions::from_mode(0o755))
        .expect("unlock metadata directory");

    assert_eq!(catalog.plugins, []);
    assert!(
        catalog
            .diagnostics
            .iter()
            .any(|message| message.contains("failed to read plugin root")),
        "unreadable plugin root error must surface in diagnostics: {:?}",
        catalog.diagnostics
    );
}

#[test]
fn plugin_mutation_entry_points_wait_for_the_mutation_lock() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let workspace = TempDir::new().expect("workspace");
    let root = workspace.path().join("vault");
    fs::create_dir_all(root.join(".painit")).expect("metadata directory");
    let backend = Arc::new(plugin_backend(workspace.path()));
    let roots = backend.plugin_roots(Some(&root));
    let id = PluginId::new("com.example.missing").expect("plugin id");
    let guard = backend.plugin_mutation();
    let finished: Vec<Arc<AtomicBool>> = (0..4).map(|_| Arc::new(AtomicBool::new(false))).collect();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let mut workers = Vec::new();
    for (index, done) in finished.iter().enumerate() {
        let backend = Arc::clone(&backend);
        let root = root.clone();
        let roots = roots.clone();
        let id = id.clone();
        let finished = Arc::clone(done);
        let started_tx = started_tx.clone();
        workers.push(std::thread::spawn(move || {
            started_tx.send(()).expect("started signal");
            match index {
                0 => {
                    let _ = backend.discover_plugins(Some(&root), &roots);
                }
                1 => {
                    let _ = backend.set_plugin_enabled(Some(&root), &id, PluginToggle::Disable);
                }
                2 => {
                    let _ = backend.install_plugin(Some(&root), "/does/not/exist", None);
                }
                _ => {
                    let _ = backend.toggle_plugin_and_discover(
                        Some(&root),
                        &id,
                        PluginToggle::Disable,
                        &roots,
                    );
                }
            }
            finished.store(true, Ordering::SeqCst);
        }));
    }
    for _ in 0..4 {
        started_rx.recv().expect("worker started");
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        finished.iter().all(|done| !done.load(Ordering::SeqCst)),
        "plugin mutations must wait while the mutation lock is held"
    );
    drop(guard);
    for worker in workers {
        worker.join().expect("worker joined");
    }
    assert!(finished.iter().all(|done| done.load(Ordering::SeqCst)));
}

#[test]
fn keychain_round_trips_and_feeds_plugin_secrets() {
    let workspace = TempDir::new().expect("temporary workspace");
    let config = TempDir::new().expect("config directory");
    let root = workspace.path().join("vault");
    fs::create_dir_all(&root).expect("vault root");
    let backend = plugin_backend(workspace.path()).with_config_dir(config.path().to_path_buf());

    assert!(
        backend
            .load_keychain(&root)
            .expect("load keychain")
            .is_empty()
    );
    let mut keychain = painit_core::Keychain::new();
    keychain.set("API key", "sk-test").expect("valid secret");
    backend
        .save_keychain(&root, &keychain)
        .expect("save keychain");
    assert_eq!(
        backend
            .load_keychain(&root)
            .expect("load keychain")
            .get("API key"),
        Some("sk-test")
    );

    let secrets = backend.plugin_secrets(Some(&root));
    assert_eq!(secrets.read("api key"), Some("sk-test".to_owned()));
    assert_eq!(secrets.read("missing"), None);
    assert_eq!(backend.plugin_secrets(None).read("API key"), None);
    assert!(
        !root.join(".painit").exists(),
        "the keychain must never be written into the vault"
    );
}
