//! Embedded crisp 24×24 SVG icon registry and GPUI [`AssetSource`].

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, SharedString, Styled as _, Svg, px};

/// Named UI chrome and callout icons embedded in the binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    /// Sidebar left toggle (`panel-left.svg`).
    PanelLeft,
    /// Collapse left sidebar (`panel-left-close.svg`).
    PanelLeftClose,
    /// Sidebar right toggle (`panel-right.svg`).
    PanelRight,
    /// Closed folder (`folder.svg`).
    Folder,
    /// Expanded folder (`folder-open.svg`).
    FolderOpen,
    /// New folder (`folder-plus.svg`).
    FolderPlus,
    /// New note (`file-plus.svg`).
    FilePlus,
    /// Note file (`file-text.svg`).
    FileText,
    /// Search magnifying glass (`search.svg`).
    Search,
    /// Quick switcher (`quick-switch.svg`).
    QuickSwitch,
    /// Command palette terminal (`terminal.svg`).
    Terminal,
    /// Knowledge graph (`graph.svg`).
    Graph,
    /// Git branch (`git-branch.svg`).
    GitBranch,
    /// Tags hash (`hash.svg`).
    Hash,
    /// Bookmark ribbon (`bookmark.svg`).
    Bookmark,
    /// Settings gear (`settings.svg`).
    Settings,
    /// Help circle (`help-circle.svg`).
    HelpCircle,
    /// Collapsed disclosure chevron (`chevron-right.svg`).
    ChevronRight,
    /// Expanded disclosure chevron (`chevron-down.svg`).
    ChevronDown,
    /// Collapse all folders (`chevrons-down-up.svg`).
    ChevronsDownUp,
    /// Expand all folders / switcher chevron (`chevrons-up-down.svg`).
    ChevronsUpDown,
    /// Add / new tab (`plus.svg`).
    Plus,
    /// Close (`x.svg`).
    X,
    /// Checked task box (`check.svg`).
    Check,
    /// Outline pane (`list.svg`).
    List,
    /// Incoming links pane (`backlink.svg`).
    Backlink,
    /// Outgoing links pane (`outgoing-link.svg`).
    Outgoing,
    /// Note properties pane (`properties.svg`).
    Properties,
    /// Date property (`calendar.svg`).
    Calendar,
    /// Plugin panels (`puzzle.svg`).
    Puzzle,
    /// Tab pin (`pin.svg`).
    Pin,
    /// Reading mode (`book-open.svg`).
    BookOpen,
    /// Editing mode (`pencil.svg`).
    Pencil,
    /// Save (`save.svg`).
    Save,
    /// Canvas attachment (`layout-grid.svg`).
    LayoutGrid,
    /// Bases attachment (`table.svg`).
    Table,
    /// Info callout (`info.svg`).
    Info,
    /// Tip callout (`sparkles.svg`).
    Sparkles,
    /// Warning callout (`alert-triangle.svg`).
    AlertTriangle,
    /// Danger / error / failure callout (`alert-circle.svg`).
    AlertCircle,
    /// Success / todo callout (`check-circle.svg`).
    CheckCircle,
    /// Auto-reveal current file (`crosshair.svg`).
    Crosshair,
    /// Quote callout (`quote.svg`).
    Quote,
    /// Link target (`link.svg`).
    Link,
    /// External link (`external-link.svg`).
    ExternalLink,
    /// Format submenu (`paintbrush.svg`).
    Paintbrush,
    /// Paragraph submenu (`pilcrow.svg`).
    Pilcrow,
    /// Insert submenu (`list-plus.svg`).
    ListPlus,
    /// Cut (`scissors.svg`).
    Scissors,
    /// Copy (`copy.svg`).
    Copy,
    /// Paste (`clipboard.svg`).
    Clipboard,
    /// Paste as plain text (`clipboard-type.svg`).
    ClipboardType,
    /// Select all (`square-dashed.svg`).
    SquareDashed,
    /// Bold formatting (`bold.svg`).
    Bold,
    /// Italic formatting (`italic.svg`).
    Italic,
    /// Strikethrough formatting (`strikethrough.svg`).
    Strikethrough,
    /// Highlight formatting (`highlighter.svg`).
    Highlighter,
    /// Inline code formatting (`code.svg`).
    Code,
    /// Math formatting (`sigma.svg`).
    Sigma,
    /// Comment formatting (`percent.svg`).
    Percent,
    /// Clear formatting (`remove-formatting.svg`).
    RemoveFormatting,
    /// Numbered list (`list-ordered.svg`).
    ListOrdered,
    /// Task list (`list-todo.svg`).
    ListTodo,
    /// Heading 1 (`heading-1.svg`).
    Heading1,
    /// Heading 2 (`heading-2.svg`).
    Heading2,
    /// Heading 3 (`heading-3.svg`).
    Heading3,
    /// Heading 4 (`heading-4.svg`).
    Heading4,
    /// Heading 5 (`heading-5.svg`).
    Heading5,
    /// Heading 6 (`heading-6.svg`).
    Heading6,
    /// Body text (`superscript.svg`).
    Superscript,
    /// Horizontal rule (`minus.svg`).
    Minus,
    /// Code block (`square-code.svg`).
    SquareCode,
    /// Move up / add row above (`arrow-up.svg`).
    ArrowUp,
    /// Move down / add row below (`arrow-down.svg`).
    ArrowDown,
    /// Move column left (`arrow-left.svg`).
    ArrowLeft,
    /// Move column right (`arrow-right.svg`).
    ArrowRight,
    /// Align column left (`align-left.svg`).
    AlignLeft,
    /// Align column center (`align-center.svg`).
    AlignCenter,
    /// Align column right (`align-right.svg`).
    AlignRight,
    /// Delete row or column (`trash-2.svg`).
    Trash2,
    /// Keychain secrets (`key.svg`).
    Key,
}

