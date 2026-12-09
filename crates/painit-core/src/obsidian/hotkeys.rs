// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! `hotkeys.json`: the user's key binding overrides.
//!
//! The file maps a command id to the bindings the user assigned. An empty list
//! unbinds the command. Entry order is the order the bindings were made, so it
//! is kept in an [`IndexMap`]; sorting would rewrite the whole file the first
//! time painit saved it.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// One binding in `hotkeys.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    /// Any of `Mod`, `Ctrl`, `Meta`, `Shift`, or `Alt`.
    pub modifiers: Vec<String>,
    /// A `KeyboardEvent.key` name such as `P`, `Enter`, or `ArrowLeft`.
    pub key: String,
}

/// `hotkeys.json`: command id to its user overrides.
///
/// An empty list unbinds the command. Insertion order is kept, because Obsidian
/// writes the file in the order the bindings were made.
pub type Hotkeys = IndexMap<String, Vec<Hotkey>>;

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    clippy::assert_is_empty,
    reason = "tests index fixed hotkey fixtures and show the empty binding explicitly"
)]
mod tests {
    use super::Hotkeys;
    use crate::obsidian::parse_config;

    #[test]
    fn hotkeys_read_bindings_and_keep_entry_order() {
        let text = r#"{"editor:toggle-bold":[{"modifiers":["Mod"],"key":"B"}],"app:reload":[],"workspace:split": [{"modifiers":["Mod","Shift"],"key":"ArrowLeft"}]}"#;
        let hotkeys: Hotkeys = parse_config(text).unwrap();
        assert_eq!(hotkeys["editor:toggle-bold"][0].key, "B");
        assert_eq!(hotkeys["editor:toggle-bold"][0].modifiers, ["Mod"]);
        assert!(hotkeys["app:reload"].is_empty());
        assert_eq!(
            hotkeys.keys().map(String::as_str).collect::<Vec<_>>(),
            ["editor:toggle-bold", "app:reload", "workspace:split"]
        );
    }

    #[test]
    fn an_empty_file_is_an_empty_map() {
        let hotkeys: Hotkeys = parse_config("{}").unwrap();
        assert!(hotkeys.is_empty());
    }
}
