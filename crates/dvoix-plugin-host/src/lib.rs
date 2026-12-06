//! Sandboxed WebAssembly plugin host for `dvoix`.

use dvoix_core::AppMetadata;
use thiserror::Error;
use wasmtime::{Config, Engine};

/// Errors raised while configuring the plugin runtime.
#[derive(Debug, Error)]
pub enum PluginHostError {
    /// The WebAssembly engine rejected its configuration.
    #[error("failed to initialize the WebAssembly engine")]
    Engine(#[from] wasmtime::Error),
}

/// Owns the `wasmtime` engine that will execute sandboxed plugin components.
#[derive(Debug)]
pub struct PluginHost {
    engine: Engine,
    host_metadata: AppMetadata,
}

impl PluginHost {
    /// Creates a plugin host with the WebAssembly component model enabled.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::Engine`] when `wasmtime` rejects the engine
    /// configuration.
    pub fn new() -> Result<Self, PluginHostError> {
        let mut config = Config::new();
        config.wasm_component_model(true);
        let engine = Engine::new(&config)?;

        Ok(Self {
            engine,
            host_metadata: AppMetadata::current(),
        })
    }

    /// Returns the shared engine used to compile plugin components.
    #[must_use]
    pub const fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Returns the host application metadata recorded at startup.
    #[must_use]
    pub const fn host_metadata(&self) -> AppMetadata {
        self.host_metadata
    }
}

#[cfg(test)]
mod tests {
    use super::PluginHost;

    #[test]
    fn plugin_host_initializes_component_engine() {
        let host = PluginHost::new().expect("component engine should initialize");

        assert!(std::mem::size_of_val(host.engine()) > 0);
        assert_eq!(host.host_metadata().name(), dvoix_core::APP_NAME);
    }
}
