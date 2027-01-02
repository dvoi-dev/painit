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

pub use painit_core::VaultWindowState;
use painit_core::git::{FileDiff, GitCommit, GitStatus};
use painit_core::settings::{
    AppConfig, AppearanceConfig, BacklinkConfig, Bookmarks, CommandPaletteConfig, CorePlugins,
    DailyNotesConfig, FileRecoveryConfig, Hotkeys, SwitcherConfig, TemplatesConfig,
    WorkspaceConfig, Workspaces, ZkPrefixerConfig,
};
use painit_core::spellcheck::{DictionaryFiles, DictionaryInfo};
use painit_core::{
    CapabilitySet, CommandId, ContentDigest, IndexCacheSnapshot, Keychain, NoteContent,
    NoteFileMetadata, NotePath, PluginId, ScannedNote, UiEvent, UiPanel, VaultChangeBatch,
    VaultError,
};
use thiserror::Error;

/// Per-vault configuration loaded from the vault's configuration directory.
///
/// The documents follow the standard settings shapes and live in `.obsidian/`
/// when the vault has one, otherwise in painit's `.painit/`. Every typed
/// document is sparse: a missing key means the default, and unknown keys are
/// preserved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultSettings {
    /// `app.json`: Editor plus Files and links settings.
    pub app: AppConfig,
    /// `appearance.json`: theme, fonts, and interface options.
    pub appearance: AppearanceConfig,
    /// `hotkeys.json`: the user's key binding overrides.
    pub hotkeys: Hotkeys,
    /// `core-plugins.json`, or `None` when the file is absent.
    pub core_plugins: Option<CorePlugins>,
    /// `bookmarks.json`: the Bookmarks core plugin's items.
    pub bookmarks: Bookmarks,
    /// `daily-notes.json`, or `None` when the file is absent.
    pub daily_notes: Option<DailyNotesConfig>,
    /// `zk-prefixer.json`, or `None` when the file is absent.
    pub zk_prefixer: Option<ZkPrefixerConfig>,
    /// `file-recovery.json`, or `None` when the file is absent.
    pub file_recovery: Option<FileRecoveryConfig>,
    /// `workspaces.json`, or `None` when the file is absent.
    pub workspaces: Option<Workspaces>,
    /// `templates.json`, or `None` when the file is absent.
    pub templates: Option<TemplatesConfig>,
    /// `backlink.json`, or `None` when the file is absent.
    pub backlink: Option<BacklinkConfig>,
    /// `workspace.json`: persisted per-pane UI state.
    pub workspace: Option<WorkspaceConfig>,
    /// `command-palette.json`, or `None` when the file is absent.
    pub command_palette: Option<CommandPaletteConfig>,
    /// `switcher.json`, or `None` when the file is absent.
    pub switcher: Option<SwitcherConfig>,
    /// `types.json`, or `None` when the file is absent.
    pub types: Option<painit_core::settings::TypesConfig>,
    /// `callouts.json`, or `None` when the file is absent.
    pub callouts: Option<painit_core::settings::CalloutConfig>,
    /// Non-fatal configuration diagnostics, one per unreadable document.
    pub diagnostics: Vec<String>,
}

/// One local-history snapshot shown by the File recovery modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverySnapshot {
    /// Numeric identifier.
    pub id: String,
    /// Vault-relative path the snapshot belongs to.
    pub path: String,
    /// Creation time in Unix milliseconds.
    pub created_ms: u64,
    /// Content size in bytes.
    pub size: usize,
}

/// Where one audio file currently plays, and how far along it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPlaybackStatus {
    /// Absolute path of the playing file.
    pub path: PathBuf,
    /// Time since playback started, capped at the file's duration when known.
    pub elapsed: Duration,
    /// Length of the file when the container header states it.
    pub duration: Option<Duration>,
}

/// Where an audio recording belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingOwner {
    /// Root of the vault.
    pub root: PathBuf,
    /// The note the recording is embedded in.
    pub note: painit_core::NoteId,
    /// The attachment folder setting of the vault.
    pub folder: Option<String>,
}

/// A finished audio recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioRecording {
    /// The file that keeps the recording until
    /// [`UiBackend::forget_audio_recording`].
    pub path: PathBuf,
    /// The WAV data.
    pub bytes: Vec<u8>,
}

/// What a check for a newer painit release found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUpdateInfo {
    /// Version of the running application.
    pub current_version: String,
    /// Version of the newest published release.
    pub latest_version: String,
    /// Release notes of the newest release.
    pub notes: String,
    /// Whether the newest release is newer than the running application.
    pub available: bool,
}

/// A newer painit release that was written over the running installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUpdateInstalled {
    /// Version that was installed.
    pub version: String,
    /// Path of the replaced executable or `AppImage`, for display.
    pub target: String,
}

/// Release notes saved by an installed update, waiting to be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateNotes {
    /// Version that was installed.
    pub version: String,
    /// Release notes in Markdown.
    pub notes: String,
}

/// Bytes and response metadata for one file fetched from an external URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedFile {
    /// File contents.
    pub bytes: Vec<u8>,
    /// `Content-Type` response header, when the server sent one.
    pub content_type: Option<String>,
}

impl VaultSettings {
    /// The Daily notes options, or the defaults when the file is absent.
    #[must_use]
    pub fn daily_notes(&self) -> DailyNotesConfig {
        self.daily_notes.clone().unwrap_or_default()
    }

    /// The Unique note creator options, or defaults when the file is absent.
    #[must_use]
    pub fn zk_prefixer(&self) -> ZkPrefixerConfig {
        self.zk_prefixer.clone().unwrap_or_default()
    }

    /// The File recovery options, or defaults when the file is absent.
    #[must_use]
    pub fn file_recovery(&self) -> FileRecoveryConfig {
        self.file_recovery.clone().unwrap_or_default()
    }

    /// The saved workspace layouts, empty when the file is absent.
    #[must_use]
    pub fn workspaces(&self) -> Workspaces {
        self.workspaces.clone().unwrap_or_default()
    }

