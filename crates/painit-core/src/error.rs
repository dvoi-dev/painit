//! Typed error enums shared by the `painit` domain layer.
//!
//! Every module in `painit-core` reports failures through one of these enums so
//! callers never have to inspect stringly typed errors. The variants only carry
//! data that is meaningful to the caller; human-readable context lives in the
//! [`thiserror`] display messages.

use std::path::PathBuf;

use thiserror::Error;

use crate::note::{ContentDigest, NoteId};
use crate::plugin_contract::{Capability, PluginId};
use crate::workspace::{PaneId, TabId};

/// Errors raised while resolving, reading, or writing a Markdown vault.
#[derive(Debug, Error)]
pub enum VaultError {
    /// The requested vault path was empty.
    #[error("vault path must not be empty")]
    EmptyPath,
    /// No directory or note exists at the requested path.
    #[error("vault path `{path}` does not exist")]
    NotFound {
        /// Path that could not be found.
        path: PathBuf,
    },
    /// A note file did not contain valid UTF-8 text.
    #[error("note `{path}` is not valid UTF-8")]
    NotUtf8 {
        /// Path to the non-UTF-8 note file.
        path: PathBuf,
    },
    /// A destination path already exists where overwriting is forbidden.
    #[error("path `{path}` already exists")]
    AlreadyExists {
        /// Path that already exists.
        path: PathBuf,
    },
    /// A vault identifier was empty or contained control characters.
    #[error("invalid vault identifier `{0}`")]
    InvalidVaultId(String),
    /// A note identifier was empty or contained control characters.
    #[error("invalid note identifier `{0}`")]
    InvalidNoteId(String),
    /// A note path violated a vault-relative path invariant.
    #[error("invalid note path `{path}`: {reason}")]
    InvalidNotePath {
        /// The rejected path as supplied by the caller.
        path: String,
        /// Static explanation of the violated invariant.
        reason: &'static str,
    },
    /// A file or folder name violated Obsidian's naming rules.
    #[error("invalid name `{name}`: {reason}")]
    InvalidFileName {
        /// The rejected file or folder name or path.
        name: String,
        /// Static explanation of the violated invariant.
        reason: &'static str,
    },
    /// A content digest string was not 64 hexadecimal characters.
    #[error("invalid content digest `{0}`")]
    InvalidDigest(String),
    /// An operating-system I/O operation failed.
    #[error("vault I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Errors raised while parsing Markdown frontmatter and note structure.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// Frontmatter started but never reached a closing delimiter.
    #[error("frontmatter is missing its closing `---` delimiter")]
    UnterminatedFrontmatter,
    /// The YAML frontmatter block was syntactically invalid.
    #[error("invalid YAML frontmatter: {message}")]
    InvalidFrontmatter {
        /// Parser-provided diagnostic message.
        message: String,
    },
}

/// Errors raised by the incremental vault index.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum IndexError {
    /// The requested note is not present in the index.
    #[error("note `{0}` is not present in the index")]
    NoteNotFound(NoteId),
    /// Two notes claimed the same vault-relative path.
    #[error("note path `{path}` is already indexed as `{existing}`")]
    PathConflict {
        /// The conflicting vault-relative path.
        path: String,
        /// Identifier of the note that already owns the path.
        existing: NoteId,
    },
}

/// Errors raised while encoding or decoding a persisted vault index cache.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum IndexCacheError {
    /// The encoded cache file exceeds the configured byte limit.
    #[error("index cache size {size} bytes exceeds limit of {max} bytes")]
    TooLarge {
        /// Observed or declared cache size in bytes.
        size: usize,
        /// Maximum supported cache size in bytes.
        max: usize,
    },
    /// The cache header or payload ended before the expected byte length.
    #[error("index cache header or payload is truncated")]
    Truncated,
    /// The cache file does not begin with the expected magic bytes.
    #[error("index cache magic header is invalid")]
    InvalidMagic,
    /// The cache file uses an unsupported binary framing version.
    #[error("unsupported index cache format version {found}; expected {supported}")]
    UnsupportedFormatVersion {
        /// Format version stored in the cache header.
        found: u32,
        /// Format version supported by this build.
        supported: u32,
    },
    /// The cache file was built by an incompatible Markdown/frontmatter parser.
    #[error("index cache parser version {found} does not match {supported}")]
    ParserVersionMismatch {
        /// Parser version stored in the cache header.
        found: u32,
        /// Parser version required by this build.
        supported: u32,
    },
    /// The SHA-256 payload checksum stored in the header did not match.
    #[error("index cache checksum verification failed")]
    ChecksumMismatch,
    /// The decoded snapshot contained more than one record for the same note path.
    #[error("index cache contains duplicate note path `{path}`")]
    DuplicatePath {
        /// Duplicated vault-relative path.
        path: String,
    },
    /// Encoding the cache snapshot failed.
    #[error("failed to encode index cache: {message}")]
    Encode {
        /// Underlying serializer failure message.
        message: String,
    },
    /// Decoding the cache snapshot failed.
    #[error("failed to decode index cache: {message}")]
    Decode {
        /// Underlying deserializer failure message.
        message: String,
    },
}

