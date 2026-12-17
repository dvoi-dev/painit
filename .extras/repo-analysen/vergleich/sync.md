# Vergleich: Sync

[← Vergleich](README.md)

| | noura | Scoria |
|---|---|---|
| Ansatz | eigener Sync-Server, signierte und E2E-verschlüsselte Records, Realtime per WebSocket | installiertes git, manuell oder automatisch im Intervall |
| Konflikte | Revisionen, CRDT (yrs) für Text in einer Sandbox | git-Merge, Vorbedingungen werden geprüft |
| Server | axum + SQLite oder PostgreSQL, Docker | keiner |
| Aufwand | sehr hoch (sync-v2.md ~420 KB) | gering (446 Zeilen) |

**Bewertung**: noura liefert wertvolle Server-Muster (siehe [Feature](../noura/features/sync-server-postgres.md)). Scoria zeigt, dass für Einzelnutzer mit Technikaffinität git oft genügt.
