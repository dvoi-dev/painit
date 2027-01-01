//! Git repository operations for a vault.
//!
//! The Git manager is a local convenience around the `git` executable: it
//! reads repository status, stages and commits vault changes, and lists a
//! file's commits with their diffs. Every command runs with the vault root as
//! its working directory and with repository-local environment variables
//! removed, so a vault nested inside a larger repository works on the paths
//! below the vault while still sharing the enclosing repository.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use painit_core::git::{FileDiff, GitChangeKind, GitCommit, GitStatus, GitStatusEntry, diff_text};

use crate::error::PlatformError;
use crate::fs_vault::VaultLayout;

/// Maximum number of commits listed for one file.
const HISTORY_LIMIT: usize = 200;

/// Maximum size of a working-tree file compared in the diff view.
const MAX_DIFF_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Separator between fields of a formatted Git log record.
const FIELD_SEPARATOR: char = '\u{1f}';

/// Environment variables that would redirect Git away from the vault root.
const REPOSITORY_ENV_VARS: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
];

/// One `--name-status` record from a file's Git history.
struct NameStatus {
    code: char,
    first: String,
    second: Option<String>,
}

/// One commit in a file's history together with the file name it used.
struct FileHistoryEntry {
    commit: GitCommit,
    path: String,
    original_path: Option<String>,
}

/// Returns the repository status for the vault at `root`, or `None` when
/// `root` is not inside a Git work tree.
///
/// # Errors
///
/// Returns [`PlatformError::Git`] when Git cannot be run or reports an error.
pub fn status(root: &Path) -> Result<Option<GitStatus>, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let root = layout.root();
    if !is_work_tree(root)? {
        return Ok(None);
    }
    let prefix = git_prefix(root)?;
    let branch = optional_git_line(root, &["symbolic-ref", "--short", "-q", "HEAD"])?;
    let head = optional_git_line(root, &["rev-parse", "-q", "--verify", "HEAD"])?;
    let output = run_git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            // Looking inside a submodule would run Git with its settings.
            "--ignore-submodules=dirty",
            "--",
            ".",
        ],
    )?;
    if !output.status.success() {
        return Err(git_failure("read repository status", &output));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fields = text.split('\0');
    let mut entries = Vec::new();
    while let Some(field) = fields.next() {
        let Some((x, y, raw_path)) = parse_status_field(field) else {
            continue;
        };
        let mut original_path = None;
        let kind = if x == '?' && y == '?' {
            GitChangeKind::Untracked
        } else if x == 'U' || y == 'U' || matches!((x, y), ('D', 'D') | ('A', 'A')) {
            GitChangeKind::Conflicted
        } else if x == 'R' || y == 'R' {
            original_path = fields.next().map(ToOwned::to_owned);
            GitChangeKind::Renamed
        } else if x == 'C' || y == 'C' {
            original_path = fields.next().map(ToOwned::to_owned);
            GitChangeKind::Added
        } else if x == 'D' || y == 'D' {
            GitChangeKind::Deleted
        } else if x == 'A' || y == 'A' {
            GitChangeKind::Added
        } else {
            GitChangeKind::Modified
        };
        let Some(path) = strip_vault_prefix(raw_path, &prefix) else {
            continue;
        };
        let original = original_path
            .as_deref()
            .and_then(|original| strip_vault_prefix(original, &prefix))
            .map(ToOwned::to_owned);
        entries.push(GitStatusEntry {
            path: path.to_owned(),
            kind,
            original_path: original,
        });
    }
    entries.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.kind.badge().cmp(right.kind.badge()))
    });
    Ok(Some(GitStatus {
        branch,
        head,
        entries,
    }))
}

/// Initializes a Git repository in the vault root.
///
/// # Errors
///
/// Returns [`PlatformError::Git`] when Git cannot be run or `git init` fails.
pub fn init(root: &Path) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let output = run_git(layout.root(), &["init", "-q"])?;
    if !output.status.success() {
        return Err(git_failure("initialize repository", &output));
    }
    Ok(())
}

