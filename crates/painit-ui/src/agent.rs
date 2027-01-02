//! Structured vault queries and writes for the local CLI and MCP server.
//!
//! The desktop window owns the live vault index, so an external agent asks the
//! running window instead of reading the vault on its own. The single-instance
//! listener in `painit-app` receives a JSON request, pushes an [`AgentJob`] on
//! [`AgentQueue`], and waits for the UI thread to drain it with [`drain`] or
//! [`drain_with_background`]. The latter hands only the Bases scans to the
//! background executor; every other method still answers inline. The same
//! [`answer`] function is used directly by tests.
//!
//! Writes are opt-in per vault and go through the session so the index, open
//! drafts, and local history stay in step. A dry run checks the path and
//! reports the preview without touching the vault.
//!
//! When the app is closed the socket is gone and no query can be served: agent
//! access exists only while the window is running.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use painit_core::bases::base::Base;
use painit_core::bases::value::Value as BasesValue;
use painit_core::bases::{CellKind, ColumnSource, DEFAULT_VIEW_NAME};
use painit_core::composer::properties::{self, Change as PropertyChange, Value as PropertyValue};
use painit_core::frontmatter::MetadataValue;
use painit_core::index::MatchField;
use painit_core::{CaseSensitivity, NoteId, NotePath, SearchQuery, parse_yaml, split_document};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as JsonValue, json};

use crate::bases_view::scan;
use crate::session::{AgentWrite, Session};

/// How long the listener waits for the UI thread to answer one query.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(15);

/// One structured request sent over the single-instance socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentRequest {
    /// Method name such as `search`, `backlinks`, `frontmatter`, or `bases_query`.
    pub method: String,
    /// Method parameters as JSON; missing parameters are an empty object.
    #[serde(default)]
    pub params: JsonValue,
}

impl AgentRequest {
    /// Builds a request from a method name and its parameters.
    #[must_use]
    pub const fn new(method: String, params: JsonValue) -> Self {
        Self { method, params }
    }
}

/// The answer sent back for one [`AgentRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentResponse {
    /// Whether the request succeeded.
    pub ok: bool,
    /// Structured result when `ok` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<JsonValue>,
    /// Human-readable diagnostic when `ok` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl AgentResponse {
    /// Builds a successful response.
    #[must_use]
    pub const fn ok(result: JsonValue) -> Self {
        Self {
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    /// Builds a failed response.
    #[must_use]
    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(message.into()),
        }
    }
}

/// A queued query waiting for the UI thread.
#[derive(Debug)]
pub struct AgentJob {
    request: AgentRequest,
    reply: Sender<AgentResponse>,
}

/// Queries the listener thread has received and the UI thread must answer.
pub type AgentQueue = Arc<Mutex<VecDeque<AgentJob>>>;

/// Creates an empty agent query queue.
#[must_use]
pub fn queue() -> AgentQueue {
    Arc::new(Mutex::new(VecDeque::new()))
}

/// Submits a request and waits for the UI thread's answer.
///
/// # Errors
///
/// Returns a diagnostic when the UI thread does not answer in time.
pub fn submit(queue: &AgentQueue, request: AgentRequest) -> Result<AgentResponse, String> {
    submit_with_wakeup(queue, request, None)
}

/// Submits a request, wakes the UI thread, and waits for its answer.
///
/// # Errors
///
/// Returns a diagnostic when the UI thread does not answer in time.
pub fn submit_with_wakeup(
    queue: &AgentQueue,
    request: AgentRequest,
    wakeup: Option<&crate::wakeup::Wakeup>,
) -> Result<AgentResponse, String> {
    let (reply, receiver) = mpsc::channel();
    {
        let mut queue = match queue.lock() {
            Ok(queue) => queue,
            Err(poisoned) => poisoned.into_inner(),
        };
        queue.push_back(AgentJob { request, reply });
    }
    if let Some(wakeup) = wakeup {
        wakeup.notify();
    }
    receiver
        .recv_timeout(ANSWER_TIMEOUT)
        .map_err(|_| "the open painit did not answer the query".to_owned())
}

/// Drains queued queries and answers each against `session` on the UI thread.
///
/// Returns the number of requests answered.
pub fn drain(queue: &AgentQueue, session: &mut Session) -> usize {
    drain_with(queue, |request| answer(session, request))
}

/// A Bases query moved off the UI thread to the background executor.
#[derive(Debug, Clone)]
pub struct BackgroundQuery {
    vault: String,
    request: AgentRequest,
    reply: Sender<AgentResponse>,
}

impl BackgroundQuery {
    /// Runs the Bases scan and builds the response; call this off the UI thread.
    #[must_use]
    pub fn answer(&self) -> AgentResponse {
        let result = match self.request.method.as_str() {
            "bases_list" => bases_list_at(&self.vault, &self.request.params),
            "bases_query" => bases_query_at(&self.vault, &self.request.params),
            other => Err(format!("unknown agent method `{other}`")),
        };
        match result {
            Ok(result) => AgentResponse::ok(result),
            Err(error) => AgentResponse::err(error),
        }
    }

    /// Answers the waiting caller with the finished response.
    pub fn reply(self, response: AgentResponse) {
        let _ = self.reply.send(response);
    }
}

/// Drains queued queries, handing `bases_list` and `bases_query` to `spawn`
/// and answering every other method inline on the calling thread.
///
/// Returns the number of requests handled.
pub fn drain_with_background(
    queue: &AgentQueue,
    session: &mut Session,
    spawn: impl FnMut(BackgroundQuery),
) -> usize {
    drain_with_background_and_changes(queue, session, spawn).handled
}

/// What one drain of the agent queue handled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainOutcome {
    /// Number of requests answered.
    pub handled: usize,
    /// Vault-relative paths of notes changed by a successful write.
    pub changed_paths: Vec<String>,
}

/// Drains queued queries like [`drain_with_background`], also reporting which
/// notes a successful write changed so the window can refresh its editor.
pub fn drain_with_background_and_changes(
    queue: &AgentQueue,
    session: &mut Session,
    mut spawn: impl FnMut(BackgroundQuery),
) -> DrainOutcome {
    let jobs: Vec<AgentJob> = take_jobs(queue);
    let mut outcome = DrainOutcome {
        handled: jobs.len(),
        changed_paths: Vec::new(),
    };
    for job in jobs {
        let AgentJob { request, reply } = job;
        if is_bases_method(&request.method) {
            match check_access(session).and_then(|()| vault_root(session)) {
                Ok(vault) => spawn(BackgroundQuery {
                    vault,
                    request,
                    reply,
                }),
                Err(error) => {
                    let _ = reply.send(AgentResponse::err(error));
                }
            }
            continue;
        }
        let response = answer(session, &request);
        if let Some(path) = changed_note_path(&request.method, &response) {
            outcome.changed_paths.push(path);
        }
        let _ = reply.send(response);
    }
    outcome
}

