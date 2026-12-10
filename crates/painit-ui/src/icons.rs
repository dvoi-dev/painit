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
    /// Quote callout (`quote.svg`).
    Quote,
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
        Self::Quote,
    ];

    /// Asset path passed to [`gpui::svg().path(...)`].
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
            Self::Quote => "icons/quote.svg",
        }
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
            Self::Quote => include_bytes!("../../../assets/icons/ui/quote.svg"),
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
        assert_eq!(IconName::ALL.len(), 41);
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
