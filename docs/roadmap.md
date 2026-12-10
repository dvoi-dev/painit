# painit Roadmap

This roadmap tracks **painit** from initial repository governance through a packaged pure-Rust desktop release. Dates and scope beyond the active phase are intentionally milestone-driven rather than calendar-bound.

## Phase Overview

| Phase | Name | Status | Primary Gate to Exit |
| --- | --- | --- | --- |
| Phase 0 | Repository & Governance Setup | **Completed** | All hygiene checks pass (`./scripts/check-repo.sh`); governance, rules, and templates merged on `main` |
| Phase 1 | Product Specs & Core ADRs | **Completed** | [SPEC-0001](specs/0001-core-note-app-and-plugin-platform.md) approved; [ADR-0002](adr/0002-desktop-gui-framework-selection.md) (**GPUI**) and [ADR-0003](adr/0003-plugin-architecture-and-runtime.md) (**Hybrid plugins**) accepted |
| Phase 2 | Rust Workspace Bootstrap | **Completed** | Workspace `Cargo.toml` and 5 crate skeletons build cleanly with CI `rust-checks` and `cargo deny check` passing |
| Phase 3 | Desktop MVP | **In Progress** | MVP specs implemented, tested, and verified against [Definition of Done](rules/definition-of-done.md) |
| Phase 4 | Packaging & Distribution | Planned | Cross-platform desktop artifacts, supply-chain audits, and tagged release |

---

## Phase 0 — Repository & Governance Setup (Completed)

**Goal:** Establish a clean, deterministic, pure-Rust-ready repository before writing any application code or selecting a GUI crate.

**Deliverables:**
- Repository entry points and governance ([AGENTS.md](../AGENTS.md), [README.md](../README.md), [CONTRIBUTING.md](../CONTRIBUTING.md), [SECURITY.md](../SECURITY.md), [CHANGELOG.md](../CHANGELOG.md))
- Engineering, Git, DoD, and agent rules ([docs/rules/](rules/engineering-standards.md))
- Architecture blueprint draft ([architecture/overview.md](architecture/overview.md)), ADR process & initial ADRs ([adr/README.md](adr/README.md)), and Spec process ([specs/README.md](specs/README.md))
- Tooling & hygiene configuration ([rustfmt.toml](../rustfmt.toml), [clippy.toml](../clippy.toml), [deny.toml](../deny.toml), `.editorconfig`, `.gitattributes`, `.gitignore`)
- GitHub templates, `CODEOWNERS`, Dependabot, CI workflows, and [`./scripts/check-repo.sh`](../scripts/check-repo.sh)

**Exit Criteria:**
- `./scripts/check-repo.sh` exits `0` with zero link, TOML, YAML, or formatting errors.
- No premature `Cargo.toml` or application code exists on `main`.

---

## Phase 1 — Product Specs & Core ADRs (Completed)

**Goal:** Define *what* `painit` does and *which* foundational Rust libraries/architecture support it before bootstrapping crates.

**Deliverables:**
- Core product specification ([SPEC-0001](specs/0001-core-note-app-and-plugin-platform.md)) approved for the local-first Markdown vault, editor/navigation MVP, Linux-first cross-platform targets, and plugin platform contracts
- Accepted desktop GUI decision (**GPUI**) in [ADR-0002](adr/0002-desktop-gui-framework-selection.md)
- Accepted plugin architecture decision (**Hybrid: WebAssembly Component Model `wasmtime` + WIT + declarative `TOML`/`JSON` manifests**) in [ADR-0003](adr/0003-plugin-architecture-and-runtime.md)
- Refined 5-crate workspace architecture in [architecture/overview.md](architecture/overview.md) (adding `painit-plugin-host`)

**Exit Criteria:**
- [ADR-0002](adr/0002-desktop-gui-framework-selection.md) and [ADR-0003](adr/0003-plugin-architecture-and-runtime.md) statuses are **Accepted**.
- [SPEC-0001](specs/0001-core-note-app-and-plugin-platform.md) is **Approved** with clear acceptance criteria and non-goals.

---

## Phase 2 — Rust Workspace Bootstrap (Completed)

**Goal:** Initialize the multi-crate Rust workspace conforming strictly to [ADR-0001](adr/0001-repository-structure-and-governance.md), [ADR-0002](adr/0002-desktop-gui-framework-selection.md), [ADR-0003](adr/0003-plugin-architecture-and-runtime.md), and [docs/rules/engineering-standards.md](rules/engineering-standards.md).

**Deliverables:**
- Root `Cargo.toml` with `[workspace]`, `[workspace.package]`, `[workspace.dependencies]`, and `[workspace.lints]` matching [clippy.toml](../clippy.toml)
- Initial 5 crate skeletons under [crates/](../crates/README.md): `painit-core`, `painit-platform`, `painit-plugin-host` (`wasmtime` + declarative manifests), `painit-ui` (`gpui`), and `painit-app`
- Committed `Cargo.lock` (binary desktop application policy)
- Enable `cargo` ecosystem updates in `.github/dependabot.yml`
- Verify `.github/workflows/ci.yml` `rust-checks` job (`cargo fmt`, `cargo clippy`, `cargo test`) activates and passes, plus `cargo deny check`
- Smoke-test the minimal GPUI window on Linux Wayland and X11 (open, close, exit `0`)

**Exit Criteria:**
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, and `cargo deny check` pass cleanly.
- `painit-core` compiles with zero `gpui`, OS-GUI, or `wasmtime` dependencies.

---

## Phase 3 — Desktop MVP (Current)

**Goal:** Deliver core desktop functionality specified in Phase 1 while upholding the full Rust engineering floor.

**Deliverables:**
- Domain logic and state management implemented and unit-tested in `painit-core`
- Platform adapters implemented in `painit-platform`
- Desktop UI views and interaction flows implemented in `painit-ui` and wired in `painit-app`
- Workspace integration tests in [tests/](../tests/README.md) and desktop assets in [assets/](../assets/README.md)
- Continuous supply-chain checks (`cargo-deny` using [deny.toml](../deny.toml), `rustsec/audit-check`, and a CI matrix covering Ubuntu, Windows, and macOS)

**Progress:** The GPUI workspace shell, Markdown source editor with IME and live preview, Command Palette, plugin manager, declarative plugin panel renderer, conflict flow, and the `painit-app` composition root are implemented and covered by automated tests. The remaining Phase 3 exit work is the manual Linux Wayland/X11 smoke checklist in [SPEC-0001](specs/0001-core-note-app-and-plugin-platform.md).

**Exit Criteria:**
- All MVP feature specs reach **Implemented** status and satisfy [definition-of-done.md](rules/definition-of-done.md).
- Zero production `.unwrap()`, `.expect()`, `panic!`, undocumented `unsafe`, or unreasoned `#[allow(...)]`.

---

## Phase 4 — Packaging & Distribution

**Goal:** Produce reliable, repeatable desktop builds and user-ready distribution packages.

**Deliverables:**
- Target-platform packaging pipelines (e.g., Linux AppImage/Flatpak/deb, macOS `.app`/`.dmg`, Windows installer/MSI—exact targets governed by ADR/Spec)
- Application metadata, icons, and desktop entries in [assets/](../assets/README.md)
- Release checklist, artifact checksums/signing, and automated changelog updates
- First tagged pre-release / `v0.1.0` desktop release

**Exit Criteria:**
- Clean install, launch, and smoke verification across supported desktop targets.
- Supply-chain and license compliance checks pass on release artifacts.
