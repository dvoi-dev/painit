# Contributing to painit

This guide is for people who want to change the painit repository. Setup, pull
requests, review, commits, and the project rules you need are below.

[AGENTS.md](AGENTS.md) is the entry point for the owner's coding agents. That
file covers their workflow: direct pushes to `main`, agent build routing, and
automated releases. Follow this guide when you contribute.

Write documentation, comments, identifiers, commit messages, issues, and pull
requests in English.

## Before you start

painit is a local-first Markdown notebook. Linux (Wayland and X11) is the
supported development platform. Windows and macOS builds are kept possible;
CI runs on Ubuntu only.

Read these before a non-trivial change:

- the [user guide](docs/user/README.md) when you change user-facing behavior
- the [architecture overview](docs/architecture/overview.md) before you move
  code across crates
- the [engineering standards](docs/rules/engineering-standards.md) for Rust
  rules, tests, and checks
- the [plugin SDK](docs/plugin-sdk.md) when you change the plugin contract
- the [roadmap](docs/roadmap.md) and the [out of scope](README.md#out-of-scope)
  notes before you propose a large feature

Issues are optional. A small bug fix or documentation change can go straight
to a pull request. Open an issue first for a new feature, a behavior change,
or work that touches crate boundaries, so the approach can be agreed before
you spend time on it. Architecture decisions are recorded as
[ADRs](docs/adr/README.md).

## Set up a development tree

1. Fork [DamavoiZ/painit](https://github.com/DamavoiZ/painit) and clone your
   fork.
2. Install a current stable Rust toolchain. The workspace needs Rust `1.100`
   or newer. [`rust-toolchain.toml`](rust-toolchain.toml) selects stable with
   `rustfmt` and `clippy`.
3. On Linux, install a C/C++ toolchain, `pkg-config`, Fontconfig, the Wayland
   and X11 development headers, `xkbcommon`, Vulkan, and `nasm`. CI installs
   the packages listed in
   [`.github/workflows/ci.yml`](.github/workflows/ci.yml). The
   [README](README.md#from-source) lists the same requirements.
4. Build and run the app:

```bash
cargo build -p painit-app --bin painit
cargo run -p painit-app --bin painit
```

On a minimal Linux image without `pkg-config`, Fontconfig is linked at runtime
instead:

```bash
RUST_FONTCONFIG_DLOPEN=1 cargo build
```

## What to change

Keep each pull request to one topic. Change the files the work needs.

Follow the crate boundaries in the
[architecture overview](docs/architecture/overview.md). Dependencies point
inward toward `painit-core`, and UI code stays out of the core crates.

Follow the [Rust rules](docs/rules/engineering-standards.md#rust-rules) and
[test expectations](docs/rules/engineering-standards.md#tests):

- no panics in production code
- a `// SAFETY:` comment on every `unsafe` block, and a `reason` on every
  `#[allow(...)]`
- no lock guard across `.await`, and no blocking work in async functions or
  UI render and layout callbacks
- `tracing` in production code
- tests for behavior changes, covering the normal path, edge cases, and
  errors, plus a regression test for a bug fix

Leave workspace versions in `Cargo.toml` and `Cargo.lock` unchanged. The owner
publishes releases, and the next version is derived from Conventional Commit
types.

Ask the owner before a breaking change: anything that stops existing settings,
commands, shortcuts, notes, or plugins from working after an update.

When you add or update a dependency, `cargo deny check` must pass. Then run
[`scripts/third-party-licenses.sh`](scripts/third-party-licenses.sh) and
include the updated `THIRD_PARTY_LICENSES.txt`.

The "Build and test rhythm" section of the engineering standards describes how
the owner's agents schedule compiles. Use the Cargo commands in
[Checks](#checks).

## Checks

Run this after your last edit:

```bash
./scripts/check-repo.sh
```

When Rust code, `Cargo.toml`, or `Cargo.lock` changed, also run:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```

CI is the source of truth. Report only checks you ran after the final edit,
with the real result. Draft pull requests skip CI until they are marked ready
for review.

## Propose the work

1. Create a branch from the latest `main`, named
   `<type>/<short-kebab-description>`, for example `fix/search-empty-query`.
2. Commit with [Conventional Commits](https://www.conventionalcommits.org/):

```text
<type>(<optional-scope>): <imperative lowercase summary>
```

| Type | Use for |
| --- | --- |
| `feat` | New feature |
| `fix` | Bug fix |
| `perf` | Performance improvement |
| `refactor` | Restructuring without a behavior change |
| `docs` | Documentation, rules, or ADRs only |
| `test` | Tests only |
| `ci` | CI workflows |
| `build` | Build system, packaging, or dependencies |
| `style` | Formatting only |
| `chore` | Other maintenance |
| `revert` | Reverting an earlier change |

   Commit under your own name and email. Leave AI and tool `Co-Authored-By`
   trailers out of the message.

3. Push the branch to your fork and open a pull request against
   `DamavoiZ/painit` `main`. Use a Conventional Commit title so the GitHub
   title check can pass. Fill out the
   [pull request template](.github/PULL_REQUEST_TEMPLATE.md).
4. Wait for review. Accepted pull requests are squash-merged when CI is green.

Open a pull request from a branch. Direct pushes to `main` and the automated
release flow belong to the repository owner.

## Review

Review looks at whether the change is correct, tested, and in scope. Expect
questions about crate boundaries, user-facing behavior, and missing tests.
Address review comments on the same pull request. Fix CI failures on the
branch.

You may force-push your own feature branch to tidy commits. Never force-push
`main`.

## Where the project rules live

| Document | Covers |
| --- | --- |
| [Engineering standards](docs/rules/engineering-standards.md) | Rust rules, tests, checks, dependencies |
| [Architecture overview](docs/architecture/overview.md) | Crates and allowed dependencies |
| [ADRs](docs/adr/README.md) | Recorded architecture decisions |
| [Workflow and Git](docs/rules/workflow-and-git.md) | Owner workflow, versioning, and releases |
| [AGENTS.md](AGENTS.md) | Instructions for the owner's coding agents |
| [SECURITY.md](SECURITY.md) | Private vulnerability reports |

For contribution work, this guide is the process to follow. Accurate
Conventional Commit types and unchanged workspace versions still apply,
because releases are derived from the commits on `main`.

## License and security

Contributions are licensed under the [MIT License](LICENSE).

Report security problems privately as described in [SECURITY.md](SECURITY.md),
and keep vulnerability details out of public issues and pull requests.
