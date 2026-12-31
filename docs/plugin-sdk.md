# Plugin SDK authoring guide

painit plugins extend one vault or the whole user account without changing the
app. This guide covers the two plugin tiers, the files a plugin consists of,
and how to build and try an example.

## Plugin folder layout

Every plugin is a directory with a `plugin.toml` manifest and its entry file
beside it. Put it in one of the plugin roots:

- `<vault>/.painit/plugins/<id>/` for a vault-local plugin, or
- `$XDG_DATA_HOME/painit/plugins/<id>/` (usually
  `~/.local/share/painit/plugins/<id>/`) for a user-wide plugin, overridable
  with `PAINIT_PLUGIN_DIR`.

A plugin is enabled per vault through `.painit/community-plugins.json` (or the
Settings plugin manager). Manifest changes are detected on rediscovery; a
changed Wasm plugin asks for permission again when its capabilities changed.

## Creating a plugin

Run `painit plugin new my-plugin` to scaffold a declarative snippets plugin in
`my-plugin/`. Use `--tier wasm` for a working WebAssembly component scaffold
(`component.wat` and the compiled `component.wasm`), `--kind theme` or
`--kind keymap` for the other declarative kinds, and `--id` / `--name` to
override the derived identifier and display name. The folder includes a README
with the next steps.

`painit plugin install [--vault <folder>] <source>` installs or updates a
plugin in the vault's `.painit/plugins/<id>/` folder. `<source>` is a plugin
folder, a `.zip` archive with `plugin.toml` at the root or inside one
top-level folder, or an `http(s)://` URL to such an archive. The Settings
install dialog accepts the same sources.

### Hot reload during development

Start painit with `--dev-plugin <folder>` (repeatable) to load and enable a
plugin straight from its source folder. painit watches the folder and reloads
the plugin whenever its files change, including a rebuilt `.wasm`, without
asking for permission again. The flag is explicit consent for that session.
Plugins in the normal vault and user plugin roots are watched too: declarative
changes reload live, and a Wasm change reloads when its new files already
match a stored permission; otherwise it waits for **Allow** in Settings.

## Declarative plugins

Declarative plugins run no code. They are validated data files for themes,
keymaps, and Markdown snippets. Start with the working example in
[`examples/plugins/journal-snippets`](../examples/plugins/journal-snippets):

```toml
# plugin.toml
id = "com.example.journal-snippets"
name = "Journal Snippets"
version = "1.0.0"
api_version = 1
description = "Markdown snippet pack for journal entries."
tier = "declarative"
kind = "snippets"
entry_point = "snippets.toml"
capabilities = []
```

Declarative plugins can also declare CSS stylesheets beside the manifest:

```toml
styles = ["styles.css"]
```

Each path is a relative `.css` file inside the plugin folder, at most 32 per
plugin and 512 KiB each. While the plugin is enabled, its styles are appended
to the theme cascade after `.painit/themes/` and enabled `.painit/snippets/`
sheets, in plugin id order.

```toml
# snippets.toml
[[snippets]]
trigger = ";todo"
body = "- [ ] "
description = "Insert an open task"
```

`kind` selects the entry format:

| Kind | Entry | Runs in painit today |
| --- | --- | --- |
| `theme` | TOML with `name` and a `[colors]` map of color tokens | Applied when enabled and no CSS theme is selected |
| `keymap` | JSON with a `bindings` list of `command` and `keys` chords | Applied to the command registry when enabled; user `hotkeys.json` overrides win |
| `snippets` | TOML with a `[[snippets]]` array of `trigger`, `body`, and optional `description` | Expanded from a `Tab` trigger or the `/` slash menu when enabled |

Snippet bodies expand `{{date}}`, `{{time}}`, and `{{title}}` like template
notes, using the formats from `templates.json` and the active note's title.

Keymaps require the `keymap:override` capability. Their command ids are the
bindable core ids such as `editor:save`, `workspace:new-tab`, and
`core:open-vault`; painit maps them to its own command ids and ignores bindings
it does not implement. Chords use `<C-s>` for Mod, `<S-…>` for Shift, `<A-…>`
for Alt, and `<M-…>` for Meta, with key names such as `<C-S-z>` or
`<A-Left>`. The fixture in
[`tests/fixtures/plugins/keymap`](../tests/fixtures/plugins/keymap) is a
minimal keymap pack.

## WebAssembly plugins

Wasm plugins are Component Model modules executed in a capability-gated
`wasmtime` sandbox. The contract is the WIT file in
[`crates/painit-plugin-host/wit/painit-plugin.wit`](../crates/painit-plugin-host/wit/painit-plugin.wit).
A plugin exports:

- `init() -> u32` called once after instantiation and capability approval;
- `run-command(command-id: string) -> u32`;
- `check(command-id: string, active-path: option<string>) -> bool`, deciding
  whether a registered command appears in the Command Palette for the active
  note path;
