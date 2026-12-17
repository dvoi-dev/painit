# noura – Tool-Freigaben (Approval-Klassen, Modi, Scopes)

[← noura](../README.md)

**Zweck**: Die App entscheidet anhand der **deklarierten Effekte** eines Tools und der Ziele eines Calls, ob nachgefragt wird. Was das Modell schreibt, spielt dafür nie eine Rolle (ADR 0009).

**Dateien**: crates/app-core/src/approvals.rs (558 Zeilen, reine Funktionen), crates/app-core/src/ai/run/gates.rs. Doku: docs/architecture/ai-runtime.md "Approval classes, modes and scopes".

## Code-Ausschnitt (approvals.rs Z. 42–60 und 255–273, gekürzt)

~~~rust
pub enum Effect { Read, Change, External, Spend }
pub enum Class { Read, Reversible, Consequential }

pub fn decide(facts: &Facts, context: Context, mode: Mode) -> Decision {
    let reasons = reasons(facts, context);
    if reasons.contains(&Reason::Spend) { return Decision::Asks(Reason::Spend); }
    if mode.full_access { return Decision::Runs; }
    if let Some(reason) = reasons.into_iter().next() { return Decision::Asks(reason); }
    match (class(facts, context), mode.approval) {
        (Class::Reversible, ApprovalMode::Ask) => Decision::Asks(Reason::AskMode),
        _ => Decision::Runs,
    }
}
~~~

## Regeln

| Klasse | Auto | Ask | Full access |
|---|---|---|---|
| Read | läuft | läuft | läuft |
| Reversible change | läuft | fragt | läuft |
| Consequential | fragt | fragt | läuft, außer bei Geldausgaben |

Ein Call gilt unabhängig von der Deklaration als "consequential", wenn er eine Datei löscht, außerhalb erlaubter Lese- oder Schreibpfade arbeitet, Daten an einen nicht gelisteten Host sendet, Instruktionsdateien schreibt oder Befehle ohne Sandbox ausführt.

**Taint**: Nach dem Lesen einer Webseite fragen bestimmte Calls zusätzlich nach, etwa Fetches auf URLs, die in keiner Nutzernachricht vorkamen. Das schützt gegen Prompt-Injection.

**Scopes einer Freigabe**: Once (an den Hash der Argumente gebunden, `arguments_hash`), This run, 1 hour, Today, Always (signierter Grant, erweitert die erlaubten Pfade bzw. Hosts des Orbs). Der Dialog startet auf "Deny", Escape lehnt ab. Drei Ablehnungen in Folge beenden den Run als "waiting".

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Die Effekt-Annotation pro Tool, `decide()` als reine Funktion mit Tabellentests, die Taint-Regel, Freigaben mit Scope, Ablaufzeit und Argument-Hash sowie Deny als Default.
- **Anpassen**: Freigaben in einer Datenbanktabelle statt in signierten Dateien. "Always" bedeutet dann eine dauerhafte Policy-Zeile.
- **Stolperfalle**: Die Policy muss auch beim Ausführen erneut geprüft werden, nicht nur beim Planen. noura prüft vor jedem Step, ob die Orb-Datei inzwischen erweitert wurde (`orb_review`).
