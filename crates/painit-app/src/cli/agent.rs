//! Query and write commands that talk to the running painit window.
//!
//! Every command sends one JSON request over the same per-vault socket the
//! single-instance handover uses and prints the answer. Nothing touches a
//! vault when painit is not running: the commands exist only against a live
//! window.

#![allow(
    clippy::indexing_slicing,
    reason = "serde_json's Index on Value returns null for missing fields instead of panicking; tests index fixed result positions"
)]

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use painit_ui::agent::{AgentRequest, AgentResponse};
use serde_json::{Map, Value as JsonValue, json};

use super::target;

/// Where a query should go: an explicit vault path, a folder name, or the most
/// recently touched live window when neither is given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VaultTarget {
    pub(crate) path: Option<PathBuf>,
    pub(crate) name: Option<String>,
}

impl VaultTarget {
    /// Resolves a `--vault` value to an existing path or a window folder name.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the value names a missing path.
    pub(crate) fn from_argument(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("--vault needs a folder path or name".to_owned());
        }
        let candidate = target::absolute(Path::new(trimmed));
        if candidate.exists() {
            let resolved = target::resolve(&candidate)?;
            return Ok(Self {
                path: Some(resolved.vault().to_path_buf()),
                name: None,
            });
        }
        if trimmed.contains(['/', '\\']) || trimmed.starts_with('.') {
            return Err(format!("vault folder `{trimmed}` does not exist"));
        }
        Ok(Self {
            path: None,
            name: Some(trimmed.to_owned()),
        })
    }

    /// Sends one request to the matching running painit.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when no running painit answers.
    pub(crate) fn send(&self, request: &AgentRequest) -> Result<AgentResponse, String> {
        send(self.path.as_deref(), self.name.as_deref(), request)
    }
}

#[cfg(unix)]
fn send(
    vault: Option<&Path>,
    folder_name: Option<&str>,
    request: &AgentRequest,
) -> Result<AgentResponse, String> {
    super::instance::send_agent_request(vault, folder_name, request)
}

#[cfg(not(unix))]
fn send(
    _vault: Option<&Path>,
    _folder_name: Option<&str>,
    _request: &AgentRequest,
) -> Result<AgentResponse, String> {
    Err("agent queries need a running painit on a Unix socket".to_owned())
}

/// Runs `painit search`, `backlinks`, `frontmatter`, `bases`, `create`,
/// `append`, `update`, `property`, or `mcp`.
///
/// Returns `None` when the first argument is not a command, so the caller
/// continues with the normal window-opening command line.
pub(crate) fn run_subcommand(args: &[OsString]) -> Option<anyhow::Result<()>> {
    let first = args.first()?.to_string_lossy();
    let rest = &args[1..];
    match first.as_ref() {
        "search" | "backlinks" | "frontmatter" | "bases" => Some(run_query(first.as_ref(), rest)),
        "create" | "append" | "update" | "property" => Some(run_write(first.as_ref(), rest)),
        "mcp" => Some(super::mcp::run(rest)),
        _ => None,
    }
}

