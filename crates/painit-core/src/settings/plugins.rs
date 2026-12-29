//! Core-plugin option files: Daily notes, Unique note creator, File recovery,
//! and Workspaces.
//!
//! Each document follows the sparse JSON shape: a missing key means the
//! default, and keys painit does not model survive in `extra`.
//!
//! The snapshot contents themselves are not in `file-recovery.json`; the app
//! keeps that history in `IndexedDB`. painit stores snapshots as JSON files under
//! `<vault>/.painit/recovery/` instead, while this module models only the
//! plugin's two options.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

/// What a daily note is named when the format is empty or absent.
pub const DAILY_NOTE_DEFAULT_FORMAT: &str = "YYYY-MM-DD";

/// What a weekly note is named when its format is empty or absent: moment's
/// `en` locale week, matching Obsidian's periodic-notes default.
pub const WEEKLY_NOTE_DEFAULT_FORMAT: &str = "gggg-[W]ww";

/// What a monthly note is named when its format is empty or absent.
pub const MONTHLY_NOTE_DEFAULT_FORMAT: &str = "YYYY-MM";

/// What a unique note is named by when the format is empty or absent.
pub const ZK_PREFIXER_DEFAULT_FORMAT: &str = "YYYYMMDDHHmm";

/// The Templates plugin's default date format.
pub const TEMPLATES_DEFAULT_DATE_FORMAT: &str = "YYYY-MM-DD";

/// The Templates plugin's default time format.
pub const TEMPLATES_DEFAULT_TIME_FORMAT: &str = "HH:mm";

/// The File recovery plugin's default snapshot interval in minutes.
pub const FILE_RECOVERY_DEFAULT_INTERVAL: i64 = 5;

/// The File recovery plugin's default history length in days.
pub const FILE_RECOVERY_DEFAULT_KEEP_DAYS: i64 = 7;

/// `daily-notes.json`: the Daily notes core plugin's options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyNotesConfig {
    /// A moment format naming the note; empty or absent means
    /// [`DAILY_NOTE_DEFAULT_FORMAT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Vault-relative folder the notes are created in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// A template applied to a note the plugin creates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Weekly periodic note options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly: Option<PeriodicNoteConfig>,
    /// Monthly periodic note options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly: Option<PeriodicNoteConfig>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// How often a periodic note repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    /// One note per day.
    Daily,
    /// One note per ISO week.
    Weekly,
    /// One note per month.
    Monthly,
}

impl Period {
    /// The noun this period uses in user-facing messages.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    /// The format a note of this period uses when none is configured.
    #[must_use]
    pub const fn default_format(self) -> &'static str {
        match self {
            Self::Daily => DAILY_NOTE_DEFAULT_FORMAT,
            Self::Weekly => WEEKLY_NOTE_DEFAULT_FORMAT,
            Self::Monthly => MONTHLY_NOTE_DEFAULT_FORMAT,
        }
    }
}

/// Weekly or monthly periodic note options inside `daily-notes.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeriodicNoteConfig {
    /// A moment format naming the note; empty or absent means the period's
    /// default format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Vault-relative folder the notes are created in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// A template applied to a note the plugin creates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PeriodicNoteConfig {
    /// The configured format, or `default` when empty or absent.
    #[must_use]
    pub fn format_or<'a>(&'a self, default: &'a str) -> &'a str {
        self.format
            .as_deref()
            .filter(|format| !format.is_empty())
            .unwrap_or(default)
    }

    /// The configured folder, empty meaning the vault root.
    #[must_use]
    pub fn folder(&self) -> &str {
        self.folder.as_deref().unwrap_or_default()
    }

    /// The configured template path, empty meaning no template.
    #[must_use]
    pub fn template(&self) -> &str {
        self.template.as_deref().unwrap_or_default()
    }
}

impl DailyNotesConfig {
    /// The configured format, or the default when empty or absent.
    #[must_use]
    pub fn format(&self) -> &str {
        self.format
            .as_deref()
            .filter(|format| !format.is_empty())
            .unwrap_or(DAILY_NOTE_DEFAULT_FORMAT)
    }

    /// The configured folder, empty meaning the vault root.
    #[must_use]
    pub fn folder(&self) -> &str {
        self.folder.as_deref().unwrap_or_default()
    }

    /// The configured template path, empty meaning no template.
    #[must_use]
    pub fn template(&self) -> &str {
        self.template.as_deref().unwrap_or_default()
    }

    /// The configured format for `period`, or its default when empty or absent.
    #[must_use]
    pub fn periodic_format(&self, period: Period) -> &str {
        match period {
            Period::Daily => self.format(),
            Period::Weekly => self
                .weekly
                .as_ref()
                .map_or(WEEKLY_NOTE_DEFAULT_FORMAT, |config| {
                    config.format_or(WEEKLY_NOTE_DEFAULT_FORMAT)
                }),
            Period::Monthly => self
                .monthly
                .as_ref()
                .map_or(MONTHLY_NOTE_DEFAULT_FORMAT, |config| {
                    config.format_or(MONTHLY_NOTE_DEFAULT_FORMAT)
                }),
        }
    }

