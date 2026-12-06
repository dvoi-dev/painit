# ADR-NNNN: Short Title of Decision

- **Status:** Proposed <!-- Proposed | Accepted | Rejected | Superseded by ADR-XXXX | Deprecated -->
- **Date:** YYYY-MM-DD
- **Deciders:** `@dvoi-dev` (and relevant maintainers)
- **Related Issues / Specs:** `#<issue-number>` / `docs/specs/NNNN-spec-name.md` (or `None`)

## Context

Describe the technical problem, architectural constraint, or product need prompting this decision. Keep facts distinct from assumptions.

## Decision Drivers

- Driver 1 (e.g., pure-Rust requirement, cross-platform support, maintainability)
- Driver 2 (e.g., performance, memory safety, testability)
- Driver 3 (e.g., license compatibility, ecosystem maturity)

## Considered Options

1. **Option A — `<name>`**
2. **Option B — `<name>`**
3. **Option C — `<name>`**

## Decision

State the chosen option clearly and concisely (or, while `Proposed`, state what criteria and evidence are required before choosing).

## Rationale

Explain why the chosen option satisfies the decision drivers better than the alternatives.

### Pros and Cons of Considered Options

#### Option A — `<name>`
- **Pros:** ...
- **Cons:** ...

#### Option B — `<name>`
- **Pros:** ...
- **Cons:** ...

## Consequences

### Positive
- ...

### Negative / Trade-offs
- ...

### Follow-Up Actions
- [ ] Update [docs/architecture/overview.md](../architecture/overview.md) if crate boundaries or dependencies change.
- [ ] Update affected specs in [docs/specs/](../specs/README.md) or rules in [docs/rules/engineering-standards.md](../rules/engineering-standards.md).
- [ ] Run `./scripts/check-repo.sh` before requesting review.
