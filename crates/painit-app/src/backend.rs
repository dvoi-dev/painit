//! Privileged desktop backend used by the GPUI presentation layer.
#![allow(
    clippy::redundant_pub_crate,
    clippy::significant_drop_tightening,
    clippy::too_many_lines,
    reason = "backend helpers are crate-internal to the desktop binary; disk I/O and Wasm calls run outside the runtime lock, and brief in-memory summary reads intentionally keep the catalog consistent"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use painit_core::PlatformPaths as _;
use painit_core::git::{FileDiff, GitCommit, GitStatus};
use painit_core::spellcheck::{DictionaryFiles, DictionaryInfo};
use painit_core::{
    CapabilityGrant, CommandId, ContentDigest, FileFingerprint, IndexCacheSnapshot, Keychain,
    NoteContent, NoteFileMetadata, NotePath, PluginId, UiEvent, UiPanel, VaultError,
    VaultWindowState,
};
use painit_platform::{
    FsVault, IndexCacheStore, PlatformError, PluginPermission, PluginPermissions, VaultLayout,
    VaultWatcher, WatcherOptions,
};
use painit_plugin_host::{
    DeclarativeExtension, DeclarativeKind, PluginDescriptor, PluginHost, PluginHostError,
    PluginLimits, PluginSecrets, PluginTier as HostTier, PluginVault, PluginVaultError,
    WasmPackage, WasmPlugin,
};
use painit_ui::backend::{
    AppUpdateInfo, AppUpdateInstalled, AudioPlaybackStatus as UiAudioPlaybackStatus,
    AudioRecording, BackendError, ChangeFeed, DownloadedFile, ObsidianPluginManifest,
    PluginCatalog, PluginChangeFeed, PluginCommand, PluginInstall, PluginKeyBinding, PluginSnippet,
    PluginSummary, PluginTier, PluginToggle, RecordingOwner, RecoverySnapshot, ThemeDefinition,
    UiBackend, UpdateNotes as UiUpdateNotes, VaultFingerprintScan, VaultScan, VaultSettings,
    VaultTheme,
};

use painit_core::ports::{VaultScanner, VaultStorage};

mod code_blocks;
mod errors;
mod feed;
mod plugins;

#[cfg(test)]
mod tests;

use code_blocks::apply_code_block_renderers;
use errors::{delete_trash_option, platform_error, update_error};
use feed::{PluginWatcherFeed, WatcherFeed};
use plugins::PluginRuntime;
pub(crate) use plugins::global_plugin_root;
pub(crate) use plugins::install_plugin_source;

/// Presents the platform's configuration as the UI's settings value.
fn vault_settings_from_config(config: painit_platform::VaultConfig) -> VaultSettings {
    VaultSettings {
        app: config.app,
        appearance: config.appearance,
        hotkeys: config.hotkeys,
        core_plugins: config.core_plugins,
        bookmarks: config.bookmarks,
        daily_notes: config.daily_notes,
        zk_prefixer: config.zk_prefixer,
        file_recovery: config.file_recovery,
        workspaces: config.workspaces,
        templates: config.templates,
        backlink: config.backlink,
        workspace: config.workspace,
        command_palette: config.command_palette,
        switcher: config.switcher,
        types: config.types,
        callouts: config.callouts,
        diagnostics: config.diagnostics,
    }
}

/// Presents the UI's settings value as the platform's configuration.
///
/// Diagnostics describe a read, so they are not part of the configuration.
fn vault_config_from_settings(settings: &VaultSettings) -> painit_platform::VaultConfig {
    painit_platform::VaultConfig {
        app: settings.app.clone(),
        appearance: settings.appearance.clone(),
        hotkeys: settings.hotkeys.clone(),
        core_plugins: settings.core_plugins.clone(),
        bookmarks: settings.bookmarks.clone(),
        daily_notes: settings.daily_notes.clone(),
        zk_prefixer: settings.zk_prefixer.clone(),
        file_recovery: settings.file_recovery.clone(),
        workspaces: settings.workspaces.clone(),
        templates: settings.templates.clone(),
        backlink: settings.backlink.clone(),
        workspace: settings.workspace.clone(),
        command_palette: settings.command_palette.clone(),
        switcher: settings.switcher.clone(),
        types: settings.types.clone(),
        callouts: settings.callouts.clone(),
        diagnostics: Vec::new(),
    }
}

/// What the file next to a recording says about where it belongs.
fn owner_text(owner: &RecordingOwner) -> String {
    serde_json::json!({
        "vault": owner.root,
        "note": owner.note.as_str(),
        "attachments": owner.folder,
    })
    .to_string()
}

fn parse_owner(text: &str) -> Option<RecordingOwner> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let field = |name| Some(value.get(name)?.as_str()?.to_owned());
    Some(RecordingOwner {
        root: field("vault")?.into(),
        note: painit_core::NoteId::new(field("note")?).ok()?,
        folder: field("attachments"),
    })
}

fn ui_recording(recording: painit_platform::AudioRecording) -> AudioRecording {
    AudioRecording {
        path: recording.path,
        bytes: recording.bytes,
    }
}

