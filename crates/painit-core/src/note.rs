//! Note identity, vault-relative paths, content, and change-detection digests.
//!
//! The types in this module enforce the invariants the rest of `painit` relies on:
//! note paths are always vault-relative, normalized, and free of `..` traversal,
//! and content digests are stable SHA-256 values of the exact UTF-8 bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest as _, Sha256};
use unicode_segmentation::UnicodeSegmentation;

use crate::error::VaultError;

/// Length of a SHA-256 digest in bytes.
const DIGEST_LEN: usize = 32;

/// Number of hexadecimal characters in a rendered digest.
const DIGEST_HEX_LEN: usize = DIGEST_LEN * 2;

/// Identifier for a vault opened by the application.
///
/// The identifier is an opaque, non-empty string chosen by the caller. It is
/// intentionally not derived from an OS path so vaults can be compared and
/// serialized without leaking platform details into the domain layer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct VaultId(String);

impl VaultId {
    /// Creates a vault identifier.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::InvalidVaultId`] when `value` is empty or contains
    /// control characters.
    pub fn new(value: impl Into<String>) -> Result<Self, VaultError> {
        let value = value.into();
        if value.trim().is_empty() || value.chars().any(char::is_control) {
            return Err(VaultError::InvalidVaultId(value));
        }
        Ok(Self(value))
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VaultId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for VaultId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(D::Error::custom)
    }
}

/// Stable identifier for a note inside a single vault.
///
/// The identifier is derived from the note's normalized vault-relative path.
/// Renaming a note therefore changes its [`NoteId`], which is why rename flows
/// must update both the index and incoming `[[wikilinks]]`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteId(std::sync::Arc<str>);

impl serde::Serialize for NoteId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl NoteId {
    /// Creates a note identifier from an already-normalized value.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::InvalidNoteId`] when `value` is empty or contains
    /// control characters.
    pub fn new(value: impl Into<String>) -> Result<Self, VaultError> {
        let value = value.into();
        if value.trim().is_empty() || value.chars().any(char::is_control) {
            return Err(VaultError::InvalidNoteId(value));
        }
        Ok(Self(std::sync::Arc::from(value)))
    }

    /// Derives the identifier from a validated note path.
    #[must_use]
    pub fn from_path(path: &NotePath) -> Self {
        Self(std::sync::Arc::from(path.as_str()))
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns a cloned handle to the underlying shared identifier string.
    #[must_use]
    pub(crate) fn as_arc(&self) -> std::sync::Arc<str> {
        std::sync::Arc::clone(&self.0)
    }
}

impl fmt::Display for NoteId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for NoteId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(D::Error::custom)
    }
}

/// A validated, normalized, vault-relative path to a Markdown note.
///
/// Paths use `/` separators on every platform and always end in `.md`
/// (case-insensitive). Absolute paths, empty components, `.`/`..` traversal,
/// control characters, Windows drive prefixes and alternate data stream
/// separators (`:`), reserved filename characters, trailing dots or spaces, and
/// Windows reserved device names are rejected at construction time.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NotePath(String);

impl NotePath {
    /// Parses and validates a vault-relative note path.
    ///
    /// Backslash separators are normalized to `/` so paths emitted by Windows
    /// watchers can be accepted without leaking platform conventions upstream.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::InvalidNotePath`] when the path is empty, absolute,
    /// contains a `.` or `..` component, contains an empty component, contains
    /// control characters or Windows-reserved characters, uses a drive prefix
    /// or alternate data stream separator, ends a component with a dot or
    /// space, uses a reserved device name, or does not end in `.md`.
    pub fn parse(path: &str) -> Result<Self, VaultError> {
        let normalized = path.replace('\\', "/");
        validate_note_path(path, &normalized)?;
        Ok(Self(normalized))
    }

