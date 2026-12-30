# Accessibility

painit exposes its controls to screen readers through [AccessKit], which
connects to the platform accessibility APIs (AT-SPI on Linux, UI Automation on
Windows, and macOS accessibility). Controls also work without a pointer.

## Screen readers

The workspace is described as an accessibility tree with roles, names, and
state:

- **Application and regions.** The window root is an **Application** named
  `painit`. The left and right sidebars, the editor area, the reading view,
  and the status bar are separate regions with names.
- **Buttons.** Icon-only buttons in the activity rail, sidebar headers,
  explorer strip, tab bar, dialogs, context menus, and settings have names
  such as **Quick switcher**, **New note**, **Collapse left sidebar**, and
  **Open settings**. Toggle buttons report their pressed state, and sidebar
  toggles report whether the sidebar is expanded.
- **Sidebar tabs and open tabs.** Both tab strips are **TabList** nodes with
  **Tab** children that report the selected tab. An open tab's name includes
  `unsaved changes` while the note has unsaved edits.
- **The file tree.** The Files pane is a **Tree** named **Files**; each row is
  a **TreeItem** with its name, nesting level, position in the list, selected
  state, and expanded state for folders. The selected row is reported as the
  active descendant.
- **Text inputs.** The note editor, search and filter fields, palette input,
  dialog fields, and plugin inputs are **TextInput** or
  **MultilineTextInput** nodes with a name, placeholder, and current value.
  The note editor's value updates as you type.
- **Command palette, dialogs, and menus.** Modal cards are **Dialog** nodes
  with the dialog title as their name. Palette rows are **ListBoxOption**
  nodes inside a **ListBox**, and context-menu rows are **MenuItem** nodes.
- **Settings.** Settings tabs are **Tab** nodes, toggle switches are
  **Switch** nodes reporting their on/off state, choice buttons are
  **RadioButton** nodes, and action buttons are **Button** nodes.

## Keyboard focus

- **`Tab`** moves focus to the next control, and **`Shift+Tab`** moves to the
  previous one. In the note editor, `Tab` and `Shift+Tab` keep their editing
  meaning (indent and outdent).
- **`F6`** moves focus to the next workspace region (left sidebar, note area,
  right sidebar), and **`Shift+F6`** moves to the previous one. This is the
  keyboard way into and out of the note editor.
- **`Enter`** or **`Space`** activates the focused button, tab, menu item, or
  toggle.
- While a dialog, palette, settings card, menu, or other overlay is open,
  background chrome leaves the `Tab` order so focus stays inside the overlay.
- Keyboard-focused controls draw an accent focus ring. The ring appears only
  for keyboard navigation, not after a pointer click.

The list rows keep their own keys: `Up`/`Down` and `Enter` in the file tree,
tags panel, and backlinks pane; `Up`/`Down` in the palette and tab switcher;
and `Up`/`Down` in Settings. See [Keyboard shortcuts](hotkeys.md).

[AccessKit]: https://accesskit.dev/
