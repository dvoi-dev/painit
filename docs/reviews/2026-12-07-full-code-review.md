# Full Code Review — dvoix Workspace

- **Date:** 2026-12-07
- **Reviewed commit:** `6836334866b12d0685582f0c610fc1d31d78026c` (`main`, branch `code-review` identical)
- **Scope:** Entire workspace — all 33 production/test source files under `crates/` (19,084 lines), `tests/` (1,610 lines), `vendor/xattr`, WIT contract, workspace/tooling configuration, CI workflows, scripts, and documentation sync.
- **Method:** Read-only, line-by-line static review executed by seven parallel specialist review lanes coordinated by one root session, plus a full local verification suite run by the root session. **No repository file was modified or created by this review other than this report.** Every High-severity finding was additionally re-verified against the source by the coordinator.
- **Constraints honored:** No code, configuration, or documentation changes. This PR adds exactly one new file (this report).

---

## 1. Executive Summary

The `dvoix` codebase is in **unusually good shape for Phase 3**. The engineering floor from `AGENTS.md` / `docs/rules/engineering-standards.md` is met across all five crates in production code: zero `.unwrap()`/`.expect()`/`panic!`/`dbg!` outside `#[cfg(test)]`, zero boolean function parameters, zero `unsafe`, every `#[allow(...)]` carries a `reason`, no silent lossy `as` casts in production, no locks held across `.await` (the workspace is deliberately synchronous), and crate boundaries (`dvoix-core` free of GPUI/wasmtime/OS-GUI) are respected exactly as the architecture blueprint demands. All five Definition-of-Done gates were executed locally and pass (see §3).

The review nevertheless found **6 High-severity issues** (data-corruption and vault-containment paths), **35 Medium** (one pair, PH-1/CI-M5, shares a root cause), **48 Low**, and **25 Info** observations. None of them are lint-floor violations; they are logic, contract, and adversarial-input gaps that the current test suite does not exercise. The most important themes:

1. **Vault containment is only half-enforced.** `NotePath` validation blocks lexical traversal, and `VaultLayout::ensure_inside` exists — but note storage operations and the scanner never call it, so symlinked directories let reads/writes/deletes escape the vault (platform H1/M1, app M1). On Windows, `C:note.md` additionally passes validation and escapes via drive-relative join (core-domain H2).
2. **Two silent data-corruption paths in advertised-lossless flows.** BOM-prefixed notes get corrupted line-1 link rewrites on rename (core-domain H1), and clicking into another split pane leaves the shared editor holding the previous note's buffer, so the next keystroke overwrites the newly focused note's draft (ui-workspace H1).
3. **Plugin sandbox is strong on the guest side, weaker on the host side.** Fuel/epoch/memory limits, capability gating, and quarantine are well-built and tested — but panel-tree depth is a contract gap (enforced only after deserialization; the shipped path is protected solely by serde_json's *implicit* 128-level recursion limit — empirically confirmed, see §4.4 PH-1), disk reads are unbounded, command ids are not truly namespace-scoped, and declarative keymaps can rebind core commands with no capability gate.
4. **Conflict safety has holes at the edges.** Rename link-rewrites bypass the external-modification check that normal saves perform; watcher overflow leaves the `known` set permanently drifted with no rescan signal; the conflict overlay can be silently dismissed by palette actions.
5. **The 1,206-line text editor widget has zero unit tests**, and several IME paths (newline normalization, undo pollution, UTF-16 surrogate handling) diverge from the typed-input paths.

**Recommended priority order:** core-domain H1/H2 + platform H1/M1 + app M1 (containment & rename corruption) → ui-workspace H1/H3 (editor/overlay invariants) → plugin-host M1–M3 (host-side hardening before plugin UI aggregation) → rename conflict guard + watcher resync → editor tests & IME fixes → performance caching.

### Findings totals

| Lane | Critical | High | Medium | Low | Info |
| --- | --- | --- | --- | --- | --- |
| Core domain (`vault`, `note`, `markdown`, `frontmatter`, `conflict`, `ports`, `error`, `lib`) | 0 | 2 | 2 | 7 | 4 |
| Core index/workspace/plugin contracts | 0 | 0 | 5 | 11 | 5 |
| Platform adapters | 0 | 1 | 4 | 5 | 4 |
| Plugin host & WIT | 0 | 0 | 5 | 5 | 3 |
| UI editor/session/preview | 0 | 0 | 7 | 6 | 2 |
| UI workspace view | 0 | 3 | 9 | 8 | 5 |
| App composition, tests, vendor shim, infra | 0 | 0 | 3 | 5 | 2 |
| **Total** | **0** | **6** | **35** | **48** | **25** |

Severity definitions: **Critical** = exploitable remote/data-destroying on default paths; **High** = silent data corruption, vault escape, or process abort on realistic user/adversarial paths; **Medium** = correctness/security gap requiring specific conditions or adversarial local content; **Low** = edge-case, cross-platform, or ergonomics defect; **Info** = observation, doc drift, or coverage note.

---

## 2. Engineering Floor Audit (workspace-wide, coordinator-verified)

| Rule (AGENTS.md §3) | Result | Evidence |
| --- | --- | --- |
| Zero production `.unwrap()`/`.expect()`/`panic!` | **PASS** | Per-file scan of all `crates/*/src` + `vendor/xattr/src` before `#[cfg(test)]` boundaries: zero hits. All 182 raw grep hits are inside test modules (exempt via `clippy.toml`). |
| Zero `dbg!()` in production | **PASS** | Zero hits anywhere. |
| Zero boolean function parameters | **PASS** | Grep for `fn ...(...: bool` returns nothing; enums used consistently (`SaveMode`, `PluginToggle`, `InputMode`, `TabStep`, `SelectionMode`, ...). |
| Documented `unsafe` only | **PASS (vacuous)** | Zero `unsafe` blocks in the entire workspace including the vendor shim (`renameat_with` is a safe `rustix` wrapper). |
| Reasoned `#[allow(...)]` only | **PASS** | All allow attributes carry `reason = "..."`. Caveat: `dvoix-ui/src/lib.rs:1-24` is a *crate-wide* 20-lint blanket (including `struct_excessive_bools`, a deny-level lint elsewhere) and `dvoix-app/src/backend.rs:3-7` is module-wide — reasoned, but against the "smallest possible item" spirit of engineering-standards §1.4. See ui-editor F14 / ui-workspace I2 / app M2. |
| No silent lossy `as` casts | **PASS** | Only 2 numeric casts in the workspace: `fs_vault.rs:704` (inside `#[cfg(test)]`) and `text_area.rs:1016` (allow-scoped with reason, clamped ratio). Everything else uses `TryFrom`/saturating arithmetic. |
| No `MutexGuard` across `.await`; no blocking `std::fs` in `async fn` | **PASS (structural)** | The workspace contains no `async fn` at all; platform/UI document a synchronous, blocking-thread contract. GPUI background tasks use entity updates, not std locks. |
| Single `RUSTC_WRAPPER`, bounded `./target` | **PASS** | No wrapper configured in this environment; no stacking found in repo config. |
| Honest verification | **PASS** | See §3 — every gate actually executed, including a from-scratch userspace toolchain repair to make execution possible. |

Crate-boundary audit: `dvoix-core` depends only on `serde`, `serde_yaml_ng`, `sha2`, `thiserror` (+ `serde_json` dev) — no GPUI/wasmtime/OS crates. `dvoix-ui` never links `dvoix-platform`/`dvoix-plugin-host`; privileged work flows through the `UiBackend` trait. `dvoix-plugin-host` depends only on `dvoix-core` + `wasmtime` (minimal features, **no WASI**) + serde/toml. `wasmtime 51.0` is pinned `default-features = false`. All crates inherit `[workspace.lints]`.

---

## 3. Verification Results (all executed locally after final review state)

Environment note: the review VM had **no C compiler/linker installed** (`cc` missing, no sudo). To avoid degrading any gate, a userspace toolchain (Debian `gcc-14`, `binutils 2.44`, `libc6-dev`, `libstdc++-14-dev`, `libxkbcommon-x11-0`, extracted under the session scratch directory, **outside the repository**) was assembled and smoke-tested; `cargo-deny 0.22.3` was installed via `cargo install --locked` into the same scratch root. No repository file, lockfile, or config was touched; `git status` remained clean throughout.

| Gate | Command | Result |
| --- | --- | --- |
| Repo hygiene | `./scripts/check-repo.sh` | **PASS** — 0 failures, 0 warnings (38 files, 10 dirs, 17 TOML, 7 YAML, 469 links, LF-only) |
| Formatting | `cargo fmt --all -- --check` | **PASS** (exit 0) |
| Lints | `cargo clippy --workspace --all-targets --all-features -- -D warnings` | **PASS** (exit 0) |
| Tests | `cargo test --workspace --all-targets` | **PASS** — **151 passed, 0 failed, 0 ignored** across 12 binaries |
| Doctests | `cargo test --workspace --doc` | **PASS** (exit 0; 0 doctests exist) |
| Supply chain | `cargo deny check` (cargo-deny 0.22.3) | **PASS** — advisories ok, bans ok, licenses ok, sources ok |

Per-binary test attribution: `dvoix-core` 67, `dvoix-platform` 25, `dvoix-plugin-host` 6, `dvoix-ui` 10, `dvoix-app` (bin) 0; integration: `app_e2e_session` 8, `platform_fs_vault` 7, `platform_paths` 5, `platform_watcher` 2, `plugin_host_declarative` 8, `plugin_host_discovery` 4, `plugin_host_wasm` 9.

Toolchain: rustc/cargo 1.99.0 (workspace MSRV 1.97). One `future-incompat` notice for the transitive dependency `proc-macro-error2 v2.0.1` (warning only, not a gate failure; worth tracking for a future Rust upgrade).

Honesty note: the manual Linux Wayland/X11 smoke checklist from SPEC-0001 was **not** performed (headless VM, no display server); it remains the documented Phase 3 exit item. All lane findings below are static-review findings; the coordinator independently re-verified every High finding and the principal Medium findings against the source.

---

## 4. Detailed Findings by Area

### 4.1 Core Domain Modules (`dvoix-core`: lib, error, ports, vault, note, markdown, frontmatter, conflict)

Counts: **High 2 · Medium 2 · Low 7 · Info 4.** Zero floor violations.

#### CD-1 (High) — BOM offset desync corrupts line-1 link rewrites on rename
`frontmatter.rs:81` + `markdown.rs:199` + `conflict.rs:219-243`. `split_document` silently strips a leading UTF-8 BOM, so `Document::parse` produces line-1 `WikiLink.span` byte offsets relative to the BOM-less body — but `rewrite_note` iterates the **raw** content that still contains the BOM. For `﻿[[old]]
`, span `0..7` is applied to the raw 10-byte line, replacing BOM + `[[ol` and leaving `d]]`: output `[[archive/new]]d]]`. Corrupted Markdown, lost BOM, bogus `LinkReplacement.old`. BOM notes are common from Windows editors; SPEC-0001 targets Windows/macOS. **Coordinator-verified against source.** Fix: keep span coordinates relative to the original source (retain BOM in body or add a recorded byte bias); regression test BOM + line-1 link through `plan_rename`.

#### CD-2 (High) — `C:note.md` passes `NotePath` validation and escapes the vault on Windows
`note.rs:266-272`. The drive-prefix check only rejects a first component of *exactly* two characters (`C:`). `C:note.md` is one 9-char component and passes every other rule; on Windows `PathBuf::join` **replaces** the base when the joined path has a drive prefix, so `FsVault::read/write_atomically` would operate outside the vault (drive-relative). `Vault::resolve`'s doc claim "joining cannot escape the vault root" is false for this input on Windows. **Coordinator-verified against source.** Fix: reject `:` in the first component (ideally all components), plus Windows device names / trailing dots-spaces (see CD-5); extend the invalid-path test matrix.

#### CD-3 (Medium) — Rename link-rewrites have no external-modification guard
`conflict.rs:105-195`, consumer `session.rs:819-846`. `RenamePlan`/`NoteUpdate` carry no load-time digest and `plan_rename` never consults `ConflictTracker`; the session apply path checks only in-app dirtiness, then `write_note` unconditionally replaces each affected file. Normal saves *do* check disk metadata (`SaveMode::CheckConflict`), so an externally edited backlinking note is silently clobbered by a rename of another note — exactly the scenario SPEC-0001 §4 requires prompting for. Fix: compare `original.digest()` against disk per update before writing (or fold the tracker into `plan_rename`); add external-edit + rename regression test.

#### CD-4 (Medium) — `VaultStorage` port contract gaps
`ports.rs:59-105`, `error.rs:18-48`. (a) Non-UTF-8 files map to stringly-typed `Io(InvalidData)` — no matchable variant despite SPEC-0001's "surface as unsupported/binary" requirement and the error module's own no-string-sniffing doc. (b) `write_atomically` overwrite semantics undocumented (it replaces; `rename` refuses — asymmetry undocumented and it enables CD-3). (c) The `MemoryStorage` test double violates the port contract: `remove` is idempotent where `FsVault` errors, and `rename` silently overwrites where the contract demands refusal — masking adapter bugs in core-level tests. Fix: typed `NotUtf8` variant, tightened trait docs, contract-faithful test double.

#### Low (7)
- **CD-5** `note.rs:254-303` — Windows-hostile names accepted: `NUL.md`/`CON.md` device names, trailing dots/spaces, `:` in components (NTFS ADS); `with_file_stem("C:x")` reproduces CD-2.
- **CD-6** `frontmatter.rs:92,106` — delimiter detection `trim()`s leading whitespace contrary to its own "exactly `---`" doc; an indented ` ---` opener can swallow body text into frontmatter. Use `trim_end()`.
- **CD-7** `frontmatter.rs:169-214` — non-string YAML scalars silently dropped: `tags: [2024, true]` loses both tags, `title: 2024` yields `None`; no `ParseWarning`. Coerce or warn.
- **CD-8** `markdown.rs:293-362` — CommonMark indent deviations: tab counts as 1 column, Unicode whitespace treated as indent, closing fences accepted at any indent, backtick info strings unvalidated.
- **CD-9** `markdown.rs:365-409` — `mask_inline_code` is O(n²) on adversarial backtick runs in one long line.
- **CD-10** `conflict.rs:299-316` — title/alias-resolved links rewritten to canonical path without preserving display text (`[[Old Title]]` → `[[archive/new]]`); Obsidian semantics would append `|Old Title`.
- **CD-11** `markdown.rs:441-457` — unclosed `[[` placeholder masks the rest of the line, silently suppressing real `#tags` after it.

#### Info (4)
- **CD-12** Frontmatter fidelity: duplicate YAML keys last-wins without warning; depth-32 truncation becomes `Null` indistinguishably; non-string keys rendered via `Debug` (`Bool(true)`) — not round-trippable.
- **CD-13** `NoteContent` nits: `snippet(line, 0)` returns 1 char (`…`) violating "at most max_chars"; `line_count()` vs parser line enumeration disagree on trailing blank lines; char-based truncation can split grapheme clusters.
- **CD-14** Coverage gaps: no CRLF rename test, no BOM+link test, no serde round-trip rejection tests in-lane, `split_document` edge cases untested; inconsistent Unicode case-folding between frontmatter (`to_lowercase`) and inline tag dedup (`to_ascii_lowercase`) can produce duplicate tags differing only by non-ASCII case.
- **CD-15** Case-only renames (`note.md` → `Note.md`) pass planning but fail no-replace rename on case-insensitive filesystems; consider a two-step rename route.

**Positives:** exemplary floor compliance; validated-newtype path design; lossless CR/LF-preserving rewrite machinery with span clamping and overlap handling; graceful degradation (parse cannot fail, typed warnings); synchronous ports with explicit threading contract; strong existing test matrix (digest stability, path rejection, fence masking, conflict-tracker lifecycle).

### 4.2 Core Index, Workspace & Plugin Contracts (`index.rs`, `workspace.rs`, `plugin_contract.rs`)

Counts: **Medium 5 · Low 11 · Info 5.** Zero floor violations.

#### CI-M1 (Medium) — Link resolution is insertion-order dependent: resolved links never re-rank when a higher-priority match appears
`index.rs:578-597,394-410,624-659`. `resolve_link` prefers path > stem > title > alias, but `insert_entry` only re-resolves *pending* (unresolved) links. If `alpha.md` links `[[beta]]` and resolves via stem to `notes/beta.md`, creating a root-level `beta.md` later (higher-priority path match) leaves the stored resolution and backlink graph pointing at the old target, while direct `resolve_link` queries (used by `open_link`) return the new one — the UI and the backlink graph disagree, and final index state depends on upsert order (initial scan vs watcher events). Removal is handled correctly, making the asymmetry easy to miss. Fix: re-index sources whose resolved target is shadowed by the inserted entry's match keys; regression test inserting a higher-priority match after resolution.

#### CI-M2 (Medium) — Every content edit of a hub note re-resolves all incoming sources
`index.rs:330-333,558-575,600-607`. `upsert_note` unconditionally unindexes, which re-resolves every outgoing link of every note linking to the edited note — even for body-only edits with unchanged name keys. A hub note with B incoming sources averaging L links costs O(B·L) per save. SPEC-0001 targets 10,000+ note vaults. Fix: diff `match_keys` old vs new; when unchanged, replace the entry and re-resolve only its own outgoing links.

#### CI-M3 (Medium) — `remove_pending_source` scans the entire pending map per operation
`index.rs:662-667`. `pending.retain(...)` runs on every upsert/remove/rename/cascading reindex: O(total distinct unresolved targets) regardless of the note's own pending links. Vaults with many broken links (normal during renames/partial syncs) pay this per keystroke-save and watcher event, compounding CI-M2. Fix: per-source pending-key index.

#### CI-M4 (Medium) — `Workspace::split` bypasses the one-tab-per-note invariant
`workspace.rs:552-589,435-437,459-468`. The UI's `split_pane` passes the active note into `split`, which creates a second tab for the same `NoteId`, while `open_note_in_pane` deduplicates globally and `find_tab_by_note` returns only the first match. `open_note` then activates the *other* pane's copy; per-tab view/cursor/dirty state diverges (session tracks dirtiness per NoteId). Rename/delete iterate all tabs so nothing corrupts today, but the model is internally inconsistent. Fix: decide and document the invariant — either `split` moves/activates the existing tab, or `find_tab_by_note` returns all matches and pane-local preference is honored; add split-then-open regression test.

#### CI-M5 (Medium) — `DeclarativeUiNode` depth/size limits enforced only after full deserialization
`plugin_contract.rs:686-830`. Same root cause as PH-1, from the contract side: derived recursive `Deserialize` builds the whole tree before `validate()` caps depth at 32; `depth()` and `Drop` are likewise uncapped recursion. **Coordinator empirical probe (locked serde_json 1.0.156):** the shipped path is protected by serde_json's default 128-level recursion limit — depth 120+ fails with `recursion limit exceeded`, no stack overflow even at depth 20,000. The protection is an implicit decoder configuration, not a `dvoix-core` contract; any consumer deserializing with `disable_recursion_limit` (or a different decoder) risks a process abort. Fix: depth-carrying custom `Deserialize`/visitor so the invariant lives in the type; iterative `depth()`.

#### Low (11)
- **CI-L1** `index.rs:359-387` — `rename_note` unindexes before a fallible upsert (unreachable `Err` today, mutation-on-error trap for refactors) and accepts a caller `Document` independent of the retained content (the unit test itself passes a mismatched document); production callers avoid it, but the public API invites an inconsistent index. Parse internally; check conflicts before mutation.
- **CI-L2** `index.rs:61-65` — `tags()` doc claims document order but returns a sorted `BTreeSet`; `VaultIndex::tags()` yields lowercased keys only, losing display casing (`#Rust` → `rust`). Fix docs or store order/casing.
- **CI-L3** `index.rs:771-782` — `to_lowercase` is not full case folding: final sigma `ς` ≠ `σ`, `ß` ≠ `ss`; links/tags/search on such titles silently miss. Document or adopt fold normalization.
- **CI-L4** `index.rs:394-410` — `resolve_link("beta#Intro")` returns `None`; fragment handling is an undocumented caller obligation (the UI strips fragments itself). No broken-fragment warning exists. Parse fragments or document; consider heading-existence checks.
- **CI-L5** `workspace.rs:499-510` — `activate_tab` checkpoints even for no-ops (contrast `focus_pane`'s guard); repeated no-op activations evict real undo history within the 100-snapshot limit. Guard the no-op.
- **CI-L6** `workspace.rs:459-492` — `open_note_in_pane` silently ignores the requested pane for already-open notes and skips `pane_id` validation on that path. Document or prefer pane-local tabs.
- **CI-L7** `workspace.rs:613-634` — `close_pane` discards tabs with no return value or dirty hook; no UI caller today (verified), but the first "close pane" feature can silently lose dirty drafts. Return removed tabs or add an accessor + caller obligation.
- **CI-L8** `workspace.rs:800-850` — tree-rewrite helpers install `Pane::placeholder()` before confirming node shape; failure branches leave a `u64::MAX` placeholder pane and a recorded checkpoint (unreachable via public API today). Match before `mem::replace`; checkpoint after success.
- **CI-L9** `index.rs:825-828` — `score_note` computes `path_score` twice per note per search. Bind once.
- **CI-L10** `workspace.rs:274-297` — `EditHistory` `Vec::remove(0)` eviction; redo bound holds only implicitly. `VecDeque` + documented bound.
- **CI-L11** `plugin_contract.rs:423-430` — `is_version_like` accepts `"1-"`, `"1+"`, `"1-!!!"`, unbounded numeric components; suffix never validated; dead `unwrap_or` on infallible `next()`. Tighten or document leniency.

#### Info (5)
- **CI-I1** `CommandRegistry::register` does not enforce that ids are scoped to the registering plugin (`plugin_contract.rs:523-541`); the shipped host always uses `CommandId::scoped`, so defense-in-depth: check the `plugin:` prefix in the registry itself (relates to PH-2).
- **CI-I2** `UiPanel.id` is free-form (only non-empty); control chars/huge strings pass. Consider charset/length rules.
- **CI-I3** Full-scan search with duplicated lowercase content per note; sorts all hits before truncating. Fine for MVP; 10k+ vaults will want an inverted index or bounded top-k.
- **CI-I4** `make_backlink` snippet extraction is O(line-number) per link (`lines().nth`); amortize with a single line pass.
- **CI-I5** `VaultIndex`/`Workspace` are strictly single-threaded `&mut self` — correct for GPUI-owned state; the async/lock issue class is structurally absent.

**Coverage gaps:** shadow-migration test (CI-M1); split-with-active-note + open (CI-M4); deserialize-path depth test (CI-M5 — the existing depth test builds the tree in Rust, bypassing serde); `rename_note` conflict/unknown-id/same-path branches; no-op activation history size; `close_pane` focus fallback; `MAX_UI_CHILDREN` overflow, empty TextInput/panel ids, empty entry point negatives.

**Positives:** the pending-link parking mechanism is a genuinely nice incremental design (links to not-yet-created notes resolve on creation; removal re-resolves correctly, proven by tests); deterministic tie-breaking and hit ordering; exemplary floor discipline (saturating/checked arithmetic, enums, `# Errors` docs); snapshot undo with id counters kept outside snapshots is simple and correct; serde hygiene with validated newtypes and `deny_unknown_fields`.

### 4.3 Platform Adapters (`dvoix-platform`)

Counts: **High 1 · Medium 4 · Low 5 · Info 4.** Zero floor violations.

#### PF-1 (High) — Scanner follows directory symlinks out of the vault
`fs_vault.rs:431-457`. Directory symlinks are canonicalized only for cycle detection; the original symlink path is pushed into the walk queue with no `canonical.starts_with(root)` containment check. `vault/leak -> ~/Documents` causes external Markdown files to enter the index/search/UI under `leak/...`. Worse: a `SymlinkLoop` diagnostic encountered in the escaped tree makes the fail-closed `VaultScanner::scan` fail wholesale (`fs_vault.rs:504-526`), so one stray external symlink can break every trait-only scan of a healthy vault. Privacy leak + availability bug. Fix: containment check per canonicalized directory with a dedicated non-blocking `EscapedSymlink` diagnostic; regression tests for external symlink and external cycle.

#### PF-2 (Medium, High in shared/adversarial vaults) — Storage mutators never enforce containment
`fs_vault.rs:545-597`. `write_atomically`, `remove`, `rename` (and `read`/`metadata`) operate on `root.join(path)` directly; `VaultLayout::ensure_inside` (`:133-161`) exists precisely for this but is only called for `.dvoix` creation. A symlinked parent (`vault/sub -> /etc`) makes writes create tempfiles and persist **outside** the vault; combined with PF-1, escaped notes can be edited and written back externally. `ensure_directories` itself has a check-create-recheck TOCTOU window. **Coordinator-verified: no storage-path caller invokes `ensure_inside` anywhere in the workspace.** Fix: call containment on every storage target (or `openat`-relative operations via the already-present `rustix`), add symlinked-parent regression tests for all three mutators.

#### PF-3 (Medium) — Unbounded debounce batch and channel: starvation and memory growth under sustained bursts
`watcher.rs:532-550,615`. The worker only flushes after a full quiet period; a continuous writer (sync client, build output) resets the timer forever while the unbounded `Vec` batch and unbounded channel grow. No cap, no backpressure. Fix: flush at max batch size or max window age (e.g. 10× debounce); burst regression test.

#### PF-4 (Medium) — Cross-window rename pairing lost; FIFO fallback can mispair concurrent renames
`watcher.rs:446-457,257-288`. Unmatched `From` entries are drained to `Removed` at every window boundary, so a rename straddling windows degrades to Removed+Created (identity loss for tabs/backlinks); the integration helper explicitly tolerates this, hiding the degradation. Untracked `To` events pair with the oldest queued `From` regardless of identity — two concurrent renames with out-of-order `To`s produce *wrong* pairs on tracker-less backends. Fix: carry `From` across 2-3 windows; identity-aware pairing heuristics; cross-window regression test.

#### PF-5 (Medium) — Terminal watcher errors mask queued changes; no resync path
`watcher.rs:91-104`. `record_error` keeps only the newest error; `drain` returns `Err` before delivering buffered changes; after inotify queue overflow the `known` set drifts permanently (missed Removes classify later saves as Modified for deleted notes) with no structured "rescan required" signal. For a note app this risks stale-buffer overwrites. Fix: deliver changes with/before the error, keep the first error, expose a resync flag/variant the app can act on via `scan_report`.

#### Low (5)
- **PF-6** `fs_vault.rs:599-609` — `metadata()` reads metadata and content in two syscalls; an atomic save between them yields torn len/digest pairs that drive conflict detection. Open once, read + `File::metadata()` on the same handle.
- **PF-7** Scanner filters `.git`/`.dvoix` case-insensitively (`fs_vault.rs:432-435`) but watcher filters exactly (`watcher.rs:489-510`) — asymmetric membership on Windows/macOS (and questionable case-insensitivity on Linux). Share one platform-aware predicate.
- **PF-8** `desktop_env.rs:101-117` — unrecognized `XDG_SESSION_TYPE` values fall through to display probing (`tty` + stale `DISPLAY` reports X11); `WAYLAND_SOCKET` not consulted. Diagnostics-only impact.
- **PF-9** `fs_vault.rs:656-674` — `rename_with_precheck` fallback is a documented TOCTOU that can silently overwrite on Windows (where it is *always* used) and exotic Unix filesystems. Use `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` on Windows; document the guarantee level per platform.
- **PF-10** `paths.rs:68-90` — `ProjectDirs` re-resolved per call; env mutation mid-process yields inconsistent roots. Minor; cache at `detect()` or document live resolution.

#### Info (4)
- **PF-11** Floor audit clean (all unwrap/expect hits in `#[cfg(test)]`; poisoning recovered, never panicked; sync-by-design documented).
- **PF-12** Watcher `Drop` joins the worker on the dropping thread; a hung import scan (network mount) can block UI shutdown. Normal-case latency ≤ one debounce.
- **PF-13** Only `.git`/`.dvoix` excluded; `.obsidian`/`.trash` contents surface as notes — interop product decision.
- **PF-14** Post-startup directory watching **verified correct** against pinned `notify 9.0.0` source (auto-watch on `ISDIR` create/move events) — but untested in-repo; add a pinning regression test.

**Coverage gaps:** external-symlink scan/write tests (PF-1/2), cross-window rename and error-path tests (PF-4/5), burst/starvation test (PF-3), zero-debounce behavior, `MAX_SCAN_DEPTH` limit, session-detection seam (env is read directly; extract a pure `classify(...)` function).

**Positives:** textbook-correct atomic write (same-dir tempfile, flush+`sync_all`, permission preservation, `persist`, Unix dir fsync); correct `renameat_with(RENAME_NOREPLACE)` primitive with tested overwrite refusal; excellent typed scan-diagnostics model with partial-result `scan_report` vs fail-closed `scan` (unreadable notes never mistaken for deletions); 13 batch-level coalescing tests; clean channel-disconnect shutdown.

### 4.4 Plugin Host & WIT (`dvoix-plugin-host`)

Counts: **Medium 5 · Low 5 · Info 3.** Zero floor violations. No sandbox escape via host calls found: the import surface is five capability-checked WIT functions, no WASI, no path/process access.

#### PH-1 (Medium) — Panel-tree depth is a contract gap; the shipped path relies on serde_json's implicit recursion limit
`wasm.rs:753-776` + `plugin_contract.rs:686-830`. `decode_panel` byte-caps at 256 KiB, then `serde_json::from_str` builds the recursive `DeclarativeUiNode` tree; `MAX_UI_DEPTH=32` is enforced in `validate()` **after** deserialization. The plugin-host lane initially rated this a process-abort risk (~20,000 levels fit in 256 KiB). **Coordinator adjudication (empirical):** a probe crate built against the workspace's locked `serde_json 1.0.156` shows the decoder's default 128-level recursion limit rejects depth ≥ ~120 with `recursion limit exceeded` — no stack overflow occurs even at depth 20,000 (1 MB payload). The shipped path therefore fails safely today, and the finding is downgraded to a **contract/robustness gap** (aligned with CI-M5): the depth invariant lives only in post-hoc validation plus an implicit decoder default; any consumer using `disable_recursion_limit`, a different decoder, or constructing trees programmatically bypasses it, and `depth()`/`Drop` recursion remain uncapped. Fix: depth-limited `Deserialize` in the contract type (pre-scan or depth-carrying visitor); regression test feeding deep-but-bounded JSON through the host boundary asserting `InvalidPanel`.

#### PH-2 (Medium) — Command ids not truly namespace-scoped; cross-plugin spoofing/collision
`plugin_contract.rs:110-162`, `wasm.rs:287`. `CommandId::scoped` allows `:` inside names, so ids can be multi-segment (`com.evil:com.victim:save`); per-plugin registries only dedup locally; `UiEvent::ButtonPressed` carries a bare `CommandId`, so one plugin's panel button can target another plugin's command. Ownership-by-prefix parsing will misattribute. Fix: reject `:` in names (exactly one separator), enforce global uniqueness/ownership at aggregation, resolve button actions against the emitting plugin's registry.

#### PH-3 (Medium) — Declarative keymaps rebind core commands with no capability gate
`declarative.rs:60-110`; the shipped fixture itself binds `editor:save`. Tier 1 manifests declare `capabilities = []` yet can silently rebind destructive core commands to innocuous chords — keystroke hijacking with no Wasm and no approval, e.g. via a synced shared vault. No duplicate-chord detection or count bounds. Fix: capability/approval gate for keymap overrides, bindable-command allowlist, surface overrides in the plugin manager UI.

#### PH-4 (Medium) — Unbounded disk reads of untrusted plugin files
`manifest.rs:260`, `declarative.rs:220`, `wasm.rs:428`. Running plugins are byte-budgeted to 8 MiB, but manifests/extensions/components are read with no size pre-check: a multi-GB `plugin.toml` or `.wasm` planted in `.dvoix/plugins/` OOMs or stalls the host during discovery — outside the sandbox budget model. Fix: `metadata().len()` caps (e.g. 64 KiB / 1 MiB / 32 MiB) with typed errors; bound discovered directory count.

#### PH-5 (Medium) — Epoch watchdog is caller-managed; missing tick silently disables wall-clock interruption
`host.rs:56-63`, `wasm.rs:448-449,674`. Nothing in the crate advances the epoch; the only drivers are the app's detached ticker (`main.rs:81-91`, verified present) and a test thread. Host imports don't consume guest fuel and fuel resets per call, so without a ticker a plugin can burn wall-clock via cheap host-call sequences. Fix: ship a default ticker or warn on never-advanced epoch; consider aggregate per-plugin budgets.

#### Low (5)
- **PH-6** `PluginLimits` public fields unvalidated; zero fuel/memory/epoch produce confusing quarantines instead of configuration errors. Add `validate()`.
- **PH-7** Entry-point confinement TOCTOU: canonicalize+`starts_with` at validation, re-read by path later (`manifest.rs:389-416` vs `wasm.rs:428`); a swapped symlink escapes the plugin dir (sandbox still holds). Re-check immediately before read or retain verified bytes. Component-wise `starts_with` itself is done correctly.
- **PH-8** `transform_markdown` (`wasm.rs:588-600`): unbounded host input quarantines the plugin for a host-side condition; 8 MiB outputs bypass the retained-bytes budget. Validate input up front; document/route output retention.
- **PH-9** Non-zero plugin status codes don't quarantine (`wasm.rs:706-719`); a plugin failing `init` stays callable half-initialized. Document policy; quarantine on failed init at minimum.
- **PH-10** `crash`/`spin` self-test probes are mandatory exports in the versioned `@1.0.0` WIT world (`dvoix-plugin.wit:51-57`) — contract pollution; move to a test-only world before freeze.

#### Info (3)
- **PH-11** WIT `log` level/status codes are magic `u32`s (unknown levels coerce to Error); consider WIT enums in the next api_version.
- **PH-12** Capability denials return empty results within the current call, quarantine after return — acceptable, but document so `option::none` isn't read as "note missing".
- **PH-13** Coverage gaps: memory/table-limit enforcement, deep panel JSON, symlink-escape confinement (only textual `..` tested), api_version mismatch through the host, count caps, non-zero-status policy; `duplicate_plugin_ids_keep_the_first_discovery` depends on OS directory order — sort entries in `discover` for determinism (production has the same nondeterminism).

**Positives:** defense-in-depth sandbox (fuel + epoch + StoreLimits: 64 MiB memory, 1 memory, 1 table, 10k elements, 16 instances); dual-sided capability enforcement with tested over-grant rejection; correct canonicalizing path confinement; thorough guest-output budgeting with checked arithmetic and UTF-8-safe truncation; end-to-end fault-isolation tests via a hand-written WAT component (hermetic, no cargo-component needed); `deny_unknown_fields` everywhere; honest Phase 3 caveats in docs.

### 4.5 UI Editor, Session & Preview (`dvoix-ui`: lib, session, text_area, preview, backend, declarative, theme)

Counts: **Medium 7 · Low 6 · Info 2.** Zero production floor violations (one broad crate-level allow, see UE-14).

#### UE-1 (Medium) — IME composition bypasses single-line newline normalization
`text_area.rs:410-432` vs `:832-871`. `replace_range` converts `\n`/`\r` to spaces for `InputMode::SingleLine`; `replace_and_mark_text_in_range` builds content directly with no mode match — an IME commit containing newlines injects them into the palette/rename/find inputs. **Coordinator-verified asymmetry.** Route through the same normalization.

#### UE-2 (Medium) — IME composition pollutes undo history and marks notes dirty
`text_area.rs:847,869`. Every intermediate composition update calls `push_undo()` + `emit_changed()`; each CJK keystroke becomes an undo step and a `Changed` event wired straight to `set_note_content`, so merely starting composition marks the draft dirty. **Coordinator-verified.** Defer undo/Changed until final commit (`unmark_text`).

#### UE-3 (Medium) — No caret auto-scroll or selection-follow scrolling
`text_area.rs:295-320`, `workspace_view.rs:2708-2716`. `scroll_handle()` exists but nothing scrolls it; typing past the viewport leaves the caret invisible; find-next selects off-screen matches without reveal. Daily-use editor defect.

#### UE-4 (Medium) — Editor re-shapes every line every frame; O(n) helpers per keystroke
`text_area.rs:1081-1098,445-484`. Unconditional full-buffer shaping in `prepaint`; boundary helpers iterate all graphemes; `line_column` re-counts newlines from byte 0. Degrades quadratically on large notes during drag-select/held keys. Cache shaped lines and line-start offsets.

#### UE-5 (Medium) — Unbounded full-buffer undo snapshots; O(n) eviction
`text_area.rs:398-408`. Whole-string clone per edit, cap 256, `Vec::remove(0)` eviction: up to 256 MB retained for a 1 MB note. Use `VecDeque` + coalesced/diff history.

#### UE-6 (Medium) — `set_content` emits Changed without clearing undo; stale-event cross-note risk
`text_area.rs:254-261`, `workspace_view.rs:646-659`. Undo after `set_content` can restore another note's content; the design relies on event ordering rather than an invariant (currently latent because `load_content` doesn't emit). Tag events with note/generation id (this is the structural fix for UW-H1 too).

#### UE-7 (Medium) — Preview is a partial Markdown renderer with correctness gaps
`preview.rs:95-102,213-215,274-299,352-386`. Nested lists flattened (indent hardcoded 0); `2026. was a year` parsed as ordered list; `[[x]]` inside inline code can be linkified depending on position; setext headings/inline links/images/strikethrough/escapes/tables unsupported; checkboxes render-only. Acceptable for MVP if the supported subset is documented; add parser tests.

#### Low (6)
- **UE-8** Preview/declarative element ids (`wikilink-{byte_offset}`, `declarative-list-{index}`) collide across paragraphs/lists — hover/click state confusion. Use a per-render unique counter.
- **UE-9** `offset_from/to_utf16` can round mid-surrogate-pair offsets up inconsistently; IME cursor/anchor not floored to char boundaries after updates (`text_area.rs:859-938`). Floor cursor/anchor.
- **UE-10** `session.rs:356-388` doc claims `Backend` error on watcher-start failure; code degrades gracefully with a diagnostic. Fix the doc.
- **UE-11** `session.rs:849-860` — rename fallback fabricates `"# Renamed\n"` content when plan+index both miss; should be unreachable, but silently inventing content violates the no-data-loss posture. Return an error.
- **UE-12** `save_conflict_copy` (`session.rs:704-713`) checks uniqueness only against the index; an unindexed on-disk file could be overwritten. Check disk or use create-exclusive semantics.
- **UE-13** `save_note` (`session.rs:520-537`) — `if let Ok(metadata)` silently skips conflict detection on transient metadata errors and overwrites. Treat errors as a distinct outcome.

#### Info (2)
- **UE-14** Floor status: clean production code; the crate-wide 20-lint allow (`lib.rs:1-24`) is reasoned but suppresses deny-level `struct_excessive_bools` crate-wide — narrow it. The single `as` cast is allow-scoped, clamped, sound. Mutex poisoning handled explicitly.
- **UE-15** Coverage: `session.rs` (1,303 lines) has zero co-located unit tests (covered indirectly by the strong e2e suite); **`text_area.rs` (1,206 lines: IME, UTF-16, graphemes, undo, find) has no tests at all** — the largest coverage gap in the workspace; its pure helpers are trivially headless-testable. `inline_chunks` cursor arithmetic untested.

**Positives:** clean GPUI-free `Session` + `UiBackend` seam exactly per SPEC-0001; consistently defensive UTF-8 (`floor_boundary` + checked `get` everywhere); thoughtful conflict handling (digest baselines survive reopen, SaveCopy preserves both versions, dirty-rename refused up front); preview renders untrusted content as inert elements — no HTML/URL surface; enums instead of bools throughout; honest `# Panics` docs.

### 4.6 UI Workspace View (`workspace_view.rs`, 3,681 lines)

Counts: **High 3 · Medium 9 · Low 8 · Info 5.** Zero floor violations in the file.

#### UW-H1 (High) — Pane click does not resync the shared editor: typing corrupts the wrong note's draft
`workspace_view.rs:2598-2604` + `:646-672`. One `Entity<TextArea>` is shared by the focused pane. Every focus-changing path calls `sync_editor` — except the pane `on_mouse_down`, which only calls `focus_pane` + `notify`. `active_note()` now returns the new pane's note while the editor still holds the old note's buffer; the next keystroke's `Changed` event writes the **old content into the new note's draft** and marks it dirty (silent corruption on save). **Coordinator-verified against source, including `Session::set_note_content`.** Fix: `sync_editor` + pending focus in the pane listener (mirror `activate_tab`); structurally, track the `NoteId` the editor was loaded with and reject mismatched events; regression test "focus pane B, then edit".

#### UW-H2 (High, UX dead-end) — Dirty-tab close and vault switch refuse with no save/discard path
`workspace_view.rs:722-744,456-471`. `close_tab` blocks dirty tabs with a transient status string; no discard-confirm dialog exists (`DialogMode` only NewNote/Rename); `begin_open_vault` blocks entirely on any dirty tab. Combined with H1 and undo-clearing tab switches (UW-M6), a spuriously dirty note can be impossible to discard. Add a Save/Discard/Cancel dialog or modal notice; record the deferral in the spec if intentional.

#### UW-H3 (High) — Conflict overlay invariant has holes
`workspace_view.rs:626-644,1036-1091`. Palette execution clears `overlay` before running actions; sidebar-toggle arms (`ToggleLeftSidebar`/`ToggleRightSidebar`) mutate state and refocus the editor **without** `block_for_conflict`, leaving `conflict: Some(..)` with `overlay = None` — the conflict card vanishes and the user keeps typing into a stale draft. `show_next_conflict` also clobbers non-conflict overlays and its empty-queue branch resets overlay unconditionally. Fix: derive `Overlay::Conflict` from `conflict.is_some()` at render (single source of truth) and route all overlay-clearing paths through one helper.

#### Medium (9)
- **UW-M1** `save_active` fabricates fallback path `note.md` for the conflict notice when the index lookup fails (`:759-780`) — dialog can name a different real file. Carry the last known path from the session instead.
- **UW-M2** Palette rebuilds + re-scores all entries on every render/arrow key/execute (triple rebuild per selection; `fuzzy_score` lowercases per comparison; detail matches retained but scored 0). Decorate-sort-undecorate once, cache keyed by query/mode/generation.
- **UW-M3** `render_search` runs a full vault search on **every unrelated notify** (any keystroke anywhere, 750 ms watcher ticks) while the sidebar is visible; tags/file-tree grouping also rebuilt per frame. Cache by query/index generation; debounce input.
- **UW-M4** Static panes re-parse full Markdown on every notify; preview clones the whole document per render. With split panes, typing cost is O(all other panes' documents). Memoize by (NoteId, digest).
- **UW-M5** `pending_link_query` slices the *session draft* with the *editor's* cursor; divergence (no draft, IME marked text, H1 stale buffer) makes `accept_link` silently replace the wrong span. Derive the query from the live editor buffer; unicode regression tests.
- **UW-M6** Tab switches destroy undo history and caret; core `Tab::cursor`/`set_cursor` exist but are never used by the view. Persist cursor per tab; per-note undo is the fuller fix.
- **UW-M7** `cycle_tab` minor: silent no-op under 2 tabs, obscure wraparound math, per-keypress Vec allocation. (Investigated focus consistency — verified correct.)
- **UW-M8** Plugin manager: toggle re-discovers the whole catalog synchronously; every plugin-input keystroke re-renders **all** Wasm panels on the UI thread; `plugin_inputs`/`subscriptions` never pruned and survive vault switches — stale `plugin:id` keys show another vault's plugin content (correctness bug, not just perf). Prune on refresh/vault switch, render only the affected panel, move discovery/renders off-thread.
- **UW-M9** Watcher loop polls every 750 ms for the window's lifetime; `plugin_diagnostics` grows unbounded and is cloned per render. Cap diagnostics; event-driven wakeups if the feed can support them. (Generation guard across vault switches verified correct.)

#### Low (8)
- **UW-L1** `fuzzy_score`: greedy subsequence alignment, no word-boundary bonus, detail-only matches rank 0 — mediocre ranking, panic-free.
- **UW-L2** Unchecked `+1` in `settings_down`/`palette_down` vs saturating convention elsewhere (unreachable overflow; style).
- **UW-L3** `resolve_conflict` error arm restores `conflict` but not `overlay` explicitly (consistent today only because resolution is overlay-gated); double status write on SaveCopy. Make the invariant local.
- **UW-L4** CreateLink appends `.md` case-sensitively: `foo.MD` becomes `foo.MD.md`. Normalize.
- **UW-L5** `submit_dialog`'s CreateLink arm uses the dialog input instead of the stored target; `render_create_link` has no input field — latent misroute (Enter unbound in that overlay today). Use the stored target or drop the arm.
- **UW-L6** Palette "Focus: Files" before any vault exists strands focus on an untracked handle. Guard on `vault().is_some()`.
- **UW-L7** File-tree navigation allocates the full note list per keypress. **Ordering question resolved by coordinator:** `NoteId::from_path` is the path string, so BTreeMap id order equals path order — visual/keyboard order agree today; still cache the list and sort explicitly rather than relying on the coincidence.
- **UW-L8** Wikilink completion keyboard selection is advertised but unimplemented: `link_index` is only ever reset to 0 (coordinator-verified: no increment/decrement anywhere), so keyboard users can only accept the first of up to 8 candidates. Add Up/Down actions while completions are visible.

#### Info (5)
- **UW-I1** Floor audit clean: all 6 `.unwrap()` hits in `#[cfg(test)]`; no casts/unsafe/bool params; enums for every two-state parameter; the 4 bool *fields* on `WorkspaceView` are covered by the reasoned crate-level allow.
- **UW-I2** The crate-wide allow hides `too_many_lines`/`redundant_clone` hotspots (M2–M4) — narrow per engineering-standards §1.4.
- **UW-I3** Complexity hotspots: `render_settings` ~174 lines, `new` ~131, `render` with 32 `on_action` registrations; the 3,681-line god-view should be split into palette/plugin/conflict/find child modules.
- **UW-I4** Unit tests cover only pure helpers; all flow-level bugs above are invisible to the current suite. Several are extractable as pure logic (next-index math, dialog routing) and headless-testable.
- **UW-I5** Shortcut/focus architecture otherwise well designed and verified: every declared action bound, conflict keys double-bound across contexts, single-point `flush_focus`, sidebar focus evacuation, Escape refuses conflict dismissal.

**Positives:** zero floor violations in one of the largest GPUI views reviewed against this rule set; disciplined error surfacing; solid conflict queueing/modality/resolution core (e2e-verified); watcher generation guard; off-thread vault loading with dirty guard; byte-safe slicing throughout; honest helper-level tests.

### 4.7 App Composition, Tests, Vendor Shim & Infrastructure

Counts: **Medium 3 · Low 5 · Info 2.** Zero floor violations.

#### AI-M1 (Medium) — `create_vault` bypasses the platform symlink-escape guard
`crates/dvoix-app/src/backend.rs:85-89` uses raw `std::fs::create_dir_all(root.join(".dvoix"))` while `VaultLayout::ensure_directories` exists with escape checks; a hostile `.dvoix` symlink in a freshly chosen root redirects directory creation outside the vault. The e2e `TestBackend` duplicates the pattern (`tests/app_e2e_session.rs:31-34`). **Coordinator-verified.** Route both through `VaultLayout::new(root)?.ensure_directories()`.

#### AI-M2 (Medium) — Global runtime mutex held across Wasm execution and disk discovery on the UI path
`backend.rs:292-321,146-245`. Any plugin call blocks every other backend call; worst-case ~1 s stalls per call (fuel+epoch bounded), serialized. Overview §4 says long work stays off the UI thread. Also the module-wide allow (`backend.rs:3-7`) is reasoned but broader than "smallest possible item". Execute Wasm outside the lock (take-run-reinsert or per-plugin locks); narrow the allow.

#### AI-M3 (Medium) — Roadmap claims `cargo-audit` and continuous supply-chain checks that CI does not implement
`docs/roadmap.md:77` vs `.github/workflows/ci.yml:31-76` (Linux-only; deny yes, audit absent — grep-confirmed). Multi-OS CI is explicitly deferred to v0.1.0 by workflow-and-git §7.5, so this is doc drift, not a broken gate. Also `yanked = "warn"`, `unknown-git = "warn"` in `deny.toml` never fail CI (currently moot: 0 git sources). Align wording or add an audit job; consider `unknown-git = "deny"`.

#### Low (5)
- **AI-L1** `main.rs:81-91` — epoch ticker is a detached infinite loop with no stop signal (acceptable for a binary; lives to process exit); vague constant name `DURATION` → `EPOCH_TICK_INTERVAL`. **Coordinator note: the ticker IS wired in the app**, which mitigates PH-5 for the shipped binary; the crate-level default-driver gap remains for other embedders/tests.
- **AI-L2** `UiBackend` erases all typed errors to `String` at exactly the layer that renders messages (`backend.rs:79-135`) — trait design, but defeats matchable-variant localization; future typed `BackendError`.
- **AI-L3** `main.rs:75-78` — positional-only CLI: `dvoix --help` is treated as a vault named `--help`. Fine for MVP; note for spec.
- **AI-L4** `discover_plugins` appends load-error diagnostics per rediscovery without dedup/cap (`backend.rs:171-177`) — duplicate strings accumulate for a persistently broken plugin.
- **AI-L5** `check-repo.sh` YAML gate silently degrades to SKIP+WARN without PyYAML; CI's hygiene job never guarantees YAML parsing. Install PyYAML in the hygiene job to make the gate real.

#### Info (2)
- **AI-I1** Lockfile: 789 packages, 75 multi-version (worst `windows-sys` ×5), all warn-level per policy; zero git/wildcard sources; checksums present. `tempfile = "3.27"` duplicated in three manifests instead of `[workspace.dependencies]`; stale "Plan 05" comment in `dvoix-app/Cargo.toml:30`.
- **AI-I2** Vendor shim verified sound: `zed-async-tar 0.5.0-zed` calls only `xattr::set` (registry source checked); shim `0.2.4` satisfies `^0.2`, `publish = false`, forwards to maintained `xattr 1.7.0`; `[patch.crates-io]` documented with removal trigger; lockfile resolves both versions as intended. Exemplary shim discipline.

**CI vs claimed gates:** `ci.yml` runs exactly the five DoD gates with the documented flags; PR hygiene enforces the exact 11 Conventional Commit types; Dependabot covers actions+cargo with matching prefixes. Hardening opportunities (not rule violations): action pins are major-tag only (SHA pinning would harden supply chain); `ci.yml` lacks an explicit least-privilege `permissions` block.

**Tests:** `app_e2e_session.rs` (8 tests) is genuinely strong — rename link-rewrite rollback including partial multi-file rollback via fault injection, conflict-baseline preservation on reopen, dirty deletion/rename draft preservation, all three conflict resolutions asserted against on-disk content. Gap: the real `DesktopBackend` (plugin toggle, epoch interruption, watcher feed adapter, env overrides) has no automated coverage — e2e exercises `Session` over a test double; watcher-to-session integration untested at this layer.

**Doc sync:** CHANGELOG matches the code; roadmap/overview Phase 3 status honest; only drift is AI-M3 and the Plan 05 comment.

---

## 5. Cross-Cutting Themes & Consolidated Recommendations

### 5.1 Containment (fix first, together)
PF-1 + PF-2 + AI-M1 + CD-2 + CD-5 are one theme: the vault-escape invariant is documented and partially built (`NotePath`, `ensure_inside`, `VaultPathEscape`) but not enforced at the storage, scanning, vault-creation, or Windows-path layers. Fix as one work item with a shared regression-test matrix (external dir symlink scan; symlinked parent write/remove/rename; hostile `.dvoix`; `C:note.md`, `NUL.md`, trailing dot/space).

### 5.2 Lossless-flow guarantees
CD-1 (BOM rename corruption), CD-3 (rename bypasses conflict check), UW-H1 (pane-focus draft corruption), UE-6/UW-M5 (editor/draft divergence) all break "advertised lossless" promises. Structural fix shared by three of them: make the editor track which note/generation its buffer belongs to, and make every write path verify a digest baseline.

### 5.3 Host-side plugin hardening before UI aggregation
PH-1/CI-M5 (depth-in-deserialize contract), PH-2 (command scoping), PH-3 (keymap gate) become relevant exactly when the composition root aggregates plugins into palette/panels/keymaps — i.e., now. PH-4 (disk caps) and PH-5 (default epoch driver) are cheap. Note the empirically confirmed serde_json mitigation: PH-1 is not a live abort on the shipped path, but the contract should not depend on a decoder default.

### 5.4 Index correctness & scale
CI-M1 (order-dependent link resolution) is the most important core-index correctness item: the backlink graph can silently disagree with `resolve_link`. CI-M4 (split duplicates tabs) needs an explicit invariant decision before more split-pane features land — it also interacts with UW-H1/UW-M6. CI-M2/M3 are the cheap scaling fixes for the 10k-note goal.

### 5.5 Watcher reliability
PF-3/4/5 + UW-M9: bounded batches, cross-window rename identity, overflow→rescan signal, diagnostics caps. The app should reconcile via `scan_report` on any watcher error.

### 5.6 Test coverage debt (highest-value additions)
1. `text_area.rs` pure helpers (zero tests today): UTF-16 mapping, floor_boundary, find_all, undo, single-line normalization, IME commit semantics.
2. Containment regression matrix (§5.1).
3. BOM+CRLF rename tests; external-edit+rename conflict test.
4. Deep-panel JSON, memory-limit, symlink-escape, api_version-mismatch plugin tests; deterministic discovery order.
5. Watcher: cross-window rename, overflow/error delivery, burst flush, post-startup mkdir (pins notify behavior).
6. View-seam flows extractable as pure logic: pane-focus resync, overlay/conflict invariant, dialog routing, completion selection.

### 5.7 Performance ceilings (before large vaults/notes)
UW-M2/3/4/8 (render-path recomputation), UE-4/5 (editor shaping/undo), CI-M2/M3 + CI-I3/I4 (index churn and full-scan search), CD-9 (quadratic masking), PF-3 (unbounded batches). All are cacheable or diffable keyed by query/content/index generation.

### 5.8 Governance nits
Narrow the two broad reasoned allows (ui lib.rs, app backend.rs) per engineering-standards §1.4; align roadmap supply-chain wording (AI-M3); make the YAML hygiene gate real (AI-L5); consider SHA-pinned actions and an explicit CI `permissions` block; track `proc-macro-error2` future-incompat.

---

## 6. Overall Assessment

**Verdict: high-quality Phase 3 implementation, floor-compliant, with a concentrated set of correctness/security gaps that should be fixed before Phase 3 sign-off — none requiring architectural change.** The architecture decisions (GPUI, hybrid plugin runtime, inward dependency flow, synchronous ports) are faithfully implemented; the atomic-write, conflict-tracking, sandbox, and coalescing designs are careful and genuinely well-tested on their happy paths. The gaps cluster where adversarial filesystems, external editors, IME edge states, and multi-pane focus transitions meet — precisely the areas the current suite does not reach. All six High findings have concrete, small, test-backed fixes proposed above.

Recommended Phase 3 exit additions beyond the existing manual smoke checklist: the §5.1 containment matrix, the §5.2 lossless-flow fixes, the CI-M1 link-resolution fix, and the `text_area` unit-test layer.

---

## 7. Review Process & Honesty Statement

- Seven parallel read-only review lanes (core-domain, core-index, platform, plugin-host, ui-editor, ui-workspace, app-infra) each read their full scope plus governing docs; the coordinator independently re-verified all High findings and key Medium findings against the source, resolved two open questions (notify auto-watch behavior; NoteId ordering), and **empirically adjudicated one cross-lane severity dispute** (PH-1 vs CI-M5) with a probe crate built outside the repository against the locked serde_json 1.0.156: the shipped panel-decode path fails safely at the decoder's 128-level recursion limit, so the finding is reported as a contract gap, not a live process-abort.
- All verification gates in §3 were actually executed and observed on the reviewed commit; nothing was skipped, mocked, or degraded. The only unperformed item is the manual GUI smoke checklist (no display server), which is explicitly disclosed.
- No repository file was edited, created (other than this report), or deleted during the review; `git status` was clean at start and immediately before this report was written. Toolchain repair artifacts live outside the repository in the session scratch directory.
- Findings are static-analysis findings; where behavior depends on a dependency's implementation (notify 9.0.0), the pinned source was inspected and the claim marked accordingly.