    /// The Templates plugin options, or the defaults when the file is absent.
    #[must_use]
    pub fn templates(&self) -> TemplatesConfig {
        self.templates.clone().unwrap_or_default()
    }

    /// The Backlinks plugin options, or the defaults when the file is absent.
    #[must_use]
    pub fn backlink(&self) -> BacklinkConfig {
        self.backlink.clone().unwrap_or_default()
    }

    /// The Quick switcher options, using the defaults when the file is
    /// absent.
    #[must_use]
    pub fn switcher(&self) -> SwitcherConfig {
        self.switcher
            .clone()
            .unwrap_or_else(SwitcherConfig::defaults)
    }

    /// The Callout Studio configuration, or defaults when the file is absent.
    #[must_use]
    pub fn callouts(&self) -> painit_core::settings::CalloutConfig {
        self.callouts.clone().unwrap_or_default()
    }

    /// The persisted per-pane UI state, empty when the file is absent.
    #[must_use]
    pub fn workspace_state(&self) -> WorkspaceConfig {
        self.workspace.clone().unwrap_or_default()
    }

    /// Returns the configured base font size in pixels, when present.
    #[must_use]
    pub fn base_font_size(&self) -> Option<f32> {
        self.appearance
            .base_font_size
            .and_then(|size| u16::try_from(size).ok())
            .map(f32::from)
    }

    /// Returns the editor indentation string derived from `app.json`.
    ///
    /// `useTab` selects a literal tab; otherwise `tabSize` spaces are used,
    /// defaulting to four when the document omits both keys.
    #[must_use]
    pub fn editor_indent(&self) -> String {
        self.app.editor_indent()
    }
}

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

/// One CSS theme installed in `<vault>/.painit/themes/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultTheme {
    /// Theme id written to `appearance.json` as `cssTheme`.
    pub id: String,
    /// Display name from the theme manifest, or the id when there is none.
    pub name: String,
    /// Author from the theme manifest, when declared.
    pub author: Option<String>,
    /// Version from the theme manifest, when declared.
    pub version: Option<String>,
}

/// Parsed declarative theme tokens and/or vault CSS sheets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeDefinition {
    /// Human-readable theme name.
    pub name: String,
    /// Named color tokens such as `background` and `accent`.
    pub colors: BTreeMap<String, String>,
    /// CSS sheets read from `.painit/themes/` and enabled
    /// `.painit/snippets/`, applied to the token cascade after painit's own
    /// defaults in order.
    pub sheets: Vec<String>,
}

impl ThemeDefinition {
    /// Creates a theme definition.
    #[must_use]
    pub const fn new(name: String, colors: BTreeMap<String, String>) -> Self {
        Self {
            name,
            colors,
            sheets: Vec::new(),
        }
    }

    /// Creates a theme definition driven by CSS sheets and no named tokens.
    #[must_use]
    pub const fn cascading(name: String, sheets: Vec<String>) -> Self {
        Self {
            name,
            colors: BTreeMap::new(),
            sheets,
        }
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
            ("background", "#141414"),
            ("surface-lowest", "#0F0F0F"),
            ("surface-high", "#262626"),
            ("surface-highest", "#303030"),
            ("foreground", "#E6E6E6"),
            ("muted", "#B0B0B0"),
            ("faint", "#8C8C8C"),
            ("outline", "#8C8C8C"),
            ("primary", "#FFFFFF"),
            ("on-primary", "#111111"),
            ("primary-container", "#404040"),
            ("on-primary-container", "#F5F5F5"),
            ("secondary", "#FFFFFF"),
            ("secondary-container", "#363636"),
            ("accent", "#E0E0E0"),
            ("accent-hover", "#FFFFFF"),
            ("panel", "#1B1B1B"),
            ("panel-alt", "#202020"),
            ("border", "#404040"),
            ("divider", "#404040"),
            ("border-focus", "#8C8C8C"),
            ("selection", "#FFFFFF33"),
            ("selected", "#363636"),
            ("hover", "#FFFFFF14"),
            ("heading", "#E6E6E6"),
            ("code", "#E6E6E6"),
            ("code-background", "#0F0F0F"),
            ("link", "#FFFFFF"),
            ("danger", "#FFB4AB"),
            ("on-danger", "#690005"),
            ("success", "#7DD99A"),
            ("warning", "#FFB86C"),
            ("info", "#8CC2FF"),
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

/// Result of installing or updating a plugin from a folder, ZIP archive, or URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginInstall {
    /// Plugin identifier from the installed manifest.
    pub id: PluginId,
    /// Display name from the installed manifest.
    pub name: String,
    /// Whether an existing vault-local copy was replaced.
    pub updated: bool,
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
    /// Whether the vault enables the plugin but the user has not allowed it.
    pub needs_permission: bool,
    /// Commands registered by an enabled plugin.
    pub commands: Vec<PluginCommand>,
    /// Human-readable details such as theme tokens or snippet triggers.
    pub details: Vec<String>,
    /// Non-fatal discovery or load diagnostics.
    pub diagnostics: Vec<String>,
}

/// One keybinding override declared by a declarative keymap plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginKeyBinding {
    /// The command the binding invokes, as declared by the plugin.
    pub command: String,
    /// Key chords such as `<C-s>`.
    pub keys: Vec<String>,
}

/// One Markdown snippet declared by a declarative snippet pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSnippet {
    /// Text typed in the editor to trigger expansion.
    pub trigger: String,
    /// Markdown inserted when the trigger fires.
    pub body: String,
    /// Optional description shown in the slash menu.
    pub description: Option<String>,
}

/// Notes and non-Markdown attachments discovered by scanning a vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultScan {
    /// Discovered Markdown notes in deterministic path order.
    pub notes: Vec<NotePath>,
    /// Discovered non-Markdown vault-relative attachment paths (using `/`).
    pub attachments: Vec<String>,
}