#[derive(Debug, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the parsed command line mirrors independent switch flags"
)]
struct ParsedArgs {
    positionals: Vec<String>,
    vault: Option<String>,
    json: bool,
    help: bool,
    tags: Vec<String>,
    limit: Option<usize>,
    case_sensitive: bool,
    view: Option<String>,
    dry_run: bool,
    content: Option<String>,
    properties: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlagKind {
    Switch,
    Value,
}

fn allowed_flags(command: &str) -> Vec<(&'static str, FlagKind)> {
    let mut flags = vec![
        ("help", FlagKind::Switch),
        ("json", FlagKind::Switch),
        ("vault", FlagKind::Value),
    ];
    match command {
        "search" => flags.extend([
            ("tag", FlagKind::Value),
            ("limit", FlagKind::Value),
            ("case-sensitive", FlagKind::Switch),
        ]),
        "bases query" => flags.push(("view", FlagKind::Value)),
        "create" => flags.extend([
            ("content", FlagKind::Value),
            ("property", FlagKind::Value),
            ("dry-run", FlagKind::Switch),
        ]),
        "append" | "update" => {
            flags.extend([("content", FlagKind::Value), ("dry-run", FlagKind::Switch)]);
        }
        "property set" | "property remove" => {
            flags.push(("dry-run", FlagKind::Switch));
        }
        _ => {}
    }
    flags
}

fn parse_args(args: &[OsString], command: &str) -> Result<ParsedArgs, String> {
    let allowed = allowed_flags(command);
    let mut parsed = ParsedArgs::default();
    let mut iterator = args.iter();
    let mut literal = false;
    while let Some(argument) = iterator.next() {
        let text = argument.to_string_lossy();
        if !literal && text == "--" {
            literal = true;
            continue;
        }
        if literal || !text.starts_with('-') || text == "-" {
            parsed.positionals.push(text.into_owned());
            continue;
        }
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) => (
                name.trim_start_matches('-').to_owned(),
                Some(value.to_owned()),
            ),
            None => (text.trim_start_matches('-').to_owned(), None),
        };
        if name == "h" {
            parsed.help = true;
            continue;
        }
        let Some((flag, kind)) = allowed.iter().find(|(flag, _)| *flag == name).copied() else {
            return Err(format!(
                "unknown option `--{name}` for `painit {command}`; try --help"
            ));
        };
        let value = match kind {
            FlagKind::Switch => {
                if inline.is_some() {
                    return Err(format!("--{flag} takes no value"));
                }
                None
            }
            FlagKind::Value => {
                if let Some(value) = inline {
                    Some(value)
                } else {
                    let next = iterator
                        .next()
                        .ok_or_else(|| format!("--{flag} needs a value"))?;
                    Some(next.to_string_lossy().into_owned())
                }
            }
        };
        match flag {
            "help" => parsed.help = true,
            "json" => parsed.json = true,
            "vault" => parsed.vault = Some(require_value(flag, value)?),
            "tag" => parsed.tags.push(require_value(flag, value)?),
            "limit" => {
                let raw = require_value(flag, value)?;
                let limit = raw
                    .parse::<usize>()
                    .map_err(|_| format!("--limit needs a non-negative number, got `{raw}`"))?;
                parsed.limit = Some(limit);
            }
            "case-sensitive" => parsed.case_sensitive = true,
            "view" => parsed.view = Some(require_value(flag, value)?),
            "dry-run" => parsed.dry_run = true,
            "content" => parsed.content = Some(value.unwrap_or_default()),
            "property" => parsed.properties.push(require_value(flag, value)?),
            other => return Err(format!("unhandled option `--{other}`")),
        }
    }
    Ok(parsed)
}

fn require_value(flag: &str, value: Option<String>) -> Result<String, String> {
    let value = value.unwrap_or_default();
    if value.trim().is_empty() {
        return Err(format!("--{flag} needs a value"));
    }
    Ok(value)
}

enum WriteKind {
    Create {
        note: String,
        content: String,
        properties: Map<String, JsonValue>,
        dry_run: bool,
    },
    Append {
        note: String,
        content: String,
        dry_run: bool,
    },
    Update {
        note: String,
        content: String,
        dry_run: bool,
    },
    SetProperty {
        note: String,
        key: String,
        value: JsonValue,
        dry_run: bool,
    },
    RemoveProperty {
        note: String,
        key: String,
        dry_run: bool,
    },
}

