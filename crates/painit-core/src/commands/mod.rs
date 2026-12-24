// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Command ids, names, and default hotkeys, mirroring Obsidian's command
//! registry.
//!
//! Ids are the exact strings a vault's `.painit/hotkeys.json` uses, so a
//! binding map written by an existing vault applies unchanged; names are the
//! strings the command palette shows. Templated ids (`workspace:goto-tab-<n>`,
//! `editor:set-heading-<n>`, `editor:focus-<dir>`, `editor:table-<action>`) are
//! expanded in the data files.
//!
//! [`CommandRegistry::with_known_ids`] seeds every known command with its
//! default bindings, and [`CommandRegistry::apply_overrides`] folds in the
//! user's [`Hotkeys`]. [`CommandRegistry::to_hotkeys`] renders that state back
//! into the [`Hotkeys`] shape written to `.painit/hotkeys.json`.

use std::collections::{BTreeMap, HashMap};

use crate::settings::{CORE_PLUGINS, Hotkey, Hotkeys};

/// Every known command id, one per line, `#` comments allowed.
pub const COMMAND_IDS: &str = include_str!("data/commands.txt");

/// `id<TAB>name` per line in Obsidian's registration order.
pub const COMMAND_NAMES: &str = include_str!("data/names.txt");

/// Default bindings observed in Obsidian 1.14.4.
///
/// `Mod` is Ctrl on Windows and Linux and Cmd on macOS; macOS-only alternates
/// are omitted here.
#[must_use]
pub fn default_hotkeys() -> BTreeMap<&'static str, Vec<Hotkey>> {
    let mut map: BTreeMap<&'static str, Vec<Hotkey>> = BTreeMap::new();
    let mut bind = |id: &'static str, modifiers: &[&str], key: &str| {
        map.entry(id).or_default().push(hotkey(modifiers, key));
    };
    bind("command-palette:open", &["Mod"], "P");
    bind("switcher:open", &["Mod"], "O");
    bind("switcher:open", &["Mod"], "K");
    bind("global-search:open", &["Mod", "Shift"], "F");
    bind("graph:open", &["Mod"], "G");
    bind("file-explorer:new-file", &["Mod"], "N");
    bind("file-explorer:new-file-in-new-pane", &["Mod", "Shift"], "N");
    bind("editor:save-file", &["Mod"], "S");
    bind("editor:open-search", &["Mod"], "F");
    bind("editor:open-search-replace", &["Mod"], "H");
    bind("editor:insert-link", &["Mod"], "K");
    bind("editor:toggle-bold", &["Mod"], "B");
    bind("editor:toggle-italics", &["Mod"], "I");
    bind("editor:toggle-comments", &["Mod"], "/");
    // Obsidian registers this one with a lowercase key.
    bind("editor:toggle-checklist-status", &["Mod"], "l");
    bind("editor:delete-paragraph", &["Mod"], "D");
    bind("editor:follow-link", &["Alt"], "Enter");
    bind("editor:open-link-in-new-leaf", &["Mod"], "Enter");
    bind("editor:open-link-in-new-split", &["Mod", "Alt"], "Enter");
    bind(
        "editor:open-link-in-new-window",
        &["Mod", "Alt", "Shift"],
        "Enter",
    );
    bind("markdown:toggle-preview", &["Mod"], "E");
    bind("markdown:add-metadata-property", &["Mod"], ";");
    bind("workspace:new-tab", &["Mod"], "T");
    bind("workspace:close", &["Mod"], "W");
    bind("workspace:close-window", &["Mod", "Shift"], "W");
    bind("workspace:next-tab", &["Ctrl"], "Tab");
    bind("workspace:next-tab", &["Ctrl"], "PageDown");
    bind("workspace:previous-tab", &["Ctrl", "Shift"], "Tab");
    bind("workspace:previous-tab", &["Ctrl"], "PageUp");
    bind("workspace:goto-tab-1", &["Mod"], "1");
    bind("workspace:goto-tab-2", &["Mod"], "2");
    bind("workspace:goto-tab-3", &["Mod"], "3");
    bind("workspace:goto-tab-4", &["Mod"], "4");
    bind("workspace:goto-tab-5", &["Mod"], "5");
    bind("workspace:goto-tab-6", &["Mod"], "6");
    bind("workspace:goto-tab-7", &["Mod"], "7");
    bind("workspace:goto-tab-8", &["Mod"], "8");
    bind("workspace:goto-last-tab", &["Mod"], "9");
    bind("workspace:undo-close-pane", &["Mod", "Shift"], "T");
    bind("workspace:edit-file-title", &[], "F2");
    bind("app:go-back", &["Mod", "Alt"], "ArrowLeft");
    bind("app:go-forward", &["Mod", "Alt"], "ArrowRight");
    bind("app:open-vault", &["Mod", "Shift"], "O");
    bind("app:toggle-left-sidebar", &["Mod"], "B");
    bind("app:toggle-right-sidebar", &["Ctrl", "Alt"], "B");
    bind("app:open-settings", &["Mod"], ",");
    bind("app:open-help", &[], "F1");
    bind("workspace:split-vertical", &["Ctrl"], "\\");
    bind("workspace:split-horizontal", &["Ctrl", "Shift"], "\\");
    bind("painit:toggle-focus-mode", &["Ctrl", "Alt"], "F");
    bind("painit:toggle-typewriter-mode", &["Ctrl", "Alt"], "T");
    bind("painit:toggle-plugins", &["Mod", "Shift"], "P");
    map
}

