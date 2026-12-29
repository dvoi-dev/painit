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
use painit_core::settings::TrashOption;
use painit_core::spellcheck::{DictionaryFiles, DictionaryInfo};
use painit_core::{
    CapabilityGrant, CommandId, ContentDigest, FileFingerprint, IndexCacheSnapshot, NoteContent,
    NoteFileMetadata, NotePath, PluginId, UiEvent, UiPanel, VaultChangeBatch, VaultError,
    VaultWindowState,
};
use painit_platform::{
    FsVault, IndexCacheStore, PlatformError, PluginPermission, PluginPermissions, VaultLayout,
    VaultWatcher, WatcherOptions,
};
use painit_plugin_host::{
    DeclarativeExtension, DeclarativeKind, PluginDescriptor, PluginHost, PluginHostError,
    PluginLimits, PluginTier as HostTier, PluginVault, PluginVaultError, WasmPackage, WasmPlugin,
};
use painit_ui::backend::{
    AppUpdateInfo, AppUpdateInstalled, AudioPlaybackStatus as UiAudioPlaybackStatus,
    AudioRecording, BackendError, ChangeFeed, DownloadedFile, ObsidianPluginManifest,
    PluginCatalog, PluginCommand, PluginInstall, PluginKeyBinding, PluginSnippet, PluginSummary,
    PluginTier, PluginToggle, RecordingOwner, RecoverySnapshot, ThemeDefinition, UiBackend,
    UpdateNotes as UiUpdateNotes, VaultFingerprintScan, VaultScan, VaultSettings, VaultTheme,
};

use painit_core::ports::{VaultScanner, VaultStorage};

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

/// Loaded plugin state guarded by a mutex.
#[derive(Default)]
struct PluginRuntime {
    descriptors: BTreeMap<PluginId, PluginDescriptor>,
    declarative: BTreeMap<PluginId, DeclarativeExtension>,
    /// Entry-file digest of each loaded declarative extension.
    declarative_digests: BTreeMap<PluginId, ContentDigest>,
    wasm: BTreeMap<PluginId, Arc<Mutex<WasmPlugin>>>,
    /// Manifest and entry-file digest of each loaded Wasm package.
    wasm_digests: BTreeMap<PluginId, ContentDigest>,
    /// The vault each loaded Wasm plugin was given, so switching vaults
    /// restarts it against the new root.
    wasm_roots: BTreeMap<PluginId, Option<PathBuf>>,
    enabled: BTreeSet<PluginId>,
    diagnostics: BTreeMap<PluginId, Vec<String>>,
}

/// One discovery or load failure recorded while refreshing the plugin catalog.
type PluginFailure = (PluginId, String);

/// A declarative extension loaded during discovery with its entry digest.
type LoadedDeclarative = (PluginId, DeclarativeExtension, ContentDigest);

/// A Wasm plugin restored during discovery with its package digest.
type RestoredWasm = (PluginId, WasmPlugin, ContentDigest);

/// Removes one plugin's loaded Wasm and declarative state from the runtime.
fn remove_loaded_plugin(runtime: &mut PluginRuntime, id: &PluginId) {
    remove_loaded_wasm(runtime, id);
    runtime.declarative.remove(id);
    runtime.declarative_digests.remove(id);
}

/// Removes one plugin's loaded Wasm state from the runtime.
fn remove_loaded_wasm(runtime: &mut PluginRuntime, id: &PluginId) {
    runtime.wasm.remove(id);
    runtime.wasm_roots.remove(id);
    runtime.wasm_digests.remove(id);
}

/// Limits for plugins in the desktop app. A session has no natural end and
/// every panel keystroke costs fuel, so there is no lifetime fuel budget; the
/// per-call fuel and epoch limits still bound each call.
fn desktop_plugin_limits() -> PluginLimits {
    PluginLimits {
        max_cumulative_fuel: None,
        ..PluginLimits::default()
    }
}

/// Stands in while there is no vault. A write must fail rather than report
/// success for a note that is never saved.
#[derive(Debug)]
struct UnavailableVault;

impl PluginVault for UnavailableVault {
    fn read(&self, _path: &str) -> Option<String> {
        None
    }

    fn write(&self, _path: &str, _content: &str) -> Result<(), PluginVaultError> {
        Err(PluginVaultError::WriteFailed {
            message: "no vault is available".to_owned(),
        })
    }

