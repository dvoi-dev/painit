//! Per-vault configuration: loading and merge-preserving writes.
//!
//! Obsidian-compatible documents live in the vault's configuration directory:
//! `<vault>/.obsidian/` when the vault already has one, otherwise
//! `<vault>/.painit/`. painit-only documents such as `community-plugins.json`
//! stay in `<vault>/.painit/` so Obsidian never reads painit's plugin list.
//! The formats and merge rules come from [`painit_core::settings`]; this module
//! owns only the filesystem side, so parse and render behaviour stays testable
//! headlessly in `painit-core`.
//!
//! Loading is tolerant: a missing file means defaults, and an unparseable file
//! is reported as a diagnostic while the remaining documents still load.
//! Writing goes through [`painit_core::settings::write_config`] so unknown keys
//! and unchanged bytes survive, and through [`replace_config`] for
//! `hotkeys.json`, where dropping an entry restores its default.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use painit_core::PluginId;
use painit_core::settings::{
    APP_CONFIG_FILE, APPEARANCE_CONFIG_FILE, AppConfig, AppearanceConfig, BACKLINK_FILE,
    BOOKMARKS_FILE, BacklinkConfig, Bookmarks, CALLOUTS_FILE, COMMAND_PALETTE_FILE,
    COMMUNITY_PLUGINS_FILE, CORE_PLUGINS_FILE, CalloutConfig, CommandPaletteConfig, ConfigError,
    CorePlugins, DAILY_NOTES_FILE, DailyNotesConfig, FILE_RECOVERY_FILE, FileRecoveryConfig,
    HOTKEYS_FILE, Hotkey, Hotkeys, OBSIDIAN_CONFIG_DIR, SWITCHER_FILE, SwitcherConfig,
    TEMPLATES_FILE, TYPES_FILE, TemplatesConfig, TypesConfig, WORKSPACE_FILE, WORKSPACES_FILE,
    WorkspaceConfig, Workspaces, ZK_PREFIXER_FILE, ZkPrefixerConfig, parse_config,
    parse_config_or_default, render_config, replace_config, update_obsidian_workspace,
    write_config,
};

use crate::error::PlatformError;
use crate::fs_vault::VaultLayout;

/// Every configuration document painit reads from the vault's configuration
/// directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultConfig {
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
    pub types: Option<TypesConfig>,
    /// `callouts.json`, or `None` when the file is absent.
    pub callouts: Option<CalloutConfig>,
    /// Non-fatal parse diagnostics, one per unreadable document.
    pub diagnostics: Vec<String>,
}

/// Reads every configuration document for `root`, falling back to defaults
/// for missing or unparseable files.
///
/// # Errors
///
/// Returns an error when `root` is not a valid vault or the metadata directory
/// escapes the vault through a symlink.
#[allow(
    clippy::too_many_lines,
    reason = "loading every configuration document in one place keeps the merge order visible"
)]
pub fn load_vault_config(root: &Path) -> Result<VaultConfig, PlatformError> {
    let (layout, directory) = existing_config_dir(root)?;
    let mut diagnostics = Vec::new();

    let app = load_document::<AppConfig>(&layout, &directory, APP_CONFIG_FILE, &mut diagnostics)
        .unwrap_or_default();
    let appearance = load_document::<AppearanceConfig>(
        &layout,
        &directory,
        APPEARANCE_CONFIG_FILE,
        &mut diagnostics,
    )
    .unwrap_or_default();
    let hotkeys = load_hotkeys(&layout, &directory, &mut diagnostics);
    let core_plugins = load_optional_document::<CorePlugins>(
        &layout,
        &directory,
        CORE_PLUGINS_FILE,
        &mut diagnostics,
    );
    let bookmarks =
        load_document::<Bookmarks>(&layout, &directory, BOOKMARKS_FILE, &mut diagnostics)
            .unwrap_or_default();
    let daily_notes = load_optional_document::<DailyNotesConfig>(
        &layout,
        &directory,
        DAILY_NOTES_FILE,
        &mut diagnostics,
    );
    let zk_prefixer = load_optional_document::<ZkPrefixerConfig>(
        &layout,
        &directory,
        ZK_PREFIXER_FILE,
        &mut diagnostics,
    );
    let file_recovery = load_optional_document::<FileRecoveryConfig>(
        &layout,
        &directory,
        FILE_RECOVERY_FILE,
        &mut diagnostics,
    );
    let workspaces = load_optional_document::<Workspaces>(
        &layout,
        &directory,
        WORKSPACES_FILE,
        &mut diagnostics,
    );
    let templates = load_optional_document::<TemplatesConfig>(
        &layout,
        &directory,
        TEMPLATES_FILE,
        &mut diagnostics,
    );
    let backlink = load_optional_document::<BacklinkConfig>(
        &layout,
        &directory,
        BACKLINK_FILE,
        &mut diagnostics,
    );
    let workspace = load_optional_document::<WorkspaceConfig>(
        &layout,
        &directory,
        WORKSPACE_FILE,
        &mut diagnostics,
    );
    let command_palette = load_optional_document::<CommandPaletteConfig>(
        &layout,
        &directory,
        COMMAND_PALETTE_FILE,
        &mut diagnostics,
    );
    let switcher = load_optional_document::<SwitcherConfig>(
        &layout,
        &directory,
        SWITCHER_FILE,
        &mut diagnostics,
    );
    let types =
        load_optional_document::<TypesConfig>(&layout, &directory, TYPES_FILE, &mut diagnostics);
    let callouts = load_optional_document::<CalloutConfig>(
        &layout,
        &directory,
        CALLOUTS_FILE,
        &mut diagnostics,
    );

    Ok(VaultConfig {
        app,
        appearance,
        hotkeys,
        core_plugins,
        bookmarks,
        daily_notes,
        zk_prefixer,
        file_recovery,
        workspaces,
        templates,
        backlink,
        workspace,
        command_palette,
        switcher,
        types,
        callouts,
        diagnostics,
    })
}

/// Reads `app.json` for `root`, or defaults when the file is missing.
///
/// # Errors
///
/// Returns an error when `root` is not a valid vault, the metadata directory
/// escapes it, or `app.json` exists but is unreadable or invalid JSON.
pub fn load_app_config(root: &Path) -> Result<AppConfig, PlatformError> {
    let (layout, directory) = existing_config_dir(root)?;
    let path = directory.join(APP_CONFIG_FILE);
    let text = read_optional_text(&layout, &path)?;
    parse_config_or_default(text.as_deref()).map_err(|error| config_error(&error))
}

