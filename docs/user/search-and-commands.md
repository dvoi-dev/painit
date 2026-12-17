# Search and commands

## Finding a note quickly

The quick switcher (`Mod+K`, and `Mod+O` when the default catalog binding is
active) is a fuzzy file finder:

- Type part of a file name, a path segment, or an alias. Characters need not
  be contiguous.
- Recent tabs rank above equally good matches, and the best 40 rows are
  shown.
- Matched characters are highlighted in the row.

`Enter` opens the highlighted note. `Up` and `Down` move the selection.
The same ranking is used by link autocomplete while typing `[[`.

## Full-text search

Open the **Search** pane from the left sidebar. Type a query; results update
as you type. A result lists the note, its path, and up to three matching
lines with a short excerpt around each hit.

The query language supports:

| Query | Meaning |
| --- | --- |
| `meeting notes` | All words, case-insensitively |
| `"exact phrase"` | The words in that order |
| `-draft` | Exclude notes containing `draft` |
| `tag:project` | Notes carrying that tag |
| `-tag:archive` | Notes not carrying that tag |
| `path:journal/2026` | Restrict a term to the path |
| `file:index` | Restrict a term to the file name |
| `title:index` | Same as `file:` |
| `content:budget` | Restrict a term to the body |

Prefixes are lowercase and combine: `tag:work -tag:done "quarterly plan"`
finds notes tagged `work` that contain the phrase and are not tagged `done`.
An unknown prefix stays part of the search word.

Search matches titles, aliases, paths, tags, and content. Files excluded by
the **Excluded files** setting are left out of the index, and the Search pane
does not scan fenced code specially: it searches the note's text as written.

Below the search field, the **Replace in vault** input and **Replace all**
button replace the literal query, ignoring case, in every note in the vault.
Open drafts are included and written too, each rewritten note is re-indexed,
and the active tab reloads. The field is also focused by the **Search:
Replace in vault** command (`global-search:open-replace`); **Search: Search
in all files** (`global-search:open`) opens the Search pane itself.

## Command palette

Press `Mod+P`. The palette lists the commands painit supports, with each
command's first key binding on the right, plus commands contributed by enabled
plugins. Type to filter, use `Up`/`Down`, and press `Enter` to run.

Useful entries include:

- **Open vault**, **Open settings**, **Toggle left sidebar**, **Toggle right
  sidebar**;
- **Save current file**, **Toggle reading view**, **Find in note**, **Find
  and replace in note**, **Format current note**, **Toggle format on save**;
- **New note**, **Rename file**, **Close current tab**, **Split right**,
  **Split down**, **Next tab**, **Previous tab**;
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

## In-note find and replace

- `Mod+F` opens the find bar for the active note; `Enter` moves to the next
  match and `Escape` closes it.
- `Mod+H` opens find and replace. Replacing changes the Markdown source and is
  a single undo step.
- Search is case-insensitive; the selection and scroll position follow the
  current match.

## Sidebar panes

The left sidebar switches between **Files**, **Search**, **Tags**, and
**Bookmarks**. The icons above the right sidebar switch between panes for the
active note:

- **Outline** lists the headings, highlights the section the caret is in, and
  jumps to a heading on click. Click a heading's chevron to fold or unfold its
  sections (the editor folds with it), and drag a heading onto another heading
  to move its section before it.
- **Backlinks** lists notes that link to this one, with the linking text, and
  notes that mention its title without a link.
- **Outgoing links** lists the links in this note and unlinked mentions of
  other notes.
- **Properties** shows the frontmatter keys and values.
- **Footnotes** lists the active note's footnotes by number and text; click a
  row to jump to its definition. The pane updates while you edit.
- **Plugins** appears when a plugin adds a panel.

Click a group such as **Linked mentions** to fold it. The **Tags** pane lists
every tag in the vault with its note count.
