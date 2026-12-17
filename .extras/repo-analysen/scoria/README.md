# Scoria – Überblick

[← Index](../README.md) · [Architektur](architektur.md) · [Datenmodell](datenmodell.md) · [Build & Konfiguration](build-und-konfiguration.md)

- **Repo**: https://github.com/RAGTUX-COM/Scoria, lokal unter `/workspace/repos/Scoria`
- **Analysierter Stand**: Commit `dfb412ea` vom 14.12.2026, 00:09 MEZ

## Zweck

"Your vault, opened natively" (README.md): eine **native Wissensdatenbank in Rust auf GPUI**, die **Obsidian-Vaults unverändert** öffnet und byte-genau zurückschreibt: Markdown, `.canvas`, `.base` und die `.obsidian`-Konfiguration, ohne Import oder Konvertierung. Scoria ist eine unabhängige Implementierung und nicht mit Obsidian verbunden. Status: Early Alpha v0.8.1. Die Phasen Reader, Writer (09.11.2026) und Parity (11.12.2026) sind abgeschlossen (README.md "Roadmap").

## Tech-Stack (Belege: Cargo.toml, crates/*/Cargo.toml)

| Bereich | Technik | Version |
|---|---|---|
| Sprache | Rust, Edition 2021, rust-version 1.95, Toolchain stable | Cargo.toml Z. 36–37, rust-toolchain.toml |
| UI | gpui (UI-Framework von Zed) | =0.3.0 |
| Markdown | eigener Parser ohne Abhängigkeiten (crates/scoria-markdown) | – |
| PDF | hayro (Rendering), krilla (Export) | 0.8 / 0.8 |
| Grafik | tiny-skia | 0.12 |
| Mathe | ratex-* (KaTeX-kompatibel) | 0.1.15 |
| Mermaid | limu | =0.2.1 |
| Rechtschreibung | spellbook (Hunspell) | 0.4 |
| Audio | cpal, symphonia | 0.18 / 0.5 |
| HTML→Markdown | html5ever | 0.40 |
| Plugins | wasmtime (Component Model) | 48 (crates/scoria-plugin/Cargo.toml Z. 20) |
| Sonstiges | serde_json (preserve_order), serde_yaml 0.9, regex 1, notify 8, ureq 3 | |

**Keine Datenbank**: kein rusqlite oder sqlx in Cargo.toml, der Metadaten-Cache liegt im Speicher.
**Umfang**: ca. 3.700 Dateien. App-Crate `scoria` ~142k Zeilen, scoria-highlight ~20k, scoria-bases ~16k.
**Tests**: 2.153 `#[test]`. Dazu der CommonMark-Spec-Test (652 Beispiele) und ein Korpus-Test gegen Obsidians HTML (1008/1009 Notizen gleich, README.md "Status").

## Lizenz

MIT, "Copyright (c) 2026 ragtux" (LICENSE). Einige Assets stehen unter eigenen Lizenzen, siehe [../lizenz.md](../lizenz.md).

## Features

| Feature | Datei |
|---|---|
| Byte-genauer Round-Trip | [features/byte-genauer-round-trip.md](features/byte-genauer-round-trip.md) |
| Metadaten-Cache, Links, Backlinks, Umbenennen mit Link-Rewrite | [features/links-und-umbenennen.md](features/links-und-umbenennen.md) |
| Suchsprache mit AST und Explain | [features/suchsprache.md](features/suchsprache.md) |
| Bases-Ausdruckssprache | [features/bases-ausdruckssprache.md](features/bases-ausdruckssprache.md) |
| Eigener Markdown-Parser | [features/markdown-parser.md](features/markdown-parser.md) |
| Steuer-Socket und MCP-Server | [features/steuer-socket-und-mcp.md](features/steuer-socket-und-mcp.md) |
| LLM-MCP vor lokalem Modell | [features/llm-mcp.md](features/llm-mcp.md) |
| Git-Sync | [features/git-sync.md](features/git-sync.md) |
| Plugin-Host (experimentell) | [features/plugin-host.md](features/plugin-host.md) |
| Clean-Room-Methodik: Beobachtungs-Skripte und Gates | [features/clean-room-methodik.md](features/clean-room-methodik.md) |
| Weitere Features (Kurzliste) | [features/weitere-features.md](features/weitere-features.md) |