/// Builds one [`Hotkey`] from its modifier names and key name.
fn hotkey(modifiers: &[&str], key: &str) -> Hotkey {
    Hotkey {
        modifiers: modifiers.iter().map(|m| (*m).to_owned()).collect(),
        key: key.to_owned(),
    }
}

/// A registered command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Stable command id, as it appears in `hotkeys.json`.
    pub id: String,
    /// The palette name; the id itself when Obsidian does not register the
    /// command on desktop.
    pub name: String,
    /// Effective bindings: the user's `hotkeys.json` entry when present (an
    /// empty list unbinds), else the defaults.
    pub hotkeys: Vec<Hotkey>,
    /// The bindings observed in Obsidian 1.14.4.
    pub default_hotkeys: Vec<Hotkey>,
    /// `hotkeys.json` has an entry for this command.
    pub custom: bool,
}

impl Command {
    /// Returns whether the command has an observed desktop name.
    #[must_use]
    pub fn is_named(&self) -> bool {
        self.name != self.id
    }
}

/// Registry in registration order, indexed by id.
#[derive(Debug, Default)]
pub struct CommandRegistry {
    commands: Vec<Command>,
    index: HashMap<String, usize>,
    /// Ids from `hotkeys.json`, in the order the file listed them, so saving
    /// the file again preserves that order.
    override_order: Vec<String>,
}

