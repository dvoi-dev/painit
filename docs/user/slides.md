# Slides

Slides turns the active note into a full-window presentation without
changing the note. Open the command palette (`Mod+P`) and run **Slides: Start
presentation** (`slides:start`).

## How slides are split

The note is cut at its top-level thematic breaks, following how the Markdown
parser reads the note: a line containing `---`, `***`, or `___` (with spaces
allowed) between top-level blocks, including directly after an ATX heading. A
break inside a fenced code block, a quote, or an HTML block does not cut, a
setext heading underline is a heading rather than a break, and empty leading
or trailing blocks are dropped. Frontmatter is not shown on a slide. A note
with only frontmatter renders as one blank slide. A presentation holds at most
2,000 slides.

Each slide is rendered with the Reading view's renderer on a 960 × 700 stage
scaled to fit 96% of the window, with the vault's images and embedded notes. The presentation uses the current theme and
shows a progress bar, previous/next arrow buttons, and a close button.

## Controls

| Action | Key or control |
| --- | --- |
| Next slide | `Right`, `Space`, `PageDown`, `Down`, `n`, or `l` |
| Previous slide | `Left`, `PageUp`, `Up`, `p`, or `h` |
| First slide | `Home` |
| Last slide | `End` |
| Toggle black screen | `b` or `.` |
| Toggle fullscreen | `f` |
| Close presentation | `Escape`, `×`, or the close button |

Clicking the left or right arrow buttons also moves between slides. While the
screen is black, the next navigation key restores the slide instead of
advancing. Nothing is written to the note: edit the note in the normal editor
and start the presentation again to present the changes.
