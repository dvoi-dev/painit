# Definition of Done

## Every PR

- [ ] It covers one topic, or it is an `MPR` whose description lists every topic.
- [ ] Title, branch, changelog, and version follow [workflow-and-git.md](workflow-and-git.md).
- [ ] Affected documentation is updated, including the [user guide](../user/README.md) for visible changes.
- [ ] Finished features are removed from the [roadmap](../roadmap.md).
- [ ] The [required checks](engineering-standards.md#required-checks) pass, and the PR lists the real results.

## Features

- [ ] Tests cover the normal path, edge cases, and errors.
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
