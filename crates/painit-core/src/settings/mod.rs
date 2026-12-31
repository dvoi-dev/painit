//! painit's per-vault settings and the JSON Canvas format.
//!
//! Settings live in the vault's configuration directory: `.obsidian/` when the
//! vault already has one, otherwise painit's own `.painit/`. The file formats
//! (`app.json`, `hotkeys.json`, ...) keep the usual JSON
//! shapes so values map one-to-one. Configuration files are sparse: a key appears
//! only once its value differs from the default, so every typed field here is optional
//! and unknown keys are kept in an `extra` map. Reading and writing stay pure:
//! this module parses text, merges values, and renders JSON, while
//! `painit-platform` owns the files. That keeps the formats testable headlessly
//! and free of filesystem dependencies.
//!
//! Configuration files are read through [`parse_config`] (a byte order mark is
//! tolerated) and written through [`write_config`], which merges the typed
//! value into the document already on disk so unchanged keys keep their
//! original bytes, numbers, and positions. [`replace_config`] exists for files
//! that are maps of entries, such as `hotkeys.json`, where removing an entry is
//! meaningful.
//!
//! The value types are split by file:
//!
//! * [`AppConfig`] (`app.json`), [`AppearanceConfig`] (`appearance.json`)
//! * [`Hotkeys`] (`hotkeys.json`), [`CorePlugins`] (`core-plugins.json`)
//! * [`Bookmarks`] (`bookmarks.json`)
//! * [`Canvas`] (JSON Canvas 1.0, `.canvas`), including [`format_json`]

mod app;
mod appearance;
mod bookmarks;
mod canvas;
mod command_palette;
mod core_plugins;
mod hotkeys;
mod obsidian_workspace;
mod plugins;
mod switcher;
mod types;
mod workspace;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use thiserror::Error;

pub use crate::callouts::CalloutConfig;
pub use app::{AppConfig, ExcludeRules, PdfExportSettings, TrashOption};
pub use appearance::AppearanceConfig;
pub use bookmarks::{Bookmark, Bookmarks};
pub use canvas::{BackgroundStyle, Canvas, Edge, EndStyle, Node, NodeType, Side, format_json};
pub use command_palette::CommandPaletteConfig;
pub use core_plugins::{CORE_PLUGINS, CorePlugin, CorePlugins};
pub use hotkeys::{Hotkey, Hotkeys};
pub use obsidian_workspace::{
    obsidian_workspace_layout, obsidian_workspace_main, obsidian_workspace_main_layout,
    update_obsidian_workspace,
};
pub use plugins::{
    DAILY_NOTE_DEFAULT_FORMAT, DailyNotesConfig, FILE_RECOVERY_DEFAULT_INTERVAL,
    FILE_RECOVERY_DEFAULT_KEEP_DAYS, FileRecoveryConfig, MONTHLY_NOTE_DEFAULT_FORMAT, Period,
    PeriodicNoteConfig, TEMPLATES_DEFAULT_DATE_FORMAT, TEMPLATES_DEFAULT_TIME_FORMAT,
    TemplatesConfig, WEEKLY_NOTE_DEFAULT_FORMAT, Workspaces, ZK_PREFIXER_DEFAULT_FORMAT,
    ZkPrefixerConfig,
};
pub use switcher::SwitcherConfig;
pub use types::{PROPERTY_TYPES, TypesConfig};
pub use workspace::{BacklinkConfig, PaneState, WorkspaceConfig};

/// Name of painit's own per-vault settings directory.
pub const DEFAULT_CONFIG_DIR: &str = ".painit";

/// Name of the configuration directory Obsidian uses for a vault.
pub const OBSIDIAN_CONFIG_DIR: &str = ".obsidian";

/// Returns the configuration directory name for a vault: `.obsidian` when the
/// vault already has one, otherwise painit's `.painit`.
#[must_use]
pub const fn config_dir_name(has_obsidian: bool) -> &'static str {
    if has_obsidian {
        OBSIDIAN_CONFIG_DIR
    } else {
        DEFAULT_CONFIG_DIR
    }
}

/// File name of `app.json` inside the configuration directory.
pub const APP_CONFIG_FILE: &str = "app.json";

/// File name of `appearance.json` inside the configuration directory.
pub const APPEARANCE_CONFIG_FILE: &str = "appearance.json";

/// File name of `hotkeys.json` inside the configuration directory.
pub const HOTKEYS_FILE: &str = "hotkeys.json";

