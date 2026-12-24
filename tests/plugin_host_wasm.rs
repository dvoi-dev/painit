//! End-to-end tests for the sandboxed WebAssembly plugin runtime.

#![allow(
    clippy::assert_is_empty,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration test helpers panic on invalid fixtures by design"
)]

use std::fs;
use std::path::{Path, PathBuf};

use painit_core::{
    Capability, CapabilityGrant, CapabilitySet, CommandId, DeclarativeUiNode, LifecycleEvent,
    NoteId, TextRole, UiEvent,
};
use painit_plugin_host::{
    EpochWatchdog, LogLevel, PluginHost, PluginHostError, PluginLimits, PluginStatus, WasmPlugin,
    load_descriptor,
};
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wasm/sample")
}

fn sample_plugin() -> (TempDir, painit_plugin_host::PluginDescriptor) {
    let directory = TempDir::new().expect("temporary plugin directory");
    let manifest = fs::read_to_string(fixture_root().join("plugin.toml"))
        .expect("sample manifest should be readable");
    fs::write(directory.path().join("plugin.toml"), manifest).expect("manifest should write");

    let source = fs::read_to_string(fixture_root().join("component.wat"))
        .expect("sample WAT should be readable");
    let wasm = wat::parse_str(&source).expect("sample component should compile");
    fs::write(directory.path().join("component.wasm"), wasm).expect("component should write");

    let descriptor = load_descriptor(&directory.path().join("plugin.toml"))
        .expect("sample manifest should validate");
    (directory, descriptor)
}

fn sample_capabilities() -> CapabilitySet {
    CapabilitySet::new(
        Capability::ALL
            .into_iter()
            .filter(|capability| *capability != Capability::KeymapOverride),
    )
}

fn grant(
    descriptor: &painit_plugin_host::PluginDescriptor,
    capabilities: CapabilitySet,
) -> CapabilityGrant {
    CapabilityGrant::new(descriptor.id().clone(), capabilities)
}

fn load_plugin(
    host: &PluginHost,
    descriptor: &painit_plugin_host::PluginDescriptor,
    capabilities: CapabilitySet,
    limits: PluginLimits,
) -> WasmPlugin {
    host.load_wasm(descriptor, grant(descriptor, capabilities), limits)
        .expect("sample plugin should instantiate")
}

#[test]
fn sample_plugin_registers_commands_renders_panels_and_handles_hooks() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let mut plugin = load_plugin(
        &host,
        &descriptor,
        sample_capabilities(),
        PluginLimits::default(),
    );

    plugin.init().expect("init should succeed");
    assert_eq!(plugin.status(), &PluginStatus::Active);

    let logs = plugin.logs();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].level, LogLevel::Info);
    assert_eq!(logs[0].message, "ready");

    let commands: Vec<_> = plugin.commands().collect();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].id.as_str(), "com.example.sample:greet");
    assert_eq!(commands[0].title, "Greeting");
    assert_eq!(commands[0].plugin, *descriptor.id());

    assert_eq!(
        plugin.notes().get("hello.md").map(String::as_str),
        Some("hi")
    );
    assert_eq!(
        plugin.notes().get("echo.md").map(String::as_str),
        Some("hi"),
        "read-note should return the note written just before it"
    );

    let panel = plugin.render_panel().expect("panel should render");
    assert_eq!(panel.id, "panel");
    assert_eq!(panel.title, "Sample");
    let DeclarativeUiNode::Stack { children, .. } = &panel.root else {
        panic!("panel root should be a stack");
    };
    assert_eq!(children.len(), 2);
    assert!(matches!(
        &children[0],
        DeclarativeUiNode::Text {
            text,
            role: TextRole::Body
        } if text == "Hello"
    ));
    assert!(matches!(
        &children[1],
        DeclarativeUiNode::Button { label, action, .. }
            if label == "Run" && action.as_str() == "com.example.sample:greet"
    ));

    let event = UiEvent::ButtonPressed {
        action: CommandId::new("com.example.sample:greet").expect("valid command id"),
    };
    plugin
        .dispatch_ui_event(&event)
        .expect("UI event should dispatch");

    plugin
        .run_command("com.example.sample:greet")
        .expect("command should execute");
    assert_eq!(
        plugin
            .transform_markdown("# hello")
            .expect("markdown hook should run"),
        "transformed"
    );
    plugin
        .on_lifecycle(&LifecycleEvent::IndexUpdated { note_count: 1 })
        .expect("lifecycle hook should run");
    assert!(plugin.diagnostics().is_empty());
}

