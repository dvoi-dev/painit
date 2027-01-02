# ADR-0013: PDF Annotation Sidecar

- **Status:** Accepted
- **Date:** 2026-12-29
- **Deciders:** `@dvoi-dev`
- **Related:** [ADR-0005](0005-rich-content-rendering-dependencies.md), [ADR-0007](0007-persistent-index-cache.md)

## Context

The PDF viewer lets a reader highlight text and attach notes to it, list the
highlights in an annotation sidebar, and insert a quote with a selection link
into a Markdown note. Those annotations have to survive closing the tab,
reopening the vault, and syncing the vault between machines.

`painit-rich` reads PDFs with hayro, which is a parser and rasterizer only.
The viewer never rewrites the original PDF, and it should not start doing so:
PDF files are often signed or shared, and a failed rewrite would damage the
document the annotations belong to.

## Decision Drivers

- **Pure-Rust and no new dependencies:** the format uses `serde_json`, already
  a `painit-core` dependency.
- **Strict crate boundaries:** the model and format live in `painit-core`;
  `painit-ui` reads and writes the file through `VaultFiles` and
  `UiBackend::replace_file`, never through platform crates.
- **Vault sync:** annotations should travel with the PDF through Git, cloud
  sync, and folder moves without extra configuration.
- **Stable anchoring:** a highlight names the same text items and UTF-16
  offsets as a `selection=` link, which the viewer already resolves.
- **Tolerance:** a damaged or oversized file must not stop the PDF from
  opening.

## Considered Options

1. **Option 1 — Write the annotations into the PDF itself**
2. **Option 2 — JSON sidecar next to the PDF (`<name>.pdf.annotations.json`)**
3. **Option 3 — JSON files in the vault configuration directory keyed by path**

## Decision

Adopt **Option 2**: one JSON sidecar beside each annotated PDF, named
`<file>.annotations.json` (for example `paper.pdf.annotations.json`).

`painit-core::pdf_annotations` owns the schema and store operations:

```json
{
  "version": 1,
  "annotations": [
    {
      "id": 1,
      "page": 0,
      "selection": {
        "startItem": 0,
        "startOffset": 2,
        "endItem": 4,
        "endOffset": 3
      },
      "text": "quoted text",
      "note": "what it means",
      "createdMs": 1767000000000,
      "modifiedMs": 1767000000000
    }
  ]
}
```

- `page` is zero-based; `selection` is zero-based text item numbering with
  UTF-16 offsets, the same encoding as `selection=a,b,c,d` in a PDF link.
- `text` caches the quoted text so the sidebar and quote insertion do not
  need the page's text items; `note` is optional.
- Missing `note`, `createdMs`, `modifiedMs`, and `version` take defaults, and
  unknown keys are ignored. A file over 4 MiB or one that fails to parse is
  reported at the top of the annotation sidebar, and the PDF opens with an
  empty annotation list. Such a file is never replaced: while it cannot be
  read, highlights stay in memory and the error stays on screen, so earlier
  annotations this session never saw are not lost.

The viewer reads the sidecar on its background document load and writes it
through `UiBackend::replace_file`. Because the sidecar sits beside the PDF,
moving or renaming a folder moves it with the document.

## Rationale

A sidecar keeps the user's PDF untouched and needs no PDF writer, while
putting the annotations where the vault already syncs files. Keying the file
by the PDF's name avoids a path index that would break when a folder moves,
and the shared `selection=` encoding reuses the text-item resolution the
viewer already has for links.

### Pros and Cons of Considered Options

#### Option 1 — Write the annotations into the PDF itself
- **Pros:** one file; visible to other PDF readers.
- **Cons:** requires a PDF writer, mutates files users may sign or share,
  and a failed write can corrupt the document.

#### Option 2 — JSON sidecar next to the PDF
- **Pros:** original PDF stays byte-for-byte unchanged; syncs with the vault;
  moves with the file; simple to parse and test in `painit-core`.
- **Cons:** adds a file to the vault folder; a future PDF file rename must
  move the sidecar too; Obsidian does not read painit's annotations.

#### Option 3 — JSON files in the vault configuration directory
- **Pros:** no extra files beside the PDF.
- **Cons:** annotations are keyed by a vault-relative path that breaks on
  renames and folder moves; sync tools that ignore dot directories lose them.

## Consequences

### Positive
- Annotations persist across sessions and sync with the vault.
- The original PDF is never modified.
- The format and store operations are headless and covered by `painit-core`
  tests.

### Negative / Trade-offs
- The vault shows one extra `.annotations.json` file per annotated PDF.
- Text item numbering must stay stable for a highlight to keep marking the
  same text when the PDF itself is replaced.
- Renaming a PDF file (not yet offered for external files) would have to move
  its sidecar.

### Follow-Up Actions
- [ ] Move the sidecar when PDF files become renameable.
- [ ] Consider refreshing annotations when the sidecar changes on disk.
- [ ] Remove the sidecar when the last annotation is deleted.
- [ ] Reconcile two windows on the same vault; today the last save wins and
  can drop the other window's annotations.
