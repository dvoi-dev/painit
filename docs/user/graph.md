# Graph view

The graph shows the vault as notes (nodes) and resolved links (edges). Open it
with `Mod+G` or the **Open graph view** command. `Esc` closes it.

## Global and local graphs

- The **global graph** contains every note the filters allow.
- The **local graph** centres on the active note and shows only its
  neighbourhood; the depth is set in the Local graph section of the settings
  panel.
- Clicking a node opens that note. Hovering a node highlights its immediate
  neighbourhood and dims the rest.
- Drag a node to pin it where you put it; the force simulation keeps the rest
  moving around it.
- Drag empty space to pan, and use the wheel to zoom around the cursor.
- The filters and sliders are written back to `.painit/graph.json`, so your
  settings survive a restart. Unknown keys in that file are preserved.

## Filters

The settings panel's Filters section toggles what becomes a node or an edge:

- **Tags** – show tag nodes in addition to notes.
- **Attachments** – include files that are not notes.
- **Unresolved links** – include links whose target does not exist yet.
- **Orphans** – notes with no links at all (on by default).
- **Arrows** – draw an arrowhead on directed links.

The search box at the top of the panel narrows the graph to matching notes.

## Display

- **Text fade** – how quickly labels disappear as you zoom out.
- **Node size** – the radius of a note node.
- **Link thickness** – the width of an edge.
- The **Local graph** section sets its depth and which directions count:
  **Incoming links**, **Outgoing links**, and **Neighbor links**.

## Forces

The layout is a force simulation. The sliders control it:

- **Center force** pulls everything toward the middle.
- **Repel force** pushes nodes apart.
- **Link force** pulls linked notes together.
- **Link distance** sets the preferred edge length.

**Restore default settings** resets the sliders and filters. The settings are
persisted in `.painit/graph.json` with Obsidian's key names (`showTags`,
`showOrphans`, `colorGroups`, and so on), so a vault can be shared between the
applications.

## Colours

`colorGroups` in `.painit/graph.json` maps a query (a tag, a path, or a
search expression) to a colour. A note in a matching group is drawn in that
colour, which makes clusters visible without changing the notes themselves.
