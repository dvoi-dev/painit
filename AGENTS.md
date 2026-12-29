# AGENTS.md

`painit` (`dvoi-dev/painit`) is a local-first, plugin-based desktop Markdown note-taking app in pure Rust, built on GPUI. Linux (Wayland and X11) comes first; Windows and macOS are kept possible.

This file is the entry point for agents and contributors. The rules left here are the ones with a real cost when ignored; everything else is your call.

## Hard Limits

- **Never** force-push shared history or bypass CI.
- **Never** put agent or tool names into commits: no AI `Co-Authored-By` trailers and no agent as author.
- **Never** raise the MAJOR version or make a breaking change without the owner; routine PATCH and MINOR releases follow [ADR-0009](docs/adr/0009-automated-versioning-and-releases.md).
- **Never** report a check as passed unless you ran it after your final edit and saw it pass.
- **Never** overwrite, revert, or reset changes you did not make. Stop and look first.
- Everything in the repository is written in English.

## Before You Start

- Read the files around your change and run `git status --short`, so names and conventions match.
- Work out which files the task needs and change only those.

## What You May Do Alone

- Commit and push straight to `main`, or use a branch and PR when a review helps. PRs are optional.
- Decide how to implement a request, including architecture and file layout, and read an ambiguous request the most likely way, saying so.
- Fix anything you notice is broken or out of date, anywhere, in its own commit.
- Change these rules when the project needs it; name rule changes in the commit.
- Add or update dependencies when `cargo deny check` passes; then run `scripts/third-party-licenses.sh` and commit the result.
- Run a `PATCH` or `MINOR` release through `scripts/release-next.py` when `ci.yml` on `main` is green.
- Put several topics in one commit or PR when they belong together.

## Quality Anchors

- Behavior changes count as done when a test or a real run exercises them. Cover the normal path, edge cases, and errors, and add a regression test for a bug fix. Measure before and after for a speedup claim.
- Rust rules are in [engineering-standards.md](docs/rules/engineering-standards.md); crate boundaries are in [architecture/overview.md](docs/architecture/overview.md).
- Run `./scripts/check-repo.sh` after your final edit. CI is the source of truth for fmt, clippy, tests, and `cargo deny`.
- Batch builds and tests instead of running one per edit, and route them: `justrust test` locally (`--local="..."`), `justrust check`, `build`, and `clippy` hosted (`--remote`). Details in [Build and test rhythm](docs/rules/engineering-standards.md#build-and-test-rhythm).
- Commit messages follow [Conventional Commits](docs/rules/workflow-and-git.md#commits-and-pr-titles); releases derive their version from them.

## Read More

| Document | Covers |
| --- | --- |
| [docs/rules/workflow-and-git.md](docs/rules/workflow-and-git.md) | Commits, versioning, releases |
| [docs/rules/engineering-standards.md](docs/rules/engineering-standards.md) | Rust rules, tests, checks |
| [docs/architecture/overview.md](docs/architecture/overview.md) | Crates and their responsibilities |
| [docs/adr/README.md](docs/adr/README.md) | Architecture decisions |