/// Reads `community-plugins.json`: the enabled plugin IDs, or `None` when the
/// file is absent.
///
/// # Errors
///
/// Returns an error when the vault or metadata directory is invalid or the
/// file exists but is unreadable or not a JSON array of valid plugin IDs.
pub fn load_community_plugins(root: &Path) -> Result<Option<Vec<PluginId>>, PlatformError> {
    let (layout, directory) = existing_metadata_dir(root)?;
    let path = directory.join(COMMUNITY_PLUGINS_FILE);
    let Some(text) = read_optional_text(&layout, &path)? else {
        return Ok(None);
    };
    parse_config::<Vec<PluginId>>(&text)
        .map(Some)
        .map_err(|error| config_error(&error))
}

/// Writes `community-plugins.json` as the exact array of enabled plugin IDs.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created, an
/// existing file is not valid JSON, or the array cannot be rendered.
pub fn write_community_plugins(root: &Path, plugins: &[PluginId]) -> Result<(), PlatformError> {
    let (layout, path) = writable_metadata_path(root, COMMUNITY_PLUGINS_FILE)?;
    let existing = read_optional_text(&layout, &path)?;
    let rendered =
        replace_config(existing.as_deref(), &plugins).map_err(|error| config_error(&error))?;
    write_atomic(&path, &rendered)
}

/// Writes `app.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_app_config(root: &Path, config: &AppConfig) -> Result<(), PlatformError> {
    write_merged(root, APP_CONFIG_FILE, config)
}

/// Writes `appearance.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_appearance_config(
    root: &Path,
    config: &AppearanceConfig,
) -> Result<(), PlatformError> {
    write_merged(root, APPEARANCE_CONFIG_FILE, config)
}

/// Writes `hotkeys.json`, replacing the on-disk map so removed overrides
/// restore their default binding.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_hotkeys_config(root: &Path, hotkeys: &Hotkeys) -> Result<(), PlatformError> {
    let (layout, path) = writable_config_path(root, HOTKEYS_FILE)?;
    let existing = read_optional_text(&layout, &path)?;
    // Entries that could not be read are not in `hotkeys`, so their absence
    // does not mean the user removed them.
    let mut document = match existing.as_deref().map(parse_config::<HotkeyEntries>) {
        Some(Ok(entries)) => entries,
        Some(Err(error)) => return Err(config_error(&error)),
        None => HotkeyEntries::new(),
    };
    document
        .retain(|command, value| hotkeys.contains_key(command) || read_bindings(value).is_err());
    for (command, bindings) in hotkeys {
        let value = serde_json::to_value(bindings).map_err(|error| PlatformError::Config {
            message: error.to_string(),
        })?;
        document.insert(command.clone(), value);
    }
    let rendered =
        replace_config(existing.as_deref(), &document).map_err(|error| config_error(&error))?;
    write_atomic(&path, &rendered)
}

/// `hotkeys.json` as written, before its entries are checked.
type HotkeyEntries = serde_json::Map<String, serde_json::Value>;

fn read_bindings(value: &serde_json::Value) -> Result<Vec<Hotkey>, serde_json::Error> {
    serde_json::from_value(value.clone())
}

/// Reads `hotkeys.json` entry by entry, so that one invalid entry does not cost
/// the others.
fn load_hotkeys(layout: &VaultLayout, directory: &Path, diagnostics: &mut Vec<String>) -> Hotkeys {
    let entries = load_document::<HotkeyEntries>(layout, directory, HOTKEYS_FILE, diagnostics)
        .unwrap_or_default();
    let mut hotkeys = Hotkeys::default();
    for (command, value) in entries {
        match read_bindings(&value) {
            Ok(bindings) => {
                hotkeys.insert(command, bindings);
            }
            Err(error) => diagnostics.push(format!("{HOTKEYS_FILE}: {command}: {error}")),
        }
    }
    hotkeys
}

/// Writes `core-plugins.json`, merging into the document already on disk.
///
/// A `None` value leaves the file untouched, because a vault that never wrote
/// the document must keep each core plugin's default.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_core_plugins_config(root: &Path, plugins: &CorePlugins) -> Result<(), PlatformError> {
    write_merged(root, CORE_PLUGINS_FILE, plugins)
}

/// Writes `bookmarks.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_bookmarks_config(root: &Path, bookmarks: &Bookmarks) -> Result<(), PlatformError> {
    write_merged(root, BOOKMARKS_FILE, bookmarks)
}

/// Writes `daily-notes.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_daily_notes_config(
    root: &Path,
    config: &DailyNotesConfig,
) -> Result<(), PlatformError> {
    write_merged(root, DAILY_NOTES_FILE, config)
}

/// Writes `zk-prefixer.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_zk_prefixer_config(
    root: &Path,
    config: &ZkPrefixerConfig,
) -> Result<(), PlatformError> {
    write_merged(root, ZK_PREFIXER_FILE, config)
}

/// Writes `file-recovery.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_file_recovery_config(
    root: &Path,
    config: &FileRecoveryConfig,
) -> Result<(), PlatformError> {
    write_merged(root, FILE_RECOVERY_FILE, config)
}

/// Writes `workspaces.json`, replacing the on-disk map so deleting a named
/// layout removes it.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_workspaces_config(root: &Path, workspaces: &Workspaces) -> Result<(), PlatformError> {
    let (layout, path) = writable_config_path(root, WORKSPACES_FILE)?;
    let existing = read_optional_text(&layout, &path)?;
    let rendered =
        replace_config(existing.as_deref(), workspaces).map_err(|error| config_error(&error))?;
    write_atomic(&path, &rendered)
}

/// Writes `templates.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_templates_config(root: &Path, config: &TemplatesConfig) -> Result<(), PlatformError> {
    write_merged(root, TEMPLATES_FILE, config)
}

/// Writes `backlink.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_backlink_config(root: &Path, config: &BacklinkConfig) -> Result<(), PlatformError> {
    write_merged(root, BACKLINK_FILE, config)
}

/// Writes `workspace.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_workspace_config(root: &Path, config: &WorkspaceConfig) -> Result<(), PlatformError> {
    write_merged(root, WORKSPACE_FILE, config)
}

/// Writes `command-palette.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_command_palette_config(
    root: &Path,
    config: &CommandPaletteConfig,
) -> Result<(), PlatformError> {
    write_merged(root, COMMAND_PALETTE_FILE, config)
}

/// Writes `switcher.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_switcher_config(root: &Path, config: &SwitcherConfig) -> Result<(), PlatformError> {
    write_merged(root, SWITCHER_FILE, config)
}

/// Writes `types.json`, merging into the document already on disk.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created or the
/// file cannot be rendered or replaced.
pub fn write_types_config(root: &Path, config: &TypesConfig) -> Result<(), PlatformError> {
    write_merged(root, TYPES_FILE, config)
}

