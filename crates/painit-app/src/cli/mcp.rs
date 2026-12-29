//! Minimal Model Context Protocol server over stdio for local AI agents.
//!
//! The server speaks newline-delimited JSON-RPC 2.0 on stdin/stdout and
//! exposes tools that answer through the running painit window. When painit
//! is not running the server still starts, but each tool call returns an
//! `isError` result explaining that no window is listening.

use std::ffi::OsString;
use std::io::{BufRead as _, Write as _};

use painit_ui::agent::{AgentRequest, AgentResponse};
use serde_json::{Map, Value as JsonValue, json};

use super::agent::VaultTarget;

const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Runs the MCP server on stdio until stdin closes.
///
/// # Errors
///
/// Returns an error when the command line is invalid or stdio fails.
pub(crate) fn run(args: &[OsString]) -> anyhow::Result<()> {
    let (target, help) = parse_args(args).map_err(anyhow::Error::msg)?;
    if help {
        write_stdout(&usage())?;
        return Ok(());
    }
    let stdin = std::io::stdin();
    let mut stdout = std::io::BufWriter::new(std::io::stdout());
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = handle_line(trimmed, &target) {
            serde_json::to_writer(&mut stdout, &response)?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn parse_args(args: &[OsString]) -> Result<(VaultTarget, bool), String> {
    let mut vault = None;
    let mut help = false;
    let mut iterator = args.iter();
    while let Some(argument) = iterator.next() {
        let text = argument.to_string_lossy();
        if text == "-h" || text == "--help" {
            help = true;
            continue;
        }
        if let Some(value) = text.strip_prefix("--vault=") {
            vault = Some(value.to_owned());
            continue;
        }
        if text == "--vault" {
            let value = iterator
                .next()
                .ok_or_else(|| "--vault needs a folder path or name".to_owned())?;
            vault = Some(value.to_string_lossy().into_owned());
            continue;
        }
        return Err(format!(
            "unknown MCP option `{text}`; try `painit mcp --help`"
        ));
    }
    let target = vault
        .as_deref()
        .map_or_else(|| Ok(VaultTarget::default()), VaultTarget::from_argument)?;
    Ok((target, help))
}

fn usage() -> String {
    format!(
        "painit {} MCP server\n\
         \n\
         Usage:\n\
         \u{20} painit mcp [--vault <path|name>]\n\
         \n\
         Speaks the Model Context Protocol over stdin/stdout (JSON-RPC 2.0, one message per\n\
         line) and forwards tool calls to the running painit window through its local socket.\n\
         Tools: search, backlinks, frontmatter, bases_list, bases_query, create_note,\n\
         append_note, update_note, set_property, remove_property. Each tool also takes an\n\
         optional `vault` argument to override --vault. Without --vault the most recently used\n\
         open vault answers. Write tools need Local CLI and MCP writes enabled for the vault and\n\
         accept `dry_run: true` to preview. Calls fail with an error when painit is not running.\n",
        env!("PAINIT_VERSION")
    )
}

fn write_stdout(text: &str) -> anyhow::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()?;
    Ok(())
}

fn handle_line(line: &str, target: &VaultTarget) -> Option<JsonValue> {
    let mut dispatch = |vault_override: Option<&str>, request: AgentRequest| {
        let selected = match vault_override {
            Some(raw) => VaultTarget::from_argument(raw)?,
            None => target.clone(),
        };
        selected.send(&request)
    };
    handle_line_with(line, &mut dispatch)
}

fn handle_line_with(
    line: &str,
    dispatch: &mut impl FnMut(Option<&str>, AgentRequest) -> Result<AgentResponse, String>,
) -> Option<JsonValue> {
    let message: JsonValue = match serde_json::from_str(line) {
        Ok(message) => message,
        Err(error) => {
            return Some(error_response(
                &JsonValue::Null,
                -32_700,
                &format!("parse error: {error}"),
            ));
        }
    };
    handle_message(&message, dispatch)
}

fn handle_message(
    message: &JsonValue,
    dispatch: &mut impl FnMut(Option<&str>, AgentRequest) -> Result<AgentResponse, String>,
) -> Option<JsonValue> {
    let id = message.get("id").cloned();
    let method = message
        .get("method")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    match method {
        "notifications/initialized" | "initialized" => None,
        "initialize" => Some(ok_response(
            &id.unwrap_or(JsonValue::Null),
            &initialize_result(message.get("params")),
        )),
        "ping" => Some(ok_response(&id.unwrap_or(JsonValue::Null), &json!({}))),
        "tools/list" => Some(ok_response(
            &id.unwrap_or(JsonValue::Null),
            &json!({"tools": tool_definitions()}),
        )),
        "tools/call" => Some(handle_tool_call(
            &id.unwrap_or(JsonValue::Null),
            message.get("params"),
            dispatch,
        )),
        _ => {
            let id = id?;
            Some(error_response(
                &id,
                -32_601,
                &format!("method not found: {method}"),
            ))
        }
    }
}

fn initialize_result(params: Option<&JsonValue>) -> JsonValue {
    let requested = params
        .and_then(|params| params.get("protocolVersion"))
        .and_then(JsonValue::as_str)
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
    let version = SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .find(|candidate| **candidate == requested)
        .copied()
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": {
            "tools": {},
        },
        "serverInfo": {
            "name": "painit",
            "version": env!("PAINIT_SEMVER"),
        },
        "instructions": "Query and edit the running painit desktop app's live vault: search notes, list backlinks, read frontmatter, run Bases views, and, when Local CLI and MCP writes are enabled for the vault, create, append to, and update notes and properties. Write tools accept dry_run to preview without writing.",
    })
}

