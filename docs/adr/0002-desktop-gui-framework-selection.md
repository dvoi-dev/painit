# ADR-0002: Pure-Rust Desktop GUI Framework Selection

- **Status:** Accepted
- **Date:** 2026-12-06
- **Deciders:** `@dvoi-dev`
- **Related Issues / Specs:** [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md); [ADR-0001](0001-repository-structure-and-governance.md); [ADR-0003](0003-plugin-architecture-and-runtime.md)

## Context

**painit** is a local-first, plugin-based, pure-Rust desktop Markdown note-taking application ([SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md)). Per [ADR-0001](0001-repository-structure-and-governance.md) and [docs/roadmap.md](../roadmap.md), the desktop GUI stack shapes `crates/painit-ui`, `crates/painit-app`, Markdown editor rendering, split-pane layout, plugin-contributed views, asset bundling, accessibility, and cross-platform packaging.

> **Decision Recorded:** **GPUI** (`Apache-2.0`) is accepted as the desktop GUI framework for **painit**, unblocking Phase 2 workspace bootstrapping. All GPUI types remain isolated inside `crates/painit-ui` and `crates/painit-app` so `crates/painit-core` stays 100% UI-free.

## Decision Drivers

1. **Pure-Rust stack:** No embedded browser engines (Electron/Chromium/WebView2/WebKitGTK) and no required JS/TS runtime bridges.
2. **Linux-first fidelity + cross-platform desktop reach:** Primary development and runtime quality on **Linux (Wayland and X11)**—including HiDPI/fractional scaling, clipboard, and international IME/Unicode input—while cleanly supporting **Windows** and **macOS**.
3. **Rich Markdown & text-editing ergonomics:** Smooth scrolling on large notes, precise multi-line cursor/selection behavior, inline live-preview formatting, custom styling, and reliable Unicode/font fallback.
4. **Workspace & plugin UI composability:** Clean support for file trees, multi-tab split panes, a fuzzy Command Palette, custom future canvases (e.g., post-MVP Graph View / Canvas plugins), and runtime rendering of host-controlled declarative plugin UI primitives ([ADR-0003](0003-plugin-architecture-and-runtime.md)).
5. **Architecture isolation:** Must integrate cleanly inside `painit-ui` and `painit-app` while keeping `painit-core` 100% free of GUI/windowing dependencies ([docs/architecture/overview.md](../architecture/overview.md)).
6. **Engineering floor & license compliance:** Compatible with `rustfmt.toml`, `clippy.toml` (`max-fn-params-bools = 0`, zero prod `.unwrap()`), and allowed licenses in [deny.toml](../../deny.toml).
7. **Accessibility & testability:** Screen-reader / accessibility tree support (e.g., AccessKit integration), full keyboard navigation, and deterministic headless testing of presentation state in CI.

## Evaluation Criteria Matrix

Each candidate selected for prototyping in Phase 1 is scored against the criteria below before moving this ADR to **Accepted**:

| Criterion | Weight | Requirement / Measurement Method |
| --- | --- | --- |
| Pure-Rust & No WebView | Mandatory | Zero browser/JS runtime dependencies; clean `cargo-deny` tree |
| License Compliance (`deny.toml`) | Mandatory | Compatible with permissive allowlist in [deny.toml](../../deny.toml) (or explicit ADR exception) |
| Linux Wayland & X11 Quality | High | Native Wayland + X11 launch, fractional HiDPI scaling, IME/clipboard stability |
| Cross-Platform (Windows & macOS) | High | Verified build/render parity across Linux, Windows, and macOS |
| Text Editor & Markdown Live Preview | High | Multi-line selection, IME composition, custom font shaping, smooth large-file scroll |
| Split Panes, Palette & Plugin Views | High | Ergonomics for dynamic split panes, tabs, and host-driven plugin UI nodes |
| Accessibility (a11y) | High | Native or AccessKit tree integration and predictable keyboard focus traversal |
| State & Core Decoupling | High | Clean separation from `painit-core` commands/events without leaking widget types |
| Rendering & Fallback | Medium | GPU backend stability plus software/headless fallback behavior on VMs/CI |
| Ecosystem, Maintenance & Crate Packaging | Medium | Crates.io availability, release stability, API churn risk, compile times |
| UI Testing Story | Medium | Headless state/snapshot/widget testing support in CI |