/// File name of `core-plugins.json` inside the configuration directory.
pub const CORE_PLUGINS_FILE: &str = "core-plugins.json";

/// File name of `bookmarks.json` inside the configuration directory.
pub const BOOKMARKS_FILE: &str = "bookmarks.json";

/// File name of `daily-notes.json` inside the configuration directory.
pub const DAILY_NOTES_FILE: &str = "daily-notes.json";

/// File name of `zk-prefixer.json` inside the configuration directory.
pub const ZK_PREFIXER_FILE: &str = "zk-prefixer.json";

/// File name of `file-recovery.json` inside the configuration directory.
pub const FILE_RECOVERY_FILE: &str = "file-recovery.json";

/// File name of `templates.json` inside the configuration directory.
pub const TEMPLATES_FILE: &str = "templates.json";

/// File name of `workspaces.json` inside the configuration directory.
pub const WORKSPACES_FILE: &str = "workspaces.json";

/// File name of `backlink.json` inside the configuration directory.
pub const BACKLINK_FILE: &str = "backlink.json";

/// File name of `workspace.json` inside the configuration directory.
pub const WORKSPACE_FILE: &str = "workspace.json";

/// File name of `community-plugins.json` inside the configuration directory:
/// the IDs of enabled community plugins, as an array.
pub const COMMUNITY_PLUGINS_FILE: &str = "community-plugins.json";

/// File name of `command-palette.json` inside the configuration directory:
/// the pinned command ids, in display order.
pub const COMMAND_PALETTE_FILE: &str = "command-palette.json";

/// File name of `switcher.json` inside the configuration directory: the Quick
/// switcher plugin's options.
pub const SWITCHER_FILE: &str = "switcher.json";

/// File name of `types.json` inside the configuration directory: property
/// names mapped to property types.
pub const TYPES_FILE: &str = "types.json";

/// File name of `callouts.json` inside the configuration directory: Callout
/// Studio definitions, palettes, and fallback.
pub const CALLOUTS_FILE: &str = "callouts.json";

/// Extension of a JSON Canvas file, without the leading dot.
pub const CANVAS_EXTENSION: &str = "canvas";

/// Errors raised while reading or writing configuration documents.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The document is not valid JSON, or a value could not be rendered.
    #[error("invalid Obsidian configuration JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// A file on disk could not be parsed, so it must not be overwritten.
    ///
    /// Reading an unparseable file yields defaults, and writing those defaults
    /// back would replace everything the user had. The bytes must stay as they
    /// are and the caller must be told which file it was.
    #[error("the Obsidian configuration file is not valid JSON and must not be overwritten")]
    Unparseable,
}

/// Reads one configuration document from text.
///
/// Every configuration file is optional, so callers use
/// [`parse_config_or_default`] when a missing file means "all defaults".
///
/// # Errors
///
/// Returns [`ConfigError::Json`] when the text is not valid JSON.
pub fn parse_config<T: DeserializeOwned>(text: &str) -> Result<T, ConfigError> {
    serde_json::from_str(strip_bom(text)).map_err(ConfigError::from)
}

/// Reads one configuration document, or the type's default when the file does
/// not exist.
///
/// # Errors
///
/// Returns [`ConfigError::Json`] when the text is present but not valid JSON.
pub fn parse_config_or_default<T: DeserializeOwned + Default>(
    text: Option<&str>,
) -> Result<T, ConfigError> {
    text.map_or_else(|| Ok(T::default()), parse_config)
}

/// Renders a configuration value the way these files are written: two-space
/// indentation and no trailing newline.
///
/// # Errors
///
/// Returns [`ConfigError::Json`] when the value cannot be serialized.
pub fn render_config<T: Serialize>(value: &T) -> Result<String, ConfigError> {
    serde_json::to_string_pretty(value).map_err(ConfigError::from)
}