    fn list(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Platform-backed vault access for Wasm plugin imports.
#[derive(Debug)]
struct FsPluginVault {
    vault: FsVault,
}

impl FsPluginVault {
    const fn new(vault: FsVault) -> Self {
        Self { vault }
    }

    fn note_path(path: &str) -> Result<NotePath, PluginVaultError> {
        let parsed = NotePath::parse(path).map_err(|_| PluginVaultError::InvalidPath {
            path: path.to_owned(),
        })?;
        if parsed
            .as_str()
            .split('/')
            .any(painit_platform::is_internal_directory_name)
        {
            return Err(PluginVaultError::InvalidPath {
                path: parsed.as_str().to_owned(),
            });
        }
        Ok(parsed)
    }

    fn write_note_path(path: &str) -> Result<NotePath, PluginVaultError> {
        let parsed = Self::note_path(path)?;
        if painit_core::is_hidden_vault_path(parsed.as_str()) {
            return Err(PluginVaultError::InvalidPath {
                path: parsed.as_str().to_owned(),
            });
        }
        Ok(parsed)
    }
}

impl PluginVault for FsPluginVault {
    fn read(&self, path: &str) -> Option<String> {
        let path = Self::note_path(path).ok()?;
        VaultStorage::read(&self.vault, &path)
            .ok()
            .map(NoteContent::into_string)
    }

    fn write(&self, path: &str, content: &str) -> Result<(), PluginVaultError> {
        let path = Self::write_note_path(path)?;
        VaultStorage::write_atomically(&self.vault, &path, &NoteContent::new(content))
            .map(|_| ())
            .map_err(|error| PluginVaultError::WriteFailed {
                message: error.to_string(),
            })
    }

    fn list(&self) -> Vec<String> {
        VaultScanner::scan(&self.vault).map_or_else(
            |_| Vec::new(),
            |paths| {
                paths
                    .into_iter()
                    .map(|path| path.as_str().to_owned())
                    .collect()
            },
        )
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
            config_dir: None,
            data_dir: None,
            index_cache: None,
            runtime: Mutex::new(PluginRuntime::default()),
            plugin_mutations: Mutex::new(()),
            vaults: Mutex::new(BTreeMap::new()),
            audio: painit_platform::AudioHost::new(std::env::temp_dir().join("painit-recordings")),
        }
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

    fn plugin_permissions(&self) -> Result<PluginPermissions, PlatformError> {
        self.data_dir.as_deref().map_or_else(
            || Ok(PluginPermissions::default()),
            painit_platform::load_plugin_permissions,
        )
    }

    /// Starts a plugin from files that were already read and checked.
    fn start_wasm(
        &self,
        package: &WasmPackage,
        permission: &PluginPermission,
        vault_root: Option<&Path>,
    ) -> Result<WasmPlugin, PluginHostError> {
        let grant =
            CapabilityGrant::new(permission.plugin.clone(), permission.capabilities.clone());
        let mut plugin = self.plugin_host.load_package_with_vault(
            package,
            grant,
            desktop_plugin_limits(),
            self.plugin_vault(vault_root),
        )?;
        plugin.init()?;
        Ok(plugin)
    }

    fn plugin_vault(&self, vault_root: Option<&Path>) -> Arc<dyn PluginVault> {
        let Some(root) = vault_root else {
            return Arc::new(UnavailableVault);
        };
        match self.vault(root) {
            Ok(vault) => Arc::new(FsPluginVault::new(vault)),
            Err(error) => {
                tracing::warn!(%error, "plugin vault access is unavailable");
                Arc::new(UnavailableVault)
            }
        }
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

    fn runtime(&self) -> MutexGuard<'_, PluginRuntime> {
        match self.runtime.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn plugin_mutation(&self) -> MutexGuard<'_, ()> {
        match self.plugin_mutations.lock() {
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

    /// Drops loaded instances whose descriptor, vault root, or entry file no
    /// longer matches, returning the digests of the Wasm instances still loaded.
    fn reconcile_plugin_instances(
        &self,
        descriptors: &BTreeMap<PluginId, PluginDescriptor>,
        vault_root: Option<&Path>,
    ) -> Vec<(PluginId, ContentDigest)> {
        let mut runtime = self.runtime();
        let stale: Vec<PluginId> = runtime
            .descriptors
            .iter()
            .filter(|(id, loaded)| descriptors.get(*id) != Some(*loaded))
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            remove_loaded_plugin(&mut runtime, &id);
            runtime.diagnostics.remove(&id);
        }
        let relocated: Vec<PluginId> = runtime
            .wasm_roots
            .iter()
            .filter(|(id, loaded_root)| {
                runtime.wasm.contains_key(*id) && loaded_root.as_deref() != vault_root
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in relocated {
            remove_loaded_wasm(&mut runtime, &id);
        }
        runtime
            .wasm_digests
            .iter()
            .filter(|(id, _)| runtime.wasm.contains_key(*id))
            .map(|(id, digest)| (id.clone(), *digest))
            .collect()
    }

    /// Drops loaded Wasm instances whose entry file changed, so restoration can
    /// reload them or ask the user again.
    fn drop_replaced_wasm(
        &self,
        descriptors: &BTreeMap<PluginId, PluginDescriptor>,
        loaded_wasm_digests: Vec<(PluginId, ContentDigest)>,
    ) -> Vec<PluginFailure> {
        let mut failures = Vec::new();
        let mut replaced = Vec::new();
        for (id, loaded_digest) in loaded_wasm_digests {
            let Some(descriptor) = descriptors.get(&id) else {
                continue;
            };
            match WasmPackage::read(descriptor) {
                Ok(package) if package.digest() == loaded_digest => {}
                Ok(_) => replaced.push(id),
                Err(error) => {
                    failures.push((id.clone(), error.to_string()));
                    replaced.push(id);
                }
            }
        }
        if !replaced.is_empty() {
            let mut runtime = self.runtime();
            for id in replaced {
                remove_loaded_wasm(&mut runtime, &id);
            }
        }
        failures
    }

    /// Loads declarative packs that are not loaded or whose entry file changed.
    fn load_changed_declarative(
        &self,
        descriptors: &BTreeMap<PluginId, PluginDescriptor>,
    ) -> (Vec<LoadedDeclarative>, Vec<PluginFailure>) {
        let declarative_checks: Vec<(PluginDescriptor, Option<ContentDigest>)> = {
            let runtime = self.runtime();
            descriptors
                .values()
                .filter(|descriptor| descriptor.tier() == HostTier::Declarative)
                .map(|descriptor| {
                    let loaded = runtime.declarative_digests.get(descriptor.id()).copied();
                    (descriptor.clone(), loaded)
                })
                .collect()
        };
        let mut pending = Vec::new();
        let mut stale_declarative = Vec::new();
        for (descriptor, loaded_digest) in declarative_checks {
            let unchanged = loaded_digest.is_some_and(|loaded| {
                descriptor
                    .entry_digest()
                    .is_ok_and(|current| current == loaded)
            });
            if !unchanged {
                if loaded_digest.is_some() {
                    stale_declarative.push(descriptor.id().clone());
                }
                pending.push(descriptor);
            }
        }
        if !stale_declarative.is_empty() {
            let mut runtime = self.runtime();
            for id in stale_declarative {
                runtime.declarative.remove(&id);
                runtime.declarative_digests.remove(&id);
            }
        }
        let mut loaded = Vec::new();
        let mut failures = Vec::new();
        for descriptor in pending {
            match self.plugin_host.load_declarative_with_digest(&descriptor) {
                Ok((extension, digest)) => {
                    loaded.push((descriptor.id().clone(), extension, digest));
                }
                Err(error) => failures.push((descriptor.id().clone(), error.to_string())),
            }
        }
        (loaded, failures)
    }

    /// Restores Wasm plugins the vault's `community-plugins.json` still enables.
    fn restore_wasm_plugins(
        &self,
        vault_root: Option<&Path>,
        descriptors: &BTreeMap<PluginId, PluginDescriptor>,
        persisted: Option<&BTreeSet<PluginId>>,
        extra_diagnostics: &mut Vec<String>,
    ) -> (BTreeSet<PluginId>, Vec<RestoredWasm>, Vec<PluginFailure>) {
        let wasm_restore: Vec<PluginDescriptor> = {
            let runtime = self.runtime();
            persisted.map_or_else(Vec::new, |enabled| {
                descriptors
                    .values()
                    .filter(|descriptor| {
                        descriptor.tier() == HostTier::Wasm
                            && enabled.contains(descriptor.id())
                            && !runtime.wasm.contains_key(descriptor.id())
                    })
                    .cloned()
                    .collect()
            })
        };
        let permissions = if wasm_restore.is_empty() {
            PluginPermissions::default()
        } else {
            self.plugin_permissions().unwrap_or_else(|error| {
                extra_diagnostics.push(format!("plugin permissions: {error}"));
                PluginPermissions::default()
            })
        };
        let mut waiting = BTreeSet::new();
        let mut restored_wasm = Vec::new();
        let mut failures = Vec::new();
        for descriptor in wasm_restore {
            let id = descriptor.id().clone();
            // The vault only lists what it wants. The user decides (ADR-0011).
            let package = match WasmPackage::read(&descriptor) {
                Ok(package) => package,
                Err(error) => {
                    failures.push((id, error.to_string()));
                    continue;
                }
            };
            let permission = permission_for(&descriptor, &package);
            if !permissions.allow(&permission) {
                waiting.insert(id);
                continue;
            }
            let digest = permission.digest;
            match self.start_wasm(&package, &permission, vault_root) {
                Ok(plugin) => restored_wasm.push((id, plugin, digest)),
                Err(error) => failures.push((id, error.to_string())),
            }
        }
        (waiting, restored_wasm, failures)
    }

    fn discover_plugins_unlocked(
        &self,
        vault_root: Option<&Path>,
        roots: &[PathBuf],
    ) -> PluginCatalog {
        let report = self.plugin_host.discover(roots);
        let mut descriptors = BTreeMap::new();
        for descriptor in report.plugins() {
            descriptors.insert(descriptor.id().clone(), descriptor.clone());
        }

        let mut extra_diagnostics = Vec::new();
        let persisted: Option<BTreeSet<PluginId>> =
            vault_root.and_then(|root| match painit_platform::load_community_plugins(root) {
                Ok(Some(ids)) => Some(ids.into_iter().collect()),
                Ok(None) => None,
                Err(error) => {
                    extra_diagnostics.push(format!("community-plugins.json: {error}"));
                    None
                }
            });

        // A plugin with the same id can come from another vault or another
        // version. Its loaded code must not outlive its descriptor.
        let loaded_wasm_digests = self.reconcile_plugin_instances(&descriptors, vault_root);
        let mut failures = self.drop_replaced_wasm(&descriptors, loaded_wasm_digests);
        let (loaded, declarative_failures) = self.load_changed_declarative(&descriptors);
        failures.extend(declarative_failures);
        let (waiting, restored_wasm, wasm_failures) = self.restore_wasm_plugins(
            vault_root,
            &descriptors,
            persisted.as_ref(),
            &mut extra_diagnostics,
        );
        failures.extend(wasm_failures);

        let mut runtime = self.runtime();
        runtime
            .descriptors
            .retain(|id, _| descriptors.contains_key(id));
        runtime.wasm.retain(|id, _| descriptors.contains_key(id));
        runtime
            .wasm_roots
            .retain(|id, _| descriptors.contains_key(id));
        runtime
            .wasm_digests
            .retain(|id, _| descriptors.contains_key(id));
        runtime
            .declarative
            .retain(|id, _| descriptors.contains_key(id));
        runtime
            .declarative_digests
            .retain(|id, _| descriptors.contains_key(id));
        runtime
            .diagnostics
            .retain(|id, _| descriptors.contains_key(id));

        for (id, extension, digest) in loaded {
            runtime.declarative.insert(id.clone(), extension);
            runtime.declarative_digests.insert(id.clone(), digest);
            runtime.diagnostics.remove(&id);
        }
        for (id, plugin, digest) in restored_wasm {
            runtime
                .wasm_roots
                .insert(id.clone(), vault_root.map(Path::to_path_buf));
            runtime.wasm_digests.insert(id.clone(), digest);
            runtime
                .wasm
                .insert(id.clone(), Arc::new(Mutex::new(plugin)));
            runtime.diagnostics.remove(&id);
        }
        for (id, message) in failures {
            let diagnostics = runtime.diagnostics.entry(id).or_default();
            // Rediscovery retries a broken plugin every time; keep one copy
            // of each error instead of growing the list forever.
            if !diagnostics.contains(&message) {
                diagnostics.push(message);
            }
        }

        // The persisted array is authoritative when it exists; without it,
        // declarative packs other than keymaps keep their opt-out default.
        runtime.enabled = persisted.map_or_else(
            || {
                descriptors
                    .values()
                    .filter(|descriptor| {
                        descriptor.tier() == HostTier::Declarative
                            && descriptor.declarative_kind() != Some(DeclarativeKind::Keymap)
                            && runtime.declarative.contains_key(descriptor.id())
                    })
                    .map(|descriptor| descriptor.id().clone())
                    .collect()
            },
            |enabled| {
                enabled
                    .into_iter()
                    .filter(|id| {
                        descriptors
                            .get(id)
                            .is_some_and(|descriptor| match descriptor.tier() {
                                HostTier::Declarative => runtime.declarative.contains_key(id),
                                HostTier::Wasm => runtime.wasm.contains_key(id),
                            })
                    })
                    .collect()
            },
        );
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
                needs_permission: waiting.contains(id),
                commands,
                details,
                diagnostics,
            });
        }
        plugins.sort_by(|left, right| left.id.cmp(&right.id));
        let mut diagnostics: Vec<String> = report
            .diagnostics()
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.path.display(), diagnostic.message))
            .collect();
        diagnostics.extend(extra_diagnostics);
        PluginCatalog {
            plugins,
            diagnostics,
        }
    }

