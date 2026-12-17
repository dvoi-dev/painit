# noura – Sync-Server mit PostgreSQL-Store

[← noura](../README.md)

**Zweck**: Geräte synchronisieren signierte, verschlüsselte Records. Der Server sieht keinen Klartext.

**Dateien**: crates/sync-server/src (http.rs, rate.rs, realtime.rs, tus.rs, blobs.rs, maintenance.rs, restore.rs, postgres.rs, accounts/, billing/); crates/sync-store/src (Traits, `conformance.rs`); crates/sync-store-postgres/src (lib.rs, txn.rs, limiter.rs, admin.rs) + migrations/; crates/sync-store-sqlite. Doku: docs/architecture/sync-server.md, docs/workspace-format/sync-v2.md.

## PostgreSQL-Muster (mit Belegen)

| Muster | Umsetzung | Beleg |
|---|---|---|
| Migrationen im Binary | `sqlx::migrate!`. build.rs erzwingt einen Rebuild bei neuen SQL-Dateien. Eigener Befehl `migrate` | crates/sync-store-postgres/build.rs; sync-server.md |
| Compile-geprüfte Queries | `sqlx::query!` mit Offline-Daten in `.sqlx` | crates/sync-store-postgres/Cargo.toml (Kommentar), crates/sync-store-postgres/src/lib.rs Z. 193 |
| Rate-Limits über mehrere Instanzen | Zähler in Tabelle `rate_counters`, Zeitfenster nach der **Datenbankuhr** | crates/sync-store-postgres/src/limiter.rs |
| Realtime über mehrere Instanzen | WebSocket pro Gerät. Nach einem Commit `pg_notify`, jede Instanz macht `LISTEN` auf einer eigenen Verbindung (`PgListener`) | crates/sync-store-postgres/src/lib.rs Z. 458, 574–577; crates/sync-server/src/realtime.rs |
| Sperren ohne Zeilen-Updates | `pg_advisory_xact_lock($1)` als Policy-Lock | crates/sync-store-postgres/src/txn.rs Z. ~2744, ~3329 |
| Datensparsamkeit | Session-Token nur als BLAKE3-Hash, keine Zeitstempel pro Record, `track_commit_timestamp` verboten | crates/sync-store-postgres/migrations/0001_sync_v2.sql |
| Resumable Uploads | tus 1.0.0 core + creation/termination/expiration, Range-Reads | crates/sync-server/src/tus.rs |
| Zwei Backends, eine Suite | Store-Traits + Conformance-Suite, die SQLite- und Postgres-Store bestehen müssen | crates/sync-store/src/conformance.rs |

## Rate-Limits (crates/sync-server/src/rate.rs)

Sign-in wird pro Client-IP gezählt, bevor ein Handler läuft. Sync-Traffic wird pro Gerät gezählt. Push- und Upload-Bodies werden beim Lesen gezählt, Read-Antworten nach dem Handler. Bei bezahlten Plänen gibt es zusätzlich ein Tagesbudget pro Richtung.

## Deployment

Siehe [../build-und-konfiguration.md](../build-und-konfiguration.md).

## Übernahme in einen anderen Stack

- **Direkt übernehmbar** (als SQL und Konzept): LISTEN/NOTIFY als Fan-out zwischen Instanzen, Rate-Limit-Zähler in Postgres mit DB-Uhr, Advisory Locks für Policies pro Mandant, Token nur gehasht speichern, eine Conformance-Suite für mehrere Storage-Backends, tus für große Uploads.
- **Anpassen**: Die Zieldatenbank-Treiber unterstützen LISTEN/NOTIFY unterschiedlich gut (bitte prüfen). Viele Plattformen haben eigene Rate-Limiter, die einen verteilten Store brauchen. Das E2E-Sync-Protokoll selbst (sync-v2.md, ~420 KB) ist sehr komplex und nur bei echtem Bedarf nachzubauen.
- **Stolperfalle**: NOTIFY-Payloads sind in der Größe begrenzt. noura schickt nur Base64-Präsenzdaten und lädt neue Einträge danach aus der Datenbank (Cargo.toml-Kommentar, realtime.rs).
