# AGENTS.md

`painit` (`dvoi-dev/painit`) is a local-first, plugin-based desktop Markdown note-taking app in pure Rust, built on GPUI. Linux (Wayland and X11) comes first; Windows and macOS are kept possible.

This file is the entry point for agents and contributors. Each rule lives in exactly one document; link to it instead of copying it.

## Read Before You Change Anything

| Document | Covers |
| --- | --- |
| [docs/rules/agent-workflow.md](docs/rules/agent-workflow.md) | What agents may do alone, when to ask, multi-agent work, reporting |
| [docs/rules/workflow-and-git.md](docs/rules/workflow-and-git.md) | Branches, commits, PRs, `MPR`, changelog, versioning, releases |
| [docs/rules/engineering-standards.md](docs/rules/engineering-standards.md) | Rust rules, crate boundaries, errors, tests, required checks |
| [docs/rules/definition-of-done.md](docs/rules/definition-of-done.md) | Checklist before a PR is done |
| [docs/architecture/overview.md](docs/architecture/overview.md) | Crates and their responsibilities |
| [docs/adr/README.md](docs/adr/README.md) | Accepted architecture decisions |

## Hard Limits

- **Never** force-push shared history or bypass CI. Pushing straight to `main` is allowed under the [direct-push rules](docs/rules/workflow-and-git.md#direct-pushes-to-main).
- **Never** put agent or tool names into commits: no AI `Co-Authored-By` trailers and no agent as author ([commits](docs/rules/workflow-and-git.md#commits-and-pr-titles)).
- **Never** merge a PR without explicit permission from the owner, except an agent's own PR under the [self-merge rules](docs/rules/workflow-and-git.md#merging).
- **Never** raise the MAJOR version or make a breaking change on your own. Only the owner decides that; routine PATCH and MINOR releases follow [ADR-0009](docs/adr/0009-automated-versioning-and-releases.md).
- **Never** put a second topic into a PR unless it is declared an [`MPR`](docs/rules/workflow-and-git.md#pull-requests).
- **Never** change these rules without asking the owner first.
- **Never** replace GPUI ([ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md)), the plugin runtime ([ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md)), or the rich-content engines ([ADR-0005](docs/adr/0005-rich-content-rendering-dependencies.md)) without a new accepted ADR.
- **Never** report a check as passed unless you ran it after your final edit and saw it pass.
- Everything in the repository is written in English.

## Repository Layout

| Path | Purpose |
| --- | --- |
| [`crates/`](crates/README.md) | Rust workspace crates |
| [`tests/`](tests/README.md) | Cross-crate integration tests and fixtures |
| [`assets/`](assets/README.md) | Icons, fonts, branding, Linux desktop entry |
| [`docs/`](docs/README.md) | Rules, architecture, ADRs, user guide |
| [`docs/roadmap.md`](docs/roadmap.md) | Plain list of features still to come |
| [`scripts/`](scripts/README.md) | Repository checks |
| `.github/` | CI, issue forms, PR template, CODEOWNERS, Dependabot |
