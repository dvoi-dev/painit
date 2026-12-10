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

The note preview is read from the vault on first paint and cached for the
canvas tab; the card's label above it shows the note's file name. Reopen the
tab (or edit the note in another pane) to refresh a preview.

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
The toolbar also has **Undo**, **Redo**, zoom buttons, and **Fit**.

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