## Candidate Evaluation Matrix (Phase 1 Assessment)

No candidate is selected or locked in yet. The matrix below summarizes the current architectural trade-offs for **painit** ([SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md)):

| Candidate | Architecture Model | Pure-Rust & Packaging | License Check (`deny.toml`) | Linux (Wayland/X11) & Win/macOS | Text Editing, Markdown & Plugin UI Fit | Key Risks / Trade-Offs |
| --- | --- | --- | --- | --- | --- | --- |
| **iced** | Retained mode (Elm-inspired message passing; `wgpu` / `tiny-skia`, `cosmic-text`) | Pure Rust on crates.io | MIT (`deny.toml` compatible) | Strong Linux Wayland & X11 backing (used by System76 COSMIC); solid Windows & macOS | Mature retained layouts, low idle CPU, good for tabs/trees/command palette and dynamic host-driven plugin widgets | Custom live-preview Markdown editor and heavy text buffer widgets require notable custom work and message-passing boilerplate |
| **GPUI** | GPU-accelerated retained/immediate hybrid (Vulkan / Metal / DirectX) | Pure Rust; verify standalone crate path (`gpui` / `gpui-ce` / GPUI Kit) vs. git/fork pinning | Upstream Zed uses Apache-2.0 for `gpui` (editor crates vary; `gpui-ce` targets MIT/Apache-2.0) — must verify exact dependency tree | Native Linux Wayland & X11 (Vulkan), mature macOS (Metal), actively maturing Windows (DirectX) | Purpose-built for code/text editors, split panes, tabs, command palettes, and high-FPS custom views | Standalone crates.io stability/API churn outside Zed; Vulkan driver requirement; Windows parity needs spike verification |
| **Floem** | Fine-grained reactive signals, retained mode (`vello` / `wgpu` / `tiny-skia`) | Pure Rust on crates.io | MIT / Apache-2.0 (`deny.toml` compatible) | Built for Linux Wayland/X11 (powers Lapce); supports Windows & macOS | Specifically built for fast text editing and complex editor chrome with fine-grained signal updates | Smaller community and sparser documentation; advanced patterns often require inspecting Lapce source |
| **egui (`eframe`)** | Immediate mode (`glow` / `wgpu`, `winit`) | Pure Rust on crates.io | MIT / Apache-2.0 (`deny.toml` compatible) | Solid Wayland/X11, Windows, and macOS via `winit` | Very fast to prototype panels, settings, and custom 2D canvases (e.g., future Graph View) | Continuous/on-demand immediate redraws, weaker rich-text/IME/a11y ergonomics for a primary Obsidian-class Markdown editor |
| **Xilem** | Reactive composable view tree + Masonry + Parley + Vello + AccessKit | Pure Rust (Linebender ecosystem) | Apache-2.0 / MIT (`deny.toml` compatible) | Active `winit`/Linux Wayland, Windows, and macOS development | Best-in-class foundational text shaping (`parley`) and `accesskit` integration by design | Pre-1.0 / experimental API churn; fewer off-the-shelf high-level desktop widgets today |
| **Slint** | Retained declarative `.slint` DSL + Rust backend | Rust core + `.slint` DSL compiler | **Dual GPLv3 / Commercial** (conflicts with permissive `deny.toml` allowlist unless GPLv3 or commercial license is explicitly chosen) | Excellent Wayland/X11, Windows, and macOS integration + strong a11y | Great for structured desktop chrome, settings, and toolbars | GPLv3/commercial license constraint; DSL separation makes custom rich Markdown canvases and dynamic runtime plugin UIs harder |

## Decision

**Accepted: GPUI** (`gpui`, `Apache-2.0`, GPU-accelerated pure-Rust UI framework using Vulkan on Linux Wayland/X11, Metal on macOS, and DirectX on Windows).

### Rationale

1. **Purpose-built for text-heavy editor workspaces:** Originating in the Zed editor, GPUI is engineered around high-FPS text rendering, smooth scrolling on large files, split panes, tabs, and keyboard-driven Command Palettes—matching [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md) directly.
2. **Linux Wayland & X11 primary focus + cross-platform reach:** GPUI targets native Linux Wayland and X11 via Vulkan alongside Metal on macOS and DirectX on Windows without any browser/WebView runtime.
3. **Clean license compatibility:** Upstream `gpui` is `Apache-2.0`, matching the permissive allowlist in [deny.toml](../../deny.toml).
4. **Architecture isolation:** GPUI integrates cleanly within `crates/painit-ui` and `crates/painit-app`, while `crates/painit-core` remains 100% free of windowing, graphics, and widget dependencies.