impl WriteKind {
    const fn method(&self) -> &'static str {
        match self {
            Self::Create { .. } => "create_note",
            Self::Append { .. } => "append_note",
            Self::Update { .. } => "update_note",
            Self::SetProperty { .. } => "set_property",
            Self::RemoveProperty { .. } => "remove_property",
        }
    }

    fn params(&self) -> JsonValue {
        match self {
            Self::Create {
                note,
                content,
                properties,
                dry_run,
            } => json!({
                "note": note,
                "content": content,
                "properties": (!properties.is_empty()).then(|| JsonValue::Object(properties.clone())),
                "dry_run": dry_run,
            }),
            Self::Append {
                note,
                content,
                dry_run,
            }
            | Self::Update {
                note,
                content,
                dry_run,
            } => json!({"note": note, "content": content, "dry_run": dry_run}),
            Self::SetProperty {
                note,
                key,
                value,
                dry_run,
            } => json!({"note": note, "key": key, "value": value, "dry_run": dry_run}),
            Self::RemoveProperty { note, key, dry_run } => {
                json!({"note": note, "key": key, "dry_run": dry_run})
            }
        }
    }

    fn to_request(&self) -> AgentRequest {
        let method = self.method().to_owned();
        AgentRequest::new(method, self.params())
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "the write command parser keeps each command's arguments readable side by side"
)]
fn run_write(subcommand: &str, args: &[OsString]) -> anyhow::Result<()> {
    let (parsed, kind) = match subcommand {
        "property" => {
            let Some(action) = args
                .first()
                .map(|value| value.to_string_lossy().into_owned())
            else {
                return Err(anyhow::Error::msg(property_usage()));
            };
            if action == "-h" || action == "--help" {
                write_stdout(&usage())?;
                return Ok(());
            }
            let command = format!("property {action}");
            let parsed = parse_args(&args[1..], &command).map_err(anyhow::Error::msg)?;
            if parsed.help {
                write_stdout(&usage())?;
                return Ok(());
            }
            match action.as_str() {
                "set" => {
                    if parsed.positionals.len() < 3 {
                        return Err(anyhow::Error::msg(
                            "`painit property set` needs a note, a key, and a value",
                        ));
                    }
                    let note = parsed.positionals[0].clone();
                    let key = parsed.positionals[1].clone();
                    let raw = parsed.positionals[2..].join(" ");
                    let value = parse_property_value(&raw);
                    let dry_run = parsed.dry_run;
                    (
                        parsed,
                        WriteKind::SetProperty {
                            note,
                            key,
                            value,
                            dry_run,
                        },
                    )
                }
                "remove" => {
                    if parsed.positionals.len() != 2 {
                        return Err(anyhow::Error::msg(
                            "`painit property remove` needs a note and a key",
                        ));
                    }
                    let note = parsed.positionals[0].clone();
                    let key = parsed.positionals[1].clone();
                    let dry_run = parsed.dry_run;
                    (parsed, WriteKind::RemoveProperty { note, key, dry_run })
                }
                other => {
                    return Err(anyhow::Error::msg(format!(
                        "unknown property action `{other}`; use `set` or `remove`"
                    )));
                }
            }
        }
        "create" => {
            let parsed = parse_args(args, "create").map_err(anyhow::Error::msg)?;
            if parsed.help {
                write_stdout(&usage())?;
                return Ok(());
            }
            let note = joined_positionals(&parsed.positionals, "note")?;
            let mut properties = Map::new();
            for raw in &parsed.properties {
                let (key, value) = parse_property_pair(raw)?;
                properties.insert(key, value);
            }
            let content = parsed.content.clone().unwrap_or_default();
            let dry_run = parsed.dry_run;
            (
                parsed,
                WriteKind::Create {
                    note,
                    content,
                    properties,
                    dry_run,
                },
            )
        }
        "append" | "update" => {
            let parsed = parse_args(args, subcommand).map_err(anyhow::Error::msg)?;
            if parsed.help {
                write_stdout(&usage())?;
                return Ok(());
            }
            let note = joined_positionals(&parsed.positionals, "note")?;
            let content = parsed.content.clone().ok_or_else(|| {
                anyhow::Error::msg(format!("`painit {subcommand}` needs --content <text>"))
            })?;
            let dry_run = parsed.dry_run;
            if subcommand == "append" {
                (
                    parsed,
                    WriteKind::Append {
                        note,
                        content,
                        dry_run,
                    },
                )
            } else {
                (
                    parsed,
                    WriteKind::Update {
                        note,
                        content,
                        dry_run,
                    },
                )
            }
        }
        other => {
            return Err(anyhow::Error::msg(format!(
                "unknown write command `{other}`"
            )));
        }
    };
    let target = parsed
        .vault
        .as_deref()
        .map_or_else(|| Ok(VaultTarget::default()), VaultTarget::from_argument)
        .map_err(anyhow::Error::msg)?;
    let response = target
        .send(&kind.to_request())
        .map_err(anyhow::Error::msg)?;
    if !response.ok {
        return Err(anyhow::Error::msg(response.error.unwrap_or_else(|| {
            "the running painit refused the write".to_owned()
        })));
    }
    let result = response.result.unwrap_or(JsonValue::Null);
    if parsed.json {
        let text = serde_json::to_string_pretty(&result)
            .map_err(|error| anyhow::Error::msg(error.to_string()))?;
        write_stdout(&format!("{text}\n"))?;
    } else {
        write_stdout(&render_write_human(&kind, &result))?;
    }
    Ok(())
}

