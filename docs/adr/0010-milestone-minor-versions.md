# ADR-0010: MINOR Versions for Major Features Only

- **Status:** Accepted
- **Date:** 2026-12-23
- **Deciders:** `@dvoi-dev`
- **Amends:** [ADR-0009](0009-automated-versioning-and-releases.md)
- **Related:** [workflow-and-git.md](../rules/workflow-and-git.md#versioning)

## Context

Under ADR-0009, one `feat` commit since the latest tag raised `MINOR`. Features land almost daily, so every release from v0.8.0 to v0.16.0 ended in `.0`. `PATCH` was never used, fixes always disappeared into a `MINOR` release, and a release with one small toggle (v0.14.0) looked as large as one with seven features (v0.15.0).

## Decision Drivers

- Every part of the version number should tell users something.
- Releases stay automated and frequent.
- The size of a feature is a judgment that a commit type cannot express.

## Considered Options

1. **`MINOR` for major features only:** fixes and small features raise `PATCH`.
2. **Separate fix releases:** fixes ship at once as `PATCH`, features are collected for a later `MINOR`.
3. **Keep the rules and release less often.**

## Decision

Option 1:

- While `MAJOR` is `0`, every app-affecting release raises `PATCH` by default, including releases with `feat` commits.
- `MINOR` is raised only for a major new feature. The owner or the agent decides that, and the commit then carries a `Release: minor` footer that `scripts/release-next.py` reads. An explicit `scripts/quick-release.sh --version vX.Y.0` does the same without a footer.
- From `1.0.0` on, any `feat` commit raises `MINOR` again, because Semantic Versioning requires it for new functionality in a stable release.
- Existing tags stay as they are. Everything else in ADR-0009 still applies, including the refusal of breaking changes.

## Rationale

Option 2 matches strict Semantic Versioning, but unreleased features are almost always on `main`, so each fix release would need a release branch and cherry-picks. Option 3 leaves `PATCH` at `0`, because nearly every release would still contain a feature. Option 1 needs one small script change, and Semantic Versioning makes no compatibility promises for `0.y.z` versions.

## Consequences

### Positive

- `MINOR` marks a release worth noticing, and `PATCH` numbers are used.
- Automated releases keep their pace.

### Negative / Trade-offs

- A `PATCH` release may contain small features, so the changelog, not the number, shows whether a release only fixes bugs.
- A forgotten footer ships a major feature as `PATCH`.
- A squash merge must keep the footer in the final commit message.