/// Whether `method` scans the disk for Bases and can run off the UI thread.
fn is_bases_method(method: &str) -> bool {
    matches!(method, "bases_list" | "bases_query")
}

/// Whether `method` can change a note when write access is on.
fn is_write_method(method: &str) -> bool {
    matches!(
        method,
        "create_note" | "append_note" | "update_note" | "set_property" | "remove_property"
    )
}

/// The note a successful, non-dry-run write changed.
fn changed_note_path(method: &str, response: &AgentResponse) -> Option<String> {
    if !is_write_method(method) || !response.ok {
        return None;
    }
    let result = response.result.as_ref()?;
    if result["dry_run"].as_bool().unwrap_or(false) {
        return None;
    }
    if !result["changed"].as_bool().unwrap_or(false) {
        return None;
    }
    result["path"].as_str().map(str::to_owned)
}

/// Takes every queued job under the lock.
fn take_jobs(queue: &AgentQueue) -> Vec<AgentJob> {
    let mut queue = match queue.lock() {
        Ok(queue) => queue,
        Err(poisoned) => poisoned.into_inner(),
    };
    queue.drain(..).collect()
}

/// Drains queued queries, answering each with `answer`.
pub fn drain_with(
    queue: &AgentQueue,
    mut answer: impl FnMut(&AgentRequest) -> AgentResponse,
) -> usize {
    let jobs = take_jobs(queue);
    let count = jobs.len();
    for job in jobs {
        let response = answer(&job.request);
        let _ = job.reply.send(response);
    }
    count
}

/// Answers one structured query against the active session.
#[must_use]
pub fn answer(session: &mut Session, request: &AgentRequest) -> AgentResponse {
    match answer_inner(session, request) {
        Ok(result) => AgentResponse::ok(result),
        Err(error) => AgentResponse::err(error),
    }
}

fn answer_inner(session: &mut Session, request: &AgentRequest) -> Result<JsonValue, String> {
    check_access(session)?;
    match request.method.as_str() {
        "search" => search(session, &request.params),
        "backlinks" => backlinks(session, &request.params),
        "frontmatter" => frontmatter(session, &request.params),
        "bases_list" => bases_list(session, &request.params),
        "bases_query" => bases_query(session, &request.params),
        "create_note" => {
            check_write_access(session)?;
            create_note(session, &request.params)
        }
        "append_note" => {
            check_write_access(session)?;
            append_note(session, &request.params)
        }
        "update_note" => {
            check_write_access(session)?;
            update_note(session, &request.params)
        }
        "set_property" => {
            check_write_access(session)?;
            set_property(session, &request.params)
        }
        "remove_property" => {
            check_write_access(session)?;
            remove_property(session, &request.params)
        }
        other => Err(format!("unknown agent method `{other}`")),
    }
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    #[serde(default)]
    query: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    limit: usize,
    #[serde(default)]
    case_sensitive: bool,
}

fn search(session: &Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: SearchParams = parse_params(params)?;
    let mut query = SearchQuery::new(params.query);
    for tag in params.tags {
        query = query.with_tag(tag);
    }
    if params.case_sensitive {
        query = query.with_case_sensitivity(CaseSensitivity::Sensitive);
    }
    if params.limit > 0 {
        query = query.with_limit(params.limit);
    }
    let hits: Vec<JsonValue> = session
        .search(&query)
        .into_iter()
        .map(|hit| {
            json!({
                "path": hit.note.as_str(),
                "title": hit.title,
                "score": hit.score,
                "matched_field": match_field_label(hit.matched_field),
                "line": hit.line,
                "snippet": hit.snippet,
            })
        })
        .collect();
    Ok(json!({
        "vault": root,
        "hits": hits,
    }))
}

const fn match_field_label(field: MatchField) -> &'static str {
    match field {
        MatchField::Title => "title",
        MatchField::Alias => "alias",
        MatchField::Tag => "tag",
        MatchField::Path => "path",
        MatchField::Content => "content",
        MatchField::All => "all",
    }
}

#[derive(Debug, Deserialize)]
struct NoteParams {
    note: String,
}

fn backlinks(session: &Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: NoteParams = parse_params(params)?;
    let note = resolve_note(session, &params.note)?;
    let path = note_path(session, &note)?;
    let backlinks: Vec<JsonValue> = session
        .backlinks(&note)
        .into_iter()
        .map(|backlink| {
            json!({
                "source_path": backlink.source_path.as_str(),
                "source": backlink.source.as_str(),
                "line": backlink.line,
                "snippet": backlink.snippet,
                "heading": backlink.heading,
                "block_id": backlink.block_id,
                "embed": backlink.embed,
                "link_text": backlink.link_text,
            })
        })
        .collect();
    Ok(json!({
        "vault": root,
        "note": path,
        "backlinks": backlinks,
    }))
}

fn frontmatter(session: &mut Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: NoteParams = parse_params(params)?;
    let note = resolve_note(session, &params.note)?;
    let path = note_path(session, &note)?;
    let content = note_text(session, &note)?;
    let split = split_document(&content);
    if split.unterminated {
        return Err(format!("`{path}` has unterminated frontmatter"));
    }
    let frontmatter = match split.frontmatter {
        Some(yaml) => parse_yaml(yaml).map_err(|error| error.to_string())?,
        None => painit_core::Frontmatter::default(),
    };
    let mut properties = Map::new();
    for (key, value) in &frontmatter.metadata {
        properties.insert(key.clone(), metadata_json(value));
    }
    Ok(json!({
        "vault": root,
        "path": path,
        "title": frontmatter.title,
        "aliases": frontmatter.aliases,
        "tags": frontmatter.tags,
        "has_frontmatter": split.frontmatter.is_some(),
        "properties": properties,
    }))
}

fn check_access(session: &Session) -> Result<(), String> {
    if session
        .vault_settings()
        .is_some_and(|settings| !settings.app.cli_access_enabled())
    {
        return Err("local CLI and MCP access is disabled in Settings".to_owned());
    }
    Ok(())
}

fn check_write_access(session: &Session) -> Result<(), String> {
    if session
        .vault_settings()
        .is_some_and(|settings| !settings.app.cli_write_access_enabled())
    {
        return Err(
            "local CLI and MCP writes are disabled in Settings; turn on Local CLI and MCP writes for this vault"
                .to_owned(),
        );
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct CreateNoteParams {
    note: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    properties: Option<Map<String, JsonValue>>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Debug, Deserialize)]
struct AppendNoteParams {
    note: String,
    content: String,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Debug, Deserialize)]
struct UpdateNoteParams {
    note: String,
    content: String,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Debug, Deserialize)]
struct SetPropertyParams {
    note: String,
    key: String,
    value: JsonValue,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Debug, Deserialize)]
struct RemovePropertyParams {
    note: String,
    key: String,
    #[serde(default)]
    dry_run: bool,
}

