# noura – Dateien als Wahrheit, atomare Writes, wiederaufbaubarer Index

[← noura](../README.md)

**Zweck**: kein Datenverlust, externe Bearbeitung ist erlaubt, der Suchindex ist jederzeit löschbar.

**Dateien**: crates/local-core/src/engine/durable.rs (`atomic_write`, `atomic_write_checked`, `sync_rename_parents`), crates/local-core/src/index.rs, crates/local-core/src/engine/scan.rs, crates/local-core/src/engine/reconcile.rs, crates/local-core/src/engine/search.rs. Doku: docs/architecture/local-core.md.

## Ablauf

1. Die UI (app-core) ruft eine Methode von `WorkspaceEngine` auf. Der MCP-Server nutzt dieselbe.
2. Die Datei wird atomar geschrieben: Temp-Datei, Bytes per fsync sichern, rename, danach fsync auf das Verzeichnis (durable.rs, Kommentar Z. 74, `directory.sync_all()` Z. 129).
3. Erst danach wird SQLite aktualisiert. Scheitert der Index nach dem Datei-Commit, liefert die Engine `repair-pending`, und die nächste Reconciliation baut nach.
4. Ein Rebuild schreibt in `index.sqlite.next` und kopiert dann per **SQLite-Backup-API in einer Transaktion** nach `index.sqlite`. So sehen andere Prozesse (MCP-Server) nie einen halben Index. Ein Rename würde dagegen dazu führen, dass SQLite die WAL-Seiten der alten Datei auf die neue anwendet (local-core.md "Preserve durable writes").
5. Ein Watcher mit Self-Write-Journal unterscheidet eigene von fremden Änderungen.
6. Gelöschte Dateien landen im Papierkorb des Betriebssystems, als Fallback in `.noura/trash/<timestamp>/` (local-core.md "Delete to the system trash").

## Code-Ausschnitt

~~~sql
-- crates/local-core/src/index.rs Z. 67
CREATE VIRTUAL TABLE IF NOT EXISTS object_fts USING fts5(
  stable_id UNINDEXED, relative_path, filename, title, body, metadata,
  tokenize='unicode61 remove_diacritics 2');
~~~

## Bibliotheken

rusqlite 0.37 (bundled-full), notify 8, trash 5, blake3.

## Stolperfallen

- WAL und Rename (siehe oben).
- Ein Index-Eintrag, den SQLite ablehnt, blockiert nicht den ganzen Index: Die Engine merkt sich den Pfad und versucht es später erneut (local-core.md "Log and undo a run's changes").
- iCloud-Platzhalter (`.Note.md.icloud`) werden als noch nicht heruntergeladene Datei behandelt (v1.md "Local metadata").

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Die Reihenfolge "Wahrheit dauerhaft schreiben, dann abgeleitete Projektionen", der Status `repair-pending` statt eines Fehlers und der Index als vollständig neu aufbaubare Projektion.
- **Anpassen**: Bei einer Datenbank als Wahrheit wird daraus ein Outbox- oder Projektions-Pattern. Volltextsuche statt FTS5 zum Beispiel mit PostgreSQL tsvector + unaccent (Pendant zu `remove_diacritics`) oder einer Suchmaschine. Atomare Datei-Writes brauchen in jeder Sprache Temp-Datei, fsync, rename und fsync des Verzeichnisses. Viele Standardbibliotheken lassen den letzten Schritt weg.