/// Writes `callouts.json` whole, so removing a custom callout removes it from
/// the file too.
///
/// # Errors
///
/// Returns an error when the vault metadata directory cannot be created, an
/// existing file is not valid JSON, or the document cannot be rendered.
pub fn write_callouts_config(root: &Path, config: &CalloutConfig) -> Result<(), PlatformError> {
    let (layout, path) = writable_config_path(root, CALLOUTS_FILE)?;
    let existing = read_optional_text(&layout, &path)?;
    let rendered =
        replace_config(existing.as_deref(), config).map_err(|error| config_error(&error))?;
    write_atomic(&path, &rendered)
}

/// Updates `workspace.json` in the vault's configuration directory with
/// painit's main workspace layout in Obsidian's format.
///
/// Does nothing for a vault that uses `.painit/`, because Obsidian does not
/// read that directory. Returns the updated document when one was written, so
/// the caller can keep its in-memory copy in sync.
///
/// # Errors
///
/// Returns an error when the configuration directory cannot be created, an
/// existing `workspace.json` is not valid JSON, or the document cannot be
/// rendered or replaced.
pub fn write_obsidian_workspace_layout(
    root: &Path,
    layout: &serde_json::Value,
    active_note: Option<&str>,
) -> Result<Option<serde_json::Value>, PlatformError> {
    let layout_ctx = VaultLayout::new(root)?;
    let config_dir = layout_ctx.config_dir()?;
    if config_dir.file_name().and_then(|name| name.to_str()) != Some(OBSIDIAN_CONFIG_DIR) {
        return Ok(None);
    }
    layout_ctx.ensure_directories()?;
    layout_ctx.ensure_inside(&config_dir)?;
    let path = config_dir.join(WORKSPACE_FILE);
    let existing = read_optional_text(&layout_ctx, &path)?;
    let document = existing
        .as_deref()
        .map(parse_config::<serde_json::Value>)
        .transpose()
        .map_err(|error| config_error(&error))?;
    let updated = update_obsidian_workspace(document.as_ref(), layout, active_note);
    let rendered = render_config(&updated).map_err(|error| config_error(&error))?;
    if existing.as_deref() != Some(rendered.as_str()) {
        write_atomic(&path, &rendered)?;
    }
    Ok(Some(updated))
}

/// Writes every document in `config`.
///
/// This is the full write: every document is replaced from `config`. Use
/// [`write_changed_vault_config`] for a settings edit, so documents and keys
/// painit did not change keep what is on disk.
///
/// # Errors
///
/// Returns the first error encountered while creating directories, rendering,
/// or replacing a document.
pub fn write_vault_config(root: &Path, config: &VaultConfig) -> Result<(), PlatformError> {
    write_app_config(root, &config.app)?;
    write_appearance_config(root, &config.appearance)?;
    write_hotkeys_config(root, &config.hotkeys)?;
    if let Some(plugins) = &config.core_plugins {
        write_core_plugins_config(root, plugins)?;
    }
    write_bookmarks_config(root, &config.bookmarks)?;
    if let Some(daily) = &config.daily_notes {
        write_daily_notes_config(root, daily)?;
    }
    if let Some(prefixer) = &config.zk_prefixer {
        write_zk_prefixer_config(root, prefixer)?;
    }
    if let Some(recovery) = &config.file_recovery {
        write_file_recovery_config(root, recovery)?;
    }
    if let Some(workspaces) = &config.workspaces {
        write_workspaces_config(root, workspaces)?;
    }
    if let Some(templates) = &config.templates {
        write_templates_config(root, templates)?;
    }
    if let Some(backlink) = &config.backlink {
        write_backlink_config(root, backlink)?;
    }
    if let Some(workspace) = &config.workspace {
        write_workspace_config(root, workspace)?;
    }
    if let Some(palette) = &config.command_palette {
        write_command_palette_config(root, palette)?;
    }
    if let Some(switcher) = &config.switcher {
        write_switcher_config(root, switcher)?;
    }
    if let Some(types) = &config.types {
        write_types_config(root, types)?;
    }
    if let Some(callouts) = &config.callouts {
        write_callouts_config(root, callouts)?;
    }
    Ok(())
}

/// Writes only the documents whose value differs between `previous` and
/// `config`.
///
/// `previous` is the configuration the caller loaded, so a document painit did
/// not change is not written at all and edits another tool made to it since the
/// vault was opened stay. A document that did change is read from disk again,
/// and only the keys painit changed are applied to it, so another tool's edits
/// to the rest of that file stay as well.
///
/// # Errors
///
/// Returns the first error encountered while creating directories, reading,
/// rendering, or replacing a document. A changed document that is not valid
/// JSON on disk is reported and left as it is.
pub fn write_changed_vault_config(
    root: &Path,
    previous: &VaultConfig,
    config: &VaultConfig,
) -> Result<(), PlatformError> {
    update_document(
        root,
        APP_CONFIG_FILE,
        Some(&previous.app),
        Some(&config.app),
    )?;
    update_document(
        root,
        APPEARANCE_CONFIG_FILE,
        Some(&previous.appearance),
        Some(&config.appearance),
    )?;
    update_document(
        root,
        HOTKEYS_FILE,
        Some(&previous.hotkeys),
        Some(&config.hotkeys),
    )?;
    update_document(
        root,
        CORE_PLUGINS_FILE,
        previous.core_plugins.as_ref(),
        config.core_plugins.as_ref(),
    )?;
    update_document(
        root,
        BOOKMARKS_FILE,
        Some(&previous.bookmarks),
        Some(&config.bookmarks),
    )?;
    update_document(
        root,
        DAILY_NOTES_FILE,
        previous.daily_notes.as_ref(),
        config.daily_notes.as_ref(),
    )?;
    update_document(
        root,
        ZK_PREFIXER_FILE,
        previous.zk_prefixer.as_ref(),
        config.zk_prefixer.as_ref(),
    )?;
    update_document(
        root,
        FILE_RECOVERY_FILE,
        previous.file_recovery.as_ref(),
        config.file_recovery.as_ref(),
    )?;
    update_document(
        root,
        WORKSPACES_FILE,
        previous.workspaces.as_ref(),
        config.workspaces.as_ref(),
    )?;
    update_document(
        root,
        TEMPLATES_FILE,
        previous.templates.as_ref(),
        config.templates.as_ref(),
    )?;
    update_document(
        root,
        BACKLINK_FILE,
        previous.backlink.as_ref(),
        config.backlink.as_ref(),
    )?;
    update_document(
        root,
        WORKSPACE_FILE,
        previous.workspace.as_ref(),
        config.workspace.as_ref(),
    )?;
    update_document(
        root,
        COMMAND_PALETTE_FILE,
        previous.command_palette.as_ref(),
        config.command_palette.as_ref(),
    )?;
    update_document(
        root,
        SWITCHER_FILE,
        previous.switcher.as_ref(),
        config.switcher.as_ref(),
    )?;
    update_document(
        root,
        TYPES_FILE,
        previous.types.as_ref(),
        config.types.as_ref(),
    )?;
    update_document(
        root,
        CALLOUTS_FILE,
        previous.callouts.as_ref(),
        config.callouts.as_ref(),
    )?;
    Ok(())
}