fn create_note(session: &mut Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: CreateNoteParams = parse_params(params)?;
    let path = create_note_path(&params.note)?;
    let content = params.content.unwrap_or_default();
    let content = match &params.properties {
        Some(properties) => prepend_properties(content, properties)?,
        None => content,
    };
    if params.dry_run {
        session
            .agent_check_note_absent(&path)
            .map_err(|error| error.to_string())?;
        let outcome = AgentWrite {
            path,
            changed: true,
            snapshot: false,
            bytes: content.len(),
            content,
        };
        return Ok(write_result(&root, &outcome, "create", true));
    }
    let outcome = session
        .agent_create_note(path, content)
        .map_err(|error| error.to_string())?;
    Ok(write_result(&root, &outcome, "create", false))
}

fn create_note_path(argument: &str) -> Result<NotePath, String> {
    let trimmed = argument.trim();
    if trimmed.is_empty() {
        return Err("note path is empty".to_owned());
    }
    let relative = if painit_core::has_markdown_extension(trimmed) {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.md")
    };
    let path = NotePath::parse(&relative).map_err(|error| error.to_string())?;
    painit_core::validate_visible_note_path(&path).map_err(|error| error.to_string())?;
    Ok(path)
}

fn prepend_properties(
    content: String,
    properties: &Map<String, JsonValue>,
) -> Result<String, String> {
    if properties.is_empty() {
        return Ok(content);
    }
    let mut entries = String::new();
    for (key, value) in properties {
        let trimmed = property_key(key)?;
        let value = property_value_from_json(value)?;
        entries.push_str(&properties::render_entry(trimmed, &value, "\n"));
        entries.push('\n');
    }
    Ok(format!("---\n{entries}---\n{content}"))
}

fn append_note(session: &mut Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: AppendNoteParams = parse_params(params)?;
    if params.content.is_empty() {
        return Err("append content is empty".to_owned());
    }
    let note = resolve_note(session, &params.note)?;
    let current = session
        .agent_editable_text(&note)
        .map_err(|error| error.to_string())?;
    let updated = format!("{current}{}", params.content);
    commit_note_write(session, &root, &note, updated, "append", params.dry_run)
}

fn update_note(session: &mut Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: UpdateNoteParams = parse_params(params)?;
    let note = resolve_note(session, &params.note)?;
    commit_note_write(
        session,
        &root,
        &note,
        params.content,
        "update",
        params.dry_run,
    )
}

fn commit_note_write(
    session: &mut Session,
    root: &str,
    note: &NoteId,
    updated: String,
    action: &str,
    dry_run: bool,
) -> Result<JsonValue, String> {
    let path = session
        .note_path(note)
        .cloned()
        .ok_or_else(|| format!("note `{}` is not indexed", note.as_str()))?;
    if dry_run {
        let current = session
            .agent_editable_text(note)
            .map_err(|error| error.to_string())?;
        let outcome = AgentWrite {
            path,
            changed: current != updated,
            snapshot: false,
            bytes: updated.len(),
            content: updated,
        };
        return Ok(write_result(root, &outcome, action, true));
    }
    let outcome = session
        .agent_replace_note(note, updated)
        .map_err(|error| error.to_string())?;
    Ok(write_result(root, &outcome, action, false))
}

fn set_property(session: &mut Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: SetPropertyParams = parse_params(params)?;
    let key = property_key(&params.key)?;
    let value = property_value_from_json(&params.value)?;
    apply_property_change(
        session,
        &root,
        &params.note,
        PropertyChange::Set {
            key: key.to_owned(),
            value,
        },
        params.dry_run,
        "set_property",
        Some(key),
    )
}

fn remove_property(session: &mut Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    let params: RemovePropertyParams = parse_params(params)?;
    let key = property_key(&params.key)?;
    apply_property_change(
        session,
        &root,
        &params.note,
        PropertyChange::Remove {
            key: key.to_owned(),
        },
        params.dry_run,
        "remove_property",
        Some(key),
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the property action carries its action name and optional key for the response"
)]
fn apply_property_change(
    session: &mut Session,
    root: &str,
    note_argument: &str,
    change: PropertyChange,
    dry_run: bool,
    action: &str,
    key: Option<&str>,
) -> Result<JsonValue, String> {
    let note = resolve_note(session, note_argument)?;
    let path = session
        .note_path(&note)
        .cloned()
        .ok_or_else(|| format!("note `{}` is not indexed", note.as_str()))?;
    let current = session
        .agent_editable_text(&note)
        .map_err(|error| error.to_string())?;
    if split_document(&current).unterminated {
        return Err(format!("`{}` has unterminated frontmatter", path.as_str()));
    }
    let updated = match properties::note_properties(&current) {
        Some(props) => match properties::plan(&current, &props, std::slice::from_ref(&change)) {
            Some(edits) => properties::apply(&current, &edits),
            None => current.clone(),
        },
        None => match &change {
            PropertyChange::Set { key, value } => {
                let entry = properties::render_entry(key, value, "\n");
                format!("---\n{entry}\n---\n{current}")
            }
            PropertyChange::Remove { .. } | PropertyChange::Rename { .. } => current.clone(),
        },
    };
    let changed = updated != current;
    let outcome = if dry_run {
        AgentWrite {
            path,
            changed,
            snapshot: false,
            bytes: updated.len(),
            content: updated,
        }
    } else if changed {
        session
            .agent_replace_note(&note, updated)
            .map_err(|error| error.to_string())?
    } else {
        AgentWrite {
            path,
            changed: false,
            snapshot: false,
            bytes: current.len(),
            content: current,
        }
    };
    let mut result = write_result(root, &outcome, action, dry_run);
    if let Some(key) = key
        && let Some(object) = result.as_object_mut()
    {
        let _inserted = object.insert("key".to_owned(), JsonValue::String(key.to_owned()));
    }
    Ok(result)
}

fn property_value_from_json(value: &JsonValue) -> Result<PropertyValue, String> {
    match value {
        JsonValue::Null => Ok(PropertyValue::Empty),
        JsonValue::Bool(checked) => Ok(PropertyValue::Checkbox(*checked)),
        JsonValue::Number(number) => number
            .as_f64()
            .map(PropertyValue::Number)
            .ok_or_else(|| "property number is out of range".to_owned()),
        JsonValue::String(text) => Ok(PropertyValue::Text(text.clone())),
        JsonValue::Array(items) => {
            let mut list = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    JsonValue::String(text) => list.push(text.clone()),
                    JsonValue::Number(number) => list.push(number.to_string()),
                    JsonValue::Bool(checked) => list.push(checked.to_string()),
                    _ => {
                        return Err(
                            "property lists may only contain strings, numbers, or booleans"
                                .to_owned(),
                        );
                    }
                }
            }
            Ok(PropertyValue::List(list))
        }
        JsonValue::Object(_) => Err("nested property objects are not supported".to_owned()),
    }
}

