# Scoria – Git-Sync über das installierte git

[← Scoria](../README.md) · Vergleich: [../../vergleich/sync.md](../../vergleich/sync.md)

**Dateien**: crates/scoria-git/src/lib.rs (446 Zeilen, keine Abhängigkeiten).

## Details

- `enum Operation { Status, Diff, Commit, Pull, Push, Sync }`
- Timeouts: 60 s lokal, 300 s bei Netzwerk-Operationen, damit ein Push, der auf eine unbeantwortbare Eingabe wartet, die Befehle nicht dauerhaft blockiert.
- Vor dem Aufruf werden `GIT_DIR`, `GIT_WORK_TREE` und `GIT_INDEX_FILE` aus der Umgebung entfernt.
- Der Vault muss die Wurzel des Worktrees sein. `require_ready` verlangt einen Branch und keinen laufenden Merge, Cherry-Pick, Revert oder Rebase.
- Auto-Sync-Intervall aus `git config --local scoria.autoSyncMinutes` (`auto_sync_interval` Z. 128).

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Ein externes CLI-Tool mit Timeout und bereinigter Umgebung aufrufen. Geräte-lokale Einstellungen in der lokalen Config des Tools ablegen statt in synchronisierten Dateien. Vorbedingungen vor riskanten Operationen prüfen.
