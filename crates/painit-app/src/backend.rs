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

use painit_core::{
    CapabilityGrant, CommandId, ContentDigest, FileFingerprint, IndexCacheSnapshot, NoteContent,
    NoteFileMetadata, NotePath, PluginId, UiEvent, UiPanel, VaultChangeBatch, VaultError,
};
use painit_core::settings::TrashOption;
use painit_platform::{
    FsVault, IndexCacheStore, PlatformError, VaultLayout, VaultWatcher, WatcherOptions,
};
use painit_plugin_host::{
    DeclarativeExtension, DeclarativeKind, PluginDescriptor, PluginHost, PluginLimits,
    PluginTier as HostTier, WasmPlugin,
};
use painit_ui::backend::{
    BackendError, ChangeFeed, PluginCatalog, PluginCommand, PluginSummary, PluginTier,
    PluginToggle, RecoverySnapshot, ThemeDefinition, UiBackend, VaultFingerprintScan, VaultScan,
    VaultSettings,
};

use painit_core::ports::{VaultScanner as _, VaultStorage as _};

/// Desktop implementation of [`UiBackend`].
pub(crate) struct DesktopBackend {
    plugin_host: PluginHost,
    global_plugin_root: PathBuf,
    index_cache: Option<IndexCacheStore>,
    runtime: Mutex<PluginRuntime>,
    vaults: Mutex<BTreeMap<PathBuf, FsVault>>,
}

/// Maximum number of opened vaults whose validated layout stays cached.
///
/// The desktop UI normally works with one vault at a time, but vault switching
/// should not repeatedly canonicalize the same roots; a small bound keeps the
/// cache from growing with every directory the user ever opens.
const MAX_CACHED_VAULTS: usize = 4;

impl std::fmt::Debug for DesktopBackend {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DesktopBackend")
            .field("global_plugin_root", &self.global_plugin_root)
            .finish_non_exhaustive()
    }
}

