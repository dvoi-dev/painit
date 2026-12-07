# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Binding Versioning & Release Policy in `docs/rules/workflow-and-git.md` §7 (lockstep workspace SemVer, decoupled plugin `api_version`, `v0.1.0`/`v0.2.0`/`v0.3.0` release targets, and release PR/tag checklist) plus tracked Wave 2 execution plans under `.plans/` (replacing completed Wave 1 plans `01`–`05`).
- Phase 3 GPUI desktop workspace in `dvoix-ui`: vault open/create/switch flow with background indexing, collapsible Files/Search/Tags sidebar, backlinks and plugin sidebar, multi-tab split panes, keyboard-first Markdown source editor with IME composition, selection, find/replace, and bounded undo/redo, rendered live preview for headings/lists/task checkboxes/fenced code/blockquotes/clickable `[[wikilinks]]`, fuzzy Command Palette (`Ctrl+P`) and Quick Note Switcher (`Ctrl+K`), plugin manager with capability display and enable/disable toggles, declarative plugin panel renderer routing UI events back to the plugin host, and external-modification conflict banners with reload/keep-local/save-copy choices.
- Phase 3 `dvoix-app` composition root: concrete `DesktopBackend` over `dvoix-platform` (`FsVault` persistence/scanning and debounced watcher feed), `dvoix-plugin-host` discovery and capability-gated Wasm lifecycle, tracing initialization, XDG plugin-directory resolution, optional startup vault from the CLI or `DVOIX_VAULT`, and GPUI window lifecycle with typed error propagation.
- End-to-end `app_e2e_session` integration tests covering vault indexing, search, quick switch, backlinks, tags, save, external-edit conflicts, conflict copies, rename-driven `[[wikilink]]` rewrites, conflict-baseline preservation on reopen, and dirty deletion/rename preservation.
- Unit tests for the GPUI theme token parser, Markdown preview block parsing, declarative plugin panel validation, and fuzzy Command Palette scoring.

- Phase 3 `dvoix-plugin-host` hybrid runtime: `plugin.toml` discovery with canonicalized entry-point confinement and bounded identifiers, Tier 1 `TOML`/`JSON` theme/keymap/snippet loaders, a `wasmtime` Component Model host defined by `wit/dvoix-plugin.wit`, full `DeclarativeUiNode` panel trees with UI-event dispatch, typed/filtered lifecycle delivery, default-deny capability grants, bounded guest-string/diagnostic/output retention, per-instance fuel/epoch/memory/table limits, and typed trap/fuel/capability quarantine that keeps misbehaving plugins from crashing the host.
- Plugin-host integration fixtures and tests for declarative themes/keymaps/snippets, manifest escape and duplicate detection, a sample Wasm component that registers a command and renders a declarative panel, capability-denied writes, fuel exhaustion, and panic/trap isolation.
- Phase 3 `dvoix-platform` adapters: XDG/Windows/macOS config, cache, data, and plugin directory resolution; validated `.dvoix` vault metadata layout with symlink-escape rejection; crash-safe atomic note writes reporting SHA-256 digests and mtime metadata; atomic no-replace renames with filesystem fallback; recursive scanning with `.git`/`.dvoix` exclusions and typed symlink-loop, permission, and non-UTF-8 diagnostics; a debounced `notify` vault watcher with tracker-based rename pairing, directory-prefix rewrites, split-directory rescan fallback, moved-out directory cleanup, and typed create/modify/rename/remove changes; and Linux Wayland/X11 session detection with non-GUI folder-picker and clipboard ports.
- Platform watcher and persistence dependencies: `notify`, `rustix`, `tempfile`, and `tracing` for `dvoix-platform`.
- Phase 3 `dvoix-core` implementation: validated vault/note models with SHA-256 content digests, YAML frontmatter and Markdown heading/`[[wikilink]]`/`#tag` parsing, an incremental search and backlink index, workspace tabs/split panes with snapshot undo/redo, external-modification conflict tracking, vault-wide rename link planning, storage/scanner/change-event ports, and runtime-agnostic plugin manifests, capability policy, command registry, lifecycle payloads, and declarative UI primitives.
- Core parser and indexing dependencies: `serde`, `serde_yaml_ng`, and `sha2`, with `serde_json` for headless contract tests; `dvoix-core` still has zero GUI, OS-GUI, or WebAssembly runtime dependencies.
- Phase 2 Rust workspace bootstrap: root `Cargo.toml`, committed `Cargo.lock`, shared `[workspace.package]`/`[workspace.dependencies]`, and strict `[workspace.lints]` inherited by every crate.
- Initial five-crate skeletons: `dvoix-core` (domain types and service ports), `dvoix-platform` (OS-standard paths), `dvoix-plugin-host` (`wasmtime` component-model engine), `dvoix-ui` (GPUI presentation shell), and `dvoix-app` (binary composition root).
- Minimal GPUI desktop window that launches on Linux Wayland/X11 through Vulkan and exits cleanly without production panics.
- Dependabot `cargo` ecosystem updates for the new Rust workspace.
- Phase 1 product specification ([SPEC-0001](docs/specs/0001-core-note-app-and-plugin-platform.md), **Approved**) defining the local-first, plugin-based Markdown note-taking desktop application (Linux Wayland/X11 primary focus, cross-platform Windows and macOS).
- Accepted desktop GUI framework decision (**GPUI**) in [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md).
- Accepted hybrid plugin architecture decision (declarative `TOML`/`JSON` manifests + WebAssembly Component Model via `wasmtime` + WIT) in [ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md), introducing the `dvoix-plugin-host` crate in [docs/architecture/overview.md](docs/architecture/overview.md).
- Initial Phase 0 repository structure and directory layout (`crates/`, `assets/`, `tests/`, `scripts/`, `docs/`).
- Project entrypoints and governance documentation (`README.md`, `AGENTS.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`).
- Engineering, workflow, Definition of Done, and AI agent rules under `docs/rules/`.
- Architecture overview (`docs/architecture/overview.md`), roadmap (`docs/roadmap.md`), ADR index/templates/initial records (`docs/adr/0001-repository-structure-and-governance.md`, `docs/adr/0002-desktop-gui-framework-selection.md`), and specification templates (`docs/specs/`).
- Tooling and hygiene configurations (`.gitignore`, `.editorconfig`, `.gitattributes`, `rustfmt.toml`, `clippy.toml`, `deny.toml`).
- Repository verification script (`scripts/check-repo.sh`) and scripting documentation (`scripts/README.md`).
- GitHub governance and CI workflows (`.github/CODEOWNERS`, `.github/PULL_REQUEST_TEMPLATE.md`, `.github/ISSUE_TEMPLATE/`, `.github/dependabot.yml`, `.github/workflows/ci.yml`, `.github/workflows/pr-hygiene.yml`).

