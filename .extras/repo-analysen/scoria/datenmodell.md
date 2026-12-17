# Scoria – Datenmodell

[← Scoria](README.md)

Scoria hat **kein eigenes Datenmodell** und keine Datenbank. Es verwendet die Formate von Obsidian:

| Datei | Inhalt | Code |
|---|---|---|
| `*.md` | Markdown + YAML-Frontmatter (Properties), Wikilinks, Embeds, Block-Referenzen | crates/scoria-markdown, scoria-cache |
| `*.canvas` | JSON Canvas 1.0 | crates/scoria-formats, scoria-canvas |
| `*.base` | Bases-YAML mit Ausdrücken als Strings | crates/scoria-formats, scoria-bases |
| `.obsidian/app.json`, `appearance.json`, `hotkeys.json`, `workspace.json`, `bookmarks.json` … | Konfiguration | crates/scoria-formats/src/config.rs |

## Unbekannte Keys erhalten

Viele Config-Structs haben ein Auffangfeld für Keys, die Scoria nicht kennt (crates/scoria-formats/src/config.rs Z. 213, 267, 349):

~~~rust
#[serde(flatten)]
pub extra: Map<String, Value>,
~~~

Zusätzlich ist serde_json mit `preserve_order` und `float_roundtrip` eingebunden (Cargo.toml Z. 76). Dadurch bleiben die Key-Reihenfolge und Fließkommazahlen beim Zurückschreiben identisch.

## In-Memory-Cache

`CachedMetadata` pro Notiz, aufgebaut aus dem Markdown-Baum (crates/scoria-cache/src/lib.rs). `LinkResolver` hält die vault-weiten Indizes für die Link-Auflösung nach Obsidian-Regeln.

## Beim Nachbauen beachten

- Ein Auffangfeld für unbekannte Felder gibt es in den meisten Serialisierern, zum Beispiel `[JsonExtensionData]` in System.Text.Json oder eine Index-Signatur bzw. Rest-Spread in TypeScript. Ohne so ein Feld gehen Daten anderer Tools beim Speichern verloren.
- Die Key-Reihenfolge und die exakte Zahldarstellung muss man oft eigens konfigurieren.
