//! Sandboxed WebAssembly Component Model runtime.
//!
//! Each plugin instance receives its own `wasmtime::Store`, fuel budget, memory
//! limiter, capability grant, and quarantine status. A trap, fuel exhaustion, or
//! capability violation is converted into a typed [`PluginHostError`] and the
//! offending plugin is quarantined without unwinding into the host process.
//!
//! Capability-checked vault imports call the [`PluginVault`] supplied to each
//! instance. Hosts without a vault use an empty [`crate::vault::MemoryVault`]; desktop
//! builds wrap `FsVault` so plugins read and write real notes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use painit_core::frontmatter::MetadataValue;
use painit_core::markdown::{Document, WikiLink};
use painit_core::{
    Capability, CapabilityGrant, CapabilitySet, CommandId, CommandRegistration, CommandRegistry,
    ContentDigest, DeclarativeUiNode, LifecycleEvent, NotePath, PluginId, PluginManifest, UiEvent,
    UiPanel,
};
use serde::Deserialize;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, Trap};

use crate::error::PluginHostError;
use crate::manifest::PluginDescriptor;
use crate::secrets::PluginSecrets;
use crate::vault::PluginVault;

/// Successful WIT status code.
const STATUS_OK: u32 = 0;
/// Capability-denied WIT status code.
const STATUS_DENIED: u32 = 1;
/// Invalid-request WIT status code.
const STATUS_INVALID: u32 = 2;
/// Maximum diagnostic lines retained from one plugin.
const MAX_PLUGIN_LOGS: usize = 1024;
/// Maximum non-fatal diagnostics retained from one plugin.
const MAX_PLUGIN_DIAGNOSTICS: usize = 256;
/// Maximum bytes retained for one non-fatal diagnostic.
const MAX_PLUGIN_DIAGNOSTIC_BYTES: usize = 4 * 1024;
/// Maximum commands one plugin may register.
const MAX_PLUGIN_COMMANDS: usize = 256;
/// Maximum status notices retained from one plugin between drains.
const MAX_PLUGIN_NOTICES: usize = 64;
/// Maximum bytes retained for one status notice.
const MAX_PLUGIN_NOTICE_BYTES: usize = 4 * 1024;
/// Maximum bytes accepted for one host-visible plugin string.
const MAX_PLUGIN_STRING_BYTES: usize = 256 * 1024;
/// Maximum bytes accepted for one note body.
const MAX_PLUGIN_NOTE_BYTES: usize = 2 * 1024 * 1024;
/// Maximum host bytes retained across logs, commands, and notes for one plugin.
const MAX_PLUGIN_RETAINED_BYTES: usize = 8 * 1024 * 1024;
/// Maximum JSON bytes accepted for one declarative panel.
const MAX_PLUGIN_PANEL_BYTES: usize = 256 * 1024;
/// Maximum bytes accepted from one Markdown transform.
const MAX_PLUGIN_MARKDOWN_BYTES: usize = 8 * 1024 * 1024;
/// Maximum matches returned by one index query.
const MAX_PLUGIN_QUERY_RESULTS: usize = 256;
/// Cache format revision; bump when the persisted artifact layout changes.
const COMPONENT_CACHE_FORMAT: &str = "v1";
/// Maximum accepted size of one serialized component artifact.
const COMPONENT_CACHE_MAX_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum number of serialized component artifacts retained on disk.
const COMPONENT_CACHE_MAX_ENTRIES: usize = 64;
/// Raw length of a SHA-256 content digest in bytes.
const DIGEST_BYTES: usize = 32;

/// Per-user cache of compiled component artifacts.
///
/// Compiling a Component Model module takes noticeably longer than
/// deserializing a previously compiled artifact, so plugins that are enabled
/// on several launches should pay compilation only once. The cache is
/// best-effort: any read or write failure falls back to compiling from source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComponentCache {
    directory: PathBuf,
}

impl ComponentCache {
    pub(crate) const fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    fn entry_path(&self, digest: &ContentDigest) -> PathBuf {
        self.directory
            .join(format!("component-{COMPONENT_CACHE_FORMAT}-{digest}.cwasm"))
    }

    /// Loads a cached artifact produced from `digest`, if it is intact.
    pub(crate) fn load(&self, engine: &Engine, digest: &ContentDigest) -> Option<Component> {
        let bytes =
            crate::io::read_bounded_bytes(&self.entry_path(digest), COMPONENT_CACHE_MAX_BYTES)
                .ok()?;
        let (checksum, artifact) = bytes.split_at_checked(DIGEST_BYTES)?;
        let checksum = <[u8; DIGEST_BYTES]>::try_from(checksum).ok()?;
        if ContentDigest::from_bytes(checksum) != ContentDigest::of(artifact) {
            return None;
        }
        // SAFETY: the artifact was produced by `Engine::precompile_component`
        // in this process, or read back from the per-user cache after its
        // SHA-256 checksum above matched. Plugins cannot write to the cache
        // directory because Wasm instances have no filesystem capability.
        unsafe { Component::deserialize(engine, artifact) }.ok()
    }

    /// Stores one precompiled artifact, replacing any previous entry.
    pub(crate) fn store(&self, digest: &ContentDigest, artifact: &[u8]) {
        let max_bytes = usize::try_from(COMPONENT_CACHE_MAX_BYTES).unwrap_or(usize::MAX);
        if artifact.len() > max_bytes {
            return;
        }
        if fs::create_dir_all(&self.directory).is_err() {
            return;
        }

        let mut bytes = Vec::with_capacity(DIGEST_BYTES.saturating_add(artifact.len()));
        bytes.extend_from_slice(ContentDigest::of(artifact).as_bytes());
        bytes.extend_from_slice(artifact);

        let path = self.entry_path(digest);
        let temporary = self
            .directory
            .join(format!(".component-{}-{digest}.tmp", std::process::id()));
        if fs::write(&temporary, &bytes).is_err() {
            let _ = fs::remove_file(&temporary);
            return;
        }
        if fs::rename(&temporary, &path).is_err() {
            // Windows cannot atomically replace an existing file.
            let _ = fs::remove_file(&path);
            if fs::rename(&temporary, &path).is_err() {
                let _ = fs::remove_file(&temporary);
                return;
            }
        }
        self.prune();
    }

    /// Drops the oldest artifacts once the cache exceeds its entry budget.
    fn prune(&self) {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        let mut artifacts: Vec<(SystemTime, PathBuf)> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name();
                let name = name.to_str()?;
                if !name.starts_with("component-")
                    || !Path::new(name)
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("cwasm"))
                {
                    return None;
                }
                let modified = entry
                    .metadata()
                    .ok()?
                    .modified()
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                Some((modified, entry.path()))
            })
            .collect();
        let excess = artifacts.len().saturating_sub(COMPONENT_CACHE_MAX_ENTRIES);
        if excess == 0 {
            return;
        }
        artifacts.sort_unstable_by_key(|(modified, _)| *modified);
        for (_, path) in artifacts.into_iter().take(excess) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Generated `wasmtime` bindings for `wit/painit-plugin.wit`.
#[allow(
    unreachable_pub,
    missing_debug_implementations,
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    reason = "generated wasmtime bindings are outside manual lint control"
)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "plugin",
    });
}

/// Tables one plugin may create. A component built from Rust has one for its
/// own functions and one more for each adapter module linked into it.
const MAX_TABLES: usize = 8;

/// Resource limits applied to one plugin instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginLimits {
    /// Fuel granted to every host-invoked plugin call.
    pub fuel: u64,
    /// Maximum bytes any single plugin linear memory may grow to.
    pub max_memory_bytes: usize,
    /// Maximum number of instances the plugin store may create.
    pub max_instances: usize,
    /// Maximum number of elements any single plugin table may grow to.
    pub max_table_elements: usize,
    /// Epoch ticks allowed before the plugin is interrupted.
    pub epoch_deadline: u64,
    /// Host import calls allowed during one export invocation.
    pub max_host_ops_per_call: u32,
    /// Bytes a plugin may scan through index queries in one call.
    pub max_query_scan_bytes_per_call: usize,
    /// Lifetime fuel budget across every invocation, or `None` for unlimited.
    pub max_cumulative_fuel: Option<u64>,
}

impl Default for PluginLimits {
    fn default() -> Self {
        Self {
            fuel: 50_000_000,
            max_memory_bytes: 64 * 1024 * 1024,
            max_instances: 16,
            max_table_elements: 10_000,
            epoch_deadline: 10,
            max_host_ops_per_call: 1000,
            max_query_scan_bytes_per_call: 16 * 1024 * 1024,
            max_cumulative_fuel: Some(1_000_000_000),
        }
    }
}

