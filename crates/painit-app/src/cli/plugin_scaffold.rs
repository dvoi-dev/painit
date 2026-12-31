//! Templates and file writing for `painit plugin new`.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use painit_core::PluginId;
use painit_plugin_host::load_descriptor;

/// Declarative extension kind or Wasm component scaffold to generate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScaffoldKind {
    /// Markdown snippet pack (`snippets.toml`).
    Snippets,
    /// Color theme (`theme.toml`).
    Theme,
    /// Keybinding overrides (`keymap.json`).
    Keymap,
    /// Sandboxed WebAssembly component (`component.wasm`).
    Wasm,
}

impl ScaffoldKind {
    /// Parses optional `--tier` and `--kind` values.
    ///
    /// Defaults to declarative snippets. Accepted tiers are `declarative` and
    /// `wasm`; accepted declarative kinds are `theme`, `keymap`, and
    /// `snippets`. A declarative kind combined with the `wasm` tier is an
    /// error.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message for an unknown tier or kind, or for a
    /// declarative kind paired with the `wasm` tier.
    pub(crate) fn parse(tier: Option<&str>, kind: Option<&str>) -> Result<Self, String> {
        let tier = tier.map(|value| value.trim().to_ascii_lowercase());
        let kind = kind.map(|value| value.trim().to_ascii_lowercase());

        let wasm = match tier.as_deref() {
            None | Some("declarative") => false,
            Some("wasm") => true,
            Some(other) => {
                return Err(format!(
                    "unknown plugin tier `{other}`; expected `declarative` or `wasm`"
                ));
            }
        };

        let selected_kind = match kind.as_deref() {
            None => None,
            Some("snippets") => Some(Self::Snippets),
            Some("theme") => Some(Self::Theme),
            Some("keymap") => Some(Self::Keymap),
            Some(other) => {
                return Err(format!(
                    "unknown declarative kind `{other}`; expected `theme`, `keymap`, or `snippets`"
                ));
            }
        };

        match (wasm, selected_kind) {
            (true, Some(_)) => Err(
                "the `wasm` tier does not accept a declarative `--kind`; remove `--kind` or use \
                 `--tier declarative`"
                    .to_owned(),
            ),
            (true, None) => Ok(Self::Wasm),
            (false, Some(selected)) => Ok(selected),
            (false, None) => Ok(Self::Snippets),
        }
    }
}

/// Everything needed to generate one plugin scaffold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScaffoldSpec {
    pub(crate) id: String,
    pub(crate) display_name: String,
    pub(crate) kind: ScaffoldKind,
}

/// Derives a valid plugin identifier from a folder name.
///
/// The name is lowercased, spaces and underscores become `-`, characters that
/// are not valid in a [`PluginId`] are dropped, and leading non-alphanumeric
/// characters are removed. An already normalized identifier, including dotted
/// identifiers such as `com.example.foo`, is kept unchanged.
///
/// # Errors
///
/// Returns a message when no characters that can form an identifier remain or
/// the result fails [`PluginId`] validation.
pub(crate) fn derive_plugin_id(name: &str) -> Result<String, String> {
    let mut candidate = String::with_capacity(name.len());
    for character in name.trim().chars() {
        let mapped = match character {
            letter if letter.is_ascii_alphanumeric() => Some(letter.to_ascii_lowercase()),
            ' ' | '_' | '-' => Some('-'),
            '.' => Some('.'),
            _ => None,
        };
        if let Some(mapped) = mapped {
            candidate.push(mapped);
        }
    }
    let candidate =
        candidate.trim_start_matches(|character: char| !character.is_ascii_alphanumeric());
    if candidate.is_empty() {
        return Err(format!(
            "could not derive a plugin id from `{name}`; use letters, digits, `-`, `_`, or `.`"
        ));
    }
    let id = PluginId::new(candidate.to_owned())
        .map_err(|error| format!("could not derive a plugin id from `{name}`: {error}"))?;
    Ok(id.as_str().to_owned())
}

/// Derives a human-readable display name from a plugin identifier.
///
/// The last dotted segment is split on `-`, `_`, and `.`, and each word is
/// title-cased. Returns `Plugin` when no word remains.
#[must_use]
pub(crate) fn derive_display_name(id: &str) -> String {
    let segment = id.rsplit('.').next().unwrap_or(id);
    let words: Vec<String> = segment
        .split(['-', '_', '.'])
        .filter(|word| !word.is_empty())
        .map(title_case_word)
        .collect();
    if words.is_empty() {
        "Plugin".to_owned()
    } else {
        words.join(" ")
    }
}

/// Returns every file for the scaffold, as `(relative path, bytes)` pairs.
///
/// Relative paths always use `/` separators and every scaffold includes a
/// `README.md` and a `plugin.toml`.
///
/// # Errors
///
/// Returns a message when the spec id is not a valid [`PluginId`], the display
/// name is empty, or the Wasm component cannot be compiled from its WAT source.
pub(crate) fn scaffold_files(spec: &ScaffoldSpec) -> Result<Vec<(String, Vec<u8>)>, String> {
    let id =
        PluginId::new(spec.id.clone()).map_err(|error| format!("invalid plugin id: {error}"))?;
    if spec.display_name.trim().is_empty() {
        return Err("the plugin display name must not be empty".to_owned());
    }
    let files = match spec.kind {
        ScaffoldKind::Snippets => snippets_files(&id, &spec.display_name),
        ScaffoldKind::Theme => theme_files(&id, &spec.display_name),
        ScaffoldKind::Keymap => keymap_files(&id, &spec.display_name),
        ScaffoldKind::Wasm => wasm_files(&id, &spec.display_name)?,
    };
    Ok(files)
}

