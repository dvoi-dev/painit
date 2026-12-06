# Contributing to dvoix

Thank you for your interest in contributing to **dvoix**, a pure-Rust desktop application.

> [!NOTE]
> **Current Status — Phase 0 (Pre-Code Governance Setup)**
> `dvoix` is currently in repository and governance setup. No `Cargo.toml`, crates, or GUI framework have been chosen yet; GUI framework selection is tracked in [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md). Do not introduce application code or select a GUI crate before the corresponding ADR and specs are accepted.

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

Run the repository hygiene check ([scripts/check-repo.sh](scripts/check-repo.sh)) before pushing or marking a PR ready for review:

```bash
./scripts/check-repo.sh
```

Once Phase 2 introduces `Cargo.toml`, PRs must also pass `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, and `cargo test --workspace --all-targets` as detailed in [Definition of Done](docs/rules/definition-of-done.md). Never report a check as passing unless you ran it and observed it pass.

## Reporting Security Issues

Do **not** open a public issue for security vulnerabilities. Follow the private disclosure process in [SECURITY.md](SECURITY.md).