/// Desktop implementation of [`UiBackend`].
pub(crate) struct DesktopBackend {
    plugin_host: PluginHost,
    global_plugin_root: PathBuf,
    /// Plugin folders passed with `--dev-plugin`: loaded from source, watched
    /// for changes, and reloaded without asking for permission again.
    dev_plugin_roots: Vec<PathBuf>,
    config_dir: Option<PathBuf>,
    /// Where the user's plugin permissions are kept. No Wasm plugin runs
    /// without it.
    data_dir: Option<PathBuf>,
    index_cache: Option<IndexCacheStore>,
    runtime: Mutex<PluginRuntime>,
    /// Serializes plugin discovery, toggling, and installation so an older
    /// discovery cannot commit state over a newer user action.
    plugin_mutations: Mutex<()>,
    vaults: Mutex<BTreeMap<PathBuf, FsVault>>,
    audio: painit_platform::AudioHost,
}

/// Maximum number of opened vaults whose validated layout stays cached.
///
/// The desktop UI normally works with one vault at a time, but vault switching
/// should not repeatedly canonicalize the same roots; a small bound keeps the
/// cache from growing with every directory the user ever opens.
const MAX_CACHED_VAULTS: usize = 4;

/// Upper bound for reading text attachments during vault diagnostics.
const MAX_DIAGNOSTIC_ATTACHMENT_BYTES: u64 = 2 * 1024 * 1024;

impl std::fmt::Debug for DesktopBackend {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DesktopBackend")
            .field("global_plugin_root", &self.global_plugin_root)
            .finish_non_exhaustive()
    }
}

impl DesktopBackend {
    /// Creates a backend around an initialized plugin host.
    #[must_use]
    pub(crate) fn new(mut plugin_host: PluginHost, global_plugin_root: PathBuf) -> Self {
        // Persisted Wasm component artifacts live next to the plugin data
        // directory so the first launch after installation pays compilation
        // once and later launches deserialize the cached component.
        let component_cache = global_plugin_root
            .parent()
            .map_or_else(
                || global_plugin_root.join("cache"),
                |parent| parent.join("cache"),
            )
            .join("components");
        plugin_host.set_component_cache_dir(component_cache);
        Self {
            plugin_host,
            global_plugin_root,
            dev_plugin_roots: Vec::new(),
            config_dir: None,
            data_dir: None,
            index_cache: None,
            runtime: Mutex::new(PluginRuntime::default()),
            plugin_mutations: Mutex::new(()),
            vaults: Mutex::new(BTreeMap::new()),
            audio: painit_platform::AudioHost::new(std::env::temp_dir().join("painit-recordings")),
        }
    }

    /// Adds development plugin roots loaded straight from source folders.
    #[must_use]
    pub(crate) fn with_dev_plugins(mut self, roots: Vec<PathBuf>) -> Self {
        self.dev_plugin_roots = roots
            .into_iter()
            .map(|root| std::fs::canonicalize(&root).unwrap_or(root))
            .collect();
        self
    }

    /// Configures a persistent per-vault index cache store.
    #[must_use]
    pub(crate) fn with_index_cache(mut self, store: IndexCacheStore) -> Self {
        self.index_cache = Some(store);
        self
    }

    /// Configures the application configuration directory used for the recent
    /// vaults list and per-vault encryption keys.
    #[must_use]
    pub(crate) fn with_config_dir(mut self, config_dir: PathBuf) -> Self {
        self.config_dir = Some(config_dir);
        self
    }

    /// Configures the application data directory, which holds the user's plugin
    /// permissions and the recordings that are not in a vault yet.
    #[must_use]
    pub(crate) fn with_data_dir(mut self, data_dir: PathBuf) -> Self {
        self.audio = painit_platform::AudioHost::new(data_dir.join("recordings"));
        self.data_dir = Some(data_dir);
        self
    }

    fn encryption_config_dir(&self) -> Result<PathBuf, BackendError> {
        if let Some(config_dir) = &self.config_dir {
            return Ok(config_dir.clone());
        }
        let paths = painit_platform::PlatformPaths::detect().map_err(platform_error)?;
        paths
            .config_dir()
            .map_err(|_| BackendError::ProjectDirsUnavailable)
    }

    /// The application directory that holds the pending update notes.
    fn update_notes_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref().or(self.config_dir.as_deref())
    }

    fn vault(&self, root: &Path) -> Result<FsVault, BackendError> {
        if let Some(vault) = self.cached_vault(root) {
            return Ok(vault);
        }
        let vault = FsVault::new(root).map_err(platform_error)?;
        let mut vaults = match self.vaults.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        // Another thread may have validated the same root while this call was
        // canonicalizing it; keep the first cached instance.
        if let Some(existing) = vaults.get(root) {
            return Ok(existing.clone());
        }
        if vaults.len() >= MAX_CACHED_VAULTS
            && let Some(evicted) = vaults.keys().next().cloned()
        {
            vaults.remove(&evicted);
        }
        vaults.insert(root.to_path_buf(), vault.clone());
        Ok(vault)
    }

    fn cached_vault(&self, root: &Path) -> Option<FsVault> {
        let vaults = match self.vaults.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        vaults.get(root).cloned()
    }

    fn initialize_vault(root: &Path) -> Result<(), BackendError> {
        VaultLayout::create(root)
            .map(|_| ())
            .map_err(platform_error)
    }
}