/// Creates `target` only when it does not already exist.
///
/// The scaffold files are written and then validated with
/// [`painit_plugin_host::load_descriptor`]. Returns the relative paths written.
///
/// # Errors
///
/// Returns a message when the target already exists, the scaffold cannot be
/// generated, a file cannot be written, or the manifest fails validation.
pub(crate) fn write_scaffold(target: &Path, spec: &ScaffoldSpec) -> Result<Vec<String>, String> {
    match fs::symlink_metadata(target) {
        Ok(_) => {
            return Err(format!(
                "target `{}` already exists; choose a new folder or remove it first",
                target.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "could not inspect target `{}`: {error}",
                target.display()
            ));
        }
    }

    let files = scaffold_files(spec)?;
    fs::create_dir_all(target)
        .map_err(|error| format!("could not create `{}`: {error}", target.display()))?;

    let mut written = Vec::with_capacity(files.len());
    for (relative, bytes) in files {
        let path = relative_path(target, &relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("could not create `{}`: {error}", parent.display()))?;
        }
        fs::write(&path, &bytes)
            .map_err(|error| format!("could not write `{}`: {error}", path.display()))?;
        written.push(relative);
    }

    load_descriptor(&target.join("plugin.toml")).map_err(|error| {
        format!(
            "the generated manifest in `{}` failed validation: {error}",
            target.display()
        )
    })?;

    Ok(written)
}

/// Title-cases a single word.
fn title_case_word(word: &str) -> String {
    let mut characters = word.chars();
    let Some(first) = characters.next() else {
        return String::new();
    };
    let mut titled: String = first.to_uppercase().collect();
    titled.extend(characters.flat_map(char::to_lowercase));
    titled
}

/// Joins a `/` separated relative path onto `target` component by component.
fn relative_path(target: &Path, relative: &str) -> PathBuf {
    let mut path = target.to_path_buf();
    for segment in relative.split('/') {
        if !segment.is_empty() {
            path.push(segment);
        }
    }
    path
}

/// Escapes a value for a TOML basic string literal.
fn toml_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            control if control.is_control() => {
                let _ = write!(escaped, "\\u{:04X}", u32::from(control));
            }
            other => escaped.push(other),
        }
    }
    escaped
}

/// Fixed manifest fields that vary by scaffold kind.
struct ManifestParts<'a> {
    tier: &'a str,
    kind: Option<&'a str>,
    entry_point: &'a str,
    capabilities: &'a [&'a str],
    description: &'a str,
}

