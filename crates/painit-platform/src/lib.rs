//! Operating-system and desktop adapters for `painit`.
//!
//! The crate isolates every platform-specific concern from the domain:
//!
//! - [`PlatformPaths`] resolves XDG, Windows, and macOS application directories.
//! - [`FsVault`] implements crash-safe note persistence and recursive scanning.
//! - [`VaultWatcher`] turns external filesystem changes into debounced,
//!   domain-typed [`painit_core::VaultChange`] events.
//! - [`write_crash_report`] stores local, private crash reports after a panic.
//! - [`DesktopEnvironment`] reports Linux Wayland/X11 session details and
//!   exposes non-GUI folder-picker and clipboard ports.
//!
//! All filesystem APIs are synchronous by design. Call them from a blocking
//! worker, never from a GPUI render callback and never inside an `async fn`.

pub mod audio;
pub mod backup;
pub mod clipboard;
pub mod crash_report;
pub mod desktop_env;
pub mod download;
pub mod encryption;
pub mod error;
pub mod fs_vault;
pub mod git;
pub mod http;
pub mod index_cache;
pub mod keychain;
pub mod obsidian_plugins;
pub mod paths;
pub mod plugin_archive;
pub mod plugin_permissions;
pub mod plugin_watcher;
pub mod recent_vaults;
pub mod recordings;
pub mod recovery;
pub mod spellcheck;
pub mod themes;
pub mod trash;
pub mod update;
pub mod update_notes;
pub mod vault_config;
pub mod vault_export;
pub mod watcher;
pub mod window_state;

pub use audio::{AudioHost, AudioPlaybackStatus, AudioRecording, audio_duration};
pub use backup::{create_backup, restore_backup};
pub use clipboard::{
    ClipboardFormat, parse_uri_list, read_clipboard_files, read_clipboard_html, read_clipboard_text,
};
pub use crash_report::{
    CRASH_REPORT_DIR, CrashReport, MAX_CRASH_REPORTS, list_crash_reports, write_crash_report,
};
pub use desktop_env::{
    Clipboard, DesktopEnvironment, DesktopServices, FolderPicker, SessionType,
    UnavailableClipboard, UnavailableFolderPicker,
};
pub use download::{Download, MAX_ATTACHMENT_BYTES, MAX_CLIP_BYTES, download, fetch_html};
pub use encryption::{
    ENCRYPTED_SUFFIX, KEY_DIRECTORY, decrypt_folder, decrypt_note, encrypt_folder, encrypt_note,
    encrypted_path_for, is_encrypted_path, key_file_path, list_encrypted_notes, vault_recipient,
};
pub use error::PlatformError;
pub use fs_vault::{
    FileDiagnostic, FileDiagnosticKind, FingerprintScan, FsVault, ScanReport, VaultLayout,
    copy_attachment, create_folder, delete_folder, file_times, is_hidden_vault_path,
    is_internal_directory_name, open_in_default_app, read_attachment_text, rename_folder,
    replace_vault_file, show_in_file_manager, vault_entry_exists, write_attachment,
};
pub use git::{
    commit_all as git_commit_all, file_at_revision as git_file_at_revision,
    file_diff as git_file_diff, file_history as git_file_history, init as git_init,
    status as git_status,
};
pub use index_cache::IndexCacheStore;
pub use keychain::{KEYCHAIN_DIRECTORY, keychain_file_path, load_keychain, save_keychain};
pub use obsidian_plugins::{
    OBSIDIAN_PLUGINS_DIRECTORY, ObsidianPluginManifest, list_obsidian_plugin_manifests,
};
pub use paths::PlatformPaths;
pub use plugin_permissions::{
    PLUGIN_PERMISSIONS_FILE, PluginPermission, PluginPermissions, load_plugin_permissions,
    save_plugin_permission,
};
pub use recent_vaults::{
    MAX_RECENT_VAULTS, RECENT_VAULTS_FILE, RecentVaults, load_recent_vaults, open_default_vault,
    record_recent_vault,
};
pub use recovery::{
    RecoverySnapshot, clear_recovery_history, clear_snapshots, delete_snapshot, latest_snapshot_ms,
    list_snapshots, move_snapshots, read_snapshot, save_snapshot,
};
pub use spellcheck::{
    DICTIONARIES_DIRECTORY, MAX_DICTIONARY_BYTES, SpellcheckDictionary,
    default_spellcheck_language, discover_spellcheck_dictionaries, read_spellcheck_dictionary,
};
pub use themes::{
    MAX_SNIPPET_CSS_BYTES, MAX_THEME_CSS_BYTES, SNIPPETS_DIRECTORY, THEME_CSS_FILE,
    THEME_MANIFEST_FILE, THEMES_DIRECTORY, VaultTheme, list_css_snippets, list_vault_themes,
    read_css_snippet, read_vault_theme_css,
};
pub use trash::delete_note;
pub use update::{
    InstallKind, InstalledUpdate, LATEST_RELEASE_URL, RESTART_PARENT_ENV, Release, UpdateCheck,
    UpdateError, check_for_update, install_kind, install_target, install_update, restart_installed,
    wait_for_restart_parent,
};
pub use update_notes::{
    UPDATE_NOTES_FILE, UpdateNotes, clear_update_notes, load_update_notes, save_update_notes,
};
pub use vault_config::{
    VaultConfig, load_app_config, load_community_plugins, load_vault_config, write_app_config,
    write_appearance_config, write_backlink_config, write_bookmarks_config,
    write_changed_vault_config, write_command_palette_config, write_community_plugins,
    write_core_plugins_config, write_daily_notes_config, write_file_recovery_config,
    write_hotkeys_config, write_obsidian_workspace_layout, write_switcher_config,
    write_templates_config, write_types_config, write_vault_config, write_workspace_config,
    write_workspaces_config, write_zk_prefixer_config,
};
pub use vault_export::{read_vault_export_input, write_vault_export};
pub use watcher::{VaultWatcher, WatcherOptions};
pub use window_state::{
    WINDOW_STATE_DIRECTORY, load_window_state, save_window_state, window_state_path,
};
