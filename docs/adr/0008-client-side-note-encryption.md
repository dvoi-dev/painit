# ADR-0008: Client-Side Note Encryption

- **Status:** Accepted
- **Date:** 2026-12-17
- **Deciders:** `@dvoi-dev`
- **Related:** [Roadmap](../roadmap.md), [Architecture overview](../architecture/overview.md)

## Context

Users want to keep parts of a Markdown vault in Git (or any file sync) without
publishing selected notes. Obsidian has no built-in per-note or per-folder
encryption, so painit needs a format that:

- leaves only ciphertext on disk for locked notes;
- keeps locked files out of search, backlinks, diagnostics, and other readers;
- does not require a custom protocol or proprietary binary;
- works with plain files so Git can still diff, merge, and sync the directory.

The rest of the vault remains plain Markdown and is unaffected.

## Decision Drivers

- Pure-Rust implementation, MIT/Apache-2.0 compatible, no system dependencies.
- Standard on-disk ciphertext that the user can decrypt with independent tools.
- No secret key material inside the vault, because the vault is what gets synced.
- Crash-safe conversion: a crash must never leave a half-written note.
- Headless testability and small, replaceable platform boundary.

## Considered Options

1. **age v1 with X25519 identities, per-note `.md.age` sidecar files, key in
   the OS configuration directory** (chosen).
2. **Passphrase-based age (scrypt) encryption on every open/save.** Works with
   no key file, but prompts on every operation and makes batch folder operations
   expensive and awkward.
3. **git-crypt / repository-wide filter.** Encrypts transparently on checkout,
   but requires Git configuration outside painit, cannot target individual notes
   in an uncommitted working tree cleanly, and leaks plaintext in the working
   directory while the repository is unlocked.
4. **Custom envelope format with OS keyring.** Adds platform keyring
   dependencies and a non-standard format that other tools cannot read.

## Decision

- Encryption and decryption live in `painit-platform::encryption`, keeping
  `painit-core` free of filesystem and key-storage concerns. The `age` crate
  provides the v1 file format and X25519 identities.
- A plaintext note `P.md` is replaced atomically by `P.md.age` when encrypted,
  and decrypted back to `P.md` when unlocked. The ciphertext is a standard age
  file (`age-encryption.org/v1`), decryptable by `age`/`rage` with the vault
  identity.
- Each vault has one X25519 identity stored under `<config_dir>/vault-keys/`
  with mode `0600` on Unix. A new key is named
  `<sha256(canonical vault root)>.agekey`, and an existing key file is never
  overwritten. The secret key never enters the vault or Git.
- The vault records the public recipient in `.painit/encryption-recipient`, so
  the matching key is found after the vault is renamed, moved, or synced
  together with the key. A vault without this file is matched by its encrypted
  notes. painit creates no new key while the vault holds encrypted notes and no
  local key matches.
- Locked files are non-Markdown attachments to the existing scanner, so they
  are naturally excluded from notes, search, backlinks, and diagnostics. The
  diagnostics check also ignores `.md.age` when reporting unused attachments.
- Encrypting a note clears its local file-recovery snapshots under
  `.painit/recovery/`, because those snapshots contain plaintext.
- Folder and whole-vault encryption also encrypts plaintext Markdown notes in
  `<vault>/.trash`, scoped to the chosen folder (including numbered trash
  folders). Notes deleted with `trashOption: local` live inside the vault, so
  skipping `.trash` would let plaintext reach Git after a lock operation.
- The desktop backend exposes list/encrypt/decrypt operations for notes and
  folders; the UI offers commands and an encrypted-files overlay. Hotkeys can
  bind the new commands like any other catalog command.

## Consequences

### Positive

- Vaults remain ordinary file trees; only locked notes change extension.
- Users can decrypt with standard `age` tooling if painit is unavailable.
- Operations are local, offline, and testable without a display server.
- Batch folder encryption walks ordinary directories while skipping internal
  folders such as `.git` and `.painit`, and traverses `.trash` separately so
  local-trash plaintext is covered without treating trash as notes.

### Negative / Trade-offs

- Losing the configuration directory's key makes encrypted notes unrecoverable.
  There is no passphrase recovery path in this iteration.
- X25519 identities are classic age keys; the `age` crate marks them deprecated
  in favour of post-quantum keys. This choice is kept for CLI interoperability,
  and can be revisited when `age`/`rage` tooling and the desktop agree on a
  post-quantum identity format.
- Existing Git history, backups, OS trash, and unlocked working copies can still
  contain plaintext from before encryption; the feature protects files going
  forward, not past commits.
- Files remain in clear text while unlocked, so encryption is a lock step rather
  than a transparent always-on filesystem layer.

### Follow-Up Actions

- [ ] Consider an export/import flow for the vault key and optional recovery
      codes.
- [ ] Consider encrypting attachments/folders as a unit and hiding them from the
      attachment list entirely.
