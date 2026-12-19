# CLI and MCP access for AI agents

painit exposes a small read-only query interface for local agents while the
desktop app is running. It answers from the window's live vault index, so
search results, backlinks, frontmatter, and Bases views match what is on
screen, including open notes. Nothing listens when painit is closed: the
commands below talk to the running window over the same private per-vault
socket used for single-instance handover, and fail with a clear message when
no window is open.

## Turning access off

Agent access is enabled by default per vault. Turn it off in **Settings →
General → Local CLI and MCP access** (the `cliEnabled` key in
`.painit/app.json`). While it is off, every CLI query and MCP tool call for
that vault returns a "disabled in Settings" error; the single-instance
handover that opens notes and URIs keeps working, and turning access back on
takes effect for the next query without restarting painit.

## Command line

```text
painit search [options] <query>
painit backlinks [options] <note>
painit frontmatter [options] <note>
painit bases list [options]
painit bases query [options] <base>
painit mcp [--vault <path|name>]
```

Every query command accepts:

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
```

Search options are `--tag <tag>` (repeatable), `--limit <n>` (default `50`,
`0` for unlimited), and `--case-sensitive`. `bases query` takes `--view
<name|index>` and defaults to the first view; a missing `.md` or `.base`
extension is implied.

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

The server exposes five tools, each with an optional `vault` argument that
overrides `--vault` for that call:

| Tool | Arguments | Returns |
| --- | --- | --- |
| `search` | `query`, `tags?`, `limit?`, `case_sensitive?` | Ranked hits with path, title, field, score, line, and snippet |
| `backlinks` | `note` | Incoming links with source, line, snippet, heading, block, embed flag, and link text |
| `frontmatter` | `note` | Typed title, aliases, tags, and remaining properties |
| `bases_list` | none | Vault-relative `.base` paths |
| `bases_query` | `base`, `view?` | Columns, rows, cells (text, kind, value), groups, and view metadata |

Tool results carry both a readable JSON text block and MCP
`structuredContent`. If no painit window is running for the selected vault,
each tool call returns an `isError` result explaining that the app must be
started first; `tools/list` itself always works.

The interface is read-only: it never writes notes, changes settings, or opens
tabs. It does not open a network port; the socket lives in the per-user
runtime directory (`$XDG_RUNTIME_DIR/painit` on Linux).