/// Merges `fresh` (a configuration value as its type serializes it) into `old`
/// (the file as it is on disk), so that writing a value nothing changed
/// rewrites nothing.
///
/// `serde_json` is built with `preserve_order`, so `old` carries the file's key
/// order and every number exactly as it was written. A key `fresh` agrees with
/// keeps the old node and its position; a key it changed takes the new value in
/// the old key's place; a key only `fresh` has is appended. A key only `old` has
/// stays: either the type does not model it, or it skips serializing it when
/// empty, and neither is a reason to drop what the file had.
#[must_use]
pub fn merge_config(old: Value, fresh: Value) -> Value {
    match (old, fresh) {
        (Value::Object(mut merged), Value::Object(fields)) => {
            for (key, value) in fields {
                match merged.get(&key) {
                    Some(previous) if same_config_value(previous, &value) => {}
                    Some(previous) if previous.is_object() && value.is_object() => {
                        // In place: `Map::remove` would move the key to the end.
                        if let Some(slot) = merged.get_mut(&key) {
                            let previous = std::mem::replace(slot, Value::Null);
                            *slot = merge_config(previous, value);
                        }
                    }
                    _ => {
                        merged.insert(key, value);
                    }
                }
            }
            Value::Object(merged)
        }
        // Not both objects (`community-plugins.json` is an array): there is
        // nothing to merge into, so the typed value is the file.
        (_, fresh) => fresh,
    }
}

/// Whether a configuration value means what the file already says.
///
/// Numbers compare at `f32`, the narrowest width a configuration field uses: it
/// makes a file's `1` equal to serde's `1.0`, and a `centerStrength` read into
/// an `f32` and written back equal to the `f64` digits the file carries. The
/// comparison only decides whether to keep the file's bytes, so a value that
/// differs beyond `f32` is written out rather than lost.
#[allow(
    clippy::float_cmp,
    reason = "comparing configuration numbers only decides whether to keep the file's bytes"
)]
fn same_config_value(old: &Value, new: &Value) -> bool {
    match (old, new) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => a == b || as_f32(a) == as_f32(b),
            _ => a == b,
        },
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_config_value(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|other| same_config_value(v, other)))
        }
        _ => old == new,
    }
}

/// Narrows a configuration number to the width configuration fields use.
#[allow(
    clippy::cast_possible_truncation,
    reason = "the f32 comparison only decides whether to keep the file's bytes"
)]
const fn as_f32(value: f64) -> f32 {
    value as f32
}

/// Writes one configuration file, changing only what `value` changed.
///
/// `existing` is the file as it is on disk, `None` when it does not exist. The
/// returned text carries the file's byte order mark when it had one.
///
/// # Errors
///
/// Returns [`ConfigError::Unparseable`] when an existing file is not valid JSON.
/// That file is never overwritten, because reading it yielded defaults and
/// writing those back would destroy whatever the user had. Returns
/// [`ConfigError::Json`] when the value cannot be serialized.
pub fn write_config<T: Serialize>(
    existing: Option<&str>,
    value: &T,
) -> Result<String, ConfigError> {
    write_config_with(existing, value, MergePolicy::Merge)
}

/// Writes one configuration file whole, so that a key `value` no longer has
/// leaves the file too.
///
/// This is for a file that *is* a map of entries, such as `hotkeys.json`, where
/// dropping a command's entry is what restores its defaults; the merge in
/// [`write_config`] would keep every entry ever written. The value keeps the
/// file's own entry order the way the type reads it, and the byte order mark
/// stays.
///
/// # Errors
///
/// Returns [`ConfigError::Unparseable`] when an existing file is not valid JSON,
/// and [`ConfigError::Json`] when the value cannot be serialized.
pub fn replace_config<T: Serialize>(
    existing: Option<&str>,
    value: &T,
) -> Result<String, ConfigError> {
    write_config_with(existing, value, MergePolicy::Replace)
}

/// How [`write_config_with`] treats the document already on disk.
#[derive(Debug, Clone, Copy)]
enum MergePolicy {
    /// Keep every unchanged node of the existing file.
    Merge,
    /// The typed value becomes the whole document.
    Replace,
}

/// Shared implementation of [`write_config`] and [`replace_config`].
fn write_config_with<T: Serialize>(
    existing: Option<&str>,
    value: &T,
    policy: MergePolicy,
) -> Result<String, ConfigError> {
    let fresh = serde_json::to_value(value)?;
    let (bom, rendered) = match existing {
        Some(text) => {
            let (bom, body) = split_bom(text);
            let old: Value = serde_json::from_str(body).map_err(|_| ConfigError::Unparseable)?;
            let document = match policy {
                MergePolicy::Merge => merge_config(old, fresh),
                MergePolicy::Replace => fresh,
            };
            (bom, serde_json::to_string_pretty(&document)?)
        }
        None => (false, serde_json::to_string_pretty(&fresh)?),
    };
    Ok(if bom {
        format!("\u{feff}{rendered}")
    } else {
        rendered
    })
}

