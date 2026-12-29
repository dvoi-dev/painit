<p align="center">
  <img src="assets/branding/painit-logo.svg" alt="painit logo" width="128" height="128" />
</p>

# painit

**painit** is a local-first, plugin-based desktop Markdown note-taking app in pure Rust, inspired by Obsidian. Linux (Wayland and X11) comes first; Windows and macOS are kept possible. Notes stay ordinary `.md` files in a folder you own.

Cloud sync, user accounts, real-time collaboration, mobile apps, and an embedded browser or JavaScript runtime are out of scope.

- [User guide](docs/user/README.md)
- [Upcoming features](docs/roadmap.md)
- [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md) and [rules for agents](AGENTS.md)
- [Architecture](docs/architecture/overview.md)
- [Security policy](SECURITY.md)

## Building from Source

The workspace needs Rust `1.100` or newer (GPUI's MSRV), uses the stable
toolchain, and fetches `gpui` and `gpui_platform` from Zed's `zed-industries/gpui` Git
repository at a pinned revision. A C/C++ toolchain, `pkg-config`, Fontconfig,
the Wayland/X11 development headers, `xkbcommon`, Vulkan, and `nasm` are
required on Linux; CI installs the same set.

On a minimal Linux image without `pkg-config`, Fontconfig is linked at runtime
instead:

```bash
RUST_FONTCONFIG_DLOPEN=1 cargo build
```

To build a release binary and install it with the desktop entry, AppStream
metadata, icons, and licenses into `~/.local`, run:

```bash
./scripts/install.sh
```

`--prefix DIR` chooses another prefix and `--uninstall` removes the installed
files.

## Command Line and URIs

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

With no vault argument, `painit` reopens the last vault; on a first run it
shows the welcome screen with the recent-vault list and a native folder picker.

A second launch on a vault that is already open hands the note or URI to that
window and raises it; `--new-window` opts out. `obsidian://` URIs are accepted
with the same open/new/search grammar. `assets/linux/painit.desktop` is the
desktop-entry template, including the `painit://` scheme handler.

## License

painit is licensed under the [MIT License](LICENSE). Adapted and bundled third-party work keeps its own license; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). The license texts of the Rust dependencies are in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
