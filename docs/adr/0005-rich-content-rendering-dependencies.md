# ADR-0005: Rich-Content Rendering Dependencies (Math, Mermaid, PDF)

- **Status:** Accepted
- **Date:** 2026-12-09
- **Deciders:** `@dvoi-dev`
- **Related Issues / Specs:** SPEC-0001; [ADR-0002](0002-desktop-gui-framework-selection.md); [ADR-0003](0003-plugin-architecture-and-runtime.md)

## Context

The Scoria port brings Obsidian-compatible live preview to **painit**. Scoria renders three embedded content types beyond Markdown and code:

1. **TeX math** in `$…$` and `$$…$$`, typeset with the KaTeX-compatible [RaTeX](https://github.com/erweixin/RaTeX) engine and the KaTeX font faces.
2. **Mermaid fences** in ```` ```mermaid ````, laid out by [limu](https://github.com/firede/limu-rs), a Rust port of **Pele**, the Mermaid-compatible renderer Obsidian 1.15 bundles.
3. **PDF embeds** in `![[document.pdf]]`, rasterized by [hayro](https://github.com/LaurenzV/hayro).

Each of these is a substantial domain of its own: a TeX parser and layout engine, a diagram layout engine covering 33 diagram types, and a PDF parser plus rasterizer. Writing them in-house is not a realistic MVP scope, and none of the three belongs in `painit-core`, which must stay free of rendering and graphics dependencies ([docs/architecture/overview.md](../architecture/overview.md) §1).

The question is **which crates to adopt, where the boundary sits, and what must be verified before the workspace depends on them**. This ADR records the decision; `painit-rich` implements it with the pins below.

## Decision Drivers

1. **Obsidian parity:** math should match KaTeX, Mermaid output should match Pele's observed geometry, and PDF pages should render without system fonts or external binaries.
2. **Pure-Rust, cross-platform:** no Node, browser, WebView, Ghostscript, MuPDF, or system TeX installation ([ADR-0002](0002-desktop-gui-framework-selection.md)).
3. **Boundary discipline:** `painit-core` remains UI- and rendering-free; only a dedicated render crate depends on these engines, and `gpui` only ever sees display lists, paths, text runs, and textures.
4. **License compliance:** every crate and embedded asset must fit [deny.toml](../../deny.toml), including the KaTeX font files, which are licensed separately from the Rust code.
5. **Release stability:** all three ecosystems are 0.x and move between releases; pins and upgrade probes must be deliberate.
6. **Graceful degradation:** a formula, diagram, or PDF that fails to parse must render as an inline error or source block, never crash or block the UI thread.

## Considered Options

1. **Option A — Adopt Scoria's pure-Rust engine stack in one new `painit-rich` crate (recommended).**
2. **Option B — Implement math, Mermaid, and PDF in-house.**
3. **Option C — Defer rich content and ship Markdown/code only.**
4. **Option D — Render through an embedded browser or external CLI tools.**
5. **Option E — Use SVG-producing crates plus an SVG renderer.**

## Decision

**Accepted: Option A.** Create a single `painit-rich` workspace crate (no `gpui`) with feature-gated `math`, `mermaid`, and `pdf` modules, and adopt the following crates at these pinned versions:

| Concern | Crate | Version policy | Purpose |
| --- | --- | --- | --- |
| Math | `ratex-parser`, `ratex-layout`, `ratex-types`, `ratex-font` | `=0.1.16`, all four pinned together | KaTeX-compatible parse and layout to a display list in em units |
| Math fonts | `ratex-katex-fonts` | `=0.1.16` | Embeds the KaTeX faces (SIL OFL); no system font lookup |
| Glyph raster | `ab_glyph` | `0.2` | Rasterizes KaTeX glyphs at device size and subpixel offset |
| Mermaid | `limu` | `=0.2.2` (exact) | Pele-compatible diagram scenes: shapes, paths, text runs |
| Text measurement | `harfrust` | `0.12` | HarfBuzz-compatible shaping for diagram labels |
| PDF | `hayro` | `0.10` | Pure-Rust PDF parsing and rasterization with embedded standard fonts and CMaps |

Acceptance criteria, checked against the shipped `painit-rich`:

- [x] `cargo deny check` passes with only scoped license exceptions (see below).
- [x] Each engine renders a probe corpus (Scoria's math/mermaid/PDF fixtures) without panic or unbounded blocking.
- [ ] A rasterized PDF page, a typeset formula, and a Mermaid scene are painted by GPUI at 1x and HiDPI without blur or misalignment. (Not yet verified on a display; tracked here.)
- [x] Parsing/rasterization runs off the UI thread or is bounded per frame.
- [ ] Binary size and cold-start impact are measured and recorded. (Not yet measured; tracked here.)

## Rationale

- **Coverage over effort:** RaTeX covers KaTeX's math syntax plus `mhchem`; limu covers 33 diagram types with layout tests held to Pele's own numbers; hayro embeds the 14 standard PDF fonts and CMaps so a PDF renders identically without touching system fonts.
- **Display-list boundary:** all three engines return data (glyph runs, rules, paths, raster pages), not pixels owned by a toolkit. `painit-ui` can paint them with GPUI primitives and `image` textures while `painit-rich` stays toolkit-free.
- **One crate, three features:** math, Mermaid, and PDF share text measurement, caching, and error types; separate crates would duplicate that glue and multiply CI surface. Feature gates keep a minimal build possible.
- **Proven in the source application:** Scoria already ships this stack under MIT, so the port is adaptation rather than green-field risk.

### Pros and Cons of Considered Options

#### Option A — Adopt Scoria's stack in `painit-rich`
- **Pros:** Obsidian-compatible output, pure Rust, no external binaries, clear UI boundary, known-good versions.
- **Cons:** Three 0.x dependency trees and a large embedded font set; supply-chain and license review required; Mermaid and math coverage will still trail Obsidian at the edges.

#### Option B — In-house engines
- **Pros:** Full control and no third-party license surface.
- **Cons:** Re-implementing tens of thousands of lines of TeX, Pele, and PDF logic; incompatible output is near-certain; delays the MVP by months.

#### Option C — Defer rich content
- **Pros:** Smallest dependency footprint now.
- **Cons:** Math, Mermaid, and PDF embeds are core Obsidian behaviors; deferring breaks note fidelity and the Scoria parity target.

#### Option D — Browser or external tools
- **Pros:** Broadest format coverage with little Rust code.
- **Cons:** Violates the no-WebView and pure-Rust constraints of [ADR-0002](0002-desktop-gui-framework-selection.md); external binaries add packaging and security burden.

#### Option E — SVG-producing crates plus an SVG renderer
- **Pros:** Reuses one renderer for diagrams and math.
- **Cons:** Scoria's chosen engines produce display lists/scenes with better text integration; adding an SVG rasterizer duplicates `resvg`/`tiny-skia` weight and loses live theme colors.

## Consequences

### Positive

- Rich content stays outside `painit-core` and outside `painit-ui`'s state model.
- One crate owns parsing, caching, and degradation policy, giving the UI a small, testable surface.
- Pinned versions make upgrades explicit and reproducible.

### Negative / Trade-offs

- **License exception required:** the `ratex-katex-fonts` crate embeds the KaTeX font files, which are **SIL OFL 1.1**, not on the current [deny.toml](../../deny.toml) allowlist. [deny.toml](../../deny.toml) grants a scoped exception for that crate, with the OFL notice and license text in `assets/` and the third-party notices. OFL permits embedding and redistribution but requires the license and copyright notice to travel with the fonts; the fonts must not be sold on their own.
- **0.x churn:** limu is pinned exactly (`=0.2.2`); RaTeX's four crates must move together; hayro's API is still evolving. Each upgrade needs the probe corpus rerun.
- **Binary size and compile time** grow with the embedded fonts and the PDF/Mermaid engines; the feature gates and size budget must be enforced.
- **Coverage gaps remain:** MathJax extensions (`\require`, `\newcommand` across formulas) and Mermaid syntax outside Pele's subset will fail to parse and must degrade to source text or an error card.

### Follow-Up Actions

- [x] Audit the full dependency tree and licenses with `cargo deny check`; add only the scoped `ratex-katex-fonts` exception if the font files are reported.
- [x] Add `crates/painit-rich` to the workspace with `math`, `mermaid`, and `pdf` features, and update [docs/architecture/overview.md](../architecture/overview.md) and [crates/README.md](../../crates/README.md).
- [x] Port Scoria's math/mermaid/PDF probe fixtures.
- [ ] Record pass/fail plus timings for the probe corpus. (Pass/fail is covered by `painit-rich` tests; timings are not yet recorded.)
- [x] Add a third-party notices file covering RaTeX, KaTeX fonts, limu, harfrust, ab_glyph, and hayro.
- [ ] Measure binary size and cold-start time with all three features enabled.
- [x] Define the degradation contract for parse failures and oversized documents in the preview specification ([docs/architecture/overview.md](../architecture/overview.md) §4 and the `painit-rich` crate docs).
- [x] Run `./scripts/check-repo.sh` before requesting review.
