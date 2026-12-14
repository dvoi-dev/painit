# ADR-0007: Persistent Index Cache

- **Status:** Accepted
- **Date:** 2026-12-14
- **Deciders:** `@dvoi-dev`
- **Related:** [ADR-0001](0001-repository-structure-and-governance.md), [ADR-0002](0002-desktop-gui-framework-selection.md), [ADR-0003](0003-plugin-architecture-and-runtime.md)

## Context

Opening a vault previously scanned every Markdown file under the vault root, read all file contents into memory, ran `Document::parse` (YAML frontmatter, headings, `#tags`, `[[wikilinks]]`, block/heading targets), computed content digests, and resolved forward links and backlinks in `VaultIndex`.

For small vaults this takes a few milliseconds, but startup latency scales linearly with the number and size of notes in a vault even when almost nothing changed between sessions. The [roadmap](../roadmap.md) identifies a persistent index cache (requiring an ADR) so warm launches skip redundant reads and Markdown parsing while still noticing external edits.

## Decision Drivers

- **Pure-Rust stack:** No C libraries or non-Rust runtime dependencies ([ADR-0001](0001-repository-structure-and-governance.md)).
- **License hygiene:** Any new crate dependency must pass [deny.toml](../../deny.toml) (MIT / Apache-2.0 compatible).
- **Strict crate boundaries:** `painit-core` stays free of filesystem, GUI, and OS concerns; `painit-platform` owns OS cache directories and atomic I/O; `painit-ui` never links `painit-platform` ([architecture/overview.md](../architecture/overview.md)).
- **Clean vault directories:** Derived caches must not pollute `<vault>/.painit/` with machine-local binary artifacts that conflict under Git or cloud file sync.
- **Correctness under external edits:** Unchanged files should load without reading disk bytes, external modifications/creations/deletions must reconcile cleanly, and corrupt or incompatible caches must fall back transparently to a full rebuild without blocking startup.
- **User privacy:** Cached note contents and metadata stay private to the owning OS user.

## Considered Options

1. **Option 1 — Versioned binary snapshot (`postcard`) in the OS cache directory with two-stage invalidation**
2. **Option 2 — Embedded key-value or relational database (`redb` or `SQLite`) in the OS cache directory**
3. **Option 3 — JSON cache files stored inside `<vault>/.painit/cache/`**

## Decision

Adopt **Option 1**: store one versioned binary snapshot per vault under the operating system's cache directory via `PlatformPaths::cache_dir()`, serialized with `postcard` (MIT / Apache-2.0, pure Rust, no unsafe) and validated via two-stage `(len, mtime)` + SHA-256 content-digest reconciliation.

### Storage Location and Permissions

- `painit-platform::IndexCacheStore` resolves `<cache_dir>/index/<sha256(canonical_vault_root)>.bin`.
- Hashing the canonicalized vault root avoids path-length or character escaping issues across filesystems and prevents collisions when vaults are opened through symlinks.
- On Unix, `<cache_dir>/index` is created with mode `0o700` and cache snapshots are created via temporary files with mode `0o600` (`sync_all` + atomic persist) because snapshots cache plaintext note content and titles.

### Wire Format and Compatibility Framing

`painit-core::index_cache` encodes and decodes `IndexCacheSnapshot` through a 56-byte big-endian framing header followed by `postcard` bytes:

| Field | Size | Purpose |
| --- | --- | --- |
| Magic | 8 bytes (`PNTIDX\0\0`) | Rejects unrelated or uninitialized files immediately |
| Format version | 4 bytes (`u32`, currently `1`) | Guards the outer framing and record schema |
| Parser version | 4 bytes (`u32`, currently `1`) | Invalidates cached `Document::parse` output whenever Markdown parsing rules change |
| Payload checksum | 32 bytes (SHA-256) | Detects truncation or silent bit-rot before deserialization |
| Payload length | 8 bytes (`u64`) | Bounds decoded memory up front (`MAX_CACHE_BYTES = 128 MiB`) |

`decode_snapshot` validates magic, format version, parser version, size limits, payload length (rejecting trailing bytes), SHA-256 checksum, `postcard` decoding, and unique paths (`IndexCacheError`). `DesktopBackend::load_index_cache` logs any decoding or compatibility error as a warning and returns `None`, triggering an automatic rebuild and rewrite.

### Cached Payload and Two-Stage Reconciliation

Each `CachedNote` record stores:

- Vault-relative `NotePath`
- `FileFingerprint` (`len`, optional Unix `modified_secs`, optional `modified_nanos`)
- SHA-256 `ContentDigest`
- Parsed `title`, `aliases`, `tags`, `headings`, and `links`
- Raw UTF-8 `content` (required by instant full-text search and reading-view/Live Preview opening without forcing background disk reads for untouched notes)

During startup or resync, `FsVault::scan_with_fingerprints` captures `len` and `mtime` for regular files (omitting timestamps on symlinks so symlinked notes always verify target bytes) and `reconcile_notes` performs:

1. **Stage 1 — `(len, mtime)` fast path (`stat_hits`):** If a regular file's fresh `FileFingerprint` matches the cached `FileFingerprint` (`matches_fresh`), its cached metadata and content are reused directly with zero file reads and zero Markdown parsing.
2. **Stage 2 — SHA-256 fallback (`digest_hits` / `parsed`):** If the timestamp or size changed (or no valid timestamp was present), the file is read from disk and hashed. Matching `ContentDigest` reuses parsed fields (`digest_hits`) while updating the stored fingerprint; differing bytes call `Document::parse` (`parsed`).
3. **Prune (`removed`):** Cached notes absent from the latest scan are dropped.

When `digest_hits > 0 || parsed > 0 || removed > 0`, `load_vault` immediately writes the reconciled `IndexCacheSnapshot` back to disk.

### Bulk Index Construction and Live Updates

- `VaultIndex::from_cached` inserts pre-parsed `IndexedNote` records in deterministic path order and resolves forward/backlinks in one shared pass without re-running `Document::parse`. Non-empty bulk-loaded indexes advance generation to at least `1` so downstream UI search caches populate on demand.
- `Session` tracks per-note `(ContentDigest, FileFingerprint)` cache metadata and invalidates affected entries on in-app saves, creates, renames, duplicates, deletes, folder operations, conflict resolutions, and watcher change batches.
- `WorkspaceView` debounces cache writes for `2s` after mutations (`INDEX_CACHE_FLUSH_DELAY`) and flushes synchronously on window close or sequentially on background vault switch.
- `DesktopBackend::save_index_cache` hydrates missing timestamps on entries touched inside the live session only if `vault.metadata(&path)` still matches the entry's `ContentDigest`, preventing stale timestamps from hiding concurrent edits.

### Crate Responsibilities

| Crate | Responsibility |
| --- | --- |
| `painit-core` | Binary framing & `postcard` codec, `FileFingerprint`, `CachedNote`, `IndexCacheSnapshot`, `CacheLoadStats`, `reconcile_notes`, `VaultIndex::from_cached` |
| `painit-platform` | `IndexCacheStore` (canonical vault key, OS cache dir, private permissions, atomic write) and `FsVault::scan_with_fingerprints` |
| `painit-ui` | `UiBackend` cache/fingerprint hooks, `load_vault` reconciliation, `Session` invalidation, and `WorkspaceView` flush scheduling |
| `painit-app` | `DesktopBackend` wiring `IndexCacheStore` and digest-verified fingerprint hydration |

## Rationale

`postcard` adds a single minimal pure-Rust dependency with permissive MIT / Apache-2.0 licensing, compiles in under a second, requires no schema migrations across SQL tables, and reads/writes an entire vault snapshot sequentially in a single buffered read or atomic rename. Two-stage `(len, mtime)` plus SHA-256 digest verification avoids false cache misses after Git checkouts or timestamp-only touches while keeping warm startup proportional to `stat()` metadata rather than full file I/O and Markdown parsing.

### Pros and Cons of Considered Options

#### Option 1 — Versioned binary snapshot (`postcard`) in the OS cache directory
- **Pros:** Pure Rust, minimal dependency footprint, zero C dependencies, sequential single-file read/write, clean vault directories, explicit format/parser versioning with checksum verification, trivial deletion/reset.
- **Cons:** Rewrites the full snapshot when persisting updates (mitigated by 2s UI debouncing and skipping writes on 100% stat hits); assumes a 128 MiB snapshot cap.

#### Option 2 — Embedded database (`redb` or `SQLite`)
- **Pros:** Incremental per-row writes without rewriting the whole file on single-note saves.
- **Cons:** `SQLite` introduces a C dependency and build complexity; `redb` pulls heavier B-tree transactional machinery and lock/file-format upgrade complexity for an ephemeral derived cache.

#### Option 3 — JSON cache inside `<vault>/.painit/cache/`
- **Pros:** Human-inspectable; colocated with vault configuration.
- **Cons:** Pollutes user-synced `.painit/` folders with large binary/cache churn; JSON parsing is slower and orders of magnitude more allocation-heavy than `postcard`.

## Consequences

### Positive
- Warm opens of unchanged vaults avoid reading note bodies and skip `Document::parse`.
- External file additions, edits, timestamp touches, and deletions reconcile accurately, and corrupt or outdated caches recover automatically.
- Vault `.painit/` directories remain clean configuration-only folders safe to track in Git or cloud sync.
- Workspace startup stays responsive without new C dependencies or license conflicts.

### Negative / Trade-offs
- Cache snapshots double as a temporary duplicate copy of plaintext Markdown under the OS user's cache directory (mitigated by `0o700`/`0o600` Unix permissions and easy `clear`/deletion).
- Persisting updates re-encodes the active vault's snapshot; debounced 2s flushing keeps normal typing and saving off the hot path.
- Bumping `INDEX_CACHE_PARSER_VERSION` invalidates older caches cleanly, causing a one-time rebuild after parser changes.

### Follow-Up Actions
- [x] Implement `painit-core::index_cache`, `painit-platform::IndexCacheStore`, UI hooks, and `DesktopBackend` integration.
- [x] Update [docs/architecture/overview.md](../architecture/overview.md), [docs/adr/README.md](README.md), [docs/roadmap.md](../roadmap.md), and [CHANGELOG.md](../../CHANGELOG.md).
- [ ] Benchmark warm and cold startup once the 5,000-note performance test in [docs/roadmap.md](../roadmap.md) is added.