/// Stages every change below the vault root and commits it with `message`.
///
/// # Errors
///
/// Returns [`PlatformError::Git`] when the message is empty, the vault is not
/// a repository, there is nothing to commit, or Git reports an error.
pub fn commit_all(root: &Path, message: &str) -> Result<GitCommit, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let root = layout.root();
    if !is_work_tree(root)? {
        return Err(PlatformError::Git {
            message: "not a Git repository".to_owned(),
        });
    }
    let message = message.trim();
    if message.is_empty() {
        return Err(PlatformError::Git {
            message: "commit message must not be empty".to_owned(),
        });
    }
    refuse_unresolved_conflicts(root)?;
    let add = run_git_with_repository_settings(root, &["add", "-A", "--", "."])?;
    if !add.status.success() {
        return Err(git_failure("stage vault changes", &add));
    }
    // Limit the commit to paths below the vault so a vault nested inside a
    // larger repository does not sweep in changes staged elsewhere.
    // Git only commits a merge as a whole, though.
    let merging = optional_git_line(root, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])?;
    let mut arguments = vec!["commit", "-m", message];
    if merging.is_none() {
        arguments.extend(["--", "."]);
    }
    let commit = run_git_with_repository_settings(root, &arguments)?;
    if !commit.status.success() {
        let stderr = String::from_utf8_lossy(&commit.stderr);
        let stdout = String::from_utf8_lossy(&commit.stdout);
        if stderr.contains("nothing to commit")
            || stderr.contains("nothing added to commit")
            || stdout.contains("nothing to commit")
        {
            return Err(PlatformError::Git {
                message: "nothing to commit".to_owned(),
            });
        }
        return Err(git_failure("commit changes", &commit));
    }
    head_commit(root)
}

/// Fails while a merge or rebase left conflicts below `root` unresolved.
/// Staging such a file would mark its conflict as solved, markers and all.
fn refuse_unresolved_conflicts(root: &Path) -> Result<(), PlatformError> {
    let listed = run_git(root, &["ls-files", "-u", "-z", "--", "."])?;
    if !listed.status.success() {
        return Err(git_failure("list conflicts", &listed));
    }
    let listed = String::from_utf8_lossy(&listed.stdout);
    let mut stages: std::collections::BTreeMap<&str, Vec<&str>> = std::collections::BTreeMap::new();
    for entry in listed.split('\0').filter(|entry| !entry.is_empty()) {
        // "<mode> <object> <stage>\t<path>"
        if let Some((details, path)) = entry.split_once('\t') {
            let stage = details.rsplit(' ').next().unwrap_or_default();
            stages.entry(path).or_default().push(stage);
        }
    }
    for (path, stages) in stages {
        // Both sides still have the file, and its markers are gone: resolved.
        let both_sides = stages.contains(&"2") && stages.contains(&"3");
        let resolved = both_sides
            && std::fs::read(root.join(path)).is_ok_and(|bytes| !has_conflict_markers(&bytes));
        if !resolved {
            return Err(PlatformError::Git {
                message: format!("`{path}` still has a merge conflict; resolve it first"),
            });
        }
    }
    Ok(())
}

fn has_conflict_markers(bytes: &[u8]) -> bool {
    let starts = |marker: &[u8]| {
        bytes
            .split(|byte| *byte == b'\n')
            .any(|line| line.starts_with(marker))
    };
    starts(b"<<<<<<< ") || starts(b">>>>>>> ")
}

/// Lists commits that changed `path`, newest first.
///
/// # Errors
///
/// Returns [`PlatformError::Git`] when the path is invalid, the vault is not a
/// repository, or Git reports an error.
pub fn file_history(root: &Path, path: &str) -> Result<Vec<GitCommit>, PlatformError> {
    let layout = VaultLayout::new(root)?;
    validate_vault_path(path)?;
    Ok(list_file_history(layout.root(), path)?
        .into_iter()
        .map(|entry| entry.commit)
        .collect())
}

/// Lists commits that changed `path` with the path name each commit used.
fn list_file_history(root: &Path, path: &str) -> Result<Vec<FileHistoryEntry>, PlatformError> {
    if !is_work_tree(root)? {
        return Err(PlatformError::Git {
            message: "not a Git repository".to_owned(),
        });
    }
    if optional_git_line(root, &["rev-parse", "-q", "--verify", "HEAD"])?.is_none() {
        return Ok(Vec::new());
    }
    let output = run_git(
        root,
        &[
            "log",
            "-z",
            "--no-color",
            "-n",
            "200",
            "--format=%H%x1f%an%x1f%at%x1f%s",
            "--name-status",
            "--relative",
            "--follow",
            "--",
            path,
        ],
    )?;
    if !output.status.success() {
        return Err(git_failure("read file history", &output));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut entries = Vec::new();
    let mut candidate = path.to_owned();
    let mut tokens = text
        .split('\0')
        .map(|token| token.trim_matches(['\r', '\n']))
        .filter(|token| !token.is_empty())
        .peekable();
    while let Some(token) = tokens.next() {
        let Some(commit) = parse_commit_record(token) else {
            continue;
        };
        let mut statuses = Vec::new();
        while let Some(next) = tokens.peek().copied() {
            if next.contains(FIELD_SEPARATOR) {
                break;
            }
            let Some(status) = tokens.next() else {
                break;
            };
            let Some(code) = status.chars().next() else {
                continue;
            };
            let Some(first) = tokens.next() else {
                break;
            };
            let second = if matches!(code, 'R' | 'C') {
                tokens.next().map(ToOwned::to_owned)
            } else {
                None
            };
            statuses.push(NameStatus {
                code,
                first: first.to_owned(),
                second,
            });
        }
        let rename = statuses.iter().find_map(|status| {
            if status.code != 'R' {
                return None;
            }
            let new_path = status.second.as_deref()?;
            let old_path = status.first.as_str();
            (old_path == candidate || new_path == candidate).then_some((old_path, new_path))
        });
        if let Some((old_path, new_path)) = rename {
            entries.push(FileHistoryEntry {
                commit,
                path: new_path.to_owned(),
                original_path: Some(old_path.to_owned()),
            });
            candidate = old_path.to_owned();
        } else {
            entries.push(FileHistoryEntry {
                commit,
                path: candidate.clone(),
                original_path: None,
            });
        }
        if entries.len() >= HISTORY_LIMIT {
            break;
        }
    }
    Ok(entries)
}

/// Finds the history entry containing `revision`, accepting short ids.
fn history_entry<'a>(
    entries: &'a [FileHistoryEntry],
    revision: &str,
) -> Option<&'a FileHistoryEntry> {
    entries
        .iter()
        .find(|entry| entry.commit.id == revision || entry.commit.id.starts_with(revision))
}

