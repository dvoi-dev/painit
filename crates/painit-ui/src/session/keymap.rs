//! Runtime keybinding overrides from enabled declarative keymap plugins.
//!
//! A keymap plugin declares Obsidian-style chords such as `<C-s>` against the
//! bindable core command ids. Those ids differ from painit's command ids, so
//! each binding is mapped to the equivalent vault command before the command
//! registry is rebuilt. Bindings apply in memory only and are never written
//! back to `hotkeys.json`.

use painit_core::settings::Hotkey;

use crate::backend::PluginKeyBinding;

/// Maps a keymap plugin command id to painit's command id.
pub(super) fn plugin_command(command: &str) -> Option<&'static str> {
    Some(match command {
        "core:open-vault" => "app:open-vault",
        "core:new-note" => "file-explorer:new-file",
        "core:save-note" => "editor:save-file",
        "core:toggle-preview" => "markdown:toggle-preview",
        "core:find" => "editor:open-search",
        "core:replace" => "editor:open-search-replace",
        "core:toggle-left-sidebar" => "app:toggle-left-sidebar",
        "core:toggle-right-sidebar" => "app:toggle-right-sidebar",
        "core:split-right" => "workspace:split-vertical",
        "core:split-down" => "workspace:split-horizontal",
        "core:close-tab" => "workspace:close",
        "core:next-tab" => "workspace:next-tab",
        "core:previous-tab" => "workspace:previous-tab",
        "core:settings" => "app:open-settings",
        "core:rename-note" => "workspace:edit-file-title",
        "core:focus-files" => "file-explorer:focus",
        "editor:save" => "editor:save-file",
        "editor:new-tab" => "workspace:new-tab",
        "editor:close-tab" => "workspace:close",
        "editor:next-tab" => "workspace:next-tab",
        "editor:previous-tab" => "workspace:previous-tab",
        "editor:find" => "editor:open-search",
        "editor:replace" => "editor:open-search-replace",
        "editor:toggle-preview" => "markdown:toggle-preview",
        "workspace:new-tab" => "workspace:new-tab",
        "workspace:close-tab" => "workspace:close",
        "workspace:next-tab" => "workspace:next-tab",
        "workspace:previous-tab" => "workspace:previous-tab",
        _ => return None,
    })
}

/// Converts a plugin chord such as `<C-S-z>` into a [`Hotkey`].
pub(super) fn plugin_chord(chord: &str) -> Option<Hotkey> {
    let inner = chord
        .trim()
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or(chord.trim());
    if inner.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = inner.split('-').collect();
    let key = parts.pop()?;
    let mut modifiers = Vec::new();
    for part in parts {
        let modifier = match part.to_ascii_lowercase().as_str() {
            "c" | "ctrl" | "control" | "mod" => "Mod",
            "s" | "shift" => "Shift",
            "a" | "alt" | "option" => "Alt",
            "m" | "meta" | "cmd" | "command" | "super" => "Meta",
            _ => return None,
        };
        if modifiers.iter().any(|existing| existing == modifier) {
            continue;
        }
        modifiers.push(modifier.to_owned());
    }
    Some(Hotkey {
        modifiers,
        key: plugin_key_name(key)?,
    })
}

/// Converts a plugin key name into the `KeyboardEvent.key` spelling used by
/// `hotkeys.json`.
fn plugin_key_name(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    let name = match lower.as_str() {
        "left" | "arrowleft" => "ArrowLeft".to_owned(),
        "right" | "arrowright" => "ArrowRight".to_owned(),
        "up" | "arrowup" => "ArrowUp".to_owned(),
        "down" | "arrowdown" => "ArrowDown".to_owned(),
        "enter" | "return" => "Enter".to_owned(),
        "escape" | "esc" => "Escape".to_owned(),
        "tab" => "Tab".to_owned(),
        "backspace" => "Backspace".to_owned(),
        "delete" | "del" => "Delete".to_owned(),
        "home" => "Home".to_owned(),
        "end" => "End".to_owned(),
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        "insert" | "ins" => "Insert".to_owned(),
        "space" | "spacebar" => " ".to_owned(),
        _ if lower.strip_prefix('f').is_some_and(|digits| {
            !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
        }) =>
        {
            lower.to_ascii_uppercase()
        }
        _ if key.chars().count() == 1 => key.to_ascii_uppercase(),
        _ => return None,
    };
    Some(name)
}

/// Maps one plugin binding to a painit command id and its parsed hotkeys.
///
/// Unknown command ids and malformed chords are skipped.
pub(super) fn plugin_binding(binding: &PluginKeyBinding) -> Option<(String, Vec<Hotkey>)> {
    let command = plugin_command(&binding.command)?;
    let hotkeys: Vec<Hotkey> = binding
        .keys
        .iter()
        .filter_map(|key| plugin_chord(key))
        .collect();
    if hotkeys.is_empty() {
        return None;
    }
    Some((command.to_owned(), hotkeys))
}

/// Converts every binding of one keymap plugin into registry overrides.
///
/// A command named by several bindings gets all of their keys in order.
pub(super) fn plugin_bindings(bindings: &[PluginKeyBinding]) -> Vec<(String, Vec<Hotkey>)> {
    let mut overrides: Vec<(String, Vec<Hotkey>)> = Vec::new();
    for binding in bindings {
        let Some((command, keys)) = plugin_binding(binding) else {
            continue;
        };
        if let Some((_, existing)) = overrides
            .iter_mut()
            .find(|(existing, _)| existing == &command)
        {
            existing.extend(keys);
        } else {
            overrides.push((command, keys));
        }
    }
    overrides
}

#[cfg(test)]
mod tests {
    use super::{plugin_binding, plugin_bindings, plugin_chord, plugin_command};
    use crate::backend::PluginKeyBinding;

    #[test]
    fn plugin_chords_parse_modifiers_and_arrow_keys() {
        let save = plugin_chord("<C-s>").expect("save chord");
        assert_eq!(save.modifiers, ["Mod"]);
        assert_eq!(save.key, "S");

        let shift = plugin_chord("<C-S-z>").expect("shift chord");
        assert_eq!(shift.modifiers, ["Mod", "Shift"]);
        assert_eq!(shift.key, "Z");

        let arrow = plugin_chord("<A-Left>").expect("arrow chord");
        assert_eq!(arrow.modifiers, ["Alt"]);
        assert_eq!(arrow.key, "ArrowLeft");

        assert!(plugin_chord("<C-Unknown>").is_none());
    }

    #[test]
    fn plugin_commands_map_to_vault_command_ids() {
        assert_eq!(plugin_command("editor:save"), Some("editor:save-file"));
        assert_eq!(
            plugin_command("core:new-note"),
            Some("file-explorer:new-file")
        );
        assert_eq!(
            plugin_command("workspace:new-tab"),
            Some("workspace:new-tab")
        );
        assert_eq!(plugin_command("plugin:custom"), None);
    }

    #[test]
    fn plugin_bindings_merge_keys_for_one_command() {
        let bindings = vec![
            PluginKeyBinding {
                command: "editor:save".to_owned(),
                keys: vec!["<C-s>".to_owned(), "<C-S-s>".to_owned()],
            },
            PluginKeyBinding {
                command: "plugin:custom".to_owned(),
                keys: vec!["<C-k>".to_owned()],
            },
        ];
        let overrides = plugin_bindings(&bindings);
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].0, "editor:save-file");
        assert_eq!(overrides[0].1.len(), 2);
        assert_eq!(overrides[0].1[0].key, "S");
        assert!(plugin_binding(&bindings[1]).is_none());
    }
}
