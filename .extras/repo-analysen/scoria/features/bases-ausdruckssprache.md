# Scoria – Bases-Ausdruckssprache (Filter, Formeln, Summaries)

[← Scoria](../README.md)

**Zweck**: `.base`-Dateien sind datenbankartige Ansichten über Notizen mit Filtern, Formeln und Summaries als Strings.

**Dateien**: crates/scoria-bases/src/expr.rs (`parse` Z. 169), eval.rs (`eval` Z. 73), rule.rs (`parse_rule` Z. 360), funcs/, value.rs, summary.rs, table.rs, layout.rs, cell.rs, csv.rs, selection.rs. Spezifikation: docs/scoria/Specification.md, Abschnitt "Observed Bases expression language".

## Besonderheiten

- **Bewusst ohne Printer**: Der Originaltext eines Ausdrucks wird unverändert zurückgeschrieben. `scoria-formats` darf nicht von `scoria-bases` abhängen, damit ein Writer nie über einen AST geht und die eigenen Bytes der Datei verliert (Kommentar in crates/scoria-bases/Cargo.toml und lib.rs).
- Präzedenz und Funktionen wurden an echten Parse-Bäumen beobachtet. Geprüft gegen 277 Parse-Bäume und 1044 Ergebnisse von Obsidian (README.md "Roadmap").
- Vier Layouts mit editierbaren Zellen und Zellbereichen (README.md "Status").

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Benutzerausdrücke als Text speichern und nur zum Auswerten parsen. Kein Round-Trip über einen AST. Den Evaluator gegen eine Kontext-Schnittstelle schreiben (`&dyn Context`), damit er ohne Datenquelle testbar ist.
- **Anpassen**: Für eine eigene Formelsprache lieber eine kleine Grammatik und einen sicheren Interpreter bauen, niemals Code-Eval.
