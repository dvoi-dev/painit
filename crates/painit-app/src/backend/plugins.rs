//! Plugin runtime state, permissions, installation, and catalog discovery.
#![allow(
    clippy::wildcard_imports,
    clippy::items_after_test_module,
    reason = "shares the desktop backend's imports; plugin tests sit beside their helpers"
)]

use super::*;

/// Loaded plugin state guarded by a mutex.
#[derive(Default)]
pub(super) struct PluginRuntime {
    pub(super) descriptors: BTreeMap<PluginId, PluginDescriptor>,
    pub(super) declarative: BTreeMap<PluginId, DeclarativeExtension>,
    /// Entry-file digest of each loaded declarative extension.
    pub(super) declarative_digests: BTreeMap<PluginId, ContentDigest>,
    pub(super) wasm: BTreeMap<PluginId, Arc<Mutex<WasmPlugin>>>,
    /// Loaded Wasm plugins whose manifest requests Markdown transforms, so
    /// filtering them does not take each plugin's lock.
    pub(super) wasm_transforms: BTreeSet<PluginId>,
    /// Manifest and entry-file digest of each loaded Wasm package.
    pub(super) wasm_digests: BTreeMap<PluginId, ContentDigest>,
    /// The vault each loaded Wasm plugin was given, so switching vaults
    /// restarts it against the new root.
    pub(super) wasm_roots: BTreeMap<PluginId, Option<PathBuf>>,
    pub(super) enabled: BTreeSet<PluginId>,
    /// Development plugin ids auto-enabled for this session until the user
    /// disables them in settings.
    pub(super) dev_enabled: BTreeSet<PluginId>,
    /// Development plugin ids seen at least once, so disabling one is not
    /// undone by a later rediscovery.
    pub(super) dev_seen: BTreeSet<PluginId>,
    pub(super) diagnostics: BTreeMap<PluginId, Vec<String>>,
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
    runtime.wasm_transforms.remove(id);
    runtime.wasm_roots.remove(id);
    runtime.wasm_digests.remove(id);
}