fn property_key(raw: &str) -> Result<&str, String> {
    let key = raw.trim();
    if key.is_empty() {
        return Err("property key is empty".to_owned());
    }
    if key.chars().any(char::is_control) {
        return Err("property key must not contain control characters".to_owned());
    }
    Ok(key)
}

fn write_result(root: &str, outcome: &AgentWrite, action: &str, dry_run: bool) -> JsonValue {
    let mut result = json!({
        "vault": root,
        "path": outcome.path.as_str(),
        "action": action,
        "dry_run": dry_run,
        "changed": outcome.changed,
        "snapshot": outcome.snapshot,
        "bytes": outcome.bytes,
    });
    if dry_run && let Some(object) = result.as_object_mut() {
        let _inserted = object.insert(
            "preview".to_owned(),
            JsonValue::String(outcome.content.clone()),
        );
    }
    result
}

fn bases_list(session: &Session, params: &JsonValue) -> Result<JsonValue, String> {
    let root = vault_root(session)?;
    bases_list_at(&root, params)
}

fn bases_list_at(vault: &str, params: &JsonValue) -> Result<JsonValue, String> {
    // No parameters today, but reject malformed objects rather than ignoring them.
    let _: EmptyParams = parse_params(params)?;
    let bases = scan::list_bases(Path::new(vault));
    Ok(json!({
        "vault": vault,
        "bases": bases,
    }))
}

#[derive(Debug, Default, Deserialize)]
struct EmptyParams {}

#[derive(Debug, Deserialize)]
struct BasesQueryParams {
    base: String,
    #[serde(default)]
    view: Option<String>,
}

fn bases_query(session: &Session, params: &JsonValue) -> Result<JsonValue, String> {
    let vault = vault_root(session)?;
    bases_query_at(&vault, params)
}

fn bases_query_at(vault: &str, params: &JsonValue) -> Result<JsonValue, String> {
    let params: BasesQueryParams = parse_params(params)?;
    let (root, base_path) = resolve_base(Path::new(vault), &params.base)?;
    let (base, error) = scan::load_base(&base_path);
    if let Some(error) = error {
        return Err(error);
    }
    let view_ix = view_index(&base, params.view.as_deref())?;
    let table = scan::build_table(&base, view_ix, &base_path, &root)
        .ok_or_else(|| "the base has no such view".to_owned())?;
    let columns: Vec<JsonValue> = table
        .columns
        .iter()
        .map(|column| {
            let (kind, id) = match &column.source {
                ColumnSource::Property(id) => ("property", id),
                ColumnSource::File(id) => ("file", id),
                ColumnSource::Formula(id) => ("formula", id),
            };
            json!({
                "id": column.id,
                "display": column.display,
                "source": {
                    "kind": kind,
                    "id": id,
                },
            })
        })
        .collect();
    let rows: Vec<JsonValue> = table
        .rows
        .iter()
        .map(|row| {
            let cells: Vec<JsonValue> = row.cells.iter().map(cell_json).collect();
            json!({
                "path": row.file.path,
                "name": row.file.name,
                "cells": cells,
            })
        })
        .collect();
    let groups: Vec<JsonValue> = table
        .groups
        .iter()
        .map(|group| {
            json!({
                "key": group.key,
                "rows": group.rows.len(),
            })
        })
        .collect();
    let views: Vec<JsonValue> = base
        .views
        .iter()
        .map(|view| {
            json!({
                "name": view.name,
                "type": view.kind,
            })
        })
        .collect();
    let selected_view = base
        .views
        .get(view_ix)
        .map_or_else(|| DEFAULT_VIEW_NAME.to_owned(), |view| view.name.clone());
    Ok(json!({
        "vault": vault,
        "base": relative_display(&base_path, &root),
        "views": views,
        "view": selected_view,
        "columns": columns,
        "rows": rows,
        "groups": groups,
        "all_groups": table.all_groups,
        "limited": table.limited,
        "unknown_kind": table.unknown_kind,
    }))
}

fn cell_json(cell: &painit_core::bases::Cell) -> JsonValue {
    let kind = match cell.kind {
        CellKind::Text => "text",
        CellKind::Number => "number",
        CellKind::Checkbox => "checkbox",
    };
    json!({
        "kind": kind,
        "text": cell.text,
        "value": bases_value_json(&cell.value),
        "error": cell.error,
    })
}

fn bases_value_json(value: &BasesValue) -> JsonValue {
    match value {
        BasesValue::Null => JsonValue::Null,
        BasesValue::Bool(value) => JsonValue::Bool(*value),
        BasesValue::Number(value) => number_json(*value),
        BasesValue::Str(value) => JsonValue::String(value.clone()),
        BasesValue::List(items) => JsonValue::Array(items.iter().map(bases_value_json).collect()),
        BasesValue::Object(entries) => {
            let mut map = Map::new();
            for (key, value) in entries {
                map.insert(key.clone(), bases_value_json(value));
            }
            JsonValue::Object(map)
        }
        BasesValue::Link(link) => json!({
            "path": link.path,
            "display": link.display,
            "text": link.text(),
        }),
        BasesValue::File(file) => json!({
            "path": file.path,
            "name": file.name,
        }),
        BasesValue::Tags(tags) => json!(tags),
        BasesValue::Regexp(regexp) => json!({
            "pattern": regexp.pattern,
            "flags": regexp.flags,
        }),
        other => JsonValue::String(other.to_string()),
    }
}

fn metadata_json(value: &MetadataValue) -> JsonValue {
    match value {
        MetadataValue::Null => JsonValue::Null,
        MetadataValue::Bool(value) => JsonValue::Bool(*value),
        MetadataValue::Integer(value) => json!(value),
        MetadataValue::Float(value) => number_json(*value),
        MetadataValue::String(value) => JsonValue::String(value.clone()),
        MetadataValue::Sequence(items) => {
            JsonValue::Array(items.iter().map(metadata_json).collect())
        }
        MetadataValue::Mapping(entries) => {
            let mut map = Map::new();
            for (key, value) in entries {
                map.insert(key.clone(), metadata_json(value));
            }
            JsonValue::Object(map)
        }
    }
}

fn number_json(value: f64) -> JsonValue {
    serde_json::Number::from_f64(value).map_or(JsonValue::Null, JsonValue::Number)
}

fn vault_root(session: &Session) -> Result<String, String> {
    session
        .vault_root()
        .map(|root| root.to_string_lossy().into_owned())
        .ok_or_else(|| "no vault is open".to_owned())
}

fn note_path(session: &Session, note: &NoteId) -> Result<String, String> {
    session
        .note_path(note)
        .map(|path| path.as_str().to_owned())
        .ok_or_else(|| format!("note `{}` is not indexed", note.as_str()))
}