#[test]
fn sample_plugin_saves_and_loads_its_data_json() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (directory, descriptor) = sample_plugin();
    let mut plugin = load_plugin(
        &host,
        &descriptor,
        sample_capabilities(),
        PluginLimits::default(),
    );

    plugin.init().expect("init should succeed");
    assert_eq!(
        fs::read_to_string(directory.path().join("data.json")).expect("data file should exist"),
        "{\"count\":1}"
    );
    assert_eq!(
        plugin.notes().get("data.md").map(String::as_str),
        Some("{\"count\":1}"),
        "the plugin should read back the JSON it saved"
    );
    assert_eq!(plugin.notices(), ["data ready"]);
}

#[test]
fn sample_plugin_reports_command_checks() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let mut plugin = load_plugin(
        &host,
        &descriptor,
        sample_capabilities(),
        PluginLimits::default(),
    );

    plugin.init().expect("init should succeed");
    assert!(
        plugin
            .check_command("com.example.sample:greet", Some("notes/plan.md"))
            .expect("greet check should run")
    );
    assert!(
        !plugin
            .check_command("com.example.sample:off", None)
            .expect("off check should run")
    );
}

#[test]
fn sample_plugin_renders_code_blocks() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let mut plugin = load_plugin(
        &host,
        &descriptor,
        sample_capabilities(),
        PluginLimits::default(),
    );

    plugin.init().expect("init should succeed");
    assert_eq!(
        plugin.code_block_languages().expect("languages"),
        ["sample"]
    );
    assert_eq!(
        plugin
            .process_code_block("sample", "abc", "note.md")
            .expect("process"),
        Ok("processed block".to_owned())
    );
}

#[test]
fn unapproved_vault_write_is_denied_and_quarantines_the_plugin() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let capabilities = CapabilitySet::new([
        Capability::VaultRead,
        Capability::CommandsRegister,
        Capability::UiPanel,
        Capability::MarkdownTransform,
        Capability::IndexQuery,
    ]);
    let mut plugin = load_plugin(&host, &descriptor, capabilities, PluginLimits::default());

    let error = plugin.init().expect_err("write must be denied");
    assert!(matches!(
        error,
        PluginHostError::CapabilityDenied {
            capability: Capability::VaultWrite,
            ..
        }
    ));
    assert!(!plugin.status().is_active());
    assert!(matches!(
        plugin.render_panel(),
        Err(PluginHostError::Quarantined { .. })
    ));
}

#[test]
fn host_side_capability_check_does_not_invoke_the_plugin() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let capabilities = CapabilitySet::new([
        Capability::VaultRead,
        Capability::VaultWrite,
        Capability::CommandsRegister,
        Capability::MarkdownTransform,
        Capability::IndexQuery,
    ]);
    let mut plugin = load_plugin(&host, &descriptor, capabilities, PluginLimits::default());

    plugin.init().expect("init should succeed");
    let error = plugin
        .render_panel()
        .expect_err("panel capability is missing");
    assert!(matches!(
        error,
        PluginHostError::CapabilityDenied {
            capability: Capability::UiPanel,
            ..
        }
    ));
    assert!(plugin.status().is_active());
}

#[test]
fn plugin_trap_is_isolated_and_quarantined() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let mut plugin = load_plugin(
        &host,
        &descriptor,
        sample_capabilities(),
        PluginLimits::default(),
    );

    let error = plugin
        .run_command("com.example.sample:trap")
        .expect_err("the trap command must fault");
    assert!(matches!(error, PluginHostError::Trap { .. }));
    assert!(!plugin.status().is_active());
    assert!(matches!(
        plugin.init(),
        Err(PluginHostError::Quarantined { .. })
    ));
}

#[test]
fn fuel_exhaustion_is_isolated_and_quarantined() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let limits = PluginLimits {
        fuel: 100_000,
        ..PluginLimits::default()
    };
    let mut plugin = load_plugin(&host, &descriptor, sample_capabilities(), limits);

    let error = plugin
        .run_command("com.example.sample:spin")
        .expect_err("the spin command must exhaust its fuel");
    assert!(matches!(error, PluginHostError::FuelExhausted { .. }));
    assert!(!plugin.status().is_active());
}

