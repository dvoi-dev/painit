# Roadmap

Features and work still to come, grouped by area. Remove an entry in the PR that finishes it.

## Quality, Performance & Linux Release

- Manual check of IME, HiDPI, and clean shutdown on Wayland and X11

## Agent Access and Automation

- Write-capable CLI and MCP tools for creating, appending to, and updating notes and properties, with per-vault opt-in, dry-run, path checks, and local-history snapshots
- Quick capture through `painit://new?text=...` and matching CLI actions that create a note from text

## Vault-Wide Refactoring

These share one preview, conflict, and undo pipeline.

- Rename or merge tags across the vault
- Rename or merge frontmatter properties across the vault
- Rename a heading and update `[[Note#Heading]]` links (wires `editor:rename-heading`)
- Regex replace in the vault with capture groups and a diff preview

## Daily Notes

- Calendar pane with a month grid, markers for existing daily notes, and click to open or create a note
- Weekly and monthly periodic notes

## PDF

- Persistent PDF annotations: highlights and notes, an annotation sidebar, and inserting a quote with a link into a note

## Editor

- Apply declarative snippet packs in the editor from a Tab trigger or the slash menu

## Plugin Development

- `painit plugin new` scaffold, hot reload during development, and installing plugins from a ZIP or URL

## Command Catalog

- Wire `Mod+9` to `workspace:goto-last-tab`
- Tab switcher overlay (`app:show-tab-switcher`)
- Debug info dialog (`app:show-debug-info`)

## Backup and Export

- Vault backup as a ZIP archive with restore
- Static HTML export of the whole vault

## Bases

- Chart view for Bases

## Design

- Design update (Not allowed to work on)

## Later

- Accessibility: screen reader support and keyboard focus
- Localized interface, starting with German (English-only until then)
- Windows and macOS packages (Linux remains the primary focus first)

## Suggested Order & Dependencies

1. **Linux Release & Stability:** Wayland/X11 manual check (owner).
2. **Non-UI features:** command catalog gaps that add no surface, vault-wide refactoring, agent access and automation, snippet packs, plugin development, and backup and export.
3. **Accessibility:** keyboard focus and screen reader support, before new UI surfaces land.
4. **UI features:** tab switcher and debug info, daily-note calendar, PDF annotations, and the Bases chart view.
5. **Localized interface:** German first, once the strings of the features above exist.
6. **Windows and macOS packages:** last, once the feature set is stable.
7. **Design update:** when the owner allows it.