fn resolve_note(session: &Session, argument: &str) -> Result<NoteId, String> {
    let index = session
        .index()
        .ok_or_else(|| "no vault is open".to_owned())?;
    let trimmed = argument.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return Err("note path is empty".to_owned());
    }
    let mut candidates = vec![trimmed.to_owned()];
    if !trimmed.to_ascii_lowercase().ends_with(".md") {
        candidates.push(format!("{trimmed}.md"));
    }
    for candidate in &candidates {
        if let Ok(path) = NotePath::parse(candidate) {
            let id = NoteId::from_path(&path);
            if index.contains(&id) {
                return Ok(id);
            }
        }
    }
    for candidate in &candidates {
        if let Some(note) = index.resolve_link(candidate) {
            return Ok(note);
        }
    }
    Err(format!("note `{trimmed}` was not found in the vault"))
}

fn note_text(session: &mut Session, note: &NoteId) -> Result<String, String> {
    if let Some(draft) = session.note_content(note) {
        return Ok(draft.to_owned());
    }
    if let Some(content) = session.index().and_then(|index| index.content(note)) {
        return Ok(content.to_owned());
    }
    session
        .ensure_note_loaded(note)
        .map(|content| content.as_str().to_owned())
}

fn resolve_base(vault: &Path, argument: &str) -> Result<(PathBuf, PathBuf), String> {
    let trimmed = argument.trim();
    if trimmed.is_empty() {
        return Err("base path is empty".to_owned());
    }
    let root = std::fs::canonicalize(vault)
        .map_err(|error| format!("could not resolve the vault folder: {error}"))?;
    let raw = Path::new(trimmed);
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        root.join(raw)
    };
    let mut candidates = vec![candidate.clone()];
    if candidate.extension().is_none() {
        candidates.push(candidate.with_extension("base"));
    }
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        let canonical = std::fs::canonicalize(&path)
            .map_err(|error| format!("could not resolve the base file: {error}"))?;
        if !canonical.starts_with(&root) {
            return Err(format!("base `{trimmed}` is outside the vault"));
        }
        let is_base = canonical
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("base"));
        if !is_base {
            return Err(format!("`{trimmed}` is not a .base file"));
        }
        return Ok((root.clone(), canonical));
    }
    Err(format!("base `{trimmed}` was not found in the vault"))
}

fn relative_display(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn view_index(base: &Base, selector: Option<&str>) -> Result<usize, String> {
    let Some(selector) = selector.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(0);
    };
    if let Some(index) = base
        .views
        .iter()
        .position(|view| view.name.eq_ignore_ascii_case(selector))
    {
        return Ok(index);
    }
    if let Ok(index) = selector.parse::<usize>()
        && index < base.views.len()
    {
        return Ok(index);
    }
    if base.views.is_empty() && selector.eq_ignore_ascii_case(DEFAULT_VIEW_NAME) {
        return Ok(0);
    }
    let available: Vec<&str> = base.views.iter().map(|view| view.name.as_str()).collect();
    if available.is_empty() {
        Err(format!(
            "view `{selector}` was not found; this base only has the default view"
        ))
    } else {
        Err(format!(
            "view `{selector}` was not found; available views: {}",
            available.join(", ")
        ))
    }
}

