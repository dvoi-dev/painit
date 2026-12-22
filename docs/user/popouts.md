# Popout windows

A popout opens the active note in its own editable window beside the main
workspace. Run **Open current tab in new window** (`workspace:open-in-new-window`)
from the command palette while a note is active.

Markdown notes open in a full [workspace window](windows.md) with its own tab
strip and split panes, so notes can be opened, moved, and split there. The
single-note popout described below remains the fallback for non-Markdown views.

## Editing and saving

The popout is a single-note editor with the same Live Preview, indentation,
Vim, auto-pair, and font settings as the main editor. Its edits go straight
into the shared workspace draft:

- the main tab shows the same unsaved state and updated text;
- pending edits autosave two seconds after typing stops, and also flush when
  the popout loses focus or closes, when the vault switches, and when the
  main window closes;
- `Mod+S` or the **Save** button saves the note through the workspace's normal
  conflict check, so an external change raises the same conflict prompt in the
  main window;
- external reloads, conflict resolutions, renames, and deletes update or close
  the popout;
- theme and editor setting changes apply to open popouts immediately.

The header shows the note title and an **Unsaved** marker, the window title
adds `(unsaved)` while edits are pending, the **Always on top** toggle keeps
the window above the others, and the footer shows the popout's status. The
fallback popout follows the vault window zoom.

## Closing

Close a popout with its `×` button or `Mod+W`. Closing a clean popout closes
the window immediately, and closing a popout with pending edits saves them and
closes without asking. If saving cannot complete because of a conflict or
write error, the popout asks **Save**, **Discard**, or **Cancel**; `Esc`
cancels the prompt and returns to the editor. `Esc` does not close the window
while editing, so it still works for Vim mode.

Pressing **Discard** reverts the shared draft, including the copy shown in the
main tab. Closing the main window or switching vaults flushes pending edits and
closes every popout.