#[allow(
    clippy::too_many_lines,
    reason = "the MCP tool list is one table of names, descriptions, and schemas"
)]
fn tool_definitions() -> JsonValue {
    json!([
        {
            "name": "search",
            "description": "Full-text and tag search over the live painit vault. Returns ranked note paths with title, matching field, score, line, and snippet.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Text to match against titles, aliases, paths, and note bodies."},
                    "tags": {"type": "array", "items": {"type": "string"}, "description": "Tags that must all be present."},
                    "limit": {"type": "integer", "minimum": 0, "description": "Maximum hits; defaults to 50, 0 means unlimited."},
                    "case_sensitive": {"type": "boolean", "description": "Match letter case when true."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                }
            }
        },
        {
            "name": "backlinks",
            "description": "List incoming links to a note, with source path, line number, excerpt, heading or block target, embed flag, and raw link text.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "Vault-relative note path or a note name; .md is implied."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["note"]
            }
        },
        {
            "name": "frontmatter",
            "description": "Read a note's typed frontmatter: title, aliases, tags, and all remaining YAML properties.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "Vault-relative note path or a note name; .md is implied."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["note"]
            }
        },
        {
            "name": "bases_list",
            "description": "List every .base file in the open vault as vault-relative paths.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                }
            }
        },
        {
            "name": "bases_query",
            "description": "Run a view of a .base file and return its columns, rows, cells, and groups as structured data.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "base": {"type": "string", "description": "Vault-relative or absolute .base path; .base is implied."},
                    "view": {"type": "string", "description": "View name or zero-based view index; defaults to the first view."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["base"]
            }
        },
        {
            "name": "create_note",
            "description": "Create a new Markdown note. Refuses an existing file, hidden paths, traversal, and symlinks. Requires Local CLI and MCP writes for the vault; dry_run checks the path and previews the text without writing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "Vault-relative note path or name; .md is implied."},
                    "content": {"type": "string", "description": "Note text; defaults to empty."},
                    "properties": {"type": "object", "description": "Frontmatter properties to write above the content."},
                    "dry_run": {"type": "boolean", "description": "Preview the result without writing."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["note"]
            }
        },
        {
            "name": "append_note",
            "description": "Append text to the end of an existing note. The earlier text is saved to local history first. Requires Local CLI and MCP writes; dry_run previews without writing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "Vault-relative note path or a note name; .md is implied."},
                    "content": {"type": "string", "description": "Text to append verbatim."},
                    "dry_run": {"type": "boolean", "description": "Preview the result without writing."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["note", "content"]
            }
        },
        {
            "name": "update_note",
            "description": "Replace an existing note's text. The earlier text is saved to local history first. Requires Local CLI and MCP writes; dry_run previews without writing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "Vault-relative note path or a note name; .md is implied."},
                    "content": {"type": "string", "description": "The note's new text."},
                    "dry_run": {"type": "boolean", "description": "Preview the result without writing."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["note", "content"]
            }
        },
        {
            "name": "set_property",
            "description": "Set a frontmatter property on a note, adding the frontmatter block when absent. Values may be strings, numbers, booleans, arrays of scalars, or null for an empty property. Requires Local CLI and MCP writes; dry_run previews without writing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "Vault-relative note path or a note name; .md is implied."},
                    "key": {"type": "string", "description": "Frontmatter property key."},
                    "value": {"description": "Property value as JSON."},
                    "dry_run": {"type": "boolean", "description": "Preview the result without writing."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["note", "key", "value"]
            }
        },
        {
            "name": "remove_property",
            "description": "Remove a frontmatter property from a note, removing the block when it was the last one. Requires Local CLI and MCP writes; dry_run previews without writing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type": "string", "description": "Vault-relative note path or a note name; .md is implied."},
                    "key": {"type": "string", "description": "Frontmatter property key."},
                    "dry_run": {"type": "boolean", "description": "Preview the result without writing."},
                    "vault": {"type": "string", "description": "Vault folder path or folder name; overrides the server's --vault."}
                },
                "required": ["note", "key"]
            }
        }
    ])
}

