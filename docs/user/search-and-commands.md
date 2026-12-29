# Search and commands

## Finding a note quickly

The quick switcher (`Mod+K` outside the note editor, and `Mod+O` when the
default catalog binding is active) is a fuzzy file finder:

- Type part of a file name, a path segment, or an alias. Characters need not
  be contiguous.
- Recent tabs rank above equally good matches, and the best 40 rows are
  shown.
- Matched characters are highlighted in the row.

`Enter` opens the highlighted note. `Up` and `Down` move the selection.
The same ranking is used by link autocomplete while typing `[[`.

When you type a query, unresolved `[[wikilinks]]` in the vault appear as
**not created** rows; pressing `Enter` on one creates that note and opens it.
`Shift+Enter` creates a note named by the typed query, adding `.md` when it is
missing; if that note already exists it opens instead of duplicating it.

**Settings → Quick switcher** edits `switcher.json`: **Show existing
only** hides unresolved link targets, **Show attachments** adds non-Markdown
files such as canvases, PDFs, images, and audio, and **Show all file types**
also includes other attachment extensions.

## Full-text search

Open the **Search** pane from the left sidebar. Type a query; results update
as you type. Search covers note titles, aliases, paths, tags, frontmatter
properties, and body text, plus the text cards of canvases, and results update
as notes change. A result lists the note, its path, the strongest matching
field, and up to three matching lines with a short excerpt around each hit.

The query language supports Obsidian's search syntax:

| Query | Meaning |
| --- | --- |
| `meeting notes` | All words, case-insensitively |
| `"exact phrase"` | The words in that order |
| `-draft` | Exclude notes containing `draft` |
| `alpha OR beta` | Either word (uppercase `OR`) |
| `(alpha OR beta) gamma` | Parentheses group a sub-query |
| `/\d{4}-\d{2}/i` | Regular expression with `i`, `m`, and `s` flags |
| `match-case:Term` | Force case-sensitive matching for one term or group |
| `ignore-case:"exact"` | Force case-insensitive matching |
| `tag:project` | Notes carrying that tag, including child tags such as `project/scoria` |
| `-tag:archive` | Notes not carrying that tag |
| `path:journal/2026` | Restrict a term to the path |
| `file:index` | Restrict a term to the file name |
| `title:index` | Restrict a term to the note title |
| `content:budget` | Restrict a term to the body |
| `line:(quick fox)` | Every term on one line |
| `block:(quick fox)` | Every term in one Markdown block |
| `section:(quick fox)` | Every term under one heading |
| `task:milk` | Every term on a task line |
| `task-todo:milk` | Only open task lines |
| `task-done:bob` | Only completed task lines |
| `[status]` | Notes with a `status` frontmatter property |
| `[status:done]` | Property value matches `done` (a query in its own right) |
| `[status:null]` | Property exists but is empty |
| `[done:true]` / `[done:false]` | Boolean property value |
| `[priority:>3]` / `[priority:<3]` | Numeric or date property comparison |

`OR` must be uppercase, and binds looser than the implicit AND between
adjacent terms. A field prefix applies to the next term, phrase, group, or
regular expression. Unknown prefixes stay part of the search word. An invalid
regular expression shows an error instead of results.

Files and folders listed under **Excluded files** (`userIgnoreFilters` in
`app.json`) are left out of search, vault-wide replace, the graph, and unlinked
mentions, and come last in the quick switcher. They stay in the file tree, and
links to them work. Rules are paths from the vault root; regular expression
rules (`/…/`) have no effect yet.
Canvas files are searched card by card: only text cards are searched, and a
phrase or scoped operator stays inside one card, while `file:` and `path:` read
the canvas's own name and path. Group labels, edge labels, link cards, and
file cards are not searched.

The Search pane toolbar has:

- **Explain** shows the parsed query tree under the field, in Obsidian's
  "Explain search terms" wording (`Match all of`, `Match any of`, `Excluding`,
  `Matches text: "..."`, and so on).
- **Fold** collapses or expands every file group; the chevron on each result
  folds that file alone.
- **±1 context** adds the non-blank line directly above and below every match
  line.
- The sort control cycles through **File name (A to Z)**, **File name (Z to A)**,
  **Modified time (new to old)**, **Modified time (old to new)**,
  **Created time (new to old)**, and **Created time (old to new)**.