impl CommandRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Seeds the registry with every known id in Obsidian's registration order
    /// (named commands first, the rest after them), with default hotkeys.
    #[must_use]
    pub fn with_known_ids() -> Self {
        let defaults = default_hotkeys();
        let names = known_names();
        let mut registry = Self::new();
        for &(id, name) in &names {
            let hotkeys = defaults.get(id).cloned().unwrap_or_default();
            registry.register(Command {
                id: id.to_owned(),
                name: name.to_owned(),
                hotkeys: hotkeys.clone(),
                default_hotkeys: hotkeys,
                custom: false,
            });
        }
        for id in known_ids() {
            if !names.iter().any(|(named, _)| *named == id) {
                let hotkeys = defaults.get(id).cloned().unwrap_or_default();
                registry.register(Command {
                    id: id.to_owned(),
                    name: id.to_owned(),
                    hotkeys: hotkeys.clone(),
                    default_hotkeys: hotkeys,
                    custom: false,
                });
            }
        }
        registry
    }

    /// Seeds the registry and then applies `.painit/hotkeys.json`.
    #[must_use]
    pub fn with_overrides(overrides: &Hotkeys) -> Self {
        let mut registry = Self::with_known_ids();
        registry.apply_overrides(overrides);
        registry
    }

    /// Applies `.painit/hotkeys.json`: each listed command takes the listed
    /// bindings, and an empty list unbinds it.
    ///
    /// Unknown ids are registered unnamed so their bindings still show in the
    /// Hotkeys tab.
    pub fn apply_overrides(&mut self, overrides: &Hotkeys) {
        self.override_order.clear();
        self.override_order.extend(overrides.keys().cloned());
        for (id, keys) in overrides {
            match self.index.get(id).copied() {
                Some(ix) => {
                    if let Some(command) = self.commands.get_mut(ix) {
                        command.hotkeys.clone_from(keys);
                        command.custom = true;
                    }
                }
                None => self.register(Command {
                    id: id.clone(),
                    name: id.clone(),
                    hotkeys: keys.clone(),
                    default_hotkeys: Vec::new(),
                    custom: true,
                }),
            }
        }
    }

    /// Applies keybindings declared by enabled keymap plugins.
    ///
    /// Plugin bindings replace the command's current keys in memory but are
    /// not marked as user overrides, so they are not written back to
    /// `hotkeys.json`. Unknown command ids are ignored.
    pub fn apply_plugin_bindings(
        &mut self,
        bindings: impl IntoIterator<Item = (String, Vec<Hotkey>)>,
    ) {
        for (id, keys) in bindings {
            if let Some(index) = self.index.get(&id).copied()
                && let Some(command) = self.commands.get_mut(index)
            {
                command.hotkeys = keys;
            }
        }
    }

    /// Renders the commands that came from `hotkeys.json` back into the
    /// [`Hotkeys`] shape the file uses.
    ///
    /// Entries keep the order the file listed them; commands that still use
    /// their defaults are omitted.
    #[must_use]
    pub fn to_hotkeys(&self) -> Hotkeys {
        let mut overrides = Hotkeys::new();
        for id in &self.override_order {
            if let Some(command) = self.get(id) {
                overrides.insert(command.id.clone(), command.hotkeys.clone());
            }
        }
        // Commands registered as custom without coming from a file keep their
        // place after the file's entries.
        for command in self.commands.iter().filter(|command| command.custom) {
            if !overrides.contains_key(&command.id) {
                overrides.insert(command.id.clone(), command.hotkeys.clone());
            }
        }
        overrides
    }

    /// Drops every command that belongs to a core plugin `enabled` says is
    /// off, so the palette does not list it and no key is bound to it.
    ///
    /// Turning a plugin off in Obsidian takes its commands with it; this is
    /// how the same toggle reaches the palette and the hotkeys at once.
    pub fn retain_enabled(&mut self, enabled: impl Fn(&str) -> bool) {
        self.commands
            .retain(|command| plugin_of(&command.id).is_none_or(&enabled));
        self.index = self
            .commands
            .iter()
            .enumerate()
            .map(|(ix, command)| (command.id.clone(), ix))
            .collect();
        self.override_order.retain(|id| self.index.contains_key(id));
    }

    /// Registers a command, replacing any earlier registration with its id.
    pub fn register(&mut self, command: Command) {
        if let Some(ix) = self.index.get(&command.id).copied() {
            if let Some(existing) = self.commands.get_mut(ix) {
                *existing = command;
            }
            return;
        }
        self.index.insert(command.id.clone(), self.commands.len());
        self.commands.push(command);
    }

    /// Returns the command registered under `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Command> {
        let ix = self.index.get(id).copied()?;
        self.commands.get(ix)
    }

    /// Returns every command in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &Command> {
        self.commands.iter()
    }

    /// Returns commands with an observed desktop name, in registration order.
    pub fn named(&self) -> impl Iterator<Item = &Command> {
        self.commands.iter().filter(|command| command.is_named())
    }

    /// Returns how many commands the registry holds.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.commands.len()
    }

    /// Returns whether the registry holds no commands.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// Returns the known ids with templated suffixes expanded.
#[must_use]
pub fn known_ids() -> Vec<&'static str> {
    COMMAND_IDS
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

/// Returns the observed `(id, name)` pairs in registration order.
#[must_use]
pub fn known_names() -> Vec<(&'static str, &'static str)> {
    COMMAND_NAMES
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .map(|(id, name)| (id.trim(), name.trim()))
        .collect()
}

