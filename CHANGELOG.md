# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Initial Phase 0 repository structure and directory layout (`crates/`, `assets/`, `tests/`, `scripts/`, `docs/`).
- Project entrypoints and governance documentation (`README.md`, `AGENTS.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`).
- Engineering, workflow, Definition of Done, and AI agent rules under `docs/rules/`.
- Architecture overview (`docs/architecture/overview.md`), roadmap (`docs/roadmap.md`), ADR index/templates/initial records (`docs/adr/0001-repository-structure-and-governance.md`, `docs/adr/0002-desktop-gui-framework-selection.md`), and specification templates (`docs/specs/`).
- Tooling and hygiene configurations (`.gitignore`, `.editorconfig`, `.gitattributes`, `rustfmt.toml`, `clippy.toml`, `deny.toml`).
- Repository verification script (`scripts/check-repo.sh`) and scripting documentation (`scripts/README.md`).
- GitHub governance and CI workflows (`.github/CODEOWNERS`, `.github/PULL_REQUEST_TEMPLATE.md`, `.github/ISSUE_TEMPLATE/`, `.github/dependabot.yml`, `.github/workflows/ci.yml`, `.github/workflows/pr-hygiene.yml`).
