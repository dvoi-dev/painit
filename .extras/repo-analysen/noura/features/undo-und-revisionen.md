# noura – Revisionsgeprüfte Writes und "Undo run"

[← noura](../README.md)

**Zweck**: Jede Änderung, die ein KI-Run oder ein Befehl macht, wird protokolliert und lässt sich sicher rückgängig machen.

**Dateien**: crates/local-core/src/engine/activity.rs, agent_writes.rs, stage.rs. Doku: docs/architecture/local-core.md ("Log and undo a run's changes", "Files a run writes"), Testfälle docs/workspace-format/fixtures/agent-files-v1.json.

## Ablauf

1. Vor einem Tool-Call öffnet app-core mit `open_run_scope` einen Run-Scope, mit Run-ID und Idempotenzschlüssel.
2. Für jede Änderung im Scope gilt die Reihenfolge: **alte Bytes nach `.noura/undo/<run-id>/<revision>` kopieren → Änderungszeile ins Run-Record → erst dann Datei ändern**. Scheitert die Kopie oder die Zeile, bleibt die Datei unverändert.
3. `undo_run` geht vom Neuesten zum Ältesten. Eine Datei wird nur zurückgesetzt, wenn sie noch die Revision trägt, die der Run hinterlassen hat. Später geänderte Dateien behalten ihre Bytes und werden als `kept` markiert.
4. Das Undo ist idempotent: Der Status `undo: undoing` steht im Record, ein abgebrochenes Undo wird beim nächsten Start fertig.
5. Undo-Kopien werden nach 30 Tagen bzw. über 500 MB gelöscht, die ältesten zuerst.

## Schutzregeln für Agent-Writes (`check_agent_write`)

Abgelehnt werden mit `path_not_writable`: absolute Pfade, `..`, versteckte Ordner (`.git`, `.noura` …), der Ordner `Chats`, AGENTS.md, Nicht-Text-Dateien, Symlinks und Dateien, deren Frontmatter orb, chat usw. deklariert. Jeder Write nennt die zuletzt gelesene Revision. Weitere Fehler sind `file_changed` (mit `currentRevision`), `identity_changed` und `duplicate_id`. Edits ersetzen nur Bytebereiche, BOM und Zeilenenden bleiben erhalten.

## Übernahme in einen anderen Stack

- **Direkt übernehmbar (als Idee)**: Eine Audit-Tabelle pro Run (Entität, ID, Vorher-Zustand, Revision danach, Zustand) und Undo nur bei passender Revision, sonst "kept". Dazu ein idempotentes Undo mit persistiertem Zustand.
- **Anpassen**: In einer Datenbank genügen eine Versionsspalte als Revision und die Vorher-Zustände als JSON. Die Pfadregeln lassen sich als Allowlist für die Ressourcen formulieren, die ein Agent ändern darf.
- **Stolperfalle**: Reihenfolge einhalten (Kopie → Log → Änderung), sonst entstehen nach einem Absturz Änderungen ohne Undo-Daten.