    fn set_plugin_enabled_unlocked(
        &self,
        vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), BackendError> {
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
                remove_loaded_plugin(&mut runtime, id);
            }
            PluginToggle::Enable => match descriptor.tier() {
                HostTier::Declarative => {
                    let current_digest =
                        descriptor
                            .entry_digest()
                            .map_err(|error| BackendError::Plugin {
                                plugin: id.clone(),
                                message: error.to_string(),
                            })?;
                    let needs_load = {
                        let runtime = self.runtime();
                        !runtime.declarative.contains_key(id)
                            || runtime.declarative_digests.get(id) != Some(&current_digest)
                    };
                    if needs_load {
                        let (extension, digest) = self
                            .plugin_host
                            .load_declarative_with_digest(&descriptor)
                            .map_err(|error| BackendError::Plugin {
                                plugin: id.clone(),
                                message: error.to_string(),
                            })?;
                        let mut runtime = self.runtime();
                        runtime.declarative.insert(id.clone(), extension);
                        runtime.declarative_digests.insert(id.clone(), digest);
                        runtime.diagnostics.remove(id);
                    }
                    let mut runtime = self.runtime();
                    runtime.enabled.insert(id.clone());
                    runtime.diagnostics.remove(id);
                }
                HostTier::Wasm => {
                    let needs_load = {
                        let runtime = self.runtime();
                        !runtime.wasm.contains_key(id)
                    };
                    if needs_load {
                        // Explicit user enable is the consent step: grant exactly the
                        // capabilities of the manifest the user saw, for exactly
                        // the files that are started here.
                        let plugin_error = |message: String| BackendError::Plugin {
                            plugin: id.clone(),
                            message,
                        };
                        let package = WasmPackage::read(&descriptor)
                            .map_err(|error| plugin_error(error.to_string()))?;
                        let permission = permission_for(&descriptor, &package);
                        let digest = permission.digest;
                        let plugin = self
                            .start_wasm(&package, &permission, vault_root)
                            .map_err(|error| plugin_error(error.to_string()))?;
                        if let Some(data_dir) = self.data_dir.as_deref() {
                            painit_platform::save_plugin_permission(data_dir, permission)
                                .map_err(platform_error)?;
                        }
                        let mut runtime = self.runtime();
                        runtime
                            .wasm_roots
                            .insert(id.clone(), vault_root.map(Path::to_path_buf));
                        runtime.wasm_digests.insert(id.clone(), digest);
                        runtime
                            .wasm
                            .insert(id.clone(), Arc::new(Mutex::new(plugin)));
                        runtime.diagnostics.remove(id);
                    }
                    let mut runtime = self.runtime();
                    runtime.enabled.insert(id.clone());
                    runtime.diagnostics.remove(id);
                }
            },
        }
        if let Some(root) = vault_root {
            // The file can also name plugins that are not installed here or
            // failed to load. Those stay as they are.
            let persisted =
                painit_platform::load_community_plugins(root).map_err(platform_error)?;
            let enabled: Vec<PluginId> = persisted.map_or_else(
                || self.runtime().enabled.iter().cloned().collect(),
                |mut ids| {
                    ids.retain(|existing| existing != id);
                    if matches!(toggle, PluginToggle::Enable) {
                        ids.push(id.clone());
                    }
                    ids
                },
            );
            painit_platform::write_community_plugins(root, &enabled).map_err(platform_error)?;
        }
        Ok(())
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
                templates: config.templates,
                backlink: config.backlink,
                workspace: config.workspace,
                command_palette: config.command_palette,
                switcher: config.switcher,
                types: config.types,
                diagnostics: config.diagnostics,
            },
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
            templates: settings.templates.clone(),
            backlink: settings.backlink.clone(),
            workspace: settings.workspace.clone(),
            command_palette: settings.command_palette.clone(),
            switcher: settings.switcher.clone(),
            types: settings.types.clone(),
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

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        let mut roots = Vec::new();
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
        source: &Path,
        expected: Option<&PluginId>,
    ) -> Result<PluginInstall, BackendError> {
        let _guard = self.plugin_mutation();
        let root = vault_root.ok_or_else(|| BackendError::InvalidRequest {
            message: "Open a vault to install plugins".to_owned(),
        })?;
        install_plugin_from_folder(root, &self.plugin_host, source, expected)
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
                .filter(|(_, handle)| {
                    handle.lock().is_ok_and(|plugin| {
                        plugin
                            .manifest()
                            .requests(painit_core::Capability::MarkdownTransform)
                    })
                })
                .map(|(id, handle)| (id.clone(), Arc::clone(handle)))
                .collect();
            handles.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
            handles
        };
        let mut text = source.to_owned();
        for (id, handle) in handles {
            let mut plugin = Self::lock_wasm(&id, &handle)?;
            text = plugin
                .transform_markdown(&text)
                .map_err(|error| BackendError::Plugin {
                    plugin: id,
                    message: error.to_string(),
                })?;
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
                .filter(|(_, handle)| {
                    handle.lock().is_ok_and(|plugin| {
                        plugin
                            .manifest()
                            .requests(painit_core::Capability::MarkdownTransform)
                    })
                })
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

/// Replaces fenced blocks of claimed languages with each plugin's Markdown.
fn apply_code_block_renderers(
    source: &str,
    languages: &[String],
    mut render: impl FnMut(&str, &str) -> Result<String, String>,
) -> String {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut out = String::with_capacity(source.len());
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        let trimmed = line.trim_start();
        if let Some((marker, marker_len, info)) = code_fence_open(trimmed)
            && let Some(end) =
                find_code_fence_close(&lines, index.saturating_add(1), marker, marker_len)
        {
            let language = info.split_whitespace().next().unwrap_or_default();
            if languages
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(language))
            {
                let block = lines
                    .get(index.saturating_add(1)..end)
                    .unwrap_or_default()
                    .join("\n");
                match render(language, &block) {
                    Ok(markdown) => {
                        out.push_str(markdown.trim_end_matches('\n'));
                        if end.saturating_add(1) < lines.len() {
                            out.push('\n');
                        }
                        index = end.saturating_add(1);
                        continue;
                    }
                    Err(message) => {
                        out.push_str("> **Plugin error:** ");
                        out.push_str(
                            message
                                .lines()
                                .next()
                                .unwrap_or("code block renderer failed"),
                        );
                        out.push_str("\n\n");
                        push_source_lines(&mut out, &lines, index, end);
                        if end.saturating_add(1) < lines.len() {
                            out.push('\n');
                        }
                        index = end.saturating_add(1);
                        continue;
                    }
                }
            }
        }
        out.push_str(line);
        if index.saturating_add(1) < lines.len() {
            out.push('\n');
        }
        index = index.saturating_add(1);
    }
    out
}

