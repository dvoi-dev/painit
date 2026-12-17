# Vergleich: Suche

[← Vergleich](README.md)

| | noura | Scoria |
|---|---|---|
| Technik | SQLite FTS5 (`unicode61 remove_diacritics 2`) | eigener Matcher im Speicher |
| Anfragesprache | Text + Filter (object_type, folder, tag; crates/mcp-server/src/lib.rs SearchQuery) | volle Obsidian-Syntax: AND/OR/NOT, Phrasen, Regex, Felder, Properties |
| Testorakel | Fixtures | `Query::explain` = Obsidians "Explain search terms" |
| Skalierung | Index auf Platte, beliebig groß | gesamter Vault im Speicher (Spike-Ziel "2 s vault index", README.md Roadmap) |

**Bewertung**: Die beiden Ansätze ergänzen sich. Scorias Parser/AST eignet sich als Frontend-Syntax, ein Volltextindex wie in noura als Backend.
