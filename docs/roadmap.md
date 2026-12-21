# Roadmap

Features and work still to come, grouped by area. Remove an entry in the PR that finishes it.

## Editor & Live Preview

- Table grid editing in Live Preview (cells, Tab/Shift+Tab, arrows, Enter, auto-growing columns)
- Typeset inline math in Live Preview
- Wire HTML-to-Markdown paste conversion (`autoConvertHtml`; `to_markdown` exists but is unused)
- Paste file-manager copied files and rich HTML via `wl-paste` and `xclip`
- Plain click on a rendered link in Live Preview follows it
- Find and replace: regex toggle, match-case toggle, match counter
- Find and replace: capture group replacement (`$1` to `$9`)
- Find all that turns every match into a cursor
- Multiple cursors via Alt+click
- Render HTML in notes: `<sup>`, `<sub>`, `<small>`, `<details>`, `<pre>`, block elements, `<img>`, tables with `colspan`/`rowspan`/`<caption>`, and the inline `style` subset
- Obsidian Markdown details: setext headings, any-character task boxes, bare URL and email autolinking, emphasis and backtick edge cases

## Reading View & Markdown

- Live `.base` embeds
- Live `.canvas` embeds with a minimap that opens on click
- Code block copy button in Reading view
- "Download attachments for current file" (`editor:download-attachments`)

## PDF

- PDF text selection and copy
- Copy as quote and Copy link to selection
- `#page=N&selection=...` PDF links
- Two-page spreads
- Adapt to theme
- Password prompt
- PDF find bar
- PDF page sidebar

## Panes & Navigation

- All properties pane with vault-wide keys, counts, and types
- Editable File properties pane in every view mode
- Backlinks: Link button on unlinked mentions
- Backlinks: Show more context
- Backlinks: sort order
- Backlinks: in-pane search filter
- Backlinks: per-pane persisted state
- Backlinks in document at the bottom of notes
- Linked views (Backlinks, Outgoing links, File properties, Outline, local graph) beside a note
- Linked tabs (Link with tab and Unlink tab)
- Graph: link graph tabs to note tabs
- Graph: sidebar local graph from `workspace.json`
- Wire the graph timelapse command to the existing `graph/timelapse.rs` core module
- Quick switcher: list unresolved link targets as "not created" and create them on Enter
- Quick switcher: Shift+Enter creates the typed name
- Command palette: pinned commands from `command-palette.json`
- Command palette: recently run section
- Outline: auto-scroll toggle
- Outline: expand and collapse all
- Outline: search filter
- Tags pane: sort orders
- Tags pane: search filter
- Tags pane: hide/show nested tags toggle

## Windows & Workspace

- Window zoom via `Ctrl+=`, `Ctrl+-`, `Ctrl+0`, persisted per vault
- Always on top for popouts
- Reload app without saving (`app:reload`)
- Popout windows with full tabs and splits
- Move tabs between windows
- Restore popout floating geometry on launch
- Drag a tab between groups or onto a group's edge to split
- Tab menu: Close others, Close tabs after, Close all
- Saved workspaces with a manage window
- Open Settings in its own window (`settingsPopoutWindow`)
- URI `?action=daily` support

## Files

- Six file-explorer sort orders (name, modified, created; each ascending and descending)
- Auto-reveal current file toggle
- Expand all and Collapse all
- Copy path submenu (Obsidian URL, vault path, system path)
- Open in default app
- Show in system explorer
- Search in folder
- New canvas and New base from the folder menu
- Folder creation flow (`Untitled`, inline rename)
- File-name validation matching Obsidian's forbidden characters

## Canvas & Bases

- Canvas export as image (`canvas:export-as-image`)
- Canvas view settings (wheel behavior, zoom thresholds, snapping, read-only)
- Canvas card and link color editing
- Canvas embed minimap
- Bases range selection (Shift+arrows, Shift+click, Ctrl+A)
- Bases copy and paste ranges as TSV (Ctrl+C/V)
- Bases Delete clears a range
- Bases undo/redo for cell edits, restoring exact note bytes
- Canvas search indexing and canvas backlinks

## Settings & Obsidian Compatibility

- Read and write the vault's `.obsidian/` folder so a vault opens with its existing Obsidian settings, workspace, and graph
- Theme and CSS snippet custom properties from `.obsidian/themes/` and `.obsidian/snippets/`
- List Obsidian community plugin manifests in Settings (read-only)
- Support `types.json` property types
- Per-plugin settings tabs
- Excluded-files regex rules
- Ribbon configuration read from `workspace.json`

## File Recovery

- Snapshots of canvases too
- Show changes line diff against the current file
- Clear all history

## Plugins & Themes

- Apply keymap plugins and Wasm Markdown transforms at runtime
- Theme browser and CSS-style snippets loaded from plugin manifests
- Plugin manager in the settings: install, enable, disable, and update plugins
- Plugin SDK with an authoring guide and an example plugin

## Quality, Performance & Linux Release

- Manual check of IME, HiDPI, and clean shutdown on Wayland and X11

## Design

- Design update (Not allowed to work on)

## Later

- Page preview: hover popover for wikilinks, Markdown links, embeds, headings, panes, and graph nodes, including editing inside the popover
- Web clipper replacement: turn a URL or clipboard HTML into a Markdown note
- Export a note to PDF (paginated reading view, `workspace:export-pdf`) and HTML (including the export catalog commands)
- Spell checking, per vault and per language, with Hunspell dictionaries, suggestions, and Add to dictionary
- Audio and voice notes, including an audio playback player and the audio recorder core plugin (`audio-recorder:start/stop`)
- Plugin API: WASM plugins with working access to the real vault (read/modify files, line endings and BOM preserved)
- Plugin API: metadata cache (links, embeds, tags, headings, sections, blocks, frontmatter, footnotes)
- Plugin API: link resolution (`metadata.resolve`)
- Plugin API: `data.json` load and save
- Plugin API: status notices
- Plugin API: code block renderers for fence languages
- Plugin API: command checks (`check(id, active-path)`)
- Plugin API: time limits and error recovery
- Accessibility: screen reader support, keyboard focus, and a high-contrast theme
- Localized interface, starting with German (English-only until then)
- Windows and macOS packages (Linux remains the primary focus first)

## Suggested Order & Dependencies

1. **Linux Release & Stability:** Wayland/X11 manual check.
2. **Scoria parity:** Work through the area sections above.
3. **Plugin Ecosystem (strict order):** Real vault access for Wasm plugins → runtime keymaps/transforms, CSS snippets, and theme browser → settings plugin manager → Plugin SDK, authoring guide, and example plugin once the API is stable.
4. **Later:** Work through the deferred items in the **Later** section above.
