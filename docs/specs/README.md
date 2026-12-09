# Product & Feature Specifications

Specifications in this directory define **what** **painit** does—user workflows, functional requirements, edge cases, non-goals, and acceptance criteria—before implementation begins.

## Spec Index

| ID | Title | Status | Related ADRs |
| --- | --- | --- | --- |
| [0000](0000-template.md) | Feature Specification Template | Template | — |
| [0001](0001-core-note-app-and-plugin-platform.md) | Core Note-Taking Application & Plugin Platform | Approved | [ADR-0001](../adr/0001-repository-structure-and-governance.md), [ADR-0002](../adr/0002-desktop-gui-framework-selection.md), [ADR-0003](../adr/0003-plugin-architecture-and-runtime.md) |

*Additional Phase 1+ specifications (such as first-party Graph View and Canvas plugins) will be registered here as they are drafted.*

## Specification Lifecycle

| Status | Meaning |
| --- | --- |
| **Draft** | Work-in-progress specification exploring scope and requirements. |
| **In Review** | Open in a PR for maintainer and architectural review. |
| **Approved** | Scope, acceptance criteria, and linked ADRs are agreed; ready for implementation once prerequisite roadmap phase is active. |
| **Implemented** | All acceptance criteria verified and merged against [Definition of Done](../rules/definition-of-done.md). |
| **Superseded** | Replaced by a newer specification (link to the superseding spec). |

## Spec-First Workflow

1. **Start from a need or issue:** Reference the motivating [Feature Request](../../.github/ISSUE_TEMPLATE/feature_request.yml) or roadmap milestone in [docs/roadmap.md](../roadmap.md).
2. **Copy the template:** Copy [0000-template.md](0000-template.md) to `docs/specs/NNNN-short-kebab-title.md`.
3. **Link architectural dependencies:** Explicitly reference any required ADRs in [docs/adr/](../adr/README.md) (for example, UI specs depend on [ADR-0002](../adr/0002-desktop-gui-framework-selection.md) reaching `Accepted` before implementation).
4. **Define testable acceptance criteria:** Every requirement must map to verifiable unit, integration, or UI checks satisfying [docs/rules/definition-of-done.md](../rules/definition-of-done.md) and [docs/rules/engineering-standards.md](../rules/engineering-standards.md).
5. **Keep in sync:** If implementation uncovers a requirement change, update the spec in the same PR.

## Related Documents

- [ADR Index](../adr/README.md) — Architectural decisions supporting specs
- [Architecture Overview](../architecture/overview.md) — Crate boundaries (`painit-core`, `painit-platform`, `painit-ui`, `painit-app`)
- [Workflow & Git](../rules/workflow-and-git.md) — Branching and Conventional Commits
- [Definition of Done](../rules/definition-of-done.md) — Verification gates before marking a spec `Implemented`