/// Writes one document when a value differs between `previous` and `config`.
///
/// A document `config` has no value for is left alone, the way
/// [`write_vault_config`] leaves it alone. `previous` is `None` when painit did
/// not know the document, which makes every key `config` has a change.
fn update_document<T>(
    root: &Path,
    file: &str,
    previous: Option<&T>,
    config: Option<&T>,
) -> Result<(), PlatformError>
where
    T: serde::Serialize + PartialEq,
{
    let Some(config) = config else {
        return Ok(());
    };
    if previous == Some(config) {
        return Ok(());
    }
    let before = match previous {
        Some(previous) => document_value(file, previous)?,
        None => serde_json::Value::Object(serde_json::Map::new()),
    };
    let after = document_value(file, config)?;
    if before == after {
        return Ok(());
    }

    let (layout, path) = writable_config_path(root, file)?;
    let existing = read_optional_text(&layout, &path)?;
    let mut document = match existing.as_deref() {
        Some(text) => {
            parse_config::<serde_json::Value>(text).map_err(|error| config_error(&error))?
        }
        None => serde_json::Value::Object(serde_json::Map::new()),
    };
    apply_document_change(&mut document, &before, &after);
    let rendered = render_document(existing.as_deref(), &document)?;
    if existing.as_deref() != Some(rendered.as_str()) {
        write_atomic(&path, &rendered)?;
    }
    Ok(())
}

/// Serializes one configuration value the way its file stores it.
fn document_value<T: serde::Serialize>(
    file: &str,
    value: &T,
) -> Result<serde_json::Value, PlatformError> {
    serde_json::to_value(value).map_err(|error| PlatformError::Config {
        message: format!("could not render `{file}`: {error}"),
    })
}

/// Applies the difference between `before` and `after` to `document`, the
/// value the file has on disk now.
///
/// Object keys are handled one by one, so a key neither version mentions stays
/// exactly as the file has it. Any other value, an array such as
/// `bookmarks.json`'s `items`, is replaced whole: the format has no identity
/// within an array to merge on.
fn apply_document_change(
    document: &mut serde_json::Value,
    before: &serde_json::Value,
    after: &serde_json::Value,
) {
    if before == after {
        return;
    }
    let (serde_json::Value::Object(before), serde_json::Value::Object(after)) = (before, after)
    else {
        *document = after.clone();
        return;
    };
    if !document.is_object() {
        *document = serde_json::Value::Object(serde_json::Map::new());
    }
    let Some(fields) = document.as_object_mut() else {
        return;
    };
    for (key, value) in after {
        // A key `before` does not have is a key painit added, and a key the
        // file no longer has was removed by another tool meanwhile: both take
        // the new value. A key both have changed only when the values differ.
        let previous = before.get(key);
        if previous == Some(value) {
            continue;
        }
        match fields.entry(key.clone()) {
            serde_json::map::Entry::Vacant(entry) => {
                entry.insert(value.clone());
            }
            serde_json::map::Entry::Occupied(mut entry) => match previous {
                Some(previous) => apply_document_change(entry.get_mut(), previous, value),
                None => {
                    *entry.get_mut() = value.clone();
                }
            },
        }
    }
    // A key the caller removed is removed from the file too, so a reset to the
    // default does not keep the old entry.
    for key in before.keys() {
        if !after.contains_key(key) {
            fields.remove(key);
        }
    }
}

/// Renders one document whole, keeping the byte order mark the file had.
fn render_document(
    existing: Option<&str>,
    document: &serde_json::Value,
) -> Result<String, PlatformError> {
    let rendered = render_config(document).map_err(|error| config_error(&error))?;
    let had_bom = existing.is_some_and(|text| text.starts_with('\u{feff}'));
    Ok(if had_bom {
        format!("\u{feff}{rendered}")
    } else {
        rendered
    })
}

/// Resolves the vault's configuration directory without creating it,
/// rejecting symlink escapes.
fn existing_config_dir(root: &Path) -> Result<(VaultLayout, PathBuf), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let directory = layout.config_dir()?;
    layout.ensure_inside(&directory)?;
    Ok((layout, directory))
}

/// Resolves one document inside the writable configuration directory.
fn writable_config_path(root: &Path, file: &str) -> Result<(VaultLayout, PathBuf), PlatformError> {
    let layout = VaultLayout::new(root)?;
    layout.ensure_directories()?;
    let directory = layout.config_dir()?;
    layout.ensure_inside(&directory)?;
    Ok((layout, directory.join(file)))
}

/// Resolves painit's own `.painit` directory without creating it.
fn existing_metadata_dir(root: &Path) -> Result<(VaultLayout, PathBuf), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let directory = layout.metadata_dir();
    layout.ensure_inside(&directory)?;
    Ok((layout, directory))
}

/// Resolves one document inside painit's writable `.painit` directory.
fn writable_metadata_path(
    root: &Path,
    file: &str,
) -> Result<(VaultLayout, PathBuf), PlatformError> {
    let layout = VaultLayout::new(root)?;
    layout.ensure_metadata_directories()?;
    let directory = layout.metadata_dir();
    layout.ensure_inside(&directory)?;
    Ok((layout, directory.join(file)))
}

/// Reads and parses one document, collecting a diagnostic on failure.
///
/// Returns `None` when the file is missing or unparseable, so the caller can
/// substitute the type's default.
fn load_document<T>(
    layout: &VaultLayout,
    directory: &Path,
    file: &str,
    diagnostics: &mut Vec<String>,
) -> Option<T>
where
    T: serde::de::DeserializeOwned + Default,
{
    let path = directory.join(file);
    let text = match read_optional_text(layout, &path) {
        Ok(text) => text,
        Err(error) => {
            diagnostics.push(format!("{file}: {error}"));
            return None;
        }
    };
    match parse_config_or_default(text.as_deref()) {
        Ok(config) => Some(config),
        Err(error) => {
            diagnostics.push(format!("{file}: {error}"));
            None
        }
    }
}

