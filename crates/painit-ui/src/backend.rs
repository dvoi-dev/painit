//! Privileged services consumed by the presentation layer.
//!
//! The GPUI views never touch the operating system directly. `painit-app`
//! implements [`UiBackend`] on top of `painit-platform` and
//! `painit-plugin-host`, so this crate stays free of filesystem, watcher, and
//! WebAssembly runtime dependencies.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use painit_core::{
    CapabilitySet, CommandId, ContentDigest, NoteContent, NoteFileMetadata, NotePath, PluginId,
    UiEvent, UiPanel, VaultChangeBatch,
};

/// Tier of an installed plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginTier {
    /// Zero-code declarative theme, keymap, or snippet extension.
    Declarative,
    /// Sandboxed WebAssembly component.
    Wasm,
}

impl PluginTier {
    /// Returns the user-facing tier label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Declarative => "Declarative",
            Self::Wasm => "WebAssembly",
        }
    }

    /// Returns the manifest slug used by the plugin host.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Declarative => "declarative",
            Self::Wasm => "wasm",
        }
    }
}

/// User action applied to a discovered plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginToggle {
    /// Load the plugin and register its commands.
    Enable,
    /// Drop the plugin instance and unregister its commands.
    Disable,
}

/// Parsed declarative theme tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeDefinition {
    /// Human-readable theme name.
    pub name: String,
    /// Named color tokens such as `background` and `accent`.
    pub colors: BTreeMap<String, String>,
}

impl ThemeDefinition {
    /// Creates a theme definition.
    #[must_use]
    pub const fn new(name: String, colors: BTreeMap<String, String>) -> Self {
        Self { name, colors }
    }

    /// Returns a color token by name.
    #[must_use]
    pub fn color(&self, key: &str) -> Option<&str> {
        self.colors.get(key).map(String::as_str)
    }
}

impl Default for ThemeDefinition {
    fn default() -> Self {
        let mut colors = BTreeMap::new();
        for (key, value) in [
            ("background", "#23070c"),
            ("foreground", "#dadada"),
            ("muted", "#b3b3b3"),
            ("faint", "#666666"),
            ("accent", "#fe5711"),
            ("accent-hover", "#f3420e"),
            ("panel", "#390b13"),
            ("panel-alt", "#2b090f"),
            ("border", "#4a171f"),
            ("divider", "#5a1d27"),
            ("border-focus", "#7a2a36"),
            ("selection", "#fe571154"),
            ("selected", "#fe571126"),
            ("hover", "#ffffff11"),
            ("heading", "#dadada"),
            ("code", "#dadada"),
            ("code-background", "#2b090f"),
            ("link", "#f3420e"),
            ("danger", "#fb464c"),
            ("success", "#44cf6e"),
            ("warning", "#e9973f"),
            ("info", "#027aff"),
        ] {
            colors.insert(key.to_owned(), value.to_owned());
        }
        Self::new("painit dark".to_owned(), colors)
    }
}

/// A command that can be dispatched from the Command Palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCommand {
    /// Fully-qualified command identifier.
    pub id: CommandId,
    /// Palette title.
    pub title: String,
}

/// One discovered plugin shown in the plugin manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSummary {
    /// Plugin identifier.
    pub id: PluginId,
    /// Display name.
    pub name: String,
    /// Declared version.
    pub version: String,
    /// Runtime tier.
    pub tier: PluginTier,
    /// Declarative extension kind or Wasm entry point.
    pub kind: Option<String>,
    /// Optional description.
    pub description: Option<String>,
    /// Capabilities requested by the manifest and approved by the user.
    pub capabilities: CapabilitySet,
    /// Whether the plugin is currently loaded.
    pub enabled: bool,
    /// Commands registered by an enabled plugin.
    pub commands: Vec<PluginCommand>,
    /// Human-readable details such as theme tokens or snippet triggers.
    pub details: Vec<String>,
    /// Non-fatal discovery or load diagnostics.
    pub diagnostics: Vec<String>,
}

/// Complete plugin discovery result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginCatalog {
    /// Discovered plugins in stable identifier order.
    pub plugins: Vec<PluginSummary>,
    /// Diagnostics not tied to a single plugin.
    pub diagnostics: Vec<String>,
}

