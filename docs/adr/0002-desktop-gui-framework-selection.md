# ADR-0002: Pure-Rust Desktop GUI Framework Selection

- **Status:** Proposed (Pending Decision)
- **Date:** 2026-12-06
- **Deciders:** `@dvoi-dev`
- **Related Issues / Specs:** Phase 1 Product Specs (TBD); [ADR-0001](0001-repository-structure-and-governance.md)

## Context

**dvoix** is a pure-Rust desktop application. Per [ADR-0001](0001-repository-structure-and-governance.md) and [docs/roadmap.md](../roadmap.md), the repository is currently in **Phase 0 (Pre-Code)** and no GUI framework has been selected yet.

Because the desktop GUI stack directly shapes `crates/dvoix-ui`, `crates/dvoix-app`, asset bundling, accessibility, rendering dependencies, and cross-platform packaging, the selection must be driven by concrete Phase 1 product requirements rather than ad-hoc preference.

> **Governance Guardrail:** No `Cargo.toml`, GUI crate dependency, or application UI code may be committed until this ADR is evaluated, updated with evidence, and moved to **Accepted**.

## Decision Drivers

1. **Pure-Rust stack:** No embedded browser engines (Electron/Chromium/WebView2/WebKitGTK) and no required JS/TS runtime bridges.
2. **Cross-platform desktop fidelity:** First-class support on Linux (Wayland and X11), macOS, and Windows, including HiDPI scaling, keyboard navigation, and clipboard/drag-and-drop basics.
3. **Architecture isolation:** Must integrate cleanly inside `dvoix-ui` and `dvoix-app` while keeping `dvoix-core` 100% free of GUI/windowing dependencies ([docs/architecture/overview.md](../architecture/overview.md)).
4. **Engineering floor & license compliance:** Compatible with `rustfmt.toml`, `clippy.toml` (`max-fn-params-bools = 0`, zero prod `.unwrap()`), and allowed licenses in [deny.toml](../../deny.toml).
5. **Accessibility & text rendering:** Screen-reader / accessibility tree support (e.g., AccessKit integration) and reliable Unicode/international text shaping.
6. **Maintainability & ecosystem health:** Active maintenance, clear upgrade path, reasonable compile times, and predictable binary size / GPU-or-software rendering behavior.
7. **Testability:** Ability to test presentation state and view logic deterministically in CI.

## Evaluation Criteria Matrix (To Be Completed in Phase 1)

Each candidate selected for prototyping in Phase 1 must be scored against the criteria below using an isolated spike or benchmark—never committed to `main` as production code before acceptance.

| Criterion | Weight | Requirement / Measurement Method |
| --- | --- | --- |
| Pure-Rust & No WebView | Mandatory | Zero browser/JS runtime dependencies; clean `cargo-deny` tree |
| Platform Support (Linux/macOS/Win) | High | Verified launch, HiDPI scaling, and input handling on target OSes |
| Accessibility (a11y) | High | Native or AccessKit integration status and keyboard focus traversal |
| State & Core Decoupling | High | Ease of driving UI from `dvoix-core` commands/events without leaking widgets |
| Rendering & Fallback | Medium | GPU backend stability and software fallback behavior on headless/VM setups |
| Text, Layout & Theming | Medium | Complex layout ergonomics, custom styling, font loading from `assets/` |
| Ecosystem & Stability | Medium | Release cadence, breaking-change frequency, community/maintainer bus factor |
| Compile Time & Binary Size | Medium | Clean/incremental build times and stripped release binary size |
| UI Testing Story | Medium | Headless state/snapshot/widget testing support in CI |

## Candidate Matrix Slots (Pending Phase 1 Evaluation)

No candidate is selected or ranked yet. Phase 1 evaluation will populate concrete findings for pure-Rust desktop GUI candidates (and any additional candidates proposed via [ADR Proposal issues](../../.github/ISSUE_TEMPLATE/adr_proposal.yml)):

| Candidate | Architecture Model | Pure-Rust Status | License Check (`deny.toml`) | Evaluation Status | Findings Summary |
| --- | --- | --- | --- | --- | --- |
| **iced** | Elm-inspired retained/reactive (`wgpu` / `tiny-skia`) | Pure Rust | To verify against `deny.toml` | Pending Phase 1 | *TBD — Phase 1 evaluation* |
| **egui (`eframe`)** | Immediate-mode GUI (`glow` / `wgpu`) | Pure Rust | To verify against `deny.toml` | Pending Phase 1 | *TBD — Phase 1 evaluation* |
| **Slint** | Declarative `.slint` DSL + Rust backend | Rust core (DSL compiler) | Verify GPLv3 vs Royalty-Free / MIT-Apache terms | Pending Phase 1 | *TBD — Phase 1 evaluation* |
| **Floem** | Fine-grained reactive signals (`vello`/`wgpu`/`tiny-skia`) | Pure Rust | To verify against `deny.toml` | Pending Phase 1 | *TBD — Phase 1 evaluation* |
| **Xilem** | Reactive view tree + Masonry/Vello | Pure Rust | To verify against `deny.toml` | Pending Phase 1 | *TBD — Phase 1 evaluation* |
| **GPUI** | GPU-accelerated retained/immediate hybrid | Pure Rust | To verify against `deny.toml` | Pending Phase 1 | *TBD — Phase 1 evaluation* |

*Note: Candidate list is non-exhaustive; candidates may be added or eliminated once Phase 1 product specs clarify exact UI complexity (e.g., custom canvas vs. form-heavy desktop chrome, native menus, accessibility mandates).*

## Decision

**Pending.** This ADR remains in **Proposed (Pending Decision)** status throughout Phase 0.

To transition this ADR to **Accepted** in Phase 1:
1. Approve core MVP specifications in [docs/specs/](../specs/README.md) so UI requirements are concrete.
2. Run time-boxed prototype evaluations against the criteria matrix above.
3. Verify license and advisory compatibility with [deny.toml](../../deny.toml).
4. Record the chosen framework, rejected alternatives with concrete pros/cons, and follow-up actions in this document via PR.

## Consequences

### Positive (While Pending)
- Prevents premature coupling to a GUI crate before product requirements exist.
- Ensures `dvoix-core` design stays genuinely GUI-agnostic.

### Negative / Trade-offs
- Phase 2 (`Cargo.toml` workspace bootstrap) cannot begin until this decision is finalized.

### Follow-Up Actions
- [ ] Complete Phase 1 MVP product specifications in [docs/specs/](../specs/README.md).
- [ ] Populate the Candidate Matrix with verified spike results and license checks.
- [ ] Update status to **Accepted** (or **Superseded** if split) and unblock Phase 2 in [docs/roadmap.md](../roadmap.md).
