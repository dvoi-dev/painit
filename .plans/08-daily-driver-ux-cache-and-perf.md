# Plan 08 — Daily-Driver UX Polish, Persistent Index Cache & Performance (`v0.1.0`)

- **Branch:** `feat/daily-driver-polish` (create from `main`)
- **Depends On:** Plan `07` (`docs/adr/0004-persistent-local-index-cache.md` must be **`Accepted`** first)
- **Parallel With:** Plan `09` (`feat/plugin-sdk-and-canvas-primitives`)
- **Target Release:** `v0.1.0`
- **Governing Docs:**
  - [AGENTS.md](../AGENTS.md)
  - [docs/specs/0001-core-note-app-and-plugin-platform.md](../docs/specs/0001-core-note-app-and-plugin-platform.md)
  - [docs/rules/engineering-standards.md](../docs/rules/engineering-standards.md)
  - [docs/rules/definition-of-done.md](../docs/rules/definition-of-done.md)

---

## Goal

Elevate the Phase 3 MVP to a smooth daily-driver release (`v0.1.0`): fast startup on 5,000–10,000+ note vaults via the accepted `ADR-0004` persistent cache, image/attachment rendering & import, editor ergonomics, built-in Dark/Light Tier-1 themes + keymaps, and targeted cleanup of `CLONE_DENSITY` hotspots.

---

## Owned Files (Scope Boundary)

Modify **only**:
- `crates/painit-core/src/**` (cache port/snapshot traits + borrow-first `CLONE_DENSITY` cleanup in `index.rs` & `conflict.rs`)
- `crates/painit-platform/src/**` (concrete `.painit/cache/` persistence adapter + attachment copy/import helpers)
- `crates/painit-plugin-host/src/wasm.rs` (only if addressing `CLONE_DENSITY` cleanup cleanly without changing WIT contracts)
- `crates/painit-ui/src/**` & `crates/painit-app/src/**` (image/attachment preview, editor auto-pairs/list-continuation/checkbox-toggle, HiDPI/IME polish, keyboard traversal for backlinks/tags)
- `assets/themes/**` or `crates/painit-ui` built-in Tier-1 theme/keymap defaults
- `tests/**` (cache recovery, attachment, and large-vault benchmark/smoke tests)
- [`CHANGELOG.md`](../CHANGELOG.md)

Do **NOT** modify `wit/painit-plugin.wit` or add 2D canvas primitives here (that belongs in Plan `09`).

---

## Step-by-Step Tasks

1. **Create branch:** `git checkout -b feat/daily-driver-polish` from up-to-date `main`.
2. **Implement `ADR-0004` Persistent Index Cache:**
   - Store disposable index state under `<vault>/.painit/cache/`, keyed by note paths and SHA-256 content digests (`ContentDigest`).
   - On vault open: load cached index off the UI thread, reconcile incrementally against disk scan, and rebuild automatically if cache schema version mismatches or cache file is corrupt/deleted (zero user errors, zero panics).
3. **Attachments & Image Support:**
   - Resolve `![[image.png]]` and standard Markdown `![](relative/path.png)` safely inside vault boundaries (rejecting path traversal `..`).
   - Support pasting/dropping images into a note (writing atomically into vault attachment folder) and rendering supported image formats cleanly in Live Preview.
4. **Editor Ergonomics & Linux Daily-Driver Polish:**
   - Smart list continuation (`- `, `1. `, `- [ ] `), click/shortcut checkbox toggling in Live Preview & editor, auto-closing brackets/quotes/backticks.
   - Full keyboard traversal for Backlinks and Tags panels (`Tab` / arrow focus + `Enter` to open target).
   - Ship polished built-in Dark & Light Tier-1 themes and clean default Linux/cross-platform keymap presets.
5. **Performance & `CLONE_DENSITY` Cleanup:**
   - Benchmark vault load/search on a generated 5,000-note synthetic test vault.
   - Reduce avoidable `.clone()` allocations flagged by `ohmyrust` `audit.mjs` in [`crates/painit-core/src/index.rs`](../crates/painit-core/src/index.rs), [`crates/painit-core/src/conflict.rs`](../crates/painit-core/src/conflict.rs), [`crates/painit-ui/src/session.rs`](../crates/painit-ui/src/session.rs), and [`crates/painit-ui/src/workspace_view.rs`](../crates/painit-ui/src/workspace_view.rs) by borrowing (`&str`, `&[T]`, `Arc<str>`) where cleanly possible.

---

## Verification Commands (Run After Final Edit)

```bash
./scripts/check-repo.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
```

Also verify `audit.mjs` (`CLONE_DENSITY` warnings reduced, 0 errors) and run a manual Linux Wayland/X11 smoke check with real images, IME input, and a multi-thousand-note vault!