### Packaging Guardrail

The Phase 2 bootstrap resolved this guardrail with the crates.io release, and
Phase 3 now tracks the latest Zed GPUI:
- The workspace pins `gpui` and `gpui_platform` to the same revision of
  `https://github.com/zed-industries/gpui`, Zed's split GPUI repository. The
  revision is bumped deliberately; no `gpui-component` or third-party fork is
  mixed in. Tracking Zed HEAD keeps Scoria's MIT-licensed UI code portable
  with minimal adaptation.
- [deny.toml](../../deny.toml) permits the `zed-industries/gpui` Git source
  explicitly. The full transitive tree is verified with `cargo deny check`,
  and Linux Wayland and X11 window creation are smoke-tested (open, close,
  exit `0`). Fractional HiDPI, IME input, and Windows/macOS parity remain
  Phase 3 checks.

### License Exception (Phase 2)

GPUI pulls three unmodified `MPL-2.0` crates that cannot be replaced without abandoning the accepted GUI stack: `option-ext` (path helper used by `directories`), `dwrote` (Windows font backend), and `cbindgen` (build-only code generator). [deny.toml](../../deny.toml) grants scoped `[[licenses.exceptions]]` for exactly these crates instead of allowing `MPL-2.0` globally. `CC0-1.0` and `NCSA` crates in the same tree are permissive/public-domain and are globally allowed. This is the explicit ADR exception required by the license-compliance criterion above.

### Rejected Alternatives Summary

- **`iced` (MIT):** Strong runner-up with mature Linux Wayland/X11 COSMIC backing and strict Elm state isolation, but building a custom live-preview Markdown editor and dynamic split-pane/plugin workspace requires substantially more custom widget plumbing.
- **`Floem` (MIT/Apache-2.0):** Well-suited for editors (Lapce), but has a smaller ecosystem and sparser documentation than GPUI or `iced`.
- **`egui` / `eframe` (MIT/Apache-2.0):** Immediate-mode paradigm excels at quick dev tools and 2D canvases, but is less ergonomic for a primary rich-text/IME Markdown editor and low-idle-CPU desktop workspace.
- **`Xilem` (Apache-2.0/MIT):** Strong long-term text (`parley`) and accessibility (`accesskit`) architecture, but pre-1.0 API churn makes it too unstable as an MVP foundation right now.
- **`Slint` (GPLv3 / Commercial):** Dual license conflicts with the permissive allowlist in [deny.toml](../../deny.toml), and the external `.slint` DSL constrains dynamic runtime plugin UI rendering and custom Markdown editor views.

## Consequences

### Positive
- Aligns `painit-ui` with a pure-Rust, GPU-accelerated UI engine proven in high-throughput text editing on Linux Wayland/X11, macOS, and Windows.
- Unblocks **Phase 2 (Rust Workspace Bootstrap)** in [docs/roadmap.md](../roadmap.md).

### Negative / Trade-offs
- Requires Vulkan drivers/headers on Linux build and runtime environments and careful attention to Windows DirectX edge cases and standalone crate version upgrades.
- Declarative host UI primitives from [ADR-0003](0003-plugin-architecture-and-runtime.md) must be mapped cleanly to GPUI views inside `painit-ui` so plugins never couple to GPUI internals.

### Follow-Up Actions
- [x] Review and approve [SPEC-0001](../specs/0001-core-note-app-and-plugin-platform.md).
- [x] Align this decision with [ADR-0003](0003-plugin-architecture-and-runtime.md) (declarative plugin UI primitive rendering).
- [x] Bootstrap `crates/painit-ui` and `crates/painit-app` with `gpui` in Phase 2, select single GPUI crate line (`gpui` vs. `gpui-component`), and verify `cargo deny check` against [deny.toml](../../deny.toml).
- [x] Run Linux Wayland and X11 launch smoke checks during Phase 2 (window opens, closes, exit `0`).
- [ ] Verify fractional HiDPI, IME input, and Windows/macOS parity during Phase 3.
