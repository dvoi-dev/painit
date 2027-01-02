# ADR-0006: Lean Governance

- **Status:** Accepted
- **Date:** 2026-12-10
- **Deciders:** `@dvoi-dev`
- **Amends:** [ADR-0001](0001-repository-structure-and-governance.md), decision 3 (Spec-first workflow)
- **Amended by:** [ADR-0009](0009-automated-versioning-and-releases.md), [ADR-0012](0012-open-ai-workflow-and-slimmer-rules.md)

## Context

ADR-0001 required an approved specification for every feature and planned the work in phases. In practice only one specification was ever written, features landed without one, and the specification, phase notes, and execution plans went out of date. The same rules were also repeated in several documents.

## Decision Drivers

- Rules must match how the project is really run.
- Documents must not go stale without anyone noticing.
- The owner decides about MAJOR versions and breaking changes; `PATCH` and `MINOR` releases follow the automated flow in [ADR-0009](0009-automated-versioning-and-releases.md). The owner also decides the size of a PR.

## Considered Options

1. **Keep the process and enforce it.** Thorough, but too heavy for a small project driven by direct requests.
2. **Keep specifications only for large features.** Less work, but the boundary is unclear and the documents would still go stale.
3. **Drop specifications, phases, and tracked plans.**

## Decision

Option 3:

- `docs/specs/` and `.plans/` are removed. References to SPEC-0001 in older ADRs are historical.
- The [roadmap](../roadmap.md) is an ordered list of upcoming work, each step with its sub-points, without phases, dates, or release targets. The order is the plan; a step depends on the ones above it.
- The [user guide](../user/README.md) describes what the app does. ADRs record architecture decisions.
- Issues are optional.
- A PR covers one topic unless it is declared an `MPR`. The agent or the owner may declare it.
- Normal changes never edit versions. Automated release runs publish MINOR and PATCH versions; only the owner raises MAJOR ([ADR-0009](0009-automated-versioning-and-releases.md)).

The rules themselves are in [workflow-and-git.md](../rules/workflow-and-git.md).

## Consequences

- There are fewer documents to maintain, and each rule has one home.
- Without specifications, the scope of a feature is defined by the owner's request and the PR description.
- Phase references in older ADRs stay as a historical record.
