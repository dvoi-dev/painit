//! Small states of the workspace view: overlays, dialogs, focus and renaming.

use super::{
    CommandId, CoreCommand, NoteId, NotePath, PaneId, PathBuf, Placement, PluginId, Range,
    SettingText, TabId, editor_menu,
};

/// Palette query mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaletteMode {
    Commands,
    Notes,
}

/// Where opening a note or vault file puts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenTarget {
    /// Replace the focused pane's active tab, the default for normal clicks.
    ActiveTab,
    /// Add a separate tab in the focused pane.
    NewTab,
}

/// Modal overlay currently displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Overlay {
    None,
    Welcome,
    Palette(PaletteMode),
    Settings,
    Conflict,
    Dialog(DialogMode),
    CreateLink(String),
    ConfirmUnsaved(UnsavedAction),
    FileMenu {
        note: NoteId,
        /// The tab the menu was opened from, or `None` for a file-tree row.
        tab: Option<TabId>,
        position: gpui::Point<gpui::Pixels>,
        submenu: Option<MenuSubmenu>,
    },
    SidebarMenu {
        folder: Option<String>,
        position: gpui::Point<gpui::Pixels>,
        submenu: Option<MenuSubmenu>,
    },
    EditorMenu {
        position: gpui::Point<gpui::Pixels>,
        link_target: Option<String>,
        submenu: Option<editor_menu::EditorSubmenu>,
        /// Misspelled word under the click, when spellcheck is active.
        misspelling: Option<painit_core::spellcheck::Misspelling>,
        /// Suggestions for the misspelled word.
        suggestions: Vec<String>,
    },
    PreviewMenu {
        position: gpui::Point<gpui::Pixels>,
    },
    ConfirmDelete(NoteId),
    ConfirmDeleteFolder(String),
    ConfirmReplaceAll(ReplaceAllRequest),
    Refactor(RefactorPrompt),
    /// A link from outside the app wants to change an existing note.
    ConfirmLinkEdit(crate::startup::LinkEdit),
    Recovery,
    /// Every note's local history is about to be deleted.
    ConfirmClearHistory,
    /// Closing is waiting on a recording that could not be written.
    ConfirmDiscardRecording(super::audio_actions::CloseRoute),
    Git,
    Workspaces,
    ThemeBrowser,
    Slides,
    Help,
    DebugInfo,
    TabSwitcher,
    Diagnostics,
    EncryptedFiles,
    Composer(ComposerPrompt),
    CopySearchResults,
}

/// A vault-wide replacement waiting for the user's agreement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReplaceAllRequest {
    pub(super) rule: painit_core::RefactorRule,
    pub(super) preview: crate::session::VaultEditPreview,
}

/// A vault-wide refactoring collecting its rule or waiting for agreement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RefactorPrompt {
    /// The rule's two text fields are being filled in.
    Input(RefactorInputKind),
    /// The counted changes and their diffs are shown before writing.
    Confirm {
        rule: painit_core::RefactorRule,
        preview: crate::session::VaultEditPreview,
    },
}

/// Which vault-wide refactoring the input dialog collects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RefactorInputKind {
    /// Rename or merge a tag.
    Tag,
    /// Rename or merge a frontmatter property.
    Property,
    /// Regex replace with capture groups.
    Regex,
    /// Rename the heading `from` of `note`.
    Heading { note: NoteId, from: String },
}

impl RefactorInputKind {
    /// Whether the dialog shows a second text field.
    #[must_use]
    pub(super) const fn needs_second_field(&self) -> bool {
        !matches!(self, Self::Heading { .. })
    }
}

/// Cascading submenu opened from a file or folder context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuSubmenu {
    /// Copy as a vault URL, vault path, or system path.
    CopyPath,
    /// The six file-explorer sort orders.
    SortOrder,
}

/// Interactive state of a Note Composer prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ComposerPrompt {
    /// Choosing the target note to merge into or extract into.
    Pick(ComposerPick),
    /// Confirming a merge that deletes the source note.
    ConfirmMerge {
        source: NoteId,
        target: NotePath,
        place: Placement,
    },
}

/// The note Composer destination prompt's action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ComposerPick {
    pub(super) source: NoteId,
    pub(super) kind: ComposerPickKind,
}

/// Which Composer operation is choosing a destination note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ComposerPickKind {
    Merge,
    Extract { range: Range<usize>, heading: bool },
}

/// Pending file action that required an unsaved-changes confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UnsavedAction {
    CloseTab {
        tab: TabId,
        note: NoteId,
    },
    CloseTabs {
        tabs: Vec<TabId>,
        close_pane: Option<PaneId>,
    },
    CloseWindow,
    OpenVault(PathBuf),
}

/// Input dialog purpose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DialogMode {
    NewNote,
    NewNoteIn(String),
    Move(NoteId),
    Duplicate(NoteId),
    EncryptFolder,
    SaveWorkspace,
    SettingText(SettingText),
    InstallPlugin(Option<PluginId>),
    BackupVault,
    /// Restore a backup: the archive path once chosen, then the target folder.
    RestoreBackup(Option<String>),
    ExportVaultHtml,
}

/// Surface where an inline rename editor is anchored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InlineRenameLocation {
    FileTree,
    PaneHeader,
}

/// Active inline rename target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum InlineRename {
    Note {
        note: NoteId,
        location: InlineRenameLocation,
    },
    Folder {
        path: String,
    },
}

/// Whether a rendered pane is currently the focused workspace pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaneFocusState {
    Focused,
    Unfocused,
}

/// Where keyboard focus should move after the next render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FocusTarget {
    Workspace,
    Editor,
    Welcome,
    Palette,
    Dialog,
    InlineRename,
    Search,
    VaultReplace,
    DialogSecond,
    Find,
    Replace,
    Settings,
    Conflict,
    ConfirmUnsaved,
    GitCommit,
    FileTree,
    TagList,
    BacklinkList,
    Graph,
    External,
    Slides,
    TabSwitcher,
}

/// Command Palette entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PaletteEntry {
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) action: PaletteAction,
    pub(super) ranges: Vec<Range<usize>>,
    /// The command id for command entries; `None` for notes.
    pub(super) command_id: Option<String>,
    /// Whether `command-palette.json` pins this command.
    pub(super) pinned: bool,
}

/// Action selected in the Command Palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PaletteAction {
    Core(CoreCommand),
    OpenNote(NoteId),
    /// Create the note named by an unresolved quick-switcher target.
    CreateNote(String),
    Plugin {
        plugin: PluginId,
        command: CommandId,
    },
}

/// Which property the File properties pane is editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PropertyEditTarget {
    Value { key: String, kind: &'static str },
    Key { key: String },
    New,
}

/// An open edit in the File properties pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PropertyEdit {
    /// The note the edit belongs to.
    pub(super) note: NoteId,
    pub(super) target: PropertyEditTarget,
    /// What the field held when it opened.
    pub(super) initial: String,
}
