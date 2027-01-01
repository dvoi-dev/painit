//! High-level plugin host facade.
//!
//! The host owns the component-model engine, the capability-checked linker, and
//! discovery helpers. Every loaded plugin gets its own sandboxed store.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use painit_core::{AppMetadata, CapabilityGrant, ContentDigest};
use wasmtime::Engine;
use wasmtime::component::{Component, Linker};

use crate::declarative::{self, DeclarativeExtension};
use crate::error::PluginHostError;
use crate::manifest::{self, DiscoveryReport, PluginDescriptor, PluginTier};
use crate::vault::{MemoryVault, PluginVault};
use crate::wasm::{self, PluginHostServices, PluginLimits, PluginState, WasmPlugin};

/// How a [`PluginHost`] advances the Wasm epoch for sandboxed plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpochWatchdog {
    /// Advance the epoch on a background thread at a fixed interval.
    Interval(Duration),
    /// Only advance when the caller invokes
    /// [`PluginHost::increment_epoch`].
    Manual,
}

/// Background epoch ticker that stops and joins on drop.
struct WatchdogThread {
    stop: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl WatchdogThread {
    fn start(engine: Engine, interval: Duration) -> Option<Self> {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_stop = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("painit-plugin-epoch".to_owned())
            .spawn(move || {
                let (lock, condvar) = &*thread_stop;
                loop {
                    let Ok(guard) = lock.lock() else {
                        break;
                    };
                    let Ok((guard, _timeout)) = condvar.wait_timeout(guard, interval) else {
                        break;
                    };
                    let stopped = *guard;
                    drop(guard);
                    if stopped {
                        break;
                    }
                    engine.increment_epoch();
                }
            })
            .ok()?;
        Some(Self {
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for WatchdogThread {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.stop;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
        }
        condvar.notify_all();
        if let Some(handle) = self.handle.take() {
            let _joined = handle.join();
        }
    }
}

/// The files of a Wasm plugin as they were at one moment.
#[derive(Debug, Clone)]
pub struct WasmPackage {
    descriptor: PluginDescriptor,
    component: Vec<u8>,
}

impl WasmPackage {
    /// Reads the entry file of a discovered Wasm plugin.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the descriptor is not a Wasm plugin or
    /// the file is missing, too large, or outside the plugin directory.
    pub fn read(descriptor: &PluginDescriptor) -> Result<Self, PluginHostError> {
        if descriptor.tier() != PluginTier::Wasm {
            return Err(PluginHostError::InvalidManifest {
                plugin: descriptor.id().to_string(),
                field: "tier",
                reason: "expected the `wasm` tier".to_owned(),
            });
        }
        let plugin = descriptor.id();
        let entry =
            descriptor
                .entry_point()
                .ok_or_else(|| PluginHostError::MissingManifestField {
                    plugin: plugin.to_string(),
                    field: "entry_point",
                    tier: "wasm",
                })?;
        // Validation confined the entry point, but the path is re-resolved here
        // because a symlink can be swapped between discovery and load.
        let canonical = std::fs::canonicalize(entry).map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                PluginHostError::EntryPointMissing {
                    plugin: plugin.to_string(),
                    entry: entry.to_string_lossy().into_owned(),
                }
            } else {
                PluginHostError::Io {
                    path: entry.to_path_buf(),
                    source,
                }
            }
        })?;
        if !canonical.starts_with(descriptor.directory()) {
            return Err(PluginHostError::EntryPointEscape {
                plugin: plugin.to_string(),
                entry: entry.to_string_lossy().into_owned(),
            });
        }
        let component = crate::io::read_bounded_bytes(&canonical, crate::io::WASM_MAX_BYTES)?;
        Ok(Self {
            descriptor: descriptor.clone(),
            component,
        })
    }

    /// Returns the digest of the manifest and the entry file together.
    #[must_use]
    pub fn digest(&self) -> ContentDigest {
        let manifest = self.descriptor.manifest_digest();
        let component = ContentDigest::of(&self.component);
        ContentDigest::of(&[*manifest.as_bytes(), *component.as_bytes()].concat())
    }
}

