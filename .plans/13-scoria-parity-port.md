# Plan 13 — Scoria Feature & Design Port

**Source:** [Scoria](https://github.com/ragtux/scoria) (MIT, Copyright (c) 2026 ragtux), a GPUI-native Obsidian-compatible app. A local checkout lives in `.temp/Scoria` (git-ignored). Ported code MUST keep an attribution comment (`// Adapted from Scoria (MIT, (c) 2026 ragtux)`) and the MIT notice must be added to a `THIRD_PARTY_NOTICES` file before release.

**Constraints:** Ports must fit painit's 5-crate architecture (pure logic in `painit-core`, GPUI only in `painit-ui`), the lint floor in `AGENTS.md`, and the newest gpui. Policy: painit tracks the latest Zed `main` gpui via a pinned git rev that is bumped regularly, so Scoria UI code ports with minimal changes. Scoria's extra crates map to `painit-core` modules or first-party plugins, not new top-level crates, unless an ADR says otherwise.

## Mapping

| Scoria crate / area | painit target | Wave | Status |
| --- | --- | --- | --- |
| `scoria/src/theme`, shell chrome | `painit-ui/theme/` + styling | A | Done |
| `scoria-markdown` (OFM: callouts, embeds, highlights, comments, block ids) | `painit-core/markdown.rs` | A | Done |
| `scoria-search` + `switcher.rs` (fuzzy, query language) | `painit-core/search.rs` + UI switcher | A | Done (core); UI switcher pending |
| `scoria-cache` (Obsidian link resolution) | `painit-core/index.rs` | B | Done |
| `scoria-vault` / `scoria-formats` (`.obsidian` config, `app.json`, JSON Canvas) | `painit-core::settings` (stored in `.painit/`, not `.obsidian/`) | B | Done (formats); vault wiring pending |
| `scoria-commands` (command ids, `hotkeys.json`) | `painit-core` commands + palette | B | Planned |
| `scoria-text` (buffer, selections, undo, Vim) | `painit-ui/text_area.rs` backing model in core | B | Planned |
| `scoria-suggest`, `scoria-templates` | core + UI popovers | C | Planned |
| `scoria-highlight` (Prism grammars) | `painit-core` or plugin | C | Planned |
| Backlinks, outline, tags, bookmarks, properties panes | `painit-ui` side panes | C | Planned |
| Graph view, canvas (`scoria-canvas`) | Plans 10 and 11 | C | Planned |
| `scoria-math`, `scoria-mermaid`, `scoria-pdf` | first-party plugins / ui | D | Needs ADR for deps |
| `scoria-export`, `scoria-audio`, `scoria-spell`, `scoria-paste` | later | D | Planned |
| `scoria-control`, `scoria-mcp`, `scoria-llm-mcp` | out of scope for now | — | Deferred |

Wave A runs as parallel swarm lanes (theme, markdown, search). Each later wave reuses the same pattern: one lane per disjoint crate/module.