    /// The configured folder for `period`, empty meaning the vault root.
    #[must_use]
    pub fn periodic_folder(&self, period: Period) -> &str {
        match period {
            Period::Daily => self.folder(),
            Period::Weekly => self.weekly.as_ref().map_or("", PeriodicNoteConfig::folder),
            Period::Monthly => self.monthly.as_ref().map_or("", PeriodicNoteConfig::folder),
        }
    }

    /// The configured template for `period`, empty meaning no template.
    #[must_use]
    pub fn periodic_template(&self, period: Period) -> &str {
        match period {
            Period::Daily => self.template(),
            Period::Weekly => self
                .weekly
                .as_ref()
                .map_or("", PeriodicNoteConfig::template),
            Period::Monthly => self
                .monthly
                .as_ref()
                .map_or("", PeriodicNoteConfig::template),
        }
    }
}

/// `zk-prefixer.json`: the Unique note creator core plugin's options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZkPrefixerConfig {
    /// Folder new unique notes go in; empty or absent is the vault root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Template file location as a vault path, with `.md`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// A moment format naming the note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ZkPrefixerConfig {
    /// The configured format, or the default when empty or absent.
    #[must_use]
    pub fn format(&self) -> &str {
        self.format
            .as_deref()
            .filter(|format| !format.is_empty())
            .unwrap_or(ZK_PREFIXER_DEFAULT_FORMAT)
    }

    /// The configured folder, empty meaning the vault root.
    #[must_use]
    pub fn folder(&self) -> &str {
        self.folder.as_deref().unwrap_or_default()
    }

    /// The configured template path, empty meaning no template.
    #[must_use]
    pub fn template(&self) -> &str {
        self.template.as_deref().unwrap_or_default()
    }
}

/// `templates.json`: the Templates core plugin's options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplatesConfig {
    /// Vault-relative folder holding the template notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// A moment format used for `{{date}}` and the current-date command.
    #[serde(
        default,
        rename = "dateFormat",
        skip_serializing_if = "Option::is_none"
    )]
    pub date_format: Option<String>,
    /// A moment format used for `{{time}}` and the current-time command.
    #[serde(
        default,
        rename = "timeFormat",
        skip_serializing_if = "Option::is_none"
    )]
    pub time_format: Option<String>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl TemplatesConfig {
    /// The configured template folder, empty meaning none is set.
    #[must_use]
    pub fn folder(&self) -> &str {
        self.folder.as_deref().unwrap_or_default()
    }

    /// The configured date format, or the default when empty or absent.
    #[must_use]
    pub fn date_format(&self) -> &str {
        self.date_format
            .as_deref()
            .filter(|format| !format.is_empty())
            .unwrap_or(TEMPLATES_DEFAULT_DATE_FORMAT)
    }

    /// The configured time format, or the default when empty or absent.
    #[must_use]
    pub fn time_format(&self) -> &str {
        self.time_format
            .as_deref()
            .filter(|format| !format.is_empty())
            .unwrap_or(TEMPLATES_DEFAULT_TIME_FORMAT)
    }
}

/// `file-recovery.json`: the File recovery core plugin's options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRecoveryConfig {
    /// The least minutes between two snapshots of a file.
    #[serde(
        default,
        rename = "intervalMinutes",
        skip_serializing_if = "Option::is_none"
    )]
    pub interval_minutes: Option<Number>,
    /// The days a snapshot is kept.
    #[serde(default, rename = "keepDays", skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<Number>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl FileRecoveryConfig {
    /// The snapshot interval in minutes, or the default.
    #[must_use]
    pub fn interval_minutes(&self) -> f64 {
        self.interval_minutes
            .as_ref()
            .and_then(Number::as_f64)
            .filter(|minutes| *minutes > 0.0)
            .unwrap_or(5.0)
    }

    /// The history length in days, or the default.
    #[must_use]
    pub fn keep_days(&self) -> u32 {
        self.keep_days
            .as_ref()
            .and_then(Number::as_u64)
            .and_then(|days| u32::try_from(days).ok())
            .filter(|days| *days > 0)
            .unwrap_or(7)
    }
}

