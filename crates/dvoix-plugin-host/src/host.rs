//! High-level plugin host facade.
//!
//! The host owns the component-model engine, the capability-checked linker, and
//! discovery helpers. Every loaded plugin gets its own sandboxed store.

use std::path::PathBuf;

use dvoix_core::{AppMetadata, CapabilityGrant};
use wasmtime::Engine;
use wasmtime::component::Linker;

use crate::declarative::{self, DeclarativeExtension};
use crate::error::PluginHostError;
use crate::manifest::{self, DiscoveryReport, PluginDescriptor, PluginTier};
use crate::wasm::{self, PluginLimits, PluginState, WasmPlugin};

/// Owns the `wasmtime` engine and plugin discovery policy.
pub struct PluginHost {
    engine: Engine,
    linker: Linker<PluginState>,
    host_metadata: AppMetadata,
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
        let (engine, linker) = wasm::build_engine()?;
        Ok(Self {
            engine,
            linker,
            host_metadata: AppMetadata::current(),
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