fn parse_property_value(raw: &str) -> JsonValue {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return JsonValue::Null;
    }
    serde_json::from_str::<JsonValue>(trimmed).unwrap_or_else(|_| JsonValue::String(raw.to_owned()))
}

fn parse_property_pair(raw: &str) -> Result<(String, JsonValue), anyhow::Error> {
    let (key, value) = raw
        .split_once('=')
        .ok_or_else(|| anyhow::Error::msg(format!("--property needs key=value, got `{raw}`")))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(anyhow::Error::msg("--property needs a key"));
    }
    Ok((key.to_owned(), parse_property_value(value)))
}

fn render_write_human(kind: &WriteKind, result: &JsonValue) -> String {
    let path = result["path"].as_str().unwrap_or("");
    let dry_run = result["dry_run"].as_bool().unwrap_or(false);
    let changed = result["changed"].as_bool().unwrap_or(false);
    let snapshot = result["snapshot"].as_bool().unwrap_or(false);
    let key = result["key"]
        .as_str()
        .or(match kind {
            WriteKind::SetProperty { key, .. } | WriteKind::RemoveProperty { key, .. } => {
                Some(key.as_str())
            }
            _ => None,
        })
        .unwrap_or("");
    let mut out = String::new();
    if changed {
        let verb = match kind {
            WriteKind::Create { .. } => ("create", "Created"),
            WriteKind::Append { .. } => ("append to", "Appended to"),
            WriteKind::Update { .. } => ("update", "Updated"),
            WriteKind::SetProperty { .. } => ("set", "Set"),
            WriteKind::RemoveProperty { .. } => ("remove", "Removed"),
        };
        match kind {
            WriteKind::SetProperty { .. } => {
                if dry_run {
                    let _ = writeln!(out, "Would set {key} on {path}");
                } else {
                    let _ = writeln!(out, "Set {key} on {path}");
                }
            }
            WriteKind::RemoveProperty { .. } => {
                if dry_run {
                    let _ = writeln!(out, "Would remove {key} from {path}");
                } else {
                    let _ = writeln!(out, "Removed {key} from {path}");
                }
            }
            _ => {
                if dry_run {
                    let _ = writeln!(out, "Would {} {path}", verb.0);
                } else {
                    let _ = writeln!(out, "{} {path}", verb.1);
                }
            }
        }
    } else {
        match kind {
            WriteKind::SetProperty { .. } | WriteKind::RemoveProperty { .. } => {
                let _ = writeln!(out, "{key} unchanged on {path}");
            }
            _ => {
                let _ = writeln!(out, "No change to {path}");
            }
        }
    }
    if snapshot {
        out.push_str("Saved the earlier text to local history\n");
    }
    if dry_run && let Some(preview) = result["preview"].as_str() {
        out.push_str("Preview:\n");
        out.push_str(preview);
        if !preview.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

#[allow(
    clippy::too_many_lines,
    reason = "the subcommand parser keeps each command's arguments readable side by side"
)]
fn run_query(subcommand: &str, args: &[OsString]) -> anyhow::Result<()> {
    let (parsed, kind) = match subcommand {
        "bases" => {
            let Some(action) = args
                .first()
                .map(|value| value.to_string_lossy().into_owned())
            else {
                return Err(anyhow::Error::msg(bases_usage()));
            };
            if action == "-h" || action == "--help" {
                write_stdout(&usage())?;
                return Ok(());
            }
            let command = format!("bases {action}");
            let parsed = parse_args(&args[1..], &command).map_err(anyhow::Error::msg)?;
            if parsed.help {
                write_stdout(&usage())?;
                return Ok(());
            }
            match action.as_str() {
                "list" => {
                    if let Some(extra) = parsed.positionals.first() {
                        return Err(anyhow::Error::msg(format!(
                            "`painit bases list` takes no positional arguments (got `{extra}`)"
                        )));
                    }
                    (parsed, QueryKind::BasesList)
                }
                "query" => {
                    let base = joined_positionals(&parsed.positionals, "base path")?;
                    let view = parsed.view.clone();
                    (parsed, QueryKind::BasesQuery { base, view })
                }
                other => {
                    return Err(anyhow::Error::msg(format!(
                        "unknown bases action `{other}`; use `list` or `query`"
                    )));
                }
            }
        }
        "search" => {
            let parsed = parse_args(args, "search").map_err(anyhow::Error::msg)?;
            if parsed.help {
                write_stdout(&usage())?;
                return Ok(());
            }
            let query = parsed.positionals.join(" ");
            if query.trim().is_empty() && parsed.tags.is_empty() {
                return Err(anyhow::Error::msg(
                    "`painit search` needs a query or at least one --tag",
                ));
            }
            let limit = parsed.limit.unwrap_or(50);
            let kind = QueryKind::Search {
                query,
                tags: parsed.tags.clone(),
                limit,
                case_sensitive: parsed.case_sensitive,
            };
            (parsed, kind)
        }
        "backlinks" => {
            let parsed = parse_args(args, "backlinks").map_err(anyhow::Error::msg)?;
            if parsed.help {
                write_stdout(&usage())?;
                return Ok(());
            }
            let note = joined_positionals(&parsed.positionals, "note")?;
            (parsed, QueryKind::Backlinks { note })
        }
        "frontmatter" => {
            let parsed = parse_args(args, "frontmatter").map_err(anyhow::Error::msg)?;
            if parsed.help {
                write_stdout(&usage())?;
                return Ok(());
            }
            let note = joined_positionals(&parsed.positionals, "note")?;
            (parsed, QueryKind::Frontmatter { note })
        }
        other => {
            return Err(anyhow::Error::msg(format!(
                "unknown query command `{other}`"
            )));
        }
    };
    let target = parsed
        .vault
        .as_deref()
        .map_or_else(|| Ok(VaultTarget::default()), VaultTarget::from_argument)
        .map_err(anyhow::Error::msg)?;
    let request = kind.to_request();
    let response = target.send(&request).map_err(anyhow::Error::msg)?;
    if !response.ok {
        return Err(anyhow::Error::msg(response.error.unwrap_or_else(|| {
            "the running painit refused the query".to_owned()
        })));
    }
    let result = response.result.unwrap_or(JsonValue::Null);
    if parsed.json {
        let text = serde_json::to_string_pretty(&result)
            .map_err(|error| anyhow::Error::msg(error.to_string()))?;
        write_stdout(&format!("{text}\n"))?;
    } else {
        write_stdout(&render_human(&kind, &result))?;
    }
    Ok(())
}