- The clipboard button opens **Copy search results**. Its preview follows
  **Show path**, **Link style** (**None**, **Wikilink**, **Markdown link**), and
  **List prefix** (**None**, **Dash (-)**, **Asterisk (\*)**, **Numbered**) for
  24 combinations. **Copy results** places the preview on the clipboard, one file
  per line in the current sort order with no trailing newline.
- The bookmark button, or **Bookmarks: Bookmark current search...**
  (`bookmarks:bookmark-current-search`), saves the current query to
  `bookmarks.json`; opening the bookmark later restores the Search pane and its
  query.

Below the search field, the **Replace in vault** input and **Replace all**
button replace the literal query, ignoring case, in every note in the vault.
painit first counts the changes, shows a line diff of every affected note, and
asks before it writes. Unsaved edits are included and saved too. Each note's
previous text is kept in its [local history](file-recovery.md), and a note
whose unsaved edits conflict with a change on disk is left alone and named in
the status bar. The field is also focused by the **Search:
Replace in vault** command (`global-search:open-replace`); **Search: Search
in all files** (`global-search:open`) opens the Search pane itself.

## Vault-wide refactoring

Four commands change many notes at once and share the same preview, conflict,
and local-history pipeline as **Replace all**: nothing is written until you
confirm the counted changes and their diff preview, unsaved edits are included,
a note whose draft conflicts with a disk change is left alone, and every
rewritten note's previous text goes into [local history](file-recovery.md).
None of them has a default hotkey; bind one in **Settings → Hotkeys**.

- **Vault: Rename or merge tag...** (`painit:rename-tag`) renames every
  inline `#tag` and frontmatter `tags` entry with the old name, ignoring case.
  Nested tags below it follow (`#project/sub` becomes `#area/sub`). Naming an
  existing tag merges into it and drops duplicates.
- **Vault: Rename or merge property...** (`painit:rename-property`) renames a
  frontmatter key in every note. Where the new key already exists, the old
  value merges into it: lists are unioned, equal scalars stay one, two
  different scalars become a two-item list, and nested mappings are left
  alone.
- **Vault: Regex replace...** (`painit:regex-replace`) matches a regular
  expression in every note with `$1` to `$9` capture groups (`$0` is the whole
  match, `$$` a literal dollar sign). **Aa** toggles case sensitivity, which
  is on by default. An invalid pattern is reported before anything is counted.
- **Rename this heading...** (`editor:rename-heading`) renames the heading on
  the caret's line and updates every `[[Note#Heading]]` link that points at
  it, including aliases, embeds, nested heading paths, and same-note
  `[[#Heading]]` links. Block references (`[[Note#^id]]`) are left alone.

## Command palette

Press `Mod+P`. The palette lists the commands painit supports, with each
command's first key binding on the right, plus commands contributed by enabled
plugins. With an empty query, commands pinned in `command-palette.json`
come first in that file's order (marked **PINNED**), then the commands you ran
in this session, most recent first, then the rest by name. Type to filter, use
`Up`/`Down`, and press `Enter` to run.

**Settings → Command palette** lists every command with a pin toggle that
adds or removes its id in `command-palette.json`.

Useful entries include:

- **Open vault**, **Open settings**, **Toggle left sidebar**, **Toggle right
  sidebar**;
- **Save current file**, **Toggle reading view**, **Find in note**, **Find
  and replace in note**, **Format current note**, **Toggle format on save**;
- **New note**, **Rename file**, **Close current tab**, **Split right**,
  **Split down**, **Next tab**, **Previous tab**, **Show tab switcher**,
  **Show debug info**;
- **Open graph view**, **Open backlinks**, **Open outline**, **Open tags**,
  **Open properties**, **Open bookmarks**, **Show footnotes**;
- **Toggle focus mode** (`Ctrl+Alt+F`), **Toggle typewriter mode**
  (`Ctrl+Alt+T`), **Insert current date**, **Insert current time**;
