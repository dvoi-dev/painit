# Obsidian-config fixture vault

This vault is a small, byte-stable fixture for the workspace integration tests in
[`tests/obsidian_compat_e2e.rs`](../../obsidian_compat_e2e.rs). It holds an
Obsidian `.obsidian/` directory with settings, a workspace layout, saved
workspaces, graph settings, a theme, and a CSS snippet, plus notes to restore.

Copy it to a temporary directory before mutating it; the tests never write here.
