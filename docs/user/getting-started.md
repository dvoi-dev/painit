# Getting started

## Build and launch

painit is a Cargo workspace. Build the desktop binary with the pinned
toolchain described in the [README](../../README.md):

```bash
cargo run -p painit-app --bin painit
```

A release build is the same command with `--release`. The binary is named
`painit`; `cargo run -p painit-app --bin painit -- <vault>` opens a vault
immediately.

On a minimal Linux image where Fontconfig is not visible to `pkg-config`,
export `RUST_FONTCONFIG_DLOPEN=1` before building or running.

## Open or create a vault

A vault is any folder of Markdown files. painit reads and writes it in place;
there is no import step and no hidden database.

1. Start painit with no arguments. It reopens the last vault on later runs; on
   a first run the welcome screen asks for a vault folder.
2. Use **Browse…** to pick a folder with the native dialog, choose a recent
   vault, or type the absolute path and press `Enter`.
3. A missing folder is created as a new vault. An existing folder is opened
   and indexed.

To switch vaults later, click the vault name in the sidebar footer, open the
command palette (`Mod+P`) and run **Manage vaults**, or press `Mod+Shift+O`.
painit remembers settings per vault; opening a second vault does not change
the first one's files. See [Vaults, diagnostics, and encryption](vaults.md)
for the recent-vault list, vault health checks, and locking notes with age.

The same can be done from a terminal or a desktop launcher:

```bash
painit /path/to/vault                 # open a vault
painit /path/to/vault --note Ideas    # open a note after indexing
painit --search "project plan"        # open the Search pane
painit --help                         # list every flag
```

`painit://` URIs are accepted too (and `obsidian://` is read for
compatibility). Supported actions are `open`, `new`, and `search`;
for example:

```text
painit://open?vault=Notes&file=Ideas
painit://open?vault=Notes&action=daily
painit://search?vault=Notes&query=meeting
painit://new?vault=Notes&file=Scratch&content=Hello
```

`open` with `action=daily` opens today's daily note, creating it with the
vault's Daily notes folder, format, and template when it does not exist yet.

`new` writes Markdown notes only: it refuses other file types, `.git`,
`.painit`, `.obsidian`, `.trash`, and symlinks. Add `&append`, `&prepend`, or `&overwrite`
to change a note that already exists. Any web page can open such a link, so
painit shows the change and asks before it touches the note, and file recovery
keeps the text from before the change.

A second launch for a vault that is already open hands its arguments to the
existing window. Pass `--new-window` to start an independent window instead.

## The workspace

The main window is built around a tab strip:

- **Left sidebar:** Files, Search, Tags, Bookmarks, and Calendar panes.
- **Editor area:** one or more tabs; tabs can be split right or down into
  panes.
- **Right sidebar:** Outline, Backlinks, Outgoing links, Properties, All
  properties, and Footnotes panes, plus Plugins when a plugin adds a panel.
- **Status bar:** the current vault, save state, short messages, word and
  character counts, estimated reading time, and the active view.

Drag the inner edge of a sidebar to resize it. Right-click a note or folder in
the **Files** pane to create, rename, or delete it; the new name is typed
directly in the tree. Deleting a folder removes everything in it permanently.

Click a note to open it in the active tab. To keep the current note open, use
**Open in new tab** in the file's right-click menu or middle-click the file.
Search results, bookmarks, the quick switcher, and links inside notes also
open in the active tab.

The **Calendar** pane shows a month grid with a dot on every day whose daily
note exists. Click a day to open its note, creating it from the configured
template when missing. The arrow buttons move between months and **Today**
returns to the current month. Run **Daily notes: Open today's daily note**
(`daily-notes`), **Open this week's note** (`daily-notes:open-weekly`), or
**Open this month's note** (`daily-notes:open-monthly`) to create or open the
current daily, weekly, or monthly periodic note; the previous/next commands
step between existing notes of that period.

Periodic note paths use the start of the period's day, so time tokens in a
format resolve to `00:00`. The default formats are `YYYY-MM-DD` for daily
notes, `gggg-[W]ww` for weekly notes, and `YYYY-MM` for monthly notes.

