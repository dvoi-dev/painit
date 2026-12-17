# Popout windows

A popout opens the active note in its own editable window beside the main
workspace. Run **Open current tab in new window** (`workspace:open-in-new-window`)
from the command palette while a note is active. A note has at most one
popout; running the command again raises the existing window.

For a full second workspace with tabs and split panes, see
[Workspace windows](windows.md).

## Editing and saving

The popout is a single-note editor with the same Live Preview, indentation,
Vim, auto-pair, and font settings as the main editor. Its edits go straight
into the shared workspace draft:

- the main tab shows the same unsaved state and updated text;
- `Mod+S` or the **Save** button saves the note through the workspace's normal
  conflict check, so an external change raises the same conflict prompt in the
  main window;
- external reloads, conflict resolutions, renames, and deletes update or close
  the popout;
- theme and editor setting changes apply to open popouts immediately.

The header shows the note title and an **Unsaved** marker, the window title
adds `(unsaved)` while edits are pending, and the footer shows the popout's
status.

## Closing

Close a popout with its `×` button or `Mod+W`. Closing a clean popout closes
the window immediately. With unsaved changes, the popout asks **Save**,
**Discard**, or **Cancel**; `Esc` cancels the prompt and returns to the
editor. `Esc` does not close the window while editing, so it still works for
Vim mode.

Pressing **Discard** reverts the shared draft, including the copy shown in the
main tab. Closing the main window or switching vaults closes every popout; the
main window's unsaved-changes prompt covers popout edits first.