impl IconName {
    /// Every registered UI icon in canonical order.
    pub const ALL: &'static [Self] = &[
        Self::PanelLeft,
        Self::PanelLeftClose,
        Self::PanelRight,
        Self::Folder,
        Self::FolderOpen,
        Self::FolderPlus,
        Self::FilePlus,
        Self::FileText,
        Self::Search,
        Self::QuickSwitch,
        Self::Terminal,
        Self::Graph,
        Self::GitBranch,
        Self::Hash,
        Self::Bookmark,
        Self::Settings,
        Self::HelpCircle,
        Self::ChevronRight,
        Self::ChevronDown,
        Self::ChevronsDownUp,
        Self::ChevronsUpDown,
        Self::Plus,
        Self::X,
        Self::Check,
        Self::List,
        Self::Backlink,
        Self::Outgoing,
        Self::Properties,
        Self::Calendar,
        Self::Puzzle,
        Self::Pin,
        Self::BookOpen,
        Self::Pencil,
        Self::Save,
        Self::LayoutGrid,
        Self::Table,
        Self::Info,
        Self::Sparkles,
        Self::AlertTriangle,
        Self::AlertCircle,
        Self::CheckCircle,
        Self::Crosshair,
        Self::Quote,
        Self::Link,
        Self::ExternalLink,
        Self::Paintbrush,
        Self::Pilcrow,
        Self::ListPlus,
        Self::Scissors,
        Self::Copy,
        Self::Clipboard,
        Self::ClipboardType,
        Self::SquareDashed,
        Self::Bold,
        Self::Italic,
        Self::Strikethrough,
        Self::Highlighter,
        Self::Code,
        Self::Sigma,
        Self::Percent,
        Self::RemoveFormatting,
        Self::ListOrdered,
        Self::ListTodo,
        Self::Heading1,
        Self::Heading2,
        Self::Heading3,
        Self::Heading4,
        Self::Heading5,
        Self::Heading6,
        Self::Superscript,
        Self::Minus,
        Self::SquareCode,
        Self::ArrowUp,
        Self::ArrowDown,
        Self::ArrowLeft,
        Self::ArrowRight,
        Self::AlignLeft,
        Self::AlignCenter,
        Self::AlignRight,
        Self::Trash2,
        Self::Key,
    ];

    /// Asset path passed to `gpui::svg().path(...)`.
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::PanelLeft => "icons/panel-left.svg",
            Self::PanelLeftClose => "icons/panel-left-close.svg",
            Self::PanelRight => "icons/panel-right.svg",
            Self::Folder => "icons/folder.svg",
            Self::FolderOpen => "icons/folder-open.svg",
            Self::FolderPlus => "icons/folder-plus.svg",
            Self::FilePlus => "icons/file-plus.svg",
            Self::FileText => "icons/file-text.svg",
            Self::Search => "icons/search.svg",
            Self::QuickSwitch => "icons/quick-switch.svg",
            Self::Terminal => "icons/terminal.svg",
            Self::Graph => "icons/graph.svg",
            Self::GitBranch => "icons/git-branch.svg",
            Self::Hash => "icons/hash.svg",
            Self::Bookmark => "icons/bookmark.svg",
            Self::Settings => "icons/settings.svg",
            Self::HelpCircle => "icons/help-circle.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronsDownUp => "icons/chevrons-down-up.svg",
            Self::ChevronsUpDown => "icons/chevrons-up-down.svg",
            Self::Plus => "icons/plus.svg",
            Self::X => "icons/x.svg",
            Self::Check => "icons/check.svg",
            Self::List => "icons/list.svg",
            Self::Backlink => "icons/backlink.svg",
            Self::Outgoing => "icons/outgoing-link.svg",
            Self::Properties => "icons/properties.svg",
            Self::Calendar => "icons/calendar.svg",
            Self::Puzzle => "icons/puzzle.svg",
            Self::Pin => "icons/pin.svg",
            Self::BookOpen => "icons/book-open.svg",
            Self::Pencil => "icons/pencil.svg",
            Self::Save => "icons/save.svg",
            Self::LayoutGrid => "icons/layout-grid.svg",
            Self::Table => "icons/table.svg",
            Self::Info => "icons/info.svg",
            Self::Sparkles => "icons/sparkles.svg",
            Self::AlertTriangle => "icons/alert-triangle.svg",
            Self::AlertCircle => "icons/alert-circle.svg",
            Self::CheckCircle => "icons/check-circle.svg",
            Self::Crosshair => "icons/crosshair.svg",
            Self::Quote => "icons/quote.svg",
            Self::Link => "icons/link.svg",
            Self::ExternalLink => "icons/external-link.svg",
            Self::Paintbrush => "icons/paintbrush.svg",
            Self::Pilcrow => "icons/pilcrow.svg",
            Self::ListPlus => "icons/list-plus.svg",
            Self::Scissors => "icons/scissors.svg",
            Self::Copy => "icons/copy.svg",
            Self::Clipboard => "icons/clipboard.svg",
            Self::ClipboardType => "icons/clipboard-type.svg",
            Self::SquareDashed => "icons/square-dashed.svg",
            Self::Bold => "icons/bold.svg",
            Self::Italic => "icons/italic.svg",
            Self::Strikethrough => "icons/strikethrough.svg",
            Self::Highlighter => "icons/highlighter.svg",
            Self::Code => "icons/code.svg",
            Self::Sigma => "icons/sigma.svg",
            Self::Percent => "icons/percent.svg",
            Self::RemoveFormatting => "icons/remove-formatting.svg",
            Self::ListOrdered => "icons/list-ordered.svg",
            Self::ListTodo => "icons/list-todo.svg",
            Self::Heading1 => "icons/heading-1.svg",
            Self::Heading2 => "icons/heading-2.svg",
            Self::Heading3 => "icons/heading-3.svg",
            Self::Heading4 => "icons/heading-4.svg",
            Self::Heading5 => "icons/heading-5.svg",
            Self::Heading6 => "icons/heading-6.svg",
            Self::Superscript => "icons/superscript.svg",
            Self::Minus => "icons/minus.svg",
            Self::SquareCode => "icons/square-code.svg",
            Self::ArrowUp => "icons/arrow-up.svg",
            Self::ArrowDown => "icons/arrow-down.svg",
            Self::ArrowLeft => "icons/arrow-left.svg",
            Self::ArrowRight => "icons/arrow-right.svg",
            Self::AlignLeft => "icons/align-left.svg",
            Self::AlignCenter => "icons/align-center.svg",
            Self::AlignRight => "icons/align-right.svg",
            Self::Trash2 => "icons/trash-2.svg",
            Self::Key => "icons/key.svg",
        }
    }

    /// Maps a Callout Studio icon name to an embedded icon.
    ///
    /// The lookup accepts kebab-case icon names and a few common aliases so
    /// custom callout definitions work without a separate asset library.
    #[must_use]
    pub fn from_callout_icon(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        Some(match name.as_str() {
            "pencil" | "pencil-line" | "edit" | "note" => Self::Pencil,
            "file-text" | "file" | "file-code" | "note-text" | "document" => Self::FileText,
            "info" => Self::Info,
            "check-circle" | "check-circle-2" | "circle-check" | "todo" | "success" => {
                Self::CheckCircle
            }
            "sparkles" | "star" | "lightbulb" | "zap" | "tip" => Self::Sparkles,
            "help-circle" | "circle-help" | "question" => Self::HelpCircle,
            "alert-triangle" | "triangle-alert" | "warning" | "shield-alert" => Self::AlertTriangle,
            "alert-circle" | "circle-alert" | "alert-octagon" | "octagon-alert" | "x-circle"
            | "bug" | "flame" | "danger" | "failure" | "error" | "ban" => Self::AlertCircle,
            "quote" | "message-square-quote" | "message-quote" => Self::Quote,
            "link" | "link-2" => Self::Link,
            "external-link" => Self::ExternalLink,
            "hash" | "tag" => Self::Hash,
            "bookmark" | "flag" => Self::Bookmark,
            "calendar" | "calendar-days" | "clock" => Self::Calendar,
            "check" | "check-check" => Self::Check,
            "list" | "list-checks" => Self::List,
            "settings" | "cog" | "gear" => Self::Settings,
            "search" | "magnifying-glass" => Self::Search,
            "folder" | "folder-open" => Self::Folder,
            "table" | "table-2" => Self::Table,
            "layout-grid" | "grid" => Self::LayoutGrid,
            "code" | "code-2" => Self::Code,
            "square-code" => Self::SquareCode,
            "bold" => Self::Bold,
            "italic" => Self::Italic,
            "strikethrough" => Self::Strikethrough,
            "highlighter" => Self::Highlighter,
            "sigma" => Self::Sigma,
            "percent" => Self::Percent,
            "list-ordered" => Self::ListOrdered,
            "list-todo" | "list-plus" => Self::ListTodo,
            "pilcrow" | "paragraph" => Self::Pilcrow,
            "minus" => Self::Minus,
            "plus" => Self::Plus,
            "x" => Self::X,
            "pin" => Self::Pin,
            "save" => Self::Save,
            "puzzle" => Self::Puzzle,
            "terminal" => Self::Terminal,
            "graph" | "network" => Self::Graph,
            "git-branch" => Self::GitBranch,
            "backlink" => Self::Backlink,
            "outgoing-link" => Self::Outgoing,
            "properties" => Self::Properties,
            "book-open" => Self::BookOpen,
            "crosshair" => Self::Crosshair,
            "paintbrush" => Self::Paintbrush,
            "scissors" => Self::Scissors,
            "copy" => Self::Copy,
            "clipboard" => Self::Clipboard,
            "clipboard-type" => Self::ClipboardType,
            "square-dashed" => Self::SquareDashed,
            "remove-formatting" => Self::RemoveFormatting,
            "superscript" => Self::Superscript,
            "arrow-up" => Self::ArrowUp,
            "arrow-down" => Self::ArrowDown,
            "arrow-left" => Self::ArrowLeft,
            "arrow-right" => Self::ArrowRight,
            "align-left" => Self::AlignLeft,
            "align-center" => Self::AlignCenter,
            "align-right" => Self::AlignRight,
            "trash-2" | "trash" => Self::Trash2,
            _ => return None,
        })
    }

    const fn bytes(self) -> &'static [u8] {
        match self {
            Self::PanelLeft => include_bytes!("../../../assets/icons/ui/panel-left.svg"),
            Self::PanelLeftClose => include_bytes!("../../../assets/icons/ui/panel-left-close.svg"),
            Self::PanelRight => include_bytes!("../../../assets/icons/ui/panel-right.svg"),
            Self::Folder => include_bytes!("../../../assets/icons/ui/folder.svg"),
            Self::FolderOpen => include_bytes!("../../../assets/icons/ui/folder-open.svg"),
            Self::FolderPlus => include_bytes!("../../../assets/icons/ui/folder-plus.svg"),
            Self::FilePlus => include_bytes!("../../../assets/icons/ui/file-plus.svg"),
            Self::FileText => include_bytes!("../../../assets/icons/ui/file-text.svg"),
            Self::Search => include_bytes!("../../../assets/icons/ui/search.svg"),
            Self::QuickSwitch => include_bytes!("../../../assets/icons/ui/quick-switch.svg"),
            Self::Terminal => include_bytes!("../../../assets/icons/ui/terminal.svg"),
            Self::Graph => include_bytes!("../../../assets/icons/ui/graph.svg"),
            Self::GitBranch => include_bytes!("../../../assets/icons/ui/git-branch.svg"),
            Self::Hash => include_bytes!("../../../assets/icons/ui/hash.svg"),
            Self::Bookmark => include_bytes!("../../../assets/icons/ui/bookmark.svg"),
            Self::Settings => include_bytes!("../../../assets/icons/ui/settings.svg"),
            Self::HelpCircle => include_bytes!("../../../assets/icons/ui/help-circle.svg"),
            Self::ChevronRight => include_bytes!("../../../assets/icons/ui/chevron-right.svg"),
            Self::ChevronDown => include_bytes!("../../../assets/icons/ui/chevron-down.svg"),
            Self::ChevronsDownUp => include_bytes!("../../../assets/icons/ui/chevrons-down-up.svg"),
            Self::ChevronsUpDown => include_bytes!("../../../assets/icons/ui/chevrons-up-down.svg"),
            Self::Plus => include_bytes!("../../../assets/icons/ui/plus.svg"),
            Self::X => include_bytes!("../../../assets/icons/ui/x.svg"),
            Self::Check => include_bytes!("../../../assets/icons/ui/check.svg"),
            Self::List => include_bytes!("../../../assets/icons/ui/list.svg"),
            Self::Backlink => include_bytes!("../../../assets/icons/ui/backlink.svg"),
            Self::Outgoing => include_bytes!("../../../assets/icons/ui/outgoing-link.svg"),
            Self::Properties => include_bytes!("../../../assets/icons/ui/properties.svg"),
            Self::Calendar => include_bytes!("../../../assets/icons/ui/calendar.svg"),
            Self::Puzzle => include_bytes!("../../../assets/icons/ui/puzzle.svg"),
            Self::Pin => include_bytes!("../../../assets/icons/ui/pin.svg"),
            Self::BookOpen => include_bytes!("../../../assets/icons/ui/book-open.svg"),
            Self::Pencil => include_bytes!("../../../assets/icons/ui/pencil.svg"),
            Self::Save => include_bytes!("../../../assets/icons/ui/save.svg"),
            Self::LayoutGrid => include_bytes!("../../../assets/icons/ui/layout-grid.svg"),
            Self::Table => include_bytes!("../../../assets/icons/ui/table.svg"),
            Self::Info => include_bytes!("../../../assets/icons/ui/info.svg"),
            Self::Sparkles => include_bytes!("../../../assets/icons/ui/sparkles.svg"),
            Self::AlertTriangle => include_bytes!("../../../assets/icons/ui/alert-triangle.svg"),
            Self::AlertCircle => include_bytes!("../../../assets/icons/ui/alert-circle.svg"),
            Self::CheckCircle => include_bytes!("../../../assets/icons/ui/check-circle.svg"),
            Self::Crosshair => include_bytes!("../../../assets/icons/ui/crosshair.svg"),
            Self::Quote => include_bytes!("../../../assets/icons/ui/quote.svg"),
            Self::Link => include_bytes!("../../../assets/icons/ui/link.svg"),
            Self::ExternalLink => include_bytes!("../../../assets/icons/ui/external-link.svg"),
            Self::Paintbrush => include_bytes!("../../../assets/icons/ui/paintbrush.svg"),
            Self::Pilcrow => include_bytes!("../../../assets/icons/ui/pilcrow.svg"),
            Self::ListPlus => include_bytes!("../../../assets/icons/ui/list-plus.svg"),
            Self::Scissors => include_bytes!("../../../assets/icons/ui/scissors.svg"),
            Self::Copy => include_bytes!("../../../assets/icons/ui/copy.svg"),
            Self::Clipboard => include_bytes!("../../../assets/icons/ui/clipboard.svg"),
            Self::ClipboardType => include_bytes!("../../../assets/icons/ui/clipboard-type.svg"),
            Self::SquareDashed => include_bytes!("../../../assets/icons/ui/square-dashed.svg"),
            Self::Bold => include_bytes!("../../../assets/icons/ui/bold.svg"),
            Self::Italic => include_bytes!("../../../assets/icons/ui/italic.svg"),
            Self::Strikethrough => include_bytes!("../../../assets/icons/ui/strikethrough.svg"),
            Self::Highlighter => include_bytes!("../../../assets/icons/ui/highlighter.svg"),
            Self::Code => include_bytes!("../../../assets/icons/ui/code.svg"),
            Self::Sigma => include_bytes!("../../../assets/icons/ui/sigma.svg"),
            Self::Percent => include_bytes!("../../../assets/icons/ui/percent.svg"),
            Self::RemoveFormatting => {
                include_bytes!("../../../assets/icons/ui/remove-formatting.svg")
            }
            Self::ListOrdered => include_bytes!("../../../assets/icons/ui/list-ordered.svg"),
            Self::ListTodo => include_bytes!("../../../assets/icons/ui/list-todo.svg"),
            Self::Heading1 => include_bytes!("../../../assets/icons/ui/heading-1.svg"),
            Self::Heading2 => include_bytes!("../../../assets/icons/ui/heading-2.svg"),
            Self::Heading3 => include_bytes!("../../../assets/icons/ui/heading-3.svg"),
            Self::Heading4 => include_bytes!("../../../assets/icons/ui/heading-4.svg"),
            Self::Heading5 => include_bytes!("../../../assets/icons/ui/heading-5.svg"),
            Self::Heading6 => include_bytes!("../../../assets/icons/ui/heading-6.svg"),
            Self::Superscript => include_bytes!("../../../assets/icons/ui/superscript.svg"),
            Self::Minus => include_bytes!("../../../assets/icons/ui/minus.svg"),
            Self::SquareCode => include_bytes!("../../../assets/icons/ui/square-code.svg"),
            Self::ArrowUp => include_bytes!("../../../assets/icons/ui/arrow-up.svg"),
            Self::ArrowDown => include_bytes!("../../../assets/icons/ui/arrow-down.svg"),
            Self::ArrowLeft => include_bytes!("../../../assets/icons/ui/arrow-left.svg"),
            Self::ArrowRight => include_bytes!("../../../assets/icons/ui/arrow-right.svg"),
            Self::AlignLeft => include_bytes!("../../../assets/icons/ui/align-left.svg"),
            Self::AlignCenter => include_bytes!("../../../assets/icons/ui/align-center.svg"),
            Self::AlignRight => include_bytes!("../../../assets/icons/ui/align-right.svg"),
            Self::Trash2 => include_bytes!("../../../assets/icons/ui/trash-2.svg"),
            Self::Key => include_bytes!("../../../assets/icons/ui/key.svg"),
        }
    }
}