/// Reads and parses one optional document, collecting a diagnostic on failure.
fn load_optional_document<T>(
    layout: &VaultLayout,
    directory: &Path,
    file: &str,
    diagnostics: &mut Vec<String>,
) -> Option<T>
where
    T: serde::de::DeserializeOwned,
{
    let path = directory.join(file);
    let text = match read_optional_text(layout, &path) {
        Ok(text) => text?,
        Err(error) => {
            diagnostics.push(format!("{file}: {error}"));
            return None;
        }
    };
    match painit_core::settings::parse_config(&text) {
        Ok(config) => Some(config),
        Err(error) => {
            diagnostics.push(format!("{file}: {error}"));
            None
        }
    }
}

/// Reads a regular file inside the vault as UTF-8, treating a missing file as
/// `None`. Symlinks and non-file entries are rejected.
fn read_optional_text(layout: &VaultLayout, path: &Path) -> Result<Option<String>, PlatformError> {
    layout.ensure_inside(path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(PlatformError::InvalidVaultPath {
                path: path.to_path_buf(),
                reason: "file must not be a symlink",
            });
        }
        Ok(metadata) if !metadata.is_file() => {
            return Err(PlatformError::Io {
                context: "read vault configuration",
                message: format!("path `{}` is not a regular file", path.display()),
            });
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PlatformError::io("read vault configuration", &error)),
    }
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PlatformError::io("read vault configuration", &error)),
    }
}

/// Writes one merged document.
fn write_merged<T>(root: &Path, file: &str, value: &T) -> Result<(), PlatformError>
where
    T: serde::Serialize,
{
    let (layout, path) = writable_config_path(root, file)?;
    let existing = read_optional_text(&layout, &path)?;
    let rendered =
        write_config(existing.as_deref(), value).map_err(|error| config_error(&error))?;
    write_atomic(&path, &rendered)
}

/// Maps a configuration error into a platform error.
fn config_error(error: &ConfigError) -> PlatformError {
    PlatformError::Config {
        message: error.to_string(),
    }
}

