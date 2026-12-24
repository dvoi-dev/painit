//! `types.json`: property names mapped to Obsidian property types.
//!
//! The document follows Obsidian's shape: a `types` object maps each property
//! name to a registered type name, and unknown top-level keys survive in
//! `extra`. The map keeps insertion order because Obsidian writes the file
//! that way, seeded with `aliases`, `cssclasses`, and `tags` before any key
//! the user assigns.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The type names Obsidian registers and `types.json` can carry.
pub const PROPERTY_TYPES: &[&str] = &[
    "text",
    "multitext",
    "number",
    "checkbox",
    "date",
    "datetime",
    "tags",
    "aliases",
    "file",
    "folder",
    "property",
];

/// `types.json`: property name to Obsidian type name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypesConfig {
    /// Property name to type name, in the file's order.
    #[serde(default)]
    pub types: IndexMap<String, String>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl TypesConfig {
    /// The entries Obsidian adds to `types.json` whenever it writes the file
    /// and finds them missing.
    pub const DEFAULTS: [(&'static str, &'static str); 3] = [
        ("aliases", "aliases"),
        ("cssclasses", "multitext"),
        ("tags", "tags"),
    ];

    /// The registered type for `key`, or `None` when the key is absent or its
    /// type name is unknown.
    #[must_use]
    pub fn property_type(&self, key: &str) -> Option<&str> {
        self.types
            .get(key)
            .map(String::as_str)
            .filter(|name| PROPERTY_TYPES.contains(name))
    }

    /// Appends the missing built-in entries in Obsidian's order.
    pub fn seed_defaults(&mut self) {
        for (key, kind) in Self::DEFAULTS {
            if !self.types.contains_key(key) {
                self.types.insert(key.to_owned(), kind.to_owned());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TypesConfig;
    use crate::settings::{parse_config, write_config};

    #[test]
    fn types_config_round_trips_and_keeps_unknown_keys() {
        let text = concat!(
            "{\n",
            "  \"types\": {\n",
            "    \"status\": \"date\",\n",
            "    \"aliases\": \"aliases\",\n",
            "    \"cssclasses\": \"multitext\",\n",
            "    \"tags\": \"tags\",\n",
            "    \"draft\": \"checkbox\"\n",
            "  },\n",
            "  \"futureKey\": true\n",
            "}"
        );
        let config: TypesConfig = parse_config(text).unwrap();
        assert_eq!(config.property_type("status"), Some("date"));
        assert_eq!(config.property_type("draft"), Some("checkbox"));
        assert_eq!(config.property_type("missing"), None);
        assert_eq!(config.property_type("futureKey"), None);
        assert_eq!(write_config(Some(text), &config).unwrap(), text);

        let mut unknown = config.clone();
        unknown
            .types
            .insert("weird".to_owned(), "rainbow".to_owned());
        assert_eq!(unknown.property_type("weird"), None);
    }

    #[test]
    fn seeding_adds_missing_defaults_in_obsidian_order() {
        let mut config = TypesConfig::default();
        config.types.insert("status".to_owned(), "date".to_owned());
        config.seed_defaults();
        config
            .types
            .insert("draft".to_owned(), "checkbox".to_owned());
        assert_eq!(
            config.types.keys().map(String::as_str).collect::<Vec<_>>(),
            ["status", "aliases", "cssclasses", "tags", "draft"]
        );
        let again = config.clone();
        config.seed_defaults();
        assert_eq!(config, again);
    }
}