/// Errors raised by workspace tab and pane operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum WorkspaceError {
    /// The requested pane does not exist.
    #[error("pane `{0:?}` does not exist")]
    PaneNotFound(PaneId),
    /// The requested tab does not exist.
    #[error("tab `{0:?}` does not exist")]
    TabNotFound(TabId),
    /// The final pane cannot be closed.
    #[error("the final workspace pane cannot be closed")]
    LastPane,
}

/// Errors raised while detecting external note modifications or planning renames.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ConflictError {
    /// A note changed on disk since the in-memory copy was loaded.
    #[error("note `{note}` was modified on disk since it was loaded")]
    ExternalModification {
        /// Note whose disk digest changed.
        note: NoteId,
        /// Digest recorded when the note was loaded.
        expected: ContentDigest,
        /// Digest observed on disk before saving.
        observed: ContentDigest,
    },
    /// The caller asked for conflict state of a note that was never tracked.
    #[error("note `{0}` is not tracked for conflicts")]
    Untracked(NoteId),
    /// The note to rename or update is not present in the index.
    #[error("note `{0}` is not present in the index")]
    NoteNotFound(NoteId),
    /// Renaming would collide with an existing note path.
    #[error("rename target `{0}` already exists")]
    TargetExists(String),
}

/// Errors raised while validating plugin manifests, permissions, and UI trees.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PluginContractError {
    /// A required manifest or command field was empty.
    #[error("field `{field}` must not be empty")]
    EmptyField {
        /// Name of the empty field.
        field: &'static str,
    },
    /// A plugin identifier contained unsupported characters.
    #[error("plugin identifier `{0}` is invalid")]
    InvalidPluginId(String),
    /// A command identifier contained unsupported characters.
    #[error("command identifier `{0}` is invalid")]
    InvalidCommandId(String),
    /// A plugin version did not look like `MAJOR[.MINOR[.PATCH]]`.
    #[error("plugin version `{0}` is invalid")]
    InvalidVersion(String),
    /// A plugin requested a capability it was not granted.
    #[error("plugin `{plugin}` requires capability `{capability}` which is not granted")]
    CapabilityDenied {
        /// Plugin whose capability check failed.
        plugin: PluginId,
        /// Capability the plugin attempted to exercise.
        capability: Capability,
    },
    /// A command identifier was registered twice.
    #[error("command `{0}` is already registered")]
    DuplicateCommand(String),
    /// A plugin tried to register or call a command in another namespace.
    #[error("plugin `{plugin}` cannot own command `{command}` outside its namespace")]
    CommandNamespaceMismatch {
        /// Plugin attempting the registration.
        plugin: PluginId,
        /// Offending command identifier.
        command: String,
    },
    /// The manifest targets an API version this host does not implement.
    #[error("unsupported plugin API version {found}; this host implements {supported}")]
    UnsupportedApiVersion {
        /// API version declared by the plugin manifest.
        found: u32,
        /// API version implemented by the host.
        supported: u32,
    },
    /// A declarative UI tree exceeded the supported nesting depth.
    #[error("declarative UI tree exceeds the maximum depth of {max}")]
    UiTreeTooDeep {
        /// Maximum supported depth.
        max: u32,
    },
    /// A declarative UI node violated a structural invariant.
    #[error("declarative UI node is invalid: {0}")]
    InvalidUiNode(String),
}
