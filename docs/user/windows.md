# Workspace windows

A workspace window is a full second painit workspace with its own tab strip
and split panes, beside the main window. Every window shares the same vault,
note drafts, saving, conflicts, and external reloads.

## Opening and arranging

- **New window** (`workspace:new-window`) opens an empty workspace window. Use
  its `+` button or `Mod+O`/`Mod+K`/`Mod+T` to open a note in it through the
  note picker.
- **Open current tab in new window** (`workspace:open-in-new-window`) opens the
  active Markdown note in a new workspace window with its own tabs and split
  panes; the source tab stays open in the main window.
- **Move current tab to new window** (`workspace:move-to-new-window`) moves the
  active tab from the main window into a fresh workspace window.
- Right-click any tab for **Move to new window**, **Move to main window**, or
  **Move to window N** to move it between existing windows. Moving a tab leaves
  its shared draft alone; unsaved edits arrive with it.
- Drag a tab onto another pane's tab strip to move it there, or onto a pane's
  left, right, top, or bottom edge to split that pane and place the tab on that
  side. A pane emptied by the move collapses.
- Right-click any tab for **Close tab**, **Close others**, **Close tabs
  after**, or **Close all**. They act on the tab's pane (closing a split pane
  when everything in it closes) and leave pinned tabs open.
- Right-click a tab and choose **Link with tab...**, then click the tab to
  link it with. Linked tabs in different split panes follow each other when
  either one opens another note, and draw a link icon before their title;
  **Unlink tab** removes the link. Closing a tab of a pair dissolves the link,
  and `Esc` cancels a pending pick.
- Right-click a tab in a workspace window for **Split right** or
  **Split down**, or use `Ctrl+\` and `Ctrl+Shift+\`. Unfocused split panes draw
  a read-only copy of the note until you click them.
- A note can have tabs in several windows. Canvas, Bases, PDF, and slides stay
  in the main window; only Markdown notes open or move into workspace windows.
  Running **Open current tab in new window** on another view reports that only
  Markdown notes can open in a separate window ([Popout windows](popouts.md)).
- Each workspace window has an **Always on top** toggle in its footer and the
  `window:toggle-always-on-top` command.
- Window zoom (`Ctrl+=`, `Ctrl+-`, `Ctrl+0`) applies to the vault and its
  workspace windows, and the level is saved per vault.

## Editing and saving

Each workspace window edits the same shared draft as the main window and every
other workspace window:

- edits appear in every other tab or window showing the note;
- pending edits autosave two seconds after typing stops, and also flush when
  the window loses focus or closes and when the vault switches;
- `Mod+S` saves the active note through the normal conflict check, and a
  conflict raised from a workspace window opens the conflict prompt in the main
  window;
- external reloads, conflict resolutions, renames, and deletes update the open
  windows, and closing a deleted note's last tab closes the window;
- theme and editor settings apply to open workspace windows immediately.

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| `Mod+O`, `Mod+K`, `Mod+T` | Open the note picker for this window |
| `Mod+S` | Save the active note |
| `Mod+E` | Toggle source and reading view |
| `Ctrl+\`, `Ctrl+Shift+\` | Split right or split down |
| `Ctrl+Tab`, `Ctrl+Shift+Tab` | Next or previous tab |
| `Mod+W` | Close the active tab |
| `Mod+Shift+W` | Close the window |
| `Esc` | Close the picker, menu, or unsaved prompt |

## Closing

Closing a tab or window flushes its pending edits, so it closes without asking
when the save succeeds. If a conflict or write error leaves a note unsaved and
that note would otherwise lose its only open copy, closing asks **Save**,
**Discard**, or **Cancel**. **Discard** reverts the shared draft in every
window. Closing the main window or switching vaults flushes pending edits and
closes every workspace window.

Open workspace windows, their tabs and split panes, their desktop geometry,
their always-on-top flag, and the vault zoom are saved per vault in the
application configuration directory and restored when the vault opens again.

## Saved workspace layouts

The workspace commands save and load named layouts of the main window's tabs
and splits in `workspaces.json` in the vault's configuration directory
(`.obsidian/` or `.painit/`):

- **Workspaces: Save layout** (`workspaces:save`) asks for a name and saves the
  current tab groups, splits, stacked-tab mode, and pinned tabs; an existing
  layout with the same name is replaced and becomes the active layout.
- **Workspaces: Load workspace layout** (`workspaces:load`) restores the active
  layout.
- **Workspaces: Manage workspace layouts** (`workspaces:open-modal`, also
  `workspaces:save-and-load`) opens **Workspace layouts**, listing every saved
  layout with **Load** and **Delete** buttons and a **Save current layout…**
  button.

## Reloading without saving

**Reload app without saving** (`app:reload`) rereads the vault, settings,
hotkeys, theme, and plugins from disk and drops unsaved edits. The open tabs,
split panes, floating windows, modes, sidebar state, and search query stay as
they are; caret positions and undo history reset. Window zoom stays at its
current level.