impl PluginCatalog {
    /// Returns the plugin with `id`.
    #[must_use]
    pub fn plugin(&self, id: &PluginId) -> Option<&PluginSummary> {
        self.plugins.iter().find(|plugin| &plugin.id == id)
    }

    /// Returns the first enabled declarative theme.
    #[must_use]
    pub fn active_theme(&self) -> Option<&PluginSummary> {
        self.plugins.iter().find(|plugin| {
            plugin.enabled
                && plugin.tier == PluginTier::Declarative
                && plugin.kind.as_deref() == Some("theme")
        })
    }
}

/// Buffered source of external vault changes.
pub trait ChangeFeed: Send + Sync {
    /// Drains all changes observed since the previous call.
    ///
    /// # Errors
    ///
    /// Returns a human-readable diagnostic when the watcher failed terminally.
    fn drain(&self) -> Result<VaultChangeBatch, String>;

    /// Waits up to `timeout` for the next batch, then drains it.
    ///
    /// # Errors
    ///
    /// Returns a human-readable diagnostic when the watcher failed terminally.
    fn wait_changed(&self, timeout: Duration) -> Result<VaultChangeBatch, String>;

    /// Replaces the watcher's known-note set after a full rescan.
    fn reseed_known_notes(&self, notes: &[NotePath]);
}

/// Filesystem, watcher, and plugin services used by the desktop UI.
///
/// Implementations must be safe to call from any thread. The UI invokes the
/// filesystem methods from event handlers and from GPUI background tasks, never
/// from render callbacks.
pub trait UiBackend: Send + Sync + 'static {
    /// Creates a vault directory and its `.painit` metadata directory.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the directory cannot be created.
    fn create_vault(&self, root: &Path) -> Result<(), String>;

    /// Lists every Markdown note under `root`.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when traversal fails.
    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, String>;

    /// Reads a note from disk.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the note cannot be read.
    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, String>;

    /// Atomically writes a note and returns its new digest.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the write fails.
    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, String>;

    /// Renames a note without overwriting an existing target.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the rename fails.
    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), String>;

    /// Deletes a note.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the file cannot be removed.
    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), String>;

    /// Returns the current on-disk metadata for a note.
    ///
    /// Returns `Ok(None)` when the note no longer exists on disk, so callers can
    /// distinguish external deletion from a real I/O failure.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when metadata cannot be read.
    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, String>;

    /// Starts watching a vault for external changes.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the platform watcher cannot start.
    fn watch_vault(&self, root: &Path) -> Result<Arc<dyn ChangeFeed>, String>;

    /// Resolves plugin search roots for a vault, if one is open.
    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf>;

    /// Discovers plugins without loading executable code.
    fn discover_plugins(&self, roots: &[PathBuf]) -> PluginCatalog;

    /// Enables or disables a plugin.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the plugin cannot be loaded or stopped.
    fn set_plugin_enabled(&self, id: &PluginId, toggle: PluginToggle) -> Result<(), String>;

    /// Toggles a plugin and returns the refreshed catalog from `roots`.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the plugin cannot be loaded or stopped.
    fn toggle_plugin_and_discover(
        &self,
        id: &PluginId,
        toggle: PluginToggle,
        roots: &[PathBuf],
    ) -> Result<PluginCatalog, String> {
        self.set_plugin_enabled(id, toggle)?;
        Ok(self.discover_plugins(roots))
    }

    /// Dispatches a command registered by an enabled Wasm plugin.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the plugin is missing, disabled, or trapped.
    fn run_plugin_command(&self, id: &PluginId, command: &CommandId) -> Result<(), String>;

    /// Renders the declarative panel contributed by an enabled Wasm plugin.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the plugin cannot render a panel.
    fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, String>;

    /// Routes a declarative UI interaction back to a Wasm plugin.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the plugin is missing or traps.
    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), String>;

    /// Resolves the theme tokens declared by an enabled declarative theme.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the plugin is not a theme or cannot be loaded.
    fn theme_for(&self, id: &PluginId) -> Result<ThemeDefinition, String>;
}