/// Returns the label Obsidian shows for a binding, e.g. `Ctrl + Shift + F` or
/// `Ctrl + Alt + ←`. `Mod` is Ctrl everywhere but macOS.
#[must_use]
pub fn hotkey_label(hotkey: &Hotkey) -> String {
    let mut parts: Vec<String> = hotkey
        .modifiers
        .iter()
        .map(|modifier| match modifier.as_str() {
            "Mod" => platform_modifier_label().to_owned(),
            "Meta" => platform_meta_label().to_owned(),
            other => other.to_owned(),
        })
        .collect();
    parts.push(match hotkey.key.as_str() {
        "ArrowLeft" => "←".to_owned(),
        "ArrowRight" => "→".to_owned(),
        "ArrowUp" => "↑".to_owned(),
        "ArrowDown" => "↓".to_owned(),
        " " => "Space".to_owned(),
        key if key.chars().count() == 1 => key.to_uppercase(),
        key => key.to_owned(),
    });
    parts.join(" + ")
}

/// Returns the GPUI keystroke string for a binding (`ctrl-shift-f`,
/// `ctrl-alt-left`), or `None` for a key GPUI cannot name.
#[must_use]
pub fn keystroke(hotkey: &Hotkey) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for modifier in &hotkey.modifiers {
        parts.push(
            match modifier.as_str() {
                "Mod" => platform_modifier_keystroke(),
                "Ctrl" => "ctrl",
                "Shift" => "shift",
                "Alt" => "alt",
                "Meta" => "cmd",
                _ => return None,
            }
            .to_owned(),
        );
    }
    parts.push(keystroke_key(&hotkey.key)?);
    Some(parts.join("-"))
}

/// Returns the GPUI name for a `KeyboardEvent.key` value.
fn keystroke_key(key: &str) -> Option<String> {
    let name = match key {
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        "Enter" => "enter",
        "Escape" => "escape",
        "Tab" => "tab",
        "Backspace" => "backspace",
        "Delete" => "delete",
        "Home" => "home",
        "End" => "end",
        "PageUp" => "pageup",
        "PageDown" => "pagedown",
        "Insert" => "insert",
        " " => "space",
        _ if is_function_key(key) => return Some(key.to_lowercase()),
        _ if key.chars().count() == 1 => return Some(key.to_lowercase()),
        _ => return None,
    };
    Some(name.to_owned())
}

/// Returns whether `key` is a function key such as `F1` or `F12`.
fn is_function_key(key: &str) -> bool {
    key.strip_prefix('F')
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
}

/// The label for `Mod` on this platform.
const fn platform_modifier_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

/// The label for `Meta` on this platform.
const fn platform_meta_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Win"
    }
}

/// The GPUI keystroke name for `Mod` on this platform.
const fn platform_modifier_keystroke() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

