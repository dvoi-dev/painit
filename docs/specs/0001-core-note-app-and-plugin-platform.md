# SPEC-0001: Core Note-Taking Application & Plugin Platform

- **Status:** Approved
- **Implementation Status:** Phase 3 automated criteria verified; manual Linux IME/HiDPI/clean-shutdown smoke checks pending
- **Owner:** `@dvoi-dev`
- **Date:** 2026-12-06
- **Related Issues:** None
- **Related ADRs:** [ADR-0001](../adr/0001-repository-structure-and-governance.md), [ADR-0002](../adr/0002-desktop-gui-framework-selection.md), [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md)
- **Target Phase:** Phase 1 (Specification) / Phase 3 (MVP Implementation) per [docs/roadmap.md](../roadmap.md)

## 1. Summary

**painit** is a local-first, plugin-based, pure-Rust desktop Markdown note-taking application inspired by Obsidian. Notes live as ordinary `.md` files in a user-owned filesystem folder (a *vault*), ensuring zero proprietary database lock-in, offline availability, and seamless interoperability with Git and external editors. The desktop client prioritizes **Linux (Wayland and X11)** first while maintaining clean cross-platform support for **Windows** and **macOS**, and exposes a sandboxed, framework-agnostic plugin platform from day one so core workflows and future extensions build on the same public extension contract.

## 2. Goals & Non-Goals

### Goals
- **Local plain-text vault:** Open, create, and switch local folder vaults containing plain `.md` files and a `.painit/` workspace metadata directory with crash-safe atomic writes.
- **Keyboard-first editing & workspace UX:** Provide a fast Markdown editor (raw source mode and live/rendered preview), `[[wikilinks]]`, backlinks, `#tags`, YAML frontmatter parsing, file tree explorer, tabs, split panes, a Command Palette (`Ctrl+P` / `Ctrl+K`), in-note find/replace, and multi-step undo/redo.
- **Incremental local index & search:** Maintain a fast, rebuildable local index of note titles, aliases, headings, `[[wikilinks]]`, backlinks, `#tags`, and full-text content kept up to date via filesystem watching.
- **First-class plugin platform:** Establish a capability-gated plugin host contract supporting commands, vault/note lifecycle hooks, Markdown AST/render hooks, sidebar/pane views via host-owned declarative UI primitives, themes, and plugin-scoped settings—decoupled from both the GUI toolkit ([ADR-0002](../adr/0002-desktop-gui-framework-selection.md)) and the plugin runtime choice ([ADR-0003](../adr/0003-plugin-architecture-and-runtime.md)).
- **Linux-first desktop quality, cross-platform clean:** Deliver first-class Linux Wayland and X11 behavior (HiDPI scaling, XDG Base Directory compliance, clipboard, international IME/Unicode input) while isolating OS specifics inside `painit-platform` for Windows and macOS.

### Non-Goals (MVP)
- **Proprietary cloud sync or user accounts:** Users sync vaults via their own tools (Git, Syncthing, cloud drives) in MVP.
- **Real-time collaborative editing (CRDT/multiplayer).**
- **Mobile clients (iOS / Android).**
- **Embedded web browsers or JS runtimes:** No Electron, Chromium, WebView2, WebKitGTK, or Node/JS engine, and no binary compatibility with Obsidian JavaScript plugins.
- **Graph View and Infinite Canvas in core MVP:** Interactive Graph View and Canvas are intentionally planned as **first-party plugins (post-MVP)** to exercise and validate the plugin platform's custom view and canvas extension points.

## 3. User Flows & Functional Requirements

### 3.1 Vault Management
1. **Open or create a vault:** On first launch (or via Command Palette / Vault Switcher), the user picks an existing directory or initializes a new vault folder. `painit` initializes `.painit/` configuration files without altering existing `.md` notes.
2. **External filesystem synchronization:** A vault watcher detects notes created, modified, renamed, or deleted outside `painit` and incrementally updates the file tree and search/link index.