/// `workspaces.json`: named workspace layouts.
///
/// Each layout is kept as raw JSON because it mirrors the workspace
/// tree, which carries more shape than painit's split-pane model needs to
/// model; painit stores its own compact layout object under the same name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspaces {
    /// Saved layouts by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workspaces: BTreeMap<String, Value>,
    /// The layout loaded last, when the file names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Workspaces {
    /// Returns the layout stored under `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.workspaces.get(name)
    }

    /// Stores `layout` under `name`, replacing an earlier one.
    pub fn insert(&mut self, name: impl Into<String>, layout: Value) {
        self.workspaces.insert(name.into(), layout);
    }

    /// Removes the layout stored under `name`.
    pub fn remove(&mut self, name: &str) -> Option<Value> {
        self.workspaces.remove(name)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DAILY_NOTE_DEFAULT_FORMAT, DailyNotesConfig, FileRecoveryConfig,
        TEMPLATES_DEFAULT_DATE_FORMAT, TEMPLATES_DEFAULT_TIME_FORMAT, TemplatesConfig, Workspaces,
        ZK_PREFIXER_DEFAULT_FORMAT, ZkPrefixerConfig,
    };
    use crate::settings::{parse_config, write_config};

    #[test]
    fn daily_notes_defaults_and_unknown_keys_round_trip() {
        let text = "{\n  \"format\": \"\",\n  \"folder\": \"Journal\",\n  \"futureKey\": true\n}";
        let config: DailyNotesConfig = parse_config(text).unwrap();
        assert_eq!(config.format(), DAILY_NOTE_DEFAULT_FORMAT);
        assert_eq!(config.folder(), "Journal");
        assert_eq!(write_config(Some(text), &config).unwrap(), text);
    }

    #[test]
    fn periodic_note_options_parse_and_fall_back_per_period() {
        use super::{Period, WEEKLY_NOTE_DEFAULT_FORMAT};

        let text = "{\n  \"weekly\": {\n    \"format\": \"YYYY-[W]ww\",\n    \"folder\": \"Weeks\",\n    \"template\": \"Templates/Week.md\",\n    \"futureKey\": 1\n  },\n  \"monthly\": {\n    \"folder\": \"Months\"\n  }\n}";
        let config: DailyNotesConfig = parse_config(text).unwrap();
        assert_eq!(config.periodic_format(Period::Weekly), "YYYY-[W]ww");
        assert_eq!(config.periodic_folder(Period::Weekly), "Weeks");
        assert_eq!(
            config.periodic_template(Period::Weekly),
            "Templates/Week.md"
        );
        assert_eq!(config.periodic_format(Period::Monthly), "YYYY-MM");
        assert_eq!(config.periodic_folder(Period::Monthly), "Months");
        assert_eq!(config.periodic_template(Period::Monthly), "");
        assert_eq!(write_config(Some(text), &config).unwrap(), text);

        let defaults = DailyNotesConfig::default();
        assert_eq!(
            defaults.periodic_format(Period::Weekly),
            WEEKLY_NOTE_DEFAULT_FORMAT
        );
        assert_eq!(defaults.periodic_folder(Period::Weekly), "");
        assert_eq!(defaults.periodic_template(Period::Weekly), "");
    }

    #[test]
    fn zk_prefixer_uses_observed_default_format() {
        let config = ZkPrefixerConfig::default();
        assert_eq!(config.format(), ZK_PREFIXER_DEFAULT_FORMAT);
        assert_eq!(config.folder(), "");
    }

    #[test]
    fn templates_config_round_trips_and_falls_back() {
        let text = "{\n  \"folder\": \"Templates\",\n  \"dateFormat\": \"DD.MM.YYYY\",\n  \"futureKey\": 1\n}";
        let config: TemplatesConfig = parse_config(text).unwrap();
        assert_eq!(config.folder(), "Templates");
        assert_eq!(config.date_format(), "DD.MM.YYYY");
        assert_eq!(config.time_format(), TEMPLATES_DEFAULT_TIME_FORMAT);
        assert_eq!(write_config(Some(text), &config).unwrap(), text);

        let defaults = TemplatesConfig::default();
        assert_eq!(defaults.folder(), "");
        assert_eq!(defaults.date_format(), TEMPLATES_DEFAULT_DATE_FORMAT);
    }

    #[test]
    fn file_recovery_reads_numbers_and_falls_back() {
        let config: FileRecoveryConfig =
            parse_config("{\"intervalMinutes\": 2.5, \"keepDays\": 30}").unwrap();
        assert!((config.interval_minutes() - 2.5).abs() < f64::EPSILON);
        assert_eq!(config.keep_days(), 30);

        let default = FileRecoveryConfig::default();
        assert!((default.interval_minutes() - 5.0).abs() < f64::EPSILON);
        assert_eq!(default.keep_days(), 7);
    }

    #[test]
    fn workspaces_keep_named_layouts() {
        let text = "{\n  \"workspaces\": {\n    \"research\": {\n      \"tabs\": []\n    }\n  },\n  \"active\": \"research\"\n}";
        let config: Workspaces = parse_config(text).unwrap();
        assert!(config.get("research").is_some());
        assert_eq!(config.active.as_deref(), Some("research"));
        assert_eq!(write_config(Some(text), &config).unwrap(), text);
    }
}