/// The core plugin a command id belongs to, if any.
///
/// An id's prefix is its plugin's own id almost everywhere (`graph:open` is the
/// Graph view plugin's), so the prefix is what this looks up in
/// [`CORE_PLUGINS`]. The exceptions are the two prefixes Obsidian spells
/// differently from the plugin, and the ids that belong to the app rather than
/// to a plugin (`app:`, `editor:`, `workspace:`, `markdown:` and the rest),
/// which answer `None` and are never taken away.
#[must_use]
pub fn plugin_of(id: &str) -> Option<&'static str> {
    // Obsidian's oldest core plugins register ids with no prefix at all. There
    // are seven of them and they are named here, because nothing in the id
    // says which plugin it came from.
    let unprefixed = match id {
        "daily-notes" => Some("daily-notes"),
        "insert-template" | "insert-current-date" | "insert-current-time" => Some("templates"),
        "zk-prefixer" | "insert-unique-link" => Some("zk-prefixer"),
        "random-note" => Some("random-note"),
        _ => None,
    };
    if let Some(plugin) = unprefixed {
        return Some(plugin);
    }
    let prefix = id.split_once(':')?.0;
    // `outgoing-links:open` is the `outgoing-link` plugin's.
    let prefix = match prefix {
        "outgoing-links" => "outgoing-link",
        other => other,
    };
    CORE_PLUGINS
        .iter()
        .find(|plugin| plugin.id == prefix)
        .map(|plugin| plugin.id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{
        CommandRegistry, default_hotkeys, hotkey_label, keystroke, known_ids, known_names,
        plugin_of,
    };
    use crate::settings::{Hotkey, Hotkeys};

    fn key(modifiers: &[&str], key: &str) -> Hotkey {
        Hotkey {
            modifiers: modifiers.iter().map(|m| (*m).to_owned()).collect(),
            key: key.to_owned(),
        }
    }

    #[test]
    fn ids_are_unique_and_well_formed() {
        let ids = known_ids();
        assert!(
            ids.len() >= 190,
            "expected the full inventory, got {}",
            ids.len()
        );
        let set: HashSet<_> = ids.iter().collect();
        assert_eq!(set.len(), ids.len(), "duplicate command id");
        for id in &ids {
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == ':'),
                "{id}"
            );
        }
    }

    #[test]
    fn names_cover_registered_desktop_commands() {
        let ids: HashSet<_> = known_ids().into_iter().collect();
        let names = known_names();
        assert!(names.len() >= 220, "got {}", names.len());
        for (id, name) in &names {
            assert!(ids.contains(id), "{id} named but not in commands.txt");
            assert_ne!(*name, "");
        }
        let registry = CommandRegistry::with_known_ids();
        assert_eq!(
            registry
                .get("command-palette:open")
                .expect("the command palette command")
                .name,
            "Command palette: Open command palette"
        );
        assert_eq!(
            registry.get("app:go-back").expect("the back command").name,
            "Navigate back"
        );
        // Not registered on desktop: kept, but unnamed.
        assert!(
            !registry
                .get("editor:undo")
                .expect("the undo command")
                .is_named()
        );
        // Registration order starts with the editor's file commands.
        assert_eq!(
            registry.iter().next().expect("at least one command").id,
            "editor:save-file"
        );
        assert_eq!(registry.named().count(), names.len());
    }

    #[test]
    fn default_hotkeys_target_known_ids() {
        let ids: HashSet<_> = known_ids().into_iter().collect();
        for id in default_hotkeys().keys() {
            assert!(ids.contains(id), "{id} not in commands.txt");
        }
        let registry = CommandRegistry::with_known_ids();
        assert_eq!(
            registry
                .get("command-palette:open")
                .expect("the command palette command")
                .hotkeys
                .first()
                .expect("a default binding")
                .key,
            "P"
        );
        assert_eq!(
            registry
                .get("app:reload")
                .expect("the reload command")
                .hotkeys,
            Vec::<Hotkey>::new()
        );
        assert_eq!(
            registry
                .get("workspace:next-tab")
                .expect("the next-tab command")
                .hotkeys
                .len(),
            2
        );
    }

    #[test]
    fn workspace_shell_shortcuts_are_default_bindings() {
        let defaults = default_hotkeys();
        let bindings = |id: &str| defaults.get(id).cloned().unwrap_or_default();
        assert_eq!(
            bindings("app:toggle-left-sidebar"),
            vec![key(&["Mod"], "B")]
        );
        assert_eq!(
            bindings("app:toggle-right-sidebar"),
            vec![key(&["Ctrl", "Alt"], "B")]
        );
        assert_eq!(
            bindings("workspace:split-vertical"),
            vec![key(&["Ctrl"], "\\")]
        );
        assert_eq!(
            bindings("workspace:split-horizontal"),
            vec![key(&["Ctrl", "Shift"], "\\")]
        );
        assert_eq!(
            bindings("workspace:close-window"),
            vec![key(&["Mod", "Shift"], "W")]
        );
        assert_eq!(
            bindings("app:open-vault"),
            vec![key(&["Mod", "Shift"], "O")]
        );
        assert_eq!(
            bindings("painit:toggle-focus-mode"),
            vec![key(&["Ctrl", "Alt"], "F")]
        );
        assert_eq!(
            bindings("painit:toggle-typewriter-mode"),
            vec![key(&["Ctrl", "Alt"], "T")]
        );
        assert_eq!(
            bindings("painit:toggle-plugins"),
            vec![key(&["Mod", "Shift"], "P")]
        );
        assert_eq!(
            bindings("switcher:open"),
            vec![key(&["Mod"], "O"), key(&["Mod"], "K")]
        );
    }

    #[test]
    fn git_commands_belong_to_the_default_core_plugin() {
        assert_eq!(plugin_of("git:open"), Some("git"));
        assert_eq!(plugin_of("git:show-file-history"), Some("git"));
        let registry = CommandRegistry::with_known_ids();
        assert_eq!(
            registry
                .get("git:open")
                .expect("the Git manager command")
                .name,
            "Git: Open Git manager"
        );
        let mut disabled = CommandRegistry::with_known_ids();
        disabled.retain_enabled(|plugin| plugin != "git");
        assert!(disabled.get("git:open").is_none());
        assert!(disabled.get("git:show-file-history").is_none());
    }

    #[test]
    fn overrides_replace_unbind_and_round_trip() {
        let mut registry = CommandRegistry::with_known_ids();
        let text = r#"{"editor:toggle-bold":[{"modifiers":["Mod","Shift"],"key":"B"}],"app:go-back":[],"my-plugin:thing":[{"modifiers":["Alt"],"key":"X"}]}"#;
        let overrides: Hotkeys = serde_json::from_str(text).expect("valid hotkeys fixture");
        registry.apply_overrides(&overrides);

        let bold = registry
            .get("editor:toggle-bold")
            .expect("the bold command");
        assert!(bold.custom);
        assert_eq!(
            bold.hotkeys.first().expect("the custom binding").modifiers,
            ["Mod", "Shift"]
        );
        assert_eq!(
            bold.default_hotkeys
                .first()
                .expect("the default binding")
                .modifiers,
            ["Mod"]
        );

        let back = registry.get("app:go-back").expect("the back command");
        assert!(back.custom);
        assert_eq!(back.hotkeys, Vec::<Hotkey>::new());
        assert_ne!(back.default_hotkeys, Vec::<Hotkey>::new());

        let extra = registry
            .get("my-plugin:thing")
            .expect("an unknown id is kept");
        assert!(extra.custom);
        assert!(!extra.is_named());

        assert!(
            !registry
                .get("editor:toggle-italics")
                .expect("the italics command")
                .custom
        );

        // Rendering the registry back yields exactly the entries the file had,
        // so saving `.painit/hotkeys.json` does not invent new bindings.
        let rendered = registry.to_hotkeys();
        assert_eq!(
            rendered.keys().map(String::as_str).collect::<Vec<_>>(),
            overrides.keys().map(String::as_str).collect::<Vec<_>>()
        );
        assert_eq!(rendered, overrides);
    }

    #[test]
    fn with_overrides_seeds_defaults_before_applying_the_file() {
        let mut overrides = Hotkeys::new();
        overrides.insert(
            "editor:save-file".to_owned(),
            vec![key(&["Mod", "Shift"], "S")],
        );
        let registry = CommandRegistry::with_overrides(&overrides);
        let save = registry.get("editor:save-file").expect("the save command");
        assert_eq!(
            save.hotkeys,
            vec![key(&["Mod", "Shift"], "S")],
            "the file binding wins"
        );
        assert_eq!(
            save.default_hotkeys,
            vec![key(&["Mod"], "S")],
            "the defaults are retained"
        );
        assert_eq!(registry.len(), CommandRegistry::with_known_ids().len());
    }

    #[test]
    fn labels_and_keystrokes() {
        // `Mod` is Obsidian's platform modifier: Cmd on macOS, Ctrl everywhere
        // else. A literal `Ctrl` stays Ctrl on every platform, because on macOS
        // the two are different keys.
        let (modifier_label, modifier_keystroke) = if cfg!(target_os = "macos") {
            ("Cmd", "cmd")
        } else {
            ("Ctrl", "ctrl")
        };
        assert_eq!(
            hotkey_label(&key(&["Mod", "Shift"], "F")),
            format!("{modifier_label} + Shift + F")
        );
        assert_eq!(
            hotkey_label(&key(&["Mod", "Alt"], "ArrowLeft")),
            format!("{modifier_label} + Alt + ←")
        );
        assert_eq!(
            hotkey_label(&key(&["Mod"], "l")),
            format!("{modifier_label} + L")
        );
        assert_eq!(hotkey_label(&key(&[], "F2")), "F2");
        assert_eq!(
            keystroke(&key(&["Mod", "Shift"], "F")).expect("a named keystroke"),
            format!("{modifier_keystroke}-shift-f")
        );
        assert_eq!(
            keystroke(&key(&["Mod", "Alt"], "ArrowLeft")).expect("a named keystroke"),
            format!("{modifier_keystroke}-alt-left")
        );
        assert_eq!(
            keystroke(&key(&["Mod"], ",")).expect("a named keystroke"),
            format!("{modifier_keystroke}-,")
        );
        assert_eq!(
            keystroke(&key(&["Ctrl"], "PageDown")).expect("a named keystroke"),
            "ctrl-pagedown"
        );
        assert_eq!(keystroke(&key(&[], "F1")).expect("a named keystroke"), "f1");
        assert_eq!(keystroke(&key(&["Hyper"], "F1")), None);
        assert_eq!(keystroke(&key(&[], "MediaPlayPause")), None);

        // The mapping above mirrors the implementation's `cfg!`, so it would
        // still pass with the two branches swapped. These hold whichever way
        // round they are: on macOS `Mod` is the Cmd key and so matches `Meta`
        // while differing from `Ctrl`; elsewhere it is the Ctrl key.
        let label = |modifiers: &[&str]| hotkey_label(&key(modifiers, "F"));
        if cfg!(target_os = "macos") {
            assert_eq!(label(&["Mod"]), label(&["Meta"]));
            assert_ne!(label(&["Mod"]), label(&["Ctrl"]));
        } else {
            assert_eq!(label(&["Mod"]), label(&["Ctrl"]));
            assert_ne!(label(&["Mod"]), label(&["Meta"]));
        }
    }

    #[test]
    fn a_command_belongs_to_the_plugin_its_prefix_names() {
        assert_eq!(plugin_of("graph:open"), Some("graph"));
        assert_eq!(plugin_of("daily-notes:goto-prev"), Some("daily-notes"));
        assert_eq!(plugin_of("file-explorer:new-file"), Some("file-explorer"));
        // The one prefix Obsidian spells differently from the plugin.
        assert_eq!(plugin_of("outgoing-links:open"), Some("outgoing-link"));
        // The app's own commands belong to no plugin and never go away.
        assert_eq!(plugin_of("app:go-back"), None);
        // The seven Obsidian registers with no prefix at all.
        assert_eq!(plugin_of("daily-notes"), Some("daily-notes"));
        assert_eq!(plugin_of("insert-template"), Some("templates"));
        assert_eq!(plugin_of("insert-current-date"), Some("templates"));
        assert_eq!(plugin_of("zk-prefixer"), Some("zk-prefixer"));
        assert_eq!(plugin_of("insert-unique-link"), Some("zk-prefixer"));
        assert_eq!(plugin_of("random-note"), Some("random-note"));
        assert_eq!(plugin_of("editor:toggle-bold"), None);
        assert_eq!(plugin_of("workspace:split-vertical"), None);
        assert_eq!(plugin_of("markdown:add-alias"), None);
        assert_eq!(plugin_of("no-colon-at-all"), None);
    }

    #[test]
    fn a_disabled_plugin_takes_its_commands_with_it() {
        let mut registry = CommandRegistry::with_known_ids();
        let before = registry.iter().count();
        assert!(registry.get("graph:open").is_some());
        registry.retain_enabled(|id| id != "graph");
        assert!(
            registry.get("graph:open").is_none(),
            "graph commands stayed"
        );
        assert!(registry.get("app:go-back").is_some(), "an app command went");
        assert!(registry.iter().count() < before);
        // The index still answers for what is left.
        let ids: Vec<String> = registry.iter().map(|command| command.id.clone()).collect();
        for id in ids {
            assert_eq!(
                registry.get(&id).map(|command| command.id.clone()),
                Some(id)
            );
        }
    }
}