### 3.2 Note Authoring, Linking & Navigation
3. **Create, open, edit, and save notes:** Users create notes from the file tree or Command Palette, edit Markdown with full UTF-8 / IME / Unicode support, and persist changes atomically (write temp file + flush + rename) so sudden crashes never leave half-written notes.
4. **Source & live-preview Markdown modes:** Users toggle cleanly between plain Markdown source editing and live/rendered preview.
   - **MVP preview supported subset:** YAML frontmatter & leading UTF-8 BOM stripped, ATX headings (`#`–`######`), paragraphs, horizontal rules (`---`/`***`/`___`), blockquotes (`>`), fenced code blocks (`` ``` ``/`~~~` with optional language label), unordered (`-`/`*`/`+`) and ordered (`1.` to start/interrupt, `N.` to continue) lists with nested indentation, read-only task checkboxes (`- [ ]`, `- [x]`), inline code (`` `...` ``), bold (`**...**`), italic (`*...*`), and clickable `[[wikilinks]]` / `[[target|label]]`.
   - **Deferred beyond MVP preview:** setext headings, standard inline Markdown links (`[text](url)`), images, strikethrough (`~~...~~`), backslash escapes, tables, nested inline formatting, and interactive checkbox toggling.
5. **Wikilinks, backlinks & tags:**
   - Typing `[[` triggers fast fuzzy autocomplete across vault note titles, relative paths, and frontmatter aliases.
   - Following a `[[note]]` or `[[note#heading]]` link opens the target note (or creates it if missing when confirmed).
   - Renaming or moving a note optionally updates incoming `[[wikilinks]]` across the vault atomically.
   - A Backlinks panel displays incoming references with surrounding line context; `#tags` (inline and YAML frontmatter) are indexed and filterable.
6. **Workspace layout & Command Palette:** Users organize open notes in tabs and horizontal/vertical split panes, navigate the file tree with keyboard or mouse, and invoke any core or plugin action from a fuzzy Command Palette (`Ctrl+P` / `Ctrl+K`).
7. **Full-text & quick-switcher search:** Users jump to any note by filename/alias or search full note contents across the vault with line previews.

### 3.3 Plugin Platform (MVP Foundation)
8. **Plugin discovery & lifecycle:** `painit` discovers installed plugins under `.painit/plugins/` (vault-scoped) and the user's XDG/OS plugin directory, validates each plugin manifest and requested capabilities, and allows enabling, disabling, and configuring plugins cleanly without restarting the vault unless required.
9. **Host extension capabilities:** Plugins may register:
   - Named commands exposed in the Command Palette and customizable keybindings
   - Vault and note lifecycle hooks (e.g., on note open, save, index update)
   - Markdown parser/transform or decoration hooks
   - Sidebar or tab views described via host-controlled declarative UI primitives (so plugins never depend on concrete GUI toolkit widgets)
   - Custom themes / color palettes and typed plugin settings schemas
10. **Capability security & fault isolation:** Plugins declare required permissions (e.g., `vault:read`, `vault:write`, `commands:register`, `ui:panel`) in their manifest. Unapproved capabilities are denied at runtime, and a panicking or misbehaving plugin is isolated and disabled with a diagnostic notice rather than crashing the host application.

## 4. Edge Cases, Error Handling & Accessibility

- **External modification conflicts:** If a note currently holding unsaved in-memory edits changes on disk externally, `painit` must preserve both versions safely and prompt the user (reload, keep local, or save conflict copy) instead of silently overwriting data.
- **Large vaults (10,000+ notes) & large single files:** Indexing runs asynchronously off the UI thread; editor scrolling and typing remain responsive without holding `std::sync::MutexGuard` across `.await` points or doing blocking `std::fs` inside `async fn`.
- **Broken symlinks, symlink loops & read-only files:** Filesystem traversal guards against cyclic symlinks and propagates permission/IO errors cleanly via typed errors (`thiserror` / `anyhow`) without `.unwrap()`, `.expect()`, or `panic!`.
- **Malformed YAML frontmatter or invalid UTF-8:** Malformed frontmatter degrades gracefully (note remains editable as plain text with a non-fatal parse warning); non-UTF-8 files are surfaced as unsupported/binary rather than panicking.
- **Linux Wayland/X11 & cross-platform considerations:** `painit-platform` encapsulates XDG Base Directory resolution, native file/folder pickers, clipboard integration, and OS path normalization across Linux (Wayland/X11), Windows, and macOS.
- **Accessibility & keyboard navigation:** All primary workspace actions (file tree, tabs, split focus, editor, backlinks, command palette, plugin settings) must be reachable by keyboard alone, respect system/high-contrast theme tokens, and expose semantic labels/focus traversal (AccessKit or native toolkit equivalent per [ADR-0002](../adr/0002-desktop-gui-framework-selection.md)).

## 5. Architecture & Crate Impact

Responsibilities map cleanly to the layered workspace defined in [docs/architecture/overview.md](../architecture/overview.md):

- **`painit-core` (100% UI-free & runtime-agnostic):**
  - Vault domain model, note/frontmatter/Markdown parser & `[[wikilink]]`/`#tag` extractor, incremental search & backlink graph index, workspace pane/tab state model, atomic write/rename coordinator, and runtime-agnostic plugin host traits, manifest validation, and permission policy types.
- **`painit-platform` (OS isolation):**
  - XDG / Windows / macOS config, cache, and plugin directories; filesystem watcher adapter; atomic file persistence adapter; native folder/file dialogs and clipboard helpers where separate from GPUI.
- **`painit-plugin-host` (Hybrid plugin runtime, governed by [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md)):**
  - Declarative `TOML`/`JSON` theme/keymap/snippet loaders and sandboxed WebAssembly Component Model (`wasmtime` + WIT) runtime enforcing `painit-core` capability permissions (zero GUI dependencies).
- **`painit-ui` (presentation only, built on GPUI per [ADR-0002](../adr/0002-desktop-gui-framework-selection.md)):**
  - Editor view (source + live preview), file explorer, tabs & split panes, Command Palette, backlinks/tags/search panels, plugin manager & settings UI, and GPUI renderer for host-defined declarative plugin UI primitives.
- **`painit-app` (composition root):**
  - Startup configuration, tracing initialization, concrete platform + `painit-plugin-host` + GPUI wiring, and top-level typed error boundary.

## 6. Acceptance Criteria & Verification Plan

All items below must be verified before marking **SPEC-0001** as **Implemented** per [docs/rules/definition-of-done.md](../rules/definition-of-done.md):

- [x] [ADR-0002](../adr/0002-desktop-gui-framework-selection.md) (**GPUI**) and [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md) (**Hybrid Wasm + Declarative**) are **Accepted** before Phase 2 workspace bootstrapping begins.
- [x] Unit tests in `painit-core` verify Markdown frontmatter/wikilink/tag parsing, backlink indexing, atomic conflict detection, and plugin capability enforcement in headless CI.
- [x] Integration tests in `tests/` verify end-to-end vault loading, external file watching, note rename link-updating, and sample plugin command/UI registration.
- [ ] Linux (Wayland and X11) smoke verification confirms launch, HiDPI rendering, IME/Unicode text entry, keyboard-only navigation, and clean shutdown; Windows and macOS targets build and pass CI/smoke checks per Phase 3/4 criteria.
- [x] Zero production `.unwrap()`, `.expect()`, `panic!`, `dbg!()`, boolean function parameters (`max-fn-params-bools = 0`), or undocumented `unsafe` blocks.
- [ ] `./scripts/check-repo.sh`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-targets`, and `cargo deny check` pass with zero skipped assertions.

### Phase 3 Verification Evidence

- **Automated (2026-12-06):** `./scripts/check-repo.sh`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace --all-targets`, `cargo test --workspace --doc`, and `cargo deny check` pass, including regression coverage for conflict-baseline preservation on reopen and dirty deletion/rename preservation.
- **Desktop smoke (2026-12-06, X11 under XWayland and native Wayland launch):** The app launches and renders the vault shell; startup focus lands in the file tree, which supports arrow selection, Enter-to-open, and `Ctrl+G`/`Focus: Files` refocus even after collapsing the sidebar or switching it to Search, with focus returning to the workspace when the tree is hidden and the file selection following the active note; preview tabs keep `Ctrl+B`/`Ctrl+G`/`Ctrl+E` dispatching by moving focus from the unrendered editor to the workspace root; modal backdrops block clicks from reaching the file tree and editor behind them, and workspace shortcuts are ignored while a dialog or palette is open with focus restored to the overlay input; source editing and `Ctrl+S` save mutate the Markdown file; preview renders headings and clickable `[[wikilinks]]`; command palette, quick switcher, wikilink autocomplete, split panes, plugin manager, plugin enable/disable with arrow-key selection, `Ctrl+3` conflict copy, `Ctrl+1` deletion-conflict discard, conflict-overlay exclusivity against `Ctrl+P`, and the external-modification conflict dialog were exercised.
- **Still manual / known limits:** HiDPI visual inspection, real input-method (IME) composition, clean window-manager shutdown on both Wayland and X11, the Windows/macOS CI smoke matrix, and arrow-key traversal of backlink/tag rows (note access there remains available through Quick Switcher and the Command Palette).