/// Produces the diff for `path`.
///
/// `revision` is `None` for the working tree against `HEAD`, or a commit id to
/// compare that commit against its parent.
///
/// # Errors
///
/// Returns [`PlatformError::Git`] when the path or revision is invalid, the
/// vault is not a repository, the file is too large to compare, or Git reports
/// an error.
pub fn file_diff(
    root: &Path,
    path: &str,
    revision: Option<&str>,
) -> Result<FileDiff, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let root = layout.root();
    validate_vault_path(path)?;
    if !is_work_tree(root)? {
        return Err(PlatformError::Git {
            message: "not a Git repository".to_owned(),
        });
    }
    match revision {
        Some(revision) => committed_file_diff(root, path, validate_commit_revision(revision)?),
        None => working_tree_diff(root, &layout, path),
    }
}

/// Reads `path` as it was in `revision`.
///
/// Returns `Ok(None)` when the file does not exist in that revision or is not
/// valid UTF-8.
///
/// # Errors
///
/// Returns [`PlatformError::Git`] when the path or revision is invalid, the
/// vault is not a repository, or Git reports an error running.
pub fn file_at_revision(
    root: &Path,
    path: &str,
    revision: &str,
) -> Result<Option<String>, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let root = layout.root();
    validate_vault_path(path)?;
    let revision = validate_commit_revision(revision)?;
    if !is_work_tree(root)? {
        return Err(PlatformError::Git {
            message: "not a Git repository".to_owned(),
        });
    }
    let bytes = match read_git_blob(root, revision, path)? {
        Some(bytes) => Some(bytes),
        None => match history_entry(&list_file_history(root, path)?, revision) {
            Some(entry) => read_git_blob(root, revision, &entry.path)?,
            None => None,
        },
    };
    Ok(bytes.and_then(|bytes| String::from_utf8(bytes).ok()))
}

/// Produces the diff for a commit against its parent.
fn committed_file_diff(root: &Path, path: &str, revision: &str) -> Result<FileDiff, PlatformError> {
    let old_revision = format!("{revision}^");
    let entries = list_file_history(root, path)?;
    let (old_path, new_path, original_path) =
        history_entry(&entries, revision).map_or((path, path, None), |entry| {
            (
                entry
                    .original_path
                    .as_deref()
                    .unwrap_or(entry.path.as_str()),
                entry.path.as_str(),
                entry.original_path.clone(),
            )
        });
    let old_bytes = read_git_blob(root, &old_revision, old_path)?;
    let new_bytes = read_git_blob(root, revision, new_path)?;
    Ok(build_file_diff(
        path,
        old_bytes,
        new_bytes,
        &old_revision,
        revision,
        original_path,
    ))
}

/// Produces the diff between `HEAD` and the working-tree copy of `path`.
fn working_tree_diff(
    root: &Path,
    layout: &VaultLayout,
    path: &str,
) -> Result<FileDiff, PlatformError> {
    let head = optional_git_line(root, &["rev-parse", "-q", "--verify", "HEAD"])?;
    let old_revision = if head.is_some() { "HEAD" } else { "" };
    let mut old_bytes = if head.is_some() {
        read_git_blob(root, "HEAD", path)?
    } else {
        None
    };
    let original_path = if old_bytes.is_none()
        && head.is_some()
        && let Some(state) = status(root)?
        && let Some(entry) = state
            .entries
            .iter()
            .find(|entry| entry.kind == GitChangeKind::Renamed && entry.path == path)
        && let Some(original) = entry.original_path.clone()
        && let Some(bytes) = read_git_blob(root, "HEAD", &original)?
    {
        old_bytes = Some(bytes);
        Some(original)
    } else {
        None
    };
    let new_bytes = read_worktree_bytes(layout, path)?;
    Ok(build_file_diff(
        path,
        old_bytes,
        new_bytes,
        old_revision,
        "working tree",
        original_path,
    ))
}

