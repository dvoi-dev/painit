//! High-level plugin host facade.
//!
//! The host owns the component-model engine, the capability-checked linker, and
//! discovery helpers. Every loaded plugin gets its own sandboxed store.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dvoix_core::{AppMetadata, CapabilityGrant};
use wasmtime::Engine;
use wasmtime::component::Linker;

use crate::declarative::{self, DeclarativeExtension};
use crate::error::PluginHostError;
use crate::manifest::{self, DiscoveryReport, PluginDescriptor, PluginTier};
use crate::wasm::{self, PluginLimits, PluginState, WasmPlugin};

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
            .name("dvoix-plugin-epoch".to_owned())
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

/// Owns the `wasmtime` engine and plugin discovery policy.
pub struct PluginHost {
    engine: Engine,
    linker: Linker<PluginState>,
    host_metadata: AppMetadata,
    _watchdog: Option<WatchdogThread>,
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
        })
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
    /// Phase 3 uses a per-instance in-memory vault view for plugin reads and
    /// writes. It is capability-checked and sandboxed, but it is not a
    /// persistence layer; the composition root will supply the real vault
    /// adapter in a later plan.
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
        if descriptor.tier() != PluginTier::Wasm {
            return Err(PluginHostError::InvalidManifest {
                plugin: descriptor.id().to_string(),
                field: "tier",
                reason: "expected the `wasm` tier".to_owned(),
            });
        }
        WasmPlugin::instantiate(&self.engine, &self.linker, descriptor, grant, limits)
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
