# Security Policy

## Supported Versions

`painit` is pre-1.0 and has no long-term support branches. Security fixes land on `main` and ship in the next release; only the latest tagged release and the latest state of `main` are supported.

| Version / Branch | Supported |
| --- | --- |
| `main` | Yes |
| Latest tagged release | Yes |
| Older commits / tags | No |

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues, discussions, or pull requests.

Instead, submit a private report via GitHub Security Advisories:

- **Report privately:** <https://github.com/dvoi-dev/painit/security/advisories/new>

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

## Supply Chain

CI runs `cargo-deny` with [deny.toml](deny.toml) and a RustSec audit of `Cargo.lock` on every ready pull request. The rules for dependencies and `unsafe` code are in the [Engineering Standards](docs/rules/engineering-standards.md).