fn handle_tool_call(
    id: &JsonValue,
    params: Option<&JsonValue>,
    dispatch: &mut impl FnMut(Option<&str>, AgentRequest) -> Result<AgentResponse, String>,
) -> JsonValue {
    let name = params
        .and_then(|params| params.get("name"))
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let arguments = params
        .and_then(|params| params.get("arguments"))
        .cloned()
        .unwrap_or_else(|| JsonValue::Object(Map::new()));
    let outcome = match tool_request(name, &arguments) {
        Ok((vault, request)) => match dispatch(vault.as_deref(), request) {
            Ok(response) => tool_result(&response),
            Err(error) => tool_error(&error),
        },
        Err(error) => tool_error(&error),
    };
    ok_response(id, &outcome)
}

fn tool_request(
    name: &str,
    arguments: &JsonValue,
) -> Result<(Option<String>, AgentRequest), String> {
    let args = arguments
        .as_object()
        .ok_or_else(|| "tool arguments must be an object".to_owned())?;
    let vault = optional_string(args, "vault")?;
    let request = match name {
        "search" => {
            let query = optional_string(args, "query")?.unwrap_or_default();
            let tags = string_list(args, "tags")?;
            if query.trim().is_empty() && tags.is_empty() {
                return Err("search needs a non-empty `query` or at least one tag".to_owned());
            }
            let limit = optional_usize(args, "limit")?.unwrap_or(50);
            let case_sensitive = optional_bool(args, "case_sensitive")?.unwrap_or(false);
            AgentRequest::new(
                "search".to_owned(),
                json!({
                    "query": query,
                    "tags": tags,
                    "limit": limit,
                    "case_sensitive": case_sensitive,
                }),
            )
        }
        "backlinks" => AgentRequest::new(
            "backlinks".to_owned(),
            json!({"note": required_string(args, "note")?}),
        ),
        "frontmatter" => AgentRequest::new(
            "frontmatter".to_owned(),
            json!({"note": required_string(args, "note")?}),
        ),
        "bases_list" => AgentRequest::new("bases_list".to_owned(), json!({})),
        "bases_query" => AgentRequest::new(
            "bases_query".to_owned(),
            json!({
                "base": required_string(args, "base")?,
                "view": optional_string(args, "view")?,
            }),
        ),
        "create_note" => {
            let properties = match args.get("properties") {
                None | Some(JsonValue::Null) => JsonValue::Null,
                Some(value @ JsonValue::Object(_)) => value.clone(),
                Some(_) => return Err("`properties` must be an object".to_owned()),
            };
            AgentRequest::new(
                "create_note".to_owned(),
                json!({
                    "note": required_string(args, "note")?,
                    "content": optional_string(args, "content")?,
                    "properties": properties,
                    "dry_run": optional_bool(args, "dry_run")?.unwrap_or(false),
                }),
            )
        }
        "append_note" => AgentRequest::new(
            "append_note".to_owned(),
            json!({
                "note": required_string(args, "note")?,
                "content": required_string(args, "content")?,
                "dry_run": optional_bool(args, "dry_run")?.unwrap_or(false),
            }),
        ),
        "update_note" => AgentRequest::new(
            "update_note".to_owned(),
            json!({
                "note": required_string(args, "note")?,
                "content": required_text(args, "content")?,
                "dry_run": optional_bool(args, "dry_run")?.unwrap_or(false),
            }),
        ),
        "set_property" => AgentRequest::new(
            "set_property".to_owned(),
            json!({
                "note": required_string(args, "note")?,
                "key": required_string(args, "key")?,
                "value": required_value(args, "value")?.clone(),
                "dry_run": optional_bool(args, "dry_run")?.unwrap_or(false),
            }),
        ),
        "remove_property" => AgentRequest::new(
            "remove_property".to_owned(),
            json!({
                "note": required_string(args, "note")?,
                "key": required_string(args, "key")?,
                "dry_run": optional_bool(args, "dry_run")?.unwrap_or(false),
            }),
        ),
        other => return Err(format!("unknown tool `{other}`")),
    };
    Ok((vault, request))
}