/// Notes with stat fingerprints and non-Markdown attachments discovered by scanning a vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultFingerprintScan {
    /// Discovered Markdown notes paired with any available stat fingerprint.
    pub notes: Vec<ScannedNote>,
    /// Discovered non-Markdown vault-relative attachment paths (using `/`).
    pub attachments: Vec<String>,
    /// Folders and files that could not be read, with the reason.
    pub unread: Vec<String>,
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

    /// Counts the plugins that wait for the user's permission.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.plugins
            .iter()
            .filter(|plugin| plugin.needs_permission)
            .count()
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

/// One community plugin manifest, listed read-only in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObsidianPluginManifest {
    /// The plugin folder under the vault's plugin directory.
    pub folder: String,
    /// The manifest id, or the folder when the manifest omits it.
    pub id: String,
    /// The manifest display name, or the id when the manifest omits it.
    pub name: String,
    /// The manifest version, empty when omitted.
    pub version: String,
    /// Minimum host app version the plugin asks for.
    pub min_app_version: Option<String>,
    /// The manifest description.
    pub description: Option<String>,
    /// The manifest author.
    pub author: Option<String>,
    /// The author's link.
    pub author_url: Option<String>,
    /// Whether the manifest declares desktop only.
    pub is_desktop_only: bool,
}

