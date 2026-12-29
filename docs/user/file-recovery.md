# File recovery

File recovery keeps local history snapshots of Markdown notes and canvases so
you can restore earlier content after an accidental edit. The snapshots live
inside the vault under `.painit/recovery/`.

## When snapshots are taken

painit snapshots a note before saving it, before closing a tab with unsaved
changes, and when a window flush saves dirty notes. Canvases are snapshotted
before a save and before a conflict overwrite replaces the file on disk. The
snapshot holds the text the save is about to overwrite; the new text is in the
note itself. **Replace all** snapshots every note it changes. Otherwise a
snapshot is written only when the configured interval has elapsed since the
latest snapshot of that file. Snapshots older than the configured history
length are pruned automatically.

Local CLI and MCP writes (`append`, `update`, `property set`, and `property
remove`, when enabled for the vault) always snapshot the earlier text first,
regardless of the snapshot interval.

Only Markdown notes and canvases have local history.

## Settings

Open `Mod+,` and choose **File recovery** in Settings. The tab has two
controls:

- **Snapshot interval** – the minimum minutes between two snapshots of the
  same file, from 1 to 120 (default 5).
- **History length** – the days a snapshot is kept, from 1 to 365 (default 7).

The values are stored in `file-recovery.json` as `intervalMinutes` and
`keepDays`; unknown keys in the file are preserved. The **File recovery** core
plugin can be turned off in **Settings → Core plugins**.

## Opening local history

Open the note or canvas you want to recover, open the command palette
(`Mod+P`), and run **File recovery: Open local history**
(`file-recovery:open`). The dialog shows:

- the file's snapshots, newest first, with the time each was taken;
- a line diff between the selected snapshot and the current file, with
  removed lines in red, added lines in green, and unchanged context lines;
- **Restore** to put the snapshot's content into the editor or canvas (it
  becomes an unsaved change, so save it to keep the restored version);
- **Delete snapshot** to remove the selected snapshot from the history;
- **Clear all history** to remove local history for every file in the vault;
- **Close** to return to the note.

If the selected snapshot matches the current file, the diff says **No changes
from the current file**. If the file has no snapshots yet, the list says so.
Removing the `.painit/recovery/` folder also clears the local history for the
vault.
