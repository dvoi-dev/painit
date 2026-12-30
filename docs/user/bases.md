# Bases

A `.base` file is a database-style view over the notes in a vault. The file
itself is YAML; the Bases tab renders it as a table, cards, a list, a kanban
board, or a chart and lets you edit note properties in place in the editable
layouts.

Create a `.base` file in your vault (for example `Books.base`) and open it from
the Files pane. Every view in the file is a tab at the top of the Bases tab;
**Reload** re-reads the vault, and an edited cell writes through to the note's
frontmatter immediately.

## A first `.base`

```yaml
filters:
  and:
    - 'file.hasTag("book")'
    - 'status != "done"'
formulas:
  title: file.name
properties:
  status:
    displayName: Status
  rating:
    displayName: Rating
views:
  - type: table
    name: Reading list
    order: [file.name, status, rating]
    sort:
      - property: rating
        direction: DESC
  - type: cards
    name: Covers
    order: [file.name, rating]
```

The top-level keys are `filters`, `formulas`, `properties`, `summaries`,
`views`, `newItemFolder`, and `newItemTemplate`. Unknown keys are preserved.

## Filters

A filter is a string expression or a group with exactly one of `and`, `or`, or
`not`:

```yaml
filters:
  and:
    - 'status != "done"'
    - or:
        - 'rating >= 4'
        - 'file.hasTag("favourite")'
    - not:
        - 'file.hasTag("archive")'
```

Expressions use note properties (`status`, `rating`), file metadata
(`file.name`, `file.path`, `file.ext`, `file.folder`, `file.hasTag(...)`),
formula results, and functions such as `values.mean()`, `values.sum()`, and
date/number helpers. A value that cannot be evaluated leaves the row out of
the filtered result rather than failing the whole view.

`file.name` is the note's name without `.md` (other files keep their
extension), and `file.folder` of a file at the vault root is `/`.

A frontmatter string written as `YYYY-MM-DD`, optionally followed by a time,
is a date: `due.year`, `due - today()` and `due + "1 week"` work on it. A
property declared as text, list, tags, or aliases in `types.json`
stays a string, as does a time with a zone such as `Z` or `+02:00`.

## Formulas and summaries

`formulas` names computed properties:

```yaml
formulas:
  ppu: '(price / weight).toFixed(2)'
summaries:
  average: values.mean().round(2)
```

A formula result becomes a property named `formula.<name>`, usable in `order`,
`sort`, `groupBy`, and filters. `summaries` names aggregate functions that a
column's summary row can show.

## Views

`views` is a list; each view has a `type` and a `name`. Supported types:

- **`table`** – columns from `order`, optional `sort`, `groupBy`, `limit`,
  `rowHeight`, and `columnSize`.
- **`cards`** – `cardSize`, `image`, `imageFit`, and `imageAspectRatio`.
- **`list`** – `markers`, `separator`, and the indent-properties toggle.
- **`kanban`** – `columnWidth`, `image`, `imageFit`, and
  `imageAspectRatio`; cards are grouped by a property.
- **`chart`** – `chartType` (`bar`, `line`, or `pie`), `x`, `y`, and
  `aggregate` (`sum`, `mean`, `count`, `min`, or `max`).

A view can also set `order`, `sort`, `groupBy`, and `limit`:

```yaml
views:
  - type: table
    name: By status
    order: [file.name, status, formula.title]
    groupBy:
      property: status
      direction: ASC
    sort:
      - property: file.name
        direction: ASC
```

## Chart views

A chart view plots one numeric property (`y`) over a category (`x`):

```yaml
views:
  - type: chart
    name: Ratings by status
    chartType: bar
    x: status
    y: rating
    aggregate: mean
```

`chartType` defaults to `bar`; `line` and `pie` draw the same points in those
shapes. `x` defaults to the view's `groupBy` property, then its first column.
`y` defaults to the first numeric column other than `x`; when the view has no
numeric column it counts the rows in each category. `aggregate` defaults to
`sum` and combines the rows that share an `x` value; rows without a finite
number for `y` are skipped. `sort`, `limit`, and filters apply to the rows
before they are folded into points, so the chart shows the same result set as
the table view. A pie chart drops points with zero or negative values and says
so when nothing positive remains.

Charts are read-only: clicking a point does not edit a note. The other
layouts' keys are left in the file when a view's `type` changes, and the chart
keys are preserved the same way.

## Editing

- Click a view's tab to switch views.
- Click a table cell to edit it in place; checkbox cells toggle. In cards and
  list views, click a title or any property value to edit that same cell.
- In a kanban view, drag a card to another column. painit writes the target
  column's value to the view's `groupBy` property, so the card moves on the
  next read and in Obsidian too. Boards grouped by a file property or a
  formula show their groups, but cards cannot be moved between them.
- Dotted property ids such as `note.meta.status` read and write the nested
  `meta: { status: ... }` mapping. Nested edits replace only the leaf value;
  comments, key order, and quoting elsewhere in the note are left alone.
- The change is written to the note's YAML frontmatter through the surgical
  property editor, so comments and formatting elsewhere in the note are left
  alone.
- An open or embedded base follows changes to its notes and to its `.base`
  file. A cell whose note changed since it was shown is not written over.
- `Reload` rebuilds the rows from the vault.

## Selecting and copying cells

In a table view, click a cell to place the cursor on it. `Shift+click` or
`Shift+arrows` extend a rectangular range, `Ctrl+A`/`Cmd+A` selects the group,
and a plain arrow, plain click, or `Escape` collapses the range. A selection
stays inside the group its cursor is in.

`Ctrl+C`/`Cmd+C` copies the range as tab-separated text with no header.
`Ctrl+V`/`Cmd+V` fills the range from a single value or places a block at its
top-left corner: text from another program is written as strings, while cells
copied from painit keep their property types. `Delete` or `Backspace` empties
every editable cell in the range. Name, `file.*`, and formula columns are never
changed by a paste or Delete.

`Ctrl+Z`/`Cmd+Z` undoes the last cell edit (a paste, a Delete, a typed cell,
or a checkbox) and `Ctrl+Shift+Z`/`Cmd+Shift+Z` redoes it. One step covers
every note the action wrote, restores the note's exact bytes when it was not
changed since, and keeps a body edit made after the action while restoring the
frontmatter. A note whose frontmatter changed since is left alone. The
selection moves back with the step, and a new edit clears the redo stack.

## File columns

`file.backlinks` lists the notes that link to each row, resolved through the
vault index, and `file.ctime` reports the best creation time the filesystem
provides (falling back to the modified time when a birth time is unavailable).
Cards and kanban boards also draw the `image` property named by the view, using
`imageFit` and `imageAspectRatio`.