    /// Validates an already-owned path string without reallocating when no
    /// backslash normalization is needed.
    fn from_owned_string(raw: String) -> Result<Self, VaultError> {
        if raw.contains('\\') {
            let normalized = raw.replace('\\', "/");
            validate_note_path(&raw, &normalized)?;
            Ok(Self(normalized))
        } else {
            validate_note_path(&raw, &raw)?;
            Ok(Self(raw))
        }
    }

    /// Returns the path as a string slice using `/` separators.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Converts the note path into an OS path buffer.
    ///
    /// Platform adapters join this relative path onto the vault root.
    #[must_use]
    pub fn to_path_buf(&self) -> PathBuf {
        PathBuf::from(&self.0)
    }

    /// Returns the file name stem without the `.md` extension.
    #[must_use]
    pub fn file_stem(&self) -> &str {
        let file_name = self
            .0
            .rsplit_once('/')
            .map_or(self.0.as_str(), |(_, name)| name);
        file_name
            .rsplit_once('.')
            .map_or(file_name, |(stem, _)| stem)
    }

    /// Returns the default display title for the note.
    ///
    /// Frontmatter titles and first-level headings take precedence over this
    /// fallback when a document is parsed.
    #[must_use]
    pub fn title(&self) -> &str {
        self.file_stem()
    }

    /// Returns the parent directory inside the vault, if any.
    #[must_use]
    pub fn parent(&self) -> Option<&str> {
        self.0.rsplit_once('/').map(|(parent, _)| parent)
    }

    /// Returns the canonical `[[wikilink]]` target for this note.
    ///
    /// The target is the full vault-relative path without the `.md` extension,
    /// which keeps links unambiguous when notes share a file stem.
    #[must_use]
    pub fn link_target(&self) -> &str {
        self.0
            .rsplit_once('.')
            .map_or(self.0.as_str(), |(stem, _)| stem)
    }

    /// Replaces the file stem while preserving the parent directory and `.md`
    /// extension.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::InvalidFileName`] when `stem` is not a valid
    /// file name, or [`VaultError::InvalidNotePath`] when the resulting
    /// path is not valid.
    pub fn with_file_stem(&self, stem: &str) -> Result<Self, VaultError> {
        validate_file_name(stem)?;
        let breaks_links = |name: &str| name.contains(['#', '^', '[', ']']);
        if breaks_links(stem) && !breaks_links(self.file_stem()) {
            return Err(VaultError::InvalidFileName {
                name: stem.to_owned(),
                reason: "name must not contain `#`, `^`, `[`, or `]`, because links could not reach it",
            });
        }
        let candidate = self.0.rsplit_once('/').map_or_else(
            || format!("{stem}.md"),
            |(parent, _)| format!("{parent}/{stem}.md"),
        );
        Self::parse(&candidate)
    }
}

impl fmt::Display for NotePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Serialize for NotePath {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for NotePath {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_owned_string(value).map_err(D::Error::custom)
    }
}

/// Validates one file or folder name against the forbidden characters.
///
/// Rejects `* " \\ / < > : | ?` in any name, along with control
/// characters, trailing dots or spaces, and Windows reserved device names.
fn validate_name_component(component: &str) -> Result<(), &'static str> {
    if component.trim().is_empty() {
        return Err("name must not be empty");
    }
    if component == "." || component == ".." {
        return Err("name must not be `.` or `..`");
    }
    if component.chars().any(char::is_control) {
        return Err("name must not contain control characters");
    }
    if component.contains(':') {
        return Err("name must not contain `:`");
    }
    if component
        .chars()
        .any(|character| matches!(character, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err("name contains reserved filename characters");
    }
    if component.contains('/') || component.contains('\\') {
        return Err("name must not contain path separators");
    }
    if component.ends_with('.') || component.ends_with(' ') {
        return Err("name must not end with a dot or space");
    }
    if is_windows_reserved_device_name(component) {
        return Err("name must not use a reserved device name");
    }
    Ok(())
}

