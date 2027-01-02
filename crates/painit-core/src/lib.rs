//! Pure domain types, errors, and service ports for `painit`.
//!
//! This crate stays free of GUI, OS-GUI, WebAssembly runtime, and filesystem
//! dependencies so the domain can be tested headlessly. Platform adapters
//! implement the traits in [`ports`], while the UI consumes the state models in
//! [`workspace`], [`index`], and [`markdown`].

pub mod attachments;
pub mod backup;
pub mod bases;
pub mod callouts;
pub mod canvas;
pub mod commands;
pub mod composer;
pub mod conflict;
pub mod diagnostics;
pub mod error;
pub mod frontmatter;
pub mod git;
pub mod graph;
pub mod index;
pub mod index_cache;
pub mod keychain;
pub mod lint;
pub mod markdown;
pub mod note;
pub mod outline;
pub mod paste;
pub mod pdf_annotations;
pub mod pdf_export;
pub mod periodic;
pub mod plugin_contract;
pub mod ports;
pub mod refactor;
pub mod search;
pub mod settings;
pub mod slash;
pub mod snippet;
pub mod spellcheck;
pub mod suggest;
pub mod templates;
pub mod text;
pub mod update_notes;
pub mod vault;
pub mod vault_export;
pub mod window_state;
pub mod workspace;

