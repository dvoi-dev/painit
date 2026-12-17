# Vergleich: Identität und Links

[← Vergleich](README.md)

| | noura | Scoria |
|---|---|---|
| Identität | `id` im Frontmatter (Typ + ULID). "NEVER use a path as permanent object identity" (AGENTS.md) | Pfad. Obsidian-Links per Name/Pfad |
| Umbenennen | ändert nur den Titel (= Dateiname), die ID bleibt | Links in allen betroffenen Notizen werden umgeschrieben ([Feature](../scoria/features/links-und-umbenennen.md)) |
| Backlinks | MCP-Tools `links.backlinks/outgoing/unlinked`, Index | `scoria-cache`, Backlinks-Pane |
| Belege | docs/workspace-format/v1.md "Identity and revisions", "Links" | crates/scoria-cache/src/links.rs |

**Bewertung**: Wer frei wählen kann, nimmt den noura-Weg mit stabilen IDs. Der Scoria-Weg ist nötig, wenn ein fremdes, pfadbasiertes Format bedient werden muss. Ein Nachbau sollte Links in jedem Fall strukturiert mit Byte-Bereichen indexieren.
