# Plugins

painit supports two plugin tiers: zero-code declarative extensions and
sandboxed WebAssembly components. Both are discovered from per-vault and
per-user plugin folders and are managed from **Settings → Community plugins**.
The [plugin SDK authoring guide](../plugin-sdk.md) covers writing, building,
and testing both tiers, with a working example in `examples/plugins/`.

## Where plugins live

Plugins are read from two roots:

- **Vault plugins:** `<vault>/.painit/plugins/`, so a vault can carry its own
  extensions.
- **User plugins:** the OS data directory's `plugins` folder, for example
  `$XDG_DATA_HOME/painit/plugins` (usually
  `~/.local/share/painit/plugins`) on Linux. Setting the
  `PAINIT_PLUGIN_DIR` environment variable overrides this folder.

Each plugin is a directory directly inside one of those roots with a
`plugin.toml` manifest and its entry file beside it. Missing roots are
ignored. A plugin with an invalid manifest or entry point is reported as a
diagnostic and does not stop the other plugins from loading.

Obsidian community plugins under `<vault>/.obsidian/plugins/` are not run by
painit, but their `manifest.json` files are listed read-only in **Settings →
Community plugins** with their name, version, description, author, minimum
Obsidian version, and desktop-only flag. Malformed manifests are skipped.

## Installing and updating

**Settings → Community plugins → Install…** installs or updates a plugin into
`<vault>/.painit/plugins/<id>/`. The source is a local plugin folder containing
`plugin.toml`, a `.zip` archive with `plugin.toml` at its root or inside one
top-level folder, or an `http(s)://` URL to such a ZIP archive. Installing a
plugin id that is already installed replaces that vault-local copy, which is
also how **Update** works on each plugin row; the update prompt rejects a
source that names a different plugin. Enable, disable, and permission prompts
work the same for installed copies and manually placed plugins. Symlinks
inside a source folder are skipped, and installs accept at most 1024 files or
64 MiB.

The same install works without a running window:

```sh
painit plugin install [--vault <folder>] <folder|archive.zip|url>
```

`--vault` defaults to `PAINIT_VAULT`, and otherwise the current folder.
Installing an id that is already present replaces that vault-local copy and
prints whether the plugin was installed or updated.

## Developing a plugin

`painit plugin new <folder>` creates a working plugin scaffold. By default it
creates a declarative snippets plugin; `--tier wasm` creates a WebAssembly
plugin with a small `component.wat` source and its compiled `component.wasm`,
while `--kind theme` or `--kind keymap` selects another declarative kind.
`--id` and `--name` override the identifier and display name derived from the
folder. The folder contains a README with the next steps.

To develop a plugin, launch painit with its folder:

```sh
painit --dev-plugin ./my-plugin <vault>
```

Plugins from `--dev-plugin` folders are loaded straight from source, enabled
for the session, and reloaded automatically when their files change,
including a rebuilt Wasm component without asking for permission again. The
flag is explicit consent for that session and can be repeated. Plugin folders
in the vault and user roots are watched too: declarative changes reload live,
and a Wasm plugin reloads when its new files already match a stored
permission; otherwise it waits for **Allow** in Settings.

## The manifest

`plugin.toml` declares what the plugin is and what it may do:

```toml
id = "com.example.snippets"
name = "Journal Snippets"
version = "1.0.0"
api_version = 1
description = "Markdown snippets for journal entries."
tier = "declarative"
kind = "snippets"
entry_point = "snippets.toml"
capabilities = []
```

| Field | Meaning |
| --- | --- |
| `id` | Stable plugin identifier, used in settings and diagnostics |
| `name`, `version`, `description` | Shown in **Settings → Community plugins** |
| `api_version` | Plugin contract version; painit currently supports `1` |
| `capabilities` | Capabilities the plugin requests (see below) |
| `tier` | `declarative` for themes, keymaps, and snippets, or `wasm` for a WebAssembly component |
| `kind` | For declarative plugins: `theme`, `keymap`, or `snippets` |
| `entry_point` | The theme, keymap, snippets, or `.wasm` file inside the plugin folder |
| `styles` | Optional `.css` files in the plugin folder applied while the plugin is enabled |