fn required_string(args: &Map<String, JsonValue>, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(JsonValue::as_str)
        .map(str::to_owned)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("`{key}` must be a non-empty string"))
}

fn required_text(args: &Map<String, JsonValue>, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(JsonValue::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("`{key}` must be a string"))
}

fn required_value<'a>(
    args: &'a Map<String, JsonValue>,
    key: &str,
) -> Result<&'a JsonValue, String> {
    args.get(key).ok_or_else(|| format!("`{key}` is required"))
}

fn optional_string(args: &Map<String, JsonValue>, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .map(|text| Some(text.to_owned()))
            .ok_or_else(|| format!("`{key}` must be a string")),
    }
}

fn string_list(args: &Map<String, JsonValue>, key: &str) -> Result<Vec<String>, String> {
    match args.get(key) {
        None | Some(JsonValue::Null) => Ok(Vec::new()),
        Some(JsonValue::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("`{key}` must be an array of strings"))
            })
            .collect(),
        Some(_) => Err(format!("`{key}` must be an array of strings")),
    }
}

fn optional_usize(args: &Map<String, JsonValue>, key: &str) -> Result<Option<usize>, String> {
    match args.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => {
            let number = value
                .as_u64()
                .ok_or_else(|| format!("`{key}` must be a non-negative integer"))?;
            usize::try_from(number)
                .map(Some)
                .map_err(|_| format!("`{key}` is too large"))
        }
    }
}

fn optional_bool(args: &Map<String, JsonValue>, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be a boolean")),
    }
}

fn tool_result(response: &AgentResponse) -> JsonValue {
    if response.ok {
        let result = response.result.clone().unwrap_or(JsonValue::Null);
        let text = serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string());
        json!({
            "content": [{"type": "text", "text": text}],
            "structuredContent": result,
            "isError": false,
        })
    } else {
        tool_error(
            response
                .error
                .as_deref()
                .unwrap_or("the query failed without a diagnostic"),
        )
    }
}

fn tool_error(message: &str) -> JsonValue {
    json!({
        "content": [{"type": "text", "text": message}],
        "isError": true,
    })
}

