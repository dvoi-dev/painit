# noura – Datenmodell

[← noura](README.md)

## Lokal: Workspace = Ordner (docs/workspace-format/v1.md)

- **Manifest** `.noura/workspace.yaml`, unter anderem mit `enabled_plugins`.
- **Managed Markdown**: Frontmatter mit Pflichtfeldern, dazu beliebige Properties. Beispiel aus v1.md:

~~~markdown
---
id: task_01k...
type: task
status: todo
priority: medium
project: '[[Release 0.3]]'
due: 2026-09-04
created: 2026-08-27T18:00:00Z
updated: 2026-08-27T18:00:00Z
---
Summarize user-visible changes.
~~~

- **ID** = Typpräfix + "_" + kleingeschriebene ULID. Der Typ muss zum Präfix passen. Der **Titel ist der Dateiname**, eine Umbenennung ändert also den Titel, aber nicht die ID.
- **Revision** = BLAKE3-Hash der aktuellen Dateibytes. Update, Move und Delete verlangen die Revision, die der Aufrufer zuletzt gesehen hat (v1.md "Identity and revisions").
- **Klassifizierung**: Dateien ohne ID bleiben unmanaged, bis man sie adoptiert. Kaputtes Frontmatter bleibt unangetastet und ist trotzdem durchsuchbar. Doppelte IDs führen zu `identity_conflict`.
- **Typ-Schemas**: Plugins registrieren Typen mit Property-Schema (Validierung, Defaults, Reihenfolge). Ist ein Plugin aus, bleibt die Datei ein generisches Objekt mit allen Properties.
- **Kanonische Serialisierung**: Bekannte Properties stehen in Schema-Reihenfolge, die übrigen sind nach Key sortiert. Parse → Serialize ergibt dieselben Bytes. YAML-Kommentare bleiben bei Änderungen nicht erhalten. Testfälle liegen in docs/workspace-format/fixtures/.
- **Weitere Ordner** unter `.noura/`: `chat-mutations/` (Intent-Journal), `undo/<run-id>/`, `sync/`, `settings/` (Plugin-Settings, werden synchronisiert), `grants/` und `approvals/` (signierte Freigaben, werden synchronisiert), `trash/` (Fallback ohne System-Papierkorb).
- **Chats, Run-Records, Orbs** sind ebenfalls Markdown-Dateien (v1.md "Chats", "Orbs", "Run records", "Grants").

## Abgeleitet: SQLite-Index

`index.sqlite` mit FTS5-Tabelle `object_fts` (crates/local-core/src/index.rs Z. 67). Der Index lässt sich jederzeit löschen und neu aufbauen (siehe [Feature](features/dateien-und-index.md)).

## Server: PostgreSQL / SQLite (crates/sync-store-postgres/migrations/)

16 Migrationen: `0001_sync_v2`, `0002_accounts`, `0003_devices`, `0004_blobs`, `0005_shares`, `0006_invitations`, `0007_history_floors`, `0008_retention`, `0009_restore`, `0010_plans`, `0011_billing_terms`, `0012_query_indexes`, `0013_expiry_indexes`, `0014_workspace_order`, `0015_grandfathering`, `0016_run_leases`.

Auffälligkeiten aus 0001_sync_v2.sql:
- IDs, Digests und Records sind `BYTEA`. Ein vom Client gewählter Zähler wird als 8 Big-Endian-Bytes gespeichert, damit die Byte-Ordnung der vorzeichenlosen Ordnung entspricht.
- Die Tabelle `sessions` speichert nur den BLAKE3-Hash des Tokens.
- Es gibt keine Zeitstempel pro Record. `serve` verweigert den Start mit `track_commit_timestamp` (Datensparsamkeit, sync-v2.md `29).
- Die Zeile in `workspaces` wird bei Pushes nicht geschrieben, weil der Policy-Lock ein Advisory Lock ist.

## Beim Nachbauen beachten

- "Typ + ULID" als ID ist sortierbar, global eindeutig und zeigt den Typ an. Das lässt sich gut in jede Datenbank übernehmen, etwa als String-PK oder als UUIDv7 plus Typspalte.
- Eine Revision als Content-Hash funktioniert auch ohne Datenbank. Mit Datenbank übernimmt die Rolle eine Versionsspalte bzw. ein Concurrency-Token.
- Kanonische Serialisierung mit Round-Trip-Fixtures lohnt sich überall, wo Dateien oder JSON von Menschen und Maschinen gemeinsam bearbeitet werden.