/// Failure reported by a [`UiBackend`] implementation.
///
/// Backends convert their own typed failures into these variants at the trait
/// boundary, so the UI can match the failure class and its structured data
/// instead of parsing a preformatted string.
#[derive(Debug, Error)]
pub enum BackendError {
    /// A required vault path does not exist.
    #[error("path `{path}` does not exist")]
    NotFound {
        /// Path that could not be found.
        path: PathBuf,
    },
    /// A path resolved outside the vault root.
    #[error("path `{path}` escapes the vault root")]
    PathEscape {
        /// Canonical path that escaped the vault.
        path: PathBuf,
    },
    /// A path already exists where overwriting is forbidden.
    #[error("path `{path}` already exists")]
    AlreadyExists {
        /// Path that already exists.
        path: PathBuf,
    },
    /// A vault, folder, or note path is invalid.
    #[error("{message}")]
    InvalidPath {
        /// Human-readable explanation of the violated invariant.
        message: String,
    },
    /// A filesystem operation failed.
    #[error("failed to {context}: {message}")]
    Io {
        /// Short description of the operation that failed.
        context: &'static str,
        /// Operating-system or adapter error message.
        message: String,
    },
    /// A vault configuration document could not be read or written.
    #[error("invalid vault configuration: {message}")]
    Config {
        /// Underlying configuration error message.
        message: String,
    },
    /// The filesystem watcher could not be started or read.
    #[error("filesystem watcher is unavailable: {message}")]
    Watcher {
        /// Backend-provided error message.
        message: String,
    },
    /// A plugin operation failed.
    #[error("{message}")]
    Plugin {
        /// Plugin that failed.
        plugin: PluginId,
        /// Backend-provided error message, including plugin context.
        message: String,
    },
    /// The requested plugin is not enabled or not installed.
    #[error("plugin `{plugin}` is not enabled")]
    PluginUnavailable {
        /// Plugin that is missing from the runtime.
        plugin: PluginId,
    },
    /// A desktop integration is not available in this environment.
    #[error("desktop feature `{feature}` is not available in this environment")]
    Unsupported {
        /// Human-readable feature name.
        feature: &'static str,
    },
    /// The operating system did not expose its standard project directories.
    #[error("could not determine OS-standard project directories")]
    ProjectDirsUnavailable,
    /// A note could not be encrypted or decrypted.
    #[error("encryption failed: {message}")]
    Encryption {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A request was rejected before it reached the backend.
    #[error("{message}")]
    InvalidRequest {
        /// Human-readable explanation of the rejected request.
        message: String,
    },
    /// A Git repository operation failed.
    #[error("{message}")]
    Git {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// An application update check or installation failed.
    #[error("{message}")]
    Update {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A remote attachment could not be downloaded.
    #[error("could not download attachment: {message}")]
    Download {
        /// Human-readable explanation of the failure.
        message: String,
    },
    /// A vault backup, restore, or static HTML export failed.
    #[error("{message}")]
    Archive {
        /// Human-readable explanation of the failure.
        message: String,
    },
}

impl From<VaultError> for BackendError {
    fn from(error: VaultError) -> Self {
        match error {
            VaultError::NotFound { path } => Self::NotFound { path },
            VaultError::AlreadyExists { path } => Self::AlreadyExists { path },
            VaultError::Io(source) => Self::Io {
                context: "access vault",
                message: source.to_string(),
            },
            other => Self::InvalidPath {
                message: other.to_string(),
            },
        }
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

/// Buffered source of plugin folder changes during development.
pub trait PluginChangeFeed: Send + Sync {
    /// Waits up to `timeout` for plugin files to change and returns the changed
    /// paths. An empty list means the timeout elapsed.
    fn wait_changed(&self, timeout: Duration) -> Vec<PathBuf>;
}

/// Clipboard formats a GUI toolkit does not expose, read from the desktop
/// when a paste needs them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeClipboard {
    /// Rich HTML (`text/html`), converted to Markdown when pasting.
    pub html: Option<String>,
    /// Local files copied by a file manager (`text/uri-list`).
    pub files: Vec<PathBuf>,
    /// Plain-text fallback when the toolkit returned nothing.
    pub text: Option<String>,
}

/// Filesystem, watcher, and plugin services used by the desktop UI.
///
/// Implementations must be safe to call from any thread. The UI invokes the
/// filesystem methods from event handlers and from GPUI background tasks, never
/// from render callbacks.
pub trait UiBackend: Send + Sync + 'static {
    /// Reads clipboard formats GPUI does not hand over: rich HTML, copied
    /// files, and a plain-text fallback.
    ///
    /// The default is empty so headless test backends need no desktop
    /// clipboard.
    fn read_native_clipboard(&self) -> NativeClipboard {
        NativeClipboard::default()
    }

    /// Returns the remembered recent vaults, newest first.
    ///
    /// The default returns an empty list so headless test backends need no
    /// application configuration directory.
    fn recent_vaults(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Records `root` as the most recently opened vault.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the vault list cannot be persisted.
    fn record_recent_vault(&self, _root: &Path) -> Result<(), BackendError> {
        Ok(())
    }

    /// Asks the release channel whether a newer painit version exists.
    ///
    /// The default reports the feature as unavailable so headless test
    /// backends and read-only compositions keep working.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the release server cannot be reached or
    /// answers unexpectedly.
    fn check_app_update(&self) -> Result<AppUpdateInfo, BackendError> {
        Err(BackendError::Unsupported {
            feature: "application updates",
        })
    }

    /// Downloads the newest release and replaces the running installation.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when no newer release exists, the download or
    /// its checksum fails, or the installation directory cannot be written.
    fn install_app_update(&self) -> Result<AppUpdateInstalled, BackendError> {
        Err(BackendError::Unsupported {
            feature: "application updates",
        })
    }

    /// Starts the installed painit executable as a detached process so a
    /// finished update takes effect after this process quits.
    ///
    /// The default reports the feature as unavailable.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the executable cannot be located or
    /// started.
    fn restart_app(&self) -> Result<(), BackendError> {
        Err(BackendError::Unsupported {
            feature: "application restart",
        })
    }

    /// Remembers the release notes of an installed update for the next start.
    ///
    /// The default does nothing so headless test backends need no application
    /// data directory.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the notes cannot be persisted.
    fn store_update_notes(&self, _version: &str, _notes: &str) -> Result<(), BackendError> {
        Ok(())
    }

    /// Returns the release notes of an installed update, if any.
    ///
    /// The default returns `None`.
    fn pending_update_notes(&self) -> Option<UpdateNotes> {
        None
    }

    /// Forgets the release notes after the user closed them.
    ///
    /// The default does nothing.
    fn clear_update_notes(&self) {}

    /// Lists encrypted notes (`*.md.age`) in the vault, sorted by path.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the vault cannot be read.
    fn list_encrypted_notes(&self, _root: &Path) -> Result<Vec<String>, BackendError> {
        Ok(Vec::new())
    }

    /// Encrypts one vault-relative note to `<note>.age` and removes the plaintext.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the note cannot be encrypted.
    fn encrypt_note(&self, _root: &Path, _path: &str) -> Result<String, BackendError> {
        Err(BackendError::Unsupported {
            feature: "note encryption",
        })
    }

    /// Decrypts one vault-relative encrypted note and removes the ciphertext.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the note cannot be decrypted.
    fn decrypt_note(&self, _root: &Path, _path: &str) -> Result<String, BackendError> {
        Err(BackendError::Unsupported {
            feature: "note encryption",
        })
    }

    /// Encrypts every Markdown note below `folder` (empty for the whole vault).
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when a note cannot be encrypted.
    fn encrypt_folder(&self, _root: &Path, _folder: &str) -> Result<Vec<String>, BackendError> {
        Err(BackendError::Unsupported {
            feature: "note encryption",
        })
    }

    /// Decrypts every encrypted note below `folder` (empty for the whole vault).
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when a note cannot be decrypted.
    fn decrypt_folder(&self, _root: &Path, _folder: &str) -> Result<Vec<String>, BackendError> {
        Err(BackendError::Unsupported {
            feature: "note encryption",
        })
    }

    /// Reads a small UTF-8 non-Markdown vault file such as `.canvas` or `.base`.
    ///
    /// Returns `Ok(None)` when the file is missing, too large, binary, or when
    /// the backend does not support reading attachment text. The default keeps
    /// headless test backends working.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the path escapes the vault or reading
    /// fails.
    fn read_attachment_text(
        &self,
        _root: &Path,
        _path: &str,
    ) -> Result<Option<String>, BackendError> {
        Ok(None)
    }

    /// Fetches an external URL for `editor:download-attachments`.
    ///
    /// The default reports the feature as unavailable so headless test
    /// backends keep working without network access.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Download`] when the URL is not HTTP(S), the
    /// server cannot be reached, or the response exceeds the size limit.
    fn download(&self, _url: &str) -> Result<DownloadedFile, BackendError> {
        Err(BackendError::Download {
            message: "downloads are not available in this backend".to_owned(),
        })
    }

    /// Returns `(modified, created)` Unix milliseconds for a vault file.
    ///
    /// The default returns `None`, leaving Search sort orders that need times
    /// on their tie-break order.
    fn file_times(&self, _root: &Path, _path: &str) -> Option<(u64, u64)> {
        None
    }

    /// Reports whether a vault-relative file or folder exists on disk.
    ///
    /// The default returns `false` so headless test backends need no
    /// filesystem and only rely on indexed paths.
    fn vault_entry_exists(&self, _root: &Path, _path: &str) -> bool {
        false
    }

    /// Lists the Hunspell dictionaries available to the vault at `vault_root`.
    ///
    /// The default returns an empty list so headless test backends and
    /// read-only compositions keep working without spellcheck dictionaries.
    fn spellcheck_dictionaries(&self, _vault_root: Option<&Path>) -> Vec<DictionaryInfo> {
        Vec::new()
    }

    /// Picks the dictionary matching the system locale, or the first one.
    ///
    /// The default picks the first available dictionary so headless backends
    /// stay deterministic.
    fn default_spellcheck_language(&self, available: &[DictionaryInfo]) -> Option<String> {
        available.first().map(|dictionary| dictionary.id.clone())
    }

    /// Reads the `.aff` and `.dic` files of one Hunspell dictionary.
    ///
    /// The default returns `Ok(None)` so spellcheck stays off when the backend
    /// has no dictionaries.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the dictionary files cannot be read.
    fn read_spellcheck_dictionary(
        &self,
        _vault_root: Option<&Path>,
        _id: &str,
    ) -> Result<Option<DictionaryFiles>, BackendError> {
        Ok(None)
    }

    /// Loads the per-vault `.painit` configuration.
    ///
    /// The default returns an empty configuration so test backends and
    /// read-only compositions keep working without settings support.
    fn load_vault_settings(&self, _root: &Path) -> VaultSettings {
        VaultSettings::default()
    }

    /// Persists the change from `previous` to `settings` in the per-vault
    /// configuration.
    ///
    /// `previous` is the configuration the session loaded, so an implementation
    /// writes only the documents this change touched, and merges each of them
    /// into the file as it is on disk now. Another tool's edits since the vault
    /// was opened therefore stay. The returned settings are the configuration
    /// as the files have it after the write, which the session keeps so a later
    /// change is diffed against what is really there. The default accepts the
    /// write without persisting anything.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when a document cannot be rendered or replaced.
    fn save_vault_settings(
        &self,
        _root: &Path,
        _previous: &VaultSettings,
        settings: &VaultSettings,
    ) -> Result<VaultSettings, BackendError> {
        Ok(settings.clone())
    }

    /// Loads the keychain of the vault at `root`.
    ///
    /// The default returns an empty keychain so headless test backends and
    /// read-only compositions keep working without a keychain.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the keychain cannot be read or parsed.
    fn load_keychain(&self, _root: &Path) -> Result<Keychain, BackendError> {
        Ok(Keychain::default())
    }

    /// Persists the keychain of the vault at `root`.
    ///
    /// The keychain never lives inside the vault, so implementations write it
    /// to the application configuration directory. The default accepts the
    /// write without persisting anything.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the keychain cannot be rendered or
    /// replaced.
    fn save_keychain(&self, _root: &Path, _keychain: &Keychain) -> Result<(), BackendError> {
        Ok(())
    }

    /// Loads the saved window state for the vault at `root`.
    ///
    /// The default returns the default state so headless test backends and
    /// read-only compositions open windows at their normal zoom and placement.
    fn load_window_state(&self, _root: &Path) -> VaultWindowState {
        VaultWindowState::default()
    }

    /// Persists the window state for the vault at `root`.
    ///
    /// The default accepts the write without persisting anything.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the window state cannot be written.
    fn save_window_state(
        &self,
        _root: &Path,
        _state: &VaultWindowState,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    /// Writes painit's main workspace layout into the vault's `workspace.json`
    /// in Obsidian's format.
    ///
    /// Returns the updated document when the vault uses `.obsidian/`, or
    /// `None` when it uses `.painit/` and Obsidian would not read it. The
    /// default does nothing.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the document cannot be read, rendered, or
    /// written.
    fn save_workspace_layout(
        &self,
        _root: &Path,
        _layout: &serde_json::Value,
        _active_note: Option<&str>,
    ) -> Result<Option<serde_json::Value>, BackendError> {
        Ok(None)
    }

    /// Saves a local-history snapshot for `path`.
    ///
    /// The default accepts the write without persisting anything, so read-only
    /// test backends keep working.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the snapshot cannot be written.
    fn save_recovery_snapshot(
        &self,
        _root: &Path,
        _path: &str,
        _content: &str,
        _keep_days: u32,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    /// Lists snapshots for `path`, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the history cannot be read.
    fn list_recovery_snapshots(
        &self,
        _root: &Path,
        _path: &str,
    ) -> Result<Vec<RecoverySnapshot>, BackendError> {
        Ok(Vec::new())
    }

    /// The creation time of the newest snapshot for `path`, or `None`.
    ///
    /// Implementations may read it from the snapshot file names, so deciding
    /// whether to take a new snapshot does not read snapshot contents.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the history cannot be read.
    fn latest_recovery_snapshot_ms(
        &self,
        root: &Path,
        path: &str,
    ) -> Result<Option<u64>, BackendError> {
        self.list_recovery_snapshots(root, path)
            .map(|snapshots| snapshots.first().map(|snapshot| snapshot.created_ms))
    }

    /// Reads one snapshot's content.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the snapshot cannot be read.
    fn read_recovery_snapshot(
        &self,
        _root: &Path,
        _path: &str,
        _id: &str,
    ) -> Result<String, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "file recovery is not available".to_owned(),
        })
    }

    /// Deletes one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the snapshot cannot be removed.
    fn delete_recovery_snapshot(
        &self,
        _root: &Path,
        _path: &str,
        _id: &str,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    /// Deletes the local history of every file in the vault.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the history cannot be cleared.
    fn clear_recovery_history(&self, _root: &Path) -> Result<(), BackendError> {
        Ok(())
    }

    /// Starts playing the audio file at `path`, stopping any earlier playback.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when no audio player is available or the
    /// player cannot start.
    fn play_audio(&self, _path: &Path) -> Result<(), BackendError> {
        Err(BackendError::Unsupported {
            feature: "audio playback",
        })
    }

    /// Stops the current audio playback, if any.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the player cannot be stopped.
    fn stop_audio(&self) -> Result<(), BackendError> {
        Ok(())
    }

    /// Returns the playing file and elapsed position, or `None` when stopped.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the player cannot be polled.
    fn audio_playback(&self) -> Result<Option<AudioPlaybackStatus>, BackendError> {
        Ok(None)
    }

    /// Starts recording audio for `owner`. Call this from the main thread: the
    /// recorder may end with the thread that started it.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when no recording tool is available or it
    /// cannot start.
    fn start_audio_recording(&self, _owner: &RecordingOwner) -> Result<(), BackendError> {
        Err(BackendError::Unsupported {
            feature: "audio recording",
        })
    }

    /// Stops the recording and returns it. It is also kept on disk, for the
    /// next start, until [`Self::forget_audio_recording`].
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when no recording is in progress or the
    /// recording cannot be read.
    fn stop_audio_recording(&self) -> Result<AudioRecording, BackendError> {
        Err(BackendError::Unsupported {
            feature: "audio recording",
        })
    }

    /// Returns the recordings that a crash, a forced quit or a recorder that
    /// ended on its own left behind, each once per process.
    fn lost_audio_recordings(&self) -> Vec<(RecordingOwner, AudioRecording)> {
        Vec::new()
    }

    /// Deletes the kept file of a recording that was saved or discarded.
    fn forget_audio_recording(&self, _path: &Path) {}

    /// Returns whether an audio recording is in progress.
    fn audio_recording(&self) -> bool {
        false
    }

    /// Creates a folder inside the open vault.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the directory cannot be created.
    fn create_folder(&self, _root: &Path, _path: &str) -> Result<(), BackendError> {
        Ok(())
    }

    /// Deletes a folder and all of its contents from the open vault.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the directory cannot be removed.
    fn delete_folder(&self, _root: &Path, _path: &str) -> Result<(), BackendError> {
        Ok(())
    }

    /// Renames or moves a folder inside the open vault.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the directory cannot be renamed.
    fn rename_folder(&self, _root: &Path, _from: &str, _to: &str) -> Result<(), BackendError> {
        Ok(())
    }

    /// Opens a vault file or folder in the operating system's default app.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the target is invalid, missing, or no
    /// desktop opener is available.
    fn open_in_default_app(&self, _root: &Path, _path: &str) -> Result<(), BackendError> {
        Err(BackendError::Unsupported {
            feature: "open in default app",
        })
    }

    /// Reveals a vault file or folder in the operating system's file manager.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the target is invalid, missing, or no
    /// file manager is available.
    fn show_in_system_explorer(&self, _root: &Path, _path: &str) -> Result<(), BackendError> {
        Err(BackendError::Unsupported {
            feature: "show in system explorer",
        })
    }

    /// Creates a vault directory and its `.painit` metadata directory.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the directory cannot be created.
    fn create_vault(&self, root: &Path) -> Result<(), BackendError>;

    /// Lists every Markdown note under `root`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when traversal fails.
    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, BackendError>;

    /// Scans a vault for both Markdown notes and non-Markdown attachments.
    ///
    /// Defaults to [`Self::scan_vault`] with no attachments so test backends
    /// only need to implement `scan_vault`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when traversal fails.
    fn scan_vault_entries(&self, root: &Path) -> Result<VaultScan, BackendError> {
        Ok(VaultScan {
            notes: self.scan_vault(root)?,
            attachments: Vec::new(),
        })
    }

    /// Scans a vault for Markdown notes with stat fingerprints and attachments.
    ///
    /// Defaults to [`Self::scan_vault_entries`] with `fingerprint: None` so
    /// test backends only need to implement `scan_vault`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when traversal fails.
    fn scan_vault_fingerprints(&self, root: &Path) -> Result<VaultFingerprintScan, BackendError> {
        let scan = self.scan_vault_entries(root)?;
        Ok(VaultFingerprintScan {
            notes: scan
                .notes
                .into_iter()
                .map(|path| ScannedNote {
                    path,
                    fingerprint: None,
                })
                .collect(),
            attachments: scan.attachments,
            unread: Vec::new(),
        })
    }

    /// Loads a previously persisted index cache snapshot for `root`, if available.
    fn load_index_cache(&self, _root: &Path) -> Option<IndexCacheSnapshot> {
        None
    }

    /// Persists the index cache snapshot for `root`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when encoding or writing the cache fails.
    fn save_index_cache(
        &self,
        _root: &Path,
        _snapshot: &IndexCacheSnapshot,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    /// Reads a note from disk.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the note cannot be read.
    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, BackendError>;

    /// Atomically writes a note and returns its new digest.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the write fails.
    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError>;

    /// Writes an attachment file into the open vault without overwriting an
    /// existing file, creating any missing attachment folders.
    ///
    /// The default accepts the write without persisting anything, so read-only
    /// test backends keep working.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the path is invalid, the target already
    /// exists, or the write fails.
    fn write_attachment(
        &self,
        _root: &Path,
        _path: &str,
        _bytes: &[u8],
    ) -> Result<(), BackendError> {
        Ok(())
    }

    /// Writes a canvas, base, picture, or `.painit` JSON document, replacing
    /// the file that is there without following a symlink out of the vault.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the path leaves the vault or the write
    /// fails. The default refuses, so a backend cannot lose a save silently.
    fn replace_file(&self, _root: &Path, path: &str, _bytes: &[u8]) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: format!("this backend cannot save {path}"),
        })
    }

    /// Copies a local file into the open vault as an attachment without
    /// overwriting an existing file.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the source cannot be read, the path is
    /// invalid, the target already exists, or the write fails.
    fn copy_attachment(
        &self,
        _root: &Path,
        _source: &Path,
        _path: &str,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    /// Renames a note without overwriting an existing target.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the rename fails.
    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), BackendError>;

    /// Deletes a note.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the file cannot be removed.
    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), BackendError>;

    /// Returns the current on-disk metadata for a note.
    ///
    /// Returns `Ok(None)` when the note no longer exists on disk, so callers can
    /// distinguish external deletion from a real I/O failure.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when metadata cannot be read.
    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError>;

    /// Starts watching a vault for external changes.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the platform watcher cannot start.
    fn watch_vault(&self, root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError>;

    /// Resolves plugin search roots for a vault, if one is open.
    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf>;

    /// Discovers plugins without loading executable code, restoring the
    /// enabled state persisted for `vault_root` when one is open.
    fn discover_plugins(&self, vault_root: Option<&Path>, roots: &[PathBuf]) -> PluginCatalog;

    /// Lists community plugin manifests under the vault's plugin directory
    /// for read-only display in Settings.
    fn obsidian_plugin_manifests(&self, _vault_root: Option<&Path>) -> Vec<ObsidianPluginManifest> {
        Vec::new()
    }

    /// Enables or disables a plugin and persists the enabled set for
    /// `vault_root`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin cannot be loaded or stopped.
    fn set_plugin_enabled(
        &self,
        vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), BackendError>;

    /// Installs or updates a plugin into `vault_root` from a folder, a ZIP
    /// archive, or an HTTP(S) URL.
    ///
    /// `expected` requires the folder to contain that plugin id, so an update
    /// cannot silently replace a different plugin.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when no vault is open, the source is not a
    /// valid plugin package, it names a different plugin than `expected`, or
    /// the copy fails.
    fn install_plugin(
        &self,
        _vault_root: Option<&Path>,
        _source: &str,
        _expected: Option<&PluginId>,
    ) -> Result<PluginInstall, BackendError> {
        Err(BackendError::Unsupported {
            feature: "plugin installation",
        })
    }

    /// Watches plugin root folders for file changes during development.
    ///
    /// The default returns an error so headless test backends need no
    /// filesystem watcher.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the operating system watcher cannot be
    /// created.
    fn watch_plugins(&self, _roots: &[PathBuf]) -> Result<Arc<dyn PluginChangeFeed>, BackendError> {
        Err(BackendError::Unsupported {
            feature: "plugin watcher",
        })
    }

    /// Toggles a plugin and returns the refreshed catalog from `roots`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin cannot be loaded or stopped.
    fn toggle_plugin_and_discover(
        &self,
        vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
        roots: &[PathBuf],
    ) -> Result<PluginCatalog, BackendError> {
        self.set_plugin_enabled(vault_root, id, toggle)?;
        Ok(self.discover_plugins(vault_root, roots))
    }

    /// Dispatches a command registered by an enabled Wasm plugin.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin is missing, disabled, or trapped.
    fn run_plugin_command(&self, id: &PluginId, command: &CommandId) -> Result<(), BackendError>;

    /// Returns whether a plugin command is currently available for the active
    /// note path.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin cannot answer the check.
    fn check_plugin_command(
        &self,
        _id: &PluginId,
        _command: &CommandId,
        _active_path: Option<&str>,
    ) -> Result<bool, BackendError> {
        Ok(true)
    }

    /// Drains status notices emitted by an enabled Wasm plugin since the last
    /// call.
    ///
    /// The default is empty so headless test backends need no plugin runtime.
    fn take_plugin_notices(&self, _id: &PluginId) -> Vec<String> {
        Vec::new()
    }

    /// Renders the declarative panel contributed by an enabled Wasm plugin.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin cannot render a panel.
    fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, BackendError>;

    /// Routes a declarative UI interaction back to a Wasm plugin.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin is missing or traps.
    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), BackendError>;

    /// Resolves the theme tokens declared by an enabled declarative theme.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin is not a theme or cannot be loaded.
    fn theme_for(&self, id: &PluginId) -> Result<ThemeDefinition, BackendError>;

    /// Reads CSS styles declared by enabled declarative plugins, in plugin id
    /// order, appended after vault theme and snippet sheets.
    fn plugin_css_sheets(&self) -> Vec<String> {
        Vec::new()
    }

    /// Resolves the keybinding overrides declared by an enabled declarative
    /// keymap plugin.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin is not a keymap or cannot be
    /// loaded.
    fn keymap_for(&self, _id: &PluginId) -> Result<Vec<PluginKeyBinding>, BackendError> {
        Ok(Vec::new())
    }

    /// Resolves the snippets declared by an enabled declarative snippet pack.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the plugin is not a snippet pack or cannot
    /// be loaded.
    fn snippets_for(&self, _id: &PluginId) -> Result<Vec<PluginSnippet>, BackendError> {
        Ok(Vec::new())
    }

    /// Applies every enabled Wasm plugin's Markdown transform in plugin id
    /// order.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when a plugin traps or exceeds its limits.
    fn transform_markdown(&self, source: &str) -> Result<String, BackendError> {
        Ok(source.to_owned())
    }

    /// Fetches an HTML page for the web clipper.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the URL cannot be fetched or decoded.
    fn fetch_url_html(&self, _url: &str) -> Result<String, BackendError> {
        Err(BackendError::Unsupported {
            feature: "web clipper",
        })
    }

    /// Applies enabled Wasm plugins' fenced code block renderers in plugin id
    /// order.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when a plugin traps or exceeds its limits.
    fn render_code_blocks(
        &self,
        source: &str,
        _source_path: Option<&str>,
    ) -> Result<String, BackendError> {
        Ok(source.to_owned())
    }

    /// Lists the CSS themes installed in `<vault>/.painit/themes/`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the theme directory cannot be read.
    fn list_vault_themes(&self, _root: &Path) -> Result<Vec<VaultTheme>, BackendError> {
        Ok(Vec::new())
    }

    /// Lists the CSS snippet names installed in `<vault>/.painit/snippets/`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the snippets directory cannot be read.
    fn list_css_snippets(&self, _root: &Path) -> Result<Vec<String>, BackendError> {
        Ok(Vec::new())
    }

    /// Reads the stylesheet of a theme in `<vault>/.painit/themes/`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the stylesheet exists but cannot be read.
    fn read_vault_theme_css(
        &self,
        _root: &Path,
        _id: &str,
    ) -> Result<Option<String>, BackendError> {
        Ok(None)
    }

    /// Reads one CSS snippet from `<vault>/.painit/snippets/`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError`] when the snippet exists but cannot be read.
    fn read_css_snippet(&self, _root: &Path, _name: &str) -> Result<Option<String>, BackendError> {
        Ok(None)
    }

    /// Returns the Git repository status for a vault, or `None` when the vault
    /// is not inside a Git repository.
    ///
    /// The default keeps test backends working without Git support.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Git`] when Git cannot be run.
    fn git_status(&self, _root: &Path) -> Result<Option<GitStatus>, BackendError> {
        Ok(None)
    }

    /// Initializes a Git repository in the vault root.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Git`] when the repository cannot be created.
    fn git_init(&self, _root: &Path) -> Result<(), BackendError> {
        Err(BackendError::Unsupported { feature: "Git" })
    }

    /// Stages every vault change and commits it with `message`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Git`] when the commit fails.
    fn git_commit(&self, _root: &Path, _message: &str) -> Result<GitCommit, BackendError> {
        Err(BackendError::Unsupported { feature: "Git" })
    }

    /// Lists the commits that changed `path`, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Git`] when the history cannot be read.
    fn git_file_history(&self, _root: &Path, _path: &str) -> Result<Vec<GitCommit>, BackendError> {
        Ok(Vec::new())
    }

    /// Produces the diff for `path` against the working tree or a commit.
    ///
    /// `revision` is `None` for the working tree against `HEAD`.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Git`] when the diff cannot be produced.
    fn git_file_diff(
        &self,
        _root: &Path,
        _path: &str,
        _revision: Option<&str>,
    ) -> Result<FileDiff, BackendError> {
        Err(BackendError::Unsupported { feature: "Git" })
    }

    /// Reads `path` as it was at `revision`, when it existed there.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Git`] when the revision cannot be read.
    fn git_file_at_revision(
        &self,
        _root: &Path,
        _path: &str,
        _revision: &str,
    ) -> Result<Option<String>, BackendError> {
        Ok(None)
    }

    /// Writes a ZIP backup of the vault at `root` to `archive`.
    ///
    /// The default reports the feature as unavailable so headless test
    /// backends keep working.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Archive`] when the vault cannot be read or the
    /// archive cannot be written.
    fn backup_vault(
        &self,
        _root: &Path,
        _archive: &Path,
    ) -> Result<painit_core::BackupSummary, BackendError> {
        Err(BackendError::Unsupported {
            feature: "vault backup",
        })
    }

    /// Restores a ZIP backup into `target`, which must be missing or empty.
    ///
    /// The default reports the feature as unavailable.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Archive`] when the archive is damaged, unsafe,
    /// or the target is not empty.
    fn restore_backup(
        &self,
        _archive: &Path,
        _target: &Path,
    ) -> Result<painit_core::RestoreSummary, BackendError> {
        Err(BackendError::Unsupported {
            feature: "vault restore",
        })
    }

    /// Renders the vault at `root` to a static HTML export in `target`.
    ///
    /// The default reports the feature as unavailable.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Archive`] when the vault cannot be read, the
    /// target is not empty, or the files cannot be written.
    fn export_vault_html(
        &self,
        _root: &Path,
        _target: &Path,
    ) -> Result<painit_core::VaultExportSummary, BackendError> {
        Err(BackendError::Unsupported {
            feature: "vault HTML export",
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use painit_core::VaultError;
    use painit_core::settings::AppConfig;

    use super::{BackendError, ThemeDefinition, VaultSettings};

    #[test]
    fn vault_errors_keep_a_matchable_backend_variant() {
        let missing = BackendError::from(VaultError::NotFound {
            path: PathBuf::from("notes/missing.md"),
        });
        assert!(matches!(missing, BackendError::NotFound { .. }));
        assert_eq!(
            missing.to_string(),
            "path `notes/missing.md` does not exist"
        );

        let existing = BackendError::from(VaultError::AlreadyExists {
            path: PathBuf::from("notes/taken.md"),
        });
        assert!(matches!(existing, BackendError::AlreadyExists { .. }));

        let invalid = BackendError::from(VaultError::EmptyPath);
        assert!(matches!(invalid, BackendError::InvalidPath { .. }));
        assert_eq!(invalid.to_string(), "vault path must not be empty");
    }

    #[test]
    fn default_theme_definition_uses_monochrome_tokens() {
        let def = ThemeDefinition::default();
        assert_eq!(def.name, "painit dark");
        let expected_tokens = [
            ("background", "#141414"),
            ("surface-lowest", "#0F0F0F"),
            ("panel", "#1B1B1B"),
            ("panel-alt", "#202020"),
            ("surface-high", "#262626"),
            ("surface-highest", "#303030"),
            ("foreground", "#E6E6E6"),
            ("muted", "#B0B0B0"),
            ("border", "#404040"),
            ("divider", "#404040"),
            ("outline", "#8C8C8C"),
            ("faint", "#8C8C8C"),
            ("border-focus", "#8C8C8C"),
            ("primary", "#FFFFFF"),
            ("on-primary", "#111111"),
            ("primary-container", "#404040"),
            ("on-primary-container", "#F5F5F5"),
            ("secondary", "#FFFFFF"),
            ("secondary-container", "#363636"),
            ("selected", "#363636"),
            ("accent", "#E0E0E0"),
            ("accent-hover", "#FFFFFF"),
            ("danger", "#FFB4AB"),
            ("on-danger", "#690005"),
            ("selection", "#FFFFFF33"),
            ("hover", "#FFFFFF14"),
            ("success", "#7DD99A"),
            ("warning", "#FFB86C"),
            ("info", "#8CC2FF"),
            ("heading", "#E6E6E6"),
            ("code", "#E6E6E6"),
            ("code-background", "#0F0F0F"),
            ("link", "#FFFFFF"),
        ];
        for (key, expected) in expected_tokens {
            assert_eq!(def.color(key), Some(expected), "mismatch for {key}");
        }
    }

    #[test]
    fn editor_indent_prefers_tabs_then_the_configured_space_width() {
        let mut settings = VaultSettings::default();
        assert_eq!(settings.editor_indent(), "    ");

        settings.app = AppConfig {
            tab_size: Some(2),
            ..AppConfig::default()
        };
        assert_eq!(settings.editor_indent(), "  ");

        settings.app.use_tab = Some(true);
        assert_eq!(settings.editor_indent(), "\t");
    }

    #[test]
    fn base_font_size_reports_pixels_only_when_configured() {
        let mut settings = VaultSettings::default();
        assert_eq!(settings.base_font_size(), None);
        settings.appearance.base_font_size = Some(18);
        assert_eq!(settings.base_font_size(), Some(18.0));
    }
}
