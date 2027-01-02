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
- **User privacy:** Cached note metadata stays private to the owning OS user, and raw Markdown note bodies are omitted from cache snapshots.

## Considered Options

1. **Option 1 — Versioned metadata-only binary snapshot (`postcard`) in the OS cache directory with two-stage invalidation**
2. **Option 2 — Embedded key-value or relational database (`redb` or `SQLite`) in the OS cache directory**
3. **Option 3 — JSON cache files stored inside `<vault>/.painit/cache/`**

## Decision

Adopt **Option 1**: store one versioned, metadata-only binary snapshot per vault under the operating system's cache directory via `PlatformPaths::cache_dir()`, serialized with `postcard` (`MIT` / `Apache-2.0`, pure Rust, no unsafe) in a 40-byte `xxh3_128`-checksummed framing header and validated via two-stage `(len, mtime)` + SHA-256 content-digest reconciliation. Raw Markdown source bodies are not cached on disk; instead, `VaultIndex` leaves untouched note bodies unloaded on warm opens and hydrates them lazily on demand or via low-priority background work.

### Storage Location and Permissions

- `painit-platform::IndexCacheStore` resolves `<cache_dir>/index/<sha256(canonical_vault_root)>.bin`.
- Hashing the canonicalized vault root avoids path-length or character escaping issues across filesystems and prevents collisions when vaults are opened through symlinks.
- On Unix, `<cache_dir>/index` is created with mode `0o700` and cache snapshots are created via temporary files with mode `0o600` (`sync_all` + atomic persist). Even though v2 omits raw note bodies, snapshots still record note paths, titles, aliases, tags, headings, and link targets, so private permissions remain mandatory.

### Wire Format and Compatibility Framing

`painit-core::index_cache` encodes and decodes `IndexCacheSnapshot` through a 40-byte binary framing header (`magic(8) + format_version(4) + parser_version(4) + xxh3_128_checksum(16) + payload_len(8)`) followed by `postcard` bytes:

| Field | Size | Encoding | Purpose |
| --- | --- | --- | --- |
| Magic | 8 bytes (`PNTIDX\0\0`) | Raw ASCII bytes | Rejects unrelated or uninitialized files immediately |
| Format version | 4 bytes (`u32`, currently `2`) | Little-endian | Guards the outer framing and metadata-only `CachedNote` schema (`INDEX_CACHE_FORMAT_VERSION`) |
| Parser version | 4 bytes (`u32`) | Little-endian | Invalidates cached `Document::parse` output whenever Markdown parsing rules change (`INDEX_CACHE_PARSER_VERSION`) |
| Payload checksum | 16 bytes (`xxh3_128`) | Big-endian `u128` | Detects truncation or silent bit-rot rapidly before deserialization (`xxhash-rust`) |
| Payload length | 8 bytes (`u64`) | Little-endian | Bounds decoded memory up front (`MAX_CACHE_BYTES = 512 MiB`) |

`decode_snapshot` validates `MAX_CACHE_BYTES`, header length, magic, format version (`2`), parser version, declared payload length (rejecting truncated inputs and trailing bytes), `xxh3_128` checksum, `postcard` decoding, and unique paths via `validate_unique_snapshot_paths` (using a single linear pass when sorted and falling back to an `FxHashSet` only if unsorted). `DesktopBackend::load_index_cache` logs any `IndexCacheError` as a warning and returns `None`, triggering an automatic rebuild and rewrite.

### Cached Payload and Two-Stage Reconciliation

Each v2 `CachedNote` record is metadata-only (eliminating duplicated Markdown source bodies from the cache) and stores:

