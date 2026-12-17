# noura – MCP-Server

[← noura](../README.md) · Vergleich: [../../vergleich/mcp.md](../../vergleich/mcp.md)

**Zweck**: Externe KI-Tools (Claude Desktop, Cursor …) erhalten Zugriff auf den Workspace.

**Dateien**: crates/mcp-server/src/lib.rs, main.rs, probe.rs. Doku: plugin-runtime.md "MCP", README.md.

## Ablauf

Transport über stdio (rmcp mit `transport-io`). Der Server öffnet dieselbe `WorkspaceEngine` wie der Desktop und startet Plugins über den Plugin-Service von app-core mit den Genehmigungen des Geräts. Laut AGENTS.md "duplicates no business logic".

**Tools**: `workspace.search`, `workspace.read`, `notes.create`, `notes.update`, `links.backlinks`, `links.outgoing`, `links.unlinked`, dazu `<plugin>.<tool>` für jedes aktivierte Plugin (z. B. `tasks.list`).

~~~rust
// crates/mcp-server/src/lib.rs Z. 234 ff. (gekürzt)
#[tool_router(router = tool_router)]
impl NouraMcp {
    #[tool(name = "workspace.search", description = "Search the workspace's notes and other files. ...")]
    async fn workspace_search(&self, Parameters(input): Parameters<SearchParams>) -> Result<String, String> {
        let query = SearchQuery { text: input.query, object_type: input.object_type, ... };
        self.run(move |agent| { let hits = agent.workspace().search(&query)?; Ok(Value::Array(hits.iter().map(hit_json).collect())) }).await
    }
}
~~~

**Hinweis**: MCP-Aktionen laufen **ohne** Rückfrage pro Call (README.md). Die Tool-Freigaben gelten nur für den Chat in der App.

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: MCP als dünner Adapter über die vorhandenen Application-Services, Plugin-Tools mit Namespace `<plugin>.<tool>`.
- **Anpassen**: offizielles MCP-SDK der Zielsprache verwenden (es gibt SDKs unter anderem für C#, TypeScript und Python). Bei Remote-Betrieb (HTTP statt stdio) Authentifizierung ergänzen.
- **Stolperfalle**: Ohne Freigaben braucht der MCP-Zugang dieselbe Autorisierung wie die normale API.