fn code_fence_open(line: &str) -> Option<(char, usize, &str)> {
    let marker = line.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = line.chars().take_while(|ch| *ch == marker).count();
    if count < 3 {
        return None;
    }
    let info = line.get(count..)?.trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    Some((marker, count, info))
}

fn find_code_fence_close(
    lines: &[&str],
    start: usize,
    marker: char,
    marker_len: usize,
) -> Option<usize> {
    let mut index = start;
    while let Some(line) = lines.get(index) {
        let trimmed = line.trim_start();
        let count = trimmed.chars().take_while(|ch| *ch == marker).count();
        if count >= marker_len
            && trimmed
                .get(count..)
                .is_some_and(|rest| rest.trim().is_empty())
        {
            return Some(index);
        }
        index = index.saturating_add(1);
    }
    None
}

fn push_source_lines(out: &mut String, lines: &[&str], start: usize, end: usize) {
    let mut index = start;
    while index <= end {
        let Some(line) = lines.get(index) else {
            break;
        };
        if index > start {
            out.push('\n');
        }
        out.push_str(line);
        index = index.saturating_add(1);
    }
}

/// Converts a platform adapter failure into the UI backend error.
fn update_error(error: &painit_platform::UpdateError) -> BackendError {
    BackendError::Update {
        message: error.to_string(),
    }
}

