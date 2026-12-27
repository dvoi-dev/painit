# Workspace Integration Tests

Tests that span several crates live here. Tests for a single crate live in that crate. Each file is declared as a `[[test]]` target in the `Cargo.toml` of the crate that owns it, and must run without a display server.

The general test rules are in the [Engineering Standards](../docs/rules/engineering-standards.md#tests).

## Fixture Vaults

[`fixtures/vault-obsidian-compat/`](fixtures/vault-obsidian-compat/) is a
byte-stable Obsidian-compatibility vault used by
[`obsidian_compat_e2e.rs`](obsidian_compat_e2e.rs). It pairs sparse `.painit`
configuration (including keys newer than this crate, which a save must not
drop) with notes for link resolution, backlinks, search, switcher ranking, and
templates, plus a canonical `.canvas` and `.base` file for byte-for-byte
round-trip checks. Tests copy it into a temporary directory before writing; the
tracked fixture is never modified.

[`fixtures/vault-obsidian-config/`](fixtures/vault-obsidian-config/) is a
byte-stable Obsidian vault with `.obsidian/` settings, a workspace layout,
saved workspaces, graph settings, a theme, and a CSS snippet. The same test
file checks that painit reads them and writes changes back to `.obsidian/`
without creating `.painit/`.