Useful first moves:

| Action | How |
| --- | --- |
| New note | `Mod+N` |
| Quick switcher | `Mod+O` |
| Command palette | `Mod+P` |
| Save | `Mod+S` |
| Toggle Reading view | `Mod+E` |
| Search inside the note | `Mod+F` |
| Find and replace in the note | `Mod+H` |
| Open Settings | `Mod+,` |
| Close tab | `Mod+W` |
| Rename file | `F2` |

The full list is in [Keyboard shortcuts](hotkeys.md).

## The configuration folder

A vault that already has an `.obsidian/` directory uses it for every
Obsidian-compatible document, so an existing Obsidian vault opens with its
settings, workspace layout, saved workspaces, graph, themes, and snippets, and
changes painit makes are written back where Obsidian reads them. Every other
vault gets painit's own `.painit/` directory beside its notes. A vault that
has both uses `.obsidian/`.

painit-only data stays in `.painit/` even for an Obsidian vault: installed
plugins under `.painit/plugins/`, the enabled painit plugin list in
`.painit/community-plugins.json`, file-recovery snapshots under
`.painit/recovery/`, and the encryption recipient. Obsidian's own
`.obsidian/plugins/` manifests are listed read-only in Settings.

Files are written sparsely, in Obsidian-compatible JSON: a key appears only
when it differs from the default, and keys painit does not model are preserved
when it saves. The paths below are relative to the vault's configuration
directory (`.obsidian/` or `.painit/`).

