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
| `scoria-highlight` (Prism grammars) | `painit-core` or plugin | C | Done (core: tokenizer, all grammars, and post-tokenize hooks) |
| `scoria/src/reading`, `preview`, `hover_preview` | `painit-ui/src/preview.rs` | C | Done (reading view; hover card entry point) |
| `scoria/src/title_field.rs`, `inline_field.rs` | `painit-ui/src/{title_field,inline_field}.rs` | C | Done (inline rename model and GPUI field) |
| `scoria/src/media.rs` | `painit-ui/src/media.rs` + reading embeds | C | Done (size hints, remote images, media cards; no audio backend) |
| `scoria/src/help.rs` | `painit-ui/src/help.rs` | C | Done (Help card rows and renderer) |
| Backlinks, outline, tags, bookmarks, properties panes | `painit-ui` side panes | C | Planned |
| Graph view, canvas (`scoria-canvas`) | Plans 10 and 11 | C | Planned |
| `scoria-math`, `scoria-mermaid`, `scoria-pdf` | `painit-rich` (engines) + `painit-ui/src/rich/` (painting) per [ADR-0005](../docs/adr/0005-rich-content-rendering-dependencies.md) | D | In progress (math ported; Mermaid/PDF lanes underway) |
| `scoria-paste` | `painit-core::paste` | D | Done |
| `scoria-export`, `scoria-audio`, `scoria-spell` | none | — | Out of scope (owner decision 2026-12-09) |
| `scoria-control`, `scoria-mcp`, `scoria-llm-mcp` | out of scope for now | — | Deferred |

Wave A runs as parallel swarm lanes (theme, markdown, search). Each later wave reuses the same pattern: one lane per disjoint crate/module.

## Highlighter port status

`painit-core::highlight` ports Scoria's Prism tokenizer and every grammar Scoria ships: apacheconf, arduino, bash, batch, c, clike, clojure, cmake, coffeescript, cpp, crystal, csharp, css, csv, d, dart, diff, docker, elixir, elm, erlang, fortran, fsharp, git, glsl, go, graphql, groovy, haskell, hcl, ini, java, javascript, json, json5, jsx, julia, kotlin, latex, less, lisp, lua, makefile, markdown, markup (`html`/`svg`/`mathml`), matlab, nasm, nginx, nim, nix, objectivec, ocaml, pascal, perl, php, powershell, prolog, properties, protobuf, python, r, racket, regex, ruby, rust, sass, scala, scheme, scss, shell-session, solidity, sql, swift, systemd, tcl, toml, tsx, typescript, vbnet, verilog, vhdl, vim, wasm, xml, yaml, and zig.

The post-tokenize hooks (PHP-in-markup, JSX text handling, and fenced-Markdown body highlighting) are ported in `painit-core::highlight::hooks`.

## Reading view port status

`painit-ui/src/preview.rs` ports Scoria's reading view to painit's AST and theme. It parses frontmatter-stripped Markdown into `ParsedMarkdown`, hides `%%comments%%` outside code, and renders headings, paragraphs, rules, blockquotes, foldable callouts, nested and task lists, pipe tables, footnote sections, fenced code with Prism highlighting, and note/image embeds. Inline support covers code, bold, italic, strikethrough, coloured highlights, tags, wikilinks with heading/block subpaths, Markdown links, images, footnote references, and block refs. `render_parsed_markdown_scaled` keeps the existing workspace call signature; `render_parsed_markdown_with` and the `EmbedResolver` trait add vault-backed note/image embeds, and `render_hover_preview` provides the hover card.
