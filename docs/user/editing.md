# Editing notes

## Source mode and Reading view

Notes open in source mode. Press `Mod+E`, or choose **Toggle reading view** in
the command palette, to switch between:

- **Source mode** – the Markdown text, with optional Live Preview styling.
- **Reading view** – the rendered note: headings, lists, tables, code with
  syntax highlighting, callouts, math, Mermaid diagrams, embeds, and PDF
  pages.

Edits always go to the Markdown source. Reading view is read-only.

**Settings → Editor** records a **Default view** preference
(`defaultViewMode`: `source` or `preview`) in `.painit/app.json`.

## Live Preview

Live Preview is on by default (`livePreview` in `app.json`) and is toggled in
**Settings → Editor**. The status bar shows whether the note is in **Live
Preview**, **Source**, or **Reading** mode. While you type, Live Preview styles
the Markdown in place:

- headings are drawn at their own size, with bold, italic, strikethrough,
  `==highlights==`, and inline code;
- links, wikilinks, and tags show their text only. `Mod`+click opens one, in
  the browser for `http(s)` links;
- task items show a checkbox. Click it to check or uncheck the task;
- quotes, rules, list bullets, and nested lists get bars, lines, and guides;
- fenced code has a background and syntax colours;
- tables, callouts, images, embeds, Mermaid, and `$$` display math are drawn
  as blocks;
- inline math is drawn in code style. Formulas are typeset in Reading view.

Syntax reappears only where you work: the `**` around a bold word shows while
the caret or selection touches that word, and the rest of the line stays
formatted. Put the caret into a table or another block to edit its source.

Long lines wrap to the editor width, and wrapped list items line up with their
text. When Live Preview is off, the editor is plain Markdown with line numbers
and indent guides if those settings are on.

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
  inside a pipe table (add, move, duplicate, and delete rows or columns, and
  column alignment);
- **Cut**, **Copy** (disabled without a selection), **Paste**, **Paste as plain
  text**, and **Select all**.

Paste wraps a pasted `http://` or `https://` URL over a single-line selection
as `[selection](url)`, matching Obsidian; **Paste as plain text** always
inserts the clipboard text unchanged. Submenus flip to the left near the right
edge of the window and stay inside the viewport vertically. `Escape` or a
click outside closes the menu and returns focus to the editor.

Right-click in Reading view for a compact menu with **Switch to Editing view**,
**Find in note**, and **Copy note Markdown**.

## Smart lists and indentation

Enter and Tab understand Markdown structure:

- `Enter` continues a bullet or numbered list, a task item, and a `>`
  quote, and renumbers an ordered list when needed.
- `Enter` on an empty list item ends the list.
- `Tab` and `Shift+Tab` indent and outdent the selected lines.
- `tabSize`, `useTab`, `smartIndentList`, `autoPairBrackets`, and
  `autoPairMarkdown` in `app.json` change the details.
- HTML-to-Markdown conversion for pasted HTML (`autoConvertHtml`) is not
  implemented yet; the editor pastes the clipboard's text.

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
**Properties** pane shows its keys and values, and the **Properties in
document** setting (`propertiesInDocument`: `visible`, `hidden`, or `source`)
controls whether the block is shown in Reading view.

## Saving and conflicts

- `Mod+S` saves the active note.
- A note changed on disk while open raises a conflict notice. Choose to
  reload, keep the local version, or save a copy (`Mod+1`, `Mod+2`, `Mod+3`
  when the conflict is focused).
- Closing a tab with unsaved changes prompts before discarding them.
- With File recovery enabled, period snapshots are written under
  `.painit/recovery/` and can be restored from the File recovery settings.
