# Scoria – Eigener Markdown-Parser

[← Scoria](../README.md)

**Dateien**: crates/scoria-markdown (Cargo.toml ohne Abhängigkeiten im Abschnitt `[dependencies]`), Korpus-Tests unter `tests/corpus` (CLAUDE.md).

## Kurz

- CommonMark (alle 652 Spec-Beispiele), die GitHub-Erweiterungen, die Obsidian nutzt, und Obsidian-Syntax in **einem** Baum mit Byte-Spans. Daraus werden das HTML der Leseansicht, der Metadaten-Cache, der Editor und der Link-Rewriter gebaut (README.md "Status").
- Das HTML stimmt bei 1008 von 1009 Korpus-Notizen mit Obsidian 1.13.7 überein.
- Abweichungen werden als Probe-Notiz in `tests/corpus/vault/edge` abgelegt und in Specification.md dokumentiert. Korpus- und CommonMark-Test wirken als "Ratsche": Die Zahl der bestandenen Fälle darf nicht sinken (CLAUDE.md).

## Übernahme in einen anderen Stack

- **Idee übernehmbar**: Ein Parser mit Byte-Spans als einzige Quelle für Rendering, Indexierung und Edits, dazu ein Korpus-Ratschentest.
- **Praktisch**: In anderen Stacks gibt es ausgereifte Parser (z. B. Markdig, remark/unified, comrak). Ein eigener Parser lohnt sich nur bei strenger Kompatibilität zu einem bestimmten Dialekt.
