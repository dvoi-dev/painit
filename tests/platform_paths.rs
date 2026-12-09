//! Integration tests for XDG-first paths and desktop environment adapters.

use painit_core::PlatformPaths as CorePlatformPaths;
use painit_platform::{
    DesktopEnvironment, DesktopServices, PlatformPaths, SessionType, UnavailableClipboard,
    UnavailableFolderPicker, VaultLayout,
};
use tempfile::TempDir;

#[test]
fn paths_resolve_config_cache_data_and_plugins() {
    let paths = PlatformPaths::detect().expect("platform path detection should succeed");

    let config = paths.config_dir().expect("config directory");
    let cache = paths.cache_dir().expect("cache directory");
    let data = paths.data_dir().expect("data directory");
    let plugins = paths.plugins_dir().expect("plugins directory");

    assert!(config.is_absolute());
    assert!(cache.is_absolute());
    assert!(data.is_absolute());
    assert_eq!(plugins, data.join("plugins"));
    assert_eq!(
        CorePlatformPaths::config_dir(&paths).expect("core config"),
        config
    );
    assert_eq!(
        CorePlatformPaths::data_dir(&paths).expect("core data"),
        data
    );
}

#[test]
fn vault_layout_resolves_vault_local_metadata_and_plugins() {
    let directory = TempDir::new().expect("temporary vault");
    let layout = VaultLayout::new(directory.path()).expect("layout should validate");
    let root = layout.root();

    assert_eq!(layout.metadata_dir(), root.join(".painit"));
    assert_eq!(layout.plugins_dir(), root.join(".painit/plugins"));
}

#[test]
fn explicit_sessions_report_linux_desktop_state() {
    let wayland = DesktopEnvironment::with_session(SessionType::Wayland);
    assert!(wayland.is_wayland());
    assert!(!wayland.is_x11());
    assert!(wayland.is_linux_desktop());
    assert_eq!(wayland.session().label(), "Wayland");

    let x11 = DesktopEnvironment::with_session(SessionType::X11);
    assert!(x11.is_x11());
    assert!(x11.is_linux_desktop());

    let unknown = DesktopEnvironment::with_session(SessionType::Unknown);
    assert!(!unknown.is_linux_desktop());
    assert_eq!(unknown.session().label(), "unknown");
}

#[test]
fn headless_desktop_services_return_typed_unsupported_errors() {
    let services = DesktopServices::headless();
    assert!(services.select_folder().is_err());
    assert!(services.clipboard_text().is_err());
    assert!(services.set_clipboard_text("text").is_err());
    assert_eq!(
        services.folder_picker().pick_folder(),
        Err(painit_platform::PlatformError::UnsupportedDesktopFeature {
            feature: "native folder picker",
        })
    );
    assert_eq!(
        services.clipboard().read_text(),
        Err(painit_platform::PlatformError::UnsupportedDesktopFeature {
            feature: "system clipboard",
        })
    );
}

#[test]
fn unavailable_adapters_are_exported_for_composition_roots() {
    use painit_platform::{Clipboard, FolderPicker};

    assert!(UnavailableFolderPicker.pick_folder().is_err());
    assert!(UnavailableClipboard.read_text().is_err());
    assert!(UnavailableClipboard.write_text("text").is_err());
}
