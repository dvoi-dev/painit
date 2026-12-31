# Markdown and rich content

painit reads Obsidian Flavored Markdown. Standard Markdown plus the additions
below render in Reading view and in embeds.

## Links

| Syntax | Meaning |
| --- | --- |
| `[[Note]]` | Link to a note by name |
| `[[Note\|Label]]` | Link with custom text |
| `[[Note#Heading]]` | Link to a heading in a note |
| `[[Note#^block-id]]` | Link to a block with that ID |
| `[text](https://example.com)` | Normal Markdown link |
| `#tag` and `#nested/tag` | Tag link; tags are indexed for the Tags pane |

A trailing `^block-id` on its own line gives a block an ID. `((block-id))`
references a block inline, and a wikilink can point at one with `#^`.

Link settings in `app.json` decide how new links are written:
`useMarkdownLinks`, `newLinkFormat` (`shortest`, `relative`, or `absolute`),
and `alwaysUpdateLinks` (update links when a file is renamed).

A line break inside a paragraph is shown as a space. With **Strict line
breaks** off (`"strictLineBreaks": false`), Reading view starts a new line
instead. Two spaces or a backslash at the end of a line always do.

Bare `http://` and `https://` URLs and email addresses become links in
rendered text without writing Markdown syntax around them.

Following a link to a heading or block opens the note in editing view with the
caret on that line. When several notes share a name, the one in the folder of
the linking note is opened.

## Embeds

`!` in front of a link embeds the target:

| Syntax | Result |
| --- | --- |
| `![[Note]]` | The note's contents, rendered in place (up to four levels deep) |
| `![[Note#Heading]]` | Only that section |
| `![[Note#^block-id]]` | Only that block |
| `![[image.png]]` | The image, capped at a readable height |
| `![[image.png\|300]]` | The image at 300 px wide |
| `![[image.png\|300x200]]` | The image at 300 × 200 px |
| `![](https://example.com/image.png)` | A link to the image; painit does not load images from the web |
| `![[document.pdf]]` | The first page of a PDF |
| `![[document.pdf#page=3]]` | A specific PDF page |
| `![[sound.mp3]]` | An audio player with play/stop and progress |
| `![[clip.mp4]]` | A clickable video card |
| `![[Board.canvas]]` | A minimap of the canvas's cards and edges; click it to open the canvas |
| `![[Table.base]]` | A live bases view of the `.base` file, with its view tabs and editable cells |

Supported image extensions include PNG, JPEG, GIF, WebP, SVG, BMP, AVIF, ICO,
and TIFF. Unresolved embeds show a labelled placeholder instead of
disappearing.

## Callouts

A callout is a blockquote whose first line is `> [!type]`. Add `+` or `-`
after the type to start it expanded or collapsed, and an optional title after
that:

```markdown
> [!note] A title
> Body text, lists, code, and other callouts can nest here.

> [!warning]- Collapsed by default
> Only the header is shown until it is clicked.
```

The same callout works in three formats:

- **Block:** `> [!example] Title` with the body quoted on following `>` lines.
- **Heading:** `## [!example] Title` stays a real heading, so it appears in
  the outline, heading links, and tables of contents.
- **Inline:** `[!example]` is a coloured pill, and `[!example]{Text}` sets its
  own text.

Add metadata after a `|` to recolour just that callout, for example
`[!note|pink]`, `## [!tip|green] Title`, or `[!warning|red]{Watch out}`.
Metadata selects a palette by name or word: `blue`, `cyan`, `green`, `orange`,
`red`/`pink`, `purple`, `yellow`, and `gray`. A `#rrggbb` hex colour also
works.

Obsidian's types and their aliases are recognised: `note`, `abstract`
(`summary`, `tldr`), `info`, `todo`, `tip` (`hint`, `important`), `success`
(`check`, `done`), `question` (`help`, `faq`), `warning` (`caution`,
`attention`), `failure` (`fail`, `missing`), `danger` (`error`), `bug`,
`example`, and `quote` (`cite`). An unknown type renders as a note callout.
Without a title, the type name supplies one.

**Settings → Callouts** edits `callouts.json` in the vault's configuration
directory (`.painit/`, or `.obsidian/` when the vault has one): create,
edit, duplicate, remove, and reset callout types, change their name, aliases,
palette, icon (embedded icon names or an emoji), and choose which formats
offer them. A fallback callout styles unknown types. JSON from Callout
Studio, Callout Manager, and Admonition can be imported from the same page,
and `callouts.json` is a normal backup file.

