//! `command-palette.json`: the Command palette core plugin's options.
//!
//! The document follows the sparse JSON shape: a missing key means the
//! default, and unknown keys survive in the `extra` map.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `command-palette.json`: command ids pinned to the top of the palette.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandPaletteConfig {
    /// Pinned command ids, in the order the palette lists them.
    ///
    /// Always serialized, even when empty: a merged write keeps a key the
    /// fresh value omits, so clearing the list has to write `"pinned": []`.
    #[serde(default)]
    pub pinned: Vec<String>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl CommandPaletteConfig {
    /// Whether `id` is pinned.
    #[must_use]
    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|pinned| pinned == id)
    }
}

#[cfg(test)]
mod tests {
    use super::CommandPaletteConfig;
    use crate::settings::{parse_config, write_config};

    #[test]
    fn probe_unpin_last() {
        let disk = r#"{"pinned":["a"]}"#;
        let mut config: CommandPaletteConfig = parse_config(disk).unwrap();
        config.pinned.clear();
        let out = write_config(Some(disk), &config).unwrap();
        let back: CommandPaletteConfig = parse_config(&out).unwrap();
        assert!(back.pinned.is_empty(), "{out}");
    }

    #[test]
    fn command_palette_config_round_trips_and_keeps_unknown_keys() {
        let text = concat!(
            "{\n",
            "  \"pinned\": [\n",
            "    \"editor:save-file\",\n",
            "    \"workspace:close\"\n",
            "  ],\n",
            "  \"futureKey\": true\n",
            "}"
        );
        let config: CommandPaletteConfig = parse_config(text).unwrap();
        assert_eq!(config.pinned, ["editor:save-file", "workspace:close"]);
        assert!(config.is_pinned("editor:save-file"));
        assert!(!config.is_pinned("workspace:new-tab"));
        assert_eq!(write_config(Some(text), &config).unwrap(), text);

        let defaults = CommandPaletteConfig::default();
        assert_eq!(defaults.pinned.len(), 0);
        assert_eq!(
            write_config(None, &defaults).unwrap().trim(),
            "{\n  \"pinned\": []\n}"
        );
    }
}
