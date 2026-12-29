# CLI and MCP access for AI agents

painit exposes a local query and write interface for agents while the desktop
app is running. Queries answer from the window's live vault index, so search
results, backlinks, frontmatter, and Bases views match what is on screen,
including open notes. Nothing listens when painit is closed: the commands
below talk to the running window over the same private per-vault socket used
for single-instance handover, and fail with a clear message when no window is
open.

## Turning access off and writes on

Read access is enabled by default per vault. Turn it off in **Settings →
General → Local CLI and MCP access** (the `cliEnabled` key in `app.json`).
While it is off, every CLI query and MCP tool call for that vault returns a
"disabled in Settings" error; the single-instance handover that opens notes
and URIs keeps working, and turning access back on takes effect for the next
query without restarting painit.

Writes are a separate per-vault opt-in, off by default. Turn them on in
**Settings → General → Local CLI and MCP writes** (the `cliWriteEnabled` key
in `app.json`). Until it is on, `create`, `append`, `update`, `property`, and
the MCP write tools return a "writes are disabled in Settings" error. Read
access must be on for writes to work too.

## Command line

```text
painit search [options] <query>
painit backlinks [options] <note>
painit frontmatter [options] <note>
painit bases list [options]
painit bases query [options] <base>
painit create [options] <note>
painit append [options] <note>
painit update [options] <note>
painit property set [options] <note> <key> <value>
painit property remove [options] <note> <key>
painit capture [options] <text>
painit mcp [--vault <path|name>]
```

Every query and write command accepts:

- `--vault <path|name>` chooses the open vault by folder path or window folder
  name. Without it, the most recently used open vault answers.
- `--json` prints the structured result as JSON instead of the short text
  summary.

Examples:

```bash
painit search "incremental index" --tag performance --limit 10 --json
painit backlinks "Project plan" --json
painit frontmatter "Daily/2026-12-19" --json
painit bases list --json
painit bases query "Projects.base" --view Board --json

painit create Inbox/Todo --content "- call the bank\n" --property status=open
painit append Inbox/Todo --content "- buy milk\n"
painit update Inbox/Todo --content "# Todo\n"
painit property set Inbox/Todo status done
painit property remove Inbox/Todo status
painit capture "Call the bank tomorrow"
```

Search options are `--tag <tag>` (repeatable), `--limit <n>` (default `50`,
`0` for unlimited), and `--case-sensitive`. `bases query` takes `--view
<name|index>` and defaults to the first view; a missing `.md` or `.base`
extension is implied.

Write commands also accept:

- `--dry-run` checks the path and reports the change and a preview without
  writing anything or adding a local-history snapshot.
- `--content <text>` is the note text for `create`, `append`, and `update`;
  `update --content ""` clears a note.
- `--property <key=value>` sets a frontmatter property on `create`
  (repeatable). Values are parsed as JSON when valid (`3`, `true`,
  `["a","b"]`) and otherwise stored as text; an empty value is an empty
  property.

`property set` parses its value the same way. Quote JSON strings to force
text: `painit property set Note title '"123"'`.

### Write behaviour

- **Path checks.** Note paths must be vault-relative Markdown paths outside
  hidden or internal folders such as `.git`, `.painit`, and `.obsidian`.
  Traversal (`..`), absolute paths, non-Markdown files, and symlinks that
  would leave the vault are refused. `create` refuses a path that already
  holds a file or indexed note.
- **Local-history snapshots.** Before `append`, `update`, `property set`, and
  `property remove` change an existing note, the earlier text is saved to
  [local history](file-recovery.md), so the change can be restored from File
  recovery. `create` has no earlier text to snapshot.
- **Open notes.** A write updates the live index and any clean open editor.
  If the note has unsaved edits in the window, the write is refused with a
  message asking to save first. `create` does not open a new tab.
- **No-op writes.** Setting a property to its current value, or updating a
  note to the text it already has, reports `"changed": false` without writing
  or snapshotting.

### Results

- **search** returns `{ "vault", "hits": [{ "path", "title", "score",
  "matched_field", "line", "snippet" }] }`.
