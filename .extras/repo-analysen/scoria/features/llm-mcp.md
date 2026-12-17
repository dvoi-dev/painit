# Scoria – scoria-llm-mcp: MCP vor einem lokalen Modell

[← Scoria](../README.md)

**Zweck**: Massenhafte Textarbeit auf ein lokales Modell auslagern, damit das Token-Budget des aufrufenden Agenten geschont wird (main.rs, Modulkommentar).

**Dateien**: crates/scoria-llm-mcp/src (main.rs, model.rs, tools.rs, rpc.rs, http.rs), ca. 1.350 Zeilen, einzige Abhängigkeit serde_json.

## Details

- Wire-Format: OpenAI-kompatibles `/v1/chat/completions`. Default-URL `http://127.0.0.1:8080/v1` (model.rs Z. 30). Ein anderer Server ist nur eine andere SCORIA_LLM_URL, kein neuer Code-Pfad. Streaming ist absichtlich nicht eingebaut.
- Tools: `llm_models`, `llm_generate`, `llm_digest` (liest eine Datei bis SCORIA_LLM_MAX_BYTES).
- `strip_thought` entfernt einen Reasoning-Block am Anfang der Antwort, spätere Blöcke bleiben stehen (Tests in model.rs).
- Optionaler Bearer-Token über SCORIA_LLM_KEY.

## Übernahme

Das Werkzeug ist klein und MIT-lizenziert, also direkt nutzbar. Ein Nachbau in jeder Sprache ist trivial: Er braucht nur einen MCP-stdio-Server und einen HTTP-Client gegen eine OpenAI-kompatible API (Ollama, llama.cpp, vLLM).
