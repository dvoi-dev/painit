# SPEC-NNNN: Feature Title

- **Status:** Draft <!-- Draft | In Review | Approved | Implemented | Superseded -->
- **Owner:** `@dvoi-dev`
- **Date:** YYYY-MM-DD
- **Related Issues:** `#<issue-number>` (or `None`)
- **Related ADRs:** [ADR-0001](../adr/0001-repository-structure-and-governance.md) (add feature-specific ADRs)
- **Target Phase:** Phase 1 / Phase 3 (per [docs/roadmap.md](../roadmap.md))

## 1. Summary

One concise paragraph explaining what this feature enables for the user and why it exists.

## 2. Goals & Non-Goals

### Goals
- Measurable user or system outcome 1
- Measurable user or system outcome 2

### Non-Goals
- Explicit boundary 1 (what is intentionally out of scope for this spec)
- Explicit boundary 2

## 3. User Flows & Functional Requirements

Describe the end-to-end user interactions, inputs, outputs, and state transitions.

1. **Flow / Requirement 1:** ...
2. **Flow / Requirement 2:** ...

## 4. Edge Cases, Error Handling & Accessibility

- **Invalid input / failure modes:** How errors propagate cleanly without panics (align with [engineering-standards.md](../rules/engineering-standards.md)).
- **Platform considerations:** Differences across Linux, macOS, and Windows (for `painit-platform`).
- **Accessibility & keyboard navigation:** Focus order, labels, and contrast considerations (for `painit-ui`).

## 5. Architecture & Crate Impact

Map responsibilities cleanly to the planned workspace layers in [docs/architecture/overview.md](../architecture/overview.md):

- **`painit-core`:** Domain types, invariants, state transitions, trait ports (must stay UI-free).
- **`painit-platform`:** OS-specific adapters (if required).
- **`painit-ui`:** Views, user interactions, presentation state (subject to [ADR-0002](../adr/0002-desktop-gui-framework-selection.md)).
- **`painit-app`:** Wiring / startup configuration (if required).

## 6. Acceptance Criteria & Verification Plan

All boxes must be verifiable before marking this spec **Implemented** per [definition-of-done.md](../rules/definition-of-done.md):

- [ ] Unit tests in `painit-core` cover domain logic and edge cases.
- [ ] Integration / cross-crate tests verify end-to-end behavior.
- [ ] Zero production `.unwrap()`, `.expect()`, `panic!`, or boolean function parameters introduced.
- [ ] Documentation and `CHANGELOG.md` updated if user-facing behavior changed.
- [ ] `./scripts/check-repo.sh` and CI checks pass without skipped assertions.
