# Vergleich: Plugins

[← Vergleich](README.md)

| | noura | Scoria |
|---|---|---|
| Laufzeit | wasmtime 48.0.11, Component Model | wasmtime 48, Component Model |
| Interfaces | umfangreiche WIT (crates/plugin-sdk/wit/plugin.wit + Unterordner) | kleine WIT (crates/scoria-plugin/wit/plugin.wit) |
| Limits | 256 MiB, 1 s CPU, 120 s gesamt, 3 Fehler → Stopp | 32 MiB, Dateigrößenlimit |
| Capabilities | 15 Arten, inkl. network mit Hosts, ai, speech | readVault, writeVault, pluginData |
| UI | Plugin liefert Knotenbaum, Kernel zeichnet | Plugin rendert Codeblöcke als Markdown, Befehle |
| SDKs | Rust + TypeScript (jco) | Rust-Beispiel |
| Status | produktiv, alle Fachfeatures sind Plugins | experimentell |

**Bewertung**: noura ist die Referenz für ein ausgereiftes, capability-basiertes Plugin-System. Scoria eignet sich als Minimalbeispiel, um den Einstieg zu verstehen (examples/community-plugin, tools/plugin-spike mit Messungen wasmtime vs. extism).
