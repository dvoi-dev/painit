# Contributing to painit

Thank you for your interest in contributing to **painit**, a pure-Rust desktop application.

> [!NOTE]
> **Current Status — Phase 3 (Desktop MVP, Active Rust Workspace)**
> The 5-crate Rust workspace under `crates/` is live, governed by [ADR-0001](docs/adr/0001-repository-structure-and-governance.md), [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md) (**GPUI**), [ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md) (**Hybrid: `wasmtime` + WIT & declarative manifests**), and [SPEC-0001](docs/specs/0001-core-note-app-and-plugin-platform.md). Keep `painit-core` free of GUI and `wasmtime` dependencies and follow the Rust engineering floor in [Engineering Standards](docs/rules/engineering-standards.md).

## Required Reading

Before opening a pull request or drafting changes, read:

1. [AGENTS.md](AGENTS.md) — Master entry guide, repository layout, and non-negotiable engineering rules.
2. [Workflow and Git Rules](docs/rules/workflow-and-git.md) — Trunk-based branching on `main`, Conventional Commits, PR sizing, and changelog policy.
3. [Engineering Standards](docs/rules/engineering-standards.md) — Pure-Rust safety and quality floor, crate boundaries, and verification gates.
4. [Definition of Done](docs/rules/definition-of-done.md) — Required checklists and honest-verification rules for every PR type.
5. [Agent Workflow SOP](docs/rules/agent-workflow.md) — Operational workflow and collision-prevention rules for AI agents.

## Architecture Decisions & Specifications

Significant changes follow an **ADR-first and Spec-first** process:

- **Architecture Decision Records (ADRs):** See [docs/adr/README.md](docs/adr/README.md) for the lifecycle and index, and start new proposals from [docs/adr/0000-template.md](docs/adr/0000-template.md) or via the ADR Proposal issue form.
- **Feature Specifications:** See [docs/specs/README.md](docs/specs/README.md) for the spec process and [docs/specs/0000-template.md](docs/specs/0000-template.md) for the specification template.

## Branching & Commit Conventions

- **Branch naming:** `<type>/<short-kebab-description>` (for example: `docs/adr-gui-stack`, `chore/repo-setup`, `feat/audio-capture`).
- **Commit & PR titles:** Must use [Conventional Commits](https://www.conventionalcommits.org/) with one of the allowed types:
  `feat`, `fix`, `docs`, `chore`, `refactor`, `test`, `ci`, `build`, `perf`, `style`, `revert`.
- Update [CHANGELOG.md](CHANGELOG.md) under `[Unreleased]` for user-visible or governance-significant changes.

## Local Verification

Run the repository hygiene check ([scripts/check-repo.sh](scripts/check-repo.sh)) and full Rust checks before pushing or marking a PR ready for review:

```bash
./scripts/check-repo.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
```

Also run `cargo deny check` whenever `Cargo.toml`, `Cargo.lock`, or [deny.toml](deny.toml) changes (or verify it via CI), as detailed in [Definition of Done](docs/rules/definition-of-done.md). Never report a check as passing unless you ran it and observed it pass.

## Reporting Security Issues

Do **not** open a public issue for security vulnerabilities. Follow the private disclosure process in [SECURITY.md](SECURITY.md).
