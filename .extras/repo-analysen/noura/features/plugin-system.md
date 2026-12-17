# noura – Plugin-System (Wasmtime, WIT, Capabilities)

[← noura](../README.md) · Vergleich: [../../vergleich/plugins.md](../../vergleich/plugins.md)

**Zweck**: Auch die Erstanbieter-Features (Tasks, Projekte, Kalender, Diktat, Transkription, KI) sind austauschbare WASM-Plugins mit denselben Rechten wie Plugins von Dritten.

**Dateien**: crates/plugin-host, crates/plugin-sdk/wit/plugin.wit (+ Unterordner pro Plugin-Interface), crates/plugins/*/plugin.toml, sdk/typescript, crates/kit-host. Doku: docs/architecture/plugin-runtime.md, docs/plugins/.

## Ablauf

1. Ein Plugin ist ein Ordner mit `plugin.toml` und einer WASM-Komponente. Installation aus einem Ordner (Dev-Modus mit Reload) oder aus einem GitHub-Release.
2. Der Nutzer genehmigt die Capabilities bei der Installation. Die Genehmigungen liegen in den App-Daten des Geräts, **nie im Workspace**. Updates mit neuen Rechten warten auf Freigabe.
3. `enabled_plugins` im Manifest schaltet Plugins pro Workspace ein.
4. Grenzen pro Call: 256 MiB Speicher, 1 s eigene CPU, 120 s gesamt. WASI-Imports trappen (kein Dateisystem, keine Sockets). Nach drei Fehlern in kurzer Zeit wird das Plugin gestoppt. Jedes Plugin läuft auf einem eigenen Thread.
5. Die UI liefert das Plugin als Knotenbaum (max. 10.000 Knoten, 64 Ebenen), gezeichnet wird sie von app-ui mit dem Widget-Kit.
6. Settings über das `config`-Interface mit den Scopes Workspace (`.noura/settings/<id>.yaml`, wird synchronisiert) und Device (App-Daten).

## Beispiel-Manifest (crates/plugins/tasks/plugin.toml, gekürzt)

~~~toml
id = "tasks"
entry = "tasks_plugin.wasm"
[[capabilities]]
name = "workspace-read"
[[capabilities]]
name = "object-types"
[[capabilities]]
name = "tools"
read-only = ["list"]
~~~

Capabilities: workspace-read, views, object-types, network (hosts), commands (targets), inbox-sections, settings, tools, ai, speech, global-shortcuts, paste, menu-bar-items, notifications, events.

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Ein Capability-Manifest mit expliziter Genehmigung, Genehmigungen getrennt von den Nutzdaten speichern, Read-only-Tools nur aus der Genehmigung ablesen (nie aus dem Manifest), Fehlerbudget mit Auto-Stopp, deklarative UI als Knotenbaum mit Größenlimits.
- **Anpassen**: Das WASM-Hosting hängt von der Laufzeit ab. Für Web-Apps sind oft Webhooks oder isolierte Worker einfacher. Wasmtime hat Bindings für mehrere Sprachen, deren Reife pro Sprache bitte separat prüfen.
