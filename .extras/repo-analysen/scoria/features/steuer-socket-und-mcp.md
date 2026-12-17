# Scoria – Steuer-Socket und MCP-Server

[← Scoria](../README.md) · Vergleich: [../../vergleich/mcp.md](../../vergleich/mcp.md)

**Dateien**: crates/scoria-control/src (protocol.rs, methods.rs, client.rs, net.rs), crates/scoria/src/control.rs, crates/scoria-mcp/src (main.rs, tools.rs, rpc.rs, app.rs, base64.rs).

## Steuer-Socket

Zeilenbasiertes JSON über einen Unix-Socket, eine Anfrage pro Zeile. Ein Test, eine Shell oder der MCP-Server kann damit einen Vault öffnen, Tasten senden und das ganze Fenster als JSON zurücklesen (Modulkommentar in lib.rs).

**27 Methoden** (methods.rs): ping, protocol, wait_loaded, wait_idle, state, open, open_path, set_mode, uri, command, keys, type, click, mouse, drop, scroll, modifiers, set_selection, scroll_to, focus, window, read_file, write_file, list_files, list_commands, notice_clear, quit.

**Eine Tabelle als einzige Quelle** (methods.rs Kopfkommentar): `METHODS` beschreibt jede Methode mit Parametern und Hilfetext. Die App beantwortet `protocol` daraus, der MCP-Server erzeugt seine Tool-Schemas daraus (`params_schema`), und ein Doku-Test liest dieselbe Tabelle. Eine Methode kann also nicht an einer Stelle fehlen.

**Sicherheit**: Der vorhersagbare Instanz-Socket (Übergabe an ein laufendes Fenster) beantwortet nur 8 Methoden (`INSTANCE_METHODS`: ping, protocol, wait_loaded, open, open_path, set_mode, uri, window). Tastendruck, Dateizugriff und Fenster-Auslesen gibt es nur über den nicht vorhersagbaren `--control`-Socket.

## scoria-mcp

Ein MCP-Server über stdio, der Scoria startet und über den Socket fernsteuert. Auf stdout kommt nur das Protokoll, alle Logs gehen nach stderr (main.rs). Eingesetzt wird er zum Beispiel für die README-Aufnahmen, die per Skript über den Socket entstehen (tools/readme-recording, README.md).

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Eine Methodentabelle als einzige Quelle für Protokoll, MCP-Schema und Doku. Gefährliche Methoden nur auf einem separaten, nicht vorhersagbaren Kanal. stdout strikt fürs Protokoll.
- **Anpassen**: Für Web-Apps übernimmt Playwright o. Ä. die UI-Fernsteuerung. Das Single-Source-Prinzip lässt sich über OpenAPI oder Attribute umsetzen.