/// Splits a leading byte order mark from a document body.
fn split_bom(text: &str) -> (bool, &str) {
    text.strip_prefix('\u{feff}')
        .map_or((false, text), |body| (true, body))
}

/// Removes a leading byte order mark, which is not part of JSON.
fn strip_bom(text: &str) -> &str {
    split_bom(text).1
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::option_if_let_else,
    reason = "tests index fixed fixtures and compare exact JSON values"
)]
mod tests {
    use super::{
        AppConfig, Bookmark, Bookmarks, ConfigError, Hotkey, Hotkeys, merge_config, parse_config,
        parse_config_or_default, render_config, replace_config, write_config,
    };

    #[test]
    fn a_byte_order_mark_is_not_json_but_is_still_read() {
        let config: AppConfig = parse_config("\u{feff}{\"vimMode\":true}").unwrap();
        assert_eq!(config.vim_mode, Some(true));
    }

    #[test]
    fn a_missing_file_reads_as_defaults() {
        let config: AppConfig = parse_config_or_default(None).unwrap();
        assert_eq!(config, AppConfig::default());
        let from_text: AppConfig = parse_config_or_default(Some("{}")).unwrap();
        assert_eq!(from_text, AppConfig::default());
    }

    #[test]
    fn merging_keeps_unknown_keys_positions_and_untouched_numbers() {
        let old: serde_json::Value =
            serde_json::from_str(r#"{"tabSize":1.0,"futureKey":{"nested":[1,2]},"vimMode":false}"#)
                .unwrap();
        let fresh = serde_json::json!({"tabSize": 1, "vimMode": true, "newKey": "x"});
        let merged = merge_config(old, fresh);
        assert_eq!(
            merged,
            serde_json::json!({"tabSize":1.0,"futureKey":{"nested":[1,2]},"vimMode":true,"newKey":"x"})
        );
        let keys: Vec<&String> = merged.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["tabSize", "futureKey", "vimMode", "newKey"]);
        // The untouched number keeps the bytes the file wrote.
        assert_eq!(
            serde_json::to_string(&merged).unwrap(),
            r#"{"tabSize":1.0,"futureKey":{"nested":[1,2]},"vimMode":true,"newKey":"x"}"#
        );
    }

    #[test]
    fn writing_a_value_nothing_changed_rewrites_nothing() {
        let observed = "{\n  \"vimMode\": true,\n  \"futureKey\": \"kept\"\n}";
        let config: AppConfig = parse_config(observed).unwrap();
        assert_eq!(write_config(Some(observed), &config).unwrap(), observed);
        assert_eq!(write_config(None, &AppConfig::default()).unwrap(), "{}");
    }

    #[test]
    fn an_unparseable_file_is_never_overwritten() {
        let error = write_config(Some("{not json"), &AppConfig::default()).unwrap_err();
        assert!(matches!(error, ConfigError::Unparseable));
        let error = replace_config(Some("{not json"), &Hotkeys::default()).unwrap_err();
        assert!(matches!(error, ConfigError::Unparseable));
    }

    #[test]
    fn a_byte_order_mark_is_written_back() {
        let text = "\u{feff}{}";
        let rendered = write_config(Some(text), &AppConfig::default()).unwrap();
        assert_eq!(rendered, text);
    }

    #[test]
    fn replacing_drops_entries_the_value_no_longer_has() {
        let existing = r#"{"app:reload":[{"modifiers":["Mod"],"key":"R"}],"app:quit":[]}"#;
        let mut hotkeys = Hotkeys::new();
        hotkeys.insert(
            "app:reload".into(),
            vec![Hotkey {
                modifiers: vec!["Mod".into()],
                key: "R".into(),
            }],
        );
        let written = replace_config(Some(existing), &hotkeys).unwrap();
        assert!(!written.contains("app:quit"));
        assert!(written.contains("app:reload"));
        // The merge write would have kept the removed entry.
        let merged = write_config(Some(existing), &hotkeys).unwrap();
        assert!(merged.contains("app:quit"));
    }

    #[test]
    fn rendering_matches_obsidians_style() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.push(Bookmark::file("A.md", None, None, 1));
        assert_eq!(
            render_config(&bookmarks).unwrap(),
            "{\n  \"items\": [\n    {\n      \"type\": \"file\",\n      \"ctime\": 1,\n      \"path\": \"A.md\"\n    }\n  ]\n}"
        );
    }
}
