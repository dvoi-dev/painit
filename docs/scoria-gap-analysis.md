# Scoria feature gaps

Comparison of the Scoria 0.8.1 manual (scoria.cc/docs) against painit's user guide and code
on 2026-12-21. Tick a box to pick a feature; add extra details on the `Notes:` line below it.

## Search

- [x] Full boolean query grammar: `OR` and parentheses
  Notes:
- [x] Regex search `/pattern/flags`
  Notes:
- [x] `match-case:` and `ignore-case:`
  Notes:
- [x] Scoped operators `line:()`, `block:()`, `section:()`, `task:()`, `task-todo:()`, `task-done:()`
  Notes:
- [x] Frontmatter property queries `[status]`, `[status:done]`, `[priority:>3]`
  Notes:
- [x] Parent tag matches child tags (`tag:#project` includes `#project/scoria`)
  Notes:
- [x] Explain search terms (parse tree view)
  Notes:
- [x] Sortable search results
  Notes:
- [x] Foldable file groups and expandable ±1 line context
  Notes:
- [ ] Copy search results (24 link/list formats)
  Notes:
- [ ] Bookmark a search query
  Notes:
- [ ] Search canvas text cards
  Notes:

## Editor and Live Preview

- [x] Spellcheck (Hunspell dictionaries, squiggle, suggestions, Add to dictionary, multiple languages)
  Notes:
- [x] Page preview hover popover (wikilinks, links, embeds, headings, panes, graph nodes)
  Notes:
- [x] Edit the note inside a page preview popover
  Notes:
- [x] Table grid editing in Live Preview (cells, Tab/Shift+Tab, arrows, Enter, auto-grow)
  Notes:
- [x] Inline math typeset in Live Preview
  Notes:
- [x] Wire HTML-to-Markdown paste conversion (`autoConvertHtml`; `to_markdown` exists but is unused)
  Notes:
- [x] Paste file-manager copied files and rich HTML via `wl-paste` / `xclip`
  Notes:
- [x] Plain click on a rendered link in Live Preview follows it
  Notes:
- [x] Find/replace: regex toggle, match-case toggle, match counter
  Notes:
- [x] Find/replace: `$1` capture group replacement
  Notes:
- [x] Find all that turns every match into a cursor
  Notes:
- [x] Multiple cursors via Alt+click (beyond add cursor above/below)
  Notes:
- [x] Rendered HTML in notes (`<sup>`, `<sub>`, `<small>`, `<details>`, `<pre>`, blocks, `<img>`, tables with `colspan`/`rowspan`/`<caption>`, inline `style` subset)
  Notes:
- [x] Obsidian Markdown details (setext headings, any-character task box, bare URL/email autolinking, emphasis/backtick edge cases)
  Notes:

## Reading view and Markdown

- [x] Live `.base` embeds (full interactive base)
  Notes:
- [x] Live `.canvas` embeds (minimap, open on click)
  Notes:
- [x] Audio playback player (MP3, WAV, M4A, 3GP, FLAC, Ogg, Opus; seek, volume, mute, speed)
  Notes:
- [x] Audio recorder core plugin (`audio-recorder:start/stop`, AAC-LC m4a)
  Notes:
- [x] Code block copy button in reading view
  Notes:
- [x] "Download attachments for current file" (`editor:download-attachments`)
  Notes:
- [x] Export to PDF as paginated reading view (`workspace:export-pdf`)
  Notes:

## PDF

- [x] PDF text selection and copy
  Notes:
- [x] Copy as quote / Copy link to selection
  Notes:
- [x] `#page=N&selection=...` PDF links
  Notes:
- [x] Two-page spreads
  Notes:
- [x] Adapt to theme
  Notes:
- [x] Password prompt
  Notes:
- [x] PDF find bar
  Notes:
- [x] PDF page sidebar
  Notes:

## Panes and navigation

- [x] All properties pane (vault-wide keys with counts and types)
  Notes:
- [x] Editable File properties pane in every view mode (painit's is read-only)
  Notes:
- [x] Backlinks: Link button on unlinked mentions
  Notes:
- [x] Backlinks: Show more context
  Notes:
- [x] Backlinks: sort order
  Notes:
- [x] Backlinks: in-pane search filter
  Notes:
- [x] Backlinks: per-pane persisted state
  Notes:
- [x] Backlinks in document at the bottom of notes
  Notes:
- [x] Linked views (Backlinks, Outgoing, File properties, Outline, local graph beside a note)
  Notes:
- [x] Linked tabs (Link with tab / Unlink tab)
  Notes:
- [x] Graph: link graph tabs to note tabs
  Notes:
- [x] Graph: sidebar local graph from `workspace.json`
  Notes:
- [x] Graph timelapse command wired (`graph:animate`; core module exists)
  Notes:
- [x] Quick switcher: unresolved link targets listed as "not created" (Enter creates)
  Notes:
- [x] Quick switcher: Shift+Enter creates the typed name
  Notes:
- [x] Command palette: pinned commands from `command-palette.json`
  Notes:
- [x] Command palette: recently run section
  Notes:
- [x] Outline: auto-scroll toggle
  Notes:
- [x] Outline: expand/collapse all
  Notes:
- [x] Outline: search filter
  Notes:
- [x] Tags pane: sort orders
  Notes:
- [x] Tags pane: search filter
  Notes:
- [x] Tags pane: hide/show nested tags toggle
  Notes:

## Windows and workspace

- [x] Window zoom via `Ctrl+=` / `Ctrl+-` / `Ctrl+0` (persisted per vault)
  Notes:
- [x] Always on top for popouts
  Notes:
- [x] Reload app without saving (`app:reload`)
  Notes:
- [x] Popout windows with full tabs and splits
  Notes:
- [x] Move tabs between windows
  Notes:
- [x] Restore popout floating geometry on launch
  Notes:
- [x] Drag a tab between groups or onto a group's edge to split
  Notes:
- [x] Tab menu: Close others / Close tabs after / Close all
  Notes:
- [x] Saved workspaces with a manage window
  Notes:
- [x] Settings in its own window (`settingsPopoutWindow`)
  Notes:
- [x] URI `?action=daily` support
  Notes:

## Files

- [x] Six file-explorer sort orders (name, modified, created, asc/desc)
  Notes:
- [x] Auto-reveal current file toggle
  Notes:
- [x] Expand all / Collapse all
  Notes:
- [x] Copy path submenu (Obsidian URL, vault path, system path)
  Notes:
- [x] Open in default app
  Notes:
- [x] Show in system explorer
  Notes:
- [x] Search in folder
  Notes:
- [x] New canvas / New base from the folder menu
  Notes:
- [x] Folder creation flow (`Untitled`, inline rename)
  Notes:
- [x] File-name validation matching Obsidian's forbidden characters
  Notes:

## Canvas and Bases

- [x] Canvas export as image (`canvas:export-as-image`)
  Notes:
- [x] Canvas view settings (wheel behavior, zoom thresholds, snapping, read-only)
  Notes:
- [x] Canvas card/link color editing
  Notes:
- [x] Canvas embed minimap
  Notes:
- [x] Bases range selection (Shift+arrows/click, Ctrl+A)
  Notes:
- [x] Bases Ctrl+C/V as TSV
  Notes:
- [x] Bases Delete clears a range
  Notes:
- [x] Bases undo/redo per cell edit, exact note bytes restored
  Notes:
- [x] Canvas search indexing and canvas backlinks
  Notes:

## Plugins

- [ ] WASM plugins with working access to the real vault (read/modify, line endings and BOM kept)
  Notes:
- [ ] Plugin metadata cache API (links, embeds, tags, headings, sections, blocks, frontmatter, footnotes)
  Notes:
- [ ] Plugin link resolution API (`metadata.resolve`)
  Notes:
- [ ] Plugin `data.json` load/save
  Notes:
- [ ] Plugin status notices
  Notes:
- [ ] Plugin code block renderers for fence languages
  Notes:
- [ ] Plugin command checks (`check(id, active-path)`)
  Notes:
- [ ] Plugin time limits and error recovery
  Notes:

## Settings and Obsidian compatibility

- [x] Read and write the vault's `.obsidian/` folder (opens a vault with existing Obsidian settings, workspace, graph)
  Notes:
- [x] Theme and CSS snippet custom properties from `.obsidian/themes/` and `.obsidian/snippets/`
  Notes:
- [x] List Obsidian community plugin manifests in Settings (read-only)
  Notes:
- [x] `types.json` property types
  Notes:
- [x] Per-plugin settings tabs
  Notes:
- [x] Excluded-files regex rules
  Notes:
- [x] Ribbon configuration read from workspace
  Notes:

## File recovery

- [x] Snapshots of canvases too
  Notes:
- [x] "Show changes" line diff against the current file
  Notes:
- [x] Clear all history
  Notes:

## Where painit is ahead (keep)

- Local CLI + MCP server for agents, `painit://` open/new/search, single-instance handover.
- Client-side age encryption, vault diagnostics, built-in Git manager, vault-wide search and
  replace (Scoria explicitly has no vault replace).
- Declarative theme/keymap/snippet plugins and plugin panels (Scoria plugins have no settings
  tabs, views, menus, events, or editor decorations yet).