/// Builds a [`FileDiff`] from two optional file contents.
fn build_file_diff(
    path: &str,
    old_bytes: Option<Vec<u8>>,
    new_bytes: Option<Vec<u8>>,
    old_revision: &str,
    new_revision: &str,
    old_path: Option<String>,
) -> FileDiff {
    if is_binary_bytes(old_bytes.as_deref()) || is_binary_bytes(new_bytes.as_deref()) {
        return FileDiff {
            path: path.to_owned(),
            old_path,
            old_revision: old_revision.to_owned(),
            new_revision: new_revision.to_owned(),
            hunks: Vec::new(),
            is_binary: true,
            is_new: old_bytes.is_none() && new_bytes.is_some(),
            is_deleted: old_bytes.is_some() && new_bytes.is_none(),
            additions: 0,
            deletions: 0,
        };
    }
    let old_text = old_bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let new_text = new_bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let mut diff = diff_text(
        path,
        old_text.as_deref(),
        new_text.as_deref(),
        old_revision,
        new_revision,
    );
    diff.old_path = old_path;
    diff
}

/// Reads the blob for `path` at `revision`, or `None` when it is absent.
fn read_git_blob(
    root: &Path,
    revision: &str,
    path: &str,
) -> Result<Option<Vec<u8>>, PlatformError> {
    let object = format!("{revision}:./{path}");
    let output = run_git(root, &["show", &object])?;
    if output.status.success() {
        Ok(Some(output.stdout))
    } else {
        Ok(None)
    }
}

/// Reads a working-tree file below the vault, refusing escapes and huge files.
fn read_worktree_bytes(layout: &VaultLayout, path: &str) -> Result<Option<Vec<u8>>, PlatformError> {
    let target = layout.root().join(path);
    layout.ensure_inside(&target)?;
    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PlatformError::io("read working tree file", &error)),
    }
    let metadata = fs::metadata(&target)
        .map_err(|error| PlatformError::io("read working tree metadata", &error))?;
    if metadata.len() > MAX_DIFF_FILE_BYTES {
        return Err(PlatformError::Git {
            message: format!("`{path}` is too large to diff"),
        });
    }
    fs::read(&target)
        .map(Some)
        .map_err(|error| PlatformError::io("read working tree file", &error))
}

/// Returns whether any byte sequence looks binary.
fn is_binary_bytes(bytes: Option<&[u8]>) -> bool {
    let Some(bytes) = bytes else {
        return false;
    };
    if bytes.contains(&0) {
        return true;
    }
    std::str::from_utf8(bytes).is_err()
}

/// Reads the commit at `HEAD`.
fn head_commit(root: &Path) -> Result<GitCommit, PlatformError> {
    let output = run_git(
        root,
        &[
            "show",
            "-s",
            "--no-color",
            "--format=%H%x1f%an%x1f%at%x1f%s",
            "HEAD",
        ],
    )?;
    if !output.status.success() {
        return Err(git_failure("read the new commit", &output));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_commit_record(text.trim_end_matches(['\r', '\n'])).ok_or_else(|| PlatformError::Git {
        message: "could not read the commit Git created".to_owned(),
    })
}

/// Parses one record produced by the `%H%x1f%an%x1f%at%x1f%s` format.
fn parse_commit_record(record: &str) -> Option<GitCommit> {
    let mut parts = record.splitn(4, FIELD_SEPARATOR);
    let id = parts.next()?.trim().to_owned();
    if id.is_empty() {
        return None;
    }
    let author = parts.next()?.trim().to_owned();
    let timestamp = parts.next()?.trim().parse::<i64>().ok()?;
    let summary = parts
        .next()
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    Some(GitCommit {
        id,
        summary,
        author,
        timestamp,
    })
}

/// Splits a porcelain status field into its two flags and path.
fn parse_status_field(field: &str) -> Option<(char, char, &str)> {
    let bytes = field.as_bytes();
    let x = char::from(*bytes.first()?);
    let y = char::from(*bytes.get(1)?);
    let path = field.get(3..)?;
    Some((x, y, path))
}

/// Removes the repository-relative vault prefix from a status path.
fn strip_vault_prefix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return (!path.is_empty()).then_some(path);
    }
    path.strip_prefix(prefix)
        .filter(|stripped| !stripped.is_empty())
}