impl UiBackend for DesktopBackend {
    fn read_native_clipboard(&self) -> painit_ui::NativeClipboard {
        painit_ui::NativeClipboard {
            html: painit_platform::read_clipboard_html(),
            files: painit_platform::read_clipboard_files(),
            text: painit_platform::read_clipboard_text(),
        }
    }

    fn recent_vaults(&self) -> Vec<PathBuf> {
        self.config_dir
            .as_ref()
            .map_or_else(Vec::new, |config_dir| {
                painit_platform::load_recent_vaults(config_dir)
                    .recent()
                    .to_vec()
            })
    }

    fn record_recent_vault(&self, root: &Path) -> Result<(), BackendError> {
        let Some(config_dir) = self.config_dir.as_ref() else {
            return Ok(());
        };
        painit_platform::record_recent_vault(config_dir, root)
            .map(|_| ())
            .map_err(platform_error)
    }

    fn check_app_update(&self) -> Result<AppUpdateInfo, BackendError> {
        let current = painit_core::AppMetadata::current().version();
        let check =
            painit_platform::check_for_update(current).map_err(|error| update_error(&error))?;
        Ok(AppUpdateInfo {
            current_version: check.current_version,
            latest_version: check.latest_version,
            notes: check.notes,
            available: check.available,
        })
    }

    fn install_app_update(&self) -> Result<AppUpdateInstalled, BackendError> {
        let current = painit_core::AppMetadata::current().version();
        let installed = painit_platform::install_update(current)
            .map_err(|error| update_error(&error))?
            .ok_or_else(|| BackendError::Update {
                message: "painit is already up to date".to_owned(),
            })?;
        Ok(AppUpdateInstalled {
            version: installed.version,
            target: installed.path.display().to_string(),
        })
    }

    fn restart_app(&self) -> Result<(), BackendError> {
        painit_platform::restart_installed().map_err(|error| update_error(&error))
    }

    fn store_update_notes(&self, version: &str, notes: &str) -> Result<(), BackendError> {
        let Some(directory) = self.update_notes_dir() else {
            return Ok(());
        };
        painit_platform::save_update_notes(directory, version, notes).map_err(platform_error)
    }

    fn pending_update_notes(&self) -> Option<UiUpdateNotes> {
        let directory = self.update_notes_dir()?;
        painit_platform::load_update_notes(directory).map(|notes| UiUpdateNotes {
            version: notes.version,
            notes: notes.notes,
        })
    }

    fn clear_update_notes(&self) {
        let Some(directory) = self.update_notes_dir() else {
            return;
        };
        if let Err(error) = painit_platform::clear_update_notes(directory) {
            tracing::warn!(%error, "could not clear pending update notes");
        }
    }

    fn list_encrypted_notes(&self, root: &Path) -> Result<Vec<String>, BackendError> {
        painit_platform::list_encrypted_notes(root).map_err(platform_error)
    }

    fn encrypt_note(&self, root: &Path, path: &str) -> Result<String, BackendError> {
        let config_dir = self.encryption_config_dir()?;
        painit_platform::encrypt_note(&config_dir, root, path).map_err(platform_error)
    }

    fn decrypt_note(&self, root: &Path, path: &str) -> Result<String, BackendError> {
        let config_dir = self.encryption_config_dir()?;
        painit_platform::decrypt_note(&config_dir, root, path).map_err(platform_error)
    }

    fn encrypt_folder(&self, root: &Path, folder: &str) -> Result<Vec<String>, BackendError> {
        let config_dir = self.encryption_config_dir()?;
        painit_platform::encrypt_folder(&config_dir, root, folder).map_err(platform_error)
    }

    fn decrypt_folder(&self, root: &Path, folder: &str) -> Result<Vec<String>, BackendError> {
        let config_dir = self.encryption_config_dir()?;
        painit_platform::decrypt_folder(&config_dir, root, folder).map_err(platform_error)
    }

    fn read_attachment_text(
        &self,
        root: &Path,
        path: &str,
    ) -> Result<Option<String>, BackendError> {
        painit_platform::read_attachment_text(root, path, MAX_DIAGNOSTIC_ATTACHMENT_BYTES)
            .map_err(platform_error)
    }

    fn download(&self, url: &str) -> Result<DownloadedFile, BackendError> {
        let file = painit_platform::download(url).map_err(platform_error)?;
        Ok(DownloadedFile {
            bytes: file.bytes,
            content_type: file.content_type,
        })
    }

    fn file_times(&self, root: &Path, path: &str) -> Option<(u64, u64)> {
        painit_platform::file_times(root, path).ok().flatten()
    }

    fn vault_entry_exists(&self, root: &Path, path: &str) -> bool {
        painit_platform::vault_entry_exists(root, path).unwrap_or(false)
    }

