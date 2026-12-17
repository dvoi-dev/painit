# noura – Überblick

[← Index](../README.md) · [Architektur](architektur.md) · [Datenmodell](datenmodell.md) · [Build & Konfiguration](build-und-konfiguration.md)

- **Repo**: https://github.com/lobbystack/noura, lokal unter `/workspace/repos/noura`
- **Analysierter Stand**: Commit `5f1ab352` vom 14.12.2026, 15:26 MEZ

## Zweck

"The open workspace for humans and AI" (README.md): eine **local-first Desktop-App**, die Notizen, Tasks, Projekte, Kalender, Diktat, Meeting-Transkription und KI-Agenten ("Orbs") in **einem normalen Ordner mit Markdown-Dateien** zusammenführt. Der Kern ist klein und in Rust geschrieben. Die Fachfunktionen laufen als WebAssembly-Plugins. Ein Sync-Server ist optional und Ende-zu-Ende-verschlüsselt. Status laut README: Local Alpha.

## Tech-Stack (Belege: Cargo.toml, rust-toolchain.toml, package.json)

| Bereich | Technik | Version | Beleg |
|---|---|---|---|
| Sprache | Rust | 1.99.1 (gepinnt) | rust-toolchain.toml |
| Desktop-UI | egui / eframe (wgpu) | 0.37 | Cargo.toml Z. 145–146 |
| Plugins | wasmtime (Component Model), wit-bindgen | 48.0.11 / 0.63 | Cargo.toml Z. 270, 273 |
| Lokaler Index | rusqlite (bundled, FTS5) | 0.37 | Cargo.toml Z. 239 |
| Server-HTTP | axum, hyper, tokio | 0.8.9 / 1 / 1 | Cargo.toml Z. 60, 128, 258 |
| Server-DB | sqlx (PostgreSQL) bzw. SQLite | 0.9 | Cargo.toml Z. 252 |
| KI-Provider | genai | =0.7.5 | Cargo.toml Z. 162 |
| MCP | rmcp | 3.1 | Cargo.toml Z. 241 |
| CRDT | yrs (gepatchte Kopie unter crates/collab-sandbox-guest/vendor/yrs) | =0.26.0 | Cargo.toml Z. 96 |
| Markdown | comrak | =0.50.0 | Cargo.toml Z. 138 |
| Sonstiges | keyring 4, notify 8, trash 5, ulid 1, blake3 1.8, webauthn-rs 0.5, reqwest 0.13 | | Cargo.toml |
| TypeScript | nur das Plugin-SDK (sdk/typescript, npm + jco) | | AGENTS.md "Toolchain" |
| Website | SvelteKit + Bun 1.3.14 | | package.json, apps/website |

**Umfang**: ca. 2.500 Dateien. Die größten Crates sind app-core (~196k Zeilen), app-ui (~61k) und local-core (~47k), gezählt mit find/wc.
**Tests**: 4.518 `#[test]`/`#[tokio::test]` in 655 Dateien. Zusätzlich gibt es Workflows für Fuzzing, Skalierung und nächtliche Speech-Tests (.github/workflows/).

## Lizenz

MIT, "Copyright (c) 2026 Noura contributors" (LICENSE). Einige Teile stehen unter Apache-2.0 (aus openai/codex) oder anderen Lizenzen. Details stehen in [../lizenz.md](../lizenz.md).

## Features

| Feature | Datei |
|---|---|
| Dateien als Wahrheit, atomare Writes, wiederaufbaubarer Suchindex | [features/dateien-und-index.md](features/dateien-und-index.md) |
| Revisionsgeprüfte Writes und Undo eines KI-Runs | [features/undo-und-revisionen.md](features/undo-und-revisionen.md) |
| KI-Run-Loop als Zustandsmaschine, Budgets, Kompaktierung | [features/ki-run-loop.md](features/ki-run-loop.md) |
| Tool-Freigaben (Approval-Klassen, Modi, Scopes) | [features/tool-freigaben.md](features/tool-freigaben.md) |
| Orbs: geplante Agenten, Trigger, Leases | [features/orbs.md](features/orbs.md) |
| Plugin-System (Wasmtime, WIT, Capabilities) | [features/plugin-system.md](features/plugin-system.md) |
| MCP-Server | [features/mcp-server.md](features/mcp-server.md) |
| Sync-Server mit PostgreSQL-Store | [features/sync-server-postgres.md](features/sync-server-postgres.md) |
| Konto: Passkeys und Magic Links | [features/auth-passkeys-magic-link.md](features/auth-passkeys-magic-link.md) |
| Speech (Diktat, Transkription) | [features/speech.md](features/speech.md) |