/// Owns the `wasmtime` engine and plugin discovery policy.
pub struct PluginHost {
    engine: Engine,
    linker: Linker<PluginState>,
    host_metadata: AppMetadata,
    _watchdog: Option<WatchdogThread>,
    component_cache: Option<wasm::ComponentCache>,
}

impl std::fmt::Debug for PluginHost {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PluginHost")
            .field("host_metadata", &self.host_metadata)
            .finish_non_exhaustive()
    }
}

impl PluginHost {
    /// Creates a plugin host with the component model, fuel metering, and epoch
    /// interruption enabled.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `wasmtime` rejects the engine
    /// configuration or the capability-checked linker cannot be built.
    pub fn new() -> Result<Self, PluginHostError> {
        Self::with_watchdog(EpochWatchdog::Interval(Duration::from_millis(50)))
    }

    /// Creates a plugin host with an explicit epoch watchdog policy.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `wasmtime` rejects the engine
    /// configuration or the capability-checked linker cannot be built.
    pub fn with_watchdog(watchdog: EpochWatchdog) -> Result<Self, PluginHostError> {
        let (engine, linker) = wasm::build_engine()?;
        let watchdog = match watchdog {
            EpochWatchdog::Interval(interval) => WatchdogThread::start(engine.clone(), interval),
            EpochWatchdog::Manual => None,
        };
        Ok(Self {
            engine,
            linker,
            host_metadata: AppMetadata::current(),
            _watchdog: watchdog,
            component_cache: None,
        })
    }

    /// Enables a per-user on-disk cache of compiled plugin components.
    ///
    /// The first load of a given component compiles it and writes the
    /// precompiled artifact under `directory`; later launches deserialize the
    /// cached artifact instead of running the compiler again. Cache failures
    /// are non-fatal and fall back to compiling from source.
    pub fn set_component_cache_dir(&mut self, directory: impl Into<PathBuf>) {
        self.component_cache = Some(wasm::ComponentCache::new(directory.into()));
    }

    /// Returns the shared engine used to compile plugin components.
    #[must_use]
    pub const fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Advances the engine epoch.
    ///
    /// The composition root should call this periodically while plugins run so
    /// instances that exceed [`PluginLimits::epoch_deadline`] are interrupted
    /// even when they do not allocate or consume fuel.
    pub fn increment_epoch(&self) {
        self.engine.increment_epoch();
    }

    /// Returns the host application metadata recorded at startup.
    #[must_use]
    pub const fn host_metadata(&self) -> AppMetadata {
        self.host_metadata
    }

    /// Discovers and validates plugins under the supplied roots.
    #[must_use]
    pub fn discover(&self, roots: &[PathBuf]) -> DiscoveryReport {
        manifest::discover(roots)
    }

    /// Instantiates a discovered Wasm plugin under an explicit capability grant.
    ///
    /// The host uses a per-instance in-memory vault view for plugin reads and
    /// writes. Call [`Self::load_package_with_vault`] or
    /// [`Self::load_wasm_with_vault`] to connect a real vault.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the descriptor is not a Wasm plugin, the
    /// grant does not belong to the plugin, or the component cannot be compiled
    /// or instantiated.
    pub fn load_wasm(
        &self,
        descriptor: &PluginDescriptor,
        grant: CapabilityGrant,
        limits: PluginLimits,
    ) -> Result<WasmPlugin, PluginHostError> {
        self.load_package(&WasmPackage::read(descriptor)?, grant, limits)
    }

    /// Instantiates a plugin from bytes that were already read, so that they
    /// are the ones the caller checked.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the grant does not belong to the plugin,
    /// or the component cannot be compiled or instantiated.
    pub fn load_package(
        &self,
        package: &WasmPackage,
        grant: CapabilityGrant,
        limits: PluginLimits,
    ) -> Result<WasmPlugin, PluginHostError> {
        self.load_package_with_vault(package, grant, limits, Arc::new(MemoryVault::new()))
    }

