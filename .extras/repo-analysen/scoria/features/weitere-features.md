# Scoria – Weitere Features (Kurzliste, nicht im Detail analysiert)

[← Scoria](../README.md)

| Feature | Crate | Hinweis |
|---|---|---|
| Canvas-Ansicht (Pan, Zoom, Kanten, Gruppen, Undo) | crates/scoria-canvas | JSON Canvas 1.0 |
| PDF-Viewer, Embeds | crates/scoria-pdf | hayro |
| PDF-/Bild-Export | crates/scoria-export | krilla, tiny-skia |
| Mathe ($x$, $$x$$) | crates/scoria-math | RaTeX, KaTeX-Fonts (OFL) |
| Mermaid | crates/scoria-mermaid | limu |
| Syntax-Highlighting in 85 Sprachen | crates/scoria-highlight | Port von Prism 1.29, generiert durch tools/prism-port, nicht von Hand ändern |
| Autovervollständigung ([[, ![[, #) | crates/scoria-suggest | ohne gpui testbar |
| Templates, Daily Notes | crates/scoria-templates | moment.js-Formate, Uhrzeit wird hineingereicht statt gelesen |
| Note composer (merge/extract) | crates/scoria-composer | |
| Editor-Textmodell, Vim-Modus | crates/scoria-text | |
| Rechtschreibprüfung | crates/scoria-spell | spellbook, en_US-Wörterbuch gebündelt |
| Audio-Recorder/-Player | crates/scoria-audio | cpal, symphonia |
| Paste/Drop (HTML → Markdown) | crates/scoria-paste | html5ever |
| 244 Obsidian-Command-IDs, hotkeys.json | crates/scoria-commands | |
| Ein Fenster pro Vault, obsidian://-URIs | crates/scoria-cli | |

Übertragbares Muster aus scoria-templates: **Die Uhrzeit wird übergeben, nie gelesen**. Dadurch sind alle Tests deterministisch (Modulkommentar in lib.rs).
