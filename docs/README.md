# Documentation Hub

This directory contains all normative rules, architectural records, product specifications, and planning documents for **painit**.

## Documentation Map

| Area | Path | Purpose |
| --- | --- | --- |
| Roadmap | [roadmap.md](roadmap.md) | Phased delivery plan from Phase 0 (Setup) through Phase 4 (Distribution) |
| Engineering Standards | [rules/engineering-standards.md](rules/engineering-standards.md) | Pure-Rust lint floor, crate boundaries, error handling, testing, and build hygiene |
| Workflow & Git | [rules/workflow-and-git.md](rules/workflow-and-git.md) | Trunk-based Git flow, branch naming, Conventional Commits, and PR rules |
| Definition of Done | [rules/definition-of-done.md](rules/definition-of-done.md) | Completion checklists by change type and honest-verification standard |
| Agent Workflow | [rules/agent-workflow.md](rules/agent-workflow.md) | Operating procedure for AI coding agents working in this repository |
| Architecture Overview | [architecture/overview.md](architecture/overview.md) | Bootstrapped layered Rust workspace blueprint and dependency rules |
| ADR Index | [adr/README.md](adr/README.md) | Architecture Decision Record registry and lifecycle process |
| ADR Template | [adr/0000-template.md](adr/0000-template.md) | Standard template for new Architecture Decision Records |
| Specs Index | [specs/README.md](specs/README.md) | Product/feature specification process and registry |
| Spec Template | [specs/0000-template.md](specs/0000-template.md) | Standard template for new feature specifications |
| User Guide | [user/README.md](user/README.md) | End-user guide to vaults, editing, Markdown, search, graph, canvas, Bases, PDF, and keyboard shortcuts |

## Document Lifecycle Rules

1. **English-only:** Every document in `docs/` must be written in clear, concise English.
2. **Normative rules (`docs/rules/`):** Rules are authoritative and must stay synchronized with root configuration files (`rustfmt.toml`, `clippy.toml`, `deny.toml`, `.github/`). Any change to tooling or CI gates requires updating the corresponding rule document in the same PR.
3. **Architecture Decision Records (`docs/adr/`):** ADRs track significant technical decisions. Once **Accepted**, an ADR is immutable in intent; future reversals or major revisions must be recorded as a new ADR that supersedes the prior record. See [adr/README.md](adr/README.md).
4. **Specifications (`docs/specs/`):** Specifications define product behavior, acceptance criteria, and non-goals before code is written. Specs progress through `Draft` -> `In Review` -> `Approved` -> `Implemented` (or `Superseded`). See [specs/README.md](specs/README.md).
5. **Architecture (`docs/architecture/`):** Architecture docs reflect the current approved design. [architecture/overview.md](architecture/overview.md) describes the bootstrapped workspace and is updated as ADRs evolve.
6. **Link & formatting integrity:** All documents use LF line endings, follow [.editorconfig](../.editorconfig), and must pass relative link validation via [`./scripts/check-repo.sh`](../scripts/check-repo.sh).

## Related Top-Level Documents

- [README.md](../README.md) — Repository landing page
- [AGENTS.md](../AGENTS.md) — Agent entry point and non-negotiable constraints
- [CONTRIBUTING.md](../CONTRIBUTING.md) — Contributor workflow and submission guide