pub use backup::{
    BACKUP_EXTENSION, BackupError, BackupSummary, RestoreSummary, ZipEntry, ZipReader, ZipWriter,
};
pub use callouts::{
    CalloutColors, CalloutConfig, CalloutDefinition, CalloutError, CalloutFormat, CalloutFormats,
    CalloutImport, CalloutMarker, CalloutPalette, CalloutRegistry, CalloutUsage, callout_types_in,
    convert_callouts_to_plain, import_callouts, is_builtin_callout, is_valid_callout_type,
    parse_marker, replace_callout_type, scan_callouts,
};
pub use conflict::{
    ConflictTracker, LinkReplacement, NoteUpdate, RenamePlan, canvas_update_for_folder_move,
    canvas_update_for_rename, notes_linking_into, notes_linking_to,
    plan_folder_move, plan_link_redirect, plan_rename,
};
pub use diagnostics::{
    DiagnosticKind, VaultDiagnostic, VaultHealth, diagnose_vault, diagnose_vault_with_attachments,
};
pub use error::{
    ConflictError, IndexCacheError, IndexError, ParseError, PluginContractError, VaultError,
    WorkspaceError,
};
pub use frontmatter::{Frontmatter, MetadataValue, SplitDocument, parse_yaml, split_document};
pub use git::{
    DiffHunk, DiffLine, DiffLineKind, FileDiff, GitChangeKind, GitCommit, GitStatus,
    GitStatusEntry, diff_text, parse_unified_diff, short_commit_id,
};
pub use index::{
    Backlink, CaseSensitivity, IndexedNote, MatchField, NoteSummary, SearchHit, SearchQuery,
    VaultIndex,
};
pub use index_cache::{
    CacheLoadStats, CachedNote, FileFingerprint, IndexCacheSnapshot, ReconciledVault, ScannedNote,
    decode_snapshot, encode_snapshot, reconcile_notes, reconcile_notes_par,
};
pub use keychain::{
    Keychain, KeychainError, MAX_SECRET_NAME_CHARS, MAX_SECRET_VALUE_BYTES, SecretEntry,
    validate_name, validate_value,
};
pub use lint::{FormatOptions, FormatResult, LintIssue, LintRule, format_markdown, lint_markdown};
pub use markdown::{
    Document, Heading, HeadingLevel, InlineTagSpan, ParseWarning, Tag, TagSource, WarningKind,
    WikiLink, inline_tag_spans,
};
pub use note::{
    ContentDigest, Note, NoteContent, NoteId, NotePath, VaultId, has_markdown_extension,
    is_hidden_vault_path, is_valid_file_name, strip_markdown_extension, validate_file_name,
    validate_folder_path, validate_visible_note_path,
};
pub use outline::{SectionMove, SectionPlacement, move_section};
pub use pdf_annotations::{
    ANNOTATIONS_SUFFIX, ANNOTATIONS_VERSION, MAX_ANNOTATIONS_BYTES, PdfAnnotation, PdfAnnotations,
    PdfSelection, annotations_path,
};
pub use pdf_export::{PdfExport, export_note_pdf, export_note_pdf_with_report};
pub use plugin_contract::{
    ButtonState, Capability, CapabilityGrant, CapabilitySet, CommandId, CommandRegistration,
    CommandRegistry, DeclarativeUiNode, LifecycleEvent, LifecyclePayload, ListStyle,
    MarkdownTransformHook, PLUGIN_API_VERSION, PluginId, PluginManifest, StackDirection, TextRole,
    UiEvent, UiPanel,
};
pub use ports::{
    NoteFileMetadata, PathError, PlatformPaths, ResyncRequirement, VaultChange, VaultChangeBatch,
    VaultChangeSource, VaultScanner, VaultStorage,
};
pub use refactor::{HeadingRename, RefactorError, RefactorRule};
pub use search::{
    FullTextQuery, FuzzyMatch, MAX_SNIPPET_LINES, MAX_SWITCH_RESULTS, MatchLine, PropertyCompare,
    SearchDocument, SearchError, SearchExpr, SearchField, SearchIndex, SearchResult, SearchScope,
    SwitcherCandidate, SwitcherItem, SwitcherKind, explain_search, find_literal, fuzzy_match,
    fuzzy_match_path, match_lines, parse_search, rank_switcher, replace_literal,
    search_query_error, simple_search, switcher_create_target,
};
pub use settings::{
    AppConfig, AppearanceConfig, BackgroundStyle, Bookmark, Bookmarks, Canvas, ConfigError,
    CorePlugin, CorePlugins, DEFAULT_CONFIG_DIR, Edge, EndStyle, Hotkey, Hotkeys, Node, NodeType,
    OBSIDIAN_CONFIG_DIR, Side, config_dir_name,
};
pub use spellcheck::{
    DictionaryFiles, DictionaryInfo, Misspelling, SpellChecker, SpellcheckError, Word,
    dictionary_name, markdown_skip_ranges, misspellings, words,
};
pub use vault::Vault;
pub use vault_export::{
    VaultExportInput, VaultExportNote, VaultExportPage, VaultExportSummary, html_path_for_note,
    relative_href,
};
pub use window_state::{FloatingWindowState, VaultWindowState, WindowGeometry};
pub use workspace::{
    CursorPosition, DirtyState, EditHistory, Pane, PaneId, PaneNode, SplitAxis, SplitContainer,
    Tab, TabDirection, TabId, ViewMode, Workspace,
};

/// Human-readable application name shared by every crate.
pub const APP_NAME: &str = "painit";

/// Static application metadata shared by every `painit` crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppMetadata {
    name: &'static str,
    version: &'static str,
}

impl AppMetadata {
    /// Creates metadata from a static name and semantic version string.
    #[must_use]
    pub const fn new(name: &'static str, version: &'static str) -> Self {
        Self { name, version }
    }

    /// Returns the metadata for the crate currently being compiled.
    #[must_use]
    pub const fn current() -> Self {
        Self::new(APP_NAME, env!("CARGO_PKG_VERSION"))
    }

    /// Returns the application name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Returns the application version.
    #[must_use]
    pub const fn version(&self) -> &'static str {
        self.version
    }
}

impl Default for AppMetadata {
    fn default() -> Self {
        Self::current()
    }
}

#[cfg(test)]
mod tests {
    use super::{APP_NAME, AppMetadata};

    #[test]
    fn app_metadata_exposes_name_and_version() {
        let metadata = AppMetadata::current();

        assert_eq!(metadata.name(), APP_NAME);
        assert_eq!(metadata.version(), env!("CARGO_PKG_VERSION"));
    }
}
