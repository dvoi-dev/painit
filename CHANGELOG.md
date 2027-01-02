# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.17.0] - 2027-01-02

### Added

- Plugin development: `painit plugin new` scaffolds declarative and Wasm plugins, `painit plugin install` and the Settings install dialog accept folders, ZIP archives, and URLs, and plugin folder changes reload live (with `--dev-plugin` reloading a development plugin without a new permission prompt).
- add Callout Studio callouts and plugin keychain secrets (f962725)
- plugins: scaffold plugins, install from ZIP or URL, and hot reload (88bd1aa)
- ui: select table cells and delete rows, columns, and cells (21cb172)

### Fixed

- lint: satisfy strict clippy across workspace targets (85e3a3e)
- lint: resolve clippy and dead-code warnings from the review fixes (c95a312)
- plugins: reuse cached transforms for previews and task toggles (82aea69)
- keychain: never show a stored secret in the edit dialog (7924aae)
- preview: key details folds on a parse ordinal (47473cd)
- export: write HTML exports under a free name (aaf779a)
- editor: keep table cell separators when deleting a word (ea961a1)
- plugins: compute Wasm transforms and command checks off the UI thread (089b989)
- graph: clamp extreme force settings from graph.json (a3a1811)
- lint: exempt tests from the panic lint like unwrap and expect (0fab467)
- actions: guard web clip completion and block restart during replacement (ada6582)
- settings: surface keychain load failures and keep disk config changes (3a0594f)
- app: merge only changed settings, surface keychain load errors and avoid plugin lock filtering (4070e9e)
- hotkeys: keep user overrides above defaults and stop recording on close (cc40317)
- canvas: reset shared card editor history between cards (4c45f99)
- agent: refuse CLI and MCP writes over unseen on-disk changes (838fff6)
- preview: toggle tasks on the owning note, protect PDF sidecars and keep replaced text (3defeb6)
- preview: parse every tab's preview when stacked tabs are shown (8534c86)
- ui: refresh sidebar panes off the UI thread and keep them vault-scoped (20dafee)
- views: honour Bases types and YAML casing, cull graph labels, step graph privately (1a826f9)
- canvas: relink canvas cards on rename and move, and export off the UI thread (df31417)
- composer: refuse extracting a selection that changed while the picker was open (ab11ebd)
- preview: hide code fences inside comments and resolve PDF embeds from the note (73552cf)
- platform: make settings writes merge fresh disk config and refuse unreadable keychains (1dd8d55)
- rich: read filled stroked text once, invert stencil masks and cap outline titles (7c5c862)
- settings: persist unpinning the last command palette pin (2e455a3)
- core: resolve the remaining core review findings (afef1bc)
- canvas: cap the undo history at 100 steps (67982f0)
- paste: count indented fences inside pasted code blocks (6ed13a5)
- refactor: replace every match in vault-wide regex edits (407f439)
- plugins: keep other plugins running when one fails, and keep plugin data (0c118b5)
- archive: keep colon names in backups and exports, report skipped entries (b007d54)
- watcher: keep a removal after a note is recreated and deleted in one batch (cf804ba)
- plugins: ignore data file temp writes when watching plugin roots (0ebd80b)
- platform: make note encryption durable and keep file modes (075925d)
- search: report overlapping frontmatter tag matches again (c1886a3)
- diagnostics: still find HTML attributes that span lines (c15aa77)
- platform: clear plaintext recovery snapshots when encrypting (f778f6e)
- platform: stop foreign git repositories from running programs (e05b70c)
- suggest: do not highlight a callout row with an alias match's ranges (d3d46c5)
- bases: support the two-digit week-year tokens in format() (c2b5300)
- search: highlight single-quoted frontmatter property keys (b650ced)
- diagnostics: ignore HTML attributes inside fenced code (1b5f986)
- attachments: skip code fences the way the Markdown parser does (068cef5)
- editor: treat underscore as a word character for snippet triggers (18d53af)
- search: highlight frontmatter tags ignoring case (7ddaf67)
- callouts: honour aliases, palette overrides, hex metadata, and parser fences (d236659)
- lint: make the workspace clippy-clean again (d45d0eb)
- callouts: keep settings accents and CSS export theme-aware (dcca00f)
- callouts: resolve light/dark palettes, refresh Live Preview, and keep links (e9fcc2c)
- keychain: redact secret values in Debug and reject rename collisions (65f0b9c)
- icons: update the registered icon count test (c7859c3)
- ui: keep Live Preview table rows tall enough for spaces and images (5019ba9)

### Changed