enum QueryKind {
    Search {
        query: String,
        tags: Vec<String>,
        limit: usize,
        case_sensitive: bool,
    },
    Backlinks {
        note: String,
    },
    Frontmatter {
        note: String,
    },
    BasesList,
    BasesQuery {
        base: String,
        view: Option<String>,
    },
}

impl QueryKind {
    const fn method(&self) -> &'static str {
        match self {
            Self::Search { .. } => "search",
            Self::Backlinks { .. } => "backlinks",
            Self::Frontmatter { .. } => "frontmatter",
            Self::BasesList => "bases_list",
            Self::BasesQuery { .. } => "bases_query",
        }
    }

    fn params(&self) -> JsonValue {
        match self {
            Self::Search {
                query,
                tags,
                limit,
                case_sensitive,
            } => json!({
                "query": query,
                "tags": tags,
                "limit": limit,
                "case_sensitive": case_sensitive,
            }),
            Self::Backlinks { note } | Self::Frontmatter { note } => json!({"note": note}),
            Self::BasesList => json!({}),
            Self::BasesQuery { base, view } => json!({"base": base, "view": view}),
        }
    }

    fn to_request(&self) -> AgentRequest {
        let method = self.method().to_owned();
        AgentRequest::new(method, self.params())
    }
}

fn joined_positionals(positionals: &[String], label: &str) -> Result<String, anyhow::Error> {
    if positionals.is_empty() {
        return Err(anyhow::Error::msg(format!("missing {label}")));
    }
    Ok(positionals.join(" "))
}