impl PluginLimits {
    /// Rejects zero budgets that would make every plugin call fail obscurely.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::InvalidLimits`] for a zero fuel, memory,
    /// instance, table, epoch, host-op, scan, or cumulative-fuel budget.
    pub fn validate(&self) -> Result<(), PluginHostError> {
        let zero = |name: &str| PluginHostError::InvalidLimits {
            reason: format!("`{name}` must be greater than zero"),
        };
        if self.fuel == 0 {
            return Err(zero("fuel"));
        }
        if self.max_memory_bytes == 0 {
            return Err(zero("max_memory_bytes"));
        }
        if self.max_instances == 0 {
            return Err(zero("max_instances"));
        }
        if self.max_table_elements == 0 {
            return Err(zero("max_table_elements"));
        }
        if self.epoch_deadline == 0 {
            return Err(zero("epoch_deadline"));
        }
        if self.max_host_ops_per_call == 0 {
            return Err(zero("max_host_ops_per_call"));
        }
        if self.max_query_scan_bytes_per_call == 0 {
            return Err(zero("max_query_scan_bytes_per_call"));
        }
        if self.max_cumulative_fuel == Some(0) {
            return Err(zero("max_cumulative_fuel"));
        }
        Ok(())
    }
}

/// Diagnostics level emitted through the WIT host import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    /// Verbose development diagnostics.
    Debug,
    /// Normal informational message.
    Info,
    /// Recoverable warning.
    Warn,
    /// Error requiring user attention.
    Error,
}

/// One diagnostic line emitted by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginLog {
    /// Requested verbosity.
    pub level: LogLevel,
    /// Diagnostic text.
    pub message: String,
}

/// Lifecycle status of an instantiated plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    /// The plugin can be invoked.
    Active,
    /// The plugin faulted and must not be invoked again.
    Quarantined {
        /// Diagnostic recorded when the plugin was quarantined.
        reason: String,
    },
}

impl PluginStatus {
    /// Returns whether the plugin is still active.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }
}

impl LogLevel {
    /// Decodes the numeric WIT representation used by `log`.
    const fn from_wit(level: u32) -> Self {
        match level {
            0 => Self::Debug,
            1 => Self::Info,
            2 => Self::Warn,
            _ => Self::Error,
        }
    }
}

/// Per-instance state backing the capability-checked host imports.
pub(crate) struct PluginState {
    plugin_id: PluginId,
    granted: CapabilitySet,
    limiter: StoreLimits,
    logs: Vec<PluginLog>,
    commands: CommandRegistry,
    vault: Arc<dyn PluginVault>,
    secrets: Arc<dyn PluginSecrets>,
    data_path: Option<PathBuf>,
    notices: Vec<String>,
    retained_bytes: usize,
    denied: Option<Capability>,
    diagnostics: Vec<String>,
    call_host_ops: u32,
    max_host_ops: u32,
    call_scan_bytes: usize,
    max_scan_bytes: usize,
}

impl std::fmt::Debug for PluginState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PluginState")
            .field("plugin_id", &self.plugin_id)
            .field("granted", &self.granted)
            .field("logs", &self.logs)
            .field("commands", &self.commands)
            .field("vault", &self.vault)
            .field("secrets", &self.secrets)
            .field("data_path", &self.data_path)
            .field("notices", &self.notices)
            .field("retained_bytes", &self.retained_bytes)
            .field("denied", &self.denied)
            .finish_non_exhaustive()
    }
}

impl PluginState {
    #[cfg(test)]
    fn new(
        plugin_id: PluginId,
        granted: CapabilitySet,
        limiter: StoreLimits,
        data_path: Option<PathBuf>,
    ) -> Self {
        Self::with_vault(
            plugin_id,
            granted,
            limiter,
            data_path,
            Arc::new(crate::vault::MemoryVault::new()),
        )
    }

    #[cfg(test)]
    fn with_vault(
        plugin_id: PluginId,
        granted: CapabilitySet,
        limiter: StoreLimits,
        data_path: Option<PathBuf>,
        vault: Arc<dyn PluginVault>,
    ) -> Self {
        Self::with_vault_and_secrets(
            plugin_id,
            granted,
            limiter,
            data_path,
            vault,
            Arc::new(crate::secrets::MemorySecrets::new()),
        )
    }

    fn with_vault_and_secrets(
        plugin_id: PluginId,
        granted: CapabilitySet,
        limiter: StoreLimits,
        data_path: Option<PathBuf>,
        vault: Arc<dyn PluginVault>,
        secrets: Arc<dyn PluginSecrets>,
    ) -> Self {
        Self {
            plugin_id,
            granted,
            limiter,
            logs: Vec::new(),
            commands: CommandRegistry::new(),
            vault,
            secrets,
            data_path,
            notices: Vec::new(),
            retained_bytes: 0,
            denied: None,
            diagnostics: Vec::new(),
            call_host_ops: 0,
            max_host_ops: 1000,
            call_scan_bytes: 0,
            max_scan_bytes: 16 * 1024 * 1024,
        }
    }

    const fn configure_budgets(&mut self, max_host_ops: u32, max_scan_bytes: usize) {
        self.max_host_ops = max_host_ops;
        self.max_scan_bytes = max_scan_bytes;
    }

    /// Returns whether one more host operation fits the per-call budget.
    fn take_host_op(&mut self) -> bool {
        if self.call_host_ops >= self.max_host_ops {
            self.record_diagnostic("plugin host-operation budget exceeded");
            return false;
        }
        self.call_host_ops = self.call_host_ops.saturating_add(1);
        true
    }

    /// Records a bounded non-fatal diagnostic.
    fn record_diagnostic(&mut self, message: impl Into<String>) {
        if self.diagnostics.len() >= MAX_PLUGIN_DIAGNOSTICS {
            return;
        }
        let mut message = message.into();
        if message.len() > MAX_PLUGIN_DIAGNOSTIC_BYTES {
            let mut end = MAX_PLUGIN_DIAGNOSTIC_BYTES.saturating_sub(3);
            while end > 0 && !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
            message.push_str("...");
        }
        self.diagnostics.push(message);
    }

    /// Reserves host-retained bytes, rejecting the operation when the budget is
    /// exhausted.
    fn retain_bytes(&mut self, bytes: usize) -> bool {
        match self.retained_bytes.checked_add(bytes) {
            Some(total) if total <= MAX_PLUGIN_RETAINED_BYTES => {
                self.retained_bytes = total;
                true
            }
            _ => {
                self.record_diagnostic("plugin retained-string limit exceeded");
                false
            }
        }
    }

    /// Releases host-retained bytes after an overwrite or failed registration.
    const fn release_bytes(&mut self, bytes: usize) {
        self.retained_bytes = self.retained_bytes.saturating_sub(bytes);
    }

    const fn deny(&mut self, capability: Capability) -> u32 {
        if self.denied.is_none() {
            self.denied = Some(capability);
        }
        STATUS_DENIED
    }

    fn allowed(&self, capability: Capability) -> bool {
        self.granted.contains(capability)
    }
}

impl bindings::painit::plugin::host::Host for PluginState {
    fn log(&mut self, level: u32, message: String) {
        if !self.take_host_op() {
            return;
        }
        if message.len() > MAX_PLUGIN_STRING_BYTES {
            self.record_diagnostic("plugin log message exceeds the byte limit");
            return;
        }
        if self.logs.len() >= MAX_PLUGIN_LOGS {
            self.record_diagnostic("plugin log limit exceeded");
            return;
        }
        if self.retain_bytes(message.len()) {
            self.logs.push(PluginLog {
                level: LogLevel::from_wit(level),
                message,
            });
        }
    }

    fn register_command(&mut self, command_id: String, title: String) -> u32 {
        if !self.take_host_op() {
            return STATUS_INVALID;
        }
        if !self.allowed(Capability::CommandsRegister) {
            return self.deny(Capability::CommandsRegister);
        }
        if command_id.len() > MAX_PLUGIN_STRING_BYTES || title.len() > MAX_PLUGIN_STRING_BYTES {
            self.record_diagnostic("plugin command string exceeds the byte limit");
            return STATUS_INVALID;
        }
        if self.commands.len() >= MAX_PLUGIN_COMMANDS {
            self.record_diagnostic("plugin command registration limit exceeded");
            return STATUS_INVALID;
        }
        let id_component = self
            .plugin_id
            .as_str()
            .len()
            .saturating_add(1)
            .saturating_add(command_id.len());
        let bytes = id_component
            .saturating_mul(2)
            .saturating_add(self.plugin_id.as_str().len())
            .saturating_add(title.len());
        if !self.retain_bytes(bytes) {
            return STATUS_INVALID;
        }
        let Ok(id) = CommandId::scoped(&self.plugin_id, &command_id) else {
            self.release_bytes(bytes);
            self.record_diagnostic(format!("invalid command identifier `{command_id}`"));
            return STATUS_INVALID;
        };
        let registration = CommandRegistration::new(id, self.plugin_id.clone(), title);
        match self.commands.register(&self.granted, registration) {
            Ok(()) => STATUS_OK,
            Err(error) => {
                self.release_bytes(bytes);
                self.record_diagnostic(error.to_string());
                STATUS_INVALID
            }
        }
    }

