//! `switcher.json`: the Quick switcher core plugin's options.
//!
//! The document follows Obsidian's sparse JSON shape: a missing key means the
//! default, and unknown keys survive in the `extra` map.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `switcher.json`: what the Quick switcher lists and creates.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherConfig {
    /// List only files that already exist, hiding unresolved link targets.
    #[serde(
        default,
        rename = "showExistingOnly",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_existing_only: Option<bool>,
    /// List non-Markdown attachments such as canvases, PDFs, images, and audio.
    #[serde(
        default,
        rename = "showAttachments",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_attachments: Option<bool>,
    /// Also list attachment types outside the common note, PDF, image, audio,
    /// and video kinds.
    #[serde(
        default,
        rename = "showAllFileTypes",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_all_file_types: Option<bool>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl SwitcherConfig {
    /// What a vault with no `switcher.json` starts with.
    ///
    /// A file that exists is taken as it stands: keys it lacks read as off,
    /// including `showAttachments`, matching Obsidian's sparse file behavior.
    #[must_use]
    pub fn defaults() -> Self {
        Self {
            show_existing_only: Some(false),
            show_attachments: Some(true),
            show_all_file_types: Some(false),
            extra: Map::new(),
        }
    }

    /// Whether unresolved link targets are hidden.
    #[must_use]
    pub fn show_existing_only(&self) -> bool {
        self.show_existing_only.unwrap_or(false)
    }

    /// Whether non-Markdown attachments are listed.
    #[must_use]
    pub fn show_attachments(&self) -> bool {
        self.show_attachments.unwrap_or(false)
    }

    /// Whether attachment types outside the common kinds are listed.
    #[must_use]
    pub fn show_all_file_types(&self) -> bool {
        self.show_all_file_types.unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::SwitcherConfig;
    use crate::settings::{parse_config, write_config};

    #[test]
    fn switcher_config_round_trips_and_keeps_unknown_keys() {
        let text = concat!(
            "{\n",
            "  \"showExistingOnly\": true,\n",
            "  \"showAttachments\": false,\n",
            "  \"showAllFileTypes\": true,\n",
            "  \"futureKey\": 7\n",
            "}"
        );
        let config: SwitcherConfig = parse_config(text).unwrap();
        assert!(config.show_existing_only());
        assert!(!config.show_attachments());
        assert!(config.show_all_file_types());
        assert_eq!(write_config(Some(text), &config).unwrap(), text);

        let defaults = SwitcherConfig::defaults();
        assert!(!defaults.show_existing_only());
        assert!(defaults.show_attachments());
        assert!(!defaults.show_all_file_types());

        let partial: SwitcherConfig = parse_config(r#"{"showExistingOnly":true}"#).unwrap();
        assert!(partial.show_existing_only());
        assert!(!partial.show_attachments());
        assert!(!partial.show_all_file_types());

        let empty = SwitcherConfig::default();
        assert_eq!(write_config(None, &empty).unwrap().trim(), "{}");
    }
}
