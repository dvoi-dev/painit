# Definition of Done

## Every PR

- [ ] It covers one topic, or it is an `MPR` whose description lists every topic.
- [ ] Title, branch, and changelog follow [workflow-and-git.md](workflow-and-git.md).
- [ ] Commit types are accurate Conventional Commits for automatic versioning, and no version fields in `Cargo.toml` or `Cargo.lock` were edited by hand.
- [ ] Affected documentation is updated, including the [user guide](../user/README.md) for visible changes.
- [ ] Finished features are removed from the [roadmap](../roadmap.md).
- [ ] The [required checks](engineering-standards.md#required-checks) pass, and the PR lists the real results.

## Features

- [ ] Tests cover the normal path, edge cases, and errors.
- [ ] The behavior is proven by a test or a real run, not by a build alone ([proving a change](agent-workflow.md#proving-a-change)).
- [ ] A visible UI change has screenshots before and after, or the PR says why not.
- [ ] Crate boundaries are intact ([architecture overview](../architecture/overview.md)).

## Bug Fixes

- [ ] The PR explains the cause and why the fix works.
- [ ] A regression test fails without the fix and passes with it.

## Refactors

- [ ] Behavior is unchanged and existing tests pass without weaker assertions.
- [ ] Dead code is removed and comments match the new names.

## ADRs

- [ ] The [template](../adr/0000-template.md) is followed and at least two real options are compared.
- [ ] The [ADR index](../adr/README.md) is updated.