- `render-panel() -> string`, returning a JSON declarative UI tree;
- `transform-markdown(source: string) -> string`, used by the Reading view;
- `code-blocks() -> list<string>` and `process(language, source, source-path) -> result<string, string>`,
  rendering fenced code blocks whose language the plugin claims (`markdown:transform` required);
- `on-lifecycle(event: string) -> u32`;
- and may call the host imports `log`, `register-command`, `read-note`,
  `write-note`, `query-index`, `resolve-link`, `metadata`, and `read-secret`
  when its capability set allows them, plus `load-data` and `save-data` for
  its own `data.json`.

`load-data` returns the plugin folder's `data.json` as UTF-8 text without a
byte order mark, or none when the file is absent. `save-data` validates that
its argument parses as JSON, writes it to that same file (at most 1 MiB), and
returns `0` on success. The file is the plugin's private storage; no
capability is required because it lives in the plugin's own folder.

`notice` shows a short status message in the workspace after the plugin
command finishes. Notices are capped at 4 KiB each and 64 pending notices per
plugin.

`read-note` and `write-note` use the active vault's Markdown files. Reads
return the stored UTF-8 text without normalizing line endings or removing a
byte order mark; writes are atomic and store the given bytes unchanged. Paths
must be vault-relative Markdown paths: traversal, absolute paths, non-`.md`
paths, and painit's internal folders (`.git`, `.painit`, and `.trash`) are
rejected. A failed write returns the invalid-request status and records a
diagnostic.

`resolve-link(link, source)` resolves an Obsidian-style link target against the
active vault, ignoring `#subpath` and `|alias`, and returns the matching note
path or none. It requires `vault:read`.

`metadata(path)` returns a JSON snapshot of a note in the active vault, or none
when the path is absent: `title`, `frontmatter`, `headings`, `links`, `embeds`,
`tags`, `blocks`, `sections`, and `footnotes`. Link entries carry `link`,
`original`, `heading`, `displayText`, `line`, `column`, and byte `position`;
sections span each heading from its line to the next heading. It requires
`vault:read`.

`read-secret(name)` returns the value of the named secret the user added under
**Settings → Keychain**, or none when no secret with that name exists. Names
match ignoring ASCII case and surrounding whitespace. It requires
`secrets:read`; the keychain lives in the application configuration directory,
never in the vault, so a synced vault never carries secret values.

A manifest declares the module entry and the capabilities it requests:

```toml
id = "com.example.hello"
name = "Hello"
version = "1.0.0"
api_version = 1
tier = "wasm"
entry_point = "component.wasm"
capabilities = ["commands:register", "ui:panel"]
```

The component must be a `wasm32-wasip2`/Component Model module built against
the WIT world. The host instantiates it with fuel, memory, and epoch limits;
a trap or exhausted fuel quarantines the plugin and reports a diagnostic
instead of taking down the window. Capabilities are approved per user and
plugin, and a vault alone cannot start a plugin that runs code.

### Time limits and error recovery

Every plugin call gets its own fuel allowance, memory and table caps, host
operation budget, index scan budget, and epoch deadline. The desktop app sets
no lifetime fuel budget across calls (`PluginLimits::max_cumulative_fuel`),
which other hosts may use. The default host advances the Wasm epoch every 50 ms, so
a plugin that spins without consuming fuel is still interrupted at its
deadline.

A trap, exhausted fuel or epoch, capacity violation, or denied capability
quarantines the plugin instance instead of unwinding into the window. Later
calls return a quarantine error and the plugin shows a diagnostic until it is
reloaded (for example by turning it off and on in **Settings → Community
plugins**). The host tests cover traps, fuel exhaustion, manual and default
epoch watchdogs, and capability-denied writes in
[`tests/plugin_host_wasm.rs`](../tests/plugin_host_wasm.rs).

A compact hand-written component that exercises command registration, a panel,
Markdown transform, lifecycle events, traps, and fuel exhaustion lives in
[`tests/fixtures/wasm/sample`](../tests/fixtures/wasm/sample). Use it as a
worked reference when debugging the host contract; for a real plugin, build a
Rust `cdylib`/`wasm32-wasip2` crate with `cargo component` or `wasm-tools
component new` and copy the resulting `.wasm` beside `plugin.toml`.

## Trying a plugin

1. Open **Settings → Community plugins → Install…** and pick
   `examples/plugins/journal-snippets/` (or run
   `painit plugin install examples/plugins/journal-snippets --vault <vault>`),
   or copy it into `<vault>/.painit/plugins/` yourself.
2. The plugin appears in **Settings → Community plugins** with its name,
   version, and details.
3. Enable it. Declarative packs are enabled without asking for permission;
   Wasm plugins show their requested capabilities before they start.

## Testing your plugin

The plugin host's integration tests show the expected shapes:

- `tests/plugin_host_declarative.rs` for theme, keymap, and snippet packs;
- `tests/plugin_host_wasm.rs` for the component contract and limits;
- `tests/plugin_host_discovery.rs` for folder discovery and diagnostics.

Run `cargo test -p painit-plugin-host` after changing a plugin, and
`cargo test -p painit-plugin-host --test plugin_host_wasm` for component
changes.
