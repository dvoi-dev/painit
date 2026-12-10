<p align="center">
  <img src="assets/branding/painit-logo.svg" alt="painit logo" width="128" height="128" />
</p>

# painit

**painit** is a local-first, plugin-based, pure-Rust desktop Markdown note-taking application inspired by Obsidian, with a primary focus on **Linux (Wayland and X11)** and clean cross-platform support for **Windows** and **macOS**. The GitHub remote remains `dvoi-dev/dvoix` until the repository itself is renamed.

> **Project Status:** **Phase 3 — Desktop MVP (In Progress).**
> [SPEC-0001](docs/specs/0001-core-note-app-and-plugin-platform.md) is **Approved**, [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md) (**GPUI**) is **Accepted**, and [ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md) (**Hybrid: `wasmtime` + WIT & declarative manifests**) is **Accepted**. The Phase 2 workspace under `crates/` is bootstrapped per [docs/architecture/overview.md](docs/architecture/overview.md).

## Key Entry Points

- **AI Agents & Contributors Start Here:** [AGENTS.md](AGENTS.md)
- **User Guide:** [docs/user/README.md](docs/user/README.md)
- **Documentation Hub:** [docs/README.md](docs/README.md)
- **Project Roadmap:** [docs/roadmap.md](docs/roadmap.md)
- **Architecture Overview:** [docs/architecture/overview.md](docs/architecture/overview.md)
- **Contributing Guide:** [CONTRIBUTING.md](CONTRIBUTING.md)
- **Security Policy:** [SECURITY.md](SECURITY.md)
- **Changelog:** [CHANGELOG.md](CHANGELOG.md)

## Repository Layout

| Path | Purpose | Reference |
| --- | --- | --- |
| `AGENTS.md` | Master entry point, reading order, and non-negotiable rules | [AGENTS.md](AGENTS.md) |
| `docs/rules/` | Normative engineering, Git/PR, DoD, and agent SOPs | [docs/rules/engineering-standards.md](docs/rules/engineering-standards.md) |
| `docs/architecture/` | Layered Rust workspace architecture blueprint | [docs/architecture/overview.md](docs/architecture/overview.md) |
| `docs/adr/` | Architecture Decision Records (ADRs) and templates | [docs/adr/README.md](docs/adr/README.md) |
| `docs/specs/` | Product and feature specifications | [docs/specs/README.md](docs/specs/README.md) |
| `docs/user/` | End-user guide: vaults, editing, Markdown, search, graph, canvas, Bases, PDF, and keys | [docs/user/README.md](docs/user/README.md) |
| `crates/` | Rust workspace crates (`painit-core`, `painit-platform`, `painit-plugin-host`, `painit-rich`, `painit-ui`, `painit-app`) | [crates/README.md](crates/README.md) |
| `vendor/` | Legacy compatibility shims for upstream crate breakages (currently unused) | [vendor/xattr/README.md](vendor/xattr/README.md) |
| `assets/` | Icons, fonts, and desktop application media resources | [assets/README.md](assets/README.md) |
| `tests/` | Workspace-level end-to-end and cross-crate integration tests | [tests/README.md](tests/README.md) |
| `scripts/` | Repository hygiene and automation scripts | [scripts/README.md](scripts/README.md) |
| `.plans/` | Tracked Wave 2 execution plans for cross-device agent handoffs | [.plans/README.md](.plans/README.md) |
| `.github/` | Issue forms, PR template, CODEOWNERS, Dependabot, and CI workflows | [.github/PULL_REQUEST_TEMPLATE.md](.github/PULL_REQUEST_TEMPLATE.md) |

## Quick-Start Repository Check

Before opening a pull request—or after editing any documentation or repository configuration—run the repository hygiene check:

```bash
./scripts/check-repo.sh
```

This verifies required files and directories, shell script syntax, TOML/YAML configuration validity, LF line endings, and internal Markdown link resolution. See [scripts/README.md](scripts/README.md) for details.

## Building from Source

The workspace pins Rust `1.100` in `rust-toolchain.toml` (GPUI's MSRV) and
fetches `gpui` and `gpui_platform` from Zed's `zed-industries/gpui` Git
repository at a pinned revision. A C/C++ toolchain, `pkg-config`, Fontconfig,
the Wayland/X11 development headers, `xkbcommon`, Vulkan, and `nasm` are
required on Linux; CI installs the same set.

On a minimal Linux image without `pkg-config`, Fontconfig is linked at runtime
instead:

```bash
RUST_FONTCONFIG_DLOPEN=1 cargo build
```

## Command Line and URIs

`painit` takes a vault folder, a file inside one, or a `painit://` URI:

```bash
painit ~/Vault
painit ~/Vault/Daily/2026-12-09.md
painit --note "Daily/2026-12-09"
painit "painit://open?file=Daily%2F2026-12-09"
painit --search "tag:project"
painit --help
```

A second launch on a vault that is already open hands the note or URI to that
window and raises it; `--new-window` opts out. `obsidian://` URIs are accepted
with the same open/new/search grammar. `assets/linux/painit.desktop` is the
desktop-entry template, including the `painit://` scheme handler.

## Governance & Engineering Floor

- **English-only repository:** All documentation, code, comments, commit messages, and issues are written in clear English.
- **ADR-first & Spec-first:** Architectural choices require an accepted ADR ([docs/adr/README.md](docs/adr/README.md)); product features require an approved spec ([docs/specs/README.md](docs/specs/README.md)) before implementation begins.
- **Git & PR conventions:** Trunk-based workflow on `main`, branches named `<type>/<short-kebab-description>`, and Conventional Commits (`feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `ci`, `build`, `perf`, `style`, `revert`). See [docs/rules/workflow-and-git.md](docs/rules/workflow-and-git.md).
- **Strict Rust floor:** Zero production `.unwrap()`, `.expect()`, or `panic!`; zero boolean function parameters (`max-fn-params-bools = 0`); mandatory `// SAFETY:` comments on `unsafe`; mandatory `reason = "..."` on `#[allow(...)]`; no silent lossy `as` casts; no `MutexGuard` held across `.await`; no `dbg!()` in production; and single `RUSTC_WRAPPER` policy. See [docs/rules/engineering-standards.md](docs/rules/engineering-standards.md).
