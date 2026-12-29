# Backup and export

painit can archive a vault into one ZIP file, restore a backup into a new
folder, and export the whole vault as static HTML pages. All three work from
the Command Palette and from the command line without a running window.

## Back up a vault

Run **Vault: Back up vault as ZIP...** (`painit:backup-vault`). The dialog
suggests a sibling of the vault folder named
`<vault>-backup-<date>-<time>.zip`; edit the path to store the archive
elsewhere.

The archive contains every regular file in the vault, including hidden
configuration such as `.painit/` or `.obsidian/`, and empty folders. `.git`
and `.trash` folders and symbolic links are left out. The archive must be
outside the vault folder, so a backup can never include an earlier archive.
It is written to a temporary file and moved into place when complete, so an
interrupted backup never replaces an existing archive.

Backups use plain ZIP32 without ZIP64: one file may be at most 1 GiB, the
archive at most 4 GiB, and at most 65,535 entries. Larger vaults are refused
with an error rather than truncated.

## Restore a backup

Run **Vault: Restore from backup...** (`painit:restore-backup`). The dialog
asks for the ZIP archive first, then for a folder to restore into. The target
folder must be missing or empty; painit never merges a restore into an
existing vault.

Every entry path in the archive is validated before writing: absolute paths,
backslashes, drive letters, and `.` or `..` segments are refused, and the
archive's checksums and sizes are verified. If a restore fails after creating
the target folder, the half-written folder is removed. Open the restored
folder from the vault switcher to use it.

The archive format is plain ZIP with stored or deflated entries, so other ZIP
tools can inspect a backup. Restoring uses the same strict checks whether the
archive came from painit or another tool.

## Export the whole vault to HTML

Run **Vault: Export whole vault to HTML...** (`painit:export-vault-html`) and
enter a folder that is missing or empty. painit writes:

- one HTML page per visible Markdown note, at the same path with an `.html`
  extension (`Notes/Plan.md` becomes `Notes/Plan.html`);
- an `index.html` page listing every note with links to its page (named
  `vault-index.html`, or `vault-index-2.html` and so on, when a note already
  maps to that name);
- copies of visible non-Markdown files, keeping their vault-relative paths so
  images and other embeds keep working.

Wikilinks and relative links between notes are rewritten to the exported
pages, preferring a note in the same folder when two notes share a name.
Links to attachments point at the copied files, and unresolved wikilinks stay
as plain text spans. Hidden folders such as `.painit`, `.obsidian`, `.git`,
and `.trash` are not exported, and locked `.md.age` notes are skipped.

The exported pages are self-contained: styles are embedded and no scripts are
written. Raw HTML script payloads and unsafe link schemes are removed, as in
the single-note **Export to HTML...** command.

## Command line

The same operations run offline from a terminal:

```bash
painit backup ~/backups/vault-2026-12-29.zip --vault ~/Vault
painit restore ~/backups/vault-2026-12-29.zip ~/Vault-restored
painit export-html ~/Vault-html --vault ~/Vault
```

`backup` and `export-html` take `--vault <folder>`; without it they use
`PAINIT_VAULT`, and otherwise the current folder. `restore` only needs the
archive and the new folder. Each command prints a one-line summary.