/// GPUI [`AssetSource`] serving embedded `icons/*.svg` assets.
#[derive(Debug, Clone, Copy, Default)]
pub struct IconAssets;

impl AssetSource for IconAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes = IconName::ALL
            .iter()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Borrowed(icon.bytes()));
        Ok(bytes)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let prefix = if path == "icons" { "icons/" } else { path };
        let matches = IconName::ALL
            .iter()
            .filter(|icon| prefix.is_empty() || icon.path().starts_with(prefix))
            .map(|icon| SharedString::from(icon.path()))
            .collect();
        Ok(matches)
    }
}

/// Builds a crisp fixed-size tinted [`gpui::Svg`] icon element.
#[must_use]
pub fn icon(name: IconName, size: f32, color: Hsla) -> Svg {
    gpui::svg()
        .path(name.path())
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui::AssetSource as _;

    use super::{IconAssets, IconName};

    #[test]
    fn all_icons_load_with_valid_svg_header_and_viewbox() {
        assert_eq!(IconName::ALL.len(), 80);
        let mut seen = HashSet::new();
        for &name in IconName::ALL {
            assert!(
                seen.insert(name.path()),
                "duplicate icon path {}",
                name.path()
            );
            let loaded = IconAssets
                .load(name.path())
                .expect("asset load should not fail")
                .expect("registered icon should exist");
            let text = std::str::from_utf8(&loaded).expect("SVG must be valid UTF-8");
            assert!(
                text.starts_with("<svg"),
                "{} must start with <svg",
                name.path()
            );
            assert!(
                text.contains("viewBox=\"0 0 24 24\""),
                "{} must contain 24x24 viewBox",
                name.path()
            );
            assert!(
                !text.contains('\r'),
                "{} must use LF line endings",
                name.path()
            );
        }
    }

    #[test]
    fn missing_icon_returns_none_and_list_returns_all() {
        let missing = IconAssets
            .load("icons/does-not-exist.svg")
            .expect("asset load should not fail");
        assert!(missing.is_none());

        let listed = IconAssets
            .list("icons")
            .expect("asset list should not fail");
        assert_eq!(listed.len(), IconName::ALL.len());

        let listed_all = IconAssets.list("").expect("asset list should not fail");
        assert_eq!(listed_all.len(), IconName::ALL.len());
    }
}
