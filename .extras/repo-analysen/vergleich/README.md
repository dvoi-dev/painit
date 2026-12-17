# Vergleich noura ↔ Scoria

[← Index](../README.md)

| Thema | noura | Scoria |
|---|---|---|
| Produkt | eigener Workspace mit Notizen, Tasks, Kalender, Speech, KI-Agenten | Obsidian-kompatibler Editor |
| Reifegrad | Local Alpha | Early Alpha v0.8.1 |
| UI | egui/eframe 0.37 | gpui =0.3.0 |
| Wahrheit | Dateien, eigenes Format | Dateien, Obsidian-Format byte-genau |
| Identität | stabile ID (Typ + ULID) | Pfad/Name |
| Index | SQLite FTS5, wiederaufbaubar | In-Memory-Cache |
| Markdown | comrak 0.50 | eigener Parser |
| Konfliktschutz | Revision = BLAKE3 der Datei | Byte-Bereichs-Edits, unbekannte Keys erhalten |
| Plugins | Wasmtime 48, produktiv, Erstanbieter-Features als Plugins | Wasmtime 48, experimentell |
| MCP | Domänen-Tools über die Services | GUI-Fernsteuerung + LLM-Proxy |
| KI in der App | volle Agent-Runtime | keine |
| Sync | eigener E2E-Server (SQLite/Postgres) | git-CLI |
| Server-Teil | ja (axum, sqlx) | nein |
| Tests | 4.518 Tests, Fuzz/Scale/Soak | 2.153 Tests, Round-Trip-/Parity-Gates, ~130 Probe-Skripte |
| Doku | ADRs + Architektur- und Format-Spezifikation in docs/ | Spezifikation als Obsidian-Vault docs/scoria |
| Lizenz | MIT (+ Apache-2.0-Teile) | MIT (+ Asset-Lizenzen) |

## Themen im Detail

- [Identität und Links](identitaet-und-links.md)
- [Suche](suche.md)
- [Plugins](plugins.md)
- [MCP](mcp.md)
- [Sync](sync.md)
- [Lizenz](../lizenz.md)