    fn read_note(&mut self, path: String) -> Option<String> {
        if !self.take_host_op() {
            return None;
        }
        if !self.allowed(Capability::VaultRead) {
            let _ = self.deny(Capability::VaultRead);
            return None;
        }
        let Ok(path) = NotePath::parse(&path) else {
            self.record_diagnostic("plugin read path is not a valid note path");
            return None;
        };
        self.vault.read(path.as_str())
    }

    fn write_note(&mut self, path: String, content: String) -> u32 {
        if !self.take_host_op() {
            return STATUS_INVALID;
        }
        if !self.allowed(Capability::VaultWrite) {
            return self.deny(Capability::VaultWrite);
        }
        if path.len() > MAX_PLUGIN_STRING_BYTES || content.len() > MAX_PLUGIN_NOTE_BYTES {
            self.record_diagnostic("plugin note exceeds the byte limit");
            return STATUS_INVALID;
        }
        let Ok(path) = NotePath::parse(&path) else {
            self.record_diagnostic("plugin write path is not a valid note path");
            return STATUS_INVALID;
        };
        let previous = self.vault.read(path.as_str());
        let new_bytes = path.as_str().len().saturating_add(content.len());
        match &previous {
            Some(previous) => {
                let previous_bytes = path.as_str().len().saturating_add(previous.len());
                if new_bytes > previous_bytes {
                    if !self.retain_bytes(new_bytes.saturating_sub(previous_bytes)) {
                        return STATUS_INVALID;
                    }
                } else {
                    self.release_bytes(previous_bytes.saturating_sub(new_bytes));
                }
            }
            None => {
                if !self.retain_bytes(new_bytes) {
                    return STATUS_INVALID;
                }
            }
        }
        match self.vault.write(path.as_str(), &content) {
            Ok(()) => STATUS_OK,
            Err(error) => {
                let new_bytes = path.as_str().len().saturating_add(content.len());
                if let Some(previous) = &previous {
                    let previous_bytes = path.as_str().len().saturating_add(previous.len());
                    if new_bytes > previous_bytes {
                        self.release_bytes(new_bytes.saturating_sub(previous_bytes));
                    } else {
                        let _ = self.retain_bytes(previous_bytes.saturating_sub(new_bytes));
                    }
                } else {
                    self.release_bytes(new_bytes);
                }
                self.record_diagnostic(format!("plugin note could not be written: {error}"));
                STATUS_INVALID
            }
        }
    }

    fn query_index(&mut self, query: String) -> Vec<String> {
        if !self.take_host_op() {
            return Vec::new();
        }
        if !self.allowed(Capability::IndexQuery) {
            let _ = self.deny(Capability::IndexQuery);
            return Vec::new();
        }
        if query.len() > MAX_PLUGIN_STRING_BYTES {
            self.record_diagnostic("plugin index query exceeds the byte limit");
            return Vec::new();
        }
        let mut results = Vec::new();
        let mut scanned = self.call_scan_bytes;
        let mut exceeded = false;
        for path in self.vault.list() {
            let Some(content) = self.vault.read(&path) else {
                continue;
            };
            scanned = scanned
                .saturating_add(path.len())
                .saturating_add(content.len());
            if scanned > self.max_scan_bytes {
                exceeded = true;
                break;
            }
            if content.contains(&query) {
                results.push(path);
                if results.len() >= MAX_PLUGIN_QUERY_RESULTS {
                    break;
                }
            }
        }
        self.call_scan_bytes = scanned;
        if exceeded {
            self.record_diagnostic("plugin index scan budget exceeded");
        }
        results
    }

    fn resolve_link(&mut self, link: String, source: String) -> Option<String> {
        if !self.take_host_op() {
            return None;
        }
        if !self.allowed(Capability::VaultRead) {
            let _ = self.deny(Capability::VaultRead);
            return None;
        }
        if link.len() > MAX_PLUGIN_STRING_BYTES || source.len() > MAX_PLUGIN_STRING_BYTES {
            self.record_diagnostic("plugin link resolution input exceeds the byte limit");
            return None;
        }
        let paths = self.vault.list();
        resolve_plugin_link(&paths, &link, &source)
    }

    fn metadata(&mut self, path: String) -> Option<String> {
        if !self.take_host_op() {
            return None;
        }
        if !self.allowed(Capability::VaultRead) {
            let _ = self.deny(Capability::VaultRead);
            return None;
        }
        if path.len() > MAX_PLUGIN_STRING_BYTES {
            self.record_diagnostic("plugin metadata path exceeds the byte limit");
            return None;
        }
        let path = NotePath::parse(&path).ok()?;
        let content = self.vault.read(path.as_str())?;
        let json = plugin_metadata_json(path.as_str(), &content);
        if json.len() > MAX_PLUGIN_STRING_BYTES {
            self.record_diagnostic("plugin metadata exceeds the byte limit");
            return None;
        }
        Some(json)
    }

    fn load_data(&mut self) -> Option<String> {
        if !self.take_host_op() {
            return None;
        }
        let path = self.data_path.clone()?;
        match crate::io::read_bounded_string(&path, crate::io::DATA_MAX_BYTES) {
            Ok(mut text) => {
                if text.starts_with('\u{feff}') {
                    text.drain(..'\u{feff}'.len_utf8());
                }
                Some(text)
            }
            Err(PluginHostError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                None
            }
            Err(error) => {
                self.record_diagnostic(format!("plugin data could not be read: {error}"));
                None
            }
        }
    }

    fn save_data(&mut self, json: String) -> u32 {
        if !self.take_host_op() {
            return STATUS_INVALID;
        }
        if u64::try_from(json.len()).unwrap_or(u64::MAX) > crate::io::DATA_MAX_BYTES {
            self.record_diagnostic("plugin data exceeds the byte limit");
            return STATUS_INVALID;
        }
        if serde_json::from_str::<serde_json::Value>(&json).is_err() {
            self.record_diagnostic("plugin data is not valid JSON");
            return STATUS_INVALID;
        }
        let Some(path) = self.data_path.clone() else {
            self.record_diagnostic("plugin data storage is unavailable");
            return STATUS_INVALID;
        };
        match crate::io::write_plugin_data(&path, json.as_bytes()) {
            Ok(()) => STATUS_OK,
            Err(error) => {
                self.record_diagnostic(format!("plugin data could not be saved: {error}"));
                STATUS_INVALID
            }
        }
    }

    fn read_secret(&mut self, name: String) -> Option<String> {
        if !self.take_host_op() {
            return None;
        }
        if !self.allowed(Capability::SecretsRead) {
            let _ = self.deny(Capability::SecretsRead);
            return None;
        }
        if name.len() > MAX_PLUGIN_STRING_BYTES {
            self.record_diagnostic("plugin secret name exceeds the byte limit");
            return None;
        }
        self.secrets.read(&name)
    }

    fn notice(&mut self, message: String) {
        if !self.take_host_op() {
            return;
        }
        if message.is_empty() {
            return;
        }
        if message.len() > MAX_PLUGIN_NOTICE_BYTES {
            self.record_diagnostic("plugin notice exceeds the byte limit");
            return;
        }
        if self.notices.len() >= MAX_PLUGIN_NOTICES {
            self.record_diagnostic("plugin notice limit exceeded");
            return;
        }
        self.notices.push(message);
    }
}

/// Resolves a wiki-style link against the vault's note paths.
fn resolve_plugin_link(paths: &[String], link: &str, source: &str) -> Option<String> {
    let link = link.split('|').next().unwrap_or(link);
    let link = link.split('#').next().unwrap_or(link).trim();
    if link.is_empty() {
        return None;
    }
    let target = normalize_plugin_path(link);
    let target_clean = without_md_extension(&target);
    let source = normalize_plugin_path(source);
    let source_dir = source.rsplit_once('/').map_or("", |(dir, _)| dir);
    let relative = if source_dir.is_empty() {
        target.clone()
    } else {
        normalize_plugin_path(&format!("{source_dir}/{target}"))
    };
    let relative_clean = without_md_extension(&relative);
    let target_lower = target_clean.to_ascii_lowercase();
    let suffix = format!("/{target_lower}");
    let mut candidates = Vec::new();
    for path in paths {
        let normalized = normalize_plugin_path(path);
        let clean = without_md_extension(&normalized);
        let lower = clean.to_ascii_lowercase();
        let base = normalized.rsplit('/').next().unwrap_or(&normalized);
        let base_clean = without_md_extension(base);
        let matches = if target.contains('/') {
            lower == target_lower
                || lower == relative_clean.to_ascii_lowercase()
                || lower.ends_with(&suffix)
        } else {
            base_clean.eq_ignore_ascii_case(target_clean)
        };
        if matches {
            candidates.push(path.clone());
        }
    }
    candidates.sort_by(|left, right| left.len().cmp(&right.len()).then_with(|| left.cmp(right)));
    candidates.into_iter().next()
}

