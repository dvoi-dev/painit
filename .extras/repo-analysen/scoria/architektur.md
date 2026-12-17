# Scoria – Architektur

[← Scoria](README.md)

## Grundregeln (CLAUDE.md "Ground rules")

- Der Vault-Ordner ist die einzige Wahrheit. Scoria schreibt nie eine Datei, die es nicht geändert hat. Zeilenenden, BOMs und unbekannte JSON/YAML-Keys bleiben erhalten (`#[serde(flatten)] extra` überall).
- **Ein** Markdown-Parser (`scoria-markdown`) versorgt Editor, Leseansicht, Cache und Link-Umschreibung. Einen zweiten Tokenizer gibt es nicht.
- Formate und Verhalten sind in docs/scoria/Specification.md spezifiziert. Weichen Spezifikation und Obsidian voneinander ab, wird gegen einen echten Vault getestet und die Spezifikation korrigiert.
- Command-IDs und Config-Keys sind exakt die von Obsidian (crates/scoria-commands/data/commands.txt, crates/scoria-formats/src/config.rs).
- Clean Room: Implementiert wird nach Spezifikation und öffentlicher Doku, ohne Code, CSS oder Icons aus dem Obsidian-Bundle.

## Crate-Aufteilung (CLAUDE.md "Layout", README.md "Crates")

Die meisten der 28 Crates sind ausdrücklich **"no gpui"** und lassen sich daher ohne Fenster testen:

~~~text
scoria            GPUI-App (bin): Shell, Explorer, Leseansicht, Editor
scoria-cli        Kommandozeile, Datei-/URI-Argumente, ein Fenster pro Vault
scoria-vault      Ordner scannen, .obsidian lesen
scoria-markdown   Obsidian Flavored Markdown → ein Baum mit Byte-Spans
scoria-cache      CachedMetadata, LinkResolver
scoria-formats    Dateiarten, Config-Typen, Canvas, Base
scoria-commands   244 Command-IDs + Default-Hotkeys
scoria-search     Suchsprache, Fuzzy-Suche, Excluded files
scoria-text       Editor-Textmodell: Buffer, Selections, Undo, Edit-Pläne, Vim
scoria-suggest    Autovervollständigung
scoria-composer   Note composer (merge/extract)
scoria-canvas     Canvas-Modell
scoria-bases      Bases-Ausdruckssprache
scoria-pdf, -math, -mermaid, -highlight, -export, -audio, -paste, -spell, -templates
scoria-git        Git über das installierte git
scoria-plugin     WASM-Plugin-Host (experimentell)
scoria-control    Steuer-Socket-Protokoll
scoria-mcp        MCP-Server über den Steuer-Socket (bin)
scoria-llm-mcp    MCP vor lokalem Modell (bin)
scoria-bench      Benchmarks
~~~

Dokumentation und Spezifikation liegen als Obsidian-Vault in docs/scoria. Den pflegt das Projekt selbst mit Scoria (Dogfooding).

## Beim Nachbauen beachten

- Das Muster "Fachlogik in UI-freie Module, UI nur dünn darüber" ist der Hauptgrund, warum über 2.000 Tests ohne Fenster laufen. Das lässt sich in jeden Stack übertragen.
- "Eine Quelle der Wahrheit pro Konzept" (ein Parser, eine Methodentabelle, eine Logo-Masterdatei) zieht sich durch das ganze Repo.
