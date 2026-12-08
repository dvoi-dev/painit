//! Privileged desktop backend used by the GPUI presentation layer.

#![allow(
    clippy::redundant_pub_crate,
    clippy::significant_drop_tightening,
    reason = "backend helpers are crate-internal to the desktop binary, and Mutex guards intentionally serialize plugin-runtime access for the duration of each operation"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use dvoix_core::{
    CapabilityGrant, CommandId, ContentDigest, NoteContent, NoteFileMetadata, NotePath, PluginId,
    UiEvent, UiPanel, VaultChangeBatch, VaultError,
};
use dvoix_platform::{FsVault, VaultLayout, VaultWatcher, WatcherOptions};
use dvoix_plugin_host::{
    DeclarativeExtension, DeclarativeKind, PluginDescriptor, PluginHost, PluginLimits,
    PluginTier as HostTier, WasmPlugin,
};
use dvoix_ui::backend::{
    ChangeFeed, PluginCatalog, PluginCommand, PluginSummary, PluginTier, PluginToggle,
    ThemeDefinition, UiBackend,
};

use dvoix_core::ports::{VaultScanner as _, VaultStorage as _};

/// Desktop implementation of [`UiBackend`].
pub(crate) struct DesktopBackend {
    plugin_host: PluginHost,
    global_plugin_root: PathBuf,
    runtime: Mutex<PluginRuntime>,
}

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
    wasm: BTreeMap<PluginId, WasmPlugin>,
    enabled: BTreeSet<PluginId>,
    diagnostics: BTreeMap<PluginId, Vec<String>>,
}

impl DesktopBackend {
    /// Creates a backend around an initialized plugin host.
    #[must_use]
    pub(crate) fn new(plugin_host: PluginHost, global_plugin_root: PathBuf) -> Self {
        Self {
            plugin_host,
            global_plugin_root,
            runtime: Mutex::new(PluginRuntime::default()),
        }
    }

    fn runtime(&self) -> MutexGuard<'_, PluginRuntime> {
        match self.runtime.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn vault(root: &Path) -> Result<FsVault, String> {
        FsVault::new(root).map_err(|error| error.to_string())
    }

