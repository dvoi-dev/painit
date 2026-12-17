# noura – KI-Run-Loop als Zustandsmaschine, Budgets, Kompaktierung

[← noura](../README.md) · siehe auch [Tool-Freigaben](tool-freigaben.md), [Orbs](orbs.md)

**Zweck**: Chat und geplante Agenten laufen über **eine** Schleife. Nach einem Absturz lässt sich jeder Run fortsetzen.

**Dateien**: crates/app-core/src/ai/run/machine.rs (`advance`, Z. 496), crates/app-core/src/ai/run/driver.rs, crates/app-core/src/ai/run/budgets.rs, crates/app-core/src/ai/run/gates.rs, crates/app-core/src/ai/compact.rs, crates/app-core/src/ai/prompt.rs, crates/app-core/src/ai/agents_md.rs, crates/app-core/src/ai/models.rs. Provider: crates/local-core/src/ai/ (genai-Adapter, failures.rs, providers.rs). Doku: docs/architecture/ai-runtime.md.

## Ablauf UI → Loop → Provider

~~~text
AI-Plugin (Chat-UI, WASM)  →  app-core Ai-Service  →  machine.rs: advance(state, event) -> (state, effects)
                                                    →  driver.rs führt Effekt aus, schreibt Ergebnis auf Platte
                                                    →  local-core streamt über genai zum Provider
~~~

- `machine.rs` ist eine **reine Funktion ohne IO, Uhr oder Threads**. Effekte: Request, Run tool, Ask approval, Settle (z. B. `{"denied":true}`), Cancel, End.
- Die Bytes jedes Effekts landen auf Platte, bevor der nächste startet. Die Dateien allein zeigen also, wo ein Run steht.
- Idempotenzschlüssel pro Tool-Call: `BLAKE3(run ID, step, call ID)`.
- Lesende Calls laufen bis zu 4 parallel. Ändernde Calls warten und halten die folgenden zurück, damit die Reihenfolge des Modells gilt.

## Budgets (ai-runtime.md "Budgets")

| Budget | Wert |
|---|---|
| Antworten | 50 |
| Zeit | 30 min, 2 h bei Trigger-Runs (Wartezeit auf den Nutzer zählt nicht) |
| Tokens | 2 Mio. gelesen, 200k geschrieben |
| Geld | erst, wenn Preise bekannt sind |
| Ablehnungen | 3 in Folge |

Ein erreichtes Budget beendet den Run als **"waiting"**, nicht als Fehler. "Continue" gibt ein weiteres Budget.

## Kompaktierung (crates/app-core/src/ai/compact.rs)

Die Schätzung rechnet 4 Zeichen pro Token und 4 Tokens pro Nachricht, die Reserve beträgt 16.384 Tokens (bei Fenstern unter 32k die Hälfte). Die neuesten Nachrichten bleiben erhalten (bis 20k Tokens), der ältere Teil wird zusammengefasst. Geschnitten wird nie zwischen Tool-Call und Ergebnis, mit bis zu 8 Versuchen. Die Originale bleiben in den Chat-Dateien. Prompt und Summary-Präfix sind **unverändert aus openai/codex (Apache-2.0)** übernommen (docs/provenance/codex.md).

## Prompt-Aufbau (crates/app-core/src/ai/prompt.rs)

Sieben Abschnitte als Tags: `identity`, `tools`, `rules` (jede Regel verweist auf einen Fall im Prompt-Injection-Korpus), `project_instructions` (AGENTS.md nach Codex-Regeln: global → Workspace-Wurzel → je Ordner, `AGENTS.override.md` gewinnt), `skills`, `orb`, `environment`.

## Weitere Details

- Provider-Fehler werden auf stabile Codes abgebildet (crates/local-core/src/ai/failures.rs, z. B. `provider_billing`). Provider-Bodies, Header und Keys erreichen die UI nie.
- `RETIRED_MODELS` (crates/local-core/src/ai/providers.rs) ersetzt abgekündigte Modelle nach deren letztem Tag automatisch.
- Streaming über einen begrenzten Kanal mit 32 Frames. Hängt ein Send länger als 5 s, wird der Stream beendet. Anthropic-Thinking-Blöcke werden innerhalb eines Tool-Turns unverändert zurückgegeben.
- "Continue with ChatGPT": OAuth mit PKCE und Loopback-Callback auf 127.0.0.1:1455 (ai-runtime.md "Continue with ChatGPT", crates/local-core/src/ai/chatgpt.rs).

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Run-Loop als reine Funktion `(State, Event) -> (State, Effects)` (in C# als records und Pattern-Matching, in TypeScript als Reducer). Dazu die Budget-Tabelle, der Idempotenzschlüssel pro Call, das Ende als "waiting" statt "failed", die Fehler-Code-Abbildung und die Liste abgekündigter Modelle.
- **Anpassen**: Statt Dateien eine Tabelle für Runs und Steps. Den Provider-Adapter liefert die jeweilige Plattform (z. B. Microsoft.Extensions.AI in .NET, AI SDK in TypeScript).
- **Lizenz beachten**: Wer den Kompaktierungs-Prompt übernimmt, muss Apache-2.0-Pflichten erfüllen, siehe [../../lizenz.md](../../lizenz.md).