Capabilities are opt-in: a plugin receives nothing it does not declare, and
a Wasm plugin's requested capabilities are granted only when you enable it
([Your permission](#your-permission)).

| Capability | Grants |
| --- | --- |
| `vault:read` | Read notes from the active vault |
| `vault:write` | Write notes in the active vault |
| `index:query` | Query the search index for matching note paths |
| `commands:register` | Register commands in the command palette |
| `ui:panel` | Render a declarative panel in the right sidebar |
| `markdown:transform` | Transform Markdown source |
| `keymap:override` | Supply a keymap pack (required for `kind = "keymap"`) |
| `secrets:read` | Read secrets the user added under **Settings → Keychain** |

## Declarative extensions

`tier = "declarative"` plugins are typed `TOML` or `JSON` files validated by
the plugin host; no plugin code runs.

- **Themes (`kind = "theme"`):** a named palette of hexadecimal colour tokens.
  An enabled theme plugin supplies the active colour theme when no vault CSS
  theme is selected ([Themes and CSS
  snippets](themes.md)).
- **Keymaps (`kind = "keymap"`):** a JSON object with a `bindings` list of
  `command` and `keys` chords, such as `<C-s>`. Keymaps require the
  `keymap:override` capability and start disabled, so they never silently
  replace core shortcuts. Once enabled, their bindings are applied to the
  command registry when the vault opens and when the plugin is enabled or
  disabled. Chords use `<C-…>` (Mod), `<S-…>`, `<A-…>` and `<M-…>`; bindings
  whose command painit does not implement are ignored, and a user override in
  `hotkeys.json` still wins.
- **Snippets (`kind = "snippets"`):** a TOML pack of Markdown snippet
  `trigger` and `body` entries, with an optional `description`. Once enabled,
  typing a trigger and pressing `Tab` expands it, and the `/` slash menu lists
  matching snippets by trigger or description. Bodies expand `{{date}}`,
  `{{time}}`, and `{{title}}` like template notes; when two enabled packs
  define the same trigger, the earlier plugin id wins.

Any declarative plugin can declare `styles = ["styles.css"]` in `plugin.toml`.
The CSS files are validated inside the plugin folder and applied to the theme
cascade while the plugin is enabled, after vault theme and snippet sheets in
plugin id order.

Declarative themes are applied when enabled. Keymap and snippet packs are
validated and listed in **Settings → Community plugins** with their entries;
keymap bindings and snippet expansions are applied while the plugin is enabled.

## WebAssembly plugins

`tier = "wasm"` plugins are WebAssembly Component Model modules executed in a
capability-gated `wasmtime` sandbox. They implement the WIT contract in
[`crates/painit-plugin-host/wit/painit-plugin.wit`](../../crates/painit-plugin-host/wit/painit-plugin.wit)
and can:

- register commands in the command palette;
- render a declarative panel in the right sidebar;
- transform Markdown source before the Reading view displays it;
- write diagnostic logs that appear under the plugin in settings.

The WIT contract also defines lifecycle events and
vault-note and index operations. Those are capability-checked by the host;
vault reads and writes reach the active vault's Markdown files, preserving
line endings and a byte order mark byte for byte. Paths outside the vault and
painit's internal folders are rejected, and writes replace the file atomically.
Enabled plugins with `markdown:transform` transform the Reading view's Markdown in plugin id
order after each note revision or plugin catalog change; the editor and the
saved note bytes are never changed by a transform, and a failing plugin leaves
the preview on the original Markdown. A transform plugin can also claim fence
languages with `code-blocks` and replace those fenced blocks with returned
Markdown through `process`; a returned error keeps the original block under a
visible plugin-error quote.

Each plugin runs with per-call fuel, memory and table caps, host-call limits,
and a 50 ms epoch watchdog. There is no lifetime fuel budget, so a plugin keeps
working through a long session. A trap, exhausted fuel,
epoch deadline, or denied capability quarantines the plugin with a diagnostic
instead of taking down the window; turn it off and on again to reload it.

## Keychain secrets

**Settings → Keychain** stores named secrets such as API keys and passwords.
Press **+** to add a secret with a name and value, **Edit** to change either,
or **Delete** to remove it. Plugins never see the list: a plugin with the
`secrets:read` capability asks for one secret by name, and receives nothing
when the name is unknown or was not added.

The keychain is kept per vault in painit's application configuration
directory, not inside the vault, so it never syncs or commits with your notes.
On Unix the keychain file is readable only by your user account. The list shows
dots instead of values; press **Edit** to see and change the stored value.

### Your permission

A vault can come with plugins and list them as enabled, but it cannot start
them. A Wasm plugin runs only after you allowed it on this computer:

- Such a plugin stays off when the vault opens. The status bar tells you how
  many plugins wait.
- **Settings → Community plugins** shows what each one may do. **Allow** starts
  it, and **Turn off** takes it from the vault's list.
- A permission covers exactly the plugin's files. When its manifest or its
  `.wasm` file changes, for example through an update, painit asks again.
- The same plugin in another vault does not need a second permission.

painit keeps the permissions outside your vaults, in `plugin-permissions.json`
in its data directory (usually `~/.local/share/painit` on Linux). Delete the
file to take all of them back.

## Plugin settings

Open Settings with `Mod+,`, or go straight to the community plugins with
`Mod+Shift+P`, and use:

- **Core plugins** – enable or disable painit's built-in plugins, written to
  `core-plugins.json`. Disabled core plugins drop their commands from
  the command palette.
- **Community plugins** – lists every discovered plugin with its version, tier
  badge, identifier, description, requested capabilities, and any details or
  diagnostics. Use **Enable** / **Disable** on each row to change its state.
  The enabled plugin IDs are saved to `.painit/community-plugins.json` for the
  active vault and restored when it reopens, including Wasm plugins you
  [allowed](#your-permission). Plugins are rediscovered when a vault opens and each time Settings
  opens.
