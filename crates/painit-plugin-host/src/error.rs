//! Typed failures raised by the hybrid plugin host.
//!
//! Every failure path in this crate returns a [`PluginHostError`]; no plugin
//! trap, malformed manifest, or capability violation is allowed to escape as a
//! panic.

use std::path::PathBuf;

use painit_core::{Capability, PluginContractError, PluginId};
use thiserror::Error;

/// Errors raised while discovering, loading, or invoking plugins.
#[derive(Debug, Error)]
pub enum PluginHostError {
    /// The WebAssembly engine rejected its configuration.
    #[error("failed to initialize the WebAssembly engine: {0}")]
    Engine(#[source] wasmtime::Error),

    /// The capability-checked host imports could not be linked.
    #[error("failed to build the plugin host linker: {0}")]
    Linker(#[source] wasmtime::Error),

    /// A filesystem operation failed.
    #[error("failed to access `{path}`: {source}")]
    Io {
        /// Path that could not be read or written.
        path: PathBuf,
        /// Underlying operating-system error.
        #[source]
        source: std::io::Error,
    },

    /// A TOML manifest or declarative extension failed to parse.
    #[error("failed to parse TOML in `{path}`: {source}")]
    Toml {
        /// File that failed to parse.
        path: PathBuf,
        /// Parser diagnostic.
        #[source]
        source: Box<toml::de::Error>,
    },

    /// A JSON declarative extension failed to parse.
    #[error("failed to parse JSON in `{path}`: {source}")]
    Json {
        /// File that failed to parse.
        path: PathBuf,
        /// Parser diagnostic.
        #[source]
        source: serde_json::Error,
    },

    /// A `painit-core` plugin contract invariant was violated.
    #[error("plugin contract violation: {0}")]
    Contract(#[from] PluginContractError),

    /// A manifest field was present but semantically invalid.
    #[error("plugin `{plugin}` has an invalid `{field}` field: {reason}")]
    InvalidManifest {
        /// Plugin identifier, or its manifest path when the id is unreadable.
        plugin: String,
        /// Offending manifest field.
        field: &'static str,
        /// Explanation of the violated rule.
        reason: String,
    },

    /// A manifest omitted a field required by its tier.
    #[error("plugin `{plugin}` must declare `{field}` for the `{tier}` tier")]
    MissingManifestField {
        /// Plugin identifier.
        plugin: String,
        /// Missing field.
        field: &'static str,
        /// Plugin tier.
        tier: &'static str,
    },

    /// A manifest entry point escaped the plugin directory.
    #[error("plugin `{plugin}` entry point `{entry}` escapes its plugin directory")]
    EntryPointEscape {
        /// Plugin identifier.
        plugin: String,
        /// Entry point as written in the manifest.
        entry: String,
    },

    /// A manifest entry point did not exist or was not a regular file.
    #[error("plugin `{plugin}` entry point `{entry}` is not a readable file")]
    EntryPointMissing {
        /// Plugin identifier.
        plugin: String,
        /// Entry point as written in the manifest.
        entry: String,
    },

    /// A plugin asset exceeded the host's size limit.
    #[error("plugin asset `{path}` exceeds the {max_bytes}-byte limit")]
    FileTooLarge {
        /// Offending file.
        path: PathBuf,
        /// Maximum permitted size in bytes.
        max_bytes: u64,
    },

    /// A declarative extension used an unsupported file extension.
    #[error("declarative plugin `{plugin}` entry point `{entry}` must be `.toml` or `.json`")]
    UnsupportedDeclarativeFormat {
        /// Plugin identifier.
        plugin: PluginId,
        /// Offending entry point.
        entry: PathBuf,
    },

    /// A typed declarative extension violated a validation rule.
    #[error("declarative plugin `{plugin}` is invalid: {message}")]
    InvalidDeclarative {
        /// Plugin identifier.
        plugin: PluginId,
        /// Validation diagnostic.
        message: String,
    },

    /// A Wasm plugin returned a panel payload that could not be decoded.
    #[error("plugin `{plugin}` returned an invalid declarative panel: {message}")]
    InvalidPanel {
        /// Plugin identifier.
        plugin: PluginId,
        /// Decoding or validation diagnostic.
        message: String,
    },

    /// A declarative UI event could not be serialized for the plugin.
    #[error("plugin `{plugin}` could not receive a declarative UI event: {message}")]
    InvalidUiEvent {
        /// Plugin identifier.
        plugin: PluginId,
        /// Serialization diagnostic.
        message: String,
    },

    /// A plugin referenced a command outside its own namespace.
    #[error("plugin `{plugin}` cannot use command `{command}`: {message}")]
    CommandOutOfScope {
        /// Plugin identifier.
        plugin: PluginId,
        /// Offending command identifier.
        command: String,
        /// Why the command was rejected.
        message: &'static str,
    },

    /// A lifecycle event could not be serialized for the plugin.
    #[error("plugin `{plugin}` could not receive a lifecycle event: {message}")]
    InvalidLifecycleEvent {
        /// Plugin identifier.
        plugin: PluginId,
        /// Serialization diagnostic.
        message: String,
    },

    /// A plugin returned a payload larger than the host allows.
    #[error(
        "plugin `{plugin}` returned an oversized {kind} payload ({found} bytes; maximum {max})"
    )]
    OversizedOutput {
        /// Plugin identifier.
        plugin: PluginId,
        /// Payload kind (`markdown`).
        kind: &'static str,
        /// Observed byte length.
        found: usize,
        /// Maximum accepted byte length.
        max: usize,
    },

    /// A host-side input exceeded the size a plugin may receive.
    #[error("plugin `{plugin}` received an oversized {kind} input ({found} bytes; maximum {max})")]
    OversizedInput {
        /// Plugin identifier.
        plugin: PluginId,
        /// Payload kind (`markdown`).
        kind: &'static str,
        /// Observed byte length.
        found: usize,
        /// Maximum accepted byte length.
        max: usize,
    },

    /// The host-side resource limits are unusable.
    #[error("invalid plugin limits: {reason}")]
    InvalidLimits {
        /// Why the limits were rejected.
        reason: String,
    },

    /// A plugin requested a capability it was not granted.
    #[error("plugin `{plugin}` requires capability `{capability}` which is not granted")]
    CapabilityDenied {
        /// Plugin whose capability check failed.
        plugin: PluginId,
        /// Capability the plugin attempted to exercise.
        capability: Capability,
    },

    /// A WebAssembly operation failed without producing a trap.
    #[error("plugin `{plugin}` failed to {stage}: {source}")]
    Wasm {
        /// Plugin being executed.
        plugin: PluginId,
        /// Operation that failed (`compile`, `instantiate`, or `call`).
        stage: &'static str,
        /// Underlying `wasmtime` error.
        #[source]
        source: wasmtime::Error,
    },

    /// A plugin trapped during execution.
    #[error("plugin `{plugin}` trapped: {message}")]
    Trap {
        /// Plugin that trapped.
        plugin: PluginId,
        /// Human-readable trap diagnostic.
        message: String,
    },

    /// A plugin consumed all of its fuel budget.
    #[error("plugin `{plugin}` exhausted its fuel budget")]
    FuelExhausted {
        /// Plugin that exhausted its budget.
        plugin: PluginId,
    },

    /// A plugin exceeded a host-operation, scan, or cumulative budget.
    #[error("plugin `{plugin}` exceeded the {budget} budget")]
    BudgetExhausted {
        /// Plugin identifier.
        plugin: PluginId,
        /// Budget that was exceeded.
        budget: &'static str,
    },

    /// A plugin exceeded its epoch deadline.
    #[error("plugin `{plugin}` exceeded its epoch deadline")]
    EpochTimeout {
        /// Plugin that timed out.
        plugin: PluginId,
    },

    /// A plugin returned a non-zero status without a recorded denial.
    #[error("plugin `{plugin}` returned error status {status}")]
    PluginStatus {
        /// Plugin that returned the status.
        plugin: PluginId,
        /// Status code returned through the WIT contract.
        status: u32,
    },

    /// A plugin has been quarantined after a fault.
    #[error("plugin `{plugin}` is quarantined: {reason}")]
    Quarantined {
        /// Quarantined plugin.
        plugin: PluginId,
        /// Reason recorded at quarantine time.
        reason: String,
    },
}