### Changed

- CI GitHub Actions bumped: `actions/checkout` v4 → v7 and `amannn/action-semantic-pull-request` v5 → v6 (Node.js 24 runtimes; both workflows use `pull_request`, so the v7 fork-checkout restriction for `pull_request_target`/`workflow_run` does not apply). Supersedes Dependabot PRs #1 and #2.
- `dvoix-ui::launch_app` now takes a `UiBackend` implementation plus `AppOptions` instead of opening an empty placeholder window, keeping operating-system and plugin-runtime access inside `dvoix-app` while `dvoix-ui` remains presentation-only.
- `dvoix-ui` now depends on `tracing` for diagnostics and `unicode-segmentation` for grapheme-aware cursor movement; it still has no dependency on `dvoix-platform`, `dvoix-plugin-host`, or `wasmtime`.

- Added `CC0-1.0` and `NCSA` to the [deny.toml](deny.toml) allowlist and scoped `MPL-2.0` exceptions for the unmodified GPUI transitive crates `option-ext`, `dwrote`, and build-only `cbindgen`.
- Updated the CI `rust-checks` job to install the Linux font, Wayland, X11/XCB, `xkbcommon`, Vulkan, and `nasm` development packages required to build GPUI.
- Synchronized Phase 2 completion status across `AGENTS.md`, `README.md`, `crates/README.md`, [docs/README.md](docs/README.md), [docs/architecture/overview.md](docs/architecture/overview.md), and the [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md)/[ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md) follow-ups.

### Fixed

- Conflict handling now preserves real work: reopening a conflicted note no longer resets its load-time digest, every watcher conflict is queued instead of only the first, dirty drafts survive external deletion or rename until the user resolves them, and note renames happen before `[[wikilink]]` rewrites so links never point at a note that failed to rename.
- Deletion conflicts now offer discard, recreate-local, and save-copy resolutions and report the discard in the status line; failed or partially applied link rewrites roll back the file rename; and an unresolved conflict blocks competing overlays, saves, sidebar toggles, tab changes, splits, preview toggles, and link creation while holding keyboard focus for `Ctrl+1`/`Ctrl+2`/`Ctrl+3`. Every modal backdrop now occludes mouse input so clicks outside a dialog cannot reach the file tree, editor, toolbar, or plugin panels behind it, and workspace shortcuts are ignored while any overlay is open so focus stays with the dialog, palette, settings, or welcome input.
- The file tree is keyboard navigable: startup focus lands there when no note is open, `Ctrl+G` or the `Focus: Files` palette command opens the left sidebar on the Files tab and returns focus, arrow keys plus Enter select and open notes, and the selection follows the active note while pruning notes removed or renamed on disk. Hiding the sidebar or switching it to Search/Tags moves focus back to the editor or workspace so shortcuts such as `Ctrl+B` and `Ctrl+G` keep working. Preview tabs hand focus to the workspace root instead of leaving it in the unrendered editor, and hiding the right sidebar moves focus out of plugin text inputs. Tab switching remains available through `Ctrl+Tab`/`Ctrl+Shift+Tab`, the palette, and the tab strip.
- Plugin theme enable/disable now recomputes the active theme immediately, conflict choices are reachable with `Ctrl+1`/`Ctrl+2`/`Ctrl+3`, plugin settings support arrow-key selection and `Enter` toggling, and previous-tab cycling wraps from the first tab to the last.

- Fixed the GPUI transitive `xattr 0.2.3` build failure on Linux after `libc` 0.2.190 removed `ENOATTR` by adding a small `vendor/xattr` compatibility shim forwarding to `xattr` 1.x.
- Fixed an X11 window-close panic (`RefCell already borrowed` inside GPUI 0.2.2) by scheduling application quit after the X11 event-dispatch borrow is released; both Wayland and X11 now open, close, and exit `0`.