#[allow(
    clippy::too_many_lines,
    reason = "one match arm per query shapes the short text output for that query"
)]
fn render_human(kind: &QueryKind, result: &JsonValue) -> String {
    let mut out = String::new();
    match kind {
        QueryKind::Search { .. } => {
            let hits = result["hits"].as_array().cloned().unwrap_or_default();
            if hits.is_empty() {
                out.push_str("No matches.\n");
                return out;
            }
            for hit in hits {
                let path = hit["path"].as_str().unwrap_or("");
                let title = hit["title"].as_str().unwrap_or("");
                let field = hit["matched_field"].as_str().unwrap_or("");
                let score = hit["score"].as_u64().unwrap_or(0);
                let _ = writeln!(out, "{path}\t{title}\t{field}\tscore {score}");
                if let Some(snippet) = hit["snippet"].as_str() {
                    let line = hit["line"].as_u64().unwrap_or(0);
                    let _ = writeln!(out, "  {line}: {snippet}");
                }
            }
        }
        QueryKind::Backlinks { .. } => {
            let backlinks = result["backlinks"].as_array().cloned().unwrap_or_default();
            if backlinks.is_empty() {
                out.push_str("No backlinks.\n");
                return out;
            }
            for backlink in backlinks {
                let source = backlink["source_path"].as_str().unwrap_or("");
                let line = backlink["line"].as_u64().unwrap_or(0);
                let snippet = backlink["snippet"].as_str().unwrap_or("");
                let _ = writeln!(out, "{source}:{line}: {snippet}");
            }
        }
        QueryKind::Frontmatter { .. } => {
            let path = result["path"].as_str().unwrap_or("");
            let _ = writeln!(out, "path: {path}");
            if let Some(title) = result["title"].as_str() {
                let _ = writeln!(out, "title: {title}");
            }
            if let Some(aliases) = result["aliases"].as_array()
                && !aliases.is_empty()
            {
                let aliases: Vec<&str> = aliases.iter().filter_map(JsonValue::as_str).collect();
                let _ = writeln!(out, "aliases: {}", aliases.join(", "));
            }
            if let Some(tags) = result["tags"].as_array()
                && !tags.is_empty()
            {
                let tags: Vec<&str> = tags.iter().filter_map(JsonValue::as_str).collect();
                let _ = writeln!(out, "tags: {}", tags.join(", "));
            }
            if let Some(properties) = result["properties"].as_object() {
                for (key, value) in properties {
                    let rendered = match value {
                        JsonValue::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    let _ = writeln!(out, "{key}: {rendered}");
                }
            }
        }
        QueryKind::BasesList => {
            let bases = result["bases"].as_array().cloned().unwrap_or_default();
            if bases.is_empty() {
                out.push_str("No bases.\n");
                return out;
            }
            for base in bases {
                if let Some(path) = base.as_str() {
                    let _ = writeln!(out, "{path}");
                }
            }
        }
        QueryKind::BasesQuery { .. } => {
            let base = result["base"].as_str().unwrap_or("");
            let view = result["view"].as_str().unwrap_or("");
            let _ = writeln!(out, "{base} ({view})");
            let columns = result["columns"].as_array().cloned().unwrap_or_default();
            let headers: Vec<&str> = columns
                .iter()
                .map(|column| column["display"].as_str().unwrap_or(""))
                .collect();
            let _ = writeln!(out, "path\t{}", headers.join("\t"));
            if let Some(rows) = result["rows"].as_array() {
                for row in rows {
                    let path = row["path"].as_str().unwrap_or("");
                    let cells: Vec<&str> = row["cells"].as_array().map_or_default(|cells| {
                        cells
                            .iter()
                            .map(|cell| cell["text"].as_str().unwrap_or(""))
                            .collect()
                    });
                    let _ = writeln!(out, "{path}\t{}", cells.join("\t"));
                }
            }
        }
    }
    out
}

fn write_stdout(text: &str) -> anyhow::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()?;
    Ok(())
}