fn normalize_plugin_path(path: &str) -> String {
    let mut parts = Vec::new();
    let normalized = path.replace('\\', "/");
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                let _ = parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

fn without_md_extension(path: &str) -> &str {
    let end = path.len().saturating_sub(3);
    path.get(end..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".md"))
        .then(|| path.get(..end))
        .flatten()
        .unwrap_or(path)
}

/// Builds the JSON metadata cache for one vault note.
fn plugin_metadata_json(path: &str, source: &str) -> String {
    let fallback_title = path.rsplit('/').next().unwrap_or(path);
    let fallback_title = without_md_extension(fallback_title);
    let document = Document::parse(source, fallback_title);
    let links: Vec<serde_json::Value> = document
        .links
        .iter()
        .filter(|link| !link.embed)
        .map(wiki_link_json)
        .collect();
    let embeds: Vec<serde_json::Value> = document
        .links
        .iter()
        .filter(|link| link.embed)
        .map(wiki_link_json)
        .collect();
    let headings: Vec<serde_json::Value> = document
        .headings
        .iter()
        .map(|heading| {
            serde_json::json!({
                "heading": heading.text,
                "level": heading.level.number(),
                "line": heading.line,
            })
        })
        .collect();
    let tags: Vec<serde_json::Value> = document
        .tags
        .iter()
        .map(|tag| {
            serde_json::json!({
                "tag": format!("#{}", tag.name),
                "source": match tag.source {
                    painit_core::markdown::TagSource::Frontmatter => "frontmatter",
                    painit_core::markdown::TagSource::Inline => "inline",
                },
                "line": tag.line,
            })
        })
        .collect();
    let blocks: Vec<serde_json::Value> = document
        .block_ids
        .iter()
        .map(|block| {
            serde_json::json!({
                "id": block.id,
                "line": block.line,
                "column": block.column,
            })
        })
        .collect();
    let line_count = u32::try_from(source.lines().count()).unwrap_or(u32::MAX);
    let mut sections = Vec::new();
    for (index, heading) in document.headings.iter().enumerate() {
        let end_line = document
            .headings
            .get(index.saturating_add(1))
            .map_or(line_count, |next| next.line.saturating_sub(1));
        sections.push(serde_json::json!({
            "type": "heading",
            "heading": heading.text,
            "level": heading.level.number(),
            "startLine": heading.line,
            "endLine": end_line,
        }));
    }
    let footnotes: Vec<serde_json::Value> = footnote_definitions(source)
        .into_iter()
        .map(|(id, line)| serde_json::json!({ "id": id, "line": line }))
        .collect();
    let json = serde_json::json!({
        "title": document.title,
        "headings": headings,
        "links": links,
        "embeds": embeds,
        "tags": tags,
        "blocks": blocks,
        "sections": sections,
        "frontmatter": frontmatter_json(&document.frontmatter),
        "footnotes": footnotes,
    });
    serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_owned())
}

fn wiki_link_json(link: &WikiLink) -> serde_json::Value {
    let mut original = String::new();
    if link.embed {
        original.push('!');
    }
    original.push_str("[[");
    original.push_str(&link.target);
    if let Some(heading) = &link.heading {
        original.push('#');
        original.push_str(heading);
    }
    if let Some(alias) = &link.alias {
        original.push('|');
        original.push_str(alias);
    }
    original.push_str("]]");
    serde_json::json!({
        "link": link.target,
        "original": original,
        "heading": link.heading,
        "displayText": link.alias,
        "line": link.line,
        "column": link.column,
        "position": {
            "start": link.span.start,
            "end": link.span.end,
        },
    })
}

fn frontmatter_json(frontmatter: &painit_core::frontmatter::Frontmatter) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    if let Some(title) = &frontmatter.title {
        map.insert("title".to_owned(), serde_json::Value::String(title.clone()));
    }
    if !frontmatter.aliases.is_empty() {
        map.insert(
            "aliases".to_owned(),
            serde_json::Value::Array(
                frontmatter
                    .aliases
                    .iter()
                    .map(|alias| serde_json::Value::String(alias.clone()))
                    .collect(),
            ),
        );
    }
    if !frontmatter.tags.is_empty() {
        map.insert(
            "tags".to_owned(),
            serde_json::Value::Array(
                frontmatter
                    .tags
                    .iter()
                    .map(|tag| serde_json::Value::String(tag.clone()))
                    .collect(),
            ),
        );
    }
    for (key, value) in &frontmatter.metadata {
        map.insert(key.clone(), metadata_value_json(value));
    }
    serde_json::Value::Object(map)
}

fn metadata_value_json(value: &MetadataValue) -> serde_json::Value {
    match value {
        MetadataValue::Null => serde_json::Value::Null,
        MetadataValue::Bool(value) => serde_json::Value::Bool(*value),
        MetadataValue::Integer(value) => serde_json::Value::Number((*value).into()),
        MetadataValue::Float(value) => serde_json::Number::from_f64(*value)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        MetadataValue::String(value) => serde_json::Value::String(value.clone()),
        MetadataValue::Sequence(items) => {
            serde_json::Value::Array(items.iter().map(metadata_value_json).collect())
        }
        MetadataValue::Mapping(entries) => serde_json::Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), metadata_value_json(value)))
                .collect(),
        ),
    }
}

fn footnote_definitions(source: &str) -> Vec<(String, u32)> {
    let mut definitions = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some((marker, marker_len)) = fence {
            let count = trimmed.chars().take_while(|ch| *ch == marker).count();
            if count >= marker_len
                && trimmed
                    .get(count..)
                    .is_some_and(|rest| rest.trim().is_empty())
            {
                fence = None;
            }
            continue;
        }
        let marker = trimmed.chars().next().unwrap_or('\0');
        if marker == '`' || marker == '~' {
            let count = trimmed.chars().take_while(|ch| *ch == marker).count();
            if count >= 3 {
                fence = Some((marker, count));
                continue;
            }
        }
        let Some(rest) = trimmed.strip_prefix("[^") else {
            continue;
        };
        let Some(end) = rest.find("]:") else {
            continue;
        };
        let id = rest.get(..end).unwrap_or_default().trim();
        if !id.is_empty() {
            let line_number = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
            definitions.push((id.to_owned(), line_number));
        }
    }
    definitions
}

/// Host callbacks a plugin instance uses after it is instantiated.
///
/// Bundled so instantiating a component stays within the argument budget of a
/// readable function signature.
#[derive(Debug)]
pub(crate) struct PluginHostServices {
    /// Vault backing the capability-checked note imports.
    pub(crate) vault: Arc<dyn PluginVault>,
    /// Keychain backing the capability-checked `read-secret` import.
    pub(crate) secrets: Arc<dyn PluginSecrets>,
}

/// One instantiated, sandboxed plugin.
pub struct WasmPlugin {
    plugin_id: PluginId,
    manifest: PluginManifest,
    component: Component,
    store: Store<PluginState>,
    bindings: bindings::Plugin,
    status: PluginStatus,
    limits: PluginLimits,
    cumulative_fuel: u64,
}

