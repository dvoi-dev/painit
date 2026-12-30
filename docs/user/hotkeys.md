# Keyboard shortcuts

painit has two key layers:

1. **Text editing and navigation keys** the desktop shell binds directly, such
   as copy, paste, caret movement, and moving through file-tree rows and
   overlays. These stay fixed.
2. The **Obsidian-compatible command catalog** in `painit-core::commands`,
   whose default bindings cover the workspace shortcuts as well as editing and
   view commands. Every named command and its effective binding appears in
   Settings → Hotkeys, where it can be rebound, extended, unbound, or reset.

`Mod` means `Ctrl` on Linux and Windows and `Cmd` on macOS. `Ctrl` in a
binding below is the physical Ctrl key on every platform.

## Editing

These text-editing keys are fixed.

| Key | Action |
| --- | --- |
| `Mod+Z` | Undo |
| `Mod+Shift+Z`, `Mod+Y` | Redo |
| `Mod+A` | Select all |
| `Mod+C`, `Mod+X`, `Mod+V` | Copy, cut, paste |
| `Backspace`, `Delete` | Delete backwards or forwards |
| `Ctrl+Backspace`, `Ctrl+Delete` | Delete the word backwards or forwards (`Option+Backspace`/`Option+Delete` on macOS; `Cmd+Backspace` deletes to the line start) |
| `Arrow` keys, `Shift+Arrow` | Move or extend the selection; moving without `Shift` collapses a selection to the edge it points at |
| `Ctrl+Left`, `Ctrl+Right` | Move by whole word, or collapse to the selection's edge; add `Shift` to select word by word (`Option+Left`/`Option+Right` on macOS) |
| `Ctrl+Up`, `Ctrl+Down` | Jump to the start or end of the paragraph, then to the previous or next paragraph across blank lines; add `Shift` to select |
| `Home`, `End`, `Shift+Home`, `Shift+End` | Line start or end, or select to it; on macOS `Cmd+Left`/`Cmd+Right` and `Shift+Cmd+Left`/`Shift+Cmd+Right` also |
| `Ctrl+Home`, `Ctrl+End` | Start or end of the note; add `Shift` to select to it; on macOS `Cmd+Up`/`Cmd+Down` and `Shift+Cmd+Up`/`Shift+Cmd+Down` also |
| `PageUp`, `PageDown`, `Shift+PageUp`, `Shift+PageDown` | Move or select one screen up or down |
| `Enter` | New line, continuing a list or quote |
| `Tab`, `Shift+Tab` | Indent or outdent; `Tab` also expands a snippet trigger at the caret |
| `Esc` | Close an overlay, or leave Vim insert mode |

Physical `Ctrl` works on every platform. On macOS, `Option` is the word
modifier for the arrow keys and `Delete`/`Backspace`, while `Cmd` jumps to line
and document boundaries.

The suggestion popover takes `Enter` to accept, `Tab` to accept and stay in
the suggestion, `Shift+Enter` to keep what was typed, and `Up`/`Down` to move.
The `/` slash-command menu uses the same `Up`/`Down` and `Enter`/`Tab` keys,
and `Escape` closes it.
With Vim mode on, normal-mode keys are handled by the Vim state machine; see
[Editing notes](editing.md).

## Keyboard focus

These keys move focus and activate controls; see [Accessibility](accessibility.md).

| Key | Action |
| --- | --- |
| `Tab`, `Shift+Tab` | Outside the editor, move focus to the next or previous control |
| `F6`, `Shift+F6` | Move focus to the next or previous workspace region, including the editor |
| `Enter`, `Space` | Activate the focused button, tab, menu item, or toggle |

## Workspace

These are the default bindings of catalog commands, so you can change them in
Settings → Hotkeys or in `hotkeys.json`.

