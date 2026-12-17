# noura – Architektur

[← noura](README.md)

## Schichten und Zuständigkeiten (AGENTS.md "Code Ownership Boundaries")

~~~text
apps/desktop          Binary: Fenster, Menüs, Drag & Drop, Packaging, Updates
crates/app-ui         egui-Screens + Widget-Kit für Plugin-UIs (ruft nur app-core)
crates/app-core       Produktlogik und View-State ohne UI (wiederverwendbar für Mobile), KI-Runtime
crates/local-core     Dateisystem, atomare Writes, Index, Watcher, Reconciliation, Credentials
crates/workspace-format  Parsen/Validieren/kanonisches Serialisieren, ohne IO
crates/plugin-host    Wasmtime-Host, prüft Capabilities
crates/plugin-sdk     WIT-Interfaces + Rust-Autorenbibliothek
crates/plugins/*      Erstanbieter-Plugins (ai, calendar, dictation, projects, tasks, transcription, hello)
crates/speech         Audioaufnahme, lokales STT, Modell-Downloads
crates/orb-runtime    Sandbox für Befehle von Agenten, Egress-Proxy, Browser
crates/mcp-server     MCP-Adapter über dieselben Services
crates/collab-sandbox(-guest)  CRDT-Edits (yrs) in einer Wasmtime-Sandbox
crates/sync-*         Protokoll, Key-Envelope, Server, Store-Traits, SQLite- und Postgres-Store
crates/account-web    WASM-Modul für Passkey-Zeremonien und Share-Viewer
~~~

Der Desktop und der MCP-Server rufen dieselben Rust-Services auf (README.md, Mermaid-Diagramm "How Noura stores your workspace").

## Architektur-Invarianten (AGENTS.md "Architecture Invariants")

- Dauerhafte Daten nie nur in SQLite speichern. Lokale SQLite-Datenbanken werden nie synchronisiert.
- Ein Pfad ist nie die dauerhafte Identität eines Objekts.
- Lokale Funktionen hängen nie von der Cloud ab.
- Fremden OSS-Code nur nach geprüfter Lizenz und Herkunft übernehmen (dokumentiert unter docs/provenance/).
- Workspace-Dateien sind der kanonische Zustand. Externe Änderungen werden immer unterstützt.
- Managed Sync ist immer E2E-verschlüsselt. Der Server braucht keinen Klartext.
- Eine Änderung gilt erst als erfolgreich, wenn die Datei dauerhaft geschrieben ist. Index, Cache und Events können einen fehlgeschlagenen Write nicht zum Erfolg machen.

## Kernel oder Plugin? (docs/architecture/plugin-runtime.md "Kernel or plugin")

Neue Features starten als Plugin. Die Entscheidung folgt vier Stufen: (1) Plugin auf vorhandenen Interfaces, (2) Plugin auf einem erweiterten WIT-Interface hinter einer Capability, (3) Kernel-Engine hinter einer Capability, das Plugin trifft die Produktentscheidungen (Beispiel: speech), (4) echtes Kernel-Feature, das nur per ADR entsteht.

## Weitere Architektur-Dokumente im Repo

- docs/architecture/local-core.md: Writes, Recovery, Undo
- docs/architecture/ai-runtime.md: KI-Loop, Freigaben, Orbs, Leases
- docs/architecture/orb-runtime.md: Sandbox, Egress-Proxy, Toolchains, Browser
- docs/architecture/plugin-runtime.md: Plugins, Capabilities, Storage-Vertrag
- docs/architecture/sync-server.md: Vertrauensgrenze des Servers
- docs/workspace-format/v1.md (~74 KB) und sync-v2.md (~420 KB): Formatspezifikationen

## Was man beim Nachbauen beachten sollte

- Die strikte Trennung "Format-Crate ohne IO → Engine mit IO → Produktlogik ohne UI → UI" lässt sich in jedem Stack nachbauen, zum Beispiel als Domain-, Infrastructure-, Application- und UI-Projekte. Daraus folgt: Die Format- und Validierungslogik ist ohne Dateisystem testbar.
- Die Invariante "erst dauerhaft schreiben, dann Index und Events" entspricht in Datenbank-Stacks dem Outbox-Pattern.
