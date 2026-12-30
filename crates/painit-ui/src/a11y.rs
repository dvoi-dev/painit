//! Shared accessibility metadata for the GPUI workspace chrome.
//!
//! The workspace is drawn with `div` elements, so a control only reaches a
//! screen reader when it has a role, a stable id and an accessible name. This
//! module keeps the names of the icon-only buttons in one place so the
//! renderers and the accessibility tests agree on them.

#![allow(
    clippy::redundant_pub_crate,
    reason = "the module is crate-private; items stay pub(crate) for clarity"
)]

use gpui::{BoxShadow, SharedString, StyleRefinement, Styled, px};

use crate::theme::Theme;

/// Accessible name for an icon-only sidebar tab button.
pub(crate) fn sidebar_tab_label(id: &str) -> &'static str {
    match id {
        "sidebar-files" => "Files",
        "sidebar-search" => "Search",
        "sidebar-tags" => "Tags",
        "sidebar-bookmarks" => "Bookmarks",
        "sidebar-calendar" => "Calendar",
        "note-pane-outline" => "Outline",
        "note-pane-backlinks" => "Backlinks",
        "note-pane-outgoing" => "Outgoing links",
        "note-pane-properties" => "Properties",
        "note-pane-all-properties" => "All properties",
        "note-pane-footnotes" => "Footnotes",
        "note-pane-local-graph" => "Local graph",
        "note-pane-plugins" => "Plugins",
        _ => "Sidebar tab",
    }
}

/// Accessible name for an activity rail button.
pub(crate) fn rail_label(id: &str) -> &'static str {
    match id {
        "rail-quick-switch" => "Quick switcher",
        "rail-palette" => "Command palette",
        "rail-search" => "Search",
        "rail-graph" => "Graph view",
        "rail-git" => "Git",
        "rail-tags" => "Tags",
        "rail-bookmarks" => "Bookmarks",
        "rail-calendar" => "Calendar",
        "rail-help" => "Help",
        "rail-settings" => "Settings",
        _ => "Activity",
    }
}

/// Accessible name for a sidebar toggle button.
pub(crate) fn sidebar_toggle_label(id: &str) -> &'static str {
    match id {
        "rail-toggle-sidebar" => "Toggle left sidebar",
        "toggle-right-sidebar" => "Toggle right sidebar",
        _ => "Toggle sidebar",
    }
}

/// Accessible name for an explorer strip button.
pub(crate) fn explorer_label(id: &str) -> &'static str {
    match id {
        "explorer-new-note" => "New note",
        "explorer-new-folder" => "New folder",
        "explorer-collapse-all" => "Collapse all folders",
        "explorer-expand-all" => "Expand all folders",
        "explorer-auto-reveal" => "Toggle auto-reveal active file",
        "outline-collapse-all" => "Collapse all headings",
        "outline-expand-all" => "Expand all headings",
        "outline-auto-scroll" => "Toggle auto-scroll to active heading",
        _ => "Explorer action",
    }
}

/// Accessible name for a tab, including its unsaved state.
pub(crate) fn tab_label(title: &str, dirty: bool) -> SharedString {
    if dirty {
        SharedString::from(format!("{title}, unsaved changes"))
    } else {
        SharedString::from(title.to_owned())
    }
}

/// The visible focus ring for keyboard-focused controls.
///
/// Applied with `.focus_visible(...)`, so pointer clicks do not leave a ring
/// behind while Tab and F6 navigation does.
#[allow(
    clippy::large_types_passed_by_value,
    reason = "Theme is Copy and callers already hold it by value in render helpers"
)]
pub(crate) fn focus_ring(theme: Theme) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    move |style| {
        style.shadow(vec![
            BoxShadow::new(px(0.0), px(0.0), theme.accent).spread_radius(px(2.0)),
        ])
    }
}