- **backlinks** returns `{ "vault", "note", "backlinks": [{ "source_path",
  "source", "line", "snippet", "heading", "block_id", "embed", "link_text" }] }`.
- **frontmatter** returns `{ "vault", "path", "title", "aliases", "tags",
  "has_frontmatter", "properties" }`, with all remaining YAML keys under
  `properties`.
- **bases list** returns `{ "vault", "bases": ["...base", ...] }`.
- **bases query** returns the selected view's `columns`, flattened `rows`
  (each with its note `path` and `cells`), `groups`, `all_groups`, `limited`,
  and `unknown_kind`, plus the base's `views` and the selected view name.
- **write commands** return `{ "vault", "path", "action", "dry_run",
  "changed", "snapshot", "bytes" }`. Property actions also include `"key"`.
  A dry run adds `"preview"` with the resulting text.

## MCP server

`painit mcp` is a Model Context Protocol server on stdin/stdout. Configure
your MCP client to launch it, optionally naming the vault:

```json
{
  "mcpServers": {
    "painit": {
      "command": "/path/to/painit",
      "args": ["mcp", "--vault", "Notes"]
    }
  }
}
```

The server exposes ten tools, each with an optional `vault` argument that
overrides `--vault` for that call:

| Tool | Arguments | Returns |
| --- | --- | --- |
| `search` | `query`, `tags?`, `limit?`, `case_sensitive?` | Ranked hits with path, title, field, score, line, and snippet |
| `backlinks` | `note` | Incoming links with source, line, snippet, heading, block, embed flag, and link text |
| `frontmatter` | `note` | Typed title, aliases, tags, and remaining properties |
| `bases_list` | none | Vault-relative `.base` paths |
| `bases_query` | `base`, `view?` | Columns, rows, cells (text, kind, value), groups, and view metadata |
| `create_note` | `note`, `content?`, `properties?`, `dry_run?` | Writes a new note; refuses existing files and unsafe paths |
| `append_note` | `note`, `content`, `dry_run?` | Appends text after snapshotting the earlier text |
| `update_note` | `note`, `content`, `dry_run?` | Replaces text after snapshotting the earlier text |
| `set_property` | `note`, `key`, `value`, `dry_run?` | Sets a frontmatter property, adding the block when missing |
| `remove_property` | `note`, `key`, `dry_run?` | Removes a property, and the block when it was the last one |

Property values are JSON: strings, numbers, booleans, arrays of scalars, or
`null` for an empty property. Nested objects are refused. Write tools need
Local CLI and MCP writes enabled for the selected vault.

Tool results carry both a readable JSON text block and MCP
`structuredContent`. If no painit window is running for the selected vault,
each tool call returns an `isError` result explaining that the app must be
started first; `tools/list` itself always works.

The socket does not open a network port; it lives in the per-user runtime
directory (`$XDG_RUNTIME_DIR/painit` on Linux).

## Quick capture

`painit://new?text=...` creates a note from text in one step. The text becomes
the note body, and the first non-empty line becomes the note name after
Markdown markers and filename-reserved characters are cleaned. When a note
with that name already exists, a numbered suffix is added (`Buy milk 2.md`),
so quick capture never changes an existing note.

```text
painit://new?text=Buy%20milk
painit://new?vault=Notes&text=Call%20the%20bank%20tomorrow
painit://new?name=Inbox&text=Call%20the%20bank
painit://new?text=Quick%20note&silent
```

With `name` or `path`, the note uses that name and `text` is its body; without
either, the name comes from the text. `silent` writes the note without opening
it. Give either `content` or `text`, not both. Like every `new` URI, an
existing note is never changed without the `append`, `prepend`, or `overwrite`
flags, and a link from a web page that asks to change an existing note still
asks for confirmation.

The matching command line actions are:

```bash
painit capture "Buy milk"
painit capture --vault Notes "Call the bank tomorrow"
painit new "Buy milk"
```

They build the same `painit://new?text=...` request and hand it to the running
window (or launch painit when none is open), so the note is created and opened
the same way as a followed link.
