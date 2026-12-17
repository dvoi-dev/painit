# Roadmap

Features and work still to come, grouped by area. Remove an entry in the PR that finishes it.

## Editor, Writing & Everyday Workflows

- Full multi-window workspace support (moving tabs between windows; single-note editable popouts are available today)

## Vault, Navigation & Security

- Multi-vault switcher in the UI: reopen the last vault by default on startup, recent-vaults list, and a native folder picker instead of typing paths manually
- Vault diagnostics / health check (broken `[[wikilinks]]`, orphan notes, unused attachments, invalid frontmatter)
- Client-side encryption for individual notes or folders (e.g. via `age`), so the rest of a vault can be synced safely with Git

## Git, Integrations & Automation

- Built-in Git manager as a default core plugin, including per-note version history and diffs
- Local CLI and MCP server for AI agents (structured access to search, backlinks, frontmatter, and Bases; active only while the app is running)

## Plugins & Themes

- Connect Wasm plugins to the real vault (they only see an in-memory copy today)
- Apply keymap plugins and Wasm Markdown transforms at runtime
- Theme browser and CSS-style snippets loaded from plugin manifests
- Plugin manager in the settings: install, enable, disable, and update plugins
- Plugin SDK with an authoring guide and an example plugin

## Quality, Performance & Linux Release

- Performance test with a 5,000-note vault
- Manual check of IME, HiDPI, and clean shutdown on Wayland and X11
- Measurable performance and memory budgets in CI
- Local crash reports
- AppStream metadata
- Linux packages: Arch `PKGBUILD` and AppImage
- Automated release builds with checksums

## Later

- Page preview (hover popover for `[[wikilinks]]`)
- Web clipper replacement: turn a URL or clipboard HTML into a Markdown note
- Export a note to PDF and HTML (including the export catalog commands)
- Spell checking, per vault and per language
- Audio and voice notes
- Accessibility: screen reader support, keyboard focus, and a high-contrast theme
- Localized interface, starting with German (English-only until then)
- Windows and macOS packages (Linux remains the primary focus first)

## Suggested Order & Dependencies

0. **Prerequisites (GitHub issues #151–#155):** Fix existing bugs first, especially `trashOption` (#154) and persisting community-plugin toggles (#155).
1. **Everyday Workflows & Navigation:** Multi-vault switcher (native folder picker + reopen last vault) → finish UI wiring for existing core features (attachments, Note Composer, formatting commands) → vault-wide find & replace, outline editing, Markdown linter, vault diagnostics, and full multi-window workspace support.
2. **Linux Release & Stability:** 5,000-note benchmark, Wayland/X11 manual check, and local crash reports → CI performance and memory budgets → AppStream metadata and Arch `PKGBUILD` / AppImage → automated release builds with checksums.
3. **Git, Encryption & Agent Access:** Design client-side encryption alongside the built-in Git core plugin so locked files are cleanly ignored by search/diagnostics and never diffed as plaintext → attach the local CLI/MCP server to the running app's single-instance IPC.
4. **Plugin Ecosystem (strict order):** Real vault access for Wasm plugins → runtime keymaps/transforms, CSS snippets, and theme browser → settings plugin manager → Plugin SDK, authoring guide, and example plugin once the API is stable.
5. **Later:** Work through the deferred items in the **Later** section above.