/// Returns whether `name` is an acceptable single file or folder name.
///
/// The forbidden characters are `* " \\ / < > : | ?`; control characters,
/// trailing dots or spaces, and Windows reserved device names are rejected too.
#[must_use]
pub fn is_valid_file_name(name: &str) -> bool {
    validate_name_component(name).is_ok()
}

/// Validates a single file or folder name against the naming rules.
///
/// # Errors
///
/// Returns [`VaultError::InvalidFileName`] when the name is empty, contains
/// path separators or any forbidden character, ends with a dot
/// or space, or uses a Windows reserved device name.
pub fn validate_file_name(name: &str) -> Result<(), VaultError> {
    validate_name_component(name).map_err(|reason| VaultError::InvalidFileName {
        name: name.to_owned(),
        reason,
    })
}

/// Validates a vault-relative folder path.
///
/// Each `/`-separated component must pass [`validate_file_name`].
///
/// # Errors
///
/// Returns [`VaultError::InvalidFileName`] when the path is empty, absolute,
/// contains `.` or `..` or empty components, contains a dot-prefixed hidden
/// component, or has a component that is not a valid name.
pub fn validate_folder_path(path: &str) -> Result<(), VaultError> {
    let fail = |reason: &'static str| VaultError::InvalidFileName {
        name: path.to_owned(),
        reason,
    };
    if path.trim().is_empty() {
        return Err(fail("folder path must not be empty"));
    }
    if path.starts_with('/') {
        return Err(fail("folder path must be vault-relative"));
    }
    if path.ends_with('/') {
        return Err(fail("folder path must not end with `/`"));
    }
    for component in path.split('/') {
        if component.is_empty() {
            return Err(fail("folder path must not contain empty components"));
        }
        if component.starts_with('.') {
            return Err(fail(
                "folder path must not contain hidden dot-prefixed components",
            ));
        }
        validate_name_component(component).map_err(|reason| VaultError::InvalidFileName {
            name: path.to_owned(),
            reason,
        })?;
    }
    Ok(())
}

/// Returns whether any `/` or `\` separated segment starts with a dot.
///
/// Hidden paths are excluded from the note index everywhere: scanner, watcher,
/// explorer, search, backlinks, and graph. This includes `.git`, `.painit`,
/// `.trash`, and `.obsidian`. For a single file or directory name that is not a
/// path, test `name.starts_with('.')` so a backslash inside a Unix file name is
/// not mistaken for a separator.
#[must_use]
pub fn is_hidden_vault_path(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|segment| segment.starts_with('.'))
}

