//! Sandboxed hybrid plugin host for `painit`.
//!
//! The host implements the two tiers fixed by
//! [ADR-0003](../../docs/adr/0003-plugin-architecture-and-runtime.md):
//!
//! * **Tier 1 — declarative extensions:** typed `TOML`/`JSON` themes, keymaps,
//!   and snippets loaded without executing plugin code.
//! * **Tier 2 — WebAssembly components:** capability-gated `wasmtime` +
//!   Component Model instances defined by [`wit::contract_file`].
//!
//! `painit-plugin-host` depends only on `painit-core` and never links `gpui` or
//! `painit-ui`. Plugin UI is emitted as `painit_core::DeclarativeUiNode` trees.

mod declarative;
mod error;
mod host;
mod io;
mod manifest;
mod secrets;
mod vault;
#[allow(
    unreachable_pub,
    clippy::redundant_pub_crate,
    reason = "Wasm runtime helpers are crate-internal but shared by sibling modules"
)]
mod wasm;

pub use declarative::{
    DeclarativeExtension, KeyBinding, Keymap, Snippet, SnippetPack, ThemeTokens,
};
pub use error::PluginHostError;
pub use host::{EpochWatchdog, PluginHost, WasmPackage};
pub use manifest::{
    DeclarativeKind, DiscoveryReport, PluginDescriptor, PluginDiagnostic, PluginTier, discover,
    load_descriptor,
};
pub use secrets::{MemorySecrets, PluginSecrets};
pub use vault::{MemoryVault, PluginVault, PluginVaultError};
pub use wasm::{LogLevel, PluginLimits, PluginLog, PluginStatus, WasmPlugin};

/// Bundled WIT contract file name.
pub mod wit {
    /// Returns the canonical WIT contract file name relative to the crate root.
    #[must_use]
    pub const fn contract_file() -> &'static str {
        "wit/painit-plugin.wit"
    }
}