impl std::fmt::Debug for WasmPlugin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WasmPlugin")
            .field("plugin_id", &self.plugin_id)
            .field("manifest", &self.manifest)
            .field("status", &self.status)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl WasmPlugin {
    /// Instantiates an already resolved Wasm component under the supplied grant.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the grant belongs to another plugin, the
    /// component cannot be instantiated, or the component rejects its store
    /// configuration.
    pub(crate) fn instantiate(
        engine: &Engine,
        linker: &Linker<PluginState>,
        descriptor: &PluginDescriptor,
        component: Component,
        grant: CapabilityGrant,
        limits: PluginLimits,
        services: PluginHostServices,
    ) -> Result<Self, PluginHostError> {
        let plugin_id = descriptor.id().clone();
        limits.validate()?;
        if grant.plugin != plugin_id {
            return Err(PluginHostError::InvalidManifest {
                plugin: plugin_id.to_string(),
                field: "capabilities",
                reason: "capability grant belongs to a different plugin".to_owned(),
            });
        }
        for capability in grant.granted.iter() {
            if !descriptor.manifest().requests(capability) {
                return Err(PluginHostError::InvalidManifest {
                    plugin: plugin_id.to_string(),
                    field: "capabilities",
                    reason: format!(
                        "capability `{capability}` was granted but not requested by the manifest"
                    ),
                });
            }
        }
        let limiter = StoreLimitsBuilder::new()
            .memory_size(limits.max_memory_bytes)
            .instances(limits.max_instances)
            .memories(1)
            .tables(MAX_TABLES)
            .table_elements(limits.max_table_elements)
            .build();
        let mut state = PluginState::with_vault_and_secrets(
            plugin_id.clone(),
            grant.granted,
            limiter,
            Some(descriptor.directory().join("data.json")),
            services.vault,
            services.secrets,
        );
        state.configure_budgets(
            limits.max_host_ops_per_call,
            limits.max_query_scan_bytes_per_call,
        );
        let mut store = Store::new(engine, state);
        store.limiter(|state: &mut PluginState| &mut state.limiter);
        store.set_epoch_deadline(limits.epoch_deadline);
        store.epoch_deadline_trap();
        store
            .set_fuel(limits.fuel)
            .map_err(|source| PluginHostError::Wasm {
                plugin: plugin_id.clone(),
                stage: "configure fuel",
                source,
            })?;

        let bindings =
            bindings::Plugin::instantiate(&mut store, &component, linker).map_err(|source| {
                PluginHostError::Wasm {
                    plugin: plugin_id.clone(),
                    stage: "instantiate",
                    source,
                }
            })?;

        Ok(Self {
            plugin_id,
            manifest: descriptor.manifest().clone(),
            component,
            store,
            bindings,
            status: PluginStatus::Active,
            limits,
            cumulative_fuel: 0,
        })
    }

    /// Returns the plugin identifier.
    #[must_use]
    pub const fn plugin_id(&self) -> &PluginId {
        &self.plugin_id
    }

    /// Returns the manifest that authorized this instance.
    #[must_use]
    pub const fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// Returns the quarantine status.
    #[must_use]
    pub const fn status(&self) -> &PluginStatus {
        &self.status
    }

    /// Returns the compiled component handle.
    #[must_use]
    pub const fn component(&self) -> &Component {
        &self.component
    }

    /// Returns plugin diagnostics collected by host imports.
    #[must_use]
    pub fn logs(&self) -> &[PluginLog] {
        &self.store.data().logs
    }

    /// Returns commands registered by the plugin.
    pub fn commands(&self) -> impl Iterator<Item = &CommandRegistration> {
        self.store.data().commands.commands()
    }

    /// Returns the notes visible to the plugin from its vault.
    #[must_use]
    pub fn notes(&self) -> BTreeMap<String, String> {
        let vault = Arc::clone(&self.store.data().vault);
        let mut notes = BTreeMap::new();
        for path in vault.list() {
            if let Some(content) = vault.read(&path) {
                notes.insert(path, content);
            }
        }
        notes
    }

    /// Returns non-fatal diagnostics emitted while handling plugin requests.
    #[must_use]
    pub fn diagnostics(&self) -> &[String] {
        &self.store.data().diagnostics
    }

    /// Returns status notices emitted by the plugin since the last drain.
    #[must_use]
    pub fn notices(&self) -> &[String] {
        &self.store.data().notices
    }

    /// Drains status notices emitted by the plugin.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.store.data_mut().notices)
    }

    /// Calls the plugin's `init` export.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the plugin is quarantined, traps, or
    /// reports a capability violation or non-zero status. A failed init
    /// quarantines the instance so a half-initialized plugin stays uncallable.
    pub fn init(&mut self) -> Result<(), PluginHostError> {
        let result = self.invoke_status("init", |store, bindings| bindings.call_init(store));
        if let Err(error) = &result {
            self.quarantine(error);
        }
        result
    }

    /// Calls the plugin's `run-command` export.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `commands:register` is not granted, the
    /// plugin is quarantined, traps, or reports a capability violation.
    pub fn run_command(&mut self, command_id: &str) -> Result<(), PluginHostError> {
        self.require_capability(Capability::CommandsRegister)?;
        ensure_command_scope(&self.plugin_id, command_id)?;
        self.invoke_status("run-command", |store, bindings| {
            bindings.call_run_command(store, command_id)
        })
    }

    /// Calls the plugin's `check` export to decide whether a command is
    /// currently available.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `commands:register` is not granted, the
    /// command id is outside this plugin, the plugin is quarantined, traps, or
    /// reports a capability violation.
    pub fn check_command(
        &mut self,
        command_id: &str,
        active_path: Option<&str>,
    ) -> Result<bool, PluginHostError> {
        self.require_capability(Capability::CommandsRegister)?;
        ensure_command_scope(&self.plugin_id, command_id)?;
        self.invoke("check", |store, bindings| {
            bindings.call_check(store, command_id, active_path)
        })
    }

    /// Calls the plugin's `render-panel` export and validates the result.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `ui:panel` is not granted, the plugin is
    /// quarantined or traps, or the returned declarative tree violates a
    /// `painit-core` invariant.
    pub fn render_panel(&mut self) -> Result<UiPanel, PluginHostError> {
        self.require_capability(Capability::UiPanel)?;
        let json = self.invoke("render-panel", |store, bindings| {
            bindings.call_render_panel(store)
        })?;
        decode_panel(&self.plugin_id, &json)
    }

    /// Dispatches a declarative UI event back to the plugin.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `ui:panel` is not granted, the event
    /// cannot be serialized, the plugin is quarantined, or the plugin traps.
    pub fn dispatch_ui_event(&mut self, event: &UiEvent) -> Result<(), PluginHostError> {
        self.require_capability(Capability::UiPanel)?;
        if let UiEvent::ButtonPressed { action } = event {
            ensure_command_scope(&self.plugin_id, action.as_str())?;
        }
        let event =
            serde_json::to_string(event).map_err(|error| PluginHostError::InvalidUiEvent {
                plugin: self.plugin_id.clone(),
                message: error.to_string(),
            })?;
        self.invoke_status("dispatch-ui-event", |store, bindings| {
            bindings.call_dispatch_ui_event(store, &event)
        })
    }

    /// Calls the plugin's `transform-markdown` export.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `markdown:transform` is not granted, the
    /// plugin is quarantined, the plugin traps, or its output exceeds
    /// [`PluginHostError::OversizedOutput`] limits.
    pub fn transform_markdown(&mut self, source: &str) -> Result<String, PluginHostError> {
        self.require_capability(Capability::MarkdownTransform)?;
        // Reject host-side input before invoking. Letting an oversized note
        // enter the shim only to trap or exhaust memory would quarantine the
        // plugin for a condition it did not cause.
        ensure_input_size(
            &self.plugin_id,
            "markdown",
            source.len(),
            MAX_PLUGIN_NOTE_BYTES,
        )?;
        let output = self.invoke("transform-markdown", |store, bindings| {
            bindings.call_transform_markdown(store, source)
        })?;
        ensure_output_size(
            &self.plugin_id,
            "markdown",
            output.len(),
            MAX_PLUGIN_MARKDOWN_BYTES,
        )?;
        Ok(output)
    }

    /// Returns the fenced code block languages this plugin renders.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `markdown:transform` is not granted or
    /// the plugin is quarantined, traps, or reports a capability violation.
    pub fn code_block_languages(&mut self) -> Result<Vec<String>, PluginHostError> {
        self.require_capability(Capability::MarkdownTransform)?;
        let languages = self.invoke("code-blocks", |store, bindings| {
            bindings.call_code_blocks(store)
        })?;
        let mut checked = Vec::new();
        for language in languages {
            if language.len() > MAX_PLUGIN_STRING_BYTES {
                return Err(PluginHostError::OversizedInput {
                    plugin: self.plugin_id.clone(),
                    kind: "code-block language",
                    found: language.len(),
                    max: MAX_PLUGIN_STRING_BYTES,
                });
            }
            if !language.trim().is_empty() && !checked.contains(&language) {
                checked.push(language);
                if checked.len() >= MAX_PLUGIN_COMMANDS {
                    break;
                }
            }
        }
        Ok(checked)
    }

    /// Renders one fenced code block through the plugin's `process` export.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when `markdown:transform` is not granted,
    /// the source exceeds the note limit, or the plugin is quarantined, traps,
    /// or reports a capability violation. A plugin-level error message is
    /// returned as `Ok(Err(message))`.
    pub fn process_code_block(
        &mut self,
        language: &str,
        source: &str,
        source_path: &str,
    ) -> Result<Result<String, String>, PluginHostError> {
        self.require_capability(Capability::MarkdownTransform)?;
        ensure_input_size(
            &self.plugin_id,
            "code block",
            source.len(),
            MAX_PLUGIN_NOTE_BYTES,
        )?;
        let outcome = self.invoke("process", |store, bindings| {
            bindings.call_process(store, language, source, source_path)
        })?;
        match outcome {
            Ok(markdown) => {
                ensure_output_size(
                    &self.plugin_id,
                    "code block",
                    markdown.len(),
                    MAX_PLUGIN_MARKDOWN_BYTES,
                )?;
                Ok(Ok(markdown))
            }
            Err(message) => {
                if message.len() > MAX_PLUGIN_STRING_BYTES {
                    Ok(Err(
                        "plugin code block error exceeds the byte limit".to_owned()
                    ))
                } else {
                    Ok(Err(message))
                }
            }
        }
    }

    /// Calls the plugin's `on-lifecycle` export with a typed event.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when a note-bearing event is delivered
    /// without `vault:read`, the event cannot be serialized, the plugin is
    /// quarantined, or the plugin traps.
    pub fn on_lifecycle(&mut self, event: &LifecycleEvent) -> Result<(), PluginHostError> {
        if lifecycle_requires_vault_read(event) {
            self.require_capability(Capability::VaultRead)?;
        }
        let event = serde_json::to_string(event).map_err(|error| {
            PluginHostError::InvalidLifecycleEvent {
                plugin: self.plugin_id.clone(),
                message: error.to_string(),
            }
        })?;
        self.invoke_status("on-lifecycle", |store, bindings| {
            bindings.call_on_lifecycle(store, &event)
        })
    }

    /// Ensures the plugin is active before a call.
    fn ensure_active(&self) -> Result<(), PluginHostError> {
        match &self.status {
            PluginStatus::Active => Ok(()),
            PluginStatus::Quarantined { reason } => Err(PluginHostError::Quarantined {
                plugin: self.plugin_id.clone(),
                reason: reason.clone(),
            }),
        }
    }

    /// Requires a granted capability for a host-driven export call.
    fn require_capability(&self, capability: Capability) -> Result<(), PluginHostError> {
        if self.store.data().granted.contains(capability) {
            Ok(())
        } else {
            Err(PluginHostError::CapabilityDenied {
                plugin: self.plugin_id.clone(),
                capability,
            })
        }
    }

    /// Invokes one plugin export with a fresh fuel budget and denial state.
    fn invoke<T, F>(&mut self, stage: &'static str, call: F) -> Result<T, PluginHostError>
    where
        F: FnOnce(&mut Store<PluginState>, &bindings::Plugin) -> wasmtime::Result<T>,
    {
        self.ensure_active()?;
        if let Some(maximum) = self.limits.max_cumulative_fuel
            && self.cumulative_fuel >= maximum
        {
            return Err(PluginHostError::BudgetExhausted {
                plugin: self.plugin_id.clone(),
                budget: "cumulative fuel",
            });
        }
        {
            let budget_state = self.store.data_mut();
            budget_state.denied = None;
            budget_state.call_host_ops = 0;
            budget_state.call_scan_bytes = 0;
        }
        self.store.set_epoch_deadline(self.limits.epoch_deadline);
        self.store
            .set_fuel(self.limits.fuel)
            .map_err(|source| PluginHostError::Wasm {
                plugin: self.plugin_id.clone(),
                stage: "reset fuel",
                source,
            })?;

        let bindings = &self.bindings;
        let outcome = call(&mut self.store, bindings);
        self.record_used_fuel();
        match outcome {
            Ok(value) => {
                if let Some(capability) = self.store.data_mut().denied.take() {
                    let error = PluginHostError::CapabilityDenied {
                        plugin: self.plugin_id.clone(),
                        capability,
                    };
                    self.quarantine(&error);
                    Err(error)
                } else {
                    Ok(value)
                }
            }
            Err(source) => {
                let error = self.map_call_error(stage, source);
                self.quarantine(&error);
                Err(error)
            }
        }
    }

    /// Adds fuel consumed by the last call to the lifetime budget.
    fn record_used_fuel(&mut self) {
        let remaining = self.store.get_fuel().unwrap_or(0);
        let used = self.limits.fuel.saturating_sub(remaining);
        self.cumulative_fuel = self.cumulative_fuel.saturating_add(used);
    }

    /// Converts a numeric WIT status into a host result.
    ///
    /// A non-zero status is surfaced as [`PluginHostError::PluginStatus`];
    /// callers decide whether that fault is recoverable. Traps and budget
    /// exhaustion already quarantine through [`Self::invoke`].
    fn invoke_status<F>(&mut self, stage: &'static str, call: F) -> Result<(), PluginHostError>
    where
        F: FnOnce(&mut Store<PluginState>, &bindings::Plugin) -> wasmtime::Result<u32>,
    {
        let status = self.invoke(stage, call)?;
        if status == STATUS_OK {
            Ok(())
        } else {
            Err(PluginHostError::PluginStatus {
                plugin: self.plugin_id.clone(),
                status,
            })
        }
    }

    /// Maps a `wasmtime` failure to a typed host error.
    fn map_call_error(&self, stage: &'static str, source: wasmtime::Error) -> PluginHostError {
        match source.downcast_ref::<Trap>() {
            Some(Trap::OutOfFuel) => PluginHostError::FuelExhausted {
                plugin: self.plugin_id.clone(),
            },
            Some(Trap::Interrupt) => PluginHostError::EpochTimeout {
                plugin: self.plugin_id.clone(),
            },
            Some(_) => PluginHostError::Trap {
                plugin: self.plugin_id.clone(),
                message: source.to_string(),
            },
            None => PluginHostError::Wasm {
                plugin: self.plugin_id.clone(),
                stage,
                source,
            },
        }
    }

    /// Records the first fault and disables further calls.
    fn quarantine(&mut self, error: &PluginHostError) {
        if self.status.is_active() {
            self.status = PluginStatus::Quarantined {
                reason: error.to_string(),
            };
        }
    }
}

/// Decodes and validates a declarative panel returned by a plugin.
fn decode_panel(plugin: &PluginId, json: &str) -> Result<UiPanel, PluginHostError> {
    if json.len() > MAX_PLUGIN_PANEL_BYTES {
        return Err(PluginHostError::InvalidPanel {
            plugin: plugin.clone(),
            message: format!(
                "panel payload exceeds {MAX_PLUGIN_PANEL_BYTES} bytes (found {})",
                json.len()
            ),
        });
    }
    let RenderedPanel { id, title, root } =
        serde_json::from_str(json).map_err(|error| PluginHostError::InvalidPanel {
            plugin: plugin.clone(),
            message: error.to_string(),
        })?;
    let panel = UiPanel { id, title, root };
    ensure_panel_commands_scoped(plugin, &panel.root)?;
    panel
        .validate()
        .map_err(|error| PluginHostError::InvalidPanel {
            plugin: plugin.clone(),
            message: error.to_string(),
        })?;
    Ok(panel)
}

/// Rejects a command identifier that is invalid or outside the plugin namespace.
fn ensure_command_scope(plugin: &PluginId, command: &str) -> Result<(), PluginHostError> {
    let Ok(command_id) = CommandId::new(command) else {
        return Err(PluginHostError::CommandOutOfScope {
            plugin: plugin.clone(),
            command: command.to_owned(),
            message: "invalid command identifier",
        });
    };
    if !command_id.belongs_to(plugin) {
        return Err(PluginHostError::CommandOutOfScope {
            plugin: plugin.clone(),
            command: command.to_owned(),
            message: "command is outside the plugin namespace",
        });
    }
    Ok(())
}

/// Rejects button actions that do not belong to the plugin namespace.
fn ensure_panel_commands_scoped(
    plugin: &PluginId,
    root: &DeclarativeUiNode,
) -> Result<(), PluginHostError> {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node {
            DeclarativeUiNode::Button { action, .. } => {
                if !action.belongs_to(plugin) {
                    return Err(PluginHostError::CommandOutOfScope {
                        plugin: plugin.clone(),
                        command: action.as_str().to_owned(),
                        message: "panel button targets another namespace",
                    });
                }
            }
            DeclarativeUiNode::List { items, .. } => stack.extend(items),
            DeclarativeUiNode::Stack { children, .. } => stack.extend(children),
            DeclarativeUiNode::Text { .. }
            | DeclarativeUiNode::TextInput { .. }
            | DeclarativeUiNode::Table { .. } => {}
        }
    }
    Ok(())
}