| Key | Action |
| --- | --- |
| `Mod+P` | Command palette |
| `Mod+K` | Quick switcher; inserts a link while the note editor is focused |
| `Mod+O` | Quick switcher |
| `Mod+N` | New note |
| `Mod+S` | Save current file |
| `Mod+E` | Toggle Reading view |
| `Mod+F` | Find in note |
| `Mod+H` | Find and replace in note |
| `Mod+,` | Open Settings |
| `Mod+W` | Close current tab |
| `Mod+Shift+O` | Open another vault |
| `Mod+Shift+P` | Open the plugin manager |
| `Ctrl+Alt+F` | Toggle focus mode |
| `Ctrl+Alt+T` | Toggle typewriter mode |
| `Mod+B` | Toggle left sidebar |
| `Ctrl+Alt+B` | Toggle right sidebar |
| `Ctrl+\` | Split right |
| `Ctrl+Shift+\` | Split down |
| `Ctrl+Tab`, `Ctrl+PageDown` | Next tab |
| `Ctrl+Shift+Tab`, `Ctrl+PageUp` | Previous tab |
| `F2` | Rename the active file |
| `Mod+G` | Open graph view |
| `Mod+1` … `Mod+8` | Go to tab 1 … 8 in the focused pane |
| `Mod+9` | Go to the last active tab |
| `F1` | Open Help |
| `Esc` | Close the active overlay |

## Workspace windows

These keys act inside a secondary workspace window. See
[Workspace windows](windows.md) for moving tabs between windows.

| Key | Action |
| --- | --- |
| `Mod+O`, `Mod+K`, `Mod+T` | Open the note picker for this window |
| `Mod+S` | Save the active note |
| `Mod+E` | Toggle Reading view |
| `Ctrl+\`, `Ctrl+Shift+\` | Split right or split down |
| `Ctrl+Tab`, `Ctrl+Shift+Tab` | Next or previous tab |
| `Mod+W` | Close the active tab |
| `Mod+Shift+W` | Close the window |

## Sidebar, settings, and dialogs

| Context | Key | Action |
| --- | --- | --- |
| File tree | `Up`, `Down` | Move between files |
| File tree | `Enter` | Open the selected file |
| Tags panel | `Up`, `Down` | Move between tags |
| Tags panel | `Enter` | Search notes with the selected tag |
| Backlinks pane | `Up`, `Down` | Move between groups, notes, and mentions |
| Backlinks pane | `Enter` | Open the selected note, or fold the selected group |
| Settings | `Up`, `Down` | Move between settings |
| Settings | `Enter` | On the **Community plugins** page, toggle the selected plugin |
| Palette | `Up`, `Down` | Move between rows |
| Tab switcher | `Up`, `Down` | Move between open tabs |
| Tab switcher | `Enter` | Switch to the selected tab |
| Conflict notice | `Mod+1` | Reload the file from disk |
| Conflict notice | `Mod+2` | Keep the local version |
| Conflict notice | `Mod+3` | Save a copy |

## Command defaults

These bindings come from `painit_core::commands::default_hotkeys()` and apply
when the desktop shell registers the action:

| Key | Command |
| --- | --- |
| `Mod+P` | `command-palette:open` |
| `Mod+O` | `switcher:open` |
| `Mod+K` | `switcher:open` |
| `Mod+G` | `graph:open` |
| `Mod+Shift+F` | `global-search:open` |
| `Mod+N` | `file-explorer:new-file` |
| `Mod+S` | `editor:save-file` |
| `Mod+F` | `editor:open-search` |
| `Mod+H` | `editor:open-search-replace` |
| `Mod+E` | `markdown:toggle-preview` |
| `Mod+W` | `workspace:close` |
| `Mod+Shift+W` | `workspace:close-window` (workspace windows) |
| `Mod+,` | `app:open-settings` |
| `Mod+B` | `app:toggle-left-sidebar` |
| `Ctrl+Alt+B` | `app:toggle-right-sidebar` |
| `Ctrl+\` | `workspace:split-vertical` |
| `Ctrl+Shift+\` | `workspace:split-horizontal` |
| `Mod+Shift+O` | `app:open-vault` |
| `Mod+Shift+P` | `painit:toggle-plugins` |
| `Ctrl+Alt+F` | `painit:toggle-focus-mode` |
| `Ctrl+Alt+T` | `painit:toggle-typewriter-mode` |
| `F2` | `workspace:edit-file-title` |
| `Ctrl+Tab`, `Ctrl+PageDown` | `workspace:next-tab` |
| `Ctrl+Shift+Tab`, `Ctrl+PageUp` | `workspace:previous-tab` |
| `Mod+1` … `Mod+8` | `workspace:goto-tab-1` … `workspace:goto-tab-8` |
| `Mod+9` | `workspace:goto-last-tab` |
| `F1` | `app:open-help` |

Formatting, paragraph, insertion, and pipe-table catalog commands are wired to
the palette and bind in the `Editor` context with their Obsidian defaults
(`Mod+B` bold, `Mod+I` italic, `Mod+K` link, `Mod+/` comment, `Mod+L` checklist, and so on)
while the note editor is focused. The catalog still contains commands painit
has not wired to the desktop shell yet, such as mobile and sync actions. The
palette lists only commands whose action exists.

## Customizing in Settings

Open **Settings → Hotkeys**. Each named command shows its effective bindings
and the controls to change them:

- **Edit** waits for a keystroke combination and replaces the command's
  bindings with it.
- **Add** waits for a combination and adds it next to the existing bindings,
  so one command can have several combinations.
- **×** on a binding chip removes just that combination. When the remaining
  bindings match the defaults, the command's override disappears.
- **Reset** appears on commands that have an override and removes it, restoring
  the defaults.
- **Reset all** appears above the list once any command is customized and
  clears every override, restoring all defaults at once.

While recording, press `Esc` to cancel, or `Backspace`/`Delete` to unbind the
command. Keys are captured before any command binding runs, so pressing an
existing shortcut while editing does not also trigger its command. A key GPUI
cannot name is rejected with a status message and recording continues. A
binding needs `Ctrl`, `Alt`, or `Meta` unless it is a function key such as
`F2`; bare letters and `Shift`-only combinations are rejected so recording
cannot shadow ordinary typing in the editor.

Two commands can share a combination. When you record one that another command
already uses, the status message names that command. While the note editor is
focused, its own commands win; otherwise the one listed last does.

The new binding is saved immediately to `hotkeys.json` and applied to
open windows without restarting.

## Overriding a binding in the file

Edit `hotkeys.json`. The file maps a command id to a list of bindings:

```json
{
  "editor:save-file": [{ "modifiers": ["Mod"], "key": "S" }],
  "workspace:next-tab": [{ "modifiers": ["Alt"], "key": "J" }],
  "editor:toggle-bold": []
}
```

- `modifiers` may contain `Mod`, `Ctrl`, `Meta`, `Shift`, and `Alt`.
- `key` is a `KeyboardEvent.key` name such as `P`, `Enter`, `F2`, or
  `ArrowLeft`.
- An empty list unbinds the command.
- The file is written in the order entries were added; deleting an override
  restores the default binding the next time painit loads.

The Settings → Hotkeys tab reads the same registry, so it shows both catalog
defaults and your overrides. Workspace shortcuts are defaults of their commands
rather than separate shell bindings, so an override replaces the old default:
rebinding `editor:save-file` to `Mod+J` stops `Mod+S` from saving. If a fixed
text-editing key uses the same combination, the command binding loaded after
the fixed keys wins in the context shown.
