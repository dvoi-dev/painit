# Scoria – Byte-genauer Round-Trip

[← Scoria](../README.md)

**Zweck**: Ein Vault, der abwechselnd in Obsidian und Scoria bearbeitet wird, darf nur dort Bytes ändern, wo eine Person etwas geändert hat.

**Dateien**: crates/scoria-text (Buffer, Edit-Pläne), crates/scoria-formats/src/config.rs (`extra`-Maps), tools/writer-gate/gate.sh, docs/scoria/Writer gate run.md, docs/scoria/Parity gate run.md.

## Ablauf

- Änderungen sind **Edit-Pläne auf Byte-Bereiche** statt "Datei neu serialisieren". Die Properties-Tabelle schreibt nur die Zeilen, die sich geändert haben (README.md "Status").
- JSON/YAML: Unbekannte Keys landen in `extra`, die Reihenfolge bleibt erhalten (`preserve_order`).
- Test-Harness: `writer_roundtrip` fährt jeden Pfad von der Taste bis zu den Dateibytes ab, auch gegen einen echten Vault (`SCORIA_ROUNDTRIP_VAULT`).
- **Writer-Gate** (gate.sh): Baseline-Snapshots als Kopien (nicht nur Hashes, weil man danach wissen will, *welche* Bytes sich geändert haben). Dazu Diffs über eine Woche gemischter Nutzung. Jede geänderte Datei wird einer Person zugeordnet. `workspace.json` ist ausgenommen, weil beide Apps sie neu schreiben.

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Byte-Bereichs-Edits statt Neu-Serialisierung bei Formaten, die auch andere Tools bearbeiten. Unbekannte Felder in einem Auffangfeld halten. Ein Round-Trip-Test mit echten Kundendaten und Snapshot-Diffs.
- **Stolperfallen**: BOM, CRLF/LF, abschließender Zeilenumbruch, Zahlformat (`1.0` vs. `1`), Key-Reihenfolge.