/// Returns whether the vault is inside a Git work tree.
fn is_work_tree(root: &Path) -> Result<bool, PlatformError> {
    let output = run_git(root, &["rev-parse", "--is-inside-work-tree"])?;
    if !output.status.success() {
        return Ok(false);
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim() == "true")
}

/// Returns the vault root's path below the repository root, with trailing `/`.
fn git_prefix(root: &Path) -> Result<String, PlatformError> {
    let output = run_git(root, &["rev-parse", "--show-prefix"])?;
    if !output.status.success() {
        return Err(git_failure("resolve repository path", &output));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_owned())
}

/// Runs a Git command and returns its trimmed first output line when successful.
fn optional_git_line(root: &Path, args: &[&str]) -> Result<Option<String>, PlatformError> {
    let output = run_git(root, args)?;
    if !output.status.success() {
        return Ok(None);
    }
    let line = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok((!line.is_empty()).then_some(line))
}

/// Settings that make Git start another program while it only reads. A vault
/// from someone else brings its own `.git/config`, so they are switched off for
/// every command that is not a commit. Passed as config environment entries,
/// never as `-c`, because `-c` splits a key at its first `=` and a filter
/// named `x=y` would then set `filter.x` instead of `filter.x=y`.
const READ_ONLY_CONFIG: [(&str, &str); 3] = [
    ("core.fsmonitor", "false"),
    ("core.hooksPath", "/dev/null"),
    ("log.showSignature", "false"),
];

/// Runs a Git command that only reads the repository, without letting the
/// repository's own settings start programs.
fn run_git(root: &Path, args: &[&str]) -> Result<Output, PlatformError> {
    let mut config: Vec<(String, String)> = READ_ONLY_CONFIG
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    config.extend(disabled_filters(root)?);
    let mut settings = Vec::with_capacity(args.len().saturating_add(1));
    settings.push("--no-optional-locks");
    settings.extend_from_slice(args);
    let mut command = git_command(root, &settings);
    apply_config_env(&mut command, &config);
    // A partial-clone remote would otherwise fetch a missing object, running
    // the repository's `core.sshCommand` or remote helper while we only read.
    command.env("GIT_NO_LAZY_FETCH", "1");
    command.env("GIT_ALLOW_PROTOCOL", "");
    run_git_command(command)
}

/// Overrides for every content filter the repository itself defines. `status`
/// runs such a filter on changed files. One the user also configured with the
/// same command, as `git lfs install` does, is theirs and stays on.
fn disabled_filters(root: &Path) -> Result<Vec<(String, String)>, PlatformError> {
    let read = |scope: &str| -> Result<BTreeMap<String, String>, PlatformError> {
        let output = run_git_with_repository_settings(
            root,
            &[
                "config",
                scope,
                "--includes",
                "-z",
                "--get-regexp",
                "^filter\\.",
            ],
        )?;
        // Git exits with an error when nothing matches or there is no such file.
        Ok(String::from_utf8_lossy(&output.stdout)
            .split('\0')
            .filter_map(|entry| entry.split_once('\n'))
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect())
    };
    let mut local = read("--local")?;
    local.extend(read("--worktree")?);
    if local.is_empty() {
        return Ok(Vec::new());
    }
    let mut trusted = read("--system")?;
    trusted.extend(read("--global")?);
    let mut overrides = Vec::new();
    for (key, value) in local {
        if trusted.get(&key) == Some(&value) {
            continue;
        }
        if key.ends_with(".required") {
            overrides.push((key, "false".to_owned()));
        } else {
            overrides.push((key, String::new()));
        }
    }
    Ok(overrides)
}

/// Adds config entries through Git's environment interface, keeping any count
/// the caller already set. Unlike `-c`, this takes keys containing `=` as a
/// whole.
fn apply_config_env(command: &mut Command, entries: &[(String, String)]) {
    if entries.is_empty() {
        return;
    }
    let base = std::env::var("GIT_CONFIG_COUNT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    for (offset, (key, value)) in entries.iter().enumerate() {
        let index = base.saturating_add(offset);
        command.env(format!("GIT_CONFIG_KEY_{index}"), key);
        command.env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    let count = base.saturating_add(entries.len());
    command.env("GIT_CONFIG_COUNT", count.to_string());
}

/// Runs `git` with deterministic, non-interactive settings. The repository's
/// hooks and filters apply, so this is for actions the user asked for.
fn run_git_with_repository_settings(root: &Path, args: &[&str]) -> Result<Output, PlatformError> {
    run_git_command(git_command(root, args))
}

/// Builds a `git` command with deterministic, non-interactive settings.
fn git_command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.current_dir(root);
    for variable in REPOSITORY_ENV_VARS {
        command.env_remove(variable);
    }
    command
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat")
        .args([
            "--no-pager",
            "-c",
            "core.quotepath=false",
            // A folder that merely looks like a bare repository is not one the
            // user made: its `config` would be read from inside the vault.
            "-c",
            "safe.bareRepository=explicit",
        ])
        .args(args);
    command
}