/// Largest number of files copied into a vault from an installed plugin folder.
const MAX_INSTALLED_PLUGIN_FILES: usize = 1024;
/// Largest total bytes copied into a vault from an installed plugin folder.
const MAX_INSTALLED_PLUGIN_BYTES: u64 = 64 * 1024 * 1024;

/// Installs one valid plugin folder into `<vault>/.painit/plugins/<id>/`.
///
/// A staging directory receives the copy first; an existing copy is moved
/// aside and restored if the staging rename fails, so a failed update never
/// leaves a half-written plugin behind.
fn install_plugin_from_folder(
    root: &Path,
    host: &PluginHost,
    source: &Path,
    expected: Option<&PluginId>,
) -> Result<PluginInstall, BackendError> {
    let source = std::fs::canonicalize(source).map_err(|error| BackendError::Io {
        context: "read plugin folder",
        message: error.to_string(),
    })?;
    if !source.is_dir() || !source.join("plugin.toml").is_file() {
        return Err(BackendError::InvalidRequest {
            message: "Plugin folder must contain a plugin.toml manifest".to_owned(),
        });
    }
    let report = host.discover(std::slice::from_ref(&source));
    if let Some(diagnostic) = report.diagnostics().first() {
        return Err(BackendError::InvalidRequest {
            message: diagnostic.message.clone(),
        });
    }
    let descriptors = report.plugins();
    let [descriptor] = descriptors else {
        return Err(BackendError::InvalidRequest {
            message: "Choose a folder containing one plugin.toml".to_owned(),
        });
    };
    let id = descriptor.id().clone();
    if let Some(expected) = expected
        && expected != &id
    {
        return Err(BackendError::InvalidRequest {
            message: format!("Folder contains plugin `{id}`, not `{expected}`"),
        });
    }

    let layout = VaultLayout::new(root).map_err(platform_error)?;
    let plugins_root = layout.plugins_dir();
    layout
        .ensure_real_directory_inside(&plugins_root)
        .map_err(|error| match error {
            PlatformError::InvalidVaultPath { .. } => BackendError::InvalidRequest {
                message: format!("Plugin directory `{}` is a symlink", plugins_root.display()),
            },
            other => platform_error(other),
        })?;
    let destination = plugins_root.join(id.as_str());
    layout.ensure_inside(&destination).map_err(platform_error)?;
    if destination.exists() {
        let installed = std::fs::canonicalize(&destination).map_err(|error| BackendError::Io {
            context: "read installed plugin",
            message: error.to_string(),
        })?;
        if source == installed || source.starts_with(&installed) {
            return Err(BackendError::InvalidRequest {
                message: "That folder is already the installed copy of this plugin".to_owned(),
            });
        }
    }
    std::fs::create_dir_all(&plugins_root).map_err(|error| BackendError::Io {
        context: "create plugin folder",
        message: error.to_string(),
    })?;

    let suffix = std::process::id();
    let staging = plugins_root.join(format!(".install-{}-{suffix}", id.as_str()));
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    if let Err(error) = copy_plugin_directory(&source, &staging, &mut files, &mut bytes) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }

    let updated = destination.exists();
    let backup = plugins_root.join(format!(".backup-{}-{suffix}", id.as_str()));
    if backup.exists() {
        let _ = std::fs::remove_dir_all(&backup);
    }
    if updated && let Err(error) = std::fs::rename(&destination, &backup) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(BackendError::Io {
            context: "prepare plugin update",
            message: error.to_string(),
        });
    }
    if let Err(error) = std::fs::rename(&staging, &destination) {
        let _ = std::fs::remove_dir_all(&staging);
        if updated {
            let _ = std::fs::rename(&backup, &destination);
        }
        return Err(BackendError::Io {
            context: "install plugin",
            message: error.to_string(),
        });
    }
    if updated {
        let _ = std::fs::remove_dir_all(&backup);
    }
    Ok(PluginInstall {
        id,
        name: descriptor.manifest().name.clone(),
        updated,
    })
}

