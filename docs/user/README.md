# painit User Guide

**painit** is a local-first Markdown note-taking desktop application. It keeps
a folder of Markdown files (a **vault**) on your disk, reads and writes it
directly, and never requires an account or a network connection. The
application is written in pure Rust. Linux (Wayland and X11) comes first;
Windows and macOS are kept possible.

This guide describes what painit can do and where its
settings live. For build instructions and project governance, start at the
[repository README](../../README.md); for the architecture and accepted
decisions, see the [documentation hub](../README.md) and [ADR-0005](../adr/0005-rich-content-rendering-dependencies.md).

## Guide map

| Page | What it covers |
| --- | --- |
| [Getting started](getting-started.md) | Opening or creating a vault, the workspace layout, and `.painit`/`.obsidian` settings |
| [Themes and CSS snippets](themes.md) | Installing vault themes, writing theme CSS, and toggling CSS snippets |
| [The Files pane](files.md) | File explorer sorting, creation, copy paths, search in folder, and open/reveal actions |
| [Vaults, diagnostics, and encryption](vaults.md) | Switching vaults, recent-vault list, vault health check, and age encryption for notes and folders |
| [Backup and export](backup-and-export.md) | ZIP vault backup and restore, whole-vault static HTML export, and the matching CLI commands |
| [Editing notes](editing.md) | Source mode, Reading view, Live Preview, smart lists, tables, and Vim mode |
| [Popout windows](popouts.md) | Opening a note in its own window and which views stay in the main window |
| [Workspace windows](windows.md) | Multiple tabbed workspaces, split panes, and moving tabs between windows |
| [Markdown and rich content](markdown.md) | Links, embeds, callouts, tags, footnotes, math, and Mermaid diagrams |
| [Search and commands](search-and-commands.md) | Full-text search syntax, the quick switcher, and the command palette |
| [CLI and MCP access](agent-access.md) | Structured `search`, `backlinks`, `frontmatter`, and Bases queries plus opt-in note and property writes from the local CLI or an MCP server while the app is running |
| [Graph view](graph.md) | The global and local graph, filters, display settings, and forces |
| [Canvas](canvas.md) | `.canvas` files, cards, connections, groups, and canvas gestures |
| [Bases](bases.md) | `.base` files, views, filters, formulas, and editing properties |
| [PDF](pdf.md) | The PDF viewer, annotations, page embeds, zooming, and the outline |
| [Plugins](plugins.md) | Plugin discovery, declarative themes/keymaps/snippets, Wasm plugins, capabilities, keychain secrets, and plugin settings |
| [Slides](slides.md) | Presenting a note as slides, controls, and shortcuts |
| [File recovery](file-recovery.md) | Local history snapshots: settings, opening, previewing, restoring, and deleting |
| [Git manager](git.md) | The default-on Git core plugin: repository status, committing changes, per-note version history, diffs, and restoring a version |
| [Keyboard shortcuts](hotkeys.md) | Fixed editing keys, the command catalog, Settings → Hotkeys editing, and `hotkeys.json` overrides |
| [Accessibility](accessibility.md) | Screen reader support, keyboard focus traversal, and visible focus |

## Conventions used here

- **`Mod`** means `Ctrl` on Linux and Windows and `Cmd` on macOS.
- Paths such as `app.json` are relative to a vault's root folder;
  Obsidian vaults use `.obsidian/` instead of `.painit/`.
- A **note** is a `.md` file in the vault. Files with other extensions open
  in their own views (PDF) or as cards when embedded.
- Commands and keys named in this guide are the ones the desktop shell
  currently registers. The full Obsidian-compatible command catalog is
  larger; see [Keyboard shortcuts](hotkeys.md) for the distinction.

## Status

painit is still pre-1.0, so defaults and command coverage can still change.
The [roadmap](../roadmap.md) lists what is still to come.