/// Loaded plugin state guarded by a mutex.
#[derive(Default)]
struct PluginRuntime {
    descriptors: BTreeMap<PluginId, PluginDescriptor>,
    declarative: BTreeMap<PluginId, DeclarativeExtension>,
    wasm: BTreeMap<PluginId, Arc<Mutex<WasmPlugin>>>,
    enabled: BTreeSet<PluginId>,
    diagnostics: BTreeMap<PluginId, Vec<String>>,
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
            index_cache: None,
            runtime: Mutex::new(PluginRuntime::default()),
            vaults: Mutex::new(BTreeMap::new()),
        }
    }

    /// Configures a persistent per-vault index cache store.
    #[must_use]
    pub(crate) fn with_index_cache(mut self, store: IndexCacheStore) -> Self {
        self.index_cache = Some(store);
        self
    }

    fn runtime(&self) -> MutexGuard<'_, PluginRuntime> {
        match self.runtime.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn wasm_handle(
        runtime: &PluginRuntime,
        id: &PluginId,
    ) -> Result<Arc<Mutex<WasmPlugin>>, BackendError> {
        runtime
            .wasm
            .get(id)
            .cloned()
            .ok_or_else(|| BackendError::PluginUnavailable { plugin: id.clone() })
    }

    fn lock_wasm<'a>(
        id: &PluginId,
        handle: &'a Arc<Mutex<WasmPlugin>>,
    ) -> Result<MutexGuard<'a, WasmPlugin>, BackendError> {
        handle.lock().map_err(|_| BackendError::Plugin {
            plugin: id.clone(),
            message: format!("plugin `{id}` runtime lock was poisoned"),
        })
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
    fn load_vault_settings(&self, root: &Path) -> VaultSettings {
        match painit_platform::load_vault_config(root) {
            Ok(config) => VaultSettings {
                app: config.app,
                appearance: config.appearance,
                hotkeys: config.hotkeys,
                core_plugins: config.core_plugins,
                bookmarks: config.bookmarks,
                daily_notes: config.daily_notes,
                zk_prefixer: config.zk_prefixer,
                file_recovery: config.file_recovery,
                workspaces: config.workspaces,
                diagnostics: config.diagnostics,
            },
            Err(error) => VaultSettings {
                diagnostics: vec![error.to_string()],
                ..VaultSettings::default()
            },
        }
    }

    fn save_vault_settings(
        &self,
        root: &Path,
        settings: &VaultSettings,
    ) -> Result<(), BackendError> {
        let config = painit_platform::VaultConfig {
            app: settings.app.clone(),
            appearance: settings.appearance.clone(),
            hotkeys: settings.hotkeys.clone(),
            core_plugins: settings.core_plugins.clone(),
            bookmarks: settings.bookmarks.clone(),
            daily_notes: settings.daily_notes.clone(),
            zk_prefixer: settings.zk_prefixer.clone(),
            file_recovery: settings.file_recovery.clone(),
            workspaces: settings.workspaces.clone(),
            diagnostics: Vec::new(),
        };
        painit_platform::write_vault_config(root, &config).map_err(platform_error)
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
        let (notes, attachments) = vault.scan_with_fingerprints().map_err(BackendError::from)?;
        Ok(VaultFingerprintScan { notes, attachments })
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

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), BackendError> {
        self.vault(root)?
            .rename(from, to)
            .map_err(BackendError::from)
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

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Some(root) = vault_root {
            roots.push(root.join(".painit").join("plugins"));
        }
        roots.push(self.global_plugin_root.clone());
        roots
    }

    fn discover_plugins(&self, roots: &[PathBuf]) -> PluginCatalog {
        let report = self.plugin_host.discover(roots);
        let mut descriptors = BTreeMap::new();
        for descriptor in report.plugins() {
            descriptors.insert(descriptor.id().clone(), descriptor.clone());
        }

        // Load declarative packs outside the runtime lock: this performs disk
        // I/O and JSON/TOML parsing.
        let pending: Vec<PluginDescriptor> = {
            let runtime = self.runtime();
            descriptors
                .values()
                .filter(|descriptor| {
                    descriptor.tier() == HostTier::Declarative
                        && !runtime.declarative.contains_key(descriptor.id())
                })
                .cloned()
                .collect()
        };
        let mut loaded = Vec::new();
        let mut failures = Vec::new();
        for descriptor in pending {
            match self.plugin_host.load_declarative(&descriptor) {
                Ok(extension) => loaded.push((descriptor.id().clone(), descriptor, extension)),
                Err(error) => failures.push((descriptor.id().clone(), error.to_string())),
            }
        }

        let mut runtime = self.runtime();
        runtime
            .descriptors
            .retain(|id, _| descriptors.contains_key(id));
        runtime.wasm.retain(|id, _| descriptors.contains_key(id));
        runtime
            .declarative
            .retain(|id, _| descriptors.contains_key(id));
        runtime.enabled.retain(|id| descriptors.contains_key(id));
        runtime
            .diagnostics
            .retain(|id, _| descriptors.contains_key(id));

        for (id, descriptor, extension) in loaded {
            runtime.declarative.insert(id.clone(), extension);
            // Keymaps stay opt-in so a plugin can never silently override core
            // shortcuts.
            if descriptor.declarative_kind() != Some(DeclarativeKind::Keymap) {
                runtime.enabled.insert(id);
            }
        }
        for (id, message) in failures {
            let diagnostics = runtime.diagnostics.entry(id).or_default();
            // Rediscovery retries a broken declarative plugin every time; keep
            // one copy of each error instead of growing the list forever.
            if !diagnostics.contains(&message) {
                diagnostics.push(message);
            }
        }
        runtime.descriptors = descriptors.clone();

        let mut plugins = Vec::new();
        for (id, descriptor) in &descriptors {
            let manifest = descriptor.manifest();
            let enabled = runtime.enabled.contains(id);
            let evaluator = runtime.declarative.get(id);
            let wasm = runtime.wasm.get(id);
            let commands = wasm.map_or_else(Vec::new, |handle| {
                handle.lock().map_or_else(
                    |_| Vec::new(),
                    |plugin| {
                        plugin
                            .commands()
                            .map(|command| PluginCommand {
                                id: command.id.clone(),
                                title: command.title.clone(),
                            })
                            .collect()
                    },
                )
            });
            let details = evaluator.map_or_else(Vec::new, declarative_details);
            let mut diagnostics = runtime.diagnostics.get(id).cloned().unwrap_or_default();
            if let Some(handle) = wasm
                && let Ok(plugin) = handle.lock()
            {
                diagnostics.extend(plugin.diagnostics().iter().cloned());
                for log in plugin.logs() {
                    diagnostics.push(format!("{:?}: {}", log.level, log.message));
                }
            }
            plugins.push(PluginSummary {
                id: id.clone(),
                name: manifest.name.clone(),
                version: manifest.version.clone(),
                tier: match descriptor.tier() {
                    HostTier::Declarative => PluginTier::Declarative,
                    HostTier::Wasm => PluginTier::Wasm,
                },
                kind: descriptor
                    .declarative_kind()
                    .map(|kind| kind.as_str().to_owned())
                    .or_else(|| {
                        descriptor
                            .entry_point()
                            .and_then(|entry| entry.file_name())
                            .and_then(|name| name.to_str())
                            .map(ToOwned::to_owned)
                    }),
                description: manifest.description.clone(),
                capabilities: manifest.capabilities.clone(),
                enabled,
                commands,
                details,
                diagnostics,
            });
        }
        plugins.sort_by(|left, right| left.id.cmp(&right.id));
        let diagnostics = report
            .diagnostics()
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.path.display(), diagnostic.message))
            .collect();
        PluginCatalog {
            plugins,
            diagnostics,
        }
    }

    fn set_plugin_enabled(&self, id: &PluginId, toggle: PluginToggle) -> Result<(), BackendError> {
        let descriptor = {
            let runtime = self.runtime();
            runtime
                .descriptors
                .get(id)
                .cloned()
                .ok_or_else(|| BackendError::Plugin {
                    plugin: id.clone(),
                    message: format!("plugin `{id}` was not discovered"),
                })?
        };
        match toggle {
            PluginToggle::Disable => {
                let mut runtime = self.runtime();
                runtime.enabled.remove(id);
                runtime.wasm.remove(id);
            }
            PluginToggle::Enable => match descriptor.tier() {
                HostTier::Declarative => {
                    let already_loaded = {
                        let runtime = self.runtime();
                        runtime.declarative.contains_key(id)
                    };
                    if !already_loaded {
                        let extension =
                            self.plugin_host
                                .load_declarative(&descriptor)
                                .map_err(|error| BackendError::Plugin {
                                    plugin: id.clone(),
                                    message: error.to_string(),
                                })?;
                        let mut runtime = self.runtime();
                        runtime.declarative.insert(id.clone(), extension);
                    }
                    self.runtime().enabled.insert(id.clone());
                }
                HostTier::Wasm => {
                    let needs_load = {
                        let runtime = self.runtime();
                        !runtime.wasm.contains_key(id)
                    };
                    if needs_load {
                        // Explicit user enable is the consent step: grant exactly the
                        // manifest-requested capabilities, never a broader set.
                        let grant = CapabilityGrant::new(
                            id.clone(),
                            descriptor.manifest().capabilities.clone(),
                        );
                        let mut plugin = self
                            .plugin_host
                            .load_wasm(&descriptor, grant, PluginLimits::default())
                            .map_err(|error| BackendError::Plugin {
                                plugin: id.clone(),
                                message: error.to_string(),
                            })?;
                        plugin.init().map_err(|error| BackendError::Plugin {
                            plugin: id.clone(),
                            message: error.to_string(),
                        })?;
                        let mut runtime = self.runtime();
                        runtime
                            .wasm
                            .insert(id.clone(), Arc::new(Mutex::new(plugin)));
                    }
                    self.runtime().enabled.insert(id.clone());
                }
            },
        }
        Ok(())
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
}