fn parse_params<T: DeserializeOwned>(params: &JsonValue) -> Result<T, String> {
    let value = if params.is_null() {
        JsonValue::Object(Map::new())
    } else {
        params.clone()
    };
    serde_json::from_value(value).map_err(|error| format!("invalid parameters: {error}"))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::indexing_slicing,
        reason = "tests assert on fixed JSON and result positions"
    )]

    use super::{
        AgentQueue, AgentRequest, AgentResponse, answer, drain, drain_with_background,
        drain_with_background_and_changes, queue, submit,
    };
    use crate::backend::VaultSettings;
    use crate::session::test_support::session_with;
    use serde_json::{Value as JsonValue, json};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    fn request(method: &str, params: JsonValue) -> AgentRequest {
        AgentRequest::new(method.to_owned(), params)
    }

    fn write_settings() -> VaultSettings {
        VaultSettings {
            app: painit_core::settings::AppConfig {
                cli_enabled: Some(true),
                cli_write_enabled: Some(true),
                ..painit_core::settings::AppConfig::default()
            },
            ..VaultSettings::default()
        }
    }

    #[test]
    fn search_returns_ranked_paths_and_snippets() {
        let (_backend, mut session) = session_with(
            &[
                ("Alpha.md", "---\ntags: [topic]\n---\nbody with needle\n"),
                ("Other.md", "no match here\n"),
            ],
            VaultSettings::default(),
        );
        let response = answer(
            &mut session,
            &request(
                "search",
                json!({"query": "needle", "tags": ["topic"], "limit": 5}),
            ),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        let hits = result["hits"].as_array().expect("hits");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["path"], "Alpha.md");
        assert_eq!(hits[0]["matched_field"], "content");
        assert!(
            hits[0]["snippet"]
                .as_str()
                .is_some_and(|s| s.contains("needle"))
        );
    }

    #[test]
    fn backlinks_report_sources_and_lines() {
        let (_backend, mut session) = session_with(
            &[
                ("Target.md", "# Target\n"),
                ("Source.md", "line one\n[[Target]]\n"),
            ],
            VaultSettings::default(),
        );
        let response = answer(
            &mut session,
            &request("backlinks", json!({"note": "Target"})),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        let backlinks = result["backlinks"].as_array().expect("backlinks");
        assert_eq!(backlinks.len(), 1);
        assert_eq!(backlinks[0]["source_path"], "Source.md");
        assert_eq!(backlinks[0]["line"], 2);
        assert_eq!(backlinks[0]["snippet"], "[[Target]]");
    }

    #[test]
    fn frontmatter_returns_typed_fields_and_properties() {
        let (_backend, mut session) = session_with(
            &[(
                "Note.md",
                "---\ntitle: My Note\naliases: [Alias]\ntags: [one, two]\nstatus: draft\ncount: 3\n---\nBody\n",
            )],
            VaultSettings::default(),
        );
        let response = answer(
            &mut session,
            &request("frontmatter", json!({"note": "Note.md"})),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        assert_eq!(result["title"], "My Note");
        assert_eq!(result["aliases"], json!(["Alias"]));
        assert_eq!(result["tags"], json!(["one", "two"]));
        assert_eq!(result["properties"]["status"], "draft");
        assert_eq!(result["properties"]["count"], 3);
        assert_eq!(result["has_frontmatter"], true);
    }

    #[test]
    fn an_unknown_note_is_an_error() {
        let (_backend, mut session) = session_with(&[("A.md", "body\n")], VaultSettings::default());
        let response = answer(
            &mut session,
            &request("backlinks", json!({"note": "Missing"})),
        );
        assert!(!response.ok);
        assert!(response.error.unwrap_or_default().contains("Missing"));
    }

    #[test]
    fn an_unknown_method_is_refused() {
        let (_backend, mut session) = session_with(&[], VaultSettings::default());
        let response = answer(&mut session, &request("nope", json!({})));
        assert!(!response.ok);
        assert!(response.error.unwrap_or_default().contains("nope"));
    }

    #[test]
    fn disabled_cli_access_refuses_every_query() {
        let settings = VaultSettings {
            app: painit_core::settings::AppConfig {
                cli_enabled: Some(false),
                ..painit_core::settings::AppConfig::default()
            },
            ..VaultSettings::default()
        };
        let (_backend, mut session) = session_with(&[("A.md", "body\n")], settings);
        let response = answer(&mut session, &request("search", json!({"query": "body"})));
        assert!(!response.ok);
        assert!(
            response
                .error
                .unwrap_or_default()
                .contains("disabled in Settings")
        );
    }

    #[test]
    fn writes_are_opt_in_per_vault() {
        let (_backend, mut session) = session_with(&[("A.md", "body\n")], VaultSettings::default());
        for (method, params) in [
            ("create_note", json!({"note": "B", "content": "x"})),
            ("append_note", json!({"note": "A", "content": "x"})),
            ("update_note", json!({"note": "A", "content": "x"})),
            (
                "set_property",
                json!({"note": "A", "key": "k", "value": "v"}),
            ),
            ("remove_property", json!({"note": "A", "key": "k"})),
        ] {
            let response = answer(&mut session, &request(method, params));
            assert!(!response.ok, "{method} must be refused by default");
            let error = response.error.unwrap_or_default();
            assert!(error.contains("writes are disabled in Settings"), "{error}");
        }
    }

    #[test]
    fn create_note_writes_indexes_and_refuses_existing() {
        let (backend, mut session) = session_with(&[], write_settings());
        let response = answer(
            &mut session,
            &request(
                "create_note",
                json!({
                    "note": "Sub/New",
                    "content": "# New\n",
                    "properties": {"status": "draft", "tags": ["a", "b"], "count": 3, "done": true},
                }),
            ),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        assert_eq!(result["path"], "Sub/New.md");
        assert_eq!(result["action"], "create");
        assert_eq!(result["dry_run"], false);
        assert_eq!(result["changed"], true);
        assert_eq!(result["snapshot"], false);
        let written = backend.note("Sub/New.md").expect("written");
        assert!(written.starts_with("---\n"), "{written}");
        assert!(written.contains("status: draft"), "{written}");
        assert!(written.contains("count: 3"), "{written}");
        assert!(written.contains("done: true"), "{written}");
        assert!(written.contains("- a"), "{written}");
        assert!(written.ends_with("---\n# New\n"), "{written}");
        let path = painit_core::NotePath::parse("Sub/New.md").expect("path");
        assert!(
            session
                .index()
                .expect("index")
                .contains(&painit_core::NoteId::from_path(&path))
        );

        let again = answer(
            &mut session,
            &request("create_note", json!({"note": "Sub/New.md", "content": "x"})),
        );
        assert!(!again.ok);
        assert!(again.error.unwrap_or_default().contains("already exists"));
        for bad in [".git/config", ".hidden", "../Outside", "/absolute"] {
            let response = answer(
                &mut session,
                &request("create_note", json!({"note": bad, "content": "x"})),
            );
            assert!(!response.ok, "{bad} must be refused");
        }
    }

    #[test]
    fn create_note_dry_run_previews_without_writing() {
        let (backend, mut session) = session_with(&[], write_settings());
        let response = answer(
            &mut session,
            &request(
                "create_note",
                json!({"note": "Plan", "content": "body", "dry_run": true}),
            ),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        assert_eq!(result["dry_run"], true);
        assert_eq!(result["path"], "Plan.md");
        assert_eq!(result["preview"], "body");
        assert!(backend.note("Plan.md").is_none());
        let hidden = answer(
            &mut session,
            &request(
                "create_note",
                json!({"note": ".hidden", "content": "x", "dry_run": true}),
            ),
        );
        assert!(!hidden.ok);
    }

    #[test]
    fn append_note_appends_and_snapshots_the_earlier_text() {
        let (backend, mut session) = session_with(&[("A.md", "one\n")], write_settings());
        let response = answer(
            &mut session,
            &request("append_note", json!({"note": "A", "content": "two\n"})),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        assert_eq!(result["action"], "append");
        assert_eq!(result["changed"], true);
        assert_eq!(result["snapshot"], true);
        assert_eq!(backend.note("A.md").as_deref(), Some("one\ntwo\n"));
        assert_eq!(backend.recovery_texts("A.md"), ["one\n"]);

        let dry_run = answer(
            &mut session,
            &request(
                "append_note",
                json!({"note": "A", "content": "three\n", "dry_run": true}),
            ),
        );
        assert!(dry_run.ok, "{:?}", dry_run.error);
        let result = dry_run.result.expect("a result");
        assert_eq!(result["dry_run"], true);
        assert_eq!(result["preview"], "one\ntwo\nthree\n");
        assert_eq!(backend.note("A.md").as_deref(), Some("one\ntwo\n"));
        assert_eq!(backend.recovery_texts("A.md"), ["one\n"]);

        let empty = answer(
            &mut session,
            &request("append_note", json!({"note": "A", "content": ""})),
        );
        assert!(!empty.ok);
    }

    #[test]
    fn update_note_replaces_and_dry_run_previews() {
        let (backend, mut session) = session_with(&[("A.md", "old")], write_settings());
        let dry_run = answer(
            &mut session,
            &request(
                "update_note",
                json!({"note": "A", "content": "draft", "dry_run": true}),
            ),
        );
        assert!(dry_run.ok, "{:?}", dry_run.error);
        let result = dry_run.result.expect("a result");
        assert_eq!(result["preview"], "draft");
        assert_eq!(result["changed"], true);
        assert_eq!(backend.note("A.md").as_deref(), Some("old"));
        assert_eq!(backend.recovery_texts("A.md"), Vec::<String>::new());

        let response = answer(
            &mut session,
            &request("update_note", json!({"note": "A", "content": "new"})),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        assert_eq!(result["changed"], true);
        assert_eq!(result["snapshot"], true);
        assert_eq!(backend.note("A.md").as_deref(), Some("new"));
        assert_eq!(backend.recovery_texts("A.md"), ["old"]);

        let same = answer(
            &mut session,
            &request("update_note", json!({"note": "A", "content": "new"})),
        );
        assert!(same.ok, "{:?}", same.error);
        let result = same.result.expect("a result");
        assert_eq!(result["changed"], false);
        assert_eq!(result["snapshot"], false);
        assert_eq!(backend.recovery_texts("A.md"), ["old"]);

        let cleared = answer(
            &mut session,
            &request("update_note", json!({"note": "A", "content": ""})),
        );
        assert!(cleared.ok, "{:?}", cleared.error);
        assert_eq!(backend.note("A.md").as_deref(), Some(""));
        assert_eq!(backend.recovery_texts("A.md"), ["old", "new"]);
    }

    #[test]
    fn set_and_remove_property_edit_frontmatter_surgically() {
        let (backend, mut session) = session_with(
            &[("A.md", "---\ntitle: Hi\n# keep\ncount: 3\n---\nbody\n")],
            write_settings(),
        );
        let response = answer(
            &mut session,
            &request(
                "set_property",
                json!({"note": "A", "key": "count", "value": 4}),
            ),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        assert_eq!(result["key"], "count");
        assert_eq!(result["changed"], true);
        assert_eq!(result["snapshot"], true);
        assert_eq!(
            backend.note("A.md").as_deref(),
            Some("---\ntitle: Hi\n# keep\ncount: 4\n---\nbody\n")
        );

        let added = answer(
            &mut session,
            &request(
                "set_property",
                json!({"note": "A", "key": "tags", "value": ["x", "y"]}),
            ),
        );
        assert!(added.ok, "{:?}", added.error);
        let content = backend.note("A.md").expect("note");
        assert!(content.contains("tags:\n  - x\n  - y"), "{content}");

        let unchanged = answer(
            &mut session,
            &request(
                "set_property",
                json!({"note": "A", "key": "tags", "value": ["x", "y"]}),
            ),
        );
        assert!(unchanged.ok, "{:?}", unchanged.error);
        assert_eq!(
            unchanged.result.expect("result")["changed"],
            false,
            "setting the same value is a no-op"
        );

        let dry_run = answer(
            &mut session,
            &request(
                "remove_property",
                json!({"note": "A", "key": "title", "dry_run": true}),
            ),
        );
        assert!(dry_run.ok, "{:?}", dry_run.error);
        let result = dry_run.result.expect("result");
        assert_eq!(result["dry_run"], true);
        assert!(
            result["preview"]
                .as_str()
                .is_some_and(|preview| !preview.contains("title: Hi"))
        );
        assert!(backend.note("A.md").expect("note").contains("title: Hi"));

        let removed = answer(
            &mut session,
            &request("remove_property", json!({"note": "A", "key": "title"})),
        );
        assert!(removed.ok, "{:?}", removed.error);
        assert!(!backend.note("A.md").expect("note").contains("title: Hi"));

        let nested = answer(
            &mut session,
            &request(
                "set_property",
                json!({"note": "A", "key": "meta", "value": {"a": 1}}),
            ),
        );
        assert!(!nested.ok);
        let control = answer(
            &mut session,
            &request(
                "set_property",
                json!({"note": "A", "key": "bad\nkey", "value": "x"}),
            ),
        );
        assert!(!control.ok);
    }

    #[test]
    fn properties_add_a_block_when_missing_and_remove_the_last_one() {
        let (backend, mut session) = session_with(
            &[
                ("Plain.md", "body\n"),
                ("One.md", "---\nonly: 1\n---\nbody\n"),
            ],
            write_settings(),
        );
        let added = answer(
            &mut session,
            &request(
                "set_property",
                json!({"note": "Plain", "key": "status", "value": "draft"}),
            ),
        );
        assert!(added.ok, "{:?}", added.error);
        assert_eq!(
            backend.note("Plain.md").as_deref(),
            Some("---\nstatus: draft\n---\nbody\n")
        );

        let removed = answer(
            &mut session,
            &request("remove_property", json!({"note": "One", "key": "only"})),
        );
        assert!(removed.ok, "{:?}", removed.error);
        assert_eq!(backend.note("One.md").as_deref(), Some("body\n"));
        assert_eq!(removed.result.expect("result")["changed"], true);

        let unterminated = session_with(&[("Broken.md", "---\nstatus: draft\n")], write_settings());
        let (_, mut broken) = unterminated;
        let response = answer(
            &mut broken,
            &request(
                "set_property",
                json!({"note": "Broken", "key": "status", "value": "done"}),
            ),
        );
        assert!(!response.ok);
        assert!(response.error.unwrap_or_default().contains("unterminated"));
    }

    #[test]
    fn probe_agent_write_keeps_external_edit() {
        use crate::backend::UiBackend as _;
        let (backend, mut session) = session_with(&[("a.md", "old\n")], write_settings());
        let path = painit_core::NotePath::parse("a.md").expect("path");
        let root = std::path::Path::new("/mock-vault");
        backend
            .write_note(root, &path, &painit_core::NoteContent::new("external\n"))
            .expect("the external write");

        let note = painit_core::NoteId::from_path(&path);
        let replaced = session.agent_replace_note(&note, "agent\n".to_owned());
        assert!(
            matches!(
                replaced,
                Err(crate::session::SessionError::Conflict(
                    painit_core::ConflictError::ExternalModification { .. }
                ))
            ),
            "{replaced:?}"
        );
        assert_eq!(backend.note("a.md").as_deref(), Some("external\n"));

        for dry_run in [false, true] {
            let appended = answer(
                &mut session,
                &request(
                    "append_note",
                    json!({"note": "a", "content": "agent\n", "dry_run": dry_run}),
                ),
            );
            assert!(!appended.ok);
            assert!(
                appended
                    .error
                    .unwrap_or_default()
                    .contains("modified on disk"),
                "dry_run={dry_run}"
            );
        }
        assert_eq!(backend.note("a.md").as_deref(), Some("external\n"));
    }

    #[test]
    fn writes_refuse_unsaved_edits_and_update_a_clean_draft() {
        let (backend, mut session) = session_with(&[("A.md", "saved\n")], write_settings());
        let path = painit_core::NotePath::parse("A.md").expect("path");
        let note = painit_core::NoteId::from_path(&path);
        session.ensure_draft(&note);
        let _modified = session.set_note_content(&note, "dirty".to_owned());
        let response = answer(
            &mut session,
            &request("append_note", json!({"note": "A", "content": "x"})),
        );
        assert!(!response.ok);
        assert!(response.error.unwrap_or_default().contains("unsaved edits"));
        assert_eq!(backend.note("A.md").as_deref(), Some("saved\n"));

        let _reloaded = session.reload_note(&note);
        let response = answer(
            &mut session,
            &request("update_note", json!({"note": "A", "content": "fresh\n"})),
        );
        assert!(response.ok, "{:?}", response.error);
        assert_eq!(session.note_content(&note), Some("fresh\n"));
        assert!(!session.is_dirty(&note));
    }

    #[test]
    fn draining_reports_notes_changed_by_writes_only() {
        let write_queue: AgentQueue = queue();
        let (_backend, mut session) = session_with(&[("A.md", "one\n")], write_settings());
        let worker_queue = Arc::clone(&write_queue);
        let worker = thread::spawn(move || {
            for _ in 0..200 {
                let outcome =
                    drain_with_background_and_changes(&worker_queue, &mut session, |query| {
                        let response = query.answer();
                        query.reply(response);
                    });
                if outcome.handled > 0 {
                    return outcome;
                }
                thread::sleep(Duration::from_millis(5));
            }
            unreachable!("nothing drained");
        });
        let response = submit(
            &write_queue,
            request("append_note", json!({"note": "A", "content": "two\n"})),
        )
        .expect("answered");
        let outcome = worker.join().expect("worker");
        assert!(response.ok, "{:?}", response.error);
        assert_eq!(outcome.changed_paths, ["A.md"]);

        let dry_queue: AgentQueue = queue();
        let (_backend, mut session) = session_with(&[("A.md", "one\n")], write_settings());
        let worker_queue = Arc::clone(&dry_queue);
        let worker = thread::spawn(move || {
            for _ in 0..200 {
                let outcome =
                    drain_with_background_and_changes(&worker_queue, &mut session, |query| {
                        let response = query.answer();
                        query.reply(response);
                    });
                if outcome.handled > 0 {
                    return outcome;
                }
                thread::sleep(Duration::from_millis(5));
            }
            unreachable!("nothing drained");
        });
        let response = submit(
            &dry_queue,
            request(
                "append_note",
                json!({"note": "A", "content": "two\n", "dry_run": true}),
            ),
        )
        .expect("answered");
        let outcome = worker.join().expect("worker");
        assert!(response.ok, "{:?}", response.error);
        assert_eq!(outcome.changed_paths, Vec::<String>::new());
    }

    fn session_with_base_vault() -> (tempfile::TempDir, crate::session::Session) {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path();
        std::fs::write(
            vault.join("Alpha.md"),
            "---\nstatus: active\ntags: [topic]\n---\nAlpha body\n",
        )
        .expect("a note");
        std::fs::write(
            vault.join("Beta.md"),
            "---\nstatus: done\ntags: [other]\n---\nBeta body\n",
        )
        .expect("a note");
        std::fs::write(
            vault.join("Status.base"),
            "views:\n  - type: table\n    name: Board\n    order:\n      - note.status\n      - file.name\n",
        )
        .expect("a base");
        let backend = Arc::new(crate::session::test_support::MemoryBackend::default());
        let mut index = painit_core::VaultIndex::new();
        for raw in ["Alpha.md", "Beta.md"] {
            let path = painit_core::NotePath::parse(raw).expect("path");
            let content = painit_core::NoteContent::new(
                std::fs::read_to_string(vault.join(raw)).expect("read"),
            );
            let document = painit_core::Document::parse(content.as_str(), path.title());
            let note = painit_core::Note::new(path, content);
            index.upsert_note(&note, &document).expect("index");
        }
        let vault_desc = painit_core::Vault::new(
            painit_core::VaultId::new("vault:test").expect("id"),
            vault.to_path_buf(),
        )
        .expect("vault");
        let mut session =
            crate::session::Session::new(backend as Arc<dyn crate::backend::UiBackend>);
        session
            .apply_snapshot(crate::session::VaultSnapshot {
                vault: vault_desc,
                index,
                plugins: crate::backend::PluginCatalog::default(),
                obsidian_plugins: Vec::new(),
                settings: VaultSettings::default(),
                keychain: painit_core::Keychain::default(),
                keychain_error: None,
                diagnostics: Vec::new(),
                cache_meta: std::collections::BTreeMap::new(),
                cache_stats: painit_core::CacheLoadStats::default(),
            })
            .expect("snapshot");
        (directory, session)
    }

    #[test]
    fn bases_list_and_query_read_a_real_base_file() {
        let (_directory, mut session) = session_with_base_vault();
        let listed = answer(&mut session, &request("bases_list", JsonValue::Null));
        assert!(listed.ok, "{:?}", listed.error);
        assert_eq!(
            listed.result.expect("result")["bases"],
            json!(["Status.base"])
        );
        let queried = answer(
            &mut session,
            &request("bases_query", json!({"base": "Status", "view": "Board"})),
        );
        assert!(queried.ok, "{:?}", queried.error);
        let result = queried.result.expect("result");
        assert_eq!(result["columns"][0]["id"], "note.status");
        let rows = result["rows"].as_array().expect("rows");
        // The base file is a vault file too, so the default view keeps it as a row.
        assert_eq!(rows.len(), 3);
        let alpha = rows
            .iter()
            .find(|row| row["path"] == "Alpha.md")
            .expect("Alpha row");
        assert_eq!(alpha["cells"][0]["text"], "active");
        assert_eq!(alpha["cells"][1]["text"], "Alpha");
        assert_eq!(alpha["name"], "Alpha");
        let missing_view = answer(
            &mut session,
            &request(
                "bases_query",
                json!({"base": "Status", "view": "NoSuchView"}),
            ),
        );
        assert!(!missing_view.ok);
        assert!(missing_view.error.unwrap_or_default().contains("Board"));
    }

    #[test]
    fn bases_query_is_answered_through_the_background_queue() {
        let (_directory, mut session) = session_with_base_vault();
        let queue: AgentQueue = queue();
        let worker_queue = Arc::clone(&queue);
        let worker = thread::spawn(move || {
            for _ in 0..200 {
                let answered = drain_with_background(&worker_queue, &mut session, |query| {
                    let response = query.answer();
                    query.reply(response);
                });
                if answered > 0 {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
        });
        let response = submit(
            &queue,
            request("bases_query", json!({"base": "Status", "view": "Board"})),
        )
        .expect("answered");
        worker.join().expect("worker");
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("result");
        assert_eq!(result["columns"][0]["id"], "note.status");
        let rows = result["rows"].as_array().expect("rows");
        assert_eq!(rows.len(), 3);
        let alpha = rows
            .iter()
            .find(|row| row["path"] == "Alpha.md")
            .expect("Alpha row");
        assert_eq!(alpha["cells"][0]["text"], "active");
    }

    #[test]
    fn a_note_without_frontmatter_returns_empty_fields() {
        let (_backend, mut session) =
            session_with(&[("Plain.md", "body\n")], VaultSettings::default());
        let response = answer(
            &mut session,
            &request("frontmatter", json!({"note": "Plain.md"})),
        );
        assert!(response.ok, "{:?}", response.error);
        let result = response.result.expect("a result");
        assert_eq!(result["has_frontmatter"], false);
        assert_eq!(result["aliases"], json!([]));
        assert_eq!(result["properties"], json!({}));
    }

    #[test]
    fn queued_requests_are_answered_by_draining() {
        let queue: AgentQueue = queue();
        let (_backend, mut session) = session_with(&[("A.md", "body\n")], VaultSettings::default());
        let worker_queue = Arc::clone(&queue);
        let worker = thread::spawn(move || {
            for _ in 0..100 {
                if drain(&worker_queue, &mut session) > 0 {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
        });
        let response =
            submit(&queue, request("backlinks", json!({"note": "A.md"}))).expect("answered");
        worker.join().expect("worker");
        assert!(response.ok, "{:?}", response.error);
    }

    #[test]
    fn a_response_round_trips_as_json() {
        let response = AgentResponse::ok(json!({"ok": true}));
        let text = serde_json::to_string(&response).expect("serializes");
        let parsed: AgentResponse = serde_json::from_str(&text).expect("parses");
        assert_eq!(parsed, response);
    }
}
