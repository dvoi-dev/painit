# Editing notes

## Source mode and Reading view

Notes open in source mode. Press `Mod+E`, or choose **Toggle reading view** in
the command palette, to switch between:

- **Source mode** – the Markdown text, with optional Live Preview styling.
- **Reading view** – the rendered note: headings, lists, tables, code with
  syntax highlighting, callouts, math, Mermaid diagrams, embeds, and PDF
  pages.

Edits always go to the Markdown source. Reading view is read-only.

To edit the active note in its own window beside the workspace, run **Open
current tab in new window**; see [Workspace windows](windows.md).

**Settings → Editor** records a **Default view** preference
(`defaultViewMode`: `source` or `preview`) in `.painit/app.json`.

## Saving and autosave

Edits are saved automatically, Obsidian-style: two seconds after you stop
typing, the active note is written, and every new keystroke restarts the
two-second timer. `Mod+S` still saves immediately.

Pending edits are also flushed when you close a tab or window, switch vaults,
or when a window loses focus. Closing usually needs no save prompt; it appears
only when a conflict or a write error leaves edits unsaved, so you can still
choose to discard them.

## Live Preview

Live Preview is on by default (`livePreview` in `app.json`) and is toggled in
**Settings → Editor**. The status bar shows whether the note is in **Live
Preview**, **Source**, or **Reading** mode. While you type, Live Preview styles
the Markdown in place:

- headings are drawn at their own size, with bold, italic, strikethrough,
  `==highlights==`, and inline code;
- links, wikilinks, and tags show their text only. Click a rendered link to
  open it; `Mod`+click works in source mode too, and opens `http(s)` links in
  the browser. Hold `Shift` or `Alt` to select the link text instead;
- task items show a checkbox. Click it to check or uncheck the task, including
  custom marks such as `[?]`;
- quotes, rules, list bullets, and nested lists get bars, lines, and guides;
- fenced code has a background and syntax colours;
- tables, callouts, images, embeds, Mermaid, and `$$` display math are drawn
  as blocks, and each table column grows to fit its widest cell; a table wider
  than the editor scrolls horizontally instead of squeezing its columns;
- inline math is typeset in place with its `$` delimiters hidden; the source
  shows while the caret or selection touches the formula.