fn copy_plugin_directory(
    source: &Path,
    destination: &Path,
    files: &mut usize,
    bytes: &mut u64,
) -> Result<(), BackendError> {
    std::fs::create_dir_all(destination).map_err(|error| BackendError::Io {
        context: "create plugin folder",
        message: error.to_string(),
    })?;
    let entries = std::fs::read_dir(source).map_err(|error| BackendError::Io {
        context: "read plugin folder",
        message: error.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| BackendError::Io {
            context: "read plugin folder",
            message: error.to_string(),
        })?;
        let file_type = entry.file_type().map_err(|error| BackendError::Io {
            context: "read plugin folder",
            message: error.to_string(),
        })?;
        if file_type.is_symlink() {
            continue;
        }
        let target = destination.join(entry.file_name());
        if file_type.is_dir() {
            copy_plugin_directory(&entry.path(), &target, files, bytes)?;
        } else if file_type.is_file() {
            *files = files.saturating_add(1);
            if *files > MAX_INSTALLED_PLUGIN_FILES {
                return Err(BackendError::InvalidRequest {
                    message: format!("Plugin has more than {MAX_INSTALLED_PLUGIN_FILES} files"),
                });
            }
            let length = entry
                .metadata()
                .map_err(|error| BackendError::Io {
                    context: "read plugin file",
                    message: error.to_string(),
                })?
                .len();
            *bytes = bytes.saturating_add(length);
            if *bytes > MAX_INSTALLED_PLUGIN_BYTES {
                return Err(BackendError::InvalidRequest {
                    message: "Plugin is larger than 64 MiB".to_owned(),
                });
            }
            std::fs::copy(entry.path(), &target).map_err(|error| BackendError::Io {
                context: "copy plugin file",
                message: error.to_string(),
            })?;
        }
    }
    Ok(())
}

