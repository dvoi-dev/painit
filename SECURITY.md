# Security Policy

## Supported Versions

`painit` is currently in **pre-release development** (Phase 0 — Repository & Governance Setup). Only the latest state of the `main` branch is actively maintained for security fixes.

| Version / Branch | Supported |
| --- | --- |
| `main` (pre-release) | Yes |
| Older commits / tags | No |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues, discussions, or pull requests.

Instead, submit a private report via GitHub Security Advisories:

- **Report privately:** <https://github.com/dvoi-dev/dvoix/security/advisories/new>

To help us triage and reproduce the issue quickly, please include:

1. A clear description of the vulnerability and its potential impact.
2. Steps to reproduce, proof-of-concept inputs, or affected component paths.
3. Environment details (operating system, architecture, desktop environment, and commit SHA or build version).
4. Any suggested remediation or mitigation, if known.

## Response Timeline Targets

We aim to handle security reports on a best-effort basis with the following targets:

- **Initial acknowledgment:** within 3 business days.
- **Triage & severity assessment:** within 7 business days.
- **Status updates:** at least every 14 days until resolved or declined.
- **Coordinated disclosure:** once a fix is merged and verified, we will publish a security advisory and credit the reporter (unless anonymity is requested).

## Rust Supply-Chain & Dependency Hygiene

Once the Rust workspace is bootstrapped in Phase 2, `painit` enforces strict supply-chain controls:

- **`cargo-deny`:** Configured via [deny.toml](deny.toml) to audit advisories, enforce approved licenses, detect yanked crates, warn on duplicate crate versions, deny wildcard dependencies, and restrict crate registries to `crates.io`.
- **`rustsec/audit-check`:** Runs alongside `cargo-deny` in CI (Ubuntu, Windows, and macOS matrix) to check `Cargo.lock` against the RustSec Advisory Database.
- **Engineering standards:** See [Engineering Standards](docs/rules/engineering-standards.md) for unsafe-code documentation (`// SAFETY:`) and verification requirements.