/// Returns whether `value` ends in a Markdown extension (`.md`), ignoring case.
///
/// Only the last path segment is inspected, so a folder named `Notes.md` does
/// not make `Notes.md/readme` a Markdown note. A bare `.md` name with no stem
/// is not a Markdown note name.
#[must_use]
pub fn has_markdown_extension(value: &str) -> bool {
    let name = value.rsplit(['/', '\\']).next().unwrap_or(value);
    name.rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

/// Returns `path` without a trailing Markdown extension (`.md`), ignoring case.
///
/// Only one extension is removed, so `notes.md.md` becomes `notes.md`. A path
/// that does not end in `.md` is returned unchanged.
#[must_use]
pub fn strip_markdown_extension(path: &str) -> &str {
    if !has_markdown_extension(path) {
        return path;
    }
    path.rsplit_once('.').map_or(path, |(stem, _)| stem)
}

/// Ensures an already-parsed note path is outside hidden directories and not
/// itself hidden, matching the vault index and explorer policy.
///
/// [`NotePath::parse`] only checks syntactic path rules, so a caller that writes
/// or moves a note must call this before putting the note into the index.
///
/// # Errors
///
/// Returns [`VaultError::InvalidNotePath`] when any segment is dot-prefixed.
pub fn validate_visible_note_path(path: &NotePath) -> Result<(), VaultError> {
    if is_hidden_vault_path(path.as_str()) {
        return Err(VaultError::InvalidNotePath {
            path: path.as_str().to_owned(),
            reason: "note path must not name a hidden file or folder",
        });
    }
    Ok(())
}

/// Validates the normalized form of a candidate note path.
fn validate_note_path(original: &str, normalized: &str) -> Result<(), VaultError> {
    let fail = |reason: &'static str| VaultError::InvalidNotePath {
        path: original.to_owned(),
        reason,
    };

    if normalized.trim().is_empty() {
        return Err(fail("path must not be empty"));
    }
    if normalized.starts_with('/') {
        return Err(fail("path must be vault-relative"));
    }
    if normalized.ends_with('/') {
        return Err(fail("path must name a file, not a directory"));
    }
    if normalized.chars().any(char::is_control) {
        return Err(fail("path must not contain control characters"));
    }

    for component in normalized.split('/') {
        if component.is_empty() {
            return Err(fail("path must not contain empty components"));
        }
        if component == "." || component == ".." {
            return Err(fail("path must not contain `.` or `..` components"));
        }
        if component.contains(':') {
            return Err(fail("path must not contain `:` or drive prefixes"));
        }
        if component
            .chars()
            .any(|character| matches!(character, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(fail("path contains reserved filename characters"));
        }
        if component.ends_with('.') || component.ends_with(' ') {
            return Err(fail("path components must not end with a dot or space"));
        }
        if is_windows_reserved_device_name(component) {
            return Err(fail("path must not use a reserved device name"));
        }
    }

    let file_name = normalized
        .rsplit_once('/')
        .map_or(normalized, |(_, name)| name);
    let Some((stem, extension)) = file_name.rsplit_once('.') else {
        return Err(fail("note path must end in `.md`"));
    };
    if stem.trim().is_empty() {
        return Err(fail("note file name must not be empty"));
    }
    if stem.ends_with('.') || stem.ends_with(' ') {
        return Err(fail("note file name must not end with a dot or space"));
    }
    if !extension.eq_ignore_ascii_case("md") {
        return Err(fail("note path must end in `.md`"));
    }

    Ok(())
}

/// Returns whether `component` names a reserved Windows device.
///
/// Windows resolves these names case-insensitively and ignores any suffix after
/// the first dot, so `NUL.md` and `com1.draft.md` are just as reserved as
/// `NUL`. Trailing spaces are already rejected separately, but trimming here
/// keeps the check correct in isolation.
fn is_windows_reserved_device_name(component: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let Some(stem) = component.split('.').next() else {
        return false;
    };
    let stem = stem.trim_end();
    RESERVED
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

/// UTF-8 Markdown source for a single note.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteContent(String);

impl NoteContent {
    /// Creates note content from any UTF-8 string.
    #[must_use]
    pub fn new(source: impl Into<String>) -> Self {
        Self(source.into())
    }

    /// Returns the raw Markdown source.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Converts the content into its owned string.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }

    /// Returns whether the note is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the number of lines in the note.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.0.lines().count()
    }

    /// Computes the stable content digest used for conflict detection.
    #[must_use]
    pub fn digest(&self) -> ContentDigest {
        ContentDigest::of(self.0.as_bytes())
    }

    /// Returns a one-based line by number.
    #[must_use]
    pub fn line(&self, line: u32) -> Option<&str> {
        let index = usize::try_from(line.checked_sub(1)?).ok()?;
        self.0.lines().nth(index)
    }

    /// Returns a trimmed, single-line snippet of at most `max_chars` graphemes.
    ///
    /// Snippets longer than the limit are truncated and suffixed with `…`. The
    /// result is used by backlink panels and full-text search previews.
    /// Truncation never splits a grapheme cluster, and a zero limit yields an
    /// empty string (the ellipsis alone would exceed it).
    #[must_use]
    pub fn snippet(&self, line: u32, max_chars: usize) -> Option<String> {
        self.line(line)
            .map(|line| snippet_from_line(line, max_chars))
    }

    /// Returns snippets for the requested one-based lines in a single pass.
    ///
    /// Backlink extraction can request many lines from one note; this avoids
    /// rescanning the content from the start for every line.
    #[must_use]
    pub fn snippets_for_lines(
        &self,
        lines: &BTreeSet<u32>,
        max_chars: usize,
    ) -> BTreeMap<u32, String> {
        let mut snippets = BTreeMap::new();
        if lines.is_empty() {
            return snippets;
        }
        for (index, line) in self.0.lines().enumerate() {
            let Ok(number) = u32::try_from(index.saturating_add(1)) else {
                break;
            };
            if lines.contains(&number) {
                snippets.insert(number, snippet_from_line(line, max_chars));
            }
        }
        snippets
    }
}

/// Trims and truncates one line to at most `max_chars` graphemes.
fn snippet_from_line(line: &str, max_chars: usize) -> String {
    let trimmed = line.trim();
    if max_chars == 0 {
        return String::new();
    }
    let graphemes: Vec<&str> = trimmed.graphemes(true).collect();
    if graphemes.len() <= max_chars {
        return trimmed.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let mut snippet = String::new();
    for grapheme in graphemes.iter().take(keep) {
        snippet.push_str(grapheme);
    }
    snippet.push('…');
    snippet
}

impl fmt::Display for NoteContent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for NoteContent {
    fn from(source: String) -> Self {
        Self(source)
    }
}

impl From<&str> for NoteContent {
    fn from(source: &str) -> Self {
        Self(source.to_owned())
    }
}

impl AsRef<str> for NoteContent {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// A fully loaded note: identity, path, Markdown source, and content digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    id: NoteId,
    path: NotePath,
    content: NoteContent,
    digest: ContentDigest,
}

impl Note {
    /// Creates a note and computes its digest.
    #[must_use]
    pub fn new(path: NotePath, content: NoteContent) -> Self {
        let id = NoteId::from_path(&path);
        let digest = content.digest();
        Self {
            id,
            path,
            content,
            digest,
        }
    }

    /// Creates a note directly from Markdown source.
    #[must_use]
    pub fn from_source(path: NotePath, source: impl Into<NoteContent>) -> Self {
        Self::new(path, source.into())
    }

    /// Returns the note identifier derived from its path.
    #[must_use]
    pub const fn id(&self) -> &NoteId {
        &self.id
    }

    /// Returns the vault-relative note path.
    #[must_use]
    pub const fn path(&self) -> &NotePath {
        &self.path
    }

    /// Returns the Markdown source.
    #[must_use]
    pub const fn content(&self) -> &NoteContent {
        &self.content
    }

    /// Returns the digest recorded for the loaded content.
    #[must_use]
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }

    /// Returns the fallback title derived from the file stem.
    #[must_use]
    pub fn title(&self) -> &str {
        self.path.title()
    }

    /// Returns the note path as a string slice.
    #[must_use]
    pub fn path_str(&self) -> &str {
        self.path.as_str()
    }
}

/// SHA-256 digest of a note's exact UTF-8 bytes.
///
/// Digests detect external edits between load and save. They are values, not
/// security credentials: serialization renders the digest as lowercase hex.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentDigest([u8; DIGEST_LEN]);

impl ContentDigest {
    /// Computes the SHA-256 digest of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        let digest = Sha256::digest(bytes);
        Self(digest.into())
    }

    /// Creates a digest from its raw 32-byte representation.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; DIGEST_LEN]) -> Self {
        Self(bytes)
    }

    /// Returns the raw digest bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; DIGEST_LEN] {
        &self.0
    }

    /// Parses a 64-character hexadecimal digest.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::InvalidDigest`] when `value` is not exactly 64
    /// hexadecimal characters.
    pub fn from_hex(value: &str) -> Result<Self, VaultError> {
        if value.len() != DIGEST_HEX_LEN {
            return Err(VaultError::InvalidDigest(value.to_owned()));
        }
        let mut bytes = [0_u8; DIGEST_LEN];
        let (pairs, _remainder) = value.as_bytes().as_chunks::<2>();
        for (slot, pair) in bytes.iter_mut().zip(pairs) {
            let invalid = || VaultError::InvalidDigest(value.to_owned());
            let high = pair
                .first()
                .and_then(|byte| hex_nibble(*byte))
                .ok_or_else(invalid)?;
            let low = pair
                .get(1)
                .and_then(|byte| hex_nibble(*byte))
                .ok_or_else(invalid)?;
            *slot = (high << 4) | low;
        }
        Ok(Self(bytes))
    }

    /// Renders the digest as lowercase hexadecimal.
    #[must_use]
    pub fn to_hex(self) -> String {
        let mut rendered = String::with_capacity(DIGEST_HEX_LEN);
        for byte in self.0 {
            let high = char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0');
            let low = char::from_digit(u32::from(byte & 0x0f), 16).unwrap_or('0');
            rendered.push(high);
            rendered.push(low);
        }
        rendered
    }
}