/// Watcher adapter implementing the UI change-feed port.
struct WatcherFeed {
    watcher: VaultWatcher,
}

impl std::fmt::Debug for WatcherFeed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WatcherFeed")
            .finish_non_exhaustive()
    }
}

impl ChangeFeed for WatcherFeed {
    fn drain(&self) -> Result<VaultChangeBatch, String> {
        self.watcher
            .drain_changes()
            .map_err(|error| error.to_string())
    }

    fn wait_changed(&self, timeout: Duration) -> Result<VaultChangeBatch, String> {
        self.watcher
            .wait_for_change(timeout)
            .map_err(|error| error.to_string())
    }

    fn reseed_known_notes(&self, notes: &[NotePath]) {
        self.watcher.reseed_known_notes(notes.iter().cloned());
    }
}

/// Converts a platform adapter failure into the UI backend error.
fn platform_error(error: PlatformError) -> BackendError {
    match error {
        PlatformError::ProjectDirsUnavailable => BackendError::ProjectDirsUnavailable,
        PlatformError::InvalidVaultRoot { path, reason } => BackendError::InvalidPath {
            message: format!("vault root `{}` is invalid: {reason}", path.display()),
        },
        PlatformError::VaultPathEscape { path } => BackendError::PathEscape { path },
        PlatformError::Io { context, message } => BackendError::Io { context, message },
        PlatformError::Config { message } => BackendError::Config { message },
        PlatformError::IndexCache { message } => BackendError::Io {
            context: "access index cache",
            message,
        },
        PlatformError::WatcherUnavailable { message } => BackendError::Watcher { message },
        PlatformError::UnsupportedDesktopFeature { feature } => {
            BackendError::Unsupported { feature }
        }
    }
}

