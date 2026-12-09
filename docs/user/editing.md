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
**Settings → Editor**. In source mode it hides Markdown syntax away from the
caret line and styles what remains:

- headings, bold, italic, strikethrough, and inline code;
- links, wikilinks, tags, and block references;
- task checkboxes, list bullets, `==highlights==`, and `%%comments%%`;
- inline math source is currently drawn in its code style; formulas are
  typeset in Reading view and in `$$` display blocks there.

The caret line stays as source so you can edit the delimiters. When Live
Preview is off, the editor is plain Markdown with line numbers and indent
guides if those settings are on.

## Smart lists and indentation

Enter and Tab understand Markdown structure:

- `Enter` continues a bullet or numbered list, a task item, and a `>`
  quote, and renumbers an ordered list when needed.
- `Enter` on an empty list item ends the list.
- `Tab` and `Shift+Tab` indent and outdent the selected lines.
- `tabSize`, `useTab`, `smartIndentList`, `autoPairBrackets`, and
  `autoPairMarkdown` in `app.json` change the details.
- Pasting HTML can be converted to Markdown when `autoConvertHtml` is on and
  the clipboard offers both flavours.

Undo and redo are grouped by edit, so a command or a multi-character insertion
is one step (`Mod+Z`, `Mod+Shift+Z`, or `Mod+Y`).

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
