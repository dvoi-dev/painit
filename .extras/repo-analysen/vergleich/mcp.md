# Vergleich: MCP

[← Vergleich](README.md)

| | noura | Scoria |
|---|---|---|
| Bibliothek | rmcp 3.1 (Makros `#[tool]`) | eigenes JSON-RPC über stdio (rpc.rs) |
| Zweck | Daten-/Domänen-Tools für externe KI | GUI fernsteuern (Tests, Aufnahmen) + lokales LLM als Werkzeug |
| Tools | workspace.search/read, notes.create/update, links.*, Plugin-Tools | 27 Socket-Methoden als Tools; llm_models/generate/digest |
| Schemaquelle | Rust-Typen (`Parameters<SearchParams>`) | Methodentabelle `METHODS` |
| Rückfragen | keine pro Call | – |

**Bewertung**: Für eine Anwendung, die KI Zugriff auf Fachdaten geben soll, passt das noura-Modell. Das Scoria-Modell ist Test-Automatisierung. Beide teilen das Prinzip: keine doppelte Logik, nur ein Adapter.