/// Returns whether a lifecycle event carries vault-derived note details.
const fn lifecycle_requires_vault_read(event: &LifecycleEvent) -> bool {
    matches!(
        event,
        LifecycleEvent::NoteOpened { .. }
            | LifecycleEvent::NoteSaved { .. }
            | LifecycleEvent::NoteClosed { .. }
            | LifecycleEvent::NoteRenamed { .. }
    )
}

/// Rejects plugin output that exceeds the host byte budget.
fn ensure_output_size(
    plugin: &PluginId,
    kind: &'static str,
    found: usize,
    max: usize,
) -> Result<(), PluginHostError> {
    if found > max {
        Err(PluginHostError::OversizedOutput {
            plugin: plugin.clone(),
            kind,
            found,
            max,
        })
    } else {
        Ok(())
    }
}

/// Rejects host input larger than a plugin is allowed to receive.
fn ensure_input_size(
    plugin: &PluginId,
    kind: &'static str,
    found: usize,
    max: usize,
) -> Result<(), PluginHostError> {
    if found > max {
        Err(PluginHostError::OversizedInput {
            plugin: plugin.clone(),
            kind,
            found,
            max,
        })
    } else {
        Ok(())
    }
}

/// Panel payload decoded from a plugin's `render-panel` export.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderedPanel {
    id: String,
    title: String,
    root: DeclarativeUiNode,
}

