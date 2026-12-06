//! Sandboxed hybrid plugin host for `dvoix`.
//!
//! The host implements the two tiers fixed by
//! [ADR-0003](../../docs/adr/0003-plugin-architecture-and-runtime.md):
//!
//! * **Tier 1 — declarative extensions:** typed `TOML`/`JSON` themes, keymaps,
//!   and snippets loaded without executing plugin code.
//!
//! `dvoix-plugin-host` depends only on `dvoix-core` and never links `gpui` or
//! `dvoix-ui`.

mod declarative;
mod error;
mod manifest;

pub use declarative::{
    DeclarativeExtension, KeyBinding, Keymap, Snippet, SnippetPack, ThemeTokens,
};
pub use error::PluginHostError;
pub use manifest::{
    DeclarativeKind, DiscoveryReport, PluginDescriptor, PluginDiagnostic, PluginTier, discover,
    load_descriptor,
};
