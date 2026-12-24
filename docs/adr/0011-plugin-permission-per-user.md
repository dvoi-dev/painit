# ADR-0011: Plugin Permission Belongs to the User, Not the Vault

- **Status:** Accepted
- **Date:** 2026-12-23
- **Deciders:** `@dvoi-dev`
- **Related:** [ADR-0003](0003-plugin-architecture-and-runtime.md)

## Context

[ADR-0003](0003-plugin-architecture-and-runtime.md) requires that a plugin gets only capabilities the user approved. The [user guide](../user/plugins.md#the-manifest) says that a Wasm plugin's capabilities are granted "only when you enable it".

The code did not hold to that. A vault can carry its own plugins in `.painit/plugins/` and its own list of enabled plugins in `.painit/community-plugins.json`. When a vault opened, `DesktopBackend` loaded and started every Wasm plugin on that list and granted the capabilities its own manifest asked for. Someone who opened a vault from a download, a shared folder, or a cloned repository therefore ran its plugins without being asked.

At the time, plugins run in the `wasmtime` sandbox, and their vault calls reach an in-memory map instead of the real notes. This decision had to be made before those calls reached real files. The permission model in this ADR is what gates real vault access today.

## Decision Drivers

- Opening a folder must not run code the user never agreed to.
- A plugin that changes, or asks for more, must not keep an old permission.
- Synced vaults should stay convenient: a second computer asks once, not every time.
- Few questions, because people stop reading prompts that come often.

## Considered Options

1. **Option A — Keep the vault's list as the permission**
2. **Option B — Ask once per vault whether to trust it**
3. **Option C — Remember permission per plugin, outside the vault**

## Decision

**Option C**, accepted by the owner.

- painit keeps the permissions in the user's data directory, never in a vault.
- A permission names the plugin id, a SHA-256 digest of its manifest and entry file, and the granted capabilities.
- A Wasm plugin starts only when the vault's list enables it **and** a permission matches. If the files or the requested capabilities changed, it no longer matches.
- Enabling a plugin in **Settings → Community plugins** shows its capabilities and records the permission.
- When a vault opens with enabled plugins that have no permission, they stay off. The settings page offers to allow them or turn them off, and the status bar says how many there are. No dialog opens by itself.
- `community-plugins.json` keeps its format and meaning: what this vault wants, not what this computer allows.
- Declarative plugins run no code and are not affected.

## Rationale

### Pros and Cons of Considered Options

#### Option A — Keep the vault's list as the permission
- **Pros:** No work; a synced vault behaves the same everywhere.
- **Cons:** The vault approves itself, which contradicts ADR-0003 and the user guide.

#### Option B — Ask once per vault whether to trust it
- **Pros:** One simple question; Obsidian's restricted mode works this way.
- **Cons:** A trusted shared vault can later gain or change plugins without another question.

#### Option C — Remember permission per plugin, outside the vault
- **Pros:** Covers new and changed plugins; the same plugin in two vaults is approved once.
- **Cons:** Every plugin update needs a new approval; one more file to keep.

## Consequences

### Positive
- Opening an unknown vault no longer runs its Wasm plugins.
- The user guide becomes true.

### Negative / Trade-offs
- After the update, Wasm plugins that were enabled before stay off until each is allowed once.

### Follow-Up Actions
- [x] Implement the permission store in `painit-platform` and the check in `painit-app`.
- [x] Show capabilities and the waiting state in the plugin settings.
- [x] Test that a vault's own list cannot start a plugin, and that a changed plugin needs a new permission.
- [x] Update [docs/user/plugins.md](../user/plugins.md).
