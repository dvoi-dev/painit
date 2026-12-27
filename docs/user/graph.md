# Graph view

The graph shows the vault as notes (nodes) and resolved links (edges). Open it
with `Mod+G`, **Open graph view**, or the graph icon in the left activity rail.
It opens as a regular workspace tab beside your notes, so it can share a split
pane, be pinned or closed like a note, and be saved and restored with a
workspace. `Esc` closes the tab.

## Graph controls

- The toolbar at the top left shows whether you are looking at the global or
  local graph and how many nodes and links are visible.
- The right toolbar holds zoom out/in, **Fit**, the **Global**/**Local** switch
  (when a note is centred), and the gear button that opens the graph settings
  popover.
- The settings popover closes with its close button, `Esc`, or a click on the
  graph canvas. Changes are still written back to `graph.json` in the vault's
  configuration directory (`.obsidian/` or `.painit/`).

## Global and local graphs

- The **global graph** contains every note the filters allow.
- The **local graph** centres on the note you were viewing when you opened the
  graph and shows only its neighbourhood; the depth is set in the Local graph
  section of the settings popover.
- **Linked graph tabs:** use **Link with tab...** on a graph tab and click a
  note tab to keep the graph local around that note tab. The graph follows the
  note tab as it opens other notes; **Unlink tab** detaches it.
- **Sidebar local graph:** the right sidebar's graph tab shows a local graph of
  the active note and follows you as you open notes. Its shown state is saved
  in `workspace.json` under the `localgraph` pane, so it comes back
  when the vault reopens.
- Clicking a note node opens that note in a tab. Hovering a node highlights its
  immediate neighbourhood, draws attention halos, and dims the rest.
- Drag a node to pin it where you put it; the force simulation keeps the rest
  moving around it.
- Drag empty space to pan, and use the wheel or the toolbar to zoom around the
  cursor. **Fit** or `0` frames the whole graph again.
- The filters and sliders are written back to `graph.json`, so your
  settings survive a restart. Unknown keys in that file are preserved.

## Filters

The settings popover's Filters section toggles what becomes a node or an edge:

- **Tags** - show tag nodes in addition to notes.
- **Folders** - add a folder node for every folder and connect the folders into
  a tree, with the vault root `/` at the top and each note or attachment hanging
  under the folder it lives in. This mirrors Obsidian's folders2graph plugin,
  so notes that share a folder cluster together.
- **Attachments** - include files that are not notes.
- **Unresolved links** - include links whose target does not exist yet.
- **Orphans** - notes with no links at all (on by default).
- **Arrows** - draw an arrowhead on directed links.

The search box at the top of the popover narrows the graph to matching notes. It
and the queries of colour groups use the [search syntax](search-and-commands.md),
so `path:Projects -tag:#done` works.
When no node matches, the canvas shows an empty-state message instead of a
blank view.

## Display

- Drag a slider's bar to change its value, or click the number beside it, type
  a value, and press `Enter`; `Esc` or a click elsewhere commits the value and
  closes the field.
- **Text fade** - how quickly labels disappear as you zoom out.
- **Node size** - the radius of a note node.
- **Link thickness** - the width of an edge.
- The **Local graph** section sets its depth and which directions count:
  **Incoming links**, **Outgoing links**, and **Neighbor links**.

Notes use desaturated neutral nodes derived from the theme, the local centre
and hovered node use the accent colour, attachments use the warning colour,
tags use the success colour, folders use the info colour, and unresolved links
are hollow rings. Edges are drawn softly behind the nodes and brighten along
the hovered neighbourhood.

## Forces

The layout follows Obsidian's graph physics. The sliders control it:

- **Center force** pulls everything toward the middle.
- **Repel force** pushes nodes apart; the slider value is cubed into the
  many-body charge, as in Obsidian.
- **Link force** pulls linked notes together. A link's strength is divided by
  the smaller degree of its two endpoints, so leaves stay close to hubs while
  hubs stay apart.
- **Link distance** sets the preferred edge length.

Nodes also collide at a fixed radius, so they stay readable instead of
overlapping. **Restore default settings** resets the sliders and filters. The
settings are persisted in `graph.json` with Obsidian's key names (`showTags`,
`showOrphans`, `colorGroups`, and so on), so a vault can be shared between the
applications. `showFolders` is a painit extension; Obsidian preserves it as an
unknown key.

## Colours

`colorGroups` in `graph.json` maps a query (a tag, a path, or a
search expression) to a colour. A note in a matching group is drawn in that
colour, which makes clusters visible without changing the notes themselves.
