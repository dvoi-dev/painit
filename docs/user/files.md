# The Files pane

The **Files** pane shows the vault as a folder tree: folders first, then the
notes and vault files inside each folder. Hidden paths, such as `.git` and
`.painit` or `.obsidian`, are not listed.

## Creating files and folders

The strip above the tree has buttons for a new note, a new folder, **Collapse
all folders**, **Expand all folders**, and **Auto reveal**. Right-clicking a
folder opens the same creation actions for that folder, plus **New canvas** and
**New base**; right-clicking the empty space below the tree opens them at the
vault root.

**New folder** creates `Untitled` immediately (or `Untitled 1`, `Untitled 2`,
and so on when that name is taken) and opens an inline rename box with the name
selected. Press `Enter` to keep the name or `Escape` to cancel. New canvas and
base files use the same `Untitled` numbering with `.canvas` and `.base`.

Folder and file names follow Obsidian's rules: the characters
`* " \ / < > : | ?` are rejected, as are control characters, names ending in
a dot or space, and Windows reserved device names such as `CON` or `NUL`.
Invalid names show an error instead of creating or renaming the file. A rename
cannot add `#`, `^`, `[`, or `]`, because links could not reach such a note.

Renaming or moving a note updates the wikilinks and Markdown links that lead to
it, and its own relative links when it changes folder. Renaming a folder updates
the links that name that folder. The rename stops before it changes anything
when one of those notes has unsaved edits or changed on disk. With **Always
update links** off, a rename changes no links.

**Show unsupported files** adds files painit cannot display to the file tree. A
click opens them in the system's default app.

## Sorting and revealing

Right-click the empty area of the tree and choose **Sort order** to pick one of
six orders:

- **File name (A to Z)** and **File name (Z to A)**
- **Modified time (new to old)** and **Modified time (old to new)**
- **Created time (new to old)** and **Created time (old to new)**

Folders stay in natural name order, and numbered names sort by numeric value
(`Note 2` before `Note 10`).

**Auto reveal** is on by default. Opening or activating a file expands its
folders and scrolls it into view. Toggle it from the crosshair button in the
explorer strip, from the vault's right-click menu, or run **Files: Reveal
current file in navigation** (`file-explorer:reveal-active-file`) to reveal the
active file once.

**Expand all folders** and **Collapse all folders** are separate buttons and
menu items. They apply to every folder in the tree, including empty folders
created in the current session.

## File and folder actions

Right-click a note, a folder, or a tab for its context menu:

- **Copy path ›** opens a submenu with **Obsidian URL**
  (`obsidian://open?vault=...&file=...`), **Vault path** (the path relative to
  the vault folder), and **System path** (the absolute path on disk).
- **Open in default app** (`open-with-default-app:open`) opens the file with
  the operating system's default application.
- **Show in system explorer** (`open-with-default-app:show`) reveals the file
  or folder in the system file manager.
- **Search in folder** opens the Search pane scoped to that folder and its
  subfolders; the active scope appears as an `in: folder` chip that can be
  cleared.

The same copy and open actions are available for the active file from the
Command Palette as **Copy current file path from vault folder**
(`workspace:copy-path`), **Copy current file path from system root**
(`workspace:copy-full-path`), **Copy Obsidian URL for current file**
(`workspace:copy-url`), **Open in default app**
(`open-with-default-app:open`), and **Show in system explorer**
(`open-with-default-app:show`). **Canvas: Create new canvas**
(`canvas:new-file`) and **Bases: Create new base** (`bases:new-file`) create
the file at the vault root.