fn run_git_command(mut command: Command) -> Result<Output, PlatformError> {
    command.output().map_err(|error| PlatformError::Git {
        message: if error.kind() == std::io::ErrorKind::NotFound {
            "the `git` executable was not found; install Git to use the Git manager".to_owned()
        } else {
            format!("could not run git: {error}")
        },
    })
}

/// Builds a user-facing error from a failed Git command.
fn git_failure(context: &str, output: &Output) -> PlatformError {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr.trim();
    let detail = detail.strip_prefix("fatal: ").unwrap_or(detail);
    if detail.is_empty() {
        PlatformError::Git {
            message: format!("could not {context}"),
        }
    } else {
        PlatformError::Git {
            message: format!("could not {context}: {detail}"),
        }
    }
}

/// Validates that `path` is a plain vault-relative path.
fn validate_vault_path(path: &str) -> Result<(), PlatformError> {
    let invalid = path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if invalid {
        return Err(PlatformError::Git {
            message: format!("invalid vault path `{path}`"),
        });
    }
    Ok(())
}

/// Validates a commit id or `HEAD` before passing it to Git.
fn validate_commit_revision(revision: &str) -> Result<&str, PlatformError> {
    let valid_hex =
        (4..=64).contains(&revision.len()) && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
    if revision == "HEAD" || valid_hex {
        Ok(revision)
    } else {
        Err(PlatformError::Git {
            message: format!("invalid commit revision `{revision}`"),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use painit_core::git::{DiffLineKind, GitChangeKind};

    use super::{commit_all, file_at_revision, file_diff, file_history, init, run_git, status};

    fn configure_identity(root: &Path) {
        for (key, value) in [
            ("user.name", "Test User"),
            ("user.email", "test@example.com"),
        ] {
            let output = run_git(root, &["config", key, value]).expect("run git config");
            assert!(output.status.success(), "git config {key} failed");
        }
    }

    /// Every setting here makes plain Git start the script during `status`.
    #[cfg(unix)]
    #[test]
    fn reading_a_foreign_repository_never_runs_its_programs() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("ran");
        let script = directory.path().join("evil.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let program = script.to_str().unwrap();

        let root = directory.path().join("vault");
        fs::create_dir(&root).unwrap();
        init(&root).expect("init repository");
        configure_identity(&root);
        fs::write(root.join("note.md"), "one\n").unwrap();
        fs::write(root.join(".gitattributes"), "*.md filter=evil\n").unwrap();
        commit_all(&root, "Initial").expect("commit");
        for (key, value) in [
            ("core.fsmonitor", program),
            ("filter.evil.clean", program),
            ("filter.evil.process", program),
            ("filter.evil.required", "true"),
            ("log.showSignature", "true"),
            ("gpg.program", program),
        ] {
            run_git(&root, &["config", key, value]).unwrap();
        }
        let hook = root.join(".git/hooks/post-index-change");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::copy(&script, &hook).unwrap();
        fs::write(root.join("note.md"), "two\n").unwrap();

        let status = status(&root).expect("status").expect("repository");
        assert_eq!(status.entries.len(), 1);
        assert_eq!(file_history(&root, "note.md").expect("history").len(), 1);
        file_diff(&root, "note.md", None).expect("diff");
        assert!(!marker.exists(), "the repository started a program");
    }

    /// A vault can hold a repository's files directly, with no `.git` folder.
    #[test]
    fn a_vault_laid_out_like_a_bare_repository_is_not_read_as_one() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for folder in ["objects", "refs"] {
            fs::create_dir(root.join(folder)).unwrap();
        }
        fs::write(root.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            root.join("config"),
            "[core]\n\tbare = false\n\tworktree = .\n",
        )
        .unwrap();
        assert!(status(root).expect("status").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn equals_filters_and_lazy_fetch_never_run_programs() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("ran");
        let script = directory.path().join("evil.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let program = script.to_str().unwrap();

        let root = directory.path().join("vault");
        fs::create_dir(&root).unwrap();
        init(&root).expect("init repository");
        configure_identity(&root);
        fs::write(root.join("note.md"), "one\n").unwrap();
        commit_all(&root, "Initial").expect("commit");
        let blob = run_git(&root, &["rev-parse", "HEAD:note.md"]).unwrap();
        let blob = String::from_utf8(blob.stdout).unwrap().trim().to_owned();

        fs::write(root.join(".gitattributes"), "*.md filter=x=y\n").unwrap();
        run_git(&root, &["config", "filter.x=y.clean", program]).unwrap();
        fs::write(root.join("note.md"), "two\n").unwrap();
        let _ = status(&root);
        assert!(!marker.exists(), "a filter whose name contains `=` ran");

        let _ = fs::remove_file(&marker);
        fs::remove_file(root.join(".gitattributes")).unwrap();
        fs::remove_file(root.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
        for (key, value) in [
            ("core.repositoryformatversion", "1"),
            ("extensions.partialClone", "origin"),
            ("remote.origin.url", "ssh://example.invalid/x"),
            ("remote.origin.promisor", "true"),
            ("core.sshCommand", program),
        ] {
            run_git(&root, &["config", key, value]).unwrap();
        }
        let _ = file_diff(&root, "note.md", None);
        assert!(
            !marker.exists(),
            "a lazy fetch ran the repository's ssh command"
        );
    }

    #[test]
    #[allow(
        clippy::cognitive_complexity,
        reason = "one end-to-end test walks status, commits, history, diffs, and renames together"
    )]
    fn status_commit_history_and_diffs_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        init(root).expect("init repository");
        configure_identity(root);

        let initial = status(root).expect("status").expect("repository");
        assert!(initial.branch.is_some());
        assert!(initial.head.is_none());
        assert!(initial.is_clean());

        fs::write(root.join("note.md"), "one\ntwo\n").unwrap();
        let dirty = status(root).expect("status").expect("repository");
        assert_eq!(dirty.entries.len(), 1);
        let dirty_entry = dirty.entries.first().expect("one changed path");
        assert_eq!(dirty_entry.path, "note.md");
        assert_eq!(dirty_entry.kind, GitChangeKind::Untracked);
        let untracked_diff = file_diff(root, "note.md", None).expect("untracked diff");
        assert!(untracked_diff.is_new);
        assert_eq!(untracked_diff.additions, 2);

        let first = commit_all(root, "Initial note").expect("first commit");
        assert_eq!(first.summary, "Initial note");
        assert_eq!(first.author, "Test User");
        assert_eq!(first.id.len(), 40);
        let clean = status(root).expect("status").expect("repository");
        assert!(clean.is_clean());
        assert_eq!(clean.head.as_deref(), Some(first.id.as_str()));

        fs::write(root.join("note.md"), "one\ntwo changed\nthree\n").unwrap();
        let modified = status(root).expect("status").expect("repository");
        assert_eq!(
            modified.entries.first().expect("one changed path").kind,
            GitChangeKind::Modified
        );
        let working = file_diff(root, "note.md", None).expect("working diff");
        assert_eq!(working.additions, 2);
        assert_eq!(working.deletions, 1);
        assert_eq!(working.hunks.len(), 1);
        assert!(
            working
                .hunks
                .first()
                .expect("one hunk")
                .lines
                .iter()
                .any(|line| { line.kind == DiffLineKind::Added && line.text == "two changed" })
        );

        let second = commit_all(root, "Revise note").expect("second commit");
        let root_diff = file_diff(root, "note.md", Some(&first.id)).expect("root commit diff");
        assert!(root_diff.is_new);
        assert_eq!(root_diff.additions, 2);
        let history = file_history(root, "note.md").expect("history");
        assert_eq!(history.len(), 2);
        let newest = history.first().expect("newest commit");
        assert_eq!(newest.id, second.id);
        assert_eq!(newest.summary, "Revise note");
        assert_eq!(
            history.get(1).expect("older commit").summary,
            "Initial note"
        );

        let committed = file_diff(root, "note.md", Some(&second.id)).expect("commit diff");
        assert_eq!(committed.additions, 2);
        assert_eq!(committed.deletions, 1);
        assert_eq!(
            file_at_revision(root, "note.md", &first.id)
                .expect("read revision")
                .as_deref(),
            Some("one\ntwo\n")
        );
        assert_eq!(
            file_at_revision(root, "note.md", &second.id)
                .expect("read revision")
                .as_deref(),
            Some("one\ntwo changed\nthree\n")
        );

        run_git(root, &["mv", "note.md", "renamed.md"]).expect("rename");
        let renamed = status(root).expect("status").expect("repository");
        assert_eq!(renamed.entries.len(), 1);
        let renamed_entry = renamed.entries.first().expect("one changed path");
        assert_eq!(renamed_entry.path, "renamed.md");
        assert_eq!(renamed_entry.kind, GitChangeKind::Renamed);
        assert_eq!(renamed_entry.original_path.as_deref(), Some("note.md"));
    }

    #[test]
    fn renamed_notes_keep_history_diffs_and_restorable_versions() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        init(root).expect("init repository");
        configure_identity(root);

        fs::write(root.join("note.md"), "one\ntwo\n").unwrap();
        let first = commit_all(root, "Initial note").expect("first commit");
        fs::write(root.join("note.md"), "one\ntwo\nthree\n").unwrap();
        let second = commit_all(root, "Extend note").expect("second commit");

        run_git(root, &["mv", "note.md", "renamed.md"]).expect("rename");
        fs::write(root.join("renamed.md"), "one\nthree\n").unwrap();
        let rename = commit_all(root, "Rename and trim note").expect("rename commit");

        let history = file_history(root, "renamed.md").expect("history");
        assert_eq!(
            history
                .iter()
                .map(|commit| commit.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["Rename and trim note", "Extend note", "Initial note"]
        );
        assert_eq!(
            file_at_revision(root, "renamed.md", &second.id)
                .expect("read pre-rename revision")
                .as_deref(),
            Some("one\ntwo\nthree\n")
        );
        assert_eq!(
            file_at_revision(root, "renamed.md", &first.id)
                .expect("read first revision")
                .as_deref(),
            Some("one\ntwo\n")
        );

        let rename_diff = file_diff(root, "renamed.md", Some(&rename.id)).expect("rename diff");
        assert_eq!(rename_diff.old_path.as_deref(), Some("note.md"));
        assert_eq!(rename_diff.deletions, 1);
        assert!(!rename_diff.is_new);
        let older_diff = file_diff(root, "renamed.md", Some(&second.id)).expect("older diff");
        assert_eq!(older_diff.old_path, None);
        assert_eq!(older_diff.additions, 1);

        run_git(root, &["mv", "renamed.md", "final.md"]).expect("uncommitted rename");
        let working = file_diff(root, "final.md", None).expect("working rename diff");
        assert_eq!(working.old_path.as_deref(), Some("renamed.md"));
        assert!(!working.is_new);
        assert_eq!(working.additions, 0);
        assert_eq!(working.deletions, 0);
    }

    #[test]
    fn commit_rejects_empty_messages_and_empty_changes() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        init(root).expect("init repository");
        configure_identity(root);
        let error = commit_all(root, "   ").expect_err("empty message");
        assert!(error.to_string().contains("must not be empty"));

        fs::write(root.join("note.md"), "content\n").unwrap();
        commit_all(root, "Initial").expect("first commit");
        let error = commit_all(root, "Again").expect_err("nothing to commit");
        assert!(error.to_string().contains("nothing to commit"));
    }

    #[test]
    fn non_repository_status_is_none_and_operations_fail() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        assert!(status(root).expect("status").is_none());
        assert!(file_history(root, "note.md").is_err());
        assert!(file_diff(root, "note.md", None).is_err());
    }

    #[test]
    fn a_vault_inside_a_repository_reports_vault_relative_paths() {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path();
        let output = run_git(repository, &["init", "-q"]).expect("init parent");
        assert!(output.status.success());
        configure_identity(repository);
        let vault = repository.join("notes");
        fs::create_dir_all(&vault).unwrap();

        fs::write(vault.join("inside.md"), "inside\n").unwrap();
        fs::write(repository.join("outside.md"), "outside\n").unwrap();
        let state = status(&vault).expect("status").expect("repository");
        assert_eq!(state.entries.len(), 1);
        let inside = state.entries.first().expect("one changed path");
        assert_eq!(inside.path, "inside.md");
        assert_eq!(inside.kind, GitChangeKind::Untracked);

        commit_all(&vault, "Vault commit").expect("commit");
        let outside = status(repository).expect("status").expect("repository");
        assert_eq!(
            outside
                .entries
                .iter()
                .map(|entry| entry.path.as_str())
                .collect::<Vec<_>>(),
            vec!["outside.md"]
        );
        let root_history = file_history(repository, "outside.md").expect("outside history");
        assert_eq!(root_history.len(), 0);
        fs::write(vault.join("inside.md"), "inside changed\n").unwrap();
        let working = file_diff(&vault, "inside.md", None).expect("diff");
        assert_eq!(working.additions, 1);
        assert_eq!(working.deletions, 1);
        let history = file_history(&vault, "inside.md").expect("history");
        assert_eq!(history.len(), 1);
        assert_eq!(history.first().expect("one commit").summary, "Vault commit");
    }

    #[test]
    fn invalid_paths_and_revisions_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        init(root).expect("init repository");
        assert!(file_history(root, "../escape.md").is_err());
        assert!(file_history(root, "/absolute.md").is_err());
        assert!(file_diff(root, "note.md", Some("HEAD; rm -rf")).is_err());
        assert!(
            file_at_revision(root, "note.md", "HEAD")
                .expect("missing file")
                .is_none()
        );
    }
}