/// Renders a `plugin.toml` manifest.
fn manifest_text(id: &PluginId, display_name: &str, parts: &ManifestParts<'_>) -> String {
    let mut lines = vec![
        format!("id = \"{}\"", toml_escape(id.as_str())),
        format!("name = \"{}\"", toml_escape(display_name)),
        "version = \"0.1.0\"".to_owned(),
        "api_version = 1".to_owned(),
        format!("description = \"{}\"", toml_escape(parts.description)),
        format!("tier = \"{}\"", parts.tier),
    ];
    if let Some(kind) = parts.kind {
        lines.push(format!("kind = \"{}\"", toml_escape(kind)));
    }
    lines.push(format!(
        "entry_point = \"{}\"",
        toml_escape(parts.entry_point)
    ));
    let capabilities = parts
        .capabilities
        .iter()
        .map(|capability| format!("\"{}\"", toml_escape(capability)))
        .collect::<Vec<_>>()
        .join(", ");
    lines.push(format!("capabilities = [{capabilities}]"));
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// Renders the scaffold README.
fn readme_text(
    display_name: &str,
    description: &str,
    file_notes: &[&str],
    notes: &[String],
) -> String {
    let mut lines = vec![
        format!("# {display_name}"),
        String::new(),
        description.to_owned(),
        String::new(),
        "## Files".to_owned(),
        String::new(),
    ];
    for note in file_notes {
        lines.push(format!("- {note}"));
    }
    lines.push(String::new());
    for note in notes {
        lines.push(note.clone());
        lines.push(String::new());
    }
    lines.extend([
        "## Try it in a vault".to_owned(),
        String::new(),
        "```sh".to_owned(),
        "painit plugin install <this-folder> --vault <vault>".to_owned(),
        "```".to_owned(),
        String::new(),
        "`<this-folder>` is the path to this directory and `<vault>` is the path to your vault."
            .to_owned(),
        String::new(),
        "## Develop with live reload".to_owned(),
        String::new(),
        "```sh".to_owned(),
        "painit --dev-plugin <this-folder>".to_owned(),
        "```".to_owned(),
        String::new(),
        "`--dev-plugin` reloads the plugin whenever the files in this directory change.".to_owned(),
    ]);
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// Builds a UTF-8 file entry from text.
fn text_file(path: &str, content: String) -> (String, Vec<u8>) {
    (path.to_owned(), content.into_bytes())
}

/// Returns the files for a snippet pack scaffold.
fn snippets_files(id: &PluginId, display_name: &str) -> Vec<(String, Vec<u8>)> {
    let description = "Markdown snippets scaffolded by `painit plugin new`.";
    let manifest = manifest_text(
        id,
        display_name,
        &ManifestParts {
            tier: "declarative",
            kind: Some("snippets"),
            entry_point: "snippets.toml",
            capabilities: &[],
            description,
        },
    );
    let readme = readme_text(
        display_name,
        description,
        &[
            "`plugin.toml`: the plugin manifest with its identifier, version, tier, entry point, and requested capabilities.",
            "`snippets.toml`: Markdown snippets with a trigger and body for each expansion.",
            "`README.md`: this file.",
        ],
        &[],
    );
    vec![
        text_file("plugin.toml", manifest),
        text_file("snippets.toml", SNIPPETS_TOML.to_owned()),
        text_file("README.md", readme),
    ]
}

/// Returns the files for a theme scaffold.
fn theme_files(id: &PluginId, display_name: &str) -> Vec<(String, Vec<u8>)> {
    let description = "Color theme scaffolded by `painit plugin new`.";
    let manifest = manifest_text(
        id,
        display_name,
        &ManifestParts {
            tier: "declarative",
            kind: Some("theme"),
            entry_point: "theme.toml",
            capabilities: &[],
            description,
        },
    );
    let theme = format!(
        "name = \"{}\"\n\n[colors]\nbackground = \"#1e1e2e\"\nforeground = \"#cdd6f4\"\naccent = \
         \"#89b4fa\"\nmuted = \"#6c7086\"\nsurface = \"#313244\"\nborder = \"#45475a\"\n",
        toml_escape(display_name)
    );
    let readme = readme_text(
        display_name,
        description,
        &[
            "`plugin.toml`: the plugin manifest with its identifier, version, tier, entry point, and requested capabilities.",
            "`theme.toml`: the palette name and named color tokens as hexadecimal values.",
            "`README.md`: this file.",
        ],
        &[],
    );
    vec![
        text_file("plugin.toml", manifest),
        text_file("theme.toml", theme),
        text_file("README.md", readme),
    ]
}

/// Returns the files for a keymap scaffold.
fn keymap_files(id: &PluginId, display_name: &str) -> Vec<(String, Vec<u8>)> {
    let description = "Keybinding overrides scaffolded by `painit plugin new`.";
    let manifest = manifest_text(
        id,
        display_name,
        &ManifestParts {
            tier: "declarative",
            kind: Some("keymap"),
            entry_point: "keymap.json",
            capabilities: &["keymap:override"],
            description,
        },
    );
    let notes = [
        "The scaffold binds `core:new-note` to `<C-n>`. Only commands in the host's bindable core command set may be overridden."
            .to_owned(),
    ];
    let readme = readme_text(
        display_name,
        description,
        &[
            "`plugin.toml`: the plugin manifest with its identifier, version, tier, entry point, and requested capabilities.",
            "`keymap.json`: keybinding overrides for bindable core commands.",
            "`README.md`: this file.",
        ],
        &notes,
    );
    vec![
        text_file("plugin.toml", manifest),
        text_file("keymap.json", KEYMAP_JSON.to_owned()),
        text_file("README.md", readme),
    ]
}

/// Returns the files for a Wasm component scaffold.
fn wasm_files(id: &PluginId, display_name: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let description = "WebAssembly component plugin scaffolded by `painit plugin new`.";
    let manifest = manifest_text(
        id,
        display_name,
        &ManifestParts {
            tier: "wasm",
            kind: None,
            entry_point: "component.wasm",
            capabilities: &["commands:register"],
            description,
        },
    );
    let (wat, wasm) = compile_component_wat(id)?;
    let command_id = format!("{id}:hello");
    let notes = [
        format!(
            "The scaffold registers the command `{command_id}` in the Command Palette during `init` and logs `ready`."
        ),
        "`component.wat` is the readable component source. `component.wasm` is compiled from it by the scaffold; after editing the WAT source, rebuild `component.wasm` so the host loads your changes."
            .to_owned(),
    ];
    let readme = readme_text(
        display_name,
        description,
        &[
            "`plugin.toml`: the plugin manifest with its identifier, version, tier, entry point, and requested capabilities.",
            "`component.wat`: the readable WebAssembly component source.",
            "`component.wasm`: the compiled component loaded by the host.",
            "`README.md`: this file.",
        ],
        &notes,
    );
    Ok(vec![
        text_file("plugin.toml", manifest),
        text_file("component.wat", wat),
        ("component.wasm".to_owned(), wasm),
        text_file("README.md", readme),
    ])
}

const SNIPPETS_TOML: &str = r#"[[snippets]]
trigger = ";todo"
body = "- [ ] "
description = "Insert an open task"

[[snippets]]
trigger = ";date"
body = "{{date}}"
description = "Insert the current date"
"#;

const KEYMAP_JSON: &str = r#"{
  "bindings": [
    {
      "command": "core:new-note",
      "keys": ["<C-n>"]
    }
  ]
}
"#;

/// A simple data and scratch allocator for the generated core module.
struct WatArena {
    next: usize,
    segments: Vec<(usize, Vec<u8>)>,
}

impl WatArena {
    const fn new() -> Self {
        Self {
            next: 0,
            segments: Vec::new(),
        }
    }

    /// Stores bytes at an aligned offset and returns `(offset, length)`.
    fn alloc(&mut self, bytes: &[u8], align: usize) -> (usize, usize) {
        let align = align.max(1);
        let offset = self.next.div_ceil(align) * align;
        self.segments.push((offset, bytes.to_vec()));
        self.next = offset + bytes.len();
        (offset, bytes.len())
    }

    /// Reserves uninitialized bytes at an aligned offset.
    fn reserve(&mut self, size: usize, align: usize) -> usize {
        let align = align.max(1);
        let offset = self.next.div_ceil(align) * align;
        self.next = offset + size;
        offset
    }

    /// Returns the aligned start of the bump allocator region.
    const fn bump_start(&self) -> usize {
        self.next.div_ceil(16) * 16
    }

    /// Renders the WAT data segment declarations.
    fn data_lines(&self) -> String {
        let mut lines = Vec::with_capacity(self.segments.len());
        for (offset, bytes) in &self.segments {
            lines.push(format!(
                "    (data (i32.const {offset}) {})",
                wat_string_literal(bytes)
            ));
        }
        lines.join("\n")
    }
}

/// Renders bytes as a WAT string literal.
fn wat_string_literal(bytes: &[u8]) -> String {
    let mut literal = String::with_capacity(bytes.len() + 2);
    literal.push('"');
    for &byte in bytes {
        match byte {
            b'"' => literal.push_str("\\\""),
            b'\\' => literal.push_str("\\\\"),
            b'\n' => literal.push_str("\\n"),
            b'\r' => literal.push_str("\\r"),
            b'\t' => literal.push_str("\\t"),
            0x20..=0x7e => literal.push(char::from(byte)),
            _ => {
                let _ = write!(literal, "\\{byte:02x}");
            }
        }
    }
    literal.push('"');
    literal
}

/// Compiles the scaffold component WAT into a component binary.
///
/// # Errors
///
/// Returns a message when the generated WAT cannot be compiled.
#[allow(
    clippy::too_many_lines,
    reason = "the generated component template reads best as one literal"
)]
fn compile_component_wat(id: &PluginId) -> Result<(String, Vec<u8>), String> {
    let command_id = format!("{id}:hello");
    let panel_json = format!(
        "{{\"id\":\"panel\",\"title\":\"Hello\",\"root\":{{\"type\":\"stack\",\"direction\":\"vertical\",\"children\":[{{\"type\":\"text\",\"text\":\"Hello from the scaffolded plugin.\",\"role\":\"body\"}},{{\"type\":\"button\",\"label\":\"Say hello\",\"action\":\"{command_id}\"}}]}}}}"
    );

    let mut arena = WatArena::new();
    let (ready_offset, ready_len) = arena.alloc(b"ready", 1);
    let (command_offset, command_len) = arena.alloc(b"hello", 1);
    let (title_offset, title_len) = arena.alloc(b"Hello", 1);
    let (panel_offset, panel_len) = arena.alloc(panel_json.as_bytes(), 1);
    let render_ret = arena.reserve(8, 4);
    let transform_ret = arena.reserve(8, 4);
    let code_ret = arena.reserve(8, 4);
    let process_ret = arena.reserve(12, 4);
    let bump_start = arena.bump_start();
    let data_lines = arena.data_lines();
    let render_ret_len = render_ret + 4;
    let transform_ret_len = transform_ret + 4;
    let code_ret_len = code_ret + 4;
    let process_ret_ptr = process_ret + 4;
    let process_ret_len = process_ret + 8;

    let wat = format!(
        r#"(component
  ;; Minimal painit plugin component generated by `painit plugin new`.
  ;; It logs "ready" and registers a `hello` command (`<plugin-id>:hello`) in init.
  (type $host-ty
    (instance
      (export "log"
        (func (param "level" u32) (param "message" string)))
      (export "register-command"
        (func (param "command-id" string) (param "title" string) (result u32)))
    )
  )
  (import "painit:plugin/host@1.0.0" (instance $host (type $host-ty)))

  ;; The environment module owns linear memory and the canonical ABI allocator
  ;; so the host imports can be lowered before the guest instantiates.
  (core module $env
    (memory (export "memory") 1)
    (global $bump (mut i32) (i32.const {bump_start}))
    (func (export "cabi_realloc")
      (param $old i32) (param $old-size i32) (param $align i32) (param $new-size i32)
      (result i32)
      (local $ptr i32)
      (local.set $ptr
        (i32.and
          (i32.add (global.get $bump) (i32.sub (local.get $align) (i32.const 1)))
          (i32.sub (i32.const 0) (local.get $align))))
      (global.set $bump (i32.add (local.get $ptr) (local.get $new-size)))
      (local.get $ptr)
    )
  )
  (core instance $env-inst (instantiate $env))
  (alias core export $env-inst "memory" (core memory $memory))
  (alias core export $env-inst "cabi_realloc" (core func $realloc))

  (alias export $host "log" (func $host-log))
  (core func $lower-log
    (canon lower (func $host-log) (memory $memory) string-encoding=utf8))
  (alias export $host "register-command" (func $host-register))
  (core func $lower-register
    (canon lower (func $host-register) (memory $memory) string-encoding=utf8))
  (core instance $host-core
    (export "log" (func $lower-log))
    (export "register-command" (func $lower-register))
  )

  (core module $guest
    (import "env" "memory" (memory 1))
    (import "painit:plugin/host@1.0.0" "log"
      (func $log (param i32 i32 i32)))
    (import "painit:plugin/host@1.0.0" "register-command"
      (func $register (param i32 i32 i32 i32) (result i32)))
{data_lines}
    (func (export "init") (result i32)
      (call $log (i32.const 1) (i32.const {ready_offset}) (i32.const {ready_len}))
      (drop
        (call $register
          (i32.const {command_offset}) (i32.const {command_len})
          (i32.const {title_offset}) (i32.const {title_len})))
      (i32.const 0)
    )

    (func (export "run-command") (param $command-ptr i32) (param $command-len i32) (result i32)
      (i32.const 0)
    )

    (func (export "check")
      (param $command-ptr i32) (param $command-len i32)
      (param $active-disc i32) (param $active-ptr i32) (param $active-len i32)
      (result i32)
      (i32.const 0)
    )

    (func (export "render-panel") (result i32)
      (i32.store (i32.const {render_ret}) (i32.const {panel_offset}))
      (i32.store (i32.const {render_ret_len}) (i32.const {panel_len}))
      (i32.const {render_ret})
    )

    (func (export "dispatch-ui-event") (param $event-ptr i32) (param $event-len i32) (result i32)
      (i32.const 0)
    )

    (func (export "transform-markdown") (param $source-ptr i32) (param $source-len i32) (result i32)
      (i32.store (i32.const {transform_ret}) (local.get $source-ptr))
      (i32.store (i32.const {transform_ret_len}) (local.get $source-len))
      (i32.const {transform_ret})
    )

    (func (export "code-blocks") (result i32)
      (i32.store (i32.const {code_ret}) (i32.const {code_ret}))
      (i32.store (i32.const {code_ret_len}) (i32.const 0))
      (i32.const {code_ret})
    )

    (func (export "process")
      (param $language-ptr i32) (param $language-len i32)
      (param $source-ptr i32) (param $source-len i32)
      (param $source-path-ptr i32) (param $source-path-len i32)
      (result i32)
      (i32.store8 (i32.const {process_ret}) (i32.const 0))
      (i32.store (i32.const {process_ret_ptr}) (local.get $source-ptr))
      (i32.store (i32.const {process_ret_len}) (local.get $source-len))
      (i32.const {process_ret})
    )

    (func (export "on-lifecycle") (param $event-ptr i32) (param $event-len i32) (result i32)
      (i32.const 0)
    )
  )

  (core instance $guest-inst
    (instantiate $guest
      (with "env" (instance $env-inst))
      (with "painit:plugin/host@1.0.0" (instance $host-core))
    )
  )

  (alias core export $guest-inst "init" (core func $init-core))
  (type $init-ty (func (result u32)))
  (func $init (type $init-ty) (canon lift (core func $init-core)))
  (export "init" (func $init))

  (alias core export $guest-inst "run-command" (core func $run-core))
  (type $run-ty (func (param "command-id" string) (result u32)))
  (func $run (type $run-ty)
    (canon lift (core func $run-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "run-command" (func $run))

  (alias core export $guest-inst "check" (core func $check-core))
  (type $check-ty
    (func (param "command-id" string) (param "active-path" (option string)) (result bool)))
  (func $check (type $check-ty)
    (canon lift (core func $check-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "check" (func $check))

  (alias core export $guest-inst "render-panel" (core func $render-core))
  (type $render-ty (func (result string)))
  (func $render (type $render-ty)
    (canon lift (core func $render-core)
      (memory $memory)
      string-encoding=utf8))
  (export "render-panel" (func $render))

  (alias core export $guest-inst "dispatch-ui-event" (core func $ui-event-core))
  (type $ui-event-ty (func (param "event" string) (result u32)))
  (func $ui-event (type $ui-event-ty)
    (canon lift (core func $ui-event-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "dispatch-ui-event" (func $ui-event))

  (alias core export $guest-inst "transform-markdown" (core func $transform-core))
  (type $transform-ty (func (param "source" string) (result string)))
  (func $transform (type $transform-ty)
    (canon lift (core func $transform-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "transform-markdown" (func $transform))

  (alias core export $guest-inst "code-blocks" (core func $code-blocks-core))
  (type $code-blocks-ty (func (result (list string))))
  (func $code-blocks (type $code-blocks-ty)
    (canon lift (core func $code-blocks-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "code-blocks" (func $code-blocks))

  (alias core export $guest-inst "process" (core func $process-core))
  (type $process-ty
    (func (param "language" string) (param "source" string) (param "source-path" string)
      (result (result string (error string)))))
  (func $process (type $process-ty)
    (canon lift (core func $process-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "process" (func $process))

  (alias core export $guest-inst "on-lifecycle" (core func $lifecycle-core))
  (type $lifecycle-ty (func (param "event" string) (result u32)))
  (func $lifecycle (type $lifecycle-ty)
    (canon lift (core func $lifecycle-core)
      (memory $memory)
      (realloc $realloc)
      string-encoding=utf8))
  (export "on-lifecycle" (func $lifecycle))
)
"#
    );

    let wasm = wat::parse_str(&wat)
        .map_err(|error| format!("could not compile the scaffold component: {error}"))?;
    Ok((wat, wasm))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use painit_core::{
        Capability, CapabilityGrant, CapabilitySet, DeclarativeUiNode, LifecycleEvent, UiEvent,
    };
    use painit_plugin_host::{
        DeclarativeExtension, EpochWatchdog, PluginHost, PluginLimits, load_descriptor,
    };
    use tempfile::TempDir;

    use super::*;

    fn spec(kind: ScaffoldKind) -> ScaffoldSpec {
        ScaffoldSpec {
            id: "com.example.demo".to_owned(),
            display_name: "Demo Plugin".to_owned(),
            kind,
        }
    }

    fn declarative_kinds() -> [ScaffoldKind; 3] {
        [
            ScaffoldKind::Snippets,
            ScaffoldKind::Theme,
            ScaffoldKind::Keymap,
        ]
    }

    #[test]
    fn scaffold_kind_parse_defaults_and_accepts_all_values() {
        assert_eq!(
            ScaffoldKind::parse(None, None).expect("defaults to snippets"),
            ScaffoldKind::Snippets
        );
        assert_eq!(
            ScaffoldKind::parse(Some("declarative"), None)
                .expect("declarative defaults to snippets"),
            ScaffoldKind::Snippets
        );
        assert_eq!(
            ScaffoldKind::parse(Some("declarative"), Some("snippets")).expect("snippets"),
            ScaffoldKind::Snippets
        );
        assert_eq!(
            ScaffoldKind::parse(None, Some("theme")).expect("theme"),
            ScaffoldKind::Theme
        );
        assert_eq!(
            ScaffoldKind::parse(Some("Declarative"), Some("KeyMap")).expect("case-insensitive"),
            ScaffoldKind::Keymap
        );
        assert_eq!(
            ScaffoldKind::parse(Some("wasm"), None).expect("wasm"),
            ScaffoldKind::Wasm
        );
        assert_eq!(
            ScaffoldKind::parse(Some(" WASM "), None).expect("trimmed wasm"),
            ScaffoldKind::Wasm
        );
    }

    #[test]
    fn scaffold_kind_parse_rejects_invalid_combinations() {
        let wasm_kind = ScaffoldKind::parse(Some("wasm"), Some("snippets"))
            .expect_err("wasm tier rejects declarative kinds");
        assert!(wasm_kind.contains("wasm"));

        assert!(ScaffoldKind::parse(Some("wasm"), Some("theme")).is_err());
        assert!(ScaffoldKind::parse(Some("wasm"), Some("keymap")).is_err());

        let tier = ScaffoldKind::parse(Some("native"), None).expect_err("unknown tier");
        assert!(tier.contains("native"));

        assert!(ScaffoldKind::parse(None, Some("wasm")).is_err());
        assert!(ScaffoldKind::parse(None, Some("plugin")).is_err());
    }

    #[test]
    fn derive_plugin_id_normalizes_names() {
        assert_eq!(derive_plugin_id("My Plugin").expect("id"), "my-plugin");
        assert_eq!(derive_plugin_id("my_plugin").expect("id"), "my-plugin");
        assert_eq!(
            derive_plugin_id("com.example.foo").expect("id"),
            "com.example.foo"
        );
        assert_eq!(
            derive_plugin_id("com.example.My-Plugin").expect("id"),
            "com.example.my-plugin"
        );
        assert_eq!(
            derive_plugin_id("  spaced  name  ").expect("id"),
            "spaced--name"
        );
        assert_eq!(derive_plugin_id("-leading").expect("id"), "leading");
        assert_eq!(derive_plugin_id(".hidden").expect("id"), "hidden");
        assert_eq!(derive_plugin_id("weird@chars!").expect("id"), "weirdchars");
        assert_eq!(derive_plugin_id("My.Plugin").expect("id"), "my.plugin");
    }

    #[test]
    fn derive_plugin_id_rejects_unusable_names() {
        assert!(derive_plugin_id("").is_err());
        assert!(derive_plugin_id("   ").is_err());
        assert!(derive_plugin_id("---").is_err());
        assert!(derive_plugin_id("...").is_err());
        assert!(derive_plugin_id("!!!").is_err());
        assert!(derive_plugin_id("🚀").is_err());
    }

    #[test]
    fn derive_display_name_title_cases_ids() {
        assert_eq!(derive_display_name("my-plugin"), "My Plugin");
        assert_eq!(derive_display_name("com.example.my-plugin"), "My Plugin");
        assert_eq!(derive_display_name("com.example.foo_bar"), "Foo Bar");
        assert_eq!(derive_display_name("widget"), "Widget");
        assert_eq!(derive_display_name("my-http_server"), "My Http Server");
        assert_eq!(derive_display_name("com.example."), "Plugin");
        assert_eq!(derive_display_name(""), "Plugin");
        assert_eq!(derive_display_name("-"), "Plugin");
        assert_eq!(derive_display_name("123-plugin"), "123 Plugin");
    }

    #[test]
    fn scaffold_files_include_readme_and_matching_manifest_for_every_kind() {
        let kinds = [
            ScaffoldKind::Snippets,
            ScaffoldKind::Theme,
            ScaffoldKind::Keymap,
            ScaffoldKind::Wasm,
        ];
        for kind in kinds {
            let files = scaffold_files(&spec(kind)).expect("scaffold files should build");
            let readme = files
                .iter()
                .find(|(path, _)| path == "README.md")
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
                .expect("README.md should exist");
            let manifest = files
                .iter()
                .find(|(path, _)| path == "plugin.toml")
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
                .expect("plugin.toml should exist");

            assert!(readme.contains("painit plugin install <this-folder> --vault <vault>"));
            assert!(readme.contains("painit --dev-plugin <this-folder>"));
            assert!(readme.contains("# Demo Plugin"));
            assert!(!readme.contains('\r'));
            assert!(!manifest.contains('\r'));
            assert!(manifest.contains("id = \"com.example.demo\""));
            assert!(manifest.contains("name = \"Demo Plugin\""));
            assert!(manifest.contains("version = \"0.1.0\""));
            assert!(manifest.contains("api_version = 1"));
            assert!(
                files
                    .iter()
                    .all(|(path, _)| !path.starts_with('/') && !path.contains('\\')),
                "paths must be relative and use `/` separators"
            );
        }
    }

    #[test]
    fn write_scaffold_validates_declarative_plugins() {
        let host = PluginHost::with_watchdog(EpochWatchdog::Manual).expect("plugin host");
        for kind in declarative_kinds() {
            let directory = TempDir::new().expect("temporary directory");
            let target = directory.path().join("demo");
            let spec = spec(kind);

            let written = write_scaffold(&target, &spec).expect("scaffold should write");
            assert!(written.iter().any(|path| path == "README.md"));
            assert!(written.iter().any(|path| path == "plugin.toml"));

            let descriptor = load_descriptor(&target.join("plugin.toml"))
                .expect("generated manifest should validate");
            assert_eq!(descriptor.id().as_str(), spec.id);
            assert_eq!(descriptor.manifest().name, spec.display_name);

            let extension = host
                .load_declarative(&descriptor)
                .expect("generated declarative extension should load");
            match extension {
                DeclarativeExtension::Snippets(pack) => {
                    assert_eq!(kind, ScaffoldKind::Snippets);
                    assert!(
                        pack.snippets
                            .iter()
                            .any(|snippet| snippet.trigger == ";todo")
                    );
                    assert!(pack.snippets.iter().all(|snippet| !snippet.body.is_empty()));
                }
                DeclarativeExtension::Theme(theme) => {
                    assert_eq!(kind, ScaffoldKind::Theme);
                    assert_eq!(theme.name, spec.display_name);
                    assert!(theme.colors.len() >= 4);
                    assert!(theme.colors.values().all(|color| color.starts_with('#')));
                }
                DeclarativeExtension::Keymap(keymap) => {
                    assert_eq!(kind, ScaffoldKind::Keymap);
                    assert_ne!(keymap.bindings.len(), 0);
                    assert!(
                        keymap
                            .bindings
                            .iter()
                            .any(|binding| binding.command.as_str() == "core:new-note")
                    );
                }
            }
        }
    }

    #[test]
    fn write_scaffold_wasm_plugin_instantiates_and_registers_command() {
        let directory = TempDir::new().expect("temporary directory");
        let target = directory.path().join("hello-plugin");
        let spec = ScaffoldSpec {
            id: "com.example.hello-plugin".to_owned(),
            display_name: "Hello Plugin".to_owned(),
            kind: ScaffoldKind::Wasm,
        };

        let written = write_scaffold(&target, &spec).expect("scaffold should write");
        assert!(written.iter().any(|path| path == "component.wat"));
        assert!(written.iter().any(|path| path == "component.wasm"));
        assert!(written.iter().any(|path| path == "README.md"));
        assert!(target.join("component.wat").is_file());
        assert!(target.join("component.wasm").is_file());

        let descriptor = load_descriptor(&target.join("plugin.toml"))
            .expect("generated manifest should validate");
        assert_eq!(descriptor.id().as_str(), spec.id);
        assert_eq!(descriptor.manifest().name, spec.display_name);

        let host = PluginHost::with_watchdog(EpochWatchdog::Manual).expect("plugin host");
        let grant = CapabilityGrant::new(
            descriptor.id().clone(),
            CapabilitySet::new([Capability::CommandsRegister]),
        );
        let mut plugin = host
            .load_wasm(&descriptor, grant, PluginLimits::default())
            .expect("component should instantiate");
        plugin.init().expect("init should succeed");

        assert!(
            plugin.logs().iter().any(|log| log.message == "ready"),
            "init should log ready"
        );
        let commands: Vec<_> = plugin.commands().collect();
        assert_eq!(commands.len(), 1);
        let command_id = format!("{}:hello", spec.id);
        let command = commands.first().expect("one registered command");
        assert_eq!(command.id.as_str(), command_id);
        assert_eq!(command.title, "Hello");

        plugin
            .run_command(&command_id)
            .expect("hello command should run");
        assert!(
            !plugin
                .check_command(&command_id, None)
                .expect("check should succeed"),
            "scaffold check returns false"
        );
    }

    #[test]
    fn wasm_scaffold_exports_declared_behavior() {
        let directory = TempDir::new().expect("temporary directory");
        let target = directory.path().join("behavior");
        let spec = ScaffoldSpec {
            id: "com.example.behavior".to_owned(),
            display_name: "Behavior Plugin".to_owned(),
            kind: ScaffoldKind::Wasm,
        };
        write_scaffold(&target, &spec).expect("scaffold should write");

        // The scaffold manifest requests only command registration, so widen it
        // here to exercise the remaining world exports.
        let manifest_path = target.join("plugin.toml");
        let manifest = fs::read_to_string(&manifest_path).expect("manifest should read");
        let widened = manifest.replace(
            "capabilities = [\"commands:register\"]",
            "capabilities = [\"commands:register\", \"ui:panel\", \"markdown:transform\"]",
        );
        assert_ne!(widened, manifest);
        fs::write(&manifest_path, widened).expect("manifest should update");

        let descriptor = load_descriptor(&manifest_path).expect("manifest should validate");
        let host = PluginHost::with_watchdog(EpochWatchdog::Manual).expect("plugin host");
        let grant = CapabilityGrant::new(
            descriptor.id().clone(),
            CapabilitySet::new([
                Capability::CommandsRegister,
                Capability::UiPanel,
                Capability::MarkdownTransform,
            ]),
        );
        let mut plugin = host
            .load_wasm(&descriptor, grant, PluginLimits::default())
            .expect("component should instantiate");
        plugin.init().expect("init should succeed");

        assert_eq!(
            plugin
                .transform_markdown("# keep me")
                .expect("transform should succeed"),
            "# keep me"
        );
        assert_eq!(
            plugin
                .process_code_block("text", "block body", "note.md")
                .expect("process should succeed"),
            Ok("block body".to_owned())
        );
        assert_eq!(
            plugin
                .code_block_languages()
                .expect("code blocks should succeed"),
            Vec::<String>::new()
        );

        let panel = plugin.render_panel().expect("panel should render");
        assert_eq!(panel.id, "panel");
        assert_eq!(panel.title, "Hello");
        assert!(
            matches!(panel.root, DeclarativeUiNode::Stack { .. }),
            "panel root should be a stack"
        );
        let children: &[DeclarativeUiNode] = match &panel.root {
            DeclarativeUiNode::Stack { children, .. } => children,
            _ => &[],
        };
        assert!(
            children.iter().any(|child| {
                matches!(
                    child,
                    DeclarativeUiNode::Button { action, .. }
                        if action.as_str() == "com.example.behavior:hello"
                )
            }),
            "panel should include the hello button"
        );

        plugin
            .dispatch_ui_event(&UiEvent::TextInputChanged {
                id: "field".to_owned(),
                value: "value".to_owned(),
            })
            .expect("UI event should dispatch");
        plugin
            .on_lifecycle(&LifecycleEvent::IndexUpdated { note_count: 1 })
            .expect("lifecycle event should deliver");
    }

    #[test]
    fn write_scaffold_refuses_existing_paths_and_leaves_them_untouched() {
        let directory = TempDir::new().expect("temporary directory");
        let spec = spec(ScaffoldKind::Snippets);

        let existing_directory = directory.path().join("existing-directory");
        fs::create_dir(&existing_directory).expect("create directory");
        fs::write(existing_directory.join("keep.txt"), "keep me").expect("write marker");

        let error = write_scaffold(&existing_directory, &spec)
            .expect_err("existing directory must be refused");
        assert!(error.contains("already exists"));
        assert_eq!(
            fs::read_to_string(existing_directory.join("keep.txt")).expect("marker stays"),
            "keep me"
        );
        assert!(!existing_directory.join("plugin.toml").exists());

        let existing_file = directory.path().join("existing-file");
        fs::write(&existing_file, "original").expect("write file");
        let error =
            write_scaffold(&existing_file, &spec).expect_err("existing file must be refused");
        assert!(error.contains("already exists"));
        assert_eq!(
            fs::read_to_string(&existing_file).expect("file stays"),
            "original"
        );
    }

    #[test]
    fn write_scaffold_escapes_manifest_strings() {
        let directory = TempDir::new().expect("temporary directory");
        let target = directory.path().join("escaped");
        let spec = ScaffoldSpec {
            id: "com.example.escaped".to_owned(),
            display_name: "Quote \" and \\ backslash".to_owned(),
            kind: ScaffoldKind::Snippets,
        };

        write_scaffold(&target, &spec).expect("scaffold should write");
        let descriptor =
            load_descriptor(&target.join("plugin.toml")).expect("escaped manifest should load");
        assert_eq!(descriptor.manifest().name, spec.display_name);
    }

    #[test]
    fn scaffold_files_reject_invalid_specs_without_creating_targets() {
        let directory = TempDir::new().expect("temporary directory");
        let target = directory.path().join("never-created");

        let invalid_id = ScaffoldSpec {
            id: "Bad Id!".to_owned(),
            display_name: "Bad".to_owned(),
            kind: ScaffoldKind::Snippets,
        };
        assert!(scaffold_files(&invalid_id).is_err());
        assert!(write_scaffold(&target, &invalid_id).is_err());
        assert!(!target.exists());

        let empty_name = ScaffoldSpec {
            id: "com.example.ok".to_owned(),
            display_name: "   ".to_owned(),
            kind: ScaffoldKind::Snippets,
        };
        assert!(scaffold_files(&empty_name).is_err());
    }
}
