# Keyboard shortcuts

painit distinguishes two layers:

1. The **built-in keys** the desktop shell binds directly. These are listed
   first and always work in the context shown.
2. The **Obsidian-compatible command catalog** in `painit-core::commands`,
   whose default bindings are applied when painit implements the matching
   action. The Settings → Hotkeys tab lists every named command and its
   effective binding.

`Mod` means `Ctrl` on Linux and Windows and `Cmd` on macOS. `Ctrl` in a
binding below is the physical Ctrl key on every platform.

## Editing

| Key | Action |
| --- | --- |
| `Mod+Z` | Undo |
| `Mod+Shift+Z`, `Mod+Y` | Redo |
| `Mod+A` | Select all |
| `Mod+C`, `Mod+X`, `Mod+V` | Copy, cut, paste |
| `Backspace`, `Delete` | Delete backwards or forwards |
| `Mod+Backspace`, `Mod+Delete` | Delete the word backwards or forwards |
| `Arrow` keys, `Shift+Arrow` | Move or extend the selection; moving without `Shift` collapses a selection to the edge it points at |
| `Mod+Left`, `Mod+Right` | Move by whole word, or collapse to the selection's edge; add `Shift` to select word by word |
| `Mod+Up`, `Mod+Down` | Jump to the start or end of the paragraph, then to the previous or next paragraph across blank lines; add `Shift` to select |
| `Home`, `End`, `Shift+Home`, `Shift+End` | Line start or end, or select to it |
| `Mod+Home`, `Mod+End` | Start or end of the note; add `Shift` to select to it |
| `PageUp`, `PageDown`, `Shift+PageUp`, `Shift+PageDown` | Move or select one screen up or down |
| `Enter` | New line, continuing a list or quote |
| `Tab`, `Shift+Tab` | Indent or outdent |
| `Esc` | Close an overlay, or leave Vim insert mode |

On macOS, physical `Ctrl` also accepts the word, paragraph, document, and
deletion bindings above, in addition to `Cmd`, and `Option` with the arrow
keys or `Backspace`/`Delete` moves and deletes by word.

The suggestion popover takes `Enter` to accept, `Tab` to accept and stay in
the suggestion, `Shift+Enter` to keep what was typed, and `Up`/`Down` to move.
The `/` slash-command menu uses the same `Up`/`Down` and `Enter`/`Tab` keys,
and `Escape` closes it.
With Vim mode on, normal-mode keys are handled by the Vim state machine; see
[Editing notes](editing.md).

## Workspace

| Key | Action |
| --- | --- |
| `Mod+P` | Command palette |
| `Mod+K` | Quick switcher |
| `Mod+O` | Quick switcher, when the catalog binding is active |
| `Mod+N` | New note |
| `Mod+S` | Save current file |
| `Mod+E` | Toggle Reading view |
| `Mod+F` | Find in note |
| `Mod+H` | Find and replace in note |
| `Mod+,` | Open Settings |
| `Mod+W` | Close current tab |
| `Mod+Shift+O` | Open another vault |
| `Mod+Shift+P` | Toggle the plugin manager |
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
| Settings | `Enter` | Toggle the selected plugin |
| Palette | `Up`, `Down` | Move between rows |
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
| `Mod+G` | `graph:open` |
| `Mod+N` | `file-explorer:new-file` |
| `Mod+S` | `editor:save-file` |
| `Mod+F` | `editor:open-search` |
| `Mod+H` | `editor:open-search-replace` |
| `Mod+E` | `markdown:toggle-preview` |
| `Mod+W` | `workspace:close` |
| `Mod+,` | `app:open-settings` |
| `F2` | `workspace:edit-file-title` |
| `Ctrl+Tab`, `Ctrl+PageDown` | `workspace:next-tab` |
| `Ctrl+Shift+Tab`, `Ctrl+PageUp` | `workspace:previous-tab` |

Formatting, paragraph, insertion, and pipe-table catalog commands are wired to
the palette and bind in the `Editor` context with their Obsidian defaults
(`Mod+B` bold, `Mod+I` italic, `Mod+/` comment, `Mod+L` checklist, and so on)
while the note editor is focused. The catalog still contains commands painit
has not wired to the desktop shell yet, such as mobile, sync, and export
actions. The palette lists only commands whose action exists.

## Overriding a binding

Edit `.painit/hotkeys.json`. The file maps a command id to a list of bindings:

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
defaults and your overrides. If a key is claimed by a built-in shell binding
and a command binding, the command binding loaded after the built-ins wins in
the workspace context.