/// Builds the component-model engine and capability-checked linker.
pub(crate) fn build_engine() -> Result<(Engine, Linker<PluginState>), PluginHostError> {
    let mut config = Config::new();
    config.wasm_component_model(true);
    config.consume_fuel(true);
    config.epoch_interruption(true);
    let engine = Engine::new(&config).map_err(PluginHostError::Engine)?;
    let mut linker = Linker::new(&engine);
    bindings::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
        .map_err(PluginHostError::Linker)?;
    Ok((engine, linker))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::assert_is_empty,
        reason = "unit tests assert that bounded collections stayed empty"
    )]

    use super::{
        MAX_PLUGIN_DIAGNOSTIC_BYTES, MAX_PLUGIN_MARKDOWN_BYTES, MAX_PLUGIN_NOTE_BYTES,
        MAX_PLUGIN_NOTICE_BYTES, MAX_PLUGIN_NOTICES, MAX_PLUGIN_PANEL_BYTES,
        MAX_PLUGIN_RETAINED_BYTES, MAX_PLUGIN_STRING_BYTES, PluginLimits, PluginState,
        STATUS_DENIED, STATUS_INVALID, STATUS_OK, decode_panel, ensure_input_size,
        ensure_output_size,
    };
    use crate::error::PluginHostError;
    use crate::vault::{MemoryVault, PluginVault, PluginVaultError};
    use painit_core::{Capability, CapabilitySet, ContentDigest, DeclarativeUiNode, PluginId};
    use std::sync::Arc;
    use wasmtime::StoreLimitsBuilder;

    fn plugin_state(capabilities: &[Capability]) -> PluginState {
        let plugin = PluginId::new("com.example.test").expect("valid plugin id");
        PluginState::new(
            plugin,
            CapabilitySet::new(capabilities.iter().copied()),
            StoreLimitsBuilder::new().build(),
            None,
        )
    }

    fn plugin_state_with_data(path: std::path::PathBuf) -> PluginState {
        let plugin = PluginId::new("com.example.test").expect("valid plugin id");
        PluginState::new(
            plugin,
            CapabilitySet::default(),
            StoreLimitsBuilder::new().build(),
            Some(path),
        )
    }

    fn plugin_state_with_notes(capabilities: &[Capability], notes: &[(&str, &str)]) -> PluginState {
        let vault = Arc::new(MemoryVault::new());
        for (path, content) in notes {
            vault.insert(*path, *content);
        }
        let plugin = PluginId::new("com.example.test").expect("valid plugin id");
        PluginState::with_vault(
            plugin,
            CapabilitySet::new(capabilities.iter().copied()),
            StoreLimitsBuilder::new().build(),
            None,
            vault,
        )
    }

    #[test]
    fn zero_plugin_limits_are_rejected() {
        assert!(PluginLimits::default().validate().is_ok());
        let mut limits = PluginLimits {
            fuel: 0,
            ..PluginLimits::default()
        };
        assert!(matches!(
            limits.validate(),
            Err(PluginHostError::InvalidLimits { .. })
        ));
        limits = PluginLimits {
            max_cumulative_fuel: Some(0),
            ..PluginLimits::default()
        };
        assert!(matches!(
            limits.validate(),
            Err(PluginHostError::InvalidLimits { .. })
        ));
    }

    #[test]
    fn oversized_plugin_input_is_rejected_before_invocation() {
        let plugin = PluginId::new("com.example.test").expect("valid plugin id");
        assert!(ensure_input_size(&plugin, "markdown", 8, 16).is_ok());
        assert!(matches!(
            ensure_input_size(&plugin, "markdown", 17, 16),
            Err(PluginHostError::OversizedInput { .. })
        ));
    }

    #[test]
    fn host_imports_preserve_the_first_denied_capability() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state(&[]);

        assert_eq!(
            state.write_note("a.md".into(), "hello".into()),
            STATUS_DENIED
        );
        assert_eq!(state.read_note("a.md".into()), None);
        assert_eq!(state.denied, Some(Capability::VaultWrite));
    }

    #[test]
    fn host_imports_return_bounded_results() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state(&[
            Capability::VaultRead,
            Capability::VaultWrite,
            Capability::IndexQuery,
            Capability::CommandsRegister,
        ]);

        assert_eq!(state.write_note("a.md".into(), "hello".into()), STATUS_OK);
        assert_eq!(state.read_note("a.md".into()), Some("hello".into()));
        assert_eq!(state.query_index("ell".into()), vec!["a.md".to_owned()]);
        assert_eq!(
            state.register_command("greet".into(), "Greeting".into()),
            STATUS_OK
        );
        assert_eq!(state.commands.len(), 1);
    }

    #[test]
    fn host_imports_reject_paths_outside_the_vault() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state(&[Capability::VaultRead, Capability::VaultWrite]);
        assert_eq!(
            state.write_note("../escape.md".into(), "x".into()),
            STATUS_INVALID
        );
        assert_eq!(
            state.write_note("not-markdown.txt".into(), "x".into()),
            STATUS_INVALID
        );
        assert_eq!(state.read_note("../escape.md".into()), None);
        assert!(state.vault.list().is_empty());
        assert!(
            state
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains("not a valid note path"))
        );
    }

    #[derive(Debug)]
    struct FailingVault;

    impl PluginVault for FailingVault {
        fn read(&self, _path: &str) -> Option<String> {
            None
        }

        fn write(&self, _path: &str, _content: &str) -> Result<(), PluginVaultError> {
            Err(PluginVaultError::WriteFailed {
                message: "disk full".to_owned(),
            })
        }

        fn list(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn failed_vault_writes_release_retained_bytes() {
        use super::bindings::painit::plugin::host::Host as _;

        let plugin = PluginId::new("com.example.test").expect("valid plugin id");
        let mut state = PluginState::with_vault(
            plugin,
            CapabilitySet::new([Capability::VaultWrite]),
            StoreLimitsBuilder::new().build(),
            None,
            Arc::new(FailingVault),
        );
        assert_eq!(
            state.write_note("note.md".into(), "hello".into()),
            STATUS_INVALID
        );
        assert_eq!(state.retained_bytes, 0);
        assert!(
            state
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains("disk full"))
        );
    }

    #[test]
    fn oversized_guest_strings_are_rejected() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state(&[Capability::VaultWrite]);
        let oversized_note = "x".repeat(MAX_PLUGIN_NOTE_BYTES + 1);
        assert_eq!(
            state.write_note("big.md".into(), oversized_note),
            STATUS_INVALID
        );
        assert!(state.vault.list().is_empty());

        let mut logs = plugin_state(&[]);
        logs.log(1, "x".repeat(MAX_PLUGIN_STRING_BYTES + 1));
        assert!(logs.logs.is_empty());

        logs.record_diagnostic("x".repeat(MAX_PLUGIN_DIAGNOSTIC_BYTES + 1));
        assert!(
            logs.diagnostics
                .last()
                .expect("diagnostic should be retained")
                .len()
                <= MAX_PLUGIN_DIAGNOSTIC_BYTES
        );
    }

    #[test]
    fn retained_bytes_stay_within_the_budget() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state(&[Capability::VaultWrite]);
        let body = "x".repeat(MAX_PLUGIN_NOTE_BYTES);
        let mut rejected = 0;
        for index in 0..10 {
            if state.write_note(format!("{index}.md"), body.clone()) != STATUS_OK {
                rejected += 1;
            }
        }

        assert!(rejected > 0);
        assert!(state.retained_bytes <= MAX_PLUGIN_RETAINED_BYTES);
    }

    #[test]
    fn plugin_data_roundtrips_through_data_json() {
        use super::bindings::painit::plugin::host::Host as _;

        let directory = tempfile::TempDir::new().expect("temporary plugin directory");
        let path = directory.path().join("data.json");
        let mut state = plugin_state_with_data(path.clone());

        assert_eq!(state.load_data(), None);
        assert_eq!(state.save_data("{".into()), STATUS_INVALID);
        assert_eq!(state.load_data(), None);
        assert_eq!(state.save_data("{\"count\":1}".into()), STATUS_OK);
        assert_eq!(
            std::fs::read_to_string(&path).expect("data file should exist"),
            "{\"count\":1}"
        );
        assert_eq!(state.load_data(), Some("{\"count\":1}".into()));

        std::fs::write(&path, "\u{feff}{\"count\":2}").expect("data file should write");
        assert_eq!(state.load_data(), Some("{\"count\":2}".into()));

        let directory_as_data = directory.path().join("blocked");
        std::fs::create_dir(&directory_as_data).expect("blocked directory should create");
        let mut blocked = plugin_state_with_data(directory_as_data);
        assert_eq!(blocked.save_data("{\"ok\":true}".into()), STATUS_INVALID);
        assert!(
            blocked
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains("could not be saved"))
        );
    }

    #[test]
    fn host_imports_collect_bounded_status_notices() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state(&[]);
        state.notice(String::new());
        state.notice("Saved sync token".into());
        state.notice("x".repeat(MAX_PLUGIN_NOTICE_BYTES + 1));
        for index in 0..MAX_PLUGIN_NOTICES {
            state.notice(format!("notice {index}"));
        }

        assert_eq!(state.notices.len(), MAX_PLUGIN_NOTICES);
        assert_eq!(
            state.notices.first().map(String::as_str),
            Some("Saved sync token")
        );
        assert!(
            state
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains("notice exceeds"))
        );
        assert!(
            state
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains("notice limit"))
        );
        let drained = std::mem::take(&mut state.notices);
        assert_eq!(drained.len(), MAX_PLUGIN_NOTICES);
        assert!(state.notices.is_empty());
    }

    #[test]
    fn link_resolution_matches_sandbox_note_paths() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state_with_notes(
            &[Capability::VaultRead],
            &[
                ("Notes/Alpha.md", ""),
                ("Notes/Beta.md", ""),
                ("Other/Alpha.md", ""),
            ],
        );

        assert_eq!(
            state.resolve_link("Notes/Alpha".into(), "Notes/Beta.md".into()),
            Some("Notes/Alpha.md".into())
        );
        assert_eq!(
            state.resolve_link("Alpha|alias".into(), "Notes/Beta.md".into()),
            Some("Notes/Alpha.md".into())
        );
        assert_eq!(
            state.resolve_link("./Beta#Heading".into(), "Notes/Alpha.md".into()),
            Some("Notes/Beta.md".into())
        );
        assert_eq!(
            state.resolve_link("Missing".into(), "Notes/Alpha.md".into()),
            None
        );
        assert_eq!(
            state.resolve_link(String::new(), "Notes/Alpha.md".into()),
            None
        );
    }

    #[test]
    fn link_resolution_requires_vault_read() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state_with_notes(&[], &[("Notes/Alpha.md", "")]);
        assert_eq!(
            state.resolve_link("Alpha".into(), "Notes/Beta.md".into()),
            None
        );
        assert_eq!(state.denied, Some(Capability::VaultRead));
    }

    #[test]
    fn metadata_cache_reports_document_structure() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state_with_notes(
            &[Capability::VaultRead],
            &[(
                "Notes/Alpha.md",
                "---\ntitle: Alpha\naliases:\n  - A\ncustom: 42\n---\n# Heading\n\n[[Beta|B]] and ![[pic.png]] and #inline\n\nbody ^block\n\n[^n]: note text\n",
            )],
        );
        let metadata = state
            .metadata("Notes/Alpha.md".into())
            .expect("metadata should exist");
        let json: serde_json::Value =
            serde_json::from_str(&metadata).expect("metadata should be JSON");
        let text = |pointer: &str| json.pointer(pointer).and_then(serde_json::Value::as_str);
        let number = |pointer: &str| json.pointer(pointer).and_then(serde_json::Value::as_i64);
        assert_eq!(text("/title"), Some("Alpha"));
        assert_eq!(text("/frontmatter/aliases/0"), Some("A"));
        assert_eq!(number("/frontmatter/custom"), Some(42));
        assert_eq!(text("/headings/0/heading"), Some("Heading"));
        assert_eq!(number("/headings/0/level"), Some(1));
        assert_eq!(text("/links/0/link"), Some("Beta"));
        assert_eq!(text("/links/0/displayText"), Some("B"));
        assert_eq!(text("/embeds/0/link"), Some("pic.png"));
        assert_eq!(text("/tags/0/tag"), Some("#inline"));
        assert_eq!(text("/blocks/0/id"), Some("block"));
        assert_eq!(text("/footnotes/0/id"), Some("n"));
        assert_eq!(state.metadata("Missing.md".into()), None);
    }

    #[test]
    fn read_secret_requires_secrets_read() {
        use super::bindings::painit::plugin::host::Host as _;

        let secrets = Arc::new(crate::secrets::MemorySecrets::new());
        secrets.insert("API key", "sk-test");
        let plugin = PluginId::new("com.example.test").expect("valid plugin id");
        let limiter = || StoreLimitsBuilder::new().build();
        let mut state = PluginState::with_vault_and_secrets(
            plugin.clone(),
            CapabilitySet::new([Capability::SecretsRead]),
            limiter(),
            None,
            Arc::new(MemoryVault::new()),
            secrets.clone(),
        );
        assert_eq!(state.read_secret("api key".into()), Some("sk-test".into()));
        assert_eq!(state.read_secret("Missing".into()), None);

        let mut denied = PluginState::with_vault_and_secrets(
            plugin,
            CapabilitySet::default(),
            limiter(),
            None,
            Arc::new(MemoryVault::new()),
            secrets,
        );
        assert_eq!(denied.read_secret("API key".into()), None);
        assert_eq!(denied.denied, Some(Capability::SecretsRead));
    }

    #[test]
    fn metadata_cache_requires_vault_read() {
        use super::bindings::painit::plugin::host::Host as _;

        let mut state = plugin_state_with_notes(&[], &[("Notes/Alpha.md", "# Alpha\n")]);
        assert_eq!(state.metadata("Notes/Alpha.md".into()), None);
        assert_eq!(state.denied, Some(Capability::VaultRead));
    }

    #[test]
    fn panel_json_must_decode_into_a_valid_declarative_tree() {
        let plugin = PluginId::new("com.example.test").expect("valid plugin id");

        assert!(matches!(
            decode_panel(&plugin, "{}"),
            Err(PluginHostError::InvalidPanel { .. })
        ));
        assert!(matches!(
            decode_panel(&plugin, r#"{"id":"p","title":"T","root":{"type":"nope"}}"#),
            Err(PluginHostError::InvalidPanel { .. })
        ));
        assert!(matches!(
            decode_panel(&plugin, &"x".repeat(MAX_PLUGIN_PANEL_BYTES + 1)),
            Err(PluginHostError::InvalidPanel { .. })
        ));

        let panel = decode_panel(
            &plugin,
            r#"{"id":"p","title":"T","root":{"type":"text","text":"hello"}}"#,
        )
        .expect("valid panel should decode");
        assert_eq!(panel.id, "p");
        assert_eq!(panel.title, "T");
        assert!(matches!(panel.root, DeclarativeUiNode::Text { .. }));
    }

    #[test]
    fn oversized_plugin_output_is_rejected() {
        let plugin = PluginId::new("com.example.test").expect("valid plugin id");

        assert!(matches!(
            ensure_output_size(
                &plugin,
                "markdown",
                MAX_PLUGIN_MARKDOWN_BYTES + 1,
                MAX_PLUGIN_MARKDOWN_BYTES
            ),
            Err(PluginHostError::OversizedOutput { .. })
        ));
        assert!(
            ensure_output_size(
                &plugin,
                "markdown",
                MAX_PLUGIN_MARKDOWN_BYTES,
                MAX_PLUGIN_MARKDOWN_BYTES
            )
            .is_ok()
        );
    }

    #[test]
    fn precompiled_components_round_trip_through_the_cache() {
        let directory = tempfile::TempDir::new().expect("temporary cache directory");
        let cache = super::ComponentCache::new(directory.path().join("components"));
        let (engine, _linker) = super::build_engine().expect("engine should build");
        let source = include_str!("../../../tests/fixtures/wasm/sample/component.wat");
        let wasm = wat::parse_str(source).expect("sample component should compile");
        let digest = ContentDigest::of(&wasm);
        let artifact = engine
            .precompile_component(&wasm)
            .expect("component should precompile");

        cache.store(&digest, &artifact);
        assert!(
            cache.load(&engine, &digest).is_some(),
            "cached component should deserialize"
        );
        assert!(
            cache
                .load(&engine, &ContentDigest::of(b"another component"))
                .is_none()
        );

        let path = cache.entry_path(&digest);
        let mut bytes = std::fs::read(&path).expect("cached artifact should exist");
        let last = bytes.last_mut().expect("artifact should not be empty");
        *last ^= 0xff;
        std::fs::write(&path, bytes).expect("tampered artifact should be written");
        assert!(
            cache.load(&engine, &digest).is_none(),
            "checksum mismatch must reject the artifact"
        );
    }
}