Typing `[!` anywhere in a note opens the callout picker, and typing `|` after
a type offers its metadata words.

## Highlights and comments

- `==text==` highlights text. A leading colour emoji selects one of six
  colours: 🔴, 🟠, 🟡, 🟢, 🔵, or 🟣.
- `%%a comment%%` is hidden in Reading view. Comments can span several lines.
  Inside inline code or a fenced code block the delimiters stay literal.
- `~~strikethrough~~`, `**bold**`, `*italic*`, and `` `code` `` behave as in
  Markdown.

## Lists, tasks, and tables

- Bullet and numbered lists nest; `- [ ]` and `- [x]` are task items and
  render with unchecked and checked boxes. Any other single character inside
  the brackets, such as `- [?]`, is also a task box and keeps its own mark.
- Setext headings underline the line above: `===` makes a level 1 heading and
  `---` a level 2 heading.
- Pipe tables use the usual header and delimiter rows, and the column
  alignment comes from `:--`, `:-:`, and `--:`. A table wider than the pane
  scrolls horizontally instead of squeezing its columns.
- `---`, `***`, and `___` draw a horizontal rule.
- Footnotes use `[^label]` and a definition such as `[^label]: text`. The
  Reading view gathers definitions into a numbered footnote section, and the
  **Footnotes** sidebar pane lists the active note's footnotes by first
  reference; click a row to jump to its definition line.

Fenced code blocks carry an info string (` ```rust `) and are highlighted with
the Prism grammars painit bundles. The language name is case-insensitive, and
several aliases (`js`, `ts`, `sh`, `html`, `md`, and others) are recognised.
Each block has a copy button next to its language label that copies the block's
source to the clipboard.

## Math

TeX math uses Obsidian's delimiters:

```markdown
Inline: $E = mc^2$

Display:
$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$
```

Math is typeset by RaTeX, a KaTeX-compatible engine, with the KaTeX font
faces and metrics. Display blocks are centred on their own line; inline
formulas sit on the text baseline. `\frac`, `\sqrt`, matrices, `aligned`,
`\left…\right`, accents, `\text`, and `mhchem` (`\ce{H2O}`) are supported.
A formula that does not parse is shown as its source in the error colour, not
as a crash. Formulas are typeset in Reading view and in Live Preview; in Live
Preview the `$` delimiters are hidden and the formula sits in place, and the
source shows while the caret or selection touches it.

## HTML

Reading view and embeds render common HTML written directly in a note.
Inline tags include `<b>`/`<strong>`, `<i>`/`<em>`, `<u>`/`<ins>`,
`<s>`/`<del>`/`<strike>`, `<mark>`, `<sup>`, `<sub>`, `<small>`, `<br>`,
`<img>`, and `<span style="...">`. The `style` attribute supports `color`,
`background` and `background-color`, `font-weight`, `font-style`,
`text-decoration`, small `font-size` values, and `vertical-align` (`super` or
`sub`).

Block HTML includes `<details>` with `<summary>`, `<pre>`, `<h1>` to `<h6>`,
`<hr>`, and `<table>` with `<caption>`, `<thead>`/`<tbody>`, header cells,
`colspan`, `rowspan`, and cell alignment. A `<details>` panel starts open when
it has the `open` attribute and closed otherwise; click its summary to toggle
it. Wrapper elements (`<div>`, `<p>`, `<section>`, `<article>`, `<main>`,
`<header>`, `<footer>`, `<aside>`, `<figure>`, `<figcaption>`, `<center>`,
`<nav>`, `<fieldset>`, and `<form>`) keep their contents parsed as Markdown.

## Mermaid

A fence tagged `mermaid` becomes a diagram:

````markdown
```mermaid
flowchart LR
    Idea --> Draft
    Draft --> Review
    Review --> Idea
```
````

Diagrams are laid out by limu, a Rust port of Pele, the Mermaid renderer
Obsidian bundles. Flowcharts, sequence diagrams, class diagrams, state
diagrams, entity relationship diagrams, Gantt charts, and pie charts all work,
along with the other diagram types Pele supports; the result is filled and
stroked paths with text runs. A diagram is drawn at its natural size, shrunk
to the reading pane's width when it is wider, and re-laid out at the width it
is given. A diagram that does not parse shows its error inline in the same red
as a math error.