    /// Instantiates a discovered Wasm plugin backed by `vault`.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the descriptor is not a Wasm plugin, the
    /// grant does not belong to the plugin, or the component cannot be compiled
    /// or instantiated.
    pub fn load_wasm_with_vault(
        &self,
        descriptor: &PluginDescriptor,
        grant: CapabilityGrant,
        limits: PluginLimits,
        vault: Arc<dyn PluginVault>,
    ) -> Result<WasmPlugin, PluginHostError> {
        self.load_package_with_vault(&WasmPackage::read(descriptor)?, grant, limits, vault)
    }

    /// Instantiates a plugin from bytes and backs its vault imports with `vault`.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the grant does not belong to the plugin,
    /// or the component cannot be compiled or instantiated.
    pub fn load_package_with_vault(
        &self,
        package: &WasmPackage,
        grant: CapabilityGrant,
        limits: PluginLimits,
        vault: Arc<dyn PluginVault>,
    ) -> Result<WasmPlugin, PluginHostError> {
        self.load_package_with_vault_and_secrets(
            package,
            grant,
            limits,
            vault,
            Arc::new(crate::secrets::MemorySecrets::new()),
        )
    }

    /// Instantiates a plugin from bytes, backing its vault imports with `vault`
    /// and its `read-secret` import with `secrets`.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the grant does not belong to the plugin,
    /// or the component cannot be compiled or instantiated.
    pub fn load_package_with_vault_and_secrets(
        &self,
        package: &WasmPackage,
        grant: CapabilityGrant,
        limits: PluginLimits,
        vault: Arc<dyn PluginVault>,
        secrets: Arc<dyn crate::secrets::PluginSecrets>,
    ) -> Result<WasmPlugin, PluginHostError> {
        let component = self.compile(package)?;
        WasmPlugin::instantiate(
            &self.engine,
            &self.linker,
            &package.descriptor,
            component,
            grant,
            limits,
            PluginHostServices { vault, secrets },
        )
    }

    /// Compiles a component, or takes it from the cache.
    fn compile(&self, package: &WasmPackage) -> Result<Component, PluginHostError> {
        let plugin = package.descriptor.id();
        let bytes = &package.component;
        let digest = ContentDigest::of(bytes);

        let Some(cache) = &self.component_cache else {
            return Component::new(&self.engine, bytes).map_err(|source| PluginHostError::Wasm {
                plugin: plugin.clone(),
                stage: "compile",
                source,
            });
        };
        if let Some(component) = cache.load(&self.engine, &digest) {
            return Ok(component);
        }
        let artifact =
            self.engine
                .precompile_component(bytes)
                .map_err(|source| PluginHostError::Wasm {
                    plugin: plugin.clone(),
                    stage: "compile",
                    source,
                })?;
        cache.store(&digest, &artifact);
        // SAFETY: the artifact was produced immediately above by
        // `Engine::precompile_component` from the same engine and component
        // bytes; it has not been persisted or read from an untrusted source.
        unsafe { Component::deserialize(&self.engine, &artifact) }.map_err(|source| {
            PluginHostError::Wasm {
                plugin: plugin.clone(),
                stage: "compile",
                source,
            }
        })
    }

    /// Loads and validates a Tier 1 declarative extension.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the descriptor is not declarative, the
    /// file cannot be parsed, or the typed extension is invalid.
    pub fn load_declarative(
        &self,
        descriptor: &PluginDescriptor,
    ) -> Result<DeclarativeExtension, PluginHostError> {
        self.load_declarative_with_digest(descriptor)
            .map(|(extension, _digest)| extension)
    }

    /// Loads and validates a Tier 1 declarative extension and returns the
    /// digest of the entry file bytes that were parsed.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the descriptor is not declarative, the
    /// file cannot be parsed, or the typed extension is invalid.
    pub fn load_declarative_with_digest(
        &self,
        descriptor: &PluginDescriptor,
    ) -> Result<(DeclarativeExtension, ContentDigest), PluginHostError> {
        if descriptor.tier() != PluginTier::Declarative {
            return Err(PluginHostError::InvalidManifest {
                plugin: descriptor.id().to_string(),
                field: "tier",
                reason: "expected the `declarative` tier".to_owned(),
            });
        }
        declarative::load(descriptor)
    }
}
