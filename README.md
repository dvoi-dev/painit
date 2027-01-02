<p align="center">
  <img src="assets/branding/painit-logo.svg" alt="painit logo" width="128" height="128" />
</p>

<h1 align="center">painit</h1>

<p align="center">
  A fast, local-first, plugin-based Markdown notebook for the desktop, written in pure Rust.
</p>

<p align="center">
  <a href="https://github.com/DamavoiZ/painit/releases/latest">Download</a> ·
  <a href="docs/user/README.md">User guide</a> ·
  <a href="docs/roadmap.md">Roadmap</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

**painit** keeps your notes as ordinary `.md` files in a folder you own, reads and writes them in place, and never needs an account or a network connection. It reads Obsidian Flavored Markdown and opens existing Obsidian vaults, so you can try it on a folder you already have.

It is built on [GPUI](https://github.com/zed-industries/gpui) with no webview and no embedded JavaScript runtime. Linux (Wayland and X11) comes first; Windows and macOS are kept possible. painit is pre-1.0, so defaults and command coverage can still change.

## Highlights

- **Your files, your folder.** A vault is any folder of Markdown files. There is no import step and no hidden database. Optional [age encryption](docs/user/vaults.md) locks single notes or whole folders.
- **Three ways to edit.** Source mode, Live Preview, and Reading view, with smart lists, tables, optional [Vim key bindings](docs/user/editing.md#vim-mode), and file recovery through [local history snapshots](docs/user/file-recovery.md).
- **Linked thinking.** `[[wikilinks]]`, block references, embeds, `#tags`, backlinks, and a global and local [graph view](docs/user/graph.md).
- **Rich content.** Callouts, footnotes, math, [Mermaid diagrams](docs/user/markdown.md), syntax-highlighted code, an in-app [PDF viewer](docs/user/pdf.md) with annotations, and [slides](docs/user/slides.md) straight from a note.
- **Visual and structured views.** Infinite [Canvas](docs/user/canvas.md) boards and [Bases](docs/user/bases.md) database views over your notes' properties, including charts.
- **Search and commands.** Full-text [search syntax](docs/user/search-and-commands.md), a quick switcher, a command palette, and [customizable hotkeys](docs/user/hotkeys.md).
- **Plugins you can trust.** Zero-code declarative [plugins](docs/user/plugins.md) (themes, keymaps, snippets) and sandboxed WebAssembly components that only get the capabilities you grant. The [plugin SDK](docs/plugin-sdk.md) and `painit plugin new` get you started.
- **Themes and CSS snippets.** Ship a [theme](docs/user/themes.md) or tweak the look with snippets, per vault.
- **Built for scripting and agents.** A [CLI and MCP server](docs/user/agent-access.md) answer queries from the running window's live index; writes are a separate, off-by-default opt-in.
- **Backup and publish.** [ZIP backup and restore](docs/user/backup-and-export.md), a static HTML export of the whole vault, and an optional [Git manager](docs/user/git.md) for version history.
- **Accessible.** Screen reader support through AccessKit, keyboard focus traversal, and visible focus rings ([details](docs/user/accessibility.md)).

### Fast and light

In a [measured comparison](docs/performance/obsidian-vs-painit.md) on a 2,000-note vault, painit had a usable vault in 0.58 s after a cold start (Obsidian: 2.57 s) and an idle memory footprint of 173 MB PSS (Obsidian: 412 MB). The harness is in [`bench/`](bench/obsidian-vs-painit/) so you can run it yourself.

### Out of scope

Cloud sync, user accounts, real-time collaboration, mobile apps, and an embedded browser or JavaScript runtime are not planned. A [self-hosted sync server](docs/roadmap.md) for your own vaults is on the roadmap.

## Install

### Prebuilt (Linux x86_64)

Download the `.AppImage` or the `.tar.gz` from the [latest release](https://github.com/DamavoiZ/painit/releases/latest). Each file has a matching `.sha256` checksum.

```bash
sha256sum -c painit-<version>-linux-x86_64.AppImage.sha256
chmod +x painit-<version>-linux-x86_64.AppImage
./painit-<version>-linux-x86_64.AppImage
```

### Arch Linux

A `PKGBUILD` that builds `painit-git` from `main` lives in [`assets/linux/arch`](assets/linux/README.md#arch-linux-package):

```bash
cd assets/linux/arch
makepkg -si
```

### From source

The workspace needs Rust `1.100` or newer (GPUI's MSRV), uses the stable toolchain, and fetches `gpui` and `gpui_platform` from Zed's `zed-industries/gpui` Git repository at a pinned revision. A C/C++ toolchain, `pkg-config`, Fontconfig, the Wayland/X11 development headers, `xkbcommon`, Vulkan, and `nasm` are required on Linux; CI installs the same set.

```bash
cargo run -p painit-app --bin painit --release
```

On a minimal Linux image without `pkg-config`, Fontconfig is linked at runtime instead:

```bash
RUST_FONTCONFIG_DLOPEN=1 cargo build
```

To build a release binary and install it with the desktop entry, AppStream metadata, icons, and licenses into `~/.local`, run:

```bash
./scripts/install.sh
```

`--prefix DIR` chooses another prefix and `--uninstall` removes the installed files.

## Quick start

1. Start `painit`. On a first run the welcome screen asks for a vault folder: pick one with **Browse…**, or type a path. A missing folder is created as a new vault; an existing folder is opened and indexed.
2. Press `Ctrl+P` for the command palette and `Ctrl+O` for the quick switcher (`Cmd` instead of `Ctrl` on macOS).
3. Read [Getting started](docs/user/getting-started.md) for the workspace layout and settings.

### Command line and URIs

`painit` takes a vault folder, a file inside one, or a `painit://` URI:

```bash
painit ~/Vault
painit ~/Vault/Daily/2026-12-09.md
painit --note "Daily/2026-12-09"
painit "painit://open?file=Daily%2F2026-12-09"
painit --search "tag:project"
painit capture "Call the bank tomorrow"
painit backup ~/backups/vault.zip --vault ~/Vault
painit restore ~/backups/vault.zip ~/Vault-restored
painit export-html ~/Vault-html --vault ~/Vault
painit --help
```

With no vault argument, `painit` reopens the last vault. A second launch on a vault that is already open hands the note or URI to that window and raises it; `--new-window` opts out. `obsidian://` URIs are accepted with the same open/new/search grammar. `assets/linux/painit.desktop` is the desktop-entry template, including the `painit://` scheme handler.

## Project layout

painit is a Cargo workspace of small crates with strictly inward dependencies, so the core is testable without a window or a GPU.

| Crate | Role |
| --- | --- |
| [`painit-core`](crates/painit-core) | Vault and note models, Markdown parser, search and backlink index, workspace state, plugin ports |
| [`painit-platform`](crates/painit-platform) | OS integration: paths, file watching, atomic writes, caches, encryption keys |
| [`painit-plugin-host`](crates/painit-plugin-host) | Declarative plugin loaders and the sandboxed WebAssembly runtime |
| [`painit-highlight`](crates/painit-highlight) | Prism-compatible syntax highlighting |
| [`painit-rich`](crates/painit-rich) | Math, Mermaid, and PDF engines |
| [`painit-ui`](crates/painit-ui) | GPUI views, theming, and rendering |
| [`painit-app`](crates/painit-app) | The `painit` binary and composition root |

See the [architecture overview](docs/architecture/overview.md) and the [architecture decision records](docs/adr/README.md) for the reasoning behind these boundaries.

## Documentation

- [User guide](docs/user/README.md) for every feature and setting
- [Plugin SDK](docs/plugin-sdk.md) for writing declarative and Wasm plugins
- [Roadmap](docs/roadmap.md) for what is still to come
- [Changelog](CHANGELOG.md) for what changed in each release
- [Architecture](docs/architecture/overview.md)

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) first. It covers setup, pull requests, commits, review, and the engineering standards. [AGENTS.md](AGENTS.md) holds the rules for the owner's automated agents. Architecture changes are recorded as [ADRs](docs/adr/README.md). Report security problems privately as described in [SECURITY.md](SECURITY.md).

## License

painit is licensed under the [MIT License](LICENSE). Adapted and bundled third-party work keeps its own license; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). The license texts of the Rust dependencies are in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