| Path | Purpose |
| --- | --- |
| `themes/` | Vault CSS themes (`<id>/theme.css` or `<id>.css`) |
| `snippets/` | Vault CSS snippets (`<name>.css`) |
| `app.json` | Editor, Files and links, and Export to PDF settings |
| `appearance.json` | Theme name, accent colour, font families, and base font size |
| `hotkeys.json` | Per-command key overrides |
| `core-plugins.json` | Which core plugins are enabled |
| `bookmarks.json` | Bookmarks pane items |
| `command-palette.json` | Pinned command ids (`pinned`, in display order) |
| `daily-notes.json` | Daily, weekly, and monthly periodic note folders, formats, and templates |
| `zk-prefixer.json` | Unique note prefix settings |
| `file-recovery.json` | Local snapshot interval and retention |
| `workspaces.json` | Saved workspace layouts |
| `templates.json` | Template folder (`folder`), `dateFormat`, and `timeFormat` |
| `backlink.json` | Backlinks plugin options (`backlinkInDocument`) |
| `workspace.json` | Persisted per-pane state such as Backlinks sort, filter, context, and folds, plus hidden ribbon items; on an Obsidian vault it also carries the open tabs and splits in Obsidian's `main` layout |
| `types.json` | Property types (`types`, Obsidian's registered names) overriding inferred kinds in the Properties and All properties panes |

Derived index caches live outside the vault in your OS cache directory so the
configuration directory stays clean for Git and file sync; deleting the cache
directory is safe because painit rebuilds it automatically on the next open.

Common `app.json` keys include `vimMode`, `livePreview`,
`defaultViewMode` (`source` or `preview`), `showLineNumber`,
`showIndentGuide`, `foldHeading`, `foldIndent`, `readableLineLength`,
`strictLineBreaks`, `tabSize`, `useTab`, `autoPairBrackets`,
`autoPairMarkdown`, `smartIndentList`, `autoConvertHtml`, `promptDelete`,
`trashOption`, `alwaysUpdateLinks`, `newFileLocation`, `newLinkFormat`,
`attachmentFolderPath`, `showInlineTitle`, `focusNewTab`,
`showUnsupportedFiles`, and `userIgnoreFilters`.

Entries in `userIgnoreFilters` wrapped in `/.../` are regular expressions
matched against the vault-relative path (for example `/^Archive.*\.md$/`);
other entries match whole files and folders as before.

Some of these change what a note looks like or how it opens:

- `readableLineLength` off uses the full width of the pane.
- `showInlineTitle` shows the file name above the text; a click renames the
  note. It is off unless you turn it on.
- `focusNewTab` off opens new tabs in the background.
- `promptDelete` off deletes notes and folders without asking.

`trashOption` decides what deleting a note or folder does: `system` moves it to
the operating system's trash, `local` moves it to the hidden `.trash` folder in
the vault, and `none` removes it permanently. Vault-trash contents are not
indexed, searched, or shown in the file tree.

`appearance.json` accepts `theme` (`obsidian` for dark, `moonstone` for
light, or `system`), `accentColor`, `baseFontSize`, `showRibbon`,
`showViewHeader`, and the
`interfaceFontFamily`, `textFontFamily`, and `monospaceFontFamily` lists.
It also stores `cssTheme`, the id of the selected theme in
the configuration directory's `themes/`, and `enabledCssSnippets`, the enabled
names from its `snippets/`. The **Appearance** tab in Settings manages themes and
CSS snippets, toggles the left ribbon and the view header, and adjusts the
vault's base font size, including a **High contrast** accessibility palette
with black backgrounds, white text, and a yellow accent; without a selected
theme painit uses its own monochrome dark palette
([Themes and CSS snippets](themes.md)).

**Export to PDF** (`workspace:export-pdf`) writes `<note>.pdf` beside the
active Markdown note using `pdfExportSettings` (`pageSize`, `landscape`,
`margin`, and `includeName`). Headings, lists, quotes, code blocks, and wrapped
text are paginated with page numbers; images and other embeds are printed as
labels, and `downscalePercent` does not affect the text export.

**Export to HTML** (`painit:export-html`) writes `<note>.html` beside the
active Markdown note as a standalone document with embedded CSS. Headings,
paragraphs, lists, tables, callouts, code blocks, footnotes, links, and
highlights are rendered with HTML escaping; raw HTML script payloads are not
emitted and unsafe link schemes become plain text.

To export the whole vault as linked HTML pages, or to back up and restore the
vault as a ZIP archive, see [Backup and export](backup-and-export.md).

**Web clipper: Create note from URL or clipboard HTML** (`painit:web-clip`)
converts copied rich HTML directly into a new Markdown note, or fetches an
`http(s)` URL on the clipboard, converts the page body to Markdown, and appends
the source URL. The note title comes from the first heading or line, and
existing names gain a numeric suffix instead of being overwritten.

## Settings

Press `Mod+,` (or run **Open settings** in the palette). Settings opens as a
modal popup with a sidebar of tabs, a close button, and dismissal by pressing
`Escape` or clicking the backdrop. The tabs are:

- **General** – vault-level options and plugin toggles.
- **Appearance** – themes, CSS snippets, and body font size, applied to the
  editor and Reading view.
- **Editor** – Live Preview, Vim mode, line numbers, indent guides, folding,
  right-to-left layout, and editing behaviours.
- **Files** – delete behaviour, link updates, new-file location, link format,
  attachment folder, and excluded files.
- **Hotkeys** – the effective binding of every named command.
- **Core plugins** and **Community plugins** – plugin state.
- **Daily notes**, **Unique notes**, and **File recovery** – the matching
  configuration documents. Daily notes also configures the weekly and monthly
  periodic note folders, formats, and templates.
- **About** – the running version, a **Check for updates** button, and, when
  GitHub Releases has a newer painit, the release notes, an **Install** button,
  and a **Restart painit** button. painit checks for a newer release once when
  it starts; when one is available, a small card in the bottom-right corner
  asks whether to install it, with **Install** and **Not now** buttons. A
  failed startup check stays silent, and the About tab can retry. Installing
  verifies the release archive's SHA-256 checksum and replaces the running
  executable, or the AppImage when painit runs from one; a read-only system
  installation reports that the file could not be replaced. After the restart,
  the new version opens a read-only **release notes** tab with the published
  patch notes; closing the tab discards them.

Turn on **Settings → General → Open settings in a new window** (`settingsPopoutWindow`
in `app.json`) to open the same Settings view in its own window instead of the
modal; closing that window or pressing `Escape` closes it. The setting takes
effect the next time Settings opens.

Settings are written back to the vault as you change them. Unknown keys and
the rest of each file stay byte-for-byte where possible, so a vault shared
with Obsidian keeps settings either application does not understand.