- Vault-relative `NotePath`
- `FileFingerprint` (`len`, optional Unix `modified_secs`, optional `modified_nanos`)
- SHA-256 `ContentDigest` (serialized as a fixed 32-byte array without a varint length prefix)
- `content_len: u64` (byte length of the note's raw UTF-8 source)
- Parsed `title`, `aliases`, `tags`, `headings`, and `links`

During startup or resync, `FsVault::scan_report` (surfaced through `FsVault::scan_with_fingerprints`) scans top-level subdirectories in parallel across `rayon` when at least `4` plain visible subdirectories are present, capturing `len` and `mtime` for regular files (omitting timestamps on symlinks so symlinked notes always verify target bytes). `reconcile_notes_par` then reconciles the scan against any cached `IndexCacheSnapshot`:

1. **Sorted two-pointer merge fast path:** When both `scanned` and `snapshot.notes` are strictly path-sorted (the common case), `prepare_reconciliation_sorted` merges them in a single two-pointer pass with zero hash-map allocations; otherwise `prepare_reconciliation_fallback` indexes cached records in an `FxHashMap`.
2. **Stage 1 — `(len, mtime)` fast path (`stat_hits`):** If a regular file's fresh `FileFingerprint` matches the cached `FileFingerprint` (`matches_fresh`), its cached metadata is reused directly with `0` file reads and `0` Markdown parses, leaving its in-memory body unloaded (`Option<NoteContent> = None`).
3. **Stage 2 — SHA-256 fallback (`digest_hits` / `parsed`):** If the timestamp or size changed (or no valid timestamp was present), misses fan out across `rayon` (`reconcile_notes_par` when `>= 16` misses) to read bytes from disk and compute SHA-256. Matching `ContentDigest` reuses parsed fields (`digest_hits`) while updating the stored fingerprint; differing bytes call `Document::parse` (`parsed`). Bodies read during this phase are retained in `ReconciledVault::loaded_contents` (`FxHashMap<NotePath, NoteContent>`) so the bulk index consumes them directly without re-reading.
4. **Prune (`removed`):** Cached notes absent from the latest scan are dropped.

When no cache snapshot existed yet or `digest_hits > 0 || parsed > 0 || removed > 0` (`ReconciledVault::should_persist`), `load_vault` immediately writes the reconciled `IndexCacheSnapshot` back to disk.

### On-Demand and Background Body Hydration

Because v2 snapshots carry metadata only, `IndexedNote` stores `content: Option<NoteContent>` along with `content_len: u64` and `digest: ContentDigest`. A warm `100% stat_hits` vault open leaves every note body as `None` (`0` note file reads at startup) and hydrates note bodies selectively:

- **Opening or drafting a note:** `Session::open_note`, `Session::ensure_draft`, and tab activation call `Session::ensure_note_loaded`, lazily reading and hydrating that single file (`VaultIndex::hydrate_content`) after verifying `content.digest() == expected_digest` (or re-parsing and upserting via `VaultIndex::upsert_note` if modified externally).
- **Backlink queries:** `VaultIndex` stores compact `BacklinkEdge { source, line, link_index }` entries instead of duplicating 160-character snippet strings per edge. `VaultIndex::backlinks_with_reader` (called by `Session::backlinks`) materializes snippets lazily by reading only unloaded source notes referenced by the target note's incoming edges.
- **Note and folder renames:** `Session::prepare_rename_plan` checks metadata digests and hydrates only the target note and its `VaultIndex::backlink_sources` without reading unrelated vault notes; folder renames hydrate only notes inside the moved folder.
- **Quick switcher:** `Session::quick_switch` and `Session::quick_switch_items` match solely against note paths, titles, and aliases with zero body reads.
- **Full-text search and Graph View:** `Session::search` and `Session::full_text_index` lazily read any unloaded bodies (in parallel via `rayon` when `>= 16` paths) to build `SearchIndex`; `WorkspaceView::open_graph` calls `Session::ensure_all_bodies_loaded` before `GraphSource::capture`.
- **Low-priority background hydration:** Right after opening a vault, `WorkspaceView::spawn_body_hydration` spawns a `gpui::Priority::Low` background task to read `Session::unloaded_note_paths()`. Results are guarded against `vault_epoch` and validated per note in `Session::hydrate_loaded_bodies` (skipping entries already hydrated or whose `ContentDigest` changed) so stale background reads cannot overwrite newer edits.

### Bulk Index Construction, Data Structures, and Parallelism

- **Two-phase parallel bulk construction (`VaultIndex::from_cached_with_contents`):** Phase 1 converts `CachedNote` records plus any already-loaded bodies into `IndexedNote` entries (in parallel across `rayon` when `>= 256` notes) and builds path/tag tables concurrently with name tables via `rayon::join`. Phase 2 resolves outgoing links and produces `BacklinkEdge`s in parallel (`resolve_bulk_outcomes`) before deterministic merge (`apply_bulk_outcomes`). Non-empty bulk-loaded indexes advance generation to at least `1` so downstream UI search caches populate on demand.
- **Deferred mutation table:** `from_cached_with_contents` sets `resolved_by_key_ready = false` and defers populating `resolved_by_key` until the first incremental mutation (`VaultIndex::ensure_resolved_by_key` in `upsert_note`, `remove_note`, `rename_note`, `insert_attachment`, or `remove_attachment`).
- **Pure-Rust data structure and allocation optimizations:**
  - Uses pure-Rust `rayon` (`MIT` / `Apache-2.0`), `rustc-hash` (`FxHashMap` / `FxHashSet`, `MIT` / `Apache-2.0`), and `xxhash-rust` (`xxh3_128`, `BSL-1.0`, already permitted in [deny.toml](../../deny.toml)).
  - `NoteId` wraps `Arc<str>`, shared across `VaultIndex::path_to_id` keys and `LinkPathResolver` (`path` and `path_lower` via `path_lower_arc` when ASCII-lowercase matches `NoteId`).
  - `IdBucket` (for `path_index`, `stem_index`, `title_index`, and `alias_index`) and `ResolverBucket` (for `LinkPathResolver::by_basename`) store unique keys inline (`Single(...)`) and promote to heap-allocated collections (`BTreeSet` / `Vec`) only on collisions.
  - `wikilink_target_slice` strips `|alias` and `#subpath` as borrowed slices without heap allocation, paired with `Cow<'_, str>` helpers (`normalize_name_cow`, `to_lowercase_cow`, `normalize_path_cow`).
  - `content_match` (and UI `content_match_with_body`) uses zero-allocation ASCII case-insensitive scanning (`find_ascii_case_insensitive`) when text and needle are ASCII, removing the per-note `content_lower` field.
- **Live updates and flushing:** `Session` tracks per-note `(ContentDigest, FileFingerprint)` cache metadata (`cache_meta`) and invalidates affected entries on saves, creates, renames, duplicates, deletes, folder operations, conflict resolutions, and watcher change batches. `WorkspaceView` debounces cache writes for `2s` after mutations (`INDEX_CACHE_FLUSH_DELAY`) and flushes synchronously on window close or sequentially on background vault switch. `DesktopBackend::save_index_cache` hydrates missing timestamps on entries touched inside the live session only if `vault.metadata(&path)` still matches the entry's `ContentDigest`, preventing stale timestamps from hiding concurrent edits.

### Crate Responsibilities

| Crate | Responsibility |
| --- | --- |
| `painit-core` | 40-byte `xxh3_128` + `postcard` codec (`INDEX_CACHE_FORMAT_VERSION = 2`), metadata-only `CachedNote` (`content_len`, `digest`), sorted-merge & `rayon` `reconcile_notes_par`, two-phase `VaultIndex::from_cached_with_contents`, lazy `BacklinkEdge` / `backlinks_with_reader` / `hydrate_content`, deferred `resolved_by_key`, `Arc<str>` `NoteId`, `IdBucket`/`ResolverBucket`, `FxHashMap`/`FxHashSet`, zero-alloc `wikilink_target_slice` & ASCII `content_match` |
| `painit-platform` | `IndexCacheStore` (canonical vault key, OS cache dir, `0o700`/`0o600` permissions, atomic write) and parallel `FsVault::scan_report` / `scan_with_fingerprints` |
| `painit-ui` | `UiBackend` cache/fingerprint hooks, `load_vault` (`reconcile_notes_par`), on-demand hydration (`ensure_note_loaded`, `backlinks`, `full_text_index`, `ensure_all_bodies_loaded`), `WorkspaceView::open_graph`, low-priority epoch-guarded `WorkspaceView::spawn_body_hydration`, `Session` invalidation, and `WorkspaceView` flush scheduling |
| `painit-app` | `DesktopBackend` wiring `IndexCacheStore` and digest-verified fingerprint hydration |

### Measured Release Benchmarks

Measured with `--release` on a 2-vCPU Linux VM using synthetic vaults averaging ~1.4 KiB per note across 20 folders, with each note containing YAML frontmatter, `#tags`, and 4 `[[wikilinks]]`:

| Path / Configuration | 1,000 Notes | 5,000 Notes | Notes |
| --- | --- | --- | --- |
| Pre-cache uncached baseline (old) | `325.90 ms` | `1,809.20 ms` | Original uncached scan + parse + incremental `upsert_note` |
| Uncached upsert (post-optimization) | `165.76 ms` | `824.66 ms` | Reflects `VaultIndex` internal data-structure optimizations |
| v1 Cache (warm, median of 5) | `74.18 ms` (`1.48 MiB`) | `399.24 ms` (`7.41 MiB`) | Stored full bodies + SHA-256 frame + sequential index build |
| v2 Cache (warm, median of 5) | `10.91 ms` (`0.37 MiB`) | `64.23 ms` (`1.85 MiB`) | 100% `stat_hits`, `0` note reads; `29.87x` (1k) / `28.17x` (5k) vs original uncached; `6.80x` (1k) / `6.22x` (5k) vs v1 |

Additional 5,000-note v2 measurements:

- **Cold build + v2 cache write:** `276.23 ms`
- **Incremental update (1% modified + 1% added):** `85.95 ms`
- **Lazy hub backlinks (`backlinks_with_reader`):** `0.198 ms`

## Rationale

`postcard` adds a minimal pure-Rust dependency (`MIT` / `Apache-2.0`), requires no SQL migrations, and reads/writes an entire vault snapshot sequentially in a single buffered read or atomic rename. Moving to v2 metadata-only snapshots (`content_len` + `digest` instead of duplicating Markdown source bodies), framing payloads with `xxh3_128`, keeping `IndexedNote::content` unloaded until needed, and combining `rayon`, `rustc-hash`, `Arc<str>` `NoteId`, inline buckets, zero-alloc matching, and two-phase bulk index construction shrinks snapshot files ~4x, eliminates warm-startup disk reads and `content_lower` memory overhead, and cuts 5,000-note warm startup from `1,809.20 ms` (pre-cache) / `399.24 ms` (v1) to `64.23 ms`.

### Pros and Cons of Considered Options

#### Option 1 — Versioned metadata-only binary snapshot (`postcard`) in the OS cache directory
- **Pros:** Pure Rust, small permissively licensed dependency footprint, zero C dependencies, sequential single-file read/write, clean vault directories, no duplicated plaintext note bodies on disk, explicit format/parser versioning with fast `xxh3_128` checksum verification, trivial deletion/reset.
- **Cons:** Rewrites the full snapshot when persisting updates (mitigated by 2s UI debouncing, ~4x smaller metadata-only payloads, and skipping writes on 100% stat hits); assumes a `512 MiB` snapshot cap (`MAX_CACHE_BYTES`).

#### Option 2 — Embedded database (`redb` or `SQLite`)
- **Pros:** Incremental per-row writes without rewriting the whole file on single-note saves.
- **Cons:** `SQLite` introduces a C dependency and build complexity; `redb` pulls heavier B-tree transactional machinery and lock/file-format upgrade complexity for an ephemeral derived cache.

#### Option 3 — JSON cache inside `<vault>/.painit/cache/`
- **Pros:** Human-inspectable; colocated with vault configuration.
- **Cons:** Pollutes user-synced `.painit/` folders with large binary/cache churn; JSON parsing is slower and orders of magnitude more allocation-heavy than `postcard`.

## Consequences

### Positive
- Warm opens of unchanged vaults perform `0` note file reads, skip `Document::parse`, and run in `10.91 ms` (1k notes) / `64.23 ms` (5k notes) — ~28–30x faster than the original uncached baseline and ~6.2–6.8x faster than v1.
- Metadata-only v2 snapshots shrink disk usage ~4x (`1.48 MiB -> 0.37 MiB` at 1k, `7.41 MiB -> 1.85 MiB` at 5k) and remove raw Markdown bodies from the OS cache directory.
- Memory footprint on warm startup avoids holding untouched note bodies and eliminates per-note `content_lower` strings; bodies hydrate lazily on open, backlink snippet display, rename, search, graph open, or `gpui::Priority::Low` background hydration.
- Parallel scan, reconciliation, and bulk index construction (`rayon`) plus `FxHashMap`, `Arc<str>` `NoteId`, inline buckets, and zero-alloc matching cut even uncached upsert work by ~2x (`1,809.20 ms -> 824.66 ms` at 5k).
- Vault `.painit/` directories remain clean configuration-only folders safe to track in Git or cloud sync.

### Negative / Trade-offs
- The first full-text search or `WorkspaceView::open_graph` triggered before background `spawn_body_hydration` finishes must lazily read any remaining unloaded note bodies from disk.
- Deferring `resolved_by_key` until the first mutation (`ensure_resolved_by_key`) shifts a small one-time map population onto the first live edit, removal, or rename in a bulk-loaded session.
- Cache snapshots still store derived note metadata (paths, titles, aliases, tags, headings, links) in the OS cache directory, requiring `0o700`/`0o600` Unix permissions.
- Bumping `INDEX_CACHE_FORMAT_VERSION` (`1 -> 2`) or `INDEX_CACHE_PARSER_VERSION` invalidates older caches cleanly, causing a one-time rebuild on first open after upgrade.

### Follow-Up Actions
- [x] Implement `painit-core::index_cache`, `painit-platform::IndexCacheStore`, UI hooks, and `DesktopBackend` integration.
- [x] Upgrade to v2 metadata-only snapshots (`xxh3_128` 40-byte framing), lazy/background body hydration, and parallel scan/reconciliation/index construction, and record `--release` 1k and 5k benchmarks.
- [x] Update [docs/architecture/overview.md](../architecture/overview.md), [docs/adr/README.md](README.md), [docs/roadmap.md](../roadmap.md), and [CHANGELOG.md](../../CHANGELOG.md).
- [x] Add an automated 5,000-note performance test suite entry tracked in [docs/roadmap.md](../roadmap.md). The suite is `crates/painit-core/tests/vault_5000.rs`, and CI enforces its time and memory budgets.
