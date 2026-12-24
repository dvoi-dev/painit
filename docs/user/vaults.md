# Vaults, diagnostics, and encryption

This page covers switching between vaults, checking vault health, and locking
notes with client-side encryption.

## Switching vaults

The welcome screen and the vault switcher show:

- the path input for opening or creating a vault folder;
- **Recent vaults**, ending with the most recently opened vault at the top;
- **Browse…**, which opens the native folder picker;
- **Plugins** for the plugin manager.

Open the vault switcher from the vault name in the sidebar footer, from the
Command Palette with **Manage vaults**, or with `Mod+Shift+O`.

On a normal startup with no vault argument, painit reopens the last vault
automatically. On a first run, or after the remembered folder was removed,
it shows the welcome screen instead. Explicit arguments such as `painit
/path/to/vault` always win over the remembered vault.

The recent list is stored in `recent-vaults.json` in the application
configuration directory (`~/.config/painit/` on Linux), never inside a vault,
so opening vaults does not add local-state files to Git. Missing folders are
dropped automatically.

## Links to other folders

painit does not follow symbolic links to folders. A folder inside the vault is
listed where it really is, and a link to a folder outside the vault is left out,
so files elsewhere on your computer are never read or changed by accident.

## Vault diagnostics

Run **Vault: Run diagnostics** (`painit:vault-diagnostics`) from the Command
Palette to scan the vault and open the **Vault health** report. The report
groups four kinds of findings:

| Finding | Meaning |
| --- | --- |
| Broken link | A `[[wikilink]]` or embed resolves to no note or attachment |
| Orphan note | A note has no incoming links from other notes |
| Unused attachment | A non-Markdown file is not referenced by any note, HTML tag, reference-style link, `.canvas`, or `.base` file |
| Invalid frontmatter | YAML frontmatter is malformed or has no closing `---` |

The summary line shows the count for each kind. Click a note finding to open
the affected note directly. Attachment usage includes Markdown links and
embeds, wikilinks, HTML `src`/`href` attributes, reference-style link
definitions, and references stored in `.canvas` and `.base` files. Encrypted
`.md.age` files are ignored by the unused-attachment check, and locked notes
never appear in the index.

## Client-side encryption

painit can encrypt individual notes or whole folders with the
[age](https://age-encryption.org/) v1 format so the rest of the vault can be
committed to Git safely.

### Lock a note or folder

1. Open a note and run **Vault: Encrypt current note**, or run **Vault:
   Encrypt folder...** and enter a vault-relative folder path (leave it empty
   for the entire vault).
2. Unsaved changes are saved first (for a note) or must be saved or closed (for
   a folder).
3. The note is converted to a standard age file with the `.age` suffix, for
   example `Notes/Secret.md` becomes `Notes/Secret.md.age`, and the plaintext
   file is removed.

Only ciphertext stays in the vault. Locked notes are not indexed, so they are
ignored by search, backlinks, the file tree, and diagnostics. Encrypting a note
also clears that note's local recovery snapshots under `.painit/recovery/`.
If you renamed the note outside painit earlier, snapshots under its old name
stay in plain text until their history length has passed.
Folder and whole-vault encryption also encrypts plaintext Markdown notes kept
under `<vault>/.trash` (for `trashOption: local`), scoped to the selected
folder, so deleted notes do not leak through Git sync as plaintext. **Decrypt
all** restores those trash entries too.

### Unlock notes

Run **Vault: Show encrypted files** (`painit:show-encrypted`) to list every
`*.md.age` file, including locked local-trash entries. Use **Decrypt** on a row
to restore that note, or **Decrypt all** to restore every locked note in the
vault. A successful decryption opens the restored note after the vault
re-indexes.

### Keys and interoperability

Each vault has one X25519 identity stored outside the vault in the application
configuration directory. A new key file is named after the vault path:

```text
~/.config/painit/vault-keys/<sha256-of-vault-path>.agekey
```

On Unix the key file is created with `0600` permissions. The identity is never
written into the vault, so copying or syncing the vault does not copy the key.
The vault only records the public key in `.painit/encryption-recipient`. painit
uses it to find the matching key after you rename or move the vault, so the key
file can keep its old name. On another computer, copy the key file into
`vault-keys/`. While the vault holds locked notes that no local key opens,
painit refuses to encrypt instead of creating a second key.

Because the files are standard age ciphertext, the `age` or `rage` command line
tools can decrypt a locked note with that identity:

```bash
age --decrypt --identity ~/.config/painit/vault-keys/<key>.agekey \
    Notes/Secret.md.age > Notes/Secret.md
```

Keep the key safe and backed up. Losing the configuration directory means the
locked notes cannot be recovered. Encryption protects files going forward:
earlier Git commits, backups, the OS trash, and unlocked working copies can
still contain plaintext from before the note was locked.