pub(crate) fn usage() -> String {
    format!(
        "{} commands:\n\
         \n\
         \u{20} painit search [options] <query>       full-text and tag search in the open vault\n\
         \u{20} painit backlinks [options] <note>      incoming links to a note\n\
         \u{20} painit frontmatter [options] <note>    typed frontmatter and properties\n\
         \u{20} painit bases list [options]            list .base files in the open vault\n\
         \u{20} painit bases query [options] <base>    run a view of a .base file\n\
         \u{20} painit create [options] <note>         create a note (opt-in per vault)\n\
         \u{20} painit append [options] <note>         append text to a note (opt-in per vault)\n\
         \u{20} painit update [options] <note>         replace a note's text (opt-in per vault)\n\
         \u{20} painit property set [options] <note> <key> <value>\n\
         \u{20}                                          set a frontmatter property (opt-in per vault)\n\
         \u{20} painit property remove [options] <note> <key>\n\
         \u{20}                                          remove a frontmatter property (opt-in per vault)\n\
         \u{20} painit capture [options] <text>        create a note from text (also: painit new)\n\
         \u{20} painit mcp [options]                   MCP server on stdio for AI agents\n\
         \n\
         The query, write, and mcp commands talk to the painit window that is already running\n\
         and use its live index; they fail when painit is not running. capture and new hand a\n\
         quick-capture URI to the running window, or launch painit when none is open. The\n\
         window is chosen by --vault or the most recently used open vault.\n\
         \n\
         Options:\n\
         \u{20} --vault <path|name>   open vault folder, or its folder name\n\
         \u{20} --json                query and write commands: print the result as JSON\n\
         \u{20} --tag <tag>           search: require a tag (repeatable)\n\
         \u{20} --limit <n>           search: maximum hits, default 50, 0 for unlimited\n\
         \u{20} --case-sensitive      search: match case\n\
         \u{20} --view <name|index>   bases query: view name or zero-based index\n\
         \u{20} --content <text>      create, append, update: note text\n\
         \u{20} --property <key=value> create: set a frontmatter property (repeatable)\n\
         \u{20} --dry-run             write commands: report the change without writing\n\
         \u{20} -h, --help            print this help (capture takes only --vault and --help)\n",
        args_version()
    )
}

fn args_version() -> String {
    format!("painit {}", env!("PAINIT_VERSION"))
}

fn bases_usage() -> String {
    "usage: painit bases list [options]\n\
     \u{20}      painit bases query [options] <base>\n"
        .to_owned()
}

