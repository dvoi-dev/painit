# Obsidian-compatibility fixture vault

This vault is a small, byte-stable fixture for the workspace integration tests in
[`tests/obsidian_compat_e2e.rs`](../../obsidian_compat_e2e.rs). It pairs sparse
`.painit` configuration files (including keys this crate does not know, which a
load/save round trip must keep) with notes that exercise aliases, tags, links,
backlinks, search, switcher ranking, and templates.

Copy it to a temporary directory before mutating it; the tests never write here.
