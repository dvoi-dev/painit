# PDF

painit reads PDFs with hayro, a pure-Rust parser and rasterizer with the
standard 14 fonts and CMaps embedded, so a page renders the same without
system fonts or external tools.

## Opening a PDF

A `.pdf` file in the vault appears in the Files pane. Opening it creates a PDF
tab with:

- a toolbar showing the current page and page count, the document title, and
  zoom controls;
- the page itself, drawn on white and recoloured for the dark theme by
  inverting lightness while keeping hue and saturation;
- an **Outline** sidebar listing the document's bookmarks; click an entry to
  jump to its page.

Pages are parsed and rasterized on a background executor, one page per
page/zoom pair, so scrolling and switching tabs do not block the window.
A damaged file shows an error card. A password-protected file shows a password
prompt instead of pages: type the password and press `Enter`. A refused
password says **Invalid password** and clears the field for another try.

## Controls

| Action | Key or control |
| --- | --- |
| Previous page | `PageUp` or `Left` |
| Next page | `PageDown`, `Right`, or `Space` |
| Zoom in | `+` or `=` |
| Zoom out | `-` |
| Zoom by button | The `+` and `-` buttons in the toolbar |
| Find | `Ctrl+F`/`Cmd+F`, or the **Find** toolbar button |
| Page sidebar | The **Pages** toolbar button shows page thumbnails; click a thumbnail to jump to that page |
| Spreads | The **1 page** / **2 pages** toolbar button cycles one page, two pages (odd), and two pages (even) |
| Select text | Drag across the page; double-click selects a word |
| Copy selection | `Ctrl+C`/`Cmd+C`, or right-click and choose **Copy** |
| Annotations | The **Annotations** toolbar button lists highlights and notes |

The find bar searches the document's text in the background, ignoring case,
and shows the current match out of the total. Press `Enter` (or **›**) for the
next match, `Shift+Enter` (or **‹**) for the previous one, and `Escape` (or
**×**) to close it; each match jumps to its page.

The **Pages** button opens a sidebar of page thumbnails rendered in the
background. Clicking a thumbnail jumps to that page and highlights it; the
button hides the sidebar again. When the sidebar is closed and the document
has bookmarks, the outline sidebar shows instead.

The spread button cycles **1 page**, **2 pages (odd)** (pages 1–2, 3–4, …),
and **2 pages (even)** (page 1 alone, then 2–3, 4–5, …). In a spread the two
pages are drawn side by side and the previous/next buttons move a whole row at
a time. The spread choice applies to the current viewer tab.

The viewer's zoom range is 25% to 500% in 1.25× steps from the buttons.

Selecting text draws a translucent highlight over the chosen text items. Right
clicking a selection opens a menu with **Copy**, **Copy as quote** (the text
as a Markdown quote followed by a link to the selection), and **Copy link to
selection** (`[[file.pdf#page=N&selection=a,b,c,d|file, page N]]`), the same
subpath links accepted by the viewer. It also offers **Highlight**, **Add
note**, and **Insert into note**. `Escape` closes the menu, and `Ctrl+C` or
`Cmd+C` copies the selected text as plain text.

## Annotations

**Highlight** saves the selected text as a highlight on the page. **Add note**
does the same and opens the note editor for it in the annotation sidebar. Each
highlight is drawn over its text and listed in the **Annotations** sidebar
with its page number and note.

- Click a highlight's quoted text to jump to its page and mark it.
- **Note** opens the editor under the highlight; **Save** stores the note and
  **Cancel** discards the edit.
- **Insert** inserts the quote, its note when there is one, and the selection
  link into a note.
- **×** deletes the highlight.

Annotations are saved beside the PDF as `<name>.pdf.annotations.json`, so they
sync with the vault and survive reopening the file. A sidecar that cannot be
parsed is reported at the top of the sidebar and the PDF opens without
annotations.

**Insert into note** (on the selection menu) and **Insert** (in the sidebar)
put the quote and its link into the active Markdown note at the cursor. When a
PDF tab is active, they open the last Markdown note that was in the editor and
append the quote after a blank line instead of replacing the PDF tab.

## Links to a page or selection

The PDF view applies both parts of an open subpath:

- `[[document.pdf#page=3]]` opens the third page.
- `[[document.pdf#page=1&selection=8,0,8,17]]` opens the first page and
  highlights the named text. `selection=a,b,c,d` is from character `b` of
  text item `a` to character `d` of item `c`, using the same text item
  numbering and UTF-16 offsets Obsidian writes. An out-of-range selection
  lands on the page and marks nothing.

Applying a link subpath to an already open PDF tab moves it to the named page
and replaces its highlight.

## PDF embeds

A PDF can be embedded in a note:

```markdown
![[document.pdf]]
![[document.pdf#page=3]]
![[document.pdf#page=3&height=600]]
```

- Without a subpath, the first page is shown.
- `page` is one-based.
- `height` caps the rendered height in pixels; without it the embed is capped
  at 420 px.
- The embed shows the rendered page with its page number below it.
- Rendered embed pages are cached (up to 24 at a time), so a note with several
  embeds does not reparse the file on every frame.

PDF pages can also be opened from a wikilink (`[[document.pdf]]`) in Reading
view, which opens the PDF tab instead of treating the link as a note.