/// Limits for plugins in the desktop app. A session has no natural end and
/// every panel keystroke costs fuel, so there is no lifetime fuel budget; the
/// per-call fuel and epoch limits still bound each call.
pub(super) fn desktop_plugin_limits() -> PluginLimits {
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

/// Stands in while no keychain is reachable. Every read reports that the
/// secret does not exist, so plugins fall back to their own handling.
#[derive(Debug)]
struct UnavailableSecrets;

impl PluginSecrets for UnavailableSecrets {
    fn read(&self, _name: &str) -> Option<String> {
        None
    }
}

/// Platform-backed keychain access for Wasm plugin imports.
#[derive(Debug)]
pub(super) struct KeychainPluginSecrets {
    config_dir: PathBuf,
    vault_root: PathBuf,
}

impl KeychainPluginSecrets {
    pub(super) const fn new(config_dir: PathBuf, vault_root: PathBuf) -> Self {
        Self {
            config_dir,
            vault_root,
        }
    }
}

impl PluginSecrets for KeychainPluginSecrets {
    fn read(&self, name: &str) -> Option<String> {
        match painit_platform::load_keychain(&self.config_dir, &self.vault_root) {
            Ok(keychain) => keychain.get(name).map(str::to_owned),
            Err(error) => {
                tracing::warn!(%error, "plugin keychain could not be read");
                None
            }
        }
    }
}

/// Platform-backed vault access for Wasm plugin imports.
#[derive(Debug)]
pub(super) struct FsPluginVault {
    vault: FsVault,
}

impl FsPluginVault {
    pub(super) const fn new(vault: FsVault) -> Self {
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

/// Largest number of files copied into a vault from an installed plugin folder.
const MAX_INSTALLED_PLUGIN_FILES: usize = 1024;
/// Largest total bytes copied into a vault from an installed plugin folder.
const MAX_INSTALLED_PLUGIN_BYTES: u64 = 64 * 1024 * 1024;
/// Largest plugin `data.json` carried over from the installed copy.
const MAX_PLUGIN_DATA_BYTES: u64 = 1024 * 1024;

/// Installs one valid plugin folder into `<vault>/.painit/plugins/<id>/`.
///
/// A staging directory receives the copy first; an existing copy is moved
/// aside and restored if the staging rename fails, so a failed update never
/// leaves a half-written plugin behind.
pub(super) fn install_plugin_from_folder(
    root: &Path,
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
    let report = painit_plugin_host::discover(std::slice::from_ref(&source));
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
    if updated {
        preserve_plugin_data(&destination, &staging)?;
    }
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

/// Carries a plugin's saved `data.json` from the installed copy into the new
/// staging folder, replacing any data file the update shipped.
fn preserve_plugin_data(installed: &Path, staging: &Path) -> Result<(), BackendError> {
    let data = installed.join("data.json");
    let metadata = match std::fs::symlink_metadata(&data) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(BackendError::Io {
                context: "read plugin data",
                message: error.to_string(),
            });
        }
    };
    if file_type_is_not_regular(&metadata) {
        return Ok(());
    }
    if metadata.len() > MAX_PLUGIN_DATA_BYTES {
        return Ok(());
    }
    let bytes = std::fs::read(&data).map_err(|error| BackendError::Io {
        context: "read plugin data",
        message: error.to_string(),
    })?;
    std::fs::write(staging.join("data.json"), bytes).map_err(|error| BackendError::Io {
        context: "preserve plugin data",
        message: error.to_string(),
    })
}

fn file_type_is_not_regular(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink() || !metadata.file_type().is_file()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use painit_core::PluginId;
    use painit_plugin_host::{EpochWatchdog, PluginHost};
    use painit_ui::backend::{PluginToggle, UiBackend as _};
    use tempfile::TempDir;

    use super::install_plugin_from_folder;
    use crate::backend::DesktopBackend;

    #[test]
    fn updating_a_plugin_keeps_its_saved_data() {
        let workspace = tempfile::TempDir::new().expect("temporary workspace");
        let root = workspace.path().join("vault");
        painit_platform::VaultLayout::create(&root).expect("create vault");
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");

        let first = install_plugin_from_folder(&root, &source, None).expect("install");
        assert!(!first.updated);
        let data = root
            .join(".painit/plugins")
            .join(first.id.as_str())
            .join("data.json");
        fs::write(&data, r#"{"count":1}"#).expect("plugin data");

        let second = install_plugin_from_folder(&root, &source, None).expect("update");
        assert!(second.updated);
        assert_eq!(
            fs::read_to_string(&data).expect("plugin data survives the update"),
            r#"{"count":1}"#
        );
    }

    #[test]
    fn removing_a_plugin_from_the_vault_file_stops_its_loaded_code() {
        let workspace = TempDir::new().expect("temporary workspace");
        let root = workspace.path().join("vault");
        painit_platform::VaultLayout::create(&root).expect("create vault");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wasm/sample");
        let directory = root.join(".painit/plugins/sample");
        fs::create_dir_all(&directory).expect("plugin directory");
        fs::copy(fixture.join("plugin.toml"), directory.join("plugin.toml"))
            .expect("copy manifest");
        let source = fs::read(fixture.join("component.wat")).expect("sample source");
        let component = wat::parse_bytes(&source).expect("sample component");
        fs::write(directory.join("component.wasm"), component).expect("write component");
        fs::write(
            root.join(".painit/community-plugins.json"),
            r#"["com.example.sample"]"#,
        )
        .expect("enable in the vault");

        let host = PluginHost::with_watchdog(EpochWatchdog::Manual).expect("plugin host");
        let backend = DesktopBackend::new(host, workspace.path().join("global-plugins"))
            .with_data_dir(workspace.path().join("data"));
        let id = PluginId::new("com.example.sample").expect("plugin id");
        let roots = backend.plugin_roots(Some(&root));
        backend.discover_plugins(Some(&root), &roots);
        backend
            .set_plugin_enabled(Some(&root), &id, PluginToggle::Enable)
            .expect("enable plugin");
        assert_eq!(
            backend.transform_markdown("hi").expect("transform"),
            "transformed"
        );

        fs::write(root.join(".painit/community-plugins.json"), "[]").expect("remove plugin");
        backend.discover_plugins(Some(&root), &roots);
        assert_eq!(backend.transform_markdown("hi").expect("transform"), "hi");
    }

    #[test]
    fn a_failing_transform_plugin_does_not_disable_the_next_one() {
        let workspace = TempDir::new().expect("temporary workspace");
        let root = workspace.path().join("vault");
        painit_platform::VaultLayout::create(&root).expect("create vault");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/wasm/sample");
        let manifest = fs::read_to_string(fixture.join("plugin.toml")).expect("sample manifest");
        let source = fs::read_to_string(fixture.join("component.wat")).expect("sample source");
        let trapping = source.replace(
            "(func (export \"transform-markdown\") (param i32 i32) (result i32)\n      (i32.store (i32.const 544) (i32.const 96))\n      (i32.store (i32.const 548) (i32.const 11))\n      (i32.const 544)\n    )",
            "(func (export \"transform-markdown\") (param i32 i32) (result i32)\n      unreachable\n    )",
        );
        assert_ne!(trapping, source, "fixture transform body must match");

        let mut plugin_dirs = Vec::new();
        for (id, wat_source) in [
            ("com.example.aaa", trapping.as_str()),
            ("com.example.sample", source.as_str()),
        ] {
            let directory = workspace.path().join(id);
            fs::create_dir_all(&directory).expect("dev plugin folder");
            fs::write(
                directory.join("plugin.toml"),
                manifest.replace("com.example.sample", id),
            )
            .expect("manifest");
            fs::write(
                directory.join("component.wasm"),
                wat::parse_str(wat_source).expect("component"),
            )
            .expect("write component");
            plugin_dirs.push(directory);
        }

        let host = PluginHost::with_watchdog(EpochWatchdog::Manual).expect("plugin host");
        let backend = DesktopBackend::new(host, workspace.path().join("global-plugins"))
            .with_data_dir(workspace.path().join("data"))
            .with_dev_plugins(plugin_dirs);
        let roots = backend.plugin_roots(Some(&root));
        backend.discover_plugins(Some(&root), &roots);
        assert_eq!(
            backend.transform_markdown("hi").expect("transform"),
            "transformed",
            "the healthy plugin must still run after the first plugin traps"
        );
    }
}

/// Installs or updates a plugin from a folder, a ZIP archive, or an HTTP(S) URL.
///
/// A folder is validated and copied directly. A ZIP archive is extracted into a
/// temporary folder first, then installed the same way.
pub(crate) fn install_plugin_source(
    root: &Path,
    source: &str,
    expected: Option<&PluginId>,
) -> Result<PluginInstall, BackendError> {
    let source = source.trim();
    if source.is_empty() {
        return Err(BackendError::InvalidRequest {
            message: "Enter a plugin folder, ZIP archive, or URL".to_owned(),
        });
    }
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let bytes =
            painit_platform::plugin_archive::download_plugin_zip(source).map_err(|error| {
                match error {
                    PlatformError::Download { message } => BackendError::InvalidRequest {
                        message: format!("Could not download plugin archive: {message}"),
                    },
                    other => platform_error(other),
                }
            })?;
        return install_plugin_from_zip(root, &bytes, expected);
    }
    let path = PathBuf::from(source);
    if path.is_dir() {
        return install_plugin_from_folder(root, &path, expected);
    }
    if !path.is_file() {
        return Err(BackendError::InvalidRequest {
            message: format!(
                "Plugin source `{}` is not a folder, ZIP archive, or URL",
                path.display()
            ),
        });
    }
    let size = std::fs::metadata(&path)
        .map_err(|error| BackendError::Io {
            context: "read plugin archive",
            message: error.to_string(),
        })?
        .len();
    if size > painit_platform::plugin_archive::MAX_PLUGIN_ARCHIVE_BYTES {
        return Err(BackendError::InvalidRequest {
            message: "Plugin archive is larger than 64 MiB".to_owned(),
        });
    }
    let bytes = std::fs::read(&path).map_err(|error| BackendError::Io {
        context: "read plugin archive",
        message: error.to_string(),
    })?;
    install_plugin_from_zip(root, &bytes, expected)
}

fn install_plugin_from_zip(
    root: &Path,
    bytes: &[u8],
    expected: Option<&PluginId>,
) -> Result<PluginInstall, BackendError> {
    let temporary = tempfile::tempdir().map_err(|error| BackendError::Io {
        context: "create temporary plugin folder",
        message: error.to_string(),
    })?;
    let extracted = painit_platform::plugin_archive::extract_plugin_zip(bytes, temporary.path())
        .map_err(platform_error)?;
    install_plugin_from_folder(root, &extracted.directory, expected)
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

/// Produces human-readable plugin details for the settings view.
pub(super) fn declarative_details(extension: &DeclarativeExtension) -> Vec<String> {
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
pub(super) fn permission_for(
    descriptor: &PluginDescriptor,
    package: &WasmPackage,
) -> PluginPermission {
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

impl DesktopBackend {
    pub(super) fn plugin_permissions(&self) -> Result<PluginPermissions, PlatformError> {
        self.data_dir.as_deref().map_or_else(
            || Ok(PluginPermissions::default()),
            painit_platform::load_plugin_permissions,
        )
    }

    /// Starts a plugin from files that were already read and checked.
    pub(super) fn start_wasm(
        &self,
        package: &WasmPackage,
        permission: &PluginPermission,
        vault_root: Option<&Path>,
    ) -> Result<WasmPlugin, PluginHostError> {
        let grant =
            CapabilityGrant::new(permission.plugin.clone(), permission.capabilities.clone());
        let mut plugin = self.plugin_host.load_package_with_vault_and_secrets(
            package,
            grant,
            desktop_plugin_limits(),
            self.plugin_vault(vault_root),
            self.plugin_secrets(vault_root),
        )?;
        plugin.init()?;
        Ok(plugin)
    }

    /// Keychain access for Wasm plugin `read-secret` imports. The keychain is
    /// read from the application configuration directory on each call, so a
    /// secret added in Settings is visible without restarting the plugin.
    pub(super) fn plugin_secrets(&self, vault_root: Option<&Path>) -> Arc<dyn PluginSecrets> {
        let Some(root) = vault_root else {
            return Arc::new(UnavailableSecrets);
        };
        match self.encryption_config_dir() {
            Ok(config_dir) => Arc::new(KeychainPluginSecrets::new(config_dir, root.to_path_buf())),
            Err(error) => {
                tracing::warn!(%error, "plugin keychain access is unavailable");
                Arc::new(UnavailableSecrets)
            }
        }
    }

    pub(super) fn plugin_vault(&self, vault_root: Option<&Path>) -> Arc<dyn PluginVault> {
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

    pub(super) fn runtime(&self) -> MutexGuard<'_, PluginRuntime> {
        match self.runtime.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Whether `descriptor` lives under a `--dev-plugin` root.
    pub(super) fn is_dev_plugin(&self, descriptor: &PluginDescriptor) -> bool {
        self.dev_plugin_roots
            .iter()
            .any(|root| descriptor.directory().starts_with(root))
    }

    pub(super) fn plugin_mutation(&self) -> MutexGuard<'_, ()> {
        match self.plugin_mutations.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub(super) fn wasm_handle(
        runtime: &PluginRuntime,
        id: &PluginId,
    ) -> Result<Arc<Mutex<WasmPlugin>>, BackendError> {
        runtime
            .wasm
            .get(id)
            .cloned()
            .ok_or_else(|| BackendError::PluginUnavailable { plugin: id.clone() })
    }

    pub(super) fn lock_wasm<'a>(
        id: &PluginId,
        handle: &'a Arc<Mutex<WasmPlugin>>,
    ) -> Result<MutexGuard<'a, WasmPlugin>, BackendError> {
        handle.lock().map_err(|_| BackendError::Plugin {
            plugin: id.clone(),
            message: format!("plugin `{id}` runtime lock was poisoned"),
        })
    }

    /// Drops loaded instances whose descriptor, vault root, or entry file no
    /// longer matches, returning the digests of the Wasm instances still loaded.
    pub(super) fn reconcile_plugin_instances(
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
    pub(super) fn drop_replaced_wasm(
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
    pub(super) fn load_changed_declarative(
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
    pub(super) fn restore_wasm_plugins(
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
            let dev_plugin = self.is_dev_plugin(&descriptor);
            if !dev_plugin && !permissions.allow(&permission) {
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

    pub(super) fn discover_plugins_unlocked(
        &self,
        vault_root: Option<&Path>,
        roots: &[PathBuf],
    ) -> PluginCatalog {
        let report = self.plugin_host.discover(roots);
        let mut descriptors = BTreeMap::new();
        for descriptor in report.plugins() {
            descriptors.insert(descriptor.id().clone(), descriptor.clone());
        }

        // A plugin loaded from a `--dev-plugin` root is enabled the first time
        // it is seen and stays enabled until the user disables it, even when
        // the vault does not list it.
        let dev_ids: Vec<PluginId> = descriptors
            .values()
            .filter(|descriptor| self.is_dev_plugin(descriptor))
            .map(|descriptor| descriptor.id().clone())
            .collect();
        let dev_auto_enable: BTreeSet<PluginId> = {
            let mut runtime = self.runtime();
            let mut enabled = BTreeSet::new();
            for id in dev_ids {
                if runtime.dev_seen.insert(id.clone()) {
                    runtime.dev_enabled.insert(id.clone());
                }
                if runtime.dev_enabled.contains(&id) {
                    enabled.insert(id);
                }
            }
            enabled
        };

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
        let wanted: Option<BTreeSet<PluginId>> =
            if persisted.is_some() || !dev_auto_enable.is_empty() {
                let mut wanted = persisted.clone().unwrap_or_default();
                wanted.extend(dev_auto_enable.iter().cloned());
                Some(wanted)
            } else {
                None
            };

        // A plugin with the same id can come from another vault or another
        // version. Its loaded code must not outlive its descriptor.
        let loaded_wasm_digests = self.reconcile_plugin_instances(&descriptors, vault_root);
        let mut failures = self.drop_replaced_wasm(&descriptors, loaded_wasm_digests);
        let (loaded, declarative_failures) = self.load_changed_declarative(&descriptors);
        failures.extend(declarative_failures);
        let (waiting, restored_wasm, wasm_failures) = self.restore_wasm_plugins(
            vault_root,
            &descriptors,
            wanted.as_ref(),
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
            .wasm_transforms
            .retain(|id| descriptors.contains_key(id));
        runtime
            .declarative
            .retain(|id, _| descriptors.contains_key(id));
        runtime
            .declarative_digests
            .retain(|id, _| descriptors.contains_key(id));
        runtime
            .diagnostics
            .retain(|id, _| descriptors.contains_key(id));
        if let Some(wanted) = wanted.as_ref() {
            let stale: Vec<PluginId> = runtime
                .wasm
                .keys()
                .chain(runtime.declarative.keys())
                .filter(|id| !wanted.contains(*id))
                .cloned()
                .collect();
            for id in stale {
                remove_loaded_plugin(&mut runtime, &id);
            }
        }

        for (id, extension, digest) in loaded {
            runtime.declarative.insert(id.clone(), extension);
            runtime.declarative_digests.insert(id.clone(), digest);
            runtime.diagnostics.remove(&id);
        }
        for (id, plugin, digest) in restored_wasm {
            if plugin
                .manifest()
                .requests(painit_core::Capability::MarkdownTransform)
            {
                runtime.wasm_transforms.insert(id.clone());
            }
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
        // Development plugins auto-enabled above also count as enabled.
        let loaded = |id: &PluginId| {
            descriptors
                .get(id)
                .is_some_and(|descriptor| match descriptor.tier() {
                    HostTier::Declarative => runtime.declarative.contains_key(id),
                    HostTier::Wasm => runtime.wasm.contains_key(id),
                })
        };
        let next_enabled: BTreeSet<PluginId> = persisted.as_ref().map_or_else(
            || {
                let mut enabled: BTreeSet<PluginId> = descriptors
                    .values()
                    .filter(|descriptor| {
                        descriptor.tier() == HostTier::Declarative
                            && descriptor.declarative_kind() != Some(DeclarativeKind::Keymap)
                            && runtime.declarative.contains_key(descriptor.id())
                    })
                    .map(|descriptor| descriptor.id().clone())
                    .collect();
                enabled.extend(dev_auto_enable.iter().filter(|id| loaded(id)).cloned());
                enabled
            },
            |enabled| {
                enabled
                    .iter()
                    .chain(dev_auto_enable.iter())
                    .filter(|id| loaded(id))
                    .cloned()
                    .collect()
            },
        );
        runtime.enabled = next_enabled;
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

    pub(super) fn set_plugin_enabled_unlocked(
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
        let is_dev = self.is_dev_plugin(&descriptor);
        if is_dev && matches!(toggle, PluginToggle::Enable) {
            self.runtime().dev_enabled.insert(id.clone());
        }
        match toggle {
            PluginToggle::Disable => {
                let mut runtime = self.runtime();
                runtime.enabled.remove(id);
                if is_dev {
                    runtime.dev_enabled.remove(id);
                }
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
                        let transforms = plugin
                            .manifest()
                            .requests(painit_core::Capability::MarkdownTransform);
                        if let Some(data_dir) = self.data_dir.as_deref() {
                            painit_platform::save_plugin_permission(data_dir, permission)
                                .map_err(platform_error)?;
                        }
                        let mut runtime = self.runtime();
                        if transforms {
                            runtime.wasm_transforms.insert(id.clone());
                        }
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
}
