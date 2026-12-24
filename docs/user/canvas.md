# Canvas

A `.canvas` file is a JSON Canvas 1.0 document: an infinite board of cards and
connections. The Files pane lists `.canvas` files; opening one shows the canvas
tab instead of the text editor. Edits are written back to the same file in
Obsidian's JSON formatting.

## Cards

- **Text** – a Markdown card created with the **Text** toolbar button or by
  double-clicking empty canvas.
- **Note** – a card that points at a vault note; the Note button asks for the
  file (a vault-relative path, optionally followed by `#heading`). The card shows a cached preview of the
  note, and `file#heading` / `file#Heading` selects one heading section.
- **Link** – a card that points at a URL.
- **Group** – a labelled frame around other cards. Select cards and press
  `Mod+G` to group them; double-click the label to rename it.

Drag a card to move it. Drag a corner or edge handle to resize it. Cards snap
to the 20-unit grid and to nearby cards while dragging; hold `Alt` while
dragging to turn snapping off. A card's text can be edited in place:
double-click a text card, or select it and press `Enter`.

**Settings → Canvas** edits `.painit/canvas.json`: snap to grid and snap to
objects toggles, default mouse wheel behavior, when card names show, and what
Ctrl+drag on the background does. Changes save immediately and apply to open
canvas tabs.

The note preview is read from the vault in the background while the card shows
the file name as a placeholder, then cached for the canvas tab; the card's
label above it shows the note's file name. Cached previews refresh when the
canvas is reloaded or saved and when a referenced file changes.

A **Note** card that points at another `.canvas` file draws that canvas as a
minimap picture inside the card instead of a text preview.

Canvas cards that link to a note count as backlinks: the note's **Backlinks**
pane lists the canvas under **Linked mentions** (with the card line for text
card links, and no line for note cards), and clicking it opens the canvas tab.
Bare names and relative paths resolve as they do in notes.

Select one or more cards or edges and click **Color** in the controls to pick
one of Obsidian's six preset colours or clear the colour back to the theme
default. The colour is written to the node's or edge's `color` field.

## Connections

Hover a card to reveal its connection points. Drag from a point to another
card to create an edge; the edge is drawn as a Bézier curve with an arrowhead
at the target. Select an edge and press `Delete` to remove it.

## Navigation

| Action | How |
| --- | --- |
| Pan | Drag empty canvas, or hold `Space` and drag, or drag with the middle button |
| Zoom | `Ctrl`+wheel (`Cmd` on macOS), `Mod+=`/`Mod+-`, or the toolbar buttons |
| Fit all cards | `Shift+1` or **Fit** |
| Zoom to selection | `Shift+2` |
| Reset zoom | `Mod+0` |
| Select | Click a card; drag on empty canvas for a marquee |
| Add to selection | `Shift`+click |
| Select all | `Mod+A` |
| Nudge selection | Arrow keys; `Shift`+arrow moves by five grid steps |
| Delete selection | `Delete` or `Backspace` |
| Copy / paste | `Mod+C` / `Mod+V` (JSON Canvas text on the clipboard) |
| Duplicate | `Mod+D` |
| Undo / redo | `Mod+Z` / `Mod+Shift+Z` or `Mod+Y` |
| Close / clear selection | `Esc` |

A minimap in the corner shows the board's extent and the current viewport.
The toolbar also has **Undo**, **Redo**, **Color**, zoom buttons, and **Fit**.

## Settings

Click **Settings** in the controls to open the canvas view settings:

- **Wheel behavior** – whether a plain wheel pans and `Ctrl`+wheel zooms
  (**Pan**, the default) or the other way round (**Zoom**).
- **Zoom threshold** – lowers or raises the zoom at which cards give way to
  their placeholders.
- **Snap to grid** and **Snap to objects** – turn snapping off or on without
  holding `Alt`.
- **Read-only** – stops edits in this view without changing the file; the
  setting is per view and is not saved.

The saved options live in `.painit/canvas.json` under Obsidian's keys
(`defaultWheelBehavior`, `zoomBreakpoint`, `snapToGrid`, `snapToObjects`), and
unknown keys in that file are kept. A canvas reads them when it opens.

## Embeds

In a note, `![[Board.canvas]]` draws the canvas as a minimap of its cards and
edges; click the picture to open the canvas. The `|width` size hints do not
change the picture.

## Export as image

Run **Canvas: Export as image** (`canvas:export-as-image`) from the command
palette while a canvas is open. painit writes `<name>.png` beside the
`.canvas` file, or `<name> 1.png`, `<name> 2.png`, and so on when that name is
taken, so no existing file is replaced. The image holds the whole canvas at
zoom 1 with a 100-unit margin, its background and dot grid, groups, edges,
cards, text, and labels.

## Changes made by other programs

An open canvas with nothing unsaved is read again within about a second of its
file changing. With unsaved changes, or when the file was deleted, the view
keeps what it shows, and saving shows the same conflict notice as
[notes](editing.md#saving-and-conflicts): reload the file, keep the local
version, or save a copy named `<name>.conflict-<time>.canvas`.

## File format

The file is plain JSON Canvas, so it can be shared with Obsidian:

```json
{
  "nodes": [
    {
      "id": "idea",
      "type": "text",
      "text": "# Idea\nA first sketch",
      "x": 0,
      "y": 0,
      "width": 250,
      "height": 60
    }
  ],
  "edges": []
}
```

Node types are `text`, `file`, `link`, and `group`; an edge has `fromNode`,
`toNode`, `fromSide`, `toSide`, optional labels, and `toEnd` (`none` or
`arrow`). Unknown keys are kept when painit saves, so a canvas authored
elsewhere round-trips.
