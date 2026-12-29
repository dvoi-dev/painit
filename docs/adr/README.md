# Architecture Decision Records (ADRs)

Architecture Decision Records document significant architectural, tooling, and structural decisions made for **painit**, along with their context, considered alternatives, and consequences.

## ADR Index

| ID | Title | Status | Date |
| --- | --- | --- | --- |
| [0000](0000-template.md) | ADR Template | Template | — |
| [0001](0001-repository-structure-and-governance.md) | Repository Structure and Engineering Governance | Accepted | 2026-12-06 |
| [0002](0002-desktop-gui-framework-selection.md) | Pure-Rust Desktop GUI Framework Selection | Accepted | 2026-12-06 |
| [0003](0003-plugin-architecture-and-runtime.md) | Plugin Architecture and Runtime Model | Accepted | 2026-12-06 |
| [0005](0005-rich-content-rendering-dependencies.md) | Rich-Content Rendering Dependencies (Math, Mermaid, PDF) | Accepted | 2026-12-09 |
| [0006](0006-lean-governance.md) | Lean Governance | Accepted | 2026-12-10 |
| [0007](0007-persistent-index-cache.md) | Persistent Index Cache | Accepted | 2026-12-14 |
| [0008](0008-client-side-note-encryption.md) | Client-Side Note Encryption | Accepted | 2026-12-17 |
| [0009](0009-automated-versioning-and-releases.md) | Automated Versioning and Releases | Accepted | 2026-12-20 |
| [0010](0010-milestone-minor-versions.md) | MINOR Versions for Major Features Only | Accepted | 2026-12-23 |
| [0011](0011-plugin-permission-per-user.md) | Plugin Permission Belongs to the User, Not the Vault | Accepted | 2026-12-23 |
| [0012](0012-open-ai-workflow-and-slimmer-rules.md) | Open AI Workflow and Slimmer Rules | Accepted | 2026-12-24 |
| [0013](0013-pdf-annotation-sidecar.md) | PDF Annotation Sidecar | Accepted | 2026-12-29 |

Number 0004 was never used.

## ADR Lifecycle

Every ADR carries one of the following statuses:

| Status | Meaning |
| --- | --- |
| **Proposed** | Drafted and open for review via PR or [ADR Proposal issue](../../.github/ISSUE_TEMPLATE/adr_proposal.yml). May be revised until a decision is reached. |
| **Accepted** | Approved and active. Treated as immutable in intent; new insights that reverse or materially alter the decision require a new ADR. |
| **Rejected** | Evaluated and explicitly not adopted; kept in the repository so future contributors know why the option was declined. |
| **Superseded** | Replaced by a newer accepted ADR (update the old ADR header with `Superseded by: ADR-NNNN` and link to the replacement). |
| **Deprecated** | No longer applicable because the underlying capability or subsystem was removed. |

## When to Write an ADR

Write an ADR to record a decision about:
- Workspace crate boundaries or dependency direction ([architecture/overview.md](../architecture/overview.md))
- Core technology or framework choices (e.g., GUI framework, async runtime, persistence engine)
- Public or cross-crate contracts, security/trust boundaries, or distribution packaging formats
- Repository-wide lints, CI gates, or engineering floor policies

An ADR documents a decision; it is not a gate before implementation.

## How to Propose a New ADR

1. Optionally open an issue using the [ADR Proposal template](../../.github/ISSUE_TEMPLATE/adr_proposal.yml) to gather early feedback.
2. Copy [0000-template.md](0000-template.md) to `docs/adr/NNNN-short-kebab-title.md` using the next sequential 4-digit number.
3. Set `Status: Proposed` and fill in Context, Decision Drivers, Considered Options, and Evaluation/Consequences honestly.
4. Add a row to the **ADR Index** table above in the same PR.
5. Follow [workflow-and-git.md](../rules/workflow-and-git.md) and run the [checks](../rules/engineering-standards.md#checks).
