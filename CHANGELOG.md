# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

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
