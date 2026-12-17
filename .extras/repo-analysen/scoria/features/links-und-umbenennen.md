# Scoria – Metadaten-Cache, Links, Backlinks, Umbenennen mit Link-Rewrite

[← Scoria](../README.md) · Vergleich: [../../vergleich/identitaet-und-links.md](../../vergleich/identitaet-und-links.md)

**Dateien**: crates/scoria-cache/src/lib.rs (`index_markdown` → `CachedMetadata`), resolver.rs (`LinkResolver`), links.rs (`rewrite_note` Z. 157, `MetadataCache::plan_rename_rewrites` Z. 930), crates/scoria/src/workspace.rs (`write_link_rewrites` Z. 1548), crates/scoria-vault/src/attachments.rs (`rewrite` Z. 178), crates/scoria-composer/src/lib.rs (`link_rewrites` Z. 368), crates/scoria/src/backlinks.rs.

## Ablauf beim Umbenennen

1. Explorer, Befehl oder Drag & Drop löst einen Rename-Batch (alt → neu) aus.
2. `plan_rename_rewrites` baut einen Resolver **vorher** und eine Kopie **nachher**: alte Pfade entfernen, neue einfügen.
3. Für jede Kandidaten-Notiz löst `rewrite_note` jeden Link mit dem alten Resolver auf. Ersetzt wird nur, wenn das Ziel umbenannt wurde **oder** wenn die Notiz selbst verschoben wurde und der Link vom neuen Ort aus anders auflösen würde.
4. `write_link_rewrites` schreibt die Ersetzungen als Byte-Bereiche, im eingestellten Linkformat.

~~~rust
// crates/scoria-cache/src/links.rs Z. 157 (Signatur)
pub fn rewrite_note(text: &str, meta: &CachedMetadata, source_old: &str, source_new: &str,
    renames: &HashMap<String, String>, before: &LinkResolver, after: &LinkResolver,
    format: LinkFormat) -> Option<(String, usize)>
~~~

Backlinks, ausgehende Links und Tags kommen aus demselben Cache. Die Plugin-API bietet dafür `metadata.resolve(linktext, source)` (crates/scoria-plugin/wit/plugin.wit).

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Die Zwei-Resolver-Technik (vorher/nachher) und die Regel "nur eine verschobene Notiz kann ihre eigenen Links brechen". Links mit Byte-Spans im Index speichern, damit der Rewrite präzise ist.
- **Anpassen**: In einer Datenbank lassen sich Links strukturiert speichern (Quelle, Ziel-ID, Bereich, Rohtext). Werden Links per stabiler ID statt per Pfad gesetzt, entfällt der Rewrite weitgehend (so macht es noura).
