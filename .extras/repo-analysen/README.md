# Repo-Analysen: noura und Scoria

Stand 14.12.2026 (MEZ). Beide Repos wurden nur gelesen, Klone liegen unter `/workspace/repos/noura` und `/workspace/repos/Scoria`. Alle Aussagen sind mit Dateipfaden relativ zum jeweiligen Repo belegt. Env-Variablen sind nur mit Namen genannt.

## Kurzfazit

- **noura** (lobbystack/noura): Local-first Desktop-Workspace für Notizen, Tasks, Projekte, Kalender, Diktat, Transkription und KI-Agenten ("Orbs"). Rust + egui, Fachfunktionen als Wasmtime-Plugins, Markdown-Dateien als Wahrheit, SQLite nur als Index. Optional ein E2E-verschlüsselter Sync-Server mit PostgreSQL.
- **Scoria** (RAGTUX-COM/Scoria): Nativer Obsidian-Klon in Rust auf GPUI, der Obsidian-Vaults byte-genau liest und schreibt. Keine Datenbank, kein Server, keine KI in der App, aber zwei MCP-Server.
- **Lizenz**: beide MIT, Kopieren ist also mit Copyright-Hinweis erlaubt. Bei noura stehen einzelne Teile unter Apache-2.0 (Codex). Scorias Logo und Fremd-Assets haben eigene bzw. unklare Lizenzen.
- **Interessanteste übertragbare Ideen**: (1) noura: Tool-Freigaben nach deklarierten Effekten plus KI-Run-Loop als reine Zustandsmaschine mit Budgets und Undo. (2) noura: PostgreSQL-Muster des Sync-Servers (LISTEN/NOTIFY, Rate-Limits mit DB-Uhr, Advisory Locks, gehashte Tokens). (3) Scoria: Suchsprache als AST mit "Explain" sowie Umbenennen mit Link-Rewrite.
- Beide sind Rust-Desktop-Apps. Die UI ist nicht übertragbar, Konzepte, SQL und Algorithmen dagegen schon.

## Inhalt

- [lizenz.md](lizenz.md): Lizenzfazit beider Repos
- **noura**
  - [Überblick](noura/README.md) · [Architektur](noura/architektur.md) · [Datenmodell](noura/datenmodell.md) · [Build & Konfiguration](noura/build-und-konfiguration.md)
  - Features: [Dateien & Index](noura/features/dateien-und-index.md) · [Undo & Revisionen](noura/features/undo-und-revisionen.md) · [KI-Run-Loop](noura/features/ki-run-loop.md) · [Tool-Freigaben](noura/features/tool-freigaben.md) · [Orbs](noura/features/orbs.md) · [Plugin-System](noura/features/plugin-system.md) · [MCP-Server](noura/features/mcp-server.md) · [Sync-Server/Postgres](noura/features/sync-server-postgres.md) · [Passkeys & Magic Link](noura/features/auth-passkeys-magic-link.md) · [Speech](noura/features/speech.md)
- **Scoria**
  - [Überblick](scoria/README.md) · [Architektur](scoria/architektur.md) · [Datenmodell](scoria/datenmodell.md) · [Build & Konfiguration](scoria/build-und-konfiguration.md)
  - Features: [Byte-genauer Round-Trip](scoria/features/byte-genauer-round-trip.md) · [Links & Umbenennen](scoria/features/links-und-umbenennen.md) · [Suchsprache](scoria/features/suchsprache.md) · [Bases-Ausdruckssprache](scoria/features/bases-ausdruckssprache.md) · [Markdown-Parser](scoria/features/markdown-parser.md) · [Steuer-Socket & MCP](scoria/features/steuer-socket-und-mcp.md) · [LLM-MCP](scoria/features/llm-mcp.md) · [Git-Sync](scoria/features/git-sync.md) · [Plugin-Host](scoria/features/plugin-host.md) · [Clean-Room-Methodik](scoria/features/clean-room-methodik.md) · [Weitere Features](scoria/features/weitere-features.md)
- **Vergleich**: [Übersicht](vergleich/README.md) · [Identität & Links](vergleich/identitaet-und-links.md) · [Suche](vergleich/suche.md) · [Plugins](vergleich/plugins.md) · [MCP](vergleich/mcp.md) · [Sync](vergleich/sync.md)

## Offene Fragen

1. Gibt es ein konkretes Zielprojekt oder einen Ziel-Stack, für den einzelne Features tiefer ausgearbeitet werden sollen?
2. Sollen die nur kurz gelisteten Features (Canvas, PDF, Speech-Pipeline, E2E-Protokoll sync-v2) noch im Detail dokumentiert werden?
3. Geht es um Code-Übernahme (dann Notices pflegen) oder nur um Inspiration?