fn platform_error(error: PlatformError) -> BackendError {
    match error {
        PlatformError::ProjectDirsUnavailable => BackendError::ProjectDirsUnavailable,
        PlatformError::InvalidVaultRoot { path, reason } => BackendError::InvalidPath {
            message: format!("vault root `{}` is invalid: {reason}", path.display()),
        },
        PlatformError::VaultPathEscape { path } => BackendError::PathEscape { path },
        PlatformError::InvalidVaultPath { path, reason } => BackendError::InvalidPath {
            message: format!("invalid vault path `{}`: {reason}", path.display()),
        },
        PlatformError::Io { context, message } => BackendError::Io { context, message },
        PlatformError::Config { message } => BackendError::Config { message },
        PlatformError::IndexCache { message } => BackendError::Io {
            context: "access index cache",
            message,
        },
        PlatformError::WatcherUnavailable { message } => BackendError::Watcher { message },
        PlatformError::Encryption { message } => BackendError::Encryption { message },
        PlatformError::Git { message } => BackendError::Git { message },
        PlatformError::Download { message } => BackendError::Download { message },
        PlatformError::UnsupportedDesktopFeature { feature } => {
            BackendError::Unsupported { feature }
        }
        PlatformError::Backup { message } | PlatformError::VaultExport { message } => {
            BackendError::Archive { message }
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

/// What the user has to allow before the plugin may run.
fn permission_for(descriptor: &PluginDescriptor, package: &WasmPackage) -> PluginPermission {
    PluginPermission {
        plugin: descriptor.id().clone(),
        digest: package.digest(),
        capabilities: descriptor.manifest().capabilities.clone(),
    }
}

/// Resolves the user-global plugin directory, falling back to the data directory.
#[must_use]
pub(crate) fn global_plugin_root(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use painit_core::PluginId;
    use painit_core::settings::TrashOption;
    use painit_plugin_host::{EpochWatchdog, PluginHost, PluginLimits, PluginVault as _};
    use painit_ui::backend::{PluginToggle, UiBackend as _};
    use tempfile::TempDir;

    use super::{DesktopBackend, FsPluginVault, delete_trash_option};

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
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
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
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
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
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
        let directory = root.join(".painit/plugins/nord");
        fs::create_dir_all(&directory).expect("plugin directory");
        fs::copy(fixture.join("plugin.toml"), directory.join("plugin.toml"))
            .expect("copy manifest");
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
        let limits = super::desktop_plugin_limits();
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
        let rendered = super::apply_code_block_renderers(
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
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/keymap");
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
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wasm/sample");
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

        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
        let plugin_dir = root.join(".painit/plugins/nord");
        fs::create_dir_all(&plugin_dir).expect("plugin directory");
        fs::copy(fixture.join("plugin.toml"), plugin_dir.join("plugin.toml"))
            .expect("copy manifest");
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
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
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
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");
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
        let finished: Vec<Arc<AtomicBool>> =
            (0..4).map(|_| Arc::new(AtomicBool::new(false))).collect();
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
                        let _ =
                            backend.install_plugin(Some(&root), Path::new("/does/not/exist"), None);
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
}