    fn initialize_vault(root: &Path) -> Result<(), String> {
        VaultLayout::create(root)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

impl UiBackend for DesktopBackend {
    fn create_vault(&self, root: &Path) -> Result<(), String> {
        Self::initialize_vault(root)
    }

    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, String> {
        let vault = Self::vault(root)?;
        vault.scan().map_err(|error| error.to_string())
    }

    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, String> {
        Self::vault(root)?
            .read(path)
            .map_err(|error| error.to_string())
    }

    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, String> {
        Self::vault(root)?
            .write_atomically(path, content)
            .map_err(|error| error.to_string())
    }

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), String> {
        Self::vault(root)?
            .rename(from, to)
            .map_err(|error| error.to_string())
    }

    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), String> {
        Self::vault(root)?
            .remove(path)
            .map_err(|error| error.to_string())
    }

    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, String> {
        match Self::vault(root)?.metadata(path) {
            Ok(metadata) => Ok(Some(metadata)),
            Err(VaultError::NotFound { .. }) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn watch_vault(&self, root: &Path) -> Result<Arc<dyn ChangeFeed>, String> {
        let watcher = VaultWatcher::new(root, WatcherOptions::new(Duration::from_millis(250)))
            .map_err(|error| error.to_string())?;
        Ok(Arc::new(WatcherFeed { watcher }))
    }

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Some(root) = vault_root {
            roots.push(root.join(".dvoix").join("plugins"));
        }
        roots.push(self.global_plugin_root.clone());
        roots
    }

    fn discover_plugins(&self, roots: &[PathBuf]) -> PluginCatalog {
        let report = self.plugin_host.discover(roots);
        let mut runtime = self.runtime();
        let mut descriptors = BTreeMap::new();
        for descriptor in report.plugins() {
            descriptors.insert(descriptor.id().clone(), descriptor.clone());
        }
        runtime
            .descriptors
            .retain(|id, _| descriptors.contains_key(id));
        runtime.wasm.retain(|id, _| descriptors.contains_key(id));
        runtime
            .declarative
            .retain(|id, _| descriptors.contains_key(id));
        runtime.enabled.retain(|id| descriptors.contains_key(id));

        for (id, descriptor) in &descriptors {
            match descriptor.tier() {
                HostTier::Declarative => {
                    if !runtime.declarative.contains_key(id) {
                        match self.plugin_host.load_declarative(descriptor) {
                            Ok(extension) => {
                                runtime.declarative.insert(id.clone(), extension);
                                // Keymaps stay opt-in so a plugin can never
                                // silently override core shortcuts.
                                if descriptor.declarative_kind() != Some(DeclarativeKind::Keymap) {
                                    runtime.enabled.insert(id.clone());
                                }
                            }
                            Err(error) => {
                                runtime
                                    .diagnostics
                                    .entry(id.clone())
                                    .or_default()
                                    .push(error.to_string());
                            }
                        }
                    }
                }
                HostTier::Wasm => {}
            }
        }
        runtime.descriptors = descriptors.clone();

        let mut plugins = Vec::new();
        for (id, descriptor) in &descriptors {
            let manifest = descriptor.manifest();
            let enabled = runtime.enabled.contains(id);
            let evaluator = runtime.declarative.get(id);
            let wasm = runtime.wasm.get(id);
            let commands = wasm.map_or_else(Vec::new, |plugin| {
                plugin
                    .commands()
                    .map(|command| PluginCommand {
                        id: command.id.clone(),
                        title: command.title.clone(),
                    })
                    .collect()
            });
            let details = evaluator.map_or_else(Vec::new, declarative_details);
            let mut diagnostics = runtime.diagnostics.get(id).cloned().unwrap_or_default();
            if let Some(wasm) = wasm {
                diagnostics.extend(wasm.diagnostics().iter().cloned());
                for log in wasm.logs() {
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

    fn set_plugin_enabled(&self, id: &PluginId, toggle: PluginToggle) -> Result<(), String> {
        let mut runtime = self.runtime();
        let descriptor = runtime
            .descriptors
            .get(id)
            .cloned()
            .ok_or_else(|| format!("plugin `{id}` was not discovered"))?;
        match toggle {
            PluginToggle::Disable => {
                runtime.enabled.remove(id);
                runtime.wasm.remove(id);
            }
            PluginToggle::Enable => match descriptor.tier() {
                HostTier::Declarative => {
                    if !runtime.declarative.contains_key(id) {
                        let extension = self
                            .plugin_host
                            .load_declarative(&descriptor)
                            .map_err(|error| error.to_string())?;
                        runtime.declarative.insert(id.clone(), extension);
                    }
                    runtime.enabled.insert(id.clone());
                }
                HostTier::Wasm => {
                    if !runtime.wasm.contains_key(id) {
                        // Explicit user enable is the consent step: grant exactly the
                        // manifest-requested capabilities, never a broader set.
                        let grant = CapabilityGrant::new(
                            id.clone(),
                            descriptor.manifest().capabilities.clone(),
                        );
                        let mut plugin = self
                            .plugin_host
                            .load_wasm(&descriptor, grant, PluginLimits::default())
                            .map_err(|error| error.to_string())?;
                        plugin.init().map_err(|error| error.to_string())?;
                        runtime.wasm.insert(id.clone(), plugin);
                    }
                    runtime.enabled.insert(id.clone());
                }
            },
        }
        Ok(())
    }

    fn run_plugin_command(&self, id: &PluginId, command: &CommandId) -> Result<(), String> {
        let mut runtime = self.runtime();
        let plugin = runtime
            .wasm
            .get_mut(id)
            .ok_or_else(|| format!("plugin `{id}` is not enabled"))?;
        plugin
            .run_command(command.as_str())
            .map_err(|error| error.to_string())
    }

    fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, String> {
        let mut runtime = self.runtime();
        let plugin = runtime
            .wasm
            .get_mut(id)
            .ok_or_else(|| format!("plugin `{id}` is not enabled"))?;
        plugin.render_panel().map_err(|error| error.to_string())
    }

    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), String> {
        let mut runtime = self.runtime();
        let plugin = runtime
            .wasm
            .get_mut(id)
            .ok_or_else(|| format!("plugin `{id}` is not enabled"))?;
        plugin
            .dispatch_ui_event(event)
            .map_err(|error| error.to_string())
    }

    fn theme_for(&self, id: &PluginId) -> Result<ThemeDefinition, String> {
        let runtime = self.runtime();
        let extension = runtime
            .declarative
            .get(id)
            .ok_or_else(|| format!("plugin `{id}` is not a declarative extension"))?;
        match extension {
            DeclarativeExtension::Theme(theme) => Ok(ThemeDefinition::new(
                theme.name.clone(),
                theme.colors.clone(),
            )),
            _ => Err(format!("plugin `{id}` is not a theme")),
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
    use std::fs;

    use tempfile::TempDir;

    use super::DesktopBackend;

    #[test]
    fn create_vault_initializes_new_root_and_metadata_directories() {
        let directory = TempDir::new().expect("temporary parent");
        let root = directory.path().join("nested/vault");

        DesktopBackend::initialize_vault(&root).expect("create vault");

        assert!(root.is_dir());
        assert!(root.join(".dvoix").is_dir());
        assert!(root.join(".dvoix/plugins").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn create_vault_rejects_escaped_metadata_symlink() {
        use std::os::unix::fs::symlink;

        let directory = TempDir::new().expect("temporary parent");
        let outside = TempDir::new().expect("outside directory");
        let root = directory.path().join("vault");
        fs::create_dir(&root).expect("vault root");
        symlink(outside.path(), root.join(".dvoix")).expect("escape symlink");

        assert!(DesktopBackend::initialize_vault(&root).is_err());
        assert_eq!(
            fs::read_dir(outside.path())
                .expect("outside directory")
                .count(),
            0
        );
    }
}
