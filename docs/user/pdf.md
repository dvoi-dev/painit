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

The find bar searches the document's text in the background, ignoring case,
and shows the current match out of the total. Press `Enter` (or **›**) for the
next match, `Shift+Enter` (or **‹**) for the previous one, and `Escape` (or
**×**) to close it; each match jumps to its page.

The **Pages** button opens a sidebar of page thumbnails rendered in the
background. Clicking a thumbnail jumps to that page and highlights it; the
button hides the sidebar again. When the sidebar is closed and the document
has bookmarks, the outline sidebar shows instead.

The viewer's zoom range is 25% to 500% in 1.25× steps from the buttons.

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