    fn load_window_state(&self, root: &Path) -> VaultWindowState {
        let config_dir = match self.config_dir.as_ref() {
            Some(config_dir) => config_dir.clone(),
            None => match painit_platform::PlatformPaths::detect().and_then(|paths| {
                paths
                    .config_dir()
                    .map_err(|_| painit_platform::PlatformError::ProjectDirsUnavailable)
            }) {
                Ok(config_dir) => config_dir,
                Err(error) => {
                    tracing::warn!(%error, "window state config directory unavailable");
                    return VaultWindowState::default();
                }
            },
        };
        match painit_platform::load_window_state(&config_dir, root) {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(%error, vault = %root.display(), "could not load window state");
                VaultWindowState::default()
            }
        }
    }

    fn save_window_state(&self, root: &Path, state: &VaultWindowState) -> Result<(), BackendError> {
        let config_dir = match self.config_dir.as_ref() {
            Some(config_dir) => config_dir.clone(),
            None => painit_platform::PlatformPaths::detect()
                .map_err(platform_error)?
                .config_dir()
                .map_err(|_| BackendError::ProjectDirsUnavailable)?,
        };
        painit_platform::save_window_state(&config_dir, root, state).map_err(platform_error)
    }

    fn save_workspace_layout(
        &self,
        root: &Path,
        layout: &serde_json::Value,
        active_note: Option<&str>,
    ) -> Result<Option<serde_json::Value>, BackendError> {
        painit_platform::write_obsidian_workspace_layout(root, layout, active_note)
            .map_err(platform_error)
    }

    fn load_vault_settings(&self, root: &Path) -> VaultSettings {
        match painit_platform::load_vault_config(root) {
            Ok(config) => vault_settings_from_config(config),
            Err(error) => VaultSettings {
                diagnostics: vec![error.to_string()],
                ..VaultSettings::default()
            },
        }
    }

    fn spellcheck_dictionaries(&self, vault_root: Option<&Path>) -> Vec<DictionaryInfo> {
        painit_platform::discover_spellcheck_dictionaries(vault_root)
            .into_iter()
            .map(|dictionary| dictionary.info)
            .collect()
    }

    fn default_spellcheck_language(&self, available: &[DictionaryInfo]) -> Option<String> {
        painit_platform::default_spellcheck_language(available)
    }

    fn read_spellcheck_dictionary(
        &self,
        vault_root: Option<&Path>,
        id: &str,
    ) -> Result<Option<DictionaryFiles>, BackendError> {
        painit_platform::read_spellcheck_dictionary(vault_root, id).map_err(platform_error)
    }

    fn save_vault_settings(
        &self,
        root: &Path,
        previous: &VaultSettings,
        settings: &VaultSettings,
    ) -> Result<VaultSettings, BackendError> {
        // Only the documents this change touched are written, and each of them
        // keeps what the file has for everything else, so settings another tool
        // saved since the vault was opened stay.
        painit_platform::write_changed_vault_config(
            root,
            &vault_config_from_settings(previous),
            &vault_config_from_settings(settings),
        )
        .map_err(platform_error)?;
        // Reload so the caller's copy carries whatever the files have now,
        // including edits another tool made while the vault was open.
        Ok(self.load_vault_settings(root))
    }

    fn load_keychain(&self, root: &Path) -> Result<Keychain, BackendError> {
        let config_dir = self.encryption_config_dir()?;
        painit_platform::load_keychain(&config_dir, root).map_err(platform_error)
    }

    fn save_keychain(&self, root: &Path, keychain: &Keychain) -> Result<(), BackendError> {
        let config_dir = self.encryption_config_dir()?;
        painit_platform::save_keychain(&config_dir, root, keychain).map_err(platform_error)
    }

    fn save_recovery_snapshot(
        &self,
        root: &Path,
        path: &str,
        content: &str,
        keep_days: u32,
    ) -> Result<(), BackendError> {
        painit_platform::save_snapshot(root, path, content, keep_days)
            .map(|_| ())
            .map_err(platform_error)
    }

    fn list_recovery_snapshots(
        &self,
        root: &Path,
        path: &str,
    ) -> Result<Vec<RecoverySnapshot>, BackendError> {
        painit_platform::list_snapshots(root, path)
            .map(|entries| {
                entries
                    .into_iter()
                    .map(|entry| RecoverySnapshot {
                        id: entry.id,
                        path: entry.path,
                        created_ms: entry.created_ms,
                        size: entry.size,
                    })
                    .collect()
            })
            .map_err(platform_error)
    }

    fn latest_recovery_snapshot_ms(
        &self,
        root: &Path,
        path: &str,
    ) -> Result<Option<u64>, BackendError> {
        painit_platform::latest_snapshot_ms(root, path).map_err(platform_error)
    }

    fn read_recovery_snapshot(
        &self,
        root: &Path,
        path: &str,
        id: &str,
    ) -> Result<String, BackendError> {
        painit_platform::read_snapshot(root, path, id).map_err(platform_error)
    }

    fn delete_recovery_snapshot(
        &self,
        root: &Path,
        path: &str,
        id: &str,
    ) -> Result<(), BackendError> {
        painit_platform::delete_snapshot(root, path, id).map_err(platform_error)
    }

    fn clear_recovery_history(&self, root: &Path) -> Result<(), BackendError> {
        painit_platform::clear_recovery_history(root).map_err(platform_error)
    }

    fn play_audio(&self, path: &Path) -> Result<(), BackendError> {
        self.audio.play(path).map_err(platform_error)
    }

    fn stop_audio(&self) -> Result<(), BackendError> {
        self.audio.stop_playback();
        Ok(())
    }

    fn audio_playback(&self) -> Result<Option<UiAudioPlaybackStatus>, BackendError> {
        self.audio
            .playback()
            .map(|status| {
                status.map(|status| UiAudioPlaybackStatus {
                    path: status.path,
                    elapsed: status.elapsed,
                    duration: status.duration,
                })
            })
            .map_err(platform_error)
    }

    fn start_audio_recording(&self, owner: &RecordingOwner) -> Result<(), BackendError> {
        self.audio
            .start_recording(&owner_text(owner))
            .map_err(platform_error)
    }

    fn stop_audio_recording(&self) -> Result<AudioRecording, BackendError> {
        self.audio
            .stop_recording()
            .map(ui_recording)
            .map_err(platform_error)
    }

    fn lost_audio_recordings(&self) -> Vec<(RecordingOwner, AudioRecording)> {
        self.audio
            .lost_recordings()
            .into_iter()
            .filter_map(|(owner, recording)| {
                let parsed = parse_owner(&owner);
                if parsed.is_none() {
                    tracing::warn!(path = %recording.path.display(), "a recording names no vault");
                }
                Some((parsed?, ui_recording(recording)))
            })
            .collect()
    }

    fn forget_audio_recording(&self, path: &Path) {
        self.audio.forget_recording(path);
    }

    fn audio_recording(&self) -> bool {
        self.audio.is_recording()
    }

    fn create_folder(&self, root: &Path, path: &str) -> Result<(), BackendError> {
        painit_platform::create_folder(root, path).map_err(platform_error)
    }

    fn delete_folder(&self, root: &Path, path: &str) -> Result<(), BackendError> {
        let option = delete_trash_option(root);
        painit_platform::delete_folder(root, path, option).map_err(platform_error)
    }

    fn rename_folder(&self, root: &Path, from: &str, to: &str) -> Result<(), BackendError> {
        painit_platform::rename_folder(root, from, to).map_err(platform_error)
    }

    fn open_in_default_app(&self, root: &Path, path: &str) -> Result<(), BackendError> {
        painit_platform::open_in_default_app(root, path).map_err(platform_error)
    }

    fn show_in_system_explorer(&self, root: &Path, path: &str) -> Result<(), BackendError> {
        painit_platform::show_in_file_manager(root, path).map_err(platform_error)
    }

    fn create_vault(&self, root: &Path) -> Result<(), BackendError> {
        Self::initialize_vault(root)
    }

    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, BackendError> {
        let vault = self.vault(root)?;
        vault.scan().map_err(BackendError::from)
    }

    fn scan_vault_entries(&self, root: &Path) -> Result<VaultScan, BackendError> {
        let vault = self.vault(root)?;
        let (notes, attachments) = vault.scan_with_attachments().map_err(BackendError::from)?;
        Ok(VaultScan { notes, attachments })
    }

    fn scan_vault_fingerprints(&self, root: &Path) -> Result<VaultFingerprintScan, BackendError> {
        let vault = self.vault(root)?;
        let scan = vault.scan_with_fingerprints().map_err(BackendError::from)?;
        Ok(VaultFingerprintScan {
            notes: scan.notes,
            attachments: scan.attachments,
            unread: scan.unread,
        })
    }

    fn load_index_cache(&self, root: &Path) -> Option<IndexCacheSnapshot> {
        let store = self.index_cache.as_ref()?;
        match store.load(root) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::warn!(
                    %error,
                    vault = %root.display(),
                    "index cache unreadable or incompatible; rebuilding from disk"
                );
                None
            }
        }
    }

    fn save_index_cache(
        &self,
        root: &Path,
        snapshot: &IndexCacheSnapshot,
    ) -> Result<(), BackendError> {
        let Some(store) = self.index_cache.as_ref() else {
            return Ok(());
        };
        let needs_hydration = snapshot
            .notes
            .iter()
            .any(|entry| !entry.fingerprint.has_timestamp());
        if !needs_hydration {
            return store.save(root, snapshot).map_err(platform_error);
        }
        let vault = self.vault(root)?;
        let mut hydrated = snapshot.clone();
        for entry in &mut hydrated.notes {
            if !entry.fingerprint.has_timestamp()
                && let Ok(meta) = vault.metadata(&entry.path)
                && meta.digest == entry.digest
            {
                entry.fingerprint = FileFingerprint::from_system_time(meta.len, meta.modified);
            }
        }
        store.save(root, &hydrated).map_err(platform_error)
    }

    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, BackendError> {
        self.vault(root)?.read(path).map_err(BackendError::from)
    }

    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        self.vault(root)?
            .write_atomically(path, content)
            .map_err(BackendError::from)
    }

    fn write_attachment(&self, root: &Path, path: &str, bytes: &[u8]) -> Result<(), BackendError> {
        painit_platform::write_attachment(root, path, bytes).map_err(platform_error)
    }

    fn replace_file(&self, root: &Path, path: &str, bytes: &[u8]) -> Result<(), BackendError> {
        painit_platform::replace_vault_file(root, path, bytes).map_err(platform_error)
    }

    fn copy_attachment(&self, root: &Path, source: &Path, path: &str) -> Result<(), BackendError> {
        painit_platform::copy_attachment(root, source, path).map_err(platform_error)
    }

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), BackendError> {
        self.vault(root)?
            .rename(from, to)
            .map_err(BackendError::from)?;
        if let Err(error) = painit_platform::move_snapshots(root, from.as_str(), to.as_str()) {
            tracing::warn!(%error, note = to.as_str(), "could not move local history");
        }
        Ok(())
    }

    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), BackendError> {
        let option = delete_trash_option(root);
        painit_platform::delete_note(root, path, option).map_err(platform_error)
    }

    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
        match self.vault(root)?.metadata(path) {
            Ok(metadata) => Ok(Some(metadata)),
            Err(VaultError::NotFound { .. }) => Ok(None),
            Err(error) => Err(BackendError::from(error)),
        }
    }

    fn watch_vault(&self, root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        let watcher = VaultWatcher::new(root, WatcherOptions::new(Duration::from_millis(250)))
            .map_err(platform_error)?;
        Ok(Arc::new(WatcherFeed { watcher }))
    }

    fn watch_plugins(&self, roots: &[PathBuf]) -> Result<Arc<dyn PluginChangeFeed>, BackendError> {
        let watcher =
            painit_platform::plugin_watcher::PluginWatcher::new(roots, Duration::from_millis(200))
                .map_err(platform_error)?;
        Ok(Arc::new(PluginWatcherFeed { watcher }))
    }

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        let mut roots = self.dev_plugin_roots.clone();
        if let Some(root) = vault_root {
            match VaultLayout::new(root) {
                Ok(layout) => {
                    let plugins = layout.plugins_dir();
                    let symlink_root = std::fs::symlink_metadata(&plugins)
                        .is_ok_and(|metadata| metadata.file_type().is_symlink());
                    let escapes = matches!(
                        layout.ensure_inside(&plugins),
                        Err(PlatformError::VaultPathEscape { .. })
                    );
                    // Only symlinked or escaping roots are hidden from discovery;
                    // other errors stay so discovery can report them.
                    if !symlink_root && !escapes {
                        roots.push(plugins);
                    }
                }
                Err(_) => {
                    roots.push(root.join(".painit").join("plugins"));
                }
            }
        }
        roots.push(self.global_plugin_root.clone());
        roots
    }

    fn discover_plugins(&self, vault_root: Option<&Path>, roots: &[PathBuf]) -> PluginCatalog {
        let _guard = self.plugin_mutation();
        self.discover_plugins_unlocked(vault_root, roots)
    }

    fn obsidian_plugin_manifests(&self, vault_root: Option<&Path>) -> Vec<ObsidianPluginManifest> {
        let Some(root) = vault_root else {
            return Vec::new();
        };
        painit_platform::list_obsidian_plugin_manifests(root)
            .into_iter()
            .map(|manifest| ObsidianPluginManifest {
                folder: manifest.folder,
                id: manifest.id,
                name: manifest.name,
                version: manifest.version,
                min_app_version: manifest.min_app_version,
                description: manifest.description,
                author: manifest.author,
                author_url: manifest.author_url,
                is_desktop_only: manifest.is_desktop_only,
            })
            .collect()
    }

    fn set_plugin_enabled(
        &self,
        vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), BackendError> {
        let _guard = self.plugin_mutation();
        self.set_plugin_enabled_unlocked(vault_root, id, toggle)
    }

    fn toggle_plugin_and_discover(
        &self,
        vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
        roots: &[PathBuf],
    ) -> Result<PluginCatalog, BackendError> {
        let _guard = self.plugin_mutation();
        self.set_plugin_enabled_unlocked(vault_root, id, toggle)?;
        Ok(self.discover_plugins_unlocked(vault_root, roots))
    }

    fn install_plugin(
        &self,
        vault_root: Option<&Path>,
        source: &str,
        expected: Option<&PluginId>,
    ) -> Result<PluginInstall, BackendError> {
        let _guard = self.plugin_mutation();
        let root = vault_root.ok_or_else(|| BackendError::InvalidRequest {
            message: "Open a vault to install plugins".to_owned(),
        })?;
        install_plugin_source(root, source, expected)
    }

    fn run_plugin_command(&self, id: &PluginId, command: &CommandId) -> Result<(), BackendError> {
        let handle = {
            let runtime = self.runtime();
            Self::wasm_handle(&runtime, id)?
        };
        let mut plugin = Self::lock_wasm(id, &handle)?;
        plugin
            .run_command(command.as_str())
            .map_err(|error| BackendError::Plugin {
                plugin: id.clone(),
                message: error.to_string(),
            })
    }

    fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, BackendError> {
        let handle = {
            let runtime = self.runtime();
            Self::wasm_handle(&runtime, id)?
        };
        let mut plugin = Self::lock_wasm(id, &handle)?;
        plugin.render_panel().map_err(|error| BackendError::Plugin {
            plugin: id.clone(),
            message: error.to_string(),
        })
    }

    fn check_plugin_command(
        &self,
        id: &PluginId,
        command: &CommandId,
        active_path: Option<&str>,
    ) -> Result<bool, BackendError> {
        let handle = {
            let runtime = self.runtime();
            Self::wasm_handle(&runtime, id)?
        };
        let mut plugin = Self::lock_wasm(id, &handle)?;
        plugin
            .check_command(command.as_str(), active_path)
            .map_err(|error| BackendError::Plugin {
                plugin: id.clone(),
                message: error.to_string(),
            })
    }

    fn take_plugin_notices(&self, id: &PluginId) -> Vec<String> {
        let Ok(handle) = ({
            let runtime = self.runtime();
            Self::wasm_handle(&runtime, id)
        }) else {
            return Vec::new();
        };
        let Ok(mut plugin) = Self::lock_wasm(id, &handle) else {
            return Vec::new();
        };
        plugin.take_notices()
    }

    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), BackendError> {
        let handle = {
            let runtime = self.runtime();
            Self::wasm_handle(&runtime, id)?
        };
        let mut plugin = Self::lock_wasm(id, &handle)?;
        plugin
            .dispatch_ui_event(event)
            .map_err(|error| BackendError::Plugin {
                plugin: id.clone(),
                message: error.to_string(),
            })
    }

    fn theme_for(&self, id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        let runtime = self.runtime();
        let extension = runtime
            .declarative
            .get(id)
            .ok_or_else(|| BackendError::Plugin {
                plugin: id.clone(),
                message: format!("plugin `{id}` is not a declarative extension"),
            })?;
        match extension {
            DeclarativeExtension::Theme(theme) => Ok(ThemeDefinition::new(
                theme.name.clone(),
                theme.colors.clone(),
            )),
            _ => Err(BackendError::Plugin {
                plugin: id.clone(),
                message: format!("plugin `{id}` is not a theme"),
            }),
        }
    }

    fn plugin_css_sheets(&self) -> Vec<String> {
        let mut descriptors: Vec<PluginDescriptor> = {
            let runtime = self.runtime();
            runtime
                .enabled
                .iter()
                .filter_map(|id| runtime.descriptors.get(id).cloned())
                .filter(|descriptor| {
                    descriptor.tier() == HostTier::Declarative
                        && !descriptor.style_paths().is_empty()
                })
                .collect()
        };
        descriptors.sort_by(|left, right| left.id().as_str().cmp(right.id().as_str()));
        let mut sheets = Vec::new();
        for descriptor in descriptors {
            match descriptor.read_style_sheets() {
                Ok(mut read) => sheets.append(&mut read),
                Err(error) => tracing::warn!(
                    plugin = %descriptor.id(),
                    %error,
                    "could not read plugin CSS styles"
                ),
            }
        }
        sheets
    }

    fn keymap_for(&self, id: &PluginId) -> Result<Vec<PluginKeyBinding>, BackendError> {
        let runtime = self.runtime();
        let extension = runtime
            .declarative
            .get(id)
            .ok_or_else(|| BackendError::Plugin {
                plugin: id.clone(),
                message: format!("plugin `{id}` is not a declarative extension"),
            })?;
        match extension {
            DeclarativeExtension::Keymap(keymap) => Ok(keymap
                .bindings
                .iter()
                .map(|binding| PluginKeyBinding {
                    command: binding.command.as_str().to_owned(),
                    keys: binding.keys.clone(),
                })
                .collect()),
            _ => Err(BackendError::Plugin {
                plugin: id.clone(),
                message: format!("plugin `{id}` is not a keymap"),
            }),
        }
    }

    fn snippets_for(&self, id: &PluginId) -> Result<Vec<PluginSnippet>, BackendError> {
        let runtime = self.runtime();
        let extension = runtime
            .declarative
            .get(id)
            .ok_or_else(|| BackendError::Plugin {
                plugin: id.clone(),
                message: format!("plugin `{id}` is not a declarative extension"),
            })?;
        match extension {
            DeclarativeExtension::Snippets(pack) => Ok(pack
                .snippets
                .iter()
                .map(|snippet| PluginSnippet {
                    trigger: snippet.trigger.clone(),
                    body: snippet.body.clone(),
                    description: snippet.description.clone(),
                })
                .collect()),
            _ => Err(BackendError::Plugin {
                plugin: id.clone(),
                message: format!("plugin `{id}` is not a snippet pack"),
            }),
        }
    }

    fn transform_markdown(&self, source: &str) -> Result<String, BackendError> {
        let handles: Vec<(PluginId, Arc<Mutex<WasmPlugin>>)> = {
            let runtime = self.runtime();
            let mut handles: Vec<_> = runtime
                .wasm
                .iter()
                .filter(|(id, _)| runtime.wasm_transforms.contains(*id))
                .map(|(id, handle)| (id.clone(), Arc::clone(handle)))
                .collect();
            handles.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
            handles
        };
        let mut text = source.to_owned();
        let mut failures = Vec::new();
        for (id, handle) in handles {
            let mut plugin = match Self::lock_wasm(&id, &handle) {
                Ok(plugin) => plugin,
                Err(error) => {
                    failures.push((id, error.to_string()));
                    continue;
                }
            };
            match plugin.transform_markdown(&text) {
                Ok(transformed) => text = transformed,
                Err(error) => failures.push((id, error.to_string())),
            }
        }
        if !failures.is_empty() {
            let mut runtime = self.runtime();
            for (id, message) in failures {
                let diagnostics = runtime.diagnostics.entry(id).or_default();
                if !diagnostics.contains(&message) {
                    diagnostics.push(message);
                }
            }
        }
        Ok(text)
    }

    fn fetch_url_html(&self, url: &str) -> Result<String, BackendError> {
        painit_platform::fetch_html(url).map_err(platform_error)
    }

    fn render_code_blocks(
        &self,
        source: &str,
        source_path: Option<&str>,
    ) -> Result<String, BackendError> {
        let handles: Vec<(PluginId, Arc<Mutex<WasmPlugin>>)> = {
            let runtime = self.runtime();
            let mut handles: Vec<_> = runtime
                .wasm
                .iter()
                .filter(|(id, _)| runtime.wasm_transforms.contains(*id))
                .map(|(id, handle)| (id.clone(), Arc::clone(handle)))
                .collect();
            handles.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
            handles
        };
        let path = source_path.unwrap_or("");
        let mut text = source.to_owned();
        for (id, handle) in handles {
            let mut plugin = Self::lock_wasm(&id, &handle)?;
            let languages = match plugin.code_block_languages() {
                Ok(languages) if languages.is_empty() => continue,
                Ok(languages) => languages,
                Err(error) => {
                    tracing::warn!(
                        plugin = %id,
                        %error,
                        "could not query plugin code block languages"
                    );
                    continue;
                }
            };
            text = apply_code_block_renderers(&text, &languages, |language, source| {
                match plugin.process_code_block(language, source, path) {
                    Ok(Ok(markdown)) => Ok(markdown),
                    Ok(Err(message)) => Err(message),
                    Err(error) => Err(error.to_string()),
                }
            });
        }
        Ok(text)
    }

    fn list_vault_themes(&self, root: &Path) -> Result<Vec<VaultTheme>, BackendError> {
        painit_platform::list_vault_themes(root)
            .map(|themes| {
                themes
                    .into_iter()
                    .map(|theme| VaultTheme {
                        id: theme.id,
                        name: theme.name,
                        author: theme.author,
                        version: theme.version,
                    })
                    .collect()
            })
            .map_err(platform_error)
    }

    fn list_css_snippets(&self, root: &Path) -> Result<Vec<String>, BackendError> {
        painit_platform::list_css_snippets(root).map_err(platform_error)
    }

    fn read_vault_theme_css(&self, root: &Path, id: &str) -> Result<Option<String>, BackendError> {
        painit_platform::read_vault_theme_css(root, id).map_err(platform_error)
    }

    fn read_css_snippet(&self, root: &Path, name: &str) -> Result<Option<String>, BackendError> {
        painit_platform::read_css_snippet(root, name).map_err(platform_error)
    }

    fn git_status(&self, root: &Path) -> Result<Option<GitStatus>, BackendError> {
        painit_platform::git_status(root).map_err(platform_error)
    }

    fn git_init(&self, root: &Path) -> Result<(), BackendError> {
        painit_platform::git_init(root).map_err(platform_error)
    }

    fn git_commit(&self, root: &Path, message: &str) -> Result<GitCommit, BackendError> {
        painit_platform::git_commit_all(root, message).map_err(platform_error)
    }

    fn git_file_history(&self, root: &Path, path: &str) -> Result<Vec<GitCommit>, BackendError> {
        painit_platform::git_file_history(root, path).map_err(platform_error)
    }

    fn git_file_diff(
        &self,
        root: &Path,
        path: &str,
        revision: Option<&str>,
    ) -> Result<FileDiff, BackendError> {
        painit_platform::git_file_diff(root, path, revision).map_err(platform_error)
    }

    fn git_file_at_revision(
        &self,
        root: &Path,
        path: &str,
        revision: &str,
    ) -> Result<Option<String>, BackendError> {
        painit_platform::git_file_at_revision(root, path, revision).map_err(platform_error)
    }

    fn backup_vault(
        &self,
        root: &Path,
        archive: &Path,
    ) -> Result<painit_core::BackupSummary, BackendError> {
        painit_platform::create_backup(root, archive).map_err(platform_error)
    }

    fn restore_backup(
        &self,
        archive: &Path,
        target: &Path,
    ) -> Result<painit_core::RestoreSummary, BackendError> {
        painit_platform::restore_backup(archive, target).map_err(platform_error)
    }

    fn export_vault_html(
        &self,
        root: &Path,
        target: &Path,
    ) -> Result<painit_core::VaultExportSummary, BackendError> {
        let input = painit_platform::read_vault_export_input(root).map_err(platform_error)?;
        let pages = painit_ui::render_vault_export(&input);
        painit_platform::write_vault_export(root, target, &pages, &input.attachments)
            .map_err(platform_error)
    }
}