fn ok_response(id: &JsonValue, result: &JsonValue) -> JsonValue {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error_response(id: &JsonValue, code: i64, message: &str) -> JsonValue {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        },
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::indexing_slicing,
        reason = "tests assert on fixed JSON response positions"
    )]

    use super::{handle_line_with, tool_request};
    use painit_ui::agent::{AgentRequest, AgentResponse};
    use serde_json::{Value as JsonValue, json};

    #[allow(
        clippy::needless_pass_by_value,
        reason = "the helper clones a canned response for each call"
    )]
    fn call(line: &str, response: AgentResponse) -> Option<JsonValue> {
        let mut seen: Vec<AgentRequest> = Vec::new();
        let mut dispatch = |_vault: Option<&str>, request: AgentRequest| {
            seen.push(request);
            Ok(response.clone())
        };
        let answer = handle_line_with(line, &mut dispatch);
        let _ = seen;
        answer
    }

    #[test]
    fn initialize_negotiates_a_supported_protocol_version() {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}});
        let response = call(&request.to_string(), AgentResponse::ok(json!({}))).expect("response");
        assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(response["result"]["serverInfo"]["name"], "painit");
        assert_eq!(
            response["result"]["serverInfo"]["version"],
            env!("PAINIT_SEMVER")
        );
        assert!(response["result"]["capabilities"]["tools"].is_object());
    }

    #[test]
    fn tools_list_names_every_tool() {
        let request = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
        let response = call(&request.to_string(), AgentResponse::ok(json!({}))).expect("response");
        let tools: Vec<&str> = response["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(
            tools,
            [
                "search",
                "backlinks",
                "frontmatter",
                "bases_list",
                "bases_query",
                "create_note",
                "append_note",
                "update_note",
                "set_property",
                "remove_property"
            ]
        );
    }

    #[test]
    fn write_tools_build_requests_with_dry_run_and_properties() {
        let (_, create) = tool_request(
            "create_note",
            &json!({
                "note": "Inbox/New",
                "content": "Body",
                "properties": {"status": "draft", "count": 2},
                "dry_run": true,
            }),
        )
        .expect("create request");
        assert_eq!(create.method, "create_note");
        assert_eq!(create.params["note"], "Inbox/New");
        assert_eq!(create.params["content"], "Body");
        assert_eq!(create.params["properties"]["status"], "draft");
        assert_eq!(create.params["properties"]["count"], 2);
        assert_eq!(create.params["dry_run"], true);

        let (_, append) = tool_request("append_note", &json!({"note": "A", "content": "more"}))
            .expect("append request");
        assert_eq!(append.method, "append_note");
        assert_eq!(append.params["content"], "more");
        assert_eq!(append.params["dry_run"], false);

        let (_, update) = tool_request("update_note", &json!({"note": "A", "content": ""}))
            .expect("update request");
        assert_eq!(update.method, "update_note");
        assert_eq!(update.params["content"], "");

        let (_, set) = tool_request(
            "set_property",
            &json!({"note": "A", "key": "status", "value": ["a", "b"], "dry_run": true}),
        )
        .expect("set request");
        assert_eq!(set.method, "set_property");
        assert_eq!(set.params["key"], "status");
        assert_eq!(set.params["value"], json!(["a", "b"]));
        assert_eq!(set.params["dry_run"], true);

        let (_, remove) = tool_request("remove_property", &json!({"note": "A", "key": "status"}))
            .expect("remove request");
        assert_eq!(remove.method, "remove_property");
        assert_eq!(remove.params["key"], "status");
    }

    #[test]
    fn a_tool_call_forwards_arguments_and_wraps_the_result() {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "search", "arguments": {"query": "needle", "tags": ["topic"], "limit": 5}},
        });
        let mut seen = None;
        let mut dispatch = |_vault: Option<&str>, request: AgentRequest| {
            seen = Some(request);
            Ok(AgentResponse::ok(json!({"hits": [{"path": "A.md"}]})))
        };
        let response = handle_line_with(&request.to_string(), &mut dispatch).expect("response");
        let request = seen.expect("forwarded");
        assert_eq!(request.method, "search");
        assert_eq!(request.params["query"], "needle");
        assert_eq!(request.params["limit"], 5);
        assert_eq!(response["result"]["isError"], false);
        assert_eq!(
            response["result"]["structuredContent"]["hits"][0]["path"],
            "A.md"
        );
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("A.md"))
        );
    }

    #[test]
    fn a_failed_dispatch_becomes_a_tool_error() {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {"name": "backlinks", "arguments": {"note": "A.md"}},
        });
        let mut dispatch = |_vault: Option<&str>, _request: AgentRequest| {
            Err("no running painit is listening".to_owned())
        };
        let response = handle_line_with(&request.to_string(), &mut dispatch).expect("response");
        assert_eq!(response["result"]["isError"], true);
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("no running painit"))
        );
    }

    #[test]
    fn malformed_args_and_unknown_tools_are_refused() {
        assert!(tool_request("search", &json!({"tags": ["a"]})).is_ok());
        assert!(tool_request("search", &json!({})).is_err());
        assert!(tool_request("backlinks", &json!({})).is_err());
        assert!(tool_request("search", &json!({"query": "x", "tags": "nope"})).is_err());
        assert!(tool_request("search", &json!({"query": "x", "limit": -1})).is_err());
        assert!(tool_request("create_note", &json!({})).is_err());
        assert!(tool_request("create_note", &json!({"note": "A", "properties": "nope"})).is_err());
        assert!(tool_request("append_note", &json!({"note": "A", "content": ""})).is_err());
        assert!(tool_request("update_note", &json!({"note": "A"})).is_err());
        assert!(tool_request("set_property", &json!({"note": "A", "key": "k"})).is_err());
        assert!(
            tool_request("set_property", &json!({"note": "A", "key": "", "value": 1})).is_err()
        );
        assert!(tool_request("remove_property", &json!({"note": "A"})).is_err());
        assert!(tool_request("create_note", &json!({"note": "A", "dry_run": "yes"})).is_err());
        assert!(tool_request("nope", &json!({})).is_err());
    }

    #[test]
    fn a_vault_argument_is_forwarded_as_an_override() {
        let (vault, request) =
            tool_request("frontmatter", &json!({"note": "A", "vault": "Notes"})).expect("request");
        assert_eq!(vault.as_deref(), Some("Notes"));
        assert_eq!(request.method, "frontmatter");
    }

    #[test]
    fn a_parse_error_gets_a_json_rpc_error() {
        let mut dispatch =
            |_vault: Option<&str>, _request: AgentRequest| Ok(AgentResponse::ok(json!({})));
        let response = handle_line_with("not json", &mut dispatch).expect("response");
        assert_eq!(response["error"]["code"], -32_700);
    }

    #[test]
    fn notifications_get_no_response() {
        let line = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
        let mut dispatch =
            |_vault: Option<&str>, _request: AgentRequest| Ok(AgentResponse::ok(json!({})));
        assert!(handle_line_with(&line, &mut dispatch).is_none());
    }
}