/// Replaces `path` with `contents` through a temporary file in the same
/// directory so a crash cannot leave a half-written document.
pub(crate) fn write_atomic(path: &Path, contents: &str) -> Result<(), PlatformError> {
    let Some(directory) = path.parent() else {
        return Err(PlatformError::Config {
            message: format!("configuration path `{}` has no parent", path.display()),
        });
    };
    let mut temporary = tempfile::NamedTempFile::new_in(directory)
        .map_err(|error| PlatformError::io("create temporary vault configuration", &error))?;
    temporary
        .write_all(contents.as_bytes())
        .map_err(|error| PlatformError::io("write vault configuration", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush vault configuration", &error))?;
    temporary
        .persist(path)
        .map_err(|error| PlatformError::io("replace vault configuration", &error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use painit_core::PluginId;
    use painit_core::callouts::{CalloutConfig, CalloutDefinition, CalloutFormats};
    use painit_core::settings::{AppConfig, AppearanceConfig};
    use tempfile::TempDir;

    #[cfg(unix)]
    use crate::error::PlatformError;

    #[cfg(unix)]
    use super::load_app_config;
    use super::{
        load_community_plugins, load_vault_config, write_app_config, write_appearance_config,
        write_callouts_config, write_changed_vault_config, write_community_plugins,
        write_hotkeys_config, write_obsidian_workspace_layout,
    };

    fn vault() -> TempDir {
        let directory = TempDir::new().expect("temporary vault");
        fs::create_dir_all(directory.path().join(".painit")).expect("metadata directory");
        directory
    }

    fn workspace_with_a_pane() -> painit_core::settings::WorkspaceConfig {
        let mut workspace = painit_core::settings::WorkspaceConfig::default();
        workspace.set_pane(
            "backlinks",
            painit_core::settings::PaneState {
                show_search: Some(true),
                ..painit_core::settings::PaneState::default()
            },
        );
        workspace
    }

    #[test]
    fn writing_a_change_leaves_documents_another_tool_edited_alone() {
        let directory = vault();
        let root = directory.path();
        fs::write(
            root.join(".painit/bookmarks.json"),
            r#"{"items":[{"type":"file","ctime":1,"path":"Alpha.md"}]}"#,
        )
        .expect("write bookmarks");
        let loaded = load_vault_config(root).expect("load configuration");

        // While the vault is open, another tool adds a bookmark and changes an
        // app setting.
        let bookmarks = r#"{"items":[{"type":"file","ctime":1,"path":"Alpha.md"},{"type":"file","ctime":9,"path":"Beta.md"}]}"#;
        let app = r#"{"vimMode": false, "promptDelete": false}"#;
        fs::write(root.join(".painit/bookmarks.json"), bookmarks).expect("write bookmarks");
        fs::write(root.join(".painit/app.json"), app).expect("write app");

        // The user collapses a sidebar group, which writes only pane state.
        let mut next = loaded.clone();
        next.workspace = Some(workspace_with_a_pane());
        write_changed_vault_config(root, &loaded, &next).expect("write the change");

        assert_eq!(
            fs::read_to_string(root.join(".painit/bookmarks.json")).expect("read bookmarks"),
            bookmarks,
            "a bookmark added on disk must survive a workspace state save"
        );
        assert_eq!(
            fs::read_to_string(root.join(".painit/app.json")).expect("read app"),
            app
        );
        let workspace = load_vault_config(root)
            .expect("reload configuration")
            .workspace
            .expect("workspace state written");
        assert_eq!(
            workspace
                .pane("backlinks")
                .and_then(|pane| pane.show_search),
            Some(true)
        );
    }

    #[test]
    fn writing_a_change_keeps_the_other_keys_of_the_document_it_writes() {
        let directory = vault();
        let root = directory.path();
        fs::write(
            root.join(".painit/app.json"),
            r#"{"vimMode": false, "attachmentFolderPath": "Assets"}"#,
        )
        .expect("write app");
        let loaded = load_vault_config(root).expect("load configuration");

        // Both sides edit app.json: another tool adds a key while the user
        // turns vim mode on.
        fs::write(
            root.join(".painit/app.json"),
            r#"{"vimMode": false, "attachmentFolderPath": "Assets", "alwaysUpdateLinks": true}"#,
        )
        .expect("write app");
        let mut next = loaded.clone();
        next.app.vim_mode = Some(true);
        write_changed_vault_config(root, &loaded, &next).expect("write the change");

        let written: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(root.join(".painit/app.json")).expect("read app"),
        )
        .expect("parse app");
        assert_eq!(written.get("vimMode"), Some(&serde_json::json!(true)));
        assert_eq!(
            written.get("attachmentFolderPath"),
            Some(&serde_json::json!("Assets"))
        );
        assert_eq!(
            written.get("alwaysUpdateLinks"),
            Some(&serde_json::json!(true))
        );
    }

    #[test]
    fn a_removed_key_leaves_the_file_too() {
        let directory = vault();
        let root = directory.path();
        fs::write(
            root.join(".painit/hotkeys.json"),
            r#"{"app:reload":[{"modifiers":["Mod"],"key":"R"}],"app:quit":[]}"#,
        )
        .expect("write hotkeys");
        let loaded = load_vault_config(root).expect("load configuration");
        assert!(loaded.hotkeys.contains_key("app:reload"));

        let mut next = loaded.clone();
        next.hotkeys.shift_remove("app:reload");
        write_changed_vault_config(root, &loaded, &next).expect("write the change");

        let written: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(root.join(".painit/hotkeys.json")).expect("read hotkeys"),
        )
        .expect("parse hotkeys");
        assert!(
            written.get("app:reload").is_none(),
            "the removed override is gone"
        );
        assert_eq!(written.get("app:quit"), Some(&serde_json::json!([])));
    }

    #[test]
    fn a_broken_document_does_not_block_other_documents_from_writing() {
        let directory = vault();
        let root = directory.path();
        fs::write(root.join(".painit/app.json"), "{not json").expect("write broken app config");
        let loaded = load_vault_config(root).expect("load configuration");
        assert_eq!(loaded.diagnostics.len(), 1);

        let mut next = loaded.clone();
        next.workspace = Some(workspace_with_a_pane());
        write_changed_vault_config(root, &loaded, &next).expect("other documents still write");
        assert_eq!(
            fs::read_to_string(root.join(".painit/app.json")).expect("read app"),
            "{not json"
        );

        let mut broken = loaded.clone();
        broken.app.vim_mode = Some(true);
        assert!(write_changed_vault_config(root, &loaded, &broken).is_err());
        assert_eq!(
            fs::read_to_string(root.join(".painit/app.json")).expect("read app"),
            "{not json",
            "a document that is not valid JSON is never overwritten"
        );
    }

    #[test]
    fn loading_prefers_dot_obsidian_when_present() {
        let directory = vault();
        fs::create_dir_all(directory.path().join(".obsidian")).expect("obsidian directory");
        fs::write(
            directory.path().join(".obsidian/appearance.json"),
            r#"{"baseFontSize": 30}"#,
        )
        .expect("write obsidian appearance");
        fs::write(
            directory.path().join(".painit/appearance.json"),
            r#"{"theme": "moonstone", "baseFontSize": 18}"#,
        )
        .expect("write painit appearance");

        let loaded = load_vault_config(directory.path()).expect("load configuration");
        assert_eq!(loaded.appearance.base_font_size, Some(30));
        assert_eq!(loaded.appearance.theme, None);
        assert_eq!(loaded.diagnostics.len(), 0);
    }

    #[test]
    fn loading_falls_back_to_dot_painit_without_dot_obsidian() {
        let directory = vault();
        fs::write(
            directory.path().join(".painit/appearance.json"),
            r#"{"theme": "moonstone", "baseFontSize": 18}"#,
        )
        .expect("write painit appearance");

        let loaded = load_vault_config(directory.path()).expect("load configuration");
        assert_eq!(loaded.appearance.base_font_size, Some(18));
        assert_eq!(loaded.appearance.theme.as_deref(), Some("moonstone"));
    }

    #[test]
    fn callouts_json_round_trips_and_drops_removed_definitions() {
        let directory = vault();
        let mut config = CalloutConfig::default();
        config
            .upsert_definition(CalloutDefinition {
                id: "comic".to_owned(),
                name: "Comic".to_owned(),
                aliases: vec!["fun".to_owned()],
                palette: "Red".to_owned(),
                icon: "sparkles".to_owned(),
                formats: CalloutFormats::default(),
            })
            .expect("valid definition");
        write_callouts_config(directory.path(), &config).expect("write callouts");
        let loaded = load_vault_config(directory.path()).expect("load configuration");
        assert_eq!(loaded.callouts, Some(config));

        let mut cleared = CalloutConfig::default();
        cleared.remove_definition("comic");
        write_callouts_config(directory.path(), &cleared).expect("write cleared callouts");
        let loaded = load_vault_config(directory.path()).expect("reload configuration");
        assert_eq!(loaded.callouts, Some(cleared));
    }

    #[test]
    fn writing_uses_dot_obsidian_and_never_creates_dot_painit() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir_all(root.join(".obsidian")).expect("obsidian directory");
        fs::write(
            root.join(".obsidian/app.json"),
            r#"{"vimMode": false, "futureKey": true}"#,
        )
        .expect("write obsidian app");

        let mut app = AppConfig {
            vim_mode: Some(true),
            ..AppConfig::default()
        };
        write_app_config(root, &app).expect("write app");
        let written = fs::read_to_string(root.join(".obsidian/app.json")).expect("read app");
        assert!(written.contains("\"vimMode\": true"));
        assert!(written.contains("\"futureKey\": true"));
        assert!(!root.join(".painit").exists());

        app.vim_mode = Some(false);
        write_app_config(root, &app).expect("second write");
        assert!(!root.join(".painit").exists());
    }

    #[test]
    fn community_plugins_stay_in_dot_painit_for_an_obsidian_vault() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir_all(root.join(".obsidian")).expect("obsidian directory");
        let id = PluginId::new("com.example.alpha").expect("plugin id");
        write_community_plugins(root, std::slice::from_ref(&id)).expect("write plugins");

        assert!(root.join(".painit/community-plugins.json").is_file());
        assert!(!root.join(".obsidian/community-plugins.json").exists());
        assert_eq!(
            load_community_plugins(root).expect("load plugins"),
            Some(vec![id])
        );
    }

    #[test]
    fn obsidian_workspace_layout_updates_main_and_preserves_other_keys() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir_all(root.join(".obsidian")).expect("obsidian directory");
        fs::write(
            root.join(".obsidian/workspace.json"),
            r#"{
  "main": {"id": "old", "type": "split", "children": [], "direction": "vertical"},
  "left": {"id": "left", "type": "split", "children": [], "direction": "vertical"},
  "active": "old",
  "lastOpenFiles": ["Notes/Alpha.md"]
}"#,
        )
        .expect("write workspace");

        let layout = serde_json::json!({
            "type": "leaf",
            "active": 0,
            "tabs": [
                {"note": "Notes/Beta.md", "title": "Beta", "view": "source"}
            ]
        });
        let updated = write_obsidian_workspace_layout(root, &layout, Some("Notes/Beta.md"))
            .expect("write layout")
            .expect("obsidian vault");
        assert_eq!(updated.pointer("/left/id"), Some(&"left".into()));
        assert_eq!(updated.pointer("/main/type"), Some(&"split".into()));
        assert_eq!(
            updated
                .pointer("/main/children/0/children/0/state/state/file")
                .and_then(serde_json::Value::as_str),
            Some("Notes/Beta.md")
        );
        assert_eq!(
            updated.get("lastOpenFiles"),
            Some(&serde_json::json!(["Notes/Beta.md", "Notes/Alpha.md"]))
        );
        let written: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(root.join(".obsidian/workspace.json")).expect("read"),
        )
        .expect("parse");
        assert_eq!(written, updated);
    }

    #[test]
    fn obsidian_workspace_layout_skips_a_painit_vault() {
        let directory = vault();
        let layout = serde_json::json!({"type": "leaf", "active": 0, "tabs": []});
        assert_eq!(
            write_obsidian_workspace_layout(directory.path(), &layout, None)
                .expect("skip painit vault"),
            None
        );
        assert!(!directory.path().join(".painit/workspace.json").exists());
    }

    #[test]
    fn writing_every_document_uses_dot_obsidian() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir_all(root.join(".obsidian")).expect("obsidian directory");
        let mut config = super::VaultConfig::default();
        config.app.vim_mode = Some(true);
        config.appearance.base_font_size = Some(18);
        config.workspace = Some(painit_core::settings::WorkspaceConfig::default());
        super::write_vault_config(root, &config).expect("write every document");

        for file in [
            "app.json",
            "appearance.json",
            "hotkeys.json",
            "bookmarks.json",
            "workspace.json",
        ] {
            assert!(root.join(".obsidian").join(file).is_file(), "{file}");
        }
        assert!(!root.join(".painit").exists());
    }

    #[test]
    fn missing_files_load_as_defaults() {
        let directory = vault();
        let loaded = load_vault_config(directory.path()).expect("load configuration");
        assert_eq!(loaded.app, AppConfig::default());
        assert_eq!(loaded.appearance, AppearanceConfig::default());
        assert!(loaded.hotkeys.is_empty());
        assert!(loaded.core_plugins.is_none());
        assert_eq!(loaded.bookmarks.items.len(), 0);
    }

    #[test]
    fn writing_preserves_unknown_keys_and_unchanged_bytes() {
        let directory = vault();
        let path = directory.path().join(".painit/appearance.json");
        let observed = "{\n  \"baseFontSize\": 16,\n  \"futureKey\": true\n}";
        fs::write(&path, observed).expect("write appearance");

        let mut appearance = AppearanceConfig {
            base_font_size: Some(16),
            ..AppearanceConfig::default()
        };
        write_appearance_config(directory.path(), &appearance).expect("unchanged write");
        assert_eq!(
            fs::read_to_string(&path).expect("read appearance"),
            observed
        );

        appearance.base_font_size = Some(20);
        write_appearance_config(directory.path(), &appearance).expect("changed write");
        let written = fs::read_to_string(&path).expect("read appearance");
        assert!(written.contains("\"baseFontSize\": 20"));
        assert!(written.contains("\"futureKey\": true"));
    }

    #[test]
    fn unparseable_files_report_diagnostics_without_losing_other_documents() {
        let directory = vault();
        fs::write(directory.path().join(".painit/app.json"), "{not json")
            .expect("write broken app config");
        fs::write(
            directory.path().join(".painit/appearance.json"),
            r#"{"baseFontSize": 21}"#,
        )
        .expect("write appearance");

        let loaded = load_vault_config(directory.path()).expect("load configuration");
        assert_eq!(loaded.app, AppConfig::default());
        assert_eq!(loaded.appearance.base_font_size, Some(21));
        assert_eq!(loaded.diagnostics.len(), 1);
        assert!(
            loaded
                .diagnostics
                .first()
                .is_some_and(|diagnostic| diagnostic.starts_with("app.json:"))
        );
    }

    #[test]
    fn writing_never_creates_dot_obsidian() {
        let directory = vault();
        write_app_config(directory.path(), &AppConfig::default()).expect("write app");
        assert!(directory.path().join(".painit/app.json").is_file());
        assert!(!directory.path().join(".obsidian").exists());
    }

    #[test]
    fn writing_hotkeys_replaces_the_map_so_removed_entries_disappear() {
        let directory = vault();
        let path = directory.path().join(".painit/hotkeys.json");
        fs::write(
            &path,
            r#"{"app:reload":[{"modifiers":["Mod"],"key":"R"}],"app:quit":[]}"#,
        )
        .expect("write hotkeys");

        let hotkeys = painit_core::settings::Hotkeys::new();
        write_hotkeys_config(directory.path(), &hotkeys).expect("write hotkeys");
        assert_eq!(fs::read_to_string(&path).expect("read hotkeys"), "{}");
    }

    #[test]
    fn plugin_documents_load_only_after_they_are_written() {
        let directory = vault();
        let missing = load_vault_config(directory.path()).expect("load empty config");
        assert!(missing.daily_notes.is_none());
        assert!(missing.zk_prefixer.is_none());
        assert!(missing.file_recovery.is_none());
        assert!(missing.workspaces.is_none());
        assert!(missing.templates.is_none());

        let daily = painit_core::settings::DailyNotesConfig {
            folder: Some("Journal".to_owned()),
            ..painit_core::settings::DailyNotesConfig::default()
        };
        super::write_daily_notes_config(directory.path(), &daily).expect("write daily notes");
        let mut workspaces = painit_core::settings::Workspaces::default();
        workspaces.insert("research", serde_json::json!({"root": {"type": "leaf"}}));
        workspaces.active = Some("research".to_owned());
        super::write_workspaces_config(directory.path(), &workspaces).expect("write workspaces");
        let templates = painit_core::settings::TemplatesConfig {
            folder: Some("Templates".to_owned()),
            ..painit_core::settings::TemplatesConfig::default()
        };
        super::write_templates_config(directory.path(), &templates).expect("write templates");

        let loaded = load_vault_config(directory.path()).expect("load written config");
        assert_eq!(
            loaded
                .daily_notes
                .as_ref()
                .and_then(|daily| daily.folder.as_deref()),
            Some("Journal")
        );
        assert_eq!(
            loaded
                .workspaces
                .as_ref()
                .and_then(|workspaces| workspaces.active.as_deref()),
            Some("research")
        );
        assert_eq!(
            loaded
                .templates
                .as_ref()
                .map(painit_core::settings::TemplatesConfig::folder),
            Some("Templates")
        );
        assert!(directory.path().join(".painit/daily-notes.json").is_file());
        assert!(directory.path().join(".painit/workspaces.json").is_file());
    }

    #[test]
    fn community_plugins_round_trip_and_replace_the_array() {
        let directory = vault();
        assert_eq!(
            load_community_plugins(directory.path()).expect("load missing community plugins"),
            None
        );

        let first = PluginId::new("com.example.alpha").expect("plugin id");
        let second = PluginId::new("com.example.beta").expect("plugin id");
        write_community_plugins(directory.path(), &[first.clone(), second.clone()])
            .expect("write enabled plugins");
        assert_eq!(
            load_community_plugins(directory.path()).expect("reload community plugins"),
            Some(vec![first, second])
        );

        write_community_plugins(directory.path(), &[]).expect("write empty enabled plugins");
        assert_eq!(
            load_community_plugins(directory.path()).expect("reload empty community plugins"),
            Some(Vec::new())
        );
    }

    #[test]
    fn backlink_and_workspace_state_documents_round_trip() {
        let directory = vault();
        let missing = load_vault_config(directory.path()).expect("load empty config");
        assert!(missing.backlink.is_none());
        assert!(missing.workspace.is_none());

        let backlink = painit_core::settings::BacklinkConfig {
            backlink_in_document: Some(true),
            ..painit_core::settings::BacklinkConfig::default()
        };
        super::write_backlink_config(directory.path(), &backlink).expect("write backlink");
        let mut workspace = painit_core::settings::WorkspaceConfig::default();
        workspace.set_pane(
            "backlinks",
            painit_core::settings::PaneState {
                extra_context: Some(true),
                sort_order: Some("alphabeticalReverse".to_owned()),
                ..painit_core::settings::PaneState::default()
            },
        );
        super::write_workspace_config(directory.path(), &workspace).expect("write workspace");

        let loaded = load_vault_config(directory.path()).expect("load written config");
        assert!(
            loaded
                .backlink
                .is_some_and(|config| config.backlinks_in_document())
        );
        let pane = loaded
            .workspace
            .and_then(|workspace| workspace.pane("backlinks").cloned())
            .expect("backlinks pane state");
        assert_eq!(pane.extra_context, Some(true));
        assert_eq!(pane.sort_order.as_deref(), Some("alphabeticalReverse"));
        assert!(directory.path().join(".painit/backlink.json").is_file());
        assert!(directory.path().join(".painit/workspace.json").is_file());
    }

    #[test]
    fn command_palette_document_round_trips() {
        let directory = vault();
        let missing = load_vault_config(directory.path()).expect("load empty config");
        assert!(missing.command_palette.is_none());

        let config = painit_core::settings::CommandPaletteConfig {
            pinned: vec!["editor:save-file".to_owned(), "workspace:close".to_owned()],
            ..painit_core::settings::CommandPaletteConfig::default()
        };
        super::write_command_palette_config(directory.path(), &config)
            .expect("write command palette");
        let loaded = load_vault_config(directory.path()).expect("load written config");
        let palette = loaded.command_palette.expect("command palette config");
        assert_eq!(palette.pinned, ["editor:save-file", "workspace:close"]);
        assert!(
            directory
                .path()
                .join(".painit/command-palette.json")
                .is_file()
        );
    }

    #[test]
    fn switcher_document_round_trips() {
        let directory = vault();
        let missing = load_vault_config(directory.path()).expect("load empty config");
        assert!(missing.switcher.is_none());

        let config = painit_core::settings::SwitcherConfig {
            show_existing_only: Some(true),
            show_attachments: Some(false),
            show_all_file_types: Some(true),
            ..painit_core::settings::SwitcherConfig::default()
        };
        super::write_switcher_config(directory.path(), &config).expect("write switcher");
        let loaded = load_vault_config(directory.path()).expect("load written config");
        let switcher = loaded.switcher.expect("switcher config");
        assert!(switcher.show_existing_only());
        assert!(!switcher.show_attachments());
        assert!(switcher.show_all_file_types());
        assert!(directory.path().join(".painit/switcher.json").is_file());
    }

    #[test]
    fn types_document_round_trips() {
        let directory = vault();
        let missing = load_vault_config(directory.path()).expect("load empty config");
        assert!(missing.types.is_none());

        let mut config = painit_core::settings::TypesConfig::default();
        config.types.insert("status".to_owned(), "date".to_owned());
        config
            .types
            .insert("draft".to_owned(), "checkbox".to_owned());
        super::write_types_config(directory.path(), &config).expect("write types");
        let loaded = load_vault_config(directory.path()).expect("load written config");
        let types = loaded.types.expect("types config");
        assert_eq!(types.property_type("status"), Some("date"));
        assert_eq!(types.property_type("draft"), Some("checkbox"));
        assert!(directory.path().join(".painit/types.json").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn in_vault_symlinked_config_is_rejected_as_symlink_not_escape() {
        use std::os::unix::fs::symlink;

        let directory = vault();
        let root = directory.path();
        let shared = root.join("shared-config.json");
        fs::write(&shared, "{}\n").expect("write in-vault target");
        symlink(&shared, root.join(".painit/app.json")).expect("in-vault config symlink");

        let error = load_app_config(root).unwrap_err();
        assert!(matches!(error, PlatformError::InvalidVaultPath { .. }));
        assert!(!error.to_string().contains("escapes"), "{error}");
        assert!(error.to_string().contains("symlink"), "{error}");

        let loaded = load_vault_config(root).expect("tolerant config load");
        assert!(
            loaded
                .diagnostics
                .iter()
                .any(|message| message.contains("app.json") && message.contains("symlink")),
            "diagnostic explains the symlink refusal: {:?}",
            loaded.diagnostics
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_config_documents_are_rejected() {
        use std::os::unix::fs::symlink;

        let directory = vault();
        let root = directory.path();
        let outside = TempDir::new().expect("outside directory");
        let secret = outside.path().join("outside.json");
        fs::write(&secret, r#"{"editor":{"defaultView":"source"}}"#).expect("outside config");
        symlink(&secret, root.join(".painit/app.json")).expect("config symlink");

        assert!(load_app_config(root).is_err());
        let loaded = load_vault_config(root).expect("tolerant config load");
        assert!(
            loaded
                .diagnostics
                .iter()
                .any(|message| message.contains("app.json")),
            "the symlinked document is reported"
        );
        assert!(write_app_config(root, &AppConfig::default()).is_err());
        assert_eq!(
            fs::read_to_string(&secret).expect("outside config remains"),
            r#"{"editor":{"defaultView":"source"}}"#
        );
        assert!(
            root.join(".painit/app.json")
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
        );

        let plugins = outside.path().join("community-plugins.json");
        fs::write(&plugins, r#"["com.example.alpha"]"#).expect("outside plugins");
        symlink(&plugins, root.join(".painit/community-plugins.json"))
            .expect("community plugins symlink");
        assert!(load_community_plugins(root).is_err());
        let id = PluginId::new("com.example.alpha").expect("plugin id");
        assert!(write_community_plugins(root, &[id]).is_err());
    }
}