- bump fancy-regex from 0.21.0 to 0.22.0 (#345) (2140dcd)
- bump x11rb from 0.13.2 to 0.14.0 (#343) (cd67c5d)
- bump wasmtime from 51.0.2 to 52.0.1 (#344) (1fee488)
- repo: point project links at DamavoiZ/painit (932ec74)
- bump harfrust from 0.12.0 to 0.16.2 (#338) (ec9ac7c)
- bump the cargo-minor-patch group with 8 updates (#337) (c92a6e9)
- deps: update zbus and zgvariant for RUSTSEC-2026-0752 and RUSTSEC-2026-0751 (35734bd)
- ui: tighten table cell selection menu and tests (375f298)
- ui: share inline widget metrics between renderer and table geometry (703b3d1)

## [0.16.11] - 2026-12-30

### Added

- Screen reader support and keyboard focus: workspace controls expose AccessKit roles, names, and state, Tab and F6 move focus, and focused controls show a visible ring ([Accessibility](docs/user/accessibility.md)).
- ui: add screen reader support and keyboard focus (92f1320)
- bases: add a chart view (426fda5)
- ui: show press, drag, resize and text cursors (b92a75c)
- add vault backup, restore, and static HTML export (aa0e765)
- editor: apply declarative snippet packs from Tab and the slash menu (f38fbbe)

### Fixed

- bases: polish chart accessibility and layout (98e09e1)
- ui: satisfy clippy in the Bases chart view (d0642d7)
- deps: bump zbus and zvariant past RustSec advisories (9afe950)
- compile and lint the workspace for Windows (a6150fe)
- ui: keep the cursor right when the view changes under the pointer (eac5646)
- cli: use real command names in archive help (9400176)
- cli: list vault archive commands in top-level help (d428416)
- editor: remove a redundant clone in the snippet trigger test (76231c0)
- editor: add the snippet backend trait methods left out of f38fbbe (02748e3)

### Changed

- core: keep fence state with the markdown block parser (af6c25c)
- platform: extract the watcher batch accumulator into a module (48619c5)
- core: extract the text buffer undo history into a module (57d937d)
- cli: share one stdout helper across CLI modules (be5f0ff)
- ui: extract the preview HTML parser into its own module (7448f47)
- core: split markdown inline scanning and tests into modules (feeccb0)
- ui: split workspace_window rendering and tests into modules (e3cdba7)
- app: split the desktop backend into submodules (c4656c2)
- ui: split text_area find and mouse handling into modules (90a07db)
- ui: split pdf_view into embed and tests modules (a6ead6c)

## [0.16.10] - 2026-12-29

### Fixed

- release: derive workspace crates in release-next.py (0b03568)

## [0.16.9] - 2026-12-29

### Added

- refine daily notes calendar and periodic note defaults (e111621)
- pdf: add persistent annotations and an annotation sidebar (663453a)
- add last-tab switching, tab switcher, and debug info (aac8328)
- add calendar pane and weekly and monthly periodic notes (e023f20)
- add vault-wide refactoring for tags, properties, headings and regex (3cc1389)
- add write-capable CLI and MCP access and quick capture (c8ace58)

### Fixed

- pdf: show the annotation sidebar when a sidecar fails to load (b6995c0)
- avoid indexing in PDF annotation sidecar test (92e4f17)
- scroll the selected tab switcher row into view (720b507)
- correct heading rename input and scope link updates per note (b04afc0)
- refresh workspace after agent writes and refine quick capture (2bca898)
- highlight: silence redundant_pub_crate on the hooks helper (3cadec5)
- app: skip unreadable entries when finding a socket by vault name (dba82af)
- align markdown extension, heading, and tag rules across core and UI (fba84b6)
- ui: unify settings rows, labels, and pluralization (33931f4)

### Performance

- ui: wake the UI thread instead of polling every 50 ms (5927d7d)
- build: stop watching the git index in the app build script (061c1ea)
- test: shrink large-note layout fixtures (198fef1)
- move syntax highlighting into its own crate (6257a0d)

## [0.16.8] - 2026-12-28

### Fixed

- ui: scroll wide Live Preview tables horizontally without clipping (31da3ed)
- update: raise the release download limit to 256 MiB (3526fd5)

## [0.16.7] - 2026-12-27

### Added

- ui: open release notes after an update (24359c7)
- graph: add folder tree and Obsidian-style force layout (b295ff8)
- ui: check for updates on startup and ask in a corner prompt (0b34879)
- ui: link the painit website from the Help card (8794a56)
- read and write the vault's .obsidian folder (b83af51)
- editor: add Hunspell spell checking (e646c6f)
- ui: wire page preview hover popover (4462fbe)

### Fixed

- ui: wrap long list items and scroll wide tables in the reading view (94eb600)
- resolve post-release review findings (7135122)
- ui: move the link hover code back into place (8c9fc34)

### Performance

- ui: skip hidden sidebar parses and per-keystroke copies (51e9527)
- ui: parse and render previews with fewer allocations (8741b14)
- core: skip capture allocation and count ASCII statistics in bytes (3c001af)

### Changed

- deps: update zbus 6.6.0 to 6.9.0 (bf152a6)

## [0.16.6] - 2026-12-27

### Fixed

- ship the license texts of all third-party code (5e77609)
- ui: align config reads and PDF scans with vault symlink policy (eed1069)
- platform: share vault directory guards and clarify symlink errors (e57fdf0)
- ui: report removed notes only when they were tracked (04627ad)
- ui: install plugins off the UI thread and guard catalog epochs (db9d800)
- ui: test raw HTML image export sources and allow raster data images (b7dc37c)
- core: apply one hidden-path policy to vault writes and tracking (81fdcc8)

## [0.16.5] - 2026-12-26

### Fixed

- platform: ignore hidden paths in watcher updates (8eb129b)
- ui: filter exported image sources and stale sockets (2ada477)
- plugins: serialize runtime mutations (9723222)
- platform: apply one hidden-path and markdown policy (5419a68)
- platform: confine vault-local reads to regular files (708bcb6)

## [0.16.4] - 2026-12-26

### Fixed

- recover audio recordings that a crash or forced quit cut off (ff62fe2)
- ui: release PDF page textures and keep only nearby thumbnails (b211d64)
- ui: keep non-ASCII text in quoted theme CSS strings (568b020)
- ui: let the window close when a recording cannot be saved (refs #269) (05b7ac9)
- ui: keep unsaved edits through renames, failed saves and vault operations (fixes #195, fixes #228, fixes #249, fixes #251, fixes #252, fixes #253, fixes #263, fixes #264) (00f982b)
- ui: write a failed recording to a fallback file and save it on close (refs #269) (d1955a2)
- ui: correct base file values, edit every layout, virtualise rows and follow changes (fixes #200, fixes #201, fixes #255, fixes #257, fixes #261) (bea70d1)
- ui: keep yaml valid when editing nested base properties (fixes #259) (8c2c39a)
- ui: protect composition, vim keys, table editing, undo and folds in the editor (fixes #194, fixes #242, fixes #243, fixes #244, fixes #245, fixes #246, fixes #247, refs #248) (984529d)
- ui: apply the new note location and smart list indent settings (fixes #268) (124354d)
- ui: keep a recording with its note and vault and never drop it (fixes #269) (bb72068)
- ui: keep the graph layout across edits and read creation times off the ui thread (fixes #260) (f8c6718)
- ui: export pdfs under a free name instead of replacing files (fixes #265) (2118c04)
- ui: confirm before clearing the whole vault's recovery history (fixes #270) (93bafe9)
- ui: skip frontmatter and urls when finding unlinked mentions (fixes #254) (b70b494)
- ui: refuse property names that already exist (fixes #266, fixes #267) (b91bb2a)
- ui: expand template dates with the configured templates formats (fixes #212) (05ee5b6)
- ui: keep canvas editing focus and load embeds in the background (532fe37)
- ui: size the standalone PDF embed through the shared renderer (refs #239) (7dcb7fb)
- core: resolve encoded attachment names and lint errors in review fixes (refs #216, refs #276) (5bd0b7d)
- platform: report interleaved renames once in event order (refs #228) (b6e632b)
- plugins: drop the lifetime fuel budget and fail writes without a vault (fixes #230, fixes #231) (48868f9)
- encryption: find a moved vault's key and never create a second one (fixes #229) (562dc60)
- watcher: keep renames in event order and report removals to non-note names (fixes #227, refs #228) (7d71120)
- keep code and links intact in text commands and convert large pastes off the ui thread (fixes #192, fixes #217, fixes #218, fixes #221, fixes #222) (07f824f)
- core: share a toggle between carets and repeat only the last vim insertion (fixes #219, fixes #220) (1351d97)
- core: export note text, scripts and widths faithfully to PDF (fixes #214, fixes #215, fixes #280) (52dd5c0)
- core: persist a cleared new note or attachment folder (fixes #211) (df360f1)
- core: strip link syntax and device names from downloaded file names (fixes #210) (585ede1)
- core: place tag highlights and apply negations across canvas cards (fixes #275, fixes #276) (c45f4c2)
- core: keep the closing fence and written numbers when merging notes (fixes #191, fixes #281) (d57397d)
- pdf: bound render and cache memory, refresh changed embeds, stop name tree loops (fixes #239, fixes #240, fixes #241) (2e9a046)
- theme: never panic or overflow on hostile stylesheet values (fixes #196) (e9637b9)
- core: bound Bases values, index file lookups and seed random() (ab96bfd)
- core: keep the table cursor inside a pasted block (fixes #273) (326bd6b)
- core: make the Bases median of numbers with a NaN be NaN (fixes #204) (f14f292)
- core: report regexp backtracking failures instead of panicking (fixes #189) (1330b31)
- core: render week and zone date tokens and refuse unsupported ones (fixes #213) (5419ba1)
- core: construct the fence state in a const context (7e6ffb2)
- core: end setext paragraphs at underlines and fences (refs #274) (0019155)
- core: move outline sections by the headings the outline lists (fixes #209) (2bf7bec)
- core: count percent-encoded attachment links as used (fixes #216) (ce12edc)
- core: keep both paths of notes that differ only in case (fixes #277) (ee64cdb)
- core: skip a leading BOM when listing Markdown links (fixes #278) (fd5f179)
- core: drop the table escape before a wikilink alias (fixes #208) (ca2714a)
- core: do not read tags from link destinations or HTML (fixes #207) (a2a8eaf)
- core: require a paragraph line above a setext underline (fixes #274) (e2375f1)
- core: detect code fences inside blockquotes and callouts (fixes #206) (8358b30)
- core: open block comments on any unmatched %% and parse text after the close (fixes #205) (1b06991)
- ui: find block and heading embed targets or say they are missing (fixes #237) (0ab0697)
- ui: do not open a fence on a backtick info string (fixes #236) (8ba3692)
- ui: keep backslashes in pipe table cells (fixes #232) (932aa1d)
- ui: toggle the task on the line the reading view shows (fixes #193) (e475602)
- ci: run the script unit tests in the repository check (fixes #225) (c16eb56)
- install: install the binary from cargo's target directory (fixes #226) (cca2f56)
- release: push main and tag atomically and keep path-justified releases (fixes #223, fixes #224) (d58fe52)

### Performance

- ui: highlight large code blocks in linear time and off the UI thread (6585dc4)
- ui: redo only the lines an edit changed in the editor (fixes #248) (45232dc)
- core: look for the table under the caret in its own lines only (refs #245, refs #248) (5c410a2)
- core: sort snap lines once and collect carried nodes in one pass (refs #262) (16265bf)
- core: convert pasted html in linear time (refs #217) (27cd95c)
- rich: lay mermaid diagrams out off the ui thread (fixes #238) (a0a278e)
- core: stop rescanning for a closing bracket in date formats (fixes #271) (0c806a2)
- core: re-resolve linking notes once per folder rename or delete (fixes #279) (e79bf2d)

### Changed

- core: read the PDF fallback font with skrifa instead of ttf-parser (refs #215) (1116661)
- core: keep block context in an enum instead of flags (8ac23f6)

## [0.16.3] - 2026-12-24

### Added

- Wasm plugins read and modify the active vault through `read-note` and `write-note`, with validated paths, hidden internal folders, atomic writes, and byte-exact BOM and line-ending preservation; `query-index`, `resolve-link`, and `metadata` now see the same vault ([Plugin SDK](docs/plugin-sdk.md#webassembly-plugins), [Plugins](docs/user/plugins.md#webassembly-plugins)).
- **Open settings in a new window** (`settingsPopoutWindow` in `app.json`, available under Settings → General) opens the Settings view in a dedicated window instead of the modal ([Getting started](docs/user/getting-started.md#settings)).
- **High contrast** accessibility palette in Appearance and the Theme browser, saved as `highContrast` in `appearance.json` ([Themes and CSS snippets](docs/user/themes.md)).
- Command Palette entries for **Outgoing links** (`outgoing-links:open`) and the **Local graph** sidebar view (`painit:show-local-graph`), completing the linked views beside the active note ([Sidebar panes](docs/user/search-and-commands.md#sidebar-panes)).
- **Web clipper: Create note from URL or clipboard HTML** (`painit:web-clip`) turns copied rich HTML or a clipboard `http(s)` URL into a Markdown note with a unique title ([Getting started](docs/user/getting-started.md)).
- Wasm plugins can read a note's metadata cache as JSON through the `metadata` host import (`vault:read`), covering headings, links, embeds, tags, blocks, sections, frontmatter, and footnotes ([Plugin SDK](docs/plugin-sdk.md#webassembly-plugins)).
- Wasm transform plugins can render fenced code blocks for their claimed languages through `code-blocks` and `process`, with errors shown above the preserved block ([Plugin SDK](docs/plugin-sdk.md#webassembly-plugins)).
- Wasm plugins can resolve Obsidian-style links against their vault view through the `resolve-link` host import (`vault:read`) ([Plugin SDK](docs/plugin-sdk.md#webassembly-plugins)).
- **Export to HTML...** (`painit:export-html`) writes a standalone `.html` file beside the active note with embedded CSS and escaped Markdown rendering ([Getting started](docs/user/getting-started.md)).
- Wasm plugins can export `check(command-id, active-path)` to hide unavailable commands from the Command Palette for the current note ([Plugin SDK](docs/plugin-sdk.md#webassembly-plugins)).
- Wasm plugins can show status notices with the `notice` host import; the newest notices replace the command's completion status in the workspace ([Plugin SDK](docs/plugin-sdk.md#webassembly-plugins)).
- Wasm plugins can read and replace their own `data.json` through the `load-data` and `save-data` host imports ([Plugin SDK](docs/plugin-sdk.md#webassembly-plugins)).
- The Appearance Themes section opens a **Theme browser** modal listing the default theme, installed `.painit/themes/` CSS themes, and declarative theme plugins, with one-click selection or enable ([Themes and CSS snippets](docs/user/themes.md)).
- Declarative plugin manifests can declare `styles = ["styles.css"]`; enabled plugins append those CSS sheets to the theme cascade after vault themes and snippets ([Plugins](docs/user/plugins.md#declarative-extensions), [Plugin SDK](docs/plugin-sdk.md#declarative-plugins)).
- **Settings → Community plugins** installs and updates plugins from a local folder through **Choose folder…** and each plugin row's **Update** button ([Plugins](docs/user/plugins.md#installing-and-updating)).
- **Settings → Canvas** edits `.painit/canvas.json` options (snapping, wheel behavior, card names, and Ctrl+drag action) and applies them to open canvases ([Canvas](docs/user/canvas.md)).
- **Settings → Quick switcher** edits `.painit/switcher.json`: existing-only, attachments, and all-file-types options now control what the quick switcher lists ([Search and commands](docs/user/search-and-commands.md#finding-a-note-quickly)).
- **Settings → Command palette** pins and unpins commands in `.painit/command-palette.json` with a toggle per command ([Search and commands](docs/user/search-and-commands.md#command-palette)).
- Added a [plugin SDK authoring guide](docs/plugin-sdk.md) and a working example declarative snippets plugin in `examples/plugins/journal-snippets`.
- File recovery snapshots canvases, shows each snapshot as a line diff against the current file, and adds **Clear all history** ([File recovery](docs/user/file-recovery.md)).
- `userIgnoreFilters` accepts `/regex/` rules matched against vault-relative paths ([Getting started](docs/user/getting-started.md#the-painit-folder)).
- Named workspace layouts save tabs, splits, stacked tabs, and pinned tabs in `.painit/workspaces.json` with a manager modal and the `workspaces:*` commands ([Workspace windows](docs/user/windows.md#saved-workspace-layouts)).
- **Export to PDF** (`workspace:export-pdf`) writes a paginated PDF beside the active note and honors `pdfExportSettings`; close-others and tab-group commands, `graph:animate`, and `graph:open-local` are wired in the palette.
- Reading view plays audio embeds in a player card, and the Audio recorder core plugin saves recordings as WAV attachments in the active note.
- Appearance applies `showRibbon` and `showViewHeader`, and hidden ribbon items from `workspace.json` are respected.
- Bases tables support cell range selection (`Shift+arrows`, `Shift+click`, `Ctrl+A`), TSV copy/paste with typed property values, and `Delete` clearing a range ([Bases](docs/user/bases.md#selecting-and-copying-cells)).
- The quick switcher lists unresolved link targets as **not created**, creates them on `Enter`, and creates the typed note name on `Shift+Enter` ([Search and commands](docs/user/search-and-commands.md#finding-a-note-quickly)).
- `painit://open?vault=...&action=daily` opens today's daily note, creating it when missing ([Getting started](docs/user/getting-started.md#the-painit-folder)).
- The tab context menu adds **Close tab**, **Close others**, **Close tabs after**, and **Close all** for the tab's pane, skipping pinned tabs.
- The Tags pane filters tags as you type and orders them by name (A to Z or Z to A) or frequency (high or low), with a **Nested** toggle between the tag tree and a flat list of full paths; the choices persist in `workspace.json`.
- The command palette lists commands pinned in `.painit/command-palette.json` first (marked **PINNED**) and then the commands run this session, most recent first ([Search and commands](docs/user/search-and-commands.md#command-palette)).
- Password-protected PDFs ask for a password in the viewer instead of showing an error card ([PDF](docs/user/pdf.md)).
- Bases tables undo and redo cell edits (paste, Delete, typed cells, checkboxes) with `Ctrl+Z` and `Ctrl+Shift+Z`, restoring exact note bytes ([Bases](docs/user/bases.md#selecting-and-copying-cells)).
- The PDF viewer has a find bar (`Ctrl+F`) that searches page text in the background, shows the match count, and jumps between matching pages ([PDF](docs/user/pdf.md)).
- Settings → Community plugins lists Obsidian community plugin manifests from `.obsidian/plugins/` read-only, with version, description, author, minimum Obsidian version, and desktop-only flag, while painit keeps running its own plugins ([Plugins](docs/user/plugins.md)).
- Property types in `.painit/types.json` override the inferred kinds shown in the Properties and All properties panes, following Obsidian's registered type names ([Editing](docs/user/editing.md#frontmatter-and-properties)).
- The PDF viewer has a **Pages** sidebar with thumbnails rendered in the background; clicking a thumbnail jumps to the page ([PDF](docs/user/pdf.md)).
- Canvas note cards and text-card links appear in a note's Backlinks pane under Linked mentions, and clicking them opens the canvas tab ([Canvas](docs/user/canvas.md)).
- The PDF viewer selects text by dragging or double-clicking a word and copies it with `Ctrl+C`, **Copy as quote**, or **Copy link to selection** from a right-click menu ([PDF](docs/user/pdf.md)).
- **Settings → Templates** edits the template folder and the `{{date}}` and `{{time}}` formats in `.painit/templates.json` ([Editing](docs/user/editing.md#slash-commands)).
- Settings lists **Backlinks** and **Templates** as their own plugin option tabs; the Backlinks tab toggles `backlinkInDocument` ([Search and commands](docs/user/search-and-commands.md#backlinks)).
- Enabled declarative keymap plugins apply their chord bindings to the command registry at runtime, mapped to painit command ids and overridden by user hotkeys ([Plugins](docs/user/plugins.md)).
- Tabs link to one another from the tab menu (**Link with tab...**, **Unlink tab**): linked note tabs in different panes follow each other's navigation, and a linked graph tab stays local around its note tab ([Workspace windows](docs/user/windows.md), [Graph view](docs/user/graph.md)).
- Tabs drag between split panes: drop on another pane's tab strip to move the tab, or on a pane edge to split it on that side ([Workspace windows](docs/user/windows.md)).
- The right sidebar shows a **Local graph** pane that follows the active note, with its shown state restored from the `localgraph` entry in `workspace.json` ([Graph view](docs/user/graph.md)).
- Enabled Wasm plugins with `markdown:transform` shape the Reading view's Markdown in plugin id order; transforms apply to previews only and cache invalidates when the plugin catalog changes ([Plugins](docs/user/plugins.md)).
- The PDF viewer offers one-page, two-page odd, and two-page even spreads from a toolbar button, drawing paired pages side by side and stepping one row at a time ([PDF](docs/user/pdf.md)).
- PDF links with `#page=N&selection=a,b,c,d` open the page and highlight the selected text; applying a subpath to an already open PDF updates its page and highlight ([PDF](docs/user/pdf.md)).
- plugins: give Wasm plugins the real vault (ab6e902)
- settings: open settings in a dedicated window (22c8c58)
- ui: add high contrast accessibility palette (7bcbe0a)
- ui: wire linked view sidebar commands (0d1ffd6)
- clipper: create notes from clipboard HTML or URL (159de36)
- plugins: add metadata cache host import (a814f5f)
- plugins: render fenced code blocks through plugins (fbb2e86)
- plugins: add link resolution host import (3166306)
- export: add standalone HTML note export (89008f8)
- plugins: support command availability checks (8bea9ee)
- plugins: add status notice host import (7107dd9)
- plugins: add data.json load and save host imports (051ca5b)
- ui: add Theme browser modal (8e5b113)
- bases: undo and redo cell edits from the table (5ac2849)
- ui: prompt for the password of an encrypted PDF (77ddc80)
- ui: order command palette by pinned and recent entries (4b89ae6)
- finish tab menu closes, tags pane controls, and daily URI (5d8096a)
- ui: wire Bases selection and quick switcher creation (f43d5eb)
- workspace: finish recovery, workspaces, audio, and catalog gaps (e0287f8)

### Fixed

- **Export to PDF** keeps wrapped paragraphs tight, drops a paragraph's top spacing at a page break, strips frontmatter the way the note parser does, and keeps a trailing `#` that is part of a heading's text ([Getting started](docs/user/getting-started.md#the-painit-folder)).
- Audio embeds report the duration of Ogg FLAC files, and a recorder that exits on its own no longer blocks a new recording ([Editing notes](docs/user/editing.md#audio-recording)).
- session: create a draft when renaming an unopened note (fd9b1ba)
- ui: finish popout removal integration for attachments and folder tabs (cbebb2a)
- plugins: queue plugin UI events per plugin and coalesce text input changes (fixes #296) (8288b4c)
- plugins: reload changed plugin files and clear stale diagnostics (fixes #293) (cba1680)
- ui: load canvas previews in the background (fixes #318) (2ca1a1c)
- ui: key secondary window preview cache by pane (fixes #315) (ecb7736)
- ui: drop stale vault-open and security completion results (fixes #326) (7cfc3f8)
- ui: collapse emptied panes in secondary window close and move paths (fixes #311) (4965fb9)
- search: re-read canvas text cards when a canvas changes (fixes #309) (7cb8498)
- slides: cut slides from parser thematic breaks (fixes #319) (9249b97)
- preview: match nested HTML tags by depth (fixes #298) (b883faa)
- ui: remove single-note popout view (fixes #310) (c267e1d)
- ui: rewrite downloaded links in inactive notes (fixes #331) (4491096)
- ui: remap external tabs and views when a folder moves (fixes #333) (a9780d8)
- ui: stop embedded audio when its player card is removed (fixes #316) (2d2d0b6)
- ui: update secondary window status when autosave clears dirty state (fixes #312) (4c55ac3)
- ui: scroll autocomplete and slash menus to the keyboard selection (fixes #301) (f8a5b8d)
- ui: keep the clipboard and bare carets when copying or cutting nothing (fixes #302) (9eb0be5)
- ui: keep outer folds closed when revealing a nested caret (fixes #303) (4bc9bb8)
- ui: clear pinned tabs when another vault opens (fixes #325) (6e6eb6c)
- ui: keep numeric-looking property text as text (fixes #329) (3bf67d3)
- ui: flush pending edits before destructive actions and deduplicate conflicts (fixes #306, fixes #323, fixes #324) (ebb0f4b)
- ui: skip the conflict for a pure external rename of a dirty note (fixes #307) (aeb3736)
- ui: clear pane document when a graph tab is active (fixes #330) (4dbba07)
- ui: honour --text-on-accent and pick readable primary ink (fixes #313) (6e864fa)
- ui: let CSS accent channels drive shell accent colours (fixes #314) (882944d)
- ui: clamp clicks in typewriter padding to the first row (fixes #304) (df63964)
- ui: paint edge labels on the canvas (fixes #321) (7d6382e)
- ui: keep the leading hash in canvas file card subpaths (fixes #320) (d61bfbb)
- ui: only hit canvas resize handles for a single selection (fixes #322) (12196a7)
- app: block on accepted sockets and reject empty forward answers (fixes #297) (dbca1f0)
- ui: stop click propagation from buttons and list rows (fixes #294) (d9f6bf5)
- install: escape the desktop Exec path for the string layer too (fixes #289) (cd89b4b)
- ci: run Packaging when the installed license files change (fixes #288) (4823cc8)
- core: keep indentation of tables nested in lists (fixes #282) (9388677)
- core: step Vim word motions by grapheme cluster (fixes #283) (2358ee9)
- core: keep counted Vim redo steps as separate undo steps (fixes #284) (610a6a0)
- core: normalize clipboard line endings in Vim put (fixes #285) (af903ae)
- platform: prefer broad-format audio players and report failed exits (fixes #292) (a838673)
- ui: load changed plugin input values on later renders (fixes #295) (3615bd7)
- settings: clear the popout handle when its window closes (d6e59fd)
- repair PDF export, audio metadata, and large-view lookups (92f8f87)
- files: open vaults with folder links and find every copied note (7325f8a)
- scripts: avoid duplicate changelog entries on release (c407f11)
- security: start vault plugins only with the user's permission (#188) (3cb3b4f)

### Changed

- license: switch the project from Apache-2.0 to MIT
- Bases cards, list, and kanban views find each row's flat index without scanning the whole table, and the canvas minimap, edge painting, and edge hit testing resolve nodes once instead of per edge.
- ui: use map_or for the startup result to satisfy clippy 1.101 (4c828d3)
- ui: delete unused inline_field and title_field modules (fixes #305) (7bc829e)
- resolve clippy warnings in review fixes (1ddbd8f)
- load css styles from declarative plugin manifests (0c63b96)
- install and update plugins from a folder in settings (bd7fb0a)
- add a canvas settings tab (ab728f5)
- add a quick switcher settings tab and switcher config (2d867bf)
- add a command palette settings tab (118a4d6)
- fix tag frequency sort test fixture (50e8e87)
- fix test backend settings and clear clippy warnings (b4b8d06)
- add a sidebar local graph pane (5e4d041)
- drag tabs between panes and onto pane edges (842f75a)
- add plugin SDK authoring guide and example plugin (5e1be3c)
- apply Wasm Markdown transforms to reading previews (56c6314)
- add linked tabs and linked graph tabs (d3326ac)
- apply keymap plugin bindings at runtime (6c660b9)
- add Backlinks plugin options tab (ffbb351)
- add a Templates settings tab (eaf99e0)
- add PDF text selection, copy, quote, and link actions (e5b4d33)
- add PDF spreads and selection link highlights (636ec0f)
- show canvas card links in the backlinks pane (4b4e590)
- add a thumbnail page sidebar to the PDF viewer (07b09a0)
- support types.json property types in the property panes (bde4902)
- list obsidian community plugin manifests in settings (119a8b8)
- add a find bar to the PDF viewer (d8b75a9)
- core: split the text buffer tests and vim motion helpers (bfbe296)
- apply the full-text review follow-ups (72637f9)
- core: split the full-text search engine by concern (fcdf119)
- platform: share the vault path helpers across platforms (322279a)
- core: tighten module boundaries after the splits (688fb77)
- platform: split the vault filesystem module into files (d2d20fe)
- core: split the index module by topic (09771a2)
- core: split the search module by topic (eace5b7)
- ui: move the backlinks logic out of the interface code (b99ef52)
- ui: split the workspace view by topic (d6e12c9)

### Removed

- Removed the test-only sandbox vault from the Help menu and command catalog.

### Performance

- ui: single-pass mention matching with a cheap content prefilter (fixes #317) (487b2f1)
- ui: move Bases agent queries to the background executor (fixes #308) (5076d62)
- rich: bound PDF render work and mask dark recolouring (fixes #300) (14c0afd)
- ui: read the latest history snapshot time from file names (fixes #327) (c50777e)
- ui: split code block highlights by line instead of rescanning spans (fixes #299) (4d7f563)
- ui: avoid quadratic selection lookups while painting a canvas (c9dff71)

## [0.16.2] - 2026-12-23

### Added

- ui: [MPR] redesign settings, polish ui, and add accent color (41a5301)
- theme: switch default palette to monochrome dark (f6b7b30)

### Fixed

- bases: sort columns of mixed numbers and text without crashing (#185) (bed5fcd)
- security: ask before a painit link changes an existing note (#187) (682d30d)
- [MPR] survive damaged PDFs and name hotkey conflicts (#186) (92b2cf6)
- keep slow work off the UI thread (#182) (8ff2b7a)
- [MPR] show images on slides, current embeds, and matching graph notes (#181) (f636467)
- make the settings that did nothing take effect (#180) (61bf223)
- [MPR] follow links, toggle tasks, and format without surprises (#179) (61c6df4)
- [MPR] keep vaults usable when parts of them are not (#178) (22ffa68)
- [MPR] stop losing edits and file formats on save (#177) (6865b7a)
- security: [MPR] keep vault content and repositories from reaching outside the vault (#176) (5763bdc)
- [MPR] keep links working on rename and stop the formatter from changing content (#175) (9492a68)
- [MPR] stop crashes and freezes from pasted text, slash commands, and hostile files (#174) (f42f12f)

### Changed

- assets: update painit logo and raster icons (bdb289e)
- keep local reference material under .temp (0070b55)

## [0.16.1] - 2026-12-23

### Added

- The graph view's Filters section has a **Folders** toggle (`showFolders` in `.painit/graph.json`) that adds folder nodes and connects every note to the folder it lives in ([user guide](docs/user/graph.md#filters)).
- Graph settings sliders can be dragged along their track, and their displayed number can be clicked to type a value ([user guide](docs/user/graph.md#display)).
- graph: make settings sliders draggable and editable (a677424)
- graph: connect notes to folder nodes (247816c)

### Changed

- Version numbers: fixes and small features now raise `PATCH`, and `MINOR` marks major new features ([ADR-0010](docs/adr/0010-milestone-minor-versions.md)).
- scripts: raise MINOR only for major features (#173) (550c8d9)

## [0.16.0] - 2026-12-23

### Added

- The Outline pane's **Filter** chip shows a search field that narrows the heading list to titles containing the query (case-insensitive); the field's open state and query are saved per vault in `.painit/workspace.json` ([user guide](docs/user/search-and-commands.md#sidebar-panes)).
- Settings → Appearance manages vault CSS themes in `.painit/themes/` and CSS snippets in `.painit/snippets/`: selecting a theme writes `cssTheme`, snippet toggles write `enabledCssSnippets`, and **Rescan** re-reads both directories. Themes override Obsidian custom properties through the token cascade, falling back to painit's Molten Ember palette ([user guide](docs/user/themes.md)).
- theme: add vault theme and CSS snippet management (4ed4177)
- ui: add Outline pane search filter (a402a9d)

## [0.15.0] - 2026-12-22

### Added

- The right sidebar's **All properties** pane lists every frontmatter key in the vault with its inferred type and note count, while the **Properties** pane edits values, keys, adds, and removals in every view mode through surgical YAML edits.
- **Backlinks** gained a **Link** button on unlinked mentions (in the Backlinks and Outgoing links panes and in-document blocks), **Show more context**, six sort orders, an in-pane search filter, per-pane state persisted in `.painit/workspace.json`, and in-document backlinks controlled by the **Backlinks in document** setting (`backlinkInDocument` in `.painit/backlink.json`) and the `backlink:toggle-backlinks-in-document` command ([user guide](docs/user/search-and-commands.md#sidebar-panes)).
- Code blocks in the reading view have a copy button that copies the block's source to the clipboard.
- Reading view renders `![[Board.canvas]]` as a minimap of the canvas cards and edges; clicking the picture opens the canvas.
- Reading view renders `![[Table.base]]` as a live bases view with its view tabs and editable cells ([user guide](docs/user/markdown.md#embeds)).
- The command palette's **Download attachments for current file** (`editor:download-attachments`) downloads remote images and linked attachments into the vault and rewrites the note's links ([editing](docs/user/editing.md#images-and-attachments)).
- The Outline pane header has **Collapse all** and **Expand all** buttons that fold or unfold every heading section in the editor, leaving list folds untouched ([user guide](docs/user/search-and-commands.md#sidebar-panes)).
- Live Preview pipe tables stay rendered as tables while you edit them: click a cell or navigate with `Tab`, the arrow keys, `Home`/`End`, and `Enter` to edit cell text in place instead of the Markdown pipe source, while typing a `|`, pasting multi-line text, and deleting at cell edges keep the table intact ([editing](docs/user/editing.md#live-preview)).
- Canvas has a **Settings** popover for mouse wheel behavior, the zoom threshold, snapping, and a per-view **Read-only** mode, stored in `.painit/canvas.json`; selected cards and edges can be given one of Obsidian's six colours, `.canvas` file cards show their canvas as a minimap, and **Canvas: Export as image** (`canvas:export-as-image`) writes the full canvas as a PNG beside the file ([canvas](docs/user/canvas.md)).
- Vault windows gained zoom (`Ctrl+=`, `Ctrl+-`, `Ctrl+0`) saved per vault, **Always on top** for popouts, popout windows with full tabs and splits, moving tabs between windows, restored floating geometry on launch, and **Reload app without saving** (`app:reload`) ([windows](docs/user/windows.md)).
- ui: add all properties pane and backlink navigation tools (c80d56c)
- window: add zoom, always-on-top, and floating popouts (0fa4739)
- canvas: add settings, colours, minimaps, and image export (029c9df)
- editor: add base and canvas embeds and attachment downloads (1ce331c)
- editor: add copy button to reading view code blocks (b1bd769)
- editor: edit live preview tables in place (5193f72)
- ui: add outline collapse-all and expand-all buttons (12f4cd9)

### Fixed

- `painit://new` links write Markdown notes only and can no longer reach `.git`, `.painit`, `.trash`, or files behind symlinks. Before, a link on a web page could overwrite `.git/config` and so run a command.
- Undo history and the Vim mode survive a save. The editor no longer reloads a note because of its own write.
- Opening another vault during a rescan no longer mixes the two vaults.
- Extracting text creates the typed note instead of appending to the closest fuzzy match.
- The **Properties** pane keeps an open edit with its note, leaves nested values to the source editor, and keeps list items that contain commas (written as `"Doe, Jane"`).
- The updater ignores an `APPIMAGE` variable inherited from another program, and restarting after an archive update starts the new version.
- Renaming a note refreshes links in the open editor, including links from the note to itself.
- Renaming, moving, or deleting a folder outside painit no longer leaves its old notes in the vault, and renamed notes no longer open tabs.
- Saving a canvas that another program changed shows a conflict notice instead of overwriting it ([canvas](docs/user/canvas.md#changes-made-by-other-programs)).
- [MPR] close review findings in URIs, updater, sync, canvases, and properties (#172) (6196dc4)

## [0.14.0] - 2026-12-22

### Added

- The Outline pane's **Auto-scroll** toggle scrolls the heading list to follow the section the caret is in ([user guide](docs/user/search-and-commands.md#sidebar-panes)).
- ui: add outline auto-scroll toggle (c1a5195)

## [0.13.0] - 2026-12-21

### Added

- Settings → **About** shows the running painit version and a **Check for updates** button that asks GitHub Releases for the newest tag, lists its notes, installs the matching archive (or AppImage) after verifying the published SHA-256 checksum, and restarts painit into the new version ([user guide](docs/user/getting-started.md#settings)).
- The Files pane now has six file-explorer sort orders, an auto-reveal toggle, separate expand-all and collapse-all actions, a copy-path submenu (Obsidian URL, vault path, system path), open-in-default-app and show-in-system-explorer actions, search in folder, new canvas and base creation from folder menus, an `Untitled` folder creation flow with inline rename, and Obsidian-compatible file-name validation ([user guide](docs/user/files.md)).
- The editor now typesets inline math in Live Preview, supports table cell navigation (`Tab`/`Shift+Tab`, arrows, `Enter`, escaped pipes, and content-sized columns), follows rendered links on a plain Live Preview click, and adds extra carets with `Alt`+click. Find and replace gained match-case and regular-expression toggles, a match counter, **Find all** as cursors, and `$1` to `$9` capture replacement. Pasted HTML converts to Markdown when `autoConvertHtml` is on, files copied in a file manager paste through `wl-paste`/`xclip`, and notes render common HTML along with setext headings, any-character task boxes, bare URL and email autolinks, and Obsidian's emphasis and backtick edge cases ([editing](docs/user/editing.md), [Markdown](docs/user/markdown.md)).
- settings: add About tab with application updates (e6f5655)
- editor: add live preview grid, find options, and HTML rendering (54a37d5)
- files: add explorer sorting, actions, and folder creation flow (e30d669)
- search: add Obsidian query syntax, sorting, copy, and canvas search (b527839)

### Fixed

- files: avoid folder collisions and reject trailing rename spaces (16ae637)

### Changed

- use line-table debug info for local builds (fef8873)

## [0.12.0] - 2026-12-21

### Added

- Settings → Hotkeys now removes a single combination from a command with the **×** on its binding chip, and shows **Reset all** above the list once any command is customized to restore every default at once.
- hotkeys: add per-binding removal and reset all (8730899)

## [0.11.0] - 2026-12-21

### Added

- Built-in Git manager core plugin, enabled by default: the Git modal initializes a repository, lists working-tree changes, commits all vault changes with one message, and shows the active note's version history with unified diffs and restore; commands are `git:open`, `git:show-file-history`, `git:commit`, and `git:init` ([user guide](docs/user/git.md)).
- ui: add Obsidian-style autosave (#171) (7e2bab7)
- git: add built-in Git manager core plugin (#170) (3ad54bb)

### Changed

- Obsidian-style autosave: edits save automatically two seconds after typing stops, `Mod+S` stays immediate, and pending edits flush on tab and window close, vault switch, and focus loss.

### Fixed

- scripts: pass owner identity to release tag command (1027aed)

## [0.10.0] - 2026-12-20

### Added

- Local CLI and MCP server for AI agents (`painit search`, `backlinks`, `frontmatter`, `bases list|query`, and `painit mcp`), serving structured, read-only answers from the running window's live vault index over the single-instance socket; the CLI prints text or `--json`, the stdio MCP server exposes the same five query tools, and **Settings → General → Local CLI and MCP access** turns the feature off per vault (`cliEnabled` in `.painit/app.json`) ([user guide](docs/user/agent-access.md)).
- `scripts/install.sh` builds a release binary and installs it with the desktop entry, AppStream metadata, hicolor icons, and license files into a prefix (`~/.local` by default, `--prefix` for another); it rewrites the desktop entry's `Exec` to the absolute path when the prefix's `bin` is not on `PATH`, accepts a prebuilt binary with `--binary` or `--skip-build`, and removes the installed files with `--uninstall`.
- 5,000-note vault scale test for `painit-core`: indexing, search, backlinks, and the index cache are checked on every test run, and `cargo test -p painit-core --release --test vault_5000 -- --ignored --nocapture` reports timings against release budgets.
- The CI **Rust Checks** job now builds `painit-core` in release mode and fails when the 5,000-note vault exceeds its time budgets or a peak resident memory of 768 MiB (read from `VmHWM` on Linux).
- Settings → Hotkeys now edits bindings in place: **Edit** records a replacement shortcut, **Add** appends another binding, **Reset** removes an override to restore the defaults, and `Backspace`/`Delete` unbinds while recording with `Esc` cancelling; changes write `.painit/hotkeys.json` and rebind open windows immediately.
- Workspace shortcuts are command defaults instead of separate shell bindings, so overriding or unbinding a command replaces its old key. The sidebars, splits, tab cycling, vault switch, settings, plugin manager, focus mode, and typewriter mode now appear in the command registry with the same default keys, and every palette command with a default binding can be rebound.
- **Open in new tab** in the Files pane right-click menu, and middle-clicking a note or vault file, opens it in a separate tab beside the active one.
- Standard desktop editing keys across every text area: `Ctrl+Left`/`Ctrl+Right` move by word, `Ctrl+Up`/`Ctrl+Down` jump between paragraphs across blank lines, `Home`/`End` and `Ctrl+Home`/`Ctrl+End` reach line and note boundaries, `Ctrl+Backspace`/`Ctrl+Delete` delete words without crossing a line break, `PageUp`/`PageDown` move one screen by laid-out row height, and holding `Shift` extends any of them as a selection; macOS keeps its `Option` word and `Cmd` line/document/line-delete bindings, `Shift+Delete`/`Ctrl+Insert`/`Shift+Insert` provide the classic cut/copy/paste keys, and unshifted movement collapses a selection to the edge it points at.

### Changed

- Opening a note or vault file from the Files pane, search results, bookmarks, the quick switcher, or an internal link now replaces the focused pane's active tab instead of adding another tab. Unsaved drafts from the replaced note stay in memory until that note is reopened or saved.
- Incremental indexing no longer re-sorts a note's whole backlink list for every new source, so building the index one note at a time scales close to linearly: a 5,000-note vault with a shared hub note indexes in about 0.17 s instead of 1.6 s in release builds, and 10,000 notes in 0.8 s instead of 7.9 s.

## [0.8.0] - 2026-12-18

### Added

- AppImage: every GitHub release also carries `painit-X.Y.Z-linux-x86_64.AppImage` and its SHA-256 checksum, built by the Release workflow from the same tree as the archive with pinned `appimagetool` and the static type 2 runtime (no FUSE 2 needed).
- Automated GitHub releases: pushing a `vX.Y.Z` tag runs the Release workflow, which checks the tag against the workspace version and changelog, builds the Linux binary, and publishes a GitHub release with `painit-X.Y.Z-linux-x86_64.tar.gz` (binary, desktop entry, AppStream metadata, icons, licenses), its SHA-256 checksum, and the changelog section as notes.
- Arch Linux package: `assets/linux/arch/PKGBUILD` builds `painit-git` from the newest commit and installs the binary, desktop entry, AppStream metadata, icons, and licenses; a Packaging workflow builds and installs it in a clean Arch container whenever the package files change.
- Local crash reports: when painit panics it writes a plain-text report (version, OS, thread, panic message and location, backtrace) to `crash-reports/` in the OS data directory (`~/.local/share/painit/crash-reports/` on Linux) and prints its path; nothing is uploaded, files are private (`0o600`), and only the newest 20 reports are kept.
- AppStream metadata (`assets/linux/dev.dvoi.painit.metainfo.xml`) so Linux software centers can list painit; `scripts/check-repo.sh` checks that its id and launchable match the desktop entry and the window `app_id`.
- Graph view now opens as a regular workspace tab beside notes instead of a full-window overlay, with a floating toolbar for zoom/fit and local/global switching, cleaner neutral node colours, softer edges, neighborhood halos, clearer labels, and empty-state guidance. The graph settings panel is a gear-triggered popover that dismisses on Escape or an outside click and still persists `.painit/graph.json` (including its `close` state).
- Settings now appears as an Obsidian-style modal popup with a sidebar navigation column, page title and description, icon close button, and dismissal by clicking the backdrop or pressing `Escape`.
- Full multi-window workspace support: **New window** (`workspace:new-window`) opens a second tabbed workspace with split panes, **Move current tab to new window** (`workspace:move-to-new-window`) and the tab context menu move tabs between the main window and any workspace window, and workspace windows share drafts, saving, conflicts, external reloads, renames, deletes, themes, and editor settings with the main window. Workspace windows edit Markdown notes in source or reading view with their own note picker (`Mod+O`/`Mod+K`/`Mod+T`), split panes (`Ctrl+\`, `Ctrl+Shift+\`), tab cycling, and Save/Discard/Cancel prompts when closing dirty tabs or windows ([user guide](docs/user/windows.md)).
- Vault switcher and recent vaults: a bare `painit` startup reopens the last vault, the welcome screen lists recent vaults and offers a native folder picker (**Browse…**), and the list is stored outside vaults in `recent-vaults.json`.
- Vault diagnostics (`Vault: Run diagnostics`) with a health report for broken `[[wikilinks]]`, orphan notes, unused attachments (including Markdown links, HTML tags, reference-style links, and `.canvas`/`.base` references), and invalid frontmatter; clicking a note finding opens it.
- Client-side age encryption for individual notes and folders (`Vault: Encrypt current note`, `Vault: Encrypt folder...`, `Vault: Show encrypted files`): locked notes become standard `.md.age` ciphertext, keys live under the OS configuration directory, plaintext recovery snapshots and local-trash notes are encrypted too, and locked files stay out of the index, search, and diagnostics ([ADR-0008](docs/adr/0008-client-side-note-encryption.md)).
- Writing aids for the active note without rewriting vault contents: the status bar shows word count, character count, and reading time when the Word count core plugin is enabled; typing `/` at a line start or after whitespace opens a slash-command menu for callouts, tables, code blocks, math blocks, footnotes, horizontal rules, dates, times, and templates from `.painit/templates.json`; a Footnotes pane lists the active note's footnotes and jumps to their definitions; and focus/typewriter modes (`Ctrl+Alt+F`/`Ctrl+Alt+T`) hide window chrome and dim inactive paragraphs or keep the caret line centred.
- Paste and drop images and attachments into notes: clipboard images are saved as timestamped PNGs, dropped files are copied under the configured `attachmentFolderPath` with Obsidian's collision numbering, and embeds are inserted at the cursor; **Settings → Files** edits the attachment and new-note folders.
- Note Composer in the desktop UI: **Merge current file with another file...** (with link rewrites and merge confirmation), **Extract current selection...**, and **Extract this heading...**, backed by the existing core merge/extraction rules.
- The remaining editor formatting, paragraph, insertion, and pipe-table catalog commands are wired into the Command Palette and their default hotkeys apply in the editor context.
- Vault-wide find and replace in the Search pane: a replace field and **Replace all** button rewrite every matching note, including open drafts, through the backend and re-index the vault; `global-search:open` now opens the Search pane and `Search: Replace in vault` focuses the replace field.
- Outline editing: drag a heading in the Outline pane onto another heading to move its whole section, and click the section chevron to fold or unfold it in the outline and the editor together.
- Markdown linter and format-on-save: **Settings → Editor** has a **Format on save** toggle backed by `formatOnSave` in `.painit/app.json`, and **Editor: Format current note** formats on demand. The formatter sorts frontmatter keys, refreshes an existing `updated` date to today, normalizes ATX heading spacing, bullet and ordered list markers, blank lines around headings, trailing whitespace, and the final newline, while leaving fenced code blocks untouched.
- User guide pages for [Plugins](docs/user/plugins.md), [Slides](docs/user/slides.md), and [File recovery](docs/user/file-recovery.md), linked from the guide map.
- Obsidian-style right-click context menus in the editor and reading view: contextual Open link, Open link to the right, and Copy link actions; Add link and Add external link; cascading Format, Paragraph, Insert, and contextual Table submenus with 24×24 SVG icons; Cut, Copy, Paste, Paste as plain text, and Select all with smart URL-over-selection paste; a compact reading-view menu with Switch to Editing view, Find in note, and Copy note Markdown; and viewport-clamped submenus that flip to the left near the right edge.
- Keyboard navigation in the tags panel and the backlinks pane: `Up`/`Down` move the selection with wrap-around and `Enter` searches the selected tag, opens the selected note, or folds the selected group. Showing either panel by command moves focus into its list.
- Auto-pairing in the note editor: `autoPairBrackets` and `autoPairMarkdown` now pair brackets, quotes, and Markdown markers while typing, wrap selections, step over editor-inserted closers, remove empty pairs with Backspace, and apply live settings changes, matching Obsidian's observed behavior (adapted from Scoria, MIT).
- Persistent per-vault v2 metadata-only index cache stored under the OS cache directory (keeping `<vault>/.painit/` clean): `postcard` snapshots in a 40-byte framing header with format/parser versions and `xxh3_128` payload checksums, two-stage `(len, mtime)` stat fast-path + SHA-256 digest invalidation so unchanged vaults reopen with zero note file reads or parsing, lazy on-demand and low-priority background note body hydration, lazy backlink snippet materialization, parallel scanning, cache reconciliation, and bulk index construction (`rayon`, `rustc-hash`, `Arc<str>` `NoteId`), debounced saves with vault-switch/close flushes, and automatic rebuilds when caches are corrupt or incompatible ([ADR-0007](docs/adr/0007-persistent-index-cache.md)).
- The file tree can rename and delete folders from the right-click menu. Deleting asks first, names the number of notes inside, and is permanent; both are refused while a note in the folder has unsaved edits, and reject paths outside the vault, internal directories, and symlinks.
- Notes and folders are renamed in place in the file tree, and notes also in the pane header, instead of in a dialog.
- Both sidebars can be resized by dragging their edge, between 180 and 560 px.
- `docs/user/`: an end-user guide covering vaults and `.painit` settings, the editor and Live Preview, Vim mode, Obsidian Flavored Markdown (links, embeds, callouts, math, and Mermaid), search and the command palette, the graph, canvas, Bases, PDF, and keyboard shortcuts. Linked from the repository README and the documentation hub.
- Workspace integration tests over a tracked Obsidian-compatibility fixture vault (`tests/fixtures/vault-obsidian-compat`): `.painit` app/appearance/hotkey/bookmark/graph settings round-trip without losing unknown keys, links resolve to backlinks and survive a rename with rewritten wikilinks, full-text search and switcher ranking see the same notes, templates expand against a fixed instant, `.canvas` and `.base` files round-trip byte for byte, and pasted HTML becomes Markdown.
- `painit-rich` (adapted from Scoria, MIT): a GPUI-free workspace crate with `math`, `mermaid` and `pdf` features. The `math` engine typesets `$x$` and `$$x$$` with RaTeX into a display list in em units, rasterizes the KaTeX faces for GPUI through `ab_glyph`, caches results, and bounds input at 8 KiB; `painit-ui/src/rich/math.rs` paints inline formulas over shaped-text placeholders and `$$` blocks as fixed-size elements ([ADR-0005](docs/adr/0005-rich-content-rendering-dependencies.md)).
- Bases layouts now draw Obsidian's cards, list, and kanban views with their `cardSize`, `columnWidth`, markers, separator, indent, grouping, and image settings; cards/list values are editable and dragging a kanban card writes the grouping property. Vault rows carry index-derived backlinks and creation times, and dotted properties resolve and write through nested frontmatter objects with leaf-only surgical edits that keep comments and quoting intact. Canvas file cards show cached note previews (including `#heading` subpaths) and group labels are editable in place.
- `painit-ui` canvas and Bases tabs (adapted from Scoria): `CanvasView` renders and edits `.canvas` files with pan/zoom, marquee and multi-selection, card creation, dragging with object snapping, resize handles, connector drag-to-link, text editing, groups, undo/redo, copy/paste, a minimap, and atomic saves, while `BasesView` renders `.base` views as a table with view switching, checkbox toggles, inline property editing written through the surgical frontmatter editor, and reload/save hooks.
- `painit-core::bases` (adapted from Scoria): Obsidian's `.base` YAML model and canonical writer, the Bases expression parser/evaluator with the complete observed function table, cell rendering, filter/sort/group table resolution, per-layout settings, column summaries, CSV export, and cell-range copy/paste/delete plans. The port keeps Obsidian's recorded parse trees and values as its test corpus, uses `fancy-regex` so JavaScript look-around compiles instead of matching nothing, and replaces unchecked numeric casts with guarded conversions.
- `painit-core::canvas`, `painit-core::composer`, and `painit-core::paste` (adapted from Scoria): the JSON Canvas view model (viewport math, card and edge geometry, hit testing, snapping, selection, snapshot undo/redo, and embed minimaps) reusing `settings::Canvas`; note merge and extraction with surgical frontmatter union, composer templates, and heading sections; and HTML-to-Markdown paste conversion with attachment naming and clipboard decoding.
- `painit-core::commands` (adapted from Scoria): the Obsidian command catalog (ids, palette names, default hotkeys), a registration-order `CommandRegistry`, command-to-core-plugin attribution, hotkey labels/GPUI keystrokes, and mapping to and from `settings::Hotkeys` so `.painit/hotkeys.json` overrides defaults.
- `painit-core::graph` (adapted from Scoria): the graph view's non-UI half: `.painit/graph.json` settings with unknown keys preserved, global/local node-and-edge building from the vault index with tag/attachment/unresolved/orphan/color-group filters and local depth/direction walks, a Barnes-Hut force layout with configurable forces, and the timelapse reveal schedule.
- `painit-ui::graph_view` (adapted from Scoria): a GPUI canvas graph view over `painit-core::graph` with force-simulated nodes and directed edges, node dragging, hover highlighting of a node's neighborhood, pan/zoom with cursor-anchored scaling, click-to-open notes, global/local toggles, a filters/display/forces settings panel, and debounced `.painit/graph.json` persistence (unknown keys and file order preserved).
- `painit-app` command line, URI, and single-instance handover (adapted from Scoria): `painit [options] [<vault>] [<note>]` with `--note`, `--uri`, `--search`, `--new-window`, `--help`, and `--version`; a target resolver that opens a file's nearest `.painit`/`.obsidian` vault; `painit://` and `obsidian://` open/new/search parsing with percent decoding and Obsidian-compatible URL encoding; a per-vault Unix-socket handover that raises the open window and applies the URI, backed by an `assets/linux/painit.desktop` entry claiming folders, Markdown, and `x-scheme-handler/painit`.
- `painit-ui::slides_view` (adapted from Scoria): a full-window presentation view that cuts the active note at top-level thematic breaks, scales a 960×700 stage to the window, and binds the observed reveal keys (next/previous/first/last, fullscreen, black screen, Escape) with arrows and a progress bar.
- `painit-ui::popout` (adapted from Scoria): **Open current tab in new window** (`workspace:open-in-new-window`) opens the active note in a separate editable GPUI window with its own editor, title and unsaved marker, `Mod+S` save, and a Save/Discard/Cancel prompt before closing unsaved changes. Edits share the main workspace draft, tab dirty markers, conflict handling, and external-change reloads; theme and editor settings follow live, one window is kept per note, and popouts close with the main window or vault.
- The workspace opens the graph view from `Ctrl+G` or the `graph:open` command as a full-window overlay, lists `.canvas` and `.base` files in the file tree, opens them as real tabs rendered by `CanvasView`/`BasesView`, and tracks their dirty markers, `Ctrl+S` saves, and unsaved-close prompts alongside note drafts.
- The Settings overlay now mirrors Obsidian's tabs that map to `.painit` configuration: General, Appearance, Editor, Files and links, Hotkeys, Core plugins, Community plugins, Daily notes, Unique note creator, and File recovery. Toggles, choices, font/tab-size steppers, text paths, core-plugin switches, and recovery interval/history controls write through the merge-preserving `.painit` writers and apply live editor chrome, folds, indentation, Vim mode, and appearance changes.
- The file explorer gained Obsidian's file menu (right-click) with Open, Rename, Move, Duplicate, Delete, and New folder flows; renames and drag-to-folder moves go through the link-rewriting rename planner, deletes close all tabs, and notes can be dragged onto directory rows with a floating drag preview.
- Tabs can be pinned (close is refused until unpinned) and the active pane can switch to stacked tabs, while `workspaces:save` and `workspaces:load` persist named pane/tab layouts, view modes, stacking, and pinned notes in `.painit/workspaces.json`.
- Daily notes, previous/next daily notes, Random note, and the Unique note creator are implemented from `daily-notes.json`, `zk-prefixer.json`, and the template expander, creating notes with the configured folder/format/template instead of a generic heading.
- File recovery keeps local JSON snapshots under `.painit/recovery/`, prunes them to the configured history length, and exposes a recovery modal that lists snapshots, previews content, restores into the editor, and deletes individual entries.
- `painit-core::settings` now models `daily-notes.json`, `zk-prefixer.json`, `file-recovery.json`, and `workspaces.json` with unknown-key preservation; `painit-platform` loads/writes those documents and owns the recovery snapshot store; `VaultSettings` carries them through the desktop backend.
- `painit-core::highlight` (adapted from Scoria): Prism's ordered-grammar tokenizer with byte-range `Node`/`Span` trees and class names (`keyword`, `string`, `comment`, ...), plus every Prism grammar Scoria ships (apacheconf, arduino, bash, batch, c, clike, clojure, cmake, coffeescript, cpp, crystal, csharp, css, csv, d, dart, diff, docker, elixir, elm, erlang, fortran, fsharp, git, glsl, go, graphql, groovy, haskell, hcl, ini, java, javascript, json/json5, jsx, julia, kotlin, latex, less, lisp, lua, makefile, markdown, html/markup, matlab, nasm, nginx, nim, nix, objectivec, ocaml, pascal, perl, php, powershell, prolog, properties, protobuf, python, r, racket, regex, ruby, rust, sass, scala, scheme, scss, shell-session, solidity, sql, swift, systemd, tcl, toml, tsx, typescript, vbnet, verilog, vhdl, vim, wasm, xml, yaml, zig) and their aliases, including the PHP-in-markup, JSX-text, and fenced-Markdown post-tokenize hooks.
- Live Preview now draws Mermaid diagrams, `$$…$$` display math, images and note embeds, callouts, and pipe tables as block widgets (adapted from Scoria): the caret's block always shows its source, every other block collapses to a widget row whose measured height feeds the editor's variable row layout, and the reading view's Mermaid/math engines, theme colours, and vault embed resolver are reused so both views agree.
- `painit-rich::mermaid` (adapted from Scoria) and `painit-ui/src/rich/mermaid.rs`: ```` ```mermaid ```` fences are laid out by limu (a Rust port of Pele, the Mermaid renderer Obsidian 1.15 bundles) into filled and stroked paths and anchored text runs, then painted by GPUI at Obsidian's 16 px, shrunk and re-laid out to the reading pane's width when wider, with Pele's parse errors shown inline in `--text-error`. Diagram labels are measured with HarfRust in the bundled Inter faces (SIL OFL, `assets/fonts/LICENSE-Inter.txt`), which GPUI also paints, so layout and painting agree. Every (source, width, theme) result is cached in a bounded map.
- `painit-rich::pdf` (adapted from Scoria) and `painit-ui/src/rich/pdf_view.rs`: hayro parses and rasterizes pages, resolves the outline and title, and extracts page text for find; a read-only PDF viewer tab draws pages with previous/next and zoom controls, an outline sidebar, and dark-theme "Adapt to theme" recolouring; and `![[file.pdf#page=N]]` embeds render one cached page through the reading-view `EmbedResolver`. Parsing and rasterization run on GPUI's background executor, the rendered page is capped at `MAX_BITMAP_SIDE`, and failures become an inline error card.
- The `painit-ui` reading view (adapted from Scoria) now renders Obsidian Flavored Markdown: foldable callouts with aliases and default fold state, `==highlights==` in Obsidian's six colours, hidden `%%comments%%` (literal inside inline and fenced code), pipe tables with per-column alignment, task and nested lists with checkboxes that toggle `[ ]`/`[x]` in the file, a footnote section with first-reference numbering, `#tags`, heading and block subpaths in `[[wikilinks]]`, `((block refs))`, `$inline$` and `$$display$$` math through `painit-rich`, Mermaid fences, sized images (`![[pic.png|300]]` and `|300x200`), remote `http(s)` images, audio/video/PDF cards, note/image embeds through an `EmbedResolver`, and fenced code painted from the painit theme with the Prism tokenizer and hooks.
- `painit-ui::media` (adapted from Scoria): Obsidian's embed size syntax, media kind from a file name, remote-image detection, file-manager byte formatting, and file-name helpers, with no audio backend pulled into the UI.
- `painit-ui::title_field` and `painit-ui::inline_field` (adapted from Scoria): the pure inline-rename model (UTF-16 mapping, click/word selection, grapheme stepping, one-line filtering) and the GPUI shaping, painting, IME, clipboard, and key bindings that turn a title or tree row into an editable field.
- `painit-ui::help` (adapted from Scoria): the Help card's manual/source/issues/sandbox rows and its theme-aware GPUI renderer, with a caller-supplied action handler instead of a second window.
- `painit-core::templates` (adapted from Scoria): Obsidian's `{{date}}`/`{{time}}`/`{{title}}` template placeholders, a clock-free civil `Stamp`, and the observed subset of moment.js date format tokens with unsupported-token reporting.
- `painit-core::suggest` (adapted from Scoria): editor autocompletion over the line before the cursor, including `[[` link/embed and `#` tag triggers, fuzzy link/alias/heading/tag candidate ranking at Obsidian's limit, and the exact wikilink or Markdown link text each accept key writes in `shortest`/`relative`/`absolute` formats.
- `painit-core::text` editor text model (adapted from Scoria): `\n`-normalized buffer with a line index, multi-selections, grapheme-aware motion and deletion, smart-list Enter/Tab/Shift+Tab editing plans, undo/redo grouping, and byte-order-mark/line-ending-preserving saves, with unit tests and no GUI dependency.
- `painit-core::text` formatting, tables, and Vim (adapted from Scoria): bold/italic/code/highlight/strike/link toggles with colour emoji, checklist/heading/list-prefix/paragraph commands, pipe-table discovery and the sixteen table commands, and a `Vim` state machine with modes, counts, motions, operators, text objects, registers, search, and repeat, all headless and unit-tested.
- The source editor now uses `painit-core::text::TextBuffer`: grouped undo/redo with the 256-step and 8 MiB bounds, multi-caret selections, one-step IME composition, smart-list Enter/Tab/Shift+Tab, formatting and table command entry points, and optional Vim key handling configured through `vimMode` in `.painit/app.json`.
- The source editor now renders Scoria's Live Preview and editor chrome (adapted from Scoria, MIT): Markdown syntax is hidden except on the caret line, with headings, bold/italic/strike, inline code and math, links, wikilinks, tags, checkboxes, list bullets, `==highlights==`, and `%%comments%%` drawn inline through a display-to-source byte map; optional line numbers, indentation guides, right-to-left rows, and heading/list folding (with `za`/`zM`/`zR` through Vim and fold-aware hit testing) come from `showLineNumber`, `showIndentGuide`, `rightToLeft`, `foldHeading`, `foldIndent`, and `livePreview` in `.painit/app.json`.
- Obsidian Flavored Markdown in `painit-core` (adapted from Scoria, MIT): heading/block-id wikilink subpaths, embeds, callouts with fold state, `==highlights==`, `%%comments%%`, block IDs, and Unicode tags.
- `painit-core::search` (adapted from Scoria): fuzzy and path matching, quick-switcher ranking, and a scoped full-text `SearchIndex` with phrases and negation.
- The desktop shell now ranks `Ctrl+K` quick-switcher rows through `painit-core::search::rank_switcher` (file and alias candidates, recent-tab ordering, and highlight ranges), runs the Search sidebar through `SearchIndex`, and shares core fuzzy scoring with the Command Palette.
- The Command Palette and workspace keymap now come from `painit-core::commands`: registry names and Obsidian default hotkeys are shown and bound, `.painit/hotkeys.json` overrides take precedence, and disabled core plugins remove their commands.
- The right sidebar now includes properties, outline, linked/unlinked mentions, outgoing links, and unlinked outgoing mentions, while the left sidebar adds a `/`-grouped tag tree and a persisted bookmarks pane backed by `.painit/bookmarks.json`; all are adapted from Scoria with painit's theme and simpler index-derived models.
- The editor now uses `painit-core::suggest` for `[[`, `![[`, and `#` autocomplete, with Enter/Tab/Shift+Enter acceptance and configurable link formats, replacing the previous ad-hoc wikilink completion.
- `painit-core::settings` (adapted from Scoria): per-vault `.painit/` settings in Obsidian-compatible formats parsing/merging/writing (`app.json`, `appearance.json`, `hotkeys.json`, core plugins, bookmarks) and the JSON Canvas 1.0 model with Obsidian's formatter.
- Vaults now load `.painit/` `app.json`, `appearance.json`, `hotkeys.json`, `core-plugins.json`, and `bookmarks.json` on open, apply the configured base font size, editor indentation, and hotkey override layer, and write appearance changes back through merge-preserving `write_config`.
- `painit-core::index` Obsidian link resolution (adapted from Scoria): attachment and relative-path targets, block-id/embed-aware backlinks, and unresolved links tracked per source until a matching note appears.
- `THIRD_PARTY_NOTICES.md` with Scoria's MIT license.
- Scoria's Obsidian theme registry (MIT, (c) 2026 ragtux) under `painit-ui/src/theme/`: the CSS custom-property value grammar, cascade, 1,000+ token registry, and probed default declarations, with the painit brand palette (obsidian `#23070c`/`#390b13`, orange accent `#fe5711`/`#f3420e`) and Obsidian shell typography and spacing applied to the toolbar, sidebars, file tree, tabs, status bar, editor, preview, and plugin panels.
- GPUI desktop workspace in `painit-ui`: vault open/create/switch flow with background indexing, collapsible Files/Search/Tags sidebar, backlinks and plugin sidebar, multi-tab split panes, keyboard-first Markdown source editor with IME composition, selection, find/replace, and bounded undo/redo, rendered live preview for headings/lists/task checkboxes/fenced code/blockquotes/clickable `[[wikilinks]]`, fuzzy Command Palette (`Ctrl+P`) and Quick Note Switcher (`Ctrl+K`), plugin manager with capability display and enable/disable toggles, declarative plugin panel renderer routing UI events back to the plugin host, and external-modification conflict banners with reload/keep-local/save-copy choices.
- `painit-app` composition root: concrete `DesktopBackend` over `painit-platform` (`FsVault` persistence/scanning and debounced watcher feed), `painit-plugin-host` discovery and capability-gated Wasm lifecycle, tracing initialization, XDG plugin-directory resolution, optional startup vault from the CLI or `PAINIT_VAULT`, and GPUI window lifecycle with typed error propagation.
- End-to-end `app_e2e_session` integration tests covering vault indexing, search, quick switch, backlinks, tags, save, external-edit conflicts, conflict copies, rename-driven `[[wikilink]]` rewrites, conflict-baseline preservation on reopen, and dirty deletion/rename preservation.
- Unit tests for the GPUI theme token parser, Markdown preview block parsing, declarative plugin panel validation, and fuzzy Command Palette scoring.

- `painit-plugin-host` hybrid runtime: `plugin.toml` discovery with canonicalized entry-point confinement and bounded identifiers, Tier 1 `TOML`/`JSON` theme/keymap/snippet loaders, a `wasmtime` Component Model host defined by `wit/painit-plugin.wit`, full `DeclarativeUiNode` panel trees with UI-event dispatch, typed/filtered lifecycle delivery, default-deny capability grants, bounded guest-string/diagnostic/output retention, per-instance fuel/epoch/memory/table limits, and typed trap/fuel/capability quarantine that keeps misbehaving plugins from crashing the host.
- Plugin-host integration fixtures and tests for declarative themes/keymaps/snippets, manifest escape and duplicate detection, a sample Wasm component that registers a command and renders a declarative panel, capability-denied writes, fuel exhaustion, and panic/trap isolation.
- `painit-platform` adapters: XDG/Windows/macOS config, cache, data, and plugin directory resolution; validated `.painit` vault metadata layout with symlink-escape rejection; crash-safe atomic note writes reporting SHA-256 digests and mtime metadata; atomic no-replace renames with filesystem fallback; recursive scanning with `.git`/`.painit` exclusions and typed symlink-loop, permission, and non-UTF-8 diagnostics; a debounced `notify` vault watcher with tracker-based rename pairing, directory-prefix rewrites, split-directory rescan fallback, moved-out directory cleanup, and typed create/modify/rename/remove changes; and Linux Wayland/X11 session detection with non-GUI folder-picker and clipboard ports.
- Platform watcher and persistence dependencies: `notify`, `rustix`, `tempfile`, and `tracing` for `painit-platform`.
- `painit-core` implementation: validated vault/note models with SHA-256 content digests, YAML frontmatter and Markdown heading/`[[wikilink]]`/`#tag` parsing, an incremental search and backlink index, workspace tabs/split panes with snapshot undo/redo, external-modification conflict tracking, vault-wide rename link planning, storage/scanner/change-event ports, and runtime-agnostic plugin manifests, capability policy, command registry, lifecycle payloads, and declarative UI primitives.
- Core parser and indexing dependencies: `serde`, `serde_yaml_ng`, and `sha2`, with `serde_json` for headless contract tests; `painit-core` still has zero GUI, OS-GUI, or WebAssembly runtime dependencies.
- Rust workspace bootstrap: root `Cargo.toml`, committed `Cargo.lock`, shared `[workspace.package]`/`[workspace.dependencies]`, and strict `[workspace.lints]` inherited by every crate.
- Initial five-crate skeletons: `painit-core` (domain types and service ports), `painit-platform` (OS-standard paths), `painit-plugin-host` (`wasmtime` component-model engine), `painit-ui` (GPUI presentation shell), and `painit-app` (binary composition root).
- Minimal GPUI desktop window that launches on Linux Wayland/X11 through Vulkan and exits cleanly without production panics.
- Dependabot `cargo` ecosystem updates for the new Rust workspace.
- Accepted desktop GUI framework decision (**GPUI**) in [ADR-0002](docs/adr/0002-desktop-gui-framework-selection.md).
- Accepted hybrid plugin architecture decision (declarative `TOML`/`JSON` manifests + WebAssembly Component Model via `wasmtime` + WIT) in [ADR-0003](docs/adr/0003-plugin-architecture-and-runtime.md), introducing the `painit-plugin-host` crate in [docs/architecture/overview.md](docs/architecture/overview.md).
- Initial repository structure and directory layout (`crates/`, `assets/`, `tests/`, `scripts/`, `docs/`).
- Project entrypoints and governance documentation (`README.md`, `AGENTS.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`).
- Engineering, workflow, Definition of Done, and AI agent rules under `docs/rules/`.
- Architecture overview (`docs/architecture/overview.md`), roadmap (`docs/roadmap.md`), ADR index/templates/initial records (`docs/adr/0001-repository-structure-and-governance.md`, `docs/adr/0002-desktop-gui-framework-selection.md`).
- Tooling and hygiene configurations (`.gitignore`, `.editorconfig`, `.gitattributes`, `rustfmt.toml`, `clippy.toml`, `deny.toml`).
- Repository verification script (`scripts/check-repo.sh`) and scripting documentation (`scripts/README.md`).
- GitHub governance and CI workflows (`.github/CODEOWNERS`, `.github/PULL_REQUEST_TEMPLATE.md`, `.github/ISSUE_TEMPLATE/`, `.github/dependabot.yml`, `.github/workflows/ci.yml`, `.github/workflows/pr-hygiene.yml`).

### Changed

- Agent rules automate more: agents may push straight to `main` once the required checks pass locally, release `PATCH` and `MINOR` versions on their own, and fix anything they notice without asking. Behavior changes need a test or a real run as proof, speedups need before and after measurements, and visible UI changes need screenshots. Commits carry no agent names or AI `Co-Authored-By` trailers.
- `painit-rich` shapes Mermaid labels with HarfRust instead of the unmaintained `rustybuzz`; `deny.toml` no longer ignores RUSTSEC-2026-0206.
- `painit-core` and `painit-ui` now use `jiff` instead of the unmaintained `chrono` for Bases date math, file timestamps, daily notes, unique notes, templates, and recovery times.
- The user guide no longer claims `painit://daily` or HTML paste conversion (`autoConvertHtml`) work, matching the current runtime.
- Agent rules allow more without asking: agents may merge their own PRs once CI passes (except breaking changes, rule changes, ADRs, releases, and weakened checks), declare an `MPR` themselves, fix bugs outside their task in a separate PR, update dependencies that `deny.toml` already allows, pick the most likely reading of an unclear request, and push the release tag after the release PR is merged.
- The project is licensed under the Apache License 2.0 only. A `LICENSE` file is now included.
- Project rules are shorter and each one has a single home ([ADR-0006](docs/adr/0006-lean-governance.md)): one topic per PR unless the owner declares an `MPR`, optional issues, agents raise MINOR and PATCH versions while only the owner raises MAJOR, and the roadmap is a plain feature list. Specifications, phases, and the plans under `.plans/` are gone.
- The Help card, issue forms, and package metadata link to the renamed `dvoi-dev/painit` repository.
- The desktop shell uses the new Molten Ember design: a warm dark palette with an orange accent, an activity rail on the left, and matching styles for the reading view, popovers, dialogs, settings, graph, canvas, Bases, and slides. Interface glyphs are embedded SVG icons, mostly from Lucide ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- The file tree starts with folders collapsed, sorts names naturally (`2 - Notes` before `10 - Archive`), and hides folders and files whose name starts with a dot. Context menus open at the pointer and highlight the row they act on.
- Live Preview now formats the note while you type. Headings have their own sizes, long lines wrap with hanging list indents, quotes, rules, nested lists, and fenced code get bars, guides, backgrounds, and syntax colours, and only the Markdown markers the caret or selection touches are revealed instead of the whole line. Clicking a checkbox toggles its task, and `Mod`+click opens a link (`http(s)` links open in the browser).
- The right sidebar is now a set of panes behind an icon header (Outline, Backlinks, Outgoing links, Properties, and Plugins when a panel exists) instead of stacked cards. The outline highlights the section the caret is in, mention groups fold, and properties show an icon for their type. **Show backlinks**, **Show outline**, and **Show properties** open the matching pane.
- The left sidebar toggle matches the right one: its icon colour shows the state, without the filled background and edge bar of the activity rail's destinations.
- The interface uses the bundled Inter faces and code uses an installed monospace family, so bold, italic, and code text no longer depend on the system font fallback. The status bar names the mode **Live Preview**, **Source**, or **Reading**.
- Tabs no longer draw an accent underline or an unlabeled pin dot: the active tab is marked by its filled, outlined pill, pinned tabs show a pin icon, and a tab's right-click menu offers **Pin tab**/**Unpin tab**. The activity rail, sidebar, and pane headers now share their row heights and divider colour, so their lines meet.
- The project, crates, binary, window app id, XDG directories, `.painit/` vault metadata folder, environment variables, and plugin WIT package were renamed from `dvoix` to `painit`. The Painit logo (`assets/branding/painit-logo.svg`, with generated PNG sizes under `assets/icons/`) is now the README header mark and the X11 window icon.
- GPUI now tracks Zed's split `zed-industries/gpui` repository at a pinned Git revision (`gpui` + `gpui_platform`) instead of the crates.io `0.2.2` release, matching the framework the Scoria theme port targets. [deny.toml](deny.toml) allows that Git source, and the workspace pins Rust `1.100` in `rust-toolchain.toml` for GPUI's MSRV.
- Updated agent Git permissions in [AGENTS.md](AGENTS.md) and `docs/rules/agent-workflow.md`: automated agents may autonomously create branches, commit changes, push non-`main` branches, and open Pull Requests, while autonomous PR merges remain forbidden without explicit permission.
- The desktop UI now virtualizes the file tree, shapes and paints only visible editor lines, caches backlinks and wikilink completions, and skips workspace re-renders on keystrokes that change nothing visible.
- Dependencies are now built with `opt-level = 3` in dev builds and release builds use thin LTO with a single codegen unit, so GPUI rendering and the wasmtime runtime are no longer sluggish in unoptimized builds.
- Startup and background work were reduced across the desktop stack: vault scans skip the per-entry `stat` and per-directory `canonicalize` calls that directory reads already answer, the desktop backend caches validated `FsVault` layouts so per-note reads stop recanonicalizing the vault root, Markdown parsing borrows line masks for prose lines and reuses per-line scan buffers, workspace tab iteration no longer collects pane lists, and each note update sorts an affected target's backlinks once instead of once per link.
- Wasm plugin components are now precompiled once and stored as checksum-verified artifacts in a bounded per-user component cache (`PluginHost::set_component_cache_dir`), so enabling a plugin on a later launch deserializes the cached component instead of recompiling it; cache failures fall back to compiling from source.
- Vault index link resolution now re-ranks previously resolved links when a note with higher tier priority or a smaller identifier is inserted, so backlinks stay deterministic regardless of insertion order.
- Saving a note now updates its index entry in place and only re-indexes incoming sources when a path, stem, title, or alias tier actually changes; body-only edits trigger no re-indexing and `title <-> aliases` swaps are still detected per tier.
- Pending unresolved links are now tracked per source, so removing or re-indexing a note cleans its pending keys in `O(own links)` instead of scanning every unresolved target in the vault, and no empty pending buckets are left behind.
- `Workspace::open_note_in_pane` validates the target pane before reusing an existing tab, so opening into a closed pane returns `PaneNotFound` instead of silently activating a tab in another pane.
- Workspace tabs now follow a pane-local invariant: each pane hosts at most one tab per note, the same note can stay open side by side in multiple panes, renaming retargets every pane in place, and tab activation no longer jumps back to the first global tab.
- `Ctrl+Tab`/`Ctrl+Shift+Tab` use allocation-free pane-tree navigation (`Workspace::adjacent_tab`), report `No tab is open` when nothing is open, and silently do nothing for a single tab.
- Watcher diagnostics now have their own deduplicated, 32-entry history shown in the sidebar and settings instead of being mixed into plugin diagnostics, and the watcher generation is invalidated before the feed lookup so stale tasks stop after an early return.
- The vault watcher now uses a bounded raw channel and bounded coalesced buffer, drops access/metadata and non-Markdown events early, and reports `ResyncRequirement::Required` with capped, deduplicated diagnostics instead of silently losing events when a burst overflows.
- Split directory renames survive debounce boundaries through a persistent accumulator with a rename TTL and file/directory kind matching, and `reseed_known_notes` refreshes the known-note set after a full rescan without restarting the watcher.
- The UI change feed is event-driven: the watcher task blocks on `wait_changed` in a background task instead of polling every 750 ms, overflow triggers a single-flight resync state machine, and a resync merges new external notes while preserving unsaved drafts as conflicts and reseeding known notes.
- Declarative plugin UI trees now cap tables at 64 columns, compute depth iteratively, and drop children through a flat worklist so adversarial nesting cannot overflow the stack; decoded panels reject unknown fields.
- Plugin manifests, declarative packs, and Wasm components are read through bounded, symlink-rejecting helpers (`64 KiB`/`1 MiB`/`32 MiB`), discovery stops after 512 entries per root and 256 plugins, and symlinked plugin directories are ignored.
- `UiBackend` now returns typed `BackendError` variants instead of formatted strings, so the UI can match path, I/O, configuration, watcher, and plugin failures and localize them. The desktop backend maps `VaultError` and `PlatformError` at the boundary.
- Wasm plugins no longer have to export the `crash` and `spin` diagnostic probes from the versioned `painit:plugin@1.0.0` world. The host fault-isolation and fuel tests drive those faults through scoped `run-command` ids instead, so the shipped contract only contains operations that real plugins implement.
- Plugin command identifiers are namespace-checked (`:`-free segments, `CommandId::namespace`/`belongs_to`), the registry rejects cross-plugin registrations, and Wasm `run-command`, UI-event dispatch, and decoded panel buttons can only target the owning plugin's namespace.
- Keymap plugins now require the new `keymap:override` capability, are never auto-enabled, may only bind a fixed core/editor command allowlist with bounded bindings, chords, and duplicate detection, and are labelled `[override]` in plugin details.
- `PluginHost` owns an `EpochWatchdog` that interrupts runaway Wasm on a background thread and joins it on drop (`EpochWatchdog::Manual` keeps deterministic tests), while per-call host-operation and index-scan budgets plus a lifetime fuel budget cap plugin work.
- CI now runs formatting, Clippy, tests, and doc tests on Ubuntu (Windows and macOS matrix jobs removed for now), adds a RustSec `audit-check` job, and `deny.toml` rejects unknown Git sources.
- The desktop plugin runtime no longer serializes disk I/O and Wasm execution behind one global mutex: declarative packs load outside the runtime lock, plugin calls lock only the target `Arc<Mutex<WasmPlugin>>`, and the module-wide lint suppression was removed.
- Plugin discovery, enable/disable toggles, command execution, UI event dispatch, and panel rendering now all run on GPUI background tasks with global and per-plugin monotonic epochs that discard stale results, panel refreshes keep existing panels visible until updated while pruning removed plugin inputs/subscriptions, and core subscriptions stay isolated from plugin reloads and vault switches.
- IME composition now keeps a private baseline: preedit updates do not pollute undo or emit change events, cancelling back to the baseline emits no no-op undo step, `replace_and_mark_text_in_range` maps UTF-16 selections against the inserted text, and saves/note switches commit any open composition first.
- Text input normalization is shared across programmatic edits, paste, and IME paths (`SingleLine` folds CRLF/tabs, `MultiLine` canonicalizes line endings), and UTF-16 offsets floor surrogate boundaries instead of drifting.
- Caret movement and edits request a vertical reveal using GPUI's negative `ScrollHandle` coordinates and viewport padding; incremental line-start offsets (`O(1)`/`O(log L)`), line-scoped grapheme boundaries, and per-line `LineSlotCache` shaping reuse avoid full-buffer re-layout on unrelated edits.
- Undo/redo history now stores `TextEditDelta` batches in bounded `VecDeque` stacks (256 entries / 8 MiB) with word/backspace coalescing and incremental byte accounting, and `TextArea::take_history`/`restore_history` preserve per-note undo history across tab and split-pane switches without wiping active history on no-op or background operations.
- Editor change events carry a generation tied to the loaded note, clicking another split pane resyncs the shared editor cleanly, and link autocomplete reads the live editor text in source mode with Unicode offset tests.
- Tabs remember their caret position across switches and split-pane focus changes, and the editor restores it when the tab becomes active again.
- Closing a dirty tab, closing the window, or switching vaults with unsaved edits now opens a Save/Discard/Cancel confirmation (`ConfirmUnsaved`) while preserving active conflict focus and modal exclusivity, and session helpers expose `dirty_notes`, `has_dirty_notes`, and draft discarding.
- Markdown preview separates UI-free `parse_markdown` (`ParsedMarkdown` AST) from `render_parsed_markdown` cached per `(NoteId, Draft::revision)`, strips YAML frontmatter first, keeps block-start `2026.` as a paragraph, preserves nested list indentation, resolves inline code before wikilinks/emphasis so `` `[[x]]` `` stays code, and documents the supported subset.
- `VaultIndex::generation`, `Session::vault_generation`, and `Session::cache_key` (`VaultCacheKey`) now drive cached sidebar file-tree/search/tags views (with 150 ms search debounce) and a cached Command Palette using allocation-free `fuzzy_score` and single-pass detail-aware ranking.
- CI GitHub Actions bumped: `actions/checkout` v4 → v7 and `amannn/action-semantic-pull-request` v5 → v6 (Node.js 24 runtimes; both workflows use `pull_request`, so the v7 fork-checkout restriction for `pull_request_target`/`workflow_run` does not apply). Supersedes Dependabot PRs #1 and #2.
- `painit-ui::launch_app` now takes a `UiBackend` implementation plus `AppOptions` instead of opening an empty placeholder window, keeping operating-system and plugin-runtime access inside `painit-app` while `painit-ui` remains presentation-only.
- `painit-ui` now depends on `tracing` for diagnostics and `unicode-segmentation` for grapheme-aware cursor movement; it still has no dependency on `painit-platform`, `painit-plugin-host`, or `wasmtime`.

- Added `CC0-1.0` and `NCSA` to the [deny.toml](deny.toml) allowlist and scoped `MPL-2.0` exceptions for the unmodified GPUI transitive crates `option-ext`, `dwrote`, and build-only `cbindgen`.
- Updated the CI `rust-checks` job to install the Linux font, Wayland, X11/XCB, `xkbcommon`, Vulkan, and `nasm` development packages required to build GPUI.
- CI now lints and tests with a separate unoptimized `ci` Cargo profile, keeps Cargo artifacts smaller, saves the cache from `main` only (also when a run fails), installs a prebuilt `cargo-audit` instead of compiling it, cancels superseded pull request runs, and skips the Rust checks when a pull request changes documentation only.

### Fixed

- Plugin host: wasmtime 51.0.1 → 51.0.2 for RUSTSEC-2026-0691, RUSTSEC-2026-0692, and RUSTSEC-2026-0693, where a guest plugin could abort the host or corrupt its memory or GC heap.
- Graph view now remaps or clears its local-graph centre when the centred note or its folder is renamed, moved, or deleted, so no stale ghost node remains, and clicking the canvas to dismiss the graph settings popover restores keyboard focus to the graph.
- Community plugin enabled/disabled state is now persisted to the vault's `.painit/community-plugins.json` and restored when the vault reopens, reloading enabled Wasm plugins, instead of resetting on restart.
- Deleting a note or folder now follows `app.json`'s `trashOption`: the default `system` moves it to the operating system's trash, `local` moves it to the vault's hidden `.trash` folder (which the scanner, watcher, and file tree ignore), and `none` removes it permanently. Previously every delete removed the file directly.
- `Ctrl+G` opens Graph View as its default binding, matching Obsidian and the command catalog, instead of moving focus to the file tree; `Focus: Files` remains available from the command palette.
- Editor suggestion keybindings no longer shadow `Enter`, `Tab`, and `Up`/`Down` when the suggestion popover is closed; the real text-area actions run instead, keeping smart list continuation, multi-line indentation, fold-aware navigation, and preferred-column tracking.
- Settings → Editor toggles for line numbers, indent guides, right-to-left layout, Live Preview, and heading/indent folding now apply to the active editor immediately instead of waiting for a vault reopen.
- The Help card's Manual, Source code, and Report an issue buttons open their URLs in the system browser, and the Sandbox vault row is marked unavailable.
- Bookmark rows open graph, URL, folder, and non-Markdown file bookmarks instead of only printing status text; `file` bookmarks support `#heading` and `#^block` subpaths and `.canvas`, `.base`, and `.pdf` files.
- The per-vault single-instance listener now follows vaults opened or switched from the UI, replaces stale sockets left by a crashed process, and leaves a live listener untouched.
- A sweep of the 2026-12-07 code review: frontmatter no longer opens on an indented `---` or drops non-string YAML scalars, CommonMark indentation and fence rules are respected, unclosed wikilinks no longer hide later tags, rename rewrites keep title/alias display text, note renames roll back cleanly, pane closes return their tabs, plugin versions and limits are validated, oversized plugin input is rejected before invocation, a failed plugin `init` quarantines the instance, the scanner and watcher share one case-insensitive internal-directory rule, session detection prefers `XDG_SESSION_TYPE` and `WAYLAND_SOCKET`, conflict copies avoid unindexed on-disk files, case-insensitive `.md` suffixes are accepted, declarative UI element ids are render-scoped, file-tree navigation reuses a cached sorted note list, and Windows renames use MoveFileExW without MOVEFILE_REPLACE_EXISTING. Backlink and search snippets never exceed their limit or split a grapheme cluster, and the hygiene job installs PyYAML so the YAML gate can no longer silently skip.
- `scripts/check-repo.sh` only checks files Git tracks or would add, so ignored local folders no longer make it fail.
- Editor selection by mouse drag and `Shift`+movement keeps its anchor, revealing the caret scrolls to the caret's row instead of the first one, folded headings stay visible, and inline code and highlight backgrounds are painted.
- Tabs with long titles truncate instead of growing under the right sidebar, where their close button could swallow clicks meant for the sidebar. File tree rows fill the sidebar width.
- Vault rename link rewriting is now BOM-safe: `SplitDocument` reports the stripped leading UTF-8 BOM, Markdown link spans on the first line are shifted back to raw-content offsets, and `rewrite_line` aborts a note atomically when a span is out of bounds or splits a character instead of dropping prefix text.
- `VaultStorage` now has a typed contract: non-UTF-8 notes report `VaultError::NotUtf8`, destination collisions report `VaultError::AlreadyExists` (with the target path), `MemoryStorage::remove` reports `NotFound`, and `MemoryStorage::rename` refuses to overwrite or rename onto itself.
- Renaming a note now verifies the on-disk digest of the source and every affected backlink note before touching the filesystem, and open backlink drafts acknowledge the rewritten digest in the conflict tracker so the next save no longer reports a stale conflict.
- `SaveOutcome::Conflict` now carries the real `NotePath` and a `ConflictKind`, distinguishing external edits from external deletion; the workspace view no longer fabricates a `note.md` fallback.
- Updated `serde_json` from `1.0.156` to `1.0.157` for RUSTSEC-2026-0649 (invalid `RawValue` produced when deserializing from a `Map`), keeping `cargo deny check` clean.
- Vault containment is now enforced end to end. `NotePath` rejects drive-relative prefixes (`C:note.md`), NTFS alternate data streams (`note:stream.md`), Windows reserved device names (`NUL.md`, `CON.md`, `COM1.draft.md`), trailing dots or spaces, and reserved filename characters, while `Vault::resolve` documents that symlink containment belongs to the platform boundary. The filesystem scanner reports escaped directory and file symlinks as non-blocking `EscapedSymlink` diagnostics instead of following them, and `FsVault` readers, writers, removals, renames, metadata lookups, and `VaultLayout::ensure_directories` traverse directories with `O_NOFOLLOW` directory descriptors on Unix (with a `symlink_metadata` fallback elsewhere) so symlinked parents, live symlink targets, and dangling symlink targets can never reach outside the canonical vault root. `create_vault` now routes through `VaultLayout::create`, which initializes missing roots together with `.painit/plugins` and rejects escaped or dangling metadata links.
- Conflict handling now preserves real work: reopening a conflicted note no longer resets its load-time digest, every watcher conflict is queued instead of only the first, dirty drafts survive external deletion or rename until the user resolves them, and note renames happen before `[[wikilink]]` rewrites so links never point at a note that failed to rename.
- Deletion conflicts now offer discard, recreate-local, and save-copy resolutions and report the discard in the status line; failed or partially applied link rewrites roll back the file rename; and an unresolved conflict blocks competing overlays, saves, sidebar toggles, tab changes, splits, preview toggles, and link creation while holding keyboard focus for `Ctrl+1`/`Ctrl+2`/`Ctrl+3`. Every modal backdrop now occludes mouse input so clicks outside a dialog cannot reach the file tree, editor, toolbar, or plugin panels behind it, and workspace shortcuts are ignored while any overlay is open so focus stays with the dialog, palette, settings, or welcome input.
- The file tree is keyboard navigable: startup focus lands there when no note is open, the `Focus: Files` palette command opens the left sidebar on the Files tab and returns focus, arrow keys plus Enter select and open notes, and the selection follows the active note while pruning notes removed or renamed on disk. Hiding the sidebar or switching it to Search/Tags moves focus back to the editor or workspace so shortcuts such as `Ctrl+B` and `Mod+G` keep working. Preview tabs hand focus to the workspace root instead of leaving it in the unrendered editor, and hiding the right sidebar moves focus out of plugin text inputs. Tab switching remains available through `Ctrl+Tab`/`Ctrl+Shift+Tab`, the palette, and the tab strip.
- Plugin theme enable/disable now recomputes the active theme immediately, conflict choices are reachable with `Ctrl+1`/`Ctrl+2`/`Ctrl+3`, plugin settings support arrow-key selection and `Enter` toggling, and previous-tab cycling wraps from the first tab to the last.

- Fixed the GPUI transitive `xattr 0.2.3` build failure on Linux after `libc` 0.2.190 removed `ENOATTR` by adding a small `vendor/xattr` compatibility shim forwarding to `xattr` 1.x.
- Fixed an X11 window-close panic (`RefCell already borrowed` inside GPUI 0.2.2) by scheduling application quit after the X11 event-dispatch borrow is released; both Wayland and X11 now open, close, and exit `0`.
- Fixed three rendering and vault-discovery bugs: KaTeX math glyph bitmaps now write in row-major order instead of transposing coordinates, vault scans now collect non-hidden attachments (including `.canvas`, `.base`, and `.pdf` files) so they appear in the file tree and link resolver on load and resync, and Reading View keeps contiguous punctuation attached to adjacent inline links, code, and emphasis instead of wrapping a trailing period onto its own line.
- Live Preview table widgets now size their row from each cell's wrapped line count, column widths, padding, and borders, so wide or wrapped tables no longer get clipped at the bottom and lose their bottom border or last rows.
- Table cells wrap long bold, italic, struck, highlighted, and linked text between words instead of letting it overlap the next column, and a single unbreakable token is clipped at its cell edge.