/// Reads `app.json`'s `trashOption` for a deletion, falling back to the OS
/// trash when the file is missing or unreadable so a broken config never turns
/// a delete into a permanent one.
fn delete_trash_option(root: &Path) -> TrashOption {
    match painit_platform::load_app_config(root) {
        Ok(app) => app.trash(),
        Err(error) => {
            tracing::warn!(
                %error,
                vault = %root.display(),
                "vault app settings unreadable; deleting with the system trash"
            );
            TrashOption::default()
        }
    }
}

/// Produces human-readable plugin details for the settings view.
fn declarative_details(extension: &DeclarativeExtension) -> Vec<String> {
    match extension {
        DeclarativeExtension::Theme(theme) => theme
            .colors
            .iter()
            .map(|(token, value)| format!("{token} = {value}"))
            .collect(),
        DeclarativeExtension::Keymap(keymap) => keymap
            .bindings
            .iter()
            .map(|binding| {
                format!(
                    "[override] {} → {}",
                    binding.command,
                    binding.keys.join(", ")
                )
            })
            .collect(),
        DeclarativeExtension::Snippets(snippets) => snippets
            .snippets
            .iter()
            .map(|snippet| {
                snippet.description.as_ref().map_or_else(
                    || format!("{} → {}", snippet.trigger, snippet.body),
                    |description| format!("{} → {description}", snippet.trigger),
                )
            })
            .collect(),
    }
}

/// Resolves the user-global plugin directory, falling back to the data directory.
#[must_use]
pub(crate) fn global_plugin_root(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::fs;

    use painit_core::settings::TrashOption;
    use tempfile::TempDir;

    use super::{DesktopBackend, delete_trash_option};

    #[test]
    fn delete_trash_option_reads_app_json_and_defaults_to_system() {
        let directory = TempDir::new().expect("temporary vault");
        fs::create_dir_all(directory.path().join(".painit")).expect(".painit");
        let path = directory.path().join(".painit/app.json");

        assert_eq!(
            delete_trash_option(directory.path()),
            TrashOption::System
        );

        fs::write(&path, r#"{"trashOption":"local"}"#).expect("write local trash option");
        assert_eq!(delete_trash_option(directory.path()), TrashOption::Local);

        fs::write(&path, r#"{"trashOption":"none"}"#).expect("write none trash option");
        assert_eq!(delete_trash_option(directory.path()), TrashOption::None);

        fs::write(&path, "not json").expect("write broken app json");
        assert_eq!(
            delete_trash_option(directory.path()),
            TrashOption::System
        );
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
}