#[test]
fn capability_grant_must_match_the_plugin() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let other_id = painit_core::PluginId::new("com.example.other").expect("valid id");
    let grant = CapabilityGrant::new(other_id, sample_capabilities());

    let error = host
        .load_wasm(&descriptor, grant, PluginLimits::default())
        .expect_err("mismatched grant must be rejected");

    assert!(matches!(error, PluginHostError::InvalidManifest { .. }));
}

#[test]
fn capability_grant_may_not_exceed_manifest_requests() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (directory, _descriptor) = sample_plugin();
    fs::write(
        directory.path().join("plugin.toml"),
        r#"
id = "com.example.sample"
name = "Sample Plugin"
version = "1.0.0"
api_version = 1
tier = "wasm"
entry_point = "component.wasm"
capabilities = ["vault:read"]
"#,
    )
    .expect("restricted manifest should write");
    let descriptor = load_descriptor(&directory.path().join("plugin.toml"))
        .expect("restricted manifest should validate");
    let capabilities = CapabilitySet::new([Capability::VaultRead, Capability::VaultWrite]);

    let error = host
        .load_wasm(
            &descriptor,
            grant(&descriptor, capabilities),
            PluginLimits::default(),
        )
        .expect_err("over-granting must be rejected");

    assert!(matches!(
        error,
        PluginHostError::InvalidManifest {
            field: "capabilities",
            ..
        }
    ));
}

#[test]
fn note_lifecycle_events_require_vault_read() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let capabilities = CapabilitySet::new(Capability::ALL.into_iter().filter(|capability| {
        !matches!(
            capability,
            Capability::VaultRead | Capability::KeymapOverride
        )
    }));
    let mut plugin = load_plugin(&host, &descriptor, capabilities, PluginLimits::default());
    let event = LifecycleEvent::NoteClosed {
        note: NoteId::new("note").expect("valid note id"),
    };

    let error = plugin
        .on_lifecycle(&event)
        .expect_err("note lifecycle events must require vault:read");

    assert!(matches!(
        error,
        PluginHostError::CapabilityDenied {
            capability: Capability::VaultRead,
            ..
        }
    ));
    assert!(plugin.status().is_active());
}

#[test]
fn epoch_deadline_interrupts_runaway_plugin() {
    struct StopOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    let host =
        PluginHost::with_watchdog(EpochWatchdog::Manual).expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let engine = host.engine().clone();
    let limits = PluginLimits {
        fuel: 5_000_000_000,
        epoch_deadline: 1,
        ..PluginLimits::default()
    };
    let mut plugin = load_plugin(&host, &descriptor, sample_capabilities(), limits);

    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_guard = StopOnDrop(std::sync::Arc::clone(&stop));
    let watchdog_stop = std::sync::Arc::clone(&stop);
    let watchdog = std::thread::spawn(move || {
        while !watchdog_stop.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(5));
            engine.increment_epoch();
        }
    });
    let result = plugin.run_command("com.example.sample:spin");
    drop(stop_guard);
    watchdog.join().expect("watchdog thread should join");
    let error = result.expect_err("the spin command must be interrupted");

    assert!(matches!(error, PluginHostError::EpochTimeout { .. }));
    assert!(!plugin.status().is_active());
}

#[test]
fn default_epoch_watchdog_interrupts_runaway_plugin() {
    let host = PluginHost::new().expect("plugin host should initialize");
    let (_directory, descriptor) = sample_plugin();
    let limits = PluginLimits {
        fuel: 5_000_000_000,
        // One tick can already pass while a busy machine loads the plugin.
        epoch_deadline: 5,
        ..PluginLimits::default()
    };
    let mut plugin = load_plugin(&host, &descriptor, sample_capabilities(), limits);

    let error = plugin
        .run_command("com.example.sample:spin")
        .expect_err("the spin command must be interrupted");
    assert!(
        matches!(
            error,
            PluginHostError::EpochTimeout { .. } | PluginHostError::FuelExhausted { .. }
        ),
        "unexpected error: {error:?}"
    );
    assert!(!plugin.status().is_active());
}