Typing `[!` in any note opens the callout picker: block, heading, and inline
callouts all complete from the vault's definitions, and `|` offers the
metadata words that recolour a single callout. See
[Markdown](markdown.md#callouts).

Syntax reappears only where you work: the `**` around a bold word shows while
the caret or selection touches that word, and the rest of the line stays
formatted. Other blocks show their source while the caret is in them, but a
pipe table stays a table: click a cell or move into the table and type
directly in the cell. `Tab` and `Shift+Tab` move between cells, the arrow keys
move between cells and leave the table at its outer edges, `Home` and `End`
jump to the cell edges, and `Enter` adds a row below the caret. Drag across
cells, `Shift`+click, or `Shift`+arrows select a rectangular block of cells
like a spreadsheet; `Ctrl+A` selects the whole table (a second press selects
the document), `Delete` or `Backspace` empties the selected cells, and
`Ctrl+C` copies them as tab-separated text. Right-click a cell block to clear
its cells or delete the rows and columns it covers. Backspace and Delete stop
at the cell edge when no block is selected, and typing `|` in a cell escapes
it as `\|`. Pasting while a block is selected inserts at the caret's cell
rather than filling the block.

Long lines wrap to the editor width, and wrapped list items line up with their
text. When Live Preview is off, the editor is plain Markdown with line numbers
and indent guides if those settings are on.

## Spell checking

Spell checking is on by default (`spellcheck` in `app.json`) and uses Hunspell
dictionaries. Toggle it in **Settings → Editor** or with
**Editor: Toggle spellcheck** (`editor:toggle-spellcheck`) in the command
palette. Misspelled words get a red wavy underline in Source mode and Live
Preview; code blocks, inline code, math, URLs, tags, and frontmatter are
skipped.

Right-click a misspelled word for up to five suggestions and **Add to
dictionary**. A suggestion replaces the word in one undo step. **Add to
dictionary** stores the word in `spellcheckDictionary` in the vault's
`app.json`, so it applies to that vault only and takes effect immediately.

Dictionaries are discovered in this order:

1. the vault's configuration directory, `<config>/dictionaries/`
   (`.painit/dictionaries/`, or `.obsidian/dictionaries/` for an Obsidian
   vault);
2. `~/.local/share/hunspell`, `~/.local/share/myspell`, `~/.hunspell`, and
   `~/Library/Spelling`;
3. `/usr/share/hunspell`, `/usr/share/myspell`, `/usr/local/share/hunspell`,
   `/usr/local/share/myspell`, `/Library/Spelling`, and `/System/Library/Spelling`.

Each dictionary is a pair of `<id>.aff` and `<id>.dic` files. The first
directory that has a given id wins. **Settings → Editor** lists the available
dictionaries as chips; pick one or more to write their ids to
`spellcheckLanguages` in `app.json`. With no ids configured, painit picks the
dictionary matching the system locale, or the first available one; choosing
another language keeps that one selected too. Obsidian's `en-US` spelling of an
id matches the `en_US` files. **Rescan**
re-reads the directories, and **Clear** removes the vault's custom words.

## Page preview

With the **Page preview** core plugin on, hover a link, embed, tab, file, outline
heading, or graph node to preview its note; in the editor, hold Ctrl (Cmd on
macOS) while moving over the link. The pencil button edits the note inside the
popover.

## Status bar counts

The status bar shows the active note's word count, character count, and an
estimated reading time at 200 words per minute. The counts describe the note
body with YAML frontmatter excluded; the character count includes whitespace
and Markdown syntax, and words are runs of Unicode letters and digits.
Turning off the **Word count** core plugin hides these entries.

## Keyboard navigation and selection

The editor supports the usual desktop text commands, with `Shift` holding a
selection while you move:

- `Ctrl+Left` and `Ctrl+Right` move by whole word; `Ctrl+Shift+Left` and
  `Ctrl+Shift+Right` select word by word.
- `Ctrl+Up` and `Ctrl+Down` jump to the start or end of the current paragraph,
  then to the neighbouring paragraph across blank lines; add `Shift` to
  select paragraphs.
- `Home` and `End` move to the visual line start or end; `Shift+Home` and
  `Shift+End` select to it. `Ctrl+Home` and `Ctrl+End` jump to the start or
  end of the note, and `Ctrl+Shift+Home`/`Ctrl+Shift+End` select to it.
- `Ctrl+Backspace` and `Ctrl+Delete` delete the word before or after the
  caret. At a line start or end they remove only the line break.
- `PageUp` and `PageDown` move one screen; `Shift` extends the selection.
- `Alt`+click adds an extra caret. Typing, deleting, pasting, and copying
  apply to every caret, and `Left`/`Right` along with the word-movement keys
  move all of them. A plain click or `Escape` returns to one caret.

Moving without `Shift` collapses a selection to the edge the key points at.
On macOS, `Option` is the word modifier for the arrow keys and
`Backspace`/`Delete`, `Cmd+Left`/`Cmd+Right` and `Cmd+Up`/`Cmd+Down` jump to
line and document boundaries, and `Cmd+Backspace` deletes to the line start.
The full table is in [Keyboard shortcuts](hotkeys.md).

## Slash commands

Type `/` at the start of a line or after whitespace to open the slash-command
menu. Keep typing to filter by command name or keyword, use `Up`/`Down` to
move, and press `Enter` or `Tab` to accept. `Escape` closes the menu; a space
or a second `/` ends the query, so `/` in ordinary prose or paths does not
open it.

The menu offers **Callout**, **Table**, **Code block**, **Math block**, **Current
date**, **Current time**, **Footnote**, **Template**, and **Horizontal rule**.
Accepting one replaces the typed `/query` with the generated Markdown as a
single undo step. **Current date** and **Current time** use `dateFormat` and
`timeFormat` from `.painit/templates.json` (defaults `YYYY-MM-DD` and `HH:mm`).
When the **Templates** core plugin is on and `folder` in `templates.json` names
a vault folder, typing `/template` also lists the template notes in that folder
and inserts the chosen one with its `{{date}}`, `{{time}}`, and `{{title}}`
placeholders expanded. **Templates: Insert current date** and **Templates:
Insert current time** are also available in the command palette.

Enabled declarative snippet packs add their entries to the menu too: type part
of a snippet's trigger or description, then accept the row to replace the
`/query` with the expanded body. Snippets also expand directly: type the
trigger and press `Tab`. Their bodies use the same `{{date}}`, `{{time}}`, and
`{{title}}` placeholders. A trigger that starts with a word character must
start a word, so `todo` expands after a space or at the line start but not
inside `mytodo`; `Tab` with no matching trigger still indents.

**Settings → Templates** edits the same file: the template folder location,
the date format used for `{{date}}`, and the time format used for `{{time}}`.
Each saved field is written to `.painit/templates.json`, and empty fields fall
back to `YYYY-MM-DD` and `HH:mm`.

## Focus and typewriter modes

- **Focus mode** (`Ctrl+Alt+F`, or **View: Toggle focus mode** in the palette)
  hides the activity rail, both sidebars, the tab strip, and the pane header,
  and dims every paragraph except the one holding the caret. The status bar
  shows a **Focus** marker while it is on.
- **Typewriter mode** (`Ctrl+Alt+T`, or **View: Toggle typewriter mode**)
  adds scroll padding around the note and keeps the caret's line centred in
  the viewport as the caret moves. The status bar shows a **Typewriter**
  marker while it is on.

Both modes are independent and apply to the editor without changing the note
file. Run the command again to turn one off.

## Right-click context menu

Right-click in the editor for an Obsidian-style editing menu. It preserves an
active selection when you right-click inside it and offers:

- **Open link**, **Open link to the right** (internal links), and **Copy link**
  when you right-click directly on a wikilink or Markdown link;
- **Add link** (`[[...]]`) and **Add external link** (`[...](...)`);
- **Format ›** (bold, italic, strikethrough, highlight, code, math, comment,
  and clear formatting), **Paragraph ›** (lists, headings 1–6, body, and
  quote), **Insert ›** (footnote, table, callout, horizontal rule, code
  block, math block, tag, and embed), and **Table ›** when the caret is
  inside a pipe table (clear cells, add, move, duplicate, and delete rows or
  columns, and column alignment);
- **Cut**, **Copy** (disabled without a selection), **Paste**, **Paste as plain
  text**, and **Select all**.

When a block of table cells is selected, the menu starts with **Clear cells**,
**Delete rows**, and **Delete columns**. The **Table ›** actions also apply to
the selected rows and columns instead of only the caret's cell.

Paste wraps a pasted `http://` or `https://` URL over a single-line selection
as `[selection](url)`, matching Obsidian; **Paste as plain text** always
inserts the clipboard text unchanged. Submenus flip to the left near the right
edge of the window and stay inside the viewport vertically. `Escape` or a
click outside closes the menu and returns focus to the editor.

Right-click in Reading view for a compact menu with **Switch to Editing view**,
**Find in note**, and **Copy note Markdown**.

## Pasting text, HTML, and files

- **Paste** inserts the clipboard's text. When the clipboard also carries
  `text/html` and `autoConvertHtml` is on (the default in `app.json`), rich
  HTML from a browser or another app is converted to Obsidian-style Markdown:
  paragraphs, headings, lists, task items, emphasis, highlights, inline code
  and code fences, links, images, quotes, and pipe tables. **Paste as plain
  text** always inserts the clipboard text unchanged.
- Files copied in a file manager are read from the desktop clipboard with
  `wl-paste` on Wayland or `xclip` on X11. Copied images and other attachments
  are saved into the vault and embedded like dropped files; Markdown files are
  refused as attachments.
- When the clipboard contains both HTML and plain text, the conversion result
  is used; with `autoConvertHtml` off, the plain text is inserted.

## Images and attachments

Paste an image from the clipboard, or drop image and other files onto the
note, and the editor saves them into the vault and inserts an embed at the
cursor. A pasted image is always saved as a PNG named
`Pasted image yyyyMMddHHmmss.png` using local time; a dropped or copied file
keeps its own name. When a name is already taken, a number is added before the
extension (`photo 1.png`, `photo 2.png`). Several files at once become embeds
separated by blank lines.

The destination folder comes from `attachmentFolderPath` in `app.json`, which
**Settings → Files → Attachment folder** edits:

- empty or `/` saves at the vault root;
- `./` saves next to the current note, and `./Folder` in that folder beside the
  note;
- any other value such as `Assets` saves in that vault-relative folder.

**Download attachments for current file** (`editor:download-attachments`, in
the command palette) downloads every remote image and linked file (images,
audio, video, PDFs, documents, and archives) in the active note into the
attachment folder and replaces each link with a local embed or link. Failed
downloads leave their links unchanged.

Missing folders are created as needed. Markdown files are notes, not
attachments, and are refused when pasted or dropped.

## Audio recording

The Audio recorder core plugin adds **Audio recorder: Start recording audio**
(`audio-recorder:start`) and **Audio recorder: Stop recording audio**
(`audio-recorder:stop`). Start with a Markdown note open; stop saves the
recording as `Recording <local date and time>.wav` in the attachment folder and
inserts an audio embed at the cursor in that note. Recording uses the first
available desktop capture tool (`parec`, `pw-record`, `arecord`, or `ffmpeg`)
and reports when none is installed.

Until it is saved, the recording is kept in painit's data folder
(`~/.local/share/painit/recordings` on Linux). If painit crashes, is killed, or
quits while recording, the recording is saved to its vault and note the next
time you open a vault.

## Note Composer

The Note Composer commands are in the command palette:

- **Note composer: Merge current file with another file...** picks a target
  note (or a new name in the same folder), merges the source body into it,
  joins the frontmatter, rewrites links that pointed at the source, deletes
  the source, and asks for confirmation unless **Don't ask again** is set.
  **At top** places the source body before the target body.
- **Note composer: Extract current selection...** moves the selected text into
  an existing or new note and leaves a link behind.
- **Note composer: Extract this heading...** moves the heading section under
  the caret the same way, suggesting the heading text as the note name.
  A typed name goes to the note with exactly that name, or creates it; pick a
  row in the list to use another existing note.

Extracted links follow the vault's `newLinkFormat` and `useMarkdownLinks`
settings. The destination note opens after the command completes.

## Formatting commands

The catalog's formatting, paragraph, insertion, and pipe-table commands are
available in the command palette, including headings 0–6, bold, italic,
strikethrough, highlights and their colours, code, inline math, blockquotes,
comments, bullet and numbered lists, task toggles, callouts, code and math
blocks, horizontal rules, tables and their row/column/alignment actions,
link/embed/tag insertion, indentation, line movement, paragraph deletion, and
extra cursors. Their Obsidian default hotkeys apply while the note editor is
focused; for example `Mod+B` toggles bold there, `Mod+I` italic, and `Mod+L`
the checklist status.

## Smart lists and indentation

Enter and Tab understand Markdown structure:

- `Enter` continues a bullet or numbered list, a task item, and a `>`
  quote, and renumbers an ordered list when needed.
- `Enter` on an empty list item ends the list.
- `Tab` and `Shift+Tab` indent and outdent the selected lines.
- `tabSize`, `useTab`, `smartIndentList`, `autoPairBrackets`, and
  `autoPairMarkdown` in `app.json` change the details.

Undo and redo are grouped by edit, so a command or a multi-character insertion
is one step (`Mod+Z`, `Mod+Shift+Z`, or `Mod+Y`).

## Auto-pairing

`autoPairBrackets` and `autoPairMarkdown` in `app.json` (both on by default,
and both in **Settings → Editor**) pair characters while typing in the note
editor:

- `(` `[` `{` and `"` `'` close when whitespace, the end of the line, or a
  closing bracket follows. Quotes and Markdown markers also need whitespace or
  the start of the text before them.
- `` ` `` `*` and `_` close by the same rule as quotes.
- `~` `=` `$` and `%` never close but wrap a selection; `<` never pairs.
- Typing a closing character over the closer the editor inserted steps past
  it instead of doubling it. Backspace between an empty pair removes both
  characters.
- Typing a pair character with text selected wraps the selection and keeps it
  selected.
- Pairing applies with no special rules for code blocks, math, or frontmatter.
  Ranged input such as an IME commit is inserted as typed.

## Headings, lists, and folding

When `foldHeading` or `foldIndent` is on and line numbers are shown, click a
heading or list line's gutter marker to fold its body. In Vim mode the same
operations are available as `za` (toggle), `zM` (fold all), and `zR` (unfold
all).

## Markdown formatting and format on save

**Settings → Editor** has a **Format on save** toggle (`formatOnSave` in
`.painit/app.json`). When it is on, saving a note formats the Markdown source
before writing it; **Editor: Format current note** in the command palette
formats the active note immediately, and **Editor: Toggle format on save**
flips the setting. The caret keeps its place in the text. An autosave leaves the
line you are typing in, and the lines next to it, for the next save.

The formatter sorts top-level frontmatter keys, refreshes an existing
`updated` field to today's date, normalizes ATX heading spacing and closing
hashes, converts bullet markers to `-` and ordered markers to `1.` with one
space, collapses repeated blank lines, pads headings with a blank line,
strips trailing whitespace (keeping intentional two-space line breaks), and
ends the note with one newline. Text inside fenced code blocks is copied
verbatim, a `#tag` is not turned into a heading, and malformed or
unterminated frontmatter is left alone.

Code, math, HTML comments, and horizontal rules stay as written. Frontmatter
keeps its comments, quoting, and numbers such as `1.10`; a comment above a key
moves with it.

## Vim mode

Set `"vimMode": true` in `.painit/app.json`, or enable **Vim key bindings**
in **Settings → Editor**. The editor then starts in normal mode and supports:

- normal, insert, visual, and visual-line modes;
- counts, motions (`h j k l w b e W B E 0 ^ $ gg G f t ; ,` and more);
- operators (`d`, `c`, `y`, `>`, `<`, `gu`, `gU`, `g~`) with motions and
  text objects (`iw`, `aw`, `i"`, `a"`, `i(`, `a(`, and similar);
- registers, including the system clipboard registers `+` and `*`;
- `/` and `?` search, `n`/`N`, and `.` repeat;
- `zz` centring;
- `za`, `zM`, and `zR` for folds.

`Esc` returns to normal mode; `i`, `a`, `o`, and their variants enter insert
mode. Saving is still `Mod+S`; there are no `:` ex commands.

## Frontmatter and properties

A YAML frontmatter block at the top of a note is preserved as written. The
**Properties** pane shows its keys and values and edits them in the Editing,
Live Preview, and Reading views: click a value or key to edit it, **+ Add
property** inserts a `key: value` entry, and the `×` button removes a row.
Edits change only the affected YAML entry, keeping comments, ordering, and the
rest of the block byte-for-byte. List items are separated by commas; quote an
item that contains one (`"Doe, Jane", Bob`). Nested values can only be edited
in the note's source. The **Properties in document** setting
(`propertiesInDocument`) controls what Reading view shows above the note: a
table (`visible`), the YAML (`source`), or nothing (`hidden`, the default). The
**All properties** pane lists every property key across the vault with its type
and note count.

Property types set in `.painit/types.json` override the inferred type in the
**Properties** and **All properties** panes. The file uses Obsidian's shape,
mapping property names to registered type names such as `text`, `multitext`,
`number`, `checkbox`, `date`, `datetime`, `tags`, and `aliases`; unknown type
names fall back to inference.

## Saving and conflicts

- `Mod+S` saves the active note immediately; otherwise edits autosave two
  seconds after you stop typing, and flush on close, vault switch, and focus
  loss.
- A note changed on disk while open raises a conflict notice. Choose to
  reload, keep the local version, or save a copy (`Mod+1`, `Mod+2`, `Mod+3`
  when the conflict is focused).
- Closing a tab with pending edits saves them first; it prompts before
  discarding only when saving cannot complete.
- Opening another note in the active tab keeps the previous note's unsaved
  draft in memory until you return to it, save it, or close the vault.
- With File recovery enabled, period snapshots are written under
  `.painit/recovery/` and can be restored from the File recovery settings.