impl fmt::Debug for ContentDigest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("ContentDigest")
            .field(&self.to_hex())
            .finish()
    }
}

impl fmt::Display for ContentDigest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

impl Serialize for ContentDigest {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for ContentDigest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_hex(&value).map_err(D::Error::custom)
    }
}

/// Converts a single ASCII hexadecimal character into its nibble value.
const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{
        ContentDigest, Note, NoteContent, NoteId, NotePath, has_markdown_extension,
        is_hidden_vault_path, is_valid_file_name, strip_markdown_extension, validate_file_name,
        validate_folder_path, validate_visible_note_path,
    };
    use crate::error::VaultError;

    #[test]
    fn valid_note_paths_are_normalized() {
        let path = NotePath::parse(r"daily\2026-12-06.md").expect("path should parse");
        assert_eq!(path.as_str(), "daily/2026-12-06.md");
        assert_eq!(path.file_stem(), "2026-12-06");
        assert_eq!(path.link_target(), "daily/2026-12-06");
        assert_eq!(path.parent(), Some("daily"));
    }

    #[test]
    fn note_paths_reject_traversal_and_absolute_paths() {
        for invalid in [
            "",
            "/etc/note.md",
            "../escape.md",
            "folder/../escape.md",
            "./note.md",
            "folder//note.md",
            "folder/",
            "note.txt",
            ".md",
            "C:/note.md",
            "C:note.md",
            "c:dir/note.md",
            "dir/C:note.md",
            "note:stream.md",
            "NUL.md",
            "con.md",
            "sub/LPT1.md",
            "COM9.foo.md",
            "dir./note.md",
            "dir /note.md",
            "note .md",
            "note..md",
            " .md",
            "bad<name>.md",
            "bad>name.md",
            "bad\"name.md",
            "bad|name.md",
            "bad?name.md",
            "bad*name.md",
        ] {
            assert!(
                NotePath::parse(invalid).is_err(),
                "`{invalid}` should be rejected"
            );
        }
    }

    #[test]
    fn with_file_stem_preserves_directories() {
        let path = NotePath::parse("projects/alpha.md").expect("path should parse");
        let renamed = path.with_file_stem("beta").expect("rename should parse");
        assert_eq!(renamed.as_str(), "projects/beta.md");
        assert!(path.with_file_stem("../beta").is_err());

        let root = NotePath::parse("alpha.md").expect("path should parse");
        for invalid in ["C:x", "NUL", "name ", "name.", "bad<name>", "bad:name"] {
            assert!(
                path.with_file_stem(invalid).is_err(),
                "`{invalid}` should be rejected as a file stem"
            );
            assert!(
                root.with_file_stem(invalid).is_err(),
                "`{invalid}` should be rejected as a root file stem"
            );
        }
    }

    #[test]
    fn note_identity_is_derived_from_the_path() {
        let path = NotePath::parse("inbox/hello.md").expect("path should parse");
        assert_eq!(NoteId::from_path(&path).as_str(), "inbox/hello.md");

        let note = Note::from_source(path.clone(), "# Hello\n");
        assert_eq!(note.id(), &NoteId::from_path(&path));
        assert_eq!(note.title(), "hello");
        assert_eq!(note.digest(), NoteContent::new("# Hello\n").digest());
    }

    #[test]
    fn digests_are_stable_and_round_trip_through_hex() {
        let digest = ContentDigest::of(b"painit");
        let hex = digest.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(
            ContentDigest::from_hex(&hex).expect("hex should parse"),
            digest
        );
        assert_eq!(hex, ContentDigest::of(b"painit").to_hex());
        assert_ne!(digest, ContentDigest::of(b"painit "));
    }

    #[test]
    fn invalid_digest_strings_are_rejected() {
        let non_hex = "z".repeat(64);
        for invalid in ["", "abc", non_hex.as_str()] {
            assert!(matches!(
                ContentDigest::from_hex(invalid),
                Err(VaultError::InvalidDigest(_))
            ));
        }
    }

    #[test]
    fn content_snippets_are_trimmed_and_bounded() {
        let content = NoteContent::new("first line\n  second line with more text  \nthird\n");
        assert_eq!(content.line_count(), 3);
        assert_eq!(content.line(2), Some("  second line with more text  "));
        assert_eq!(content.snippet(2, 10).as_deref(), Some("second li…"));
        assert_eq!(content.snippet(2, 0).as_deref(), Some(""));
        assert_eq!(content.line(0), None);
        assert_eq!(content.line(99), None);
    }

    #[test]
    fn snippets_truncate_on_grapheme_boundaries() {
        let content = NoteContent::new("👨‍👩‍👧‍👦 family\n");
        assert_eq!(content.snippet(1, 10).as_deref(), Some("👨‍👩‍👧‍👦 family"));
        assert_eq!(content.snippet(1, 2).as_deref(), Some("👨‍👩‍👧‍👦…"));
        assert_eq!(content.snippet(1, 1).as_deref(), Some("…"));
    }

    #[test]
    fn snippets_for_lines_matches_individual_snippets() {
        let content = NoteContent::new("first\nsecond line\nthird\n");
        let lines = BTreeSet::from([1, 2, 3, 9]);
        let snippets = content.snippets_for_lines(&lines, 6);
        assert_eq!(snippets.get(&1).map(String::as_str), Some("first"));
        assert_eq!(snippets.get(&3).map(String::as_str), Some("third"));
        assert!(!snippets.contains_key(&9));
        assert_eq!(
            snippets.get(&2).map(String::as_str),
            content.snippet(2, 6).as_deref()
        );
        assert!(content.snippets_for_lines(&BTreeSet::new(), 6).is_empty());
    }

    #[test]
    fn note_id_as_arc_shares_allocation_and_note_path_deserializes() {
        let path = NotePath::parse("daily/2026-12-06.md").expect("path should parse");
        let id = NoteId::from_path(&path);
        assert!(std::sync::Arc::ptr_eq(&id.as_arc(), &id.as_arc()));

        let forward: NotePath =
            serde_json::from_str("\"daily/2026-12-06.md\"").expect("forward path deserializes");
        assert_eq!(forward, path);

        let backslash: NotePath =
            serde_json::from_str(r#""daily\\2026-12-06.md""#).expect("backslash deserializes");
        assert_eq!(backslash, path);

        assert!(serde_json::from_str::<NotePath>("\"../escape.md\"").is_err());
    }

    #[test]
    fn obsidian_forbidden_file_name_characters_are_rejected() {
        for character in ['*', '"', '\\', '/', '<', '>', ':', '|', '?'] {
            let name = format!("bad{character}name");
            assert!(
                validate_file_name(&name).is_err(),
                "{name:?} must be rejected"
            );
            assert!(!is_valid_file_name(&name));
        }
        assert!(validate_file_name("Good name").is_ok());
        assert!(is_valid_file_name("Good name"));
        assert!(validate_file_name("").is_err());
        assert!(validate_file_name("CON").is_err());
        assert!(validate_file_name("trailing.").is_err());
        assert!(validate_file_name("trailing ").is_err());
        assert!(validate_file_name("line\nbreak").is_err());
    }

    #[test]
    fn folder_paths_validate_every_component() {
        assert!(validate_folder_path("Projects").is_ok());
        assert!(validate_folder_path("Projects/Sub folder").is_ok());
        assert!(validate_folder_path("").is_err());
        assert!(validate_folder_path("/absolute").is_err());
        assert!(validate_folder_path("Projects/").is_err());
        assert!(validate_folder_path("Projects/..").is_err());
        assert!(validate_folder_path("Projects/Bad?Name").is_err());
        assert!(validate_folder_path("Projects/Bad\\Name").is_err());
        assert!(validate_folder_path("Projects/Bad:Name").is_err());
        assert!(validate_folder_path("Projects/Trailing ").is_err());
    }

    #[test]
    fn hidden_paths_and_extensions_follow_one_policy() {
        assert!(is_hidden_vault_path(".hidden.md"));
        assert!(is_hidden_vault_path("notes/.draft/note.md"));
        assert!(is_hidden_vault_path(r"notes\.obsidian\readme.md"));
        assert!(!is_hidden_vault_path("notes/visible.md"));
        assert!(!is_hidden_vault_path("notes/sub.v2/note.md"));
        assert!(is_hidden_vault_path(".well-known/note.md"));

        assert!(has_markdown_extension("Note.md"));
        assert!(has_markdown_extension("folder/Note.MD"));
        assert!(!has_markdown_extension(".md"));
        assert!(!has_markdown_extension("folder/.md"));
        assert!(!has_markdown_extension("Notes.md/readme"));
        assert!(!has_markdown_extension("Note.markdown"));
        assert!(!has_markdown_extension("Note"));

        for hidden in [".hidden", ".obsidian/plugins", "Projects/.draft", ".git"] {
            assert!(
                validate_folder_path(hidden).is_err(),
                "{hidden} must not be a writable vault folder"
            );
        }

        for hidden_note in [".hidden.md", ".hidden/note.md", ".obsidian/a/note.md"] {
            let path = NotePath::parse(hidden_note).expect("syntactically valid note path");
            assert!(
                validate_visible_note_path(&path).is_err(),
                "{hidden_note} must be refused for writes"
            );
        }
        let visible = NotePath::parse("Projects/Note.md").expect("visible note");
        assert!(validate_visible_note_path(&visible).is_ok());
    }

    #[test]
    fn markdown_extension_stripping_removes_one_suffix_ignoring_case() {
        assert_eq!(strip_markdown_extension("Note.md"), "Note");
        assert_eq!(strip_markdown_extension("folder/Note.MD"), "folder/Note");
        assert_eq!(strip_markdown_extension("folder/Note.Md"), "folder/Note");
        assert_eq!(strip_markdown_extension("a/b.md.md"), "a/b.md");
        assert_eq!(strip_markdown_extension("pic.png"), "pic.png");
        assert_eq!(strip_markdown_extension("folder/.md"), "folder/.md");
        assert_eq!(strip_markdown_extension("Note"), "Note");
    }

    #[test]
    fn a_rename_cannot_add_characters_that_break_links() {
        let path = NotePath::parse("notes/alpha.md").expect("path");
        for name in ["C#", "a^b", "a[b", "a]b"] {
            assert!(path.with_file_stem(name).is_err(), "{name}");
        }
        let existing = NotePath::parse("C#.md").expect("path");
        assert!(existing.with_file_stem("C# 1").is_ok());
    }
}