fn property_usage() -> String {
    "usage: painit property set [options] <note> <key> <value>\n\
     \u{20}      painit property remove [options] <note> <key>\n"
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        QueryKind, VaultTarget, WriteKind, parse_args, parse_property_pair, parse_property_value,
        render_human, render_write_human,
    };
    use serde_json::Map;
    use serde_json::json;

    fn os(values: &[&str]) -> Vec<std::ffi::OsString> {
        values.iter().map(std::ffi::OsString::from).collect()
    }

    #[test]
    fn search_flags_build_a_search_request() {
        let parsed = parse_args(
            &os(&[
                "--tag",
                "topic",
                "--limit=10",
                "--case-sensitive",
                "foo",
                "bar",
            ]),
            "search",
        )
        .expect("parses");
        assert_eq!(parsed.positionals, ["foo", "bar"]);
        assert_eq!(parsed.tags, ["topic"]);
        assert_eq!(parsed.limit, Some(10));
        assert!(parsed.case_sensitive);
        let kind = QueryKind::Search {
            query: parsed.positionals.join(" "),
            tags: parsed.tags,
            limit: parsed.limit.unwrap_or(50),
            case_sensitive: parsed.case_sensitive,
        };
        let request = kind.to_request();
        assert_eq!(request.method, "search");
        assert_eq!(request.params["query"], "foo bar");
        assert_eq!(request.params["tags"], json!(["topic"]));
        assert_eq!(request.params["limit"], 10);
        assert_eq!(request.params["case_sensitive"], true);
    }

    #[test]
    fn unknown_options_and_missing_values_are_refused() {
        assert!(parse_args(&os(&["--nope"]), "search").is_err());
        assert!(parse_args(&os(&["--tag"]), "search").is_err());
        assert!(parse_args(&os(&["--limit", "many"]), "search").is_err());
        assert!(parse_args(&os(&["--view", "Board"]), "backlinks").is_err());
    }

    #[test]
    fn a_vault_argument_prefers_an_existing_path() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let target = VaultTarget::from_argument(directory.path().to_str().expect("utf-8"))
            .expect("resolves");
        assert_eq!(target.path.as_deref(), Some(directory.path()));
        let named = VaultTarget::from_argument("Notes").expect("a name");
        assert_eq!(named.name.as_deref(), Some("Notes"));
        assert!(VaultTarget::from_argument("/definitely/not/here").is_err());
    }

    #[test]
    fn human_search_output_lists_hits() {
        let kind = QueryKind::Search {
            query: "needle".to_owned(),
            tags: Vec::new(),
            limit: 50,
            case_sensitive: false,
        };
        let text = render_human(
            &kind,
            &json!({"hits": [{"path": "A.md", "title": "A", "matched_field": "content", "score": 7, "line": 3, "snippet": "needle"}]}),
        );
        assert!(text.contains("A.md"));
        assert!(text.contains("3: needle"));
    }

    #[test]
    fn write_flags_build_requests() {
        let parsed = parse_args(
            &os(&[
                "--content",
                "hello",
                "--property",
                "status=draft",
                "--property=count=3",
                "--dry-run",
                "Note",
            ]),
            "create",
        )
        .expect("parses");
        assert_eq!(parsed.positionals, ["Note"]);
        assert_eq!(parsed.content.as_deref(), Some("hello"));
        assert_eq!(parsed.properties, ["status=draft", "count=3"]);
        assert!(parsed.dry_run);
        let mut properties = Map::new();
        for raw in &parsed.properties {
            let (key, value) = parse_property_pair(raw).expect("pair");
            properties.insert(key, value);
        }
        let kind = WriteKind::Create {
            note: parsed.positionals.join(" "),
            content: parsed.content.clone().unwrap_or_default(),
            properties,
            dry_run: parsed.dry_run,
        };
        let request = kind.to_request();
        assert_eq!(request.method, "create_note");
        assert_eq!(request.params["note"], "Note");
        assert_eq!(request.params["content"], "hello");
        assert_eq!(request.params["properties"]["status"], "draft");
        assert_eq!(request.params["properties"]["count"], 3);
        assert_eq!(request.params["dry_run"], true);

        let append =
            parse_args(&os(&["--content=more", "--dry-run", "A"]), "append").expect("parses");
        assert_eq!(append.content.as_deref(), Some("more"));
        assert!(append.dry_run);
        let update = parse_args(&os(&["--content", "", "A"]), "update");
        assert_eq!(update.expect("parses").content.as_deref(), Some(""));
        let property =
            parse_args(&os(&["--dry-run", "A", "status", "done"]), "property set").expect("parses");
        assert_eq!(property.positionals, ["A", "status", "done"]);
        assert!(property.dry_run);
    }

    #[test]
    fn property_values_prefer_json_and_fall_back_to_text() {
        assert_eq!(parse_property_value("draft"), json!("draft"));
        assert_eq!(parse_property_value("3"), json!(3));
        assert_eq!(parse_property_value("true"), json!(true));
        assert_eq!(parse_property_value("[\"a\",\"b\"]"), json!(["a", "b"]));
        assert_eq!(parse_property_value(""), json!(null));
        assert!(parse_property_pair("status=draft").is_ok());
        assert!(parse_property_pair("nope").is_err());
        assert!(parse_property_pair("=draft").is_err());
    }

    #[test]
    fn human_write_output_names_the_change_and_preview() {
        let kind = WriteKind::Update {
            note: "A".into(),
            content: "new".into(),
            dry_run: true,
        };
        let text = render_write_human(
            &kind,
            &json!({
                "path": "A.md",
                "dry_run": true,
                "changed": true,
                "snapshot": false,
                "preview": "new",
            }),
        );
        assert!(text.contains("Would update A.md"));
        assert!(text.contains("Preview:\nnew\n"));

        let kind = WriteKind::SetProperty {
            note: "A".into(),
            key: "status".into(),
            value: json!("done"),
            dry_run: false,
        };
        let text = render_write_human(
            &kind,
            &json!({
                "path": "A.md",
                "key": "status",
                "dry_run": false,
                "changed": true,
                "snapshot": true,
            }),
        );
        assert!(text.contains("Set status on A.md"));
        assert!(text.contains("local history"));
    }
}