- **Toggle pin** (also **Pin tab** in a tab's right-click menu), **Toggle
  stacked tabs**;
- **Formatting, paragraph, insertion, and table commands** such as **Toggle
  bold**, **Set as heading 2**, **Toggle bullet list**, **Insert callout**,
  and **Table: Add row below**;
- **Note composer** commands: **Merge current file with another file...**,
  **Extract current selection...**, and **Extract this heading...**.

Commands that the desktop shell does not implement are not listed. The
Obsidian-compatible catalog is larger than the current palette; see
[Keyboard shortcuts](hotkeys.md).

**Show tab switcher** (`app:show-tab-switcher`) lists every open tab in the
workspace; `Up`/`Down` moves the selection, `Enter` or a click switches to it,
and `Esc` closes the overlay. **Go to last tab** (`workspace:goto-last-tab`,
`Mod+9`) switches back to the tab that was active before the current one.

**Show debug info** (`app:show-debug-info`) opens a read-only report with the
painit version, operating system, theme and snippet state, enabled community
plugins, and vault path. **Copy to clipboard** copies the report for a bug
report and closes the dialog.

## In-note find and replace

- `Mod+F` opens the find bar for the active note; `Mod+H` opens it with the
  replace field, and `Escape` closes it.
- `Enter` moves to the next match. The bar's **Previous** and **Next** buttons
  step through matches, and **Find all** selects every match as a cursor so
  typing edits all of them in one undo step.
- **Aa** switches between the default case-sensitive search and
  case-insensitive matching. `.*` treats the query as a regular expression;
  an invalid pattern shows `Invalid regex` in the counter instead of matching
  nothing.
- The counter shows `n of m` for the current match, `No matches`, or
  `Invalid regex`. Replacing changes the Markdown source and is a single undo
  step. Regex replacements expand `$1` to `$9` capture groups (and `$0` for the
  whole match), with `$$` for a literal dollar sign.
- The selection and scroll position follow the current match.

## Sidebar panes

The left sidebar switches between **Files**, **Search**, **Tags**, and
**Bookmarks**. The icons above the right sidebar switch between panes for the
active note:

- **Outline** lists the headings, highlights the section the caret is in, and
  jumps to a heading on click. The **Filter** chip shows a search field that
  narrows the list to headings whose title contains the query
  (case-insensitive), and remembers its open state and query per vault. The
  **Auto-scroll** toggle in its header scrolls
  the list to follow the caret's heading. The **Collapse all** and **Expand all**
  buttons next to it fold or unfold every heading section, leaving list folds
  untouched. Click a heading's chevron to fold or unfold its sections (the
  editor folds with it), and drag a heading onto another heading to move its
  section before it.
- **Backlinks** lists notes that link to this one, with the linking text, and
  notes that mention its title without a link. The **Collapse** toggle folds or
  unfolds both sections, **Context** (Show more context) adds the non-blank
  lines directly above and below each match, the sort control cycles through the
  six file orders, and **Filter** shows an in-pane search field that filters the
  linked and unlinked groups. Each unlinked mention has a **Link** button that
  replaces the mention with a link in the vault's link format. The pane's sort,
  context, filter, and fold state is saved per vault in `workspace.json`.
- **Outgoing links** lists the links in this note and unlinked mentions of
  other notes; unlinked mentions there also have a **Link** button.
- **Properties** shows the frontmatter keys and values and edits them in every
  view mode: click a value or key to edit it, press `Enter` to save, use the
  `×` button to remove a property, and **+ Add property** to insert one with a
  `key: value` entry.
- **All properties** lists every frontmatter key in the vault with its inferred
  type and the number of notes carrying it, highest count first. Click a row to
  run a property search in the Search pane.
- **Footnotes** lists the active note's footnotes by number and text; click a
  row to jump to its definition. The pane updates while you edit.
- **Plugins** appears when a plugin adds a panel.

These linked views follow the active note and can be opened from the Command
Palette: **Backlinks** (`backlink:open`), **Outgoing links**
(`outgoing-links:open`), **Properties** (`properties:open-local`), **Outline**
(`outline:open`), and the sidebar **Local graph**
(`painit:show-local-graph`).

Click a group such as **Linked mentions** to fold it. The **Tags** pane lists
every tag in the vault with its note count. Type in its filter field to narrow
the list by tag path, sort by tag name (A to Z or Z to A) or frequency (high or
low), and toggle **Nested** between the tag tree and a flat list of full tag
paths. The choices are saved in `workspace.json`.

Backlinks can also appear at the bottom of each note: turn on **Settings →
Backlinks → Show backlinks at the bottom of notes** (`backlinkInDocument` in
`backlink.json`), or run **Backlinks: Toggle backlinks in document**
(`backlink:toggle-backlinks-in-document`) to flip the active note's block.
The block lists the same linked and unlinked mentions with clickable rows, a
**Link** button on unlinked mentions, and its own **More context** and sort
controls.
