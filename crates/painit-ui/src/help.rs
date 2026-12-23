// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The Help card: what `app:open-help` shows, without a second window.
//!
//! Scoria opens a dedicated Help window with its mark, name and version over
//! four rows: the manual, the source, the issue tracker and the sandbox
//! vault. painit keeps the content and a renderer here so the workspace can
//! show it in a dialog, a popover, or a window of its own without this module
//! owning window lifecycle or a `Workspace` weak entity. The rows are plain
//! data; the renderer turns them into the theme's card and reports clicks to
//! the caller, which decides whether a row opens a URL or creates a sandbox.

#![allow(
    clippy::derive_partial_eq_without_eq,
    reason = "gpui's actions! derives PartialEq on the generated action structs"
)]

use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, SharedString, Styled, actions, div,
    prelude::*, px,
};

use crate::theme::{FONT_UI_SMALL, FONT_UI_SMALLER, RADIUS_L, RADIUS_M, RADIUS_S, Theme};

actions!(help, [Close]);

/// Escape closes the Help card when it has focus.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new("escape", Close, Some("Help"))]);
}

/// The project manual: painit's README, which is the closest equivalent to
/// Obsidian's help site for a repository-first project.
pub const MANUAL_URL: &str = "https://github.com/dvoi-dev/painit#readme";
/// The source repository.
pub const SOURCE_URL: &str = "https://github.com/dvoi-dev/painit";
/// The issue tracker.
pub const ISSUES_URL: &str = "https://github.com/dvoi-dev/painit/issues";
/// The handler value that asks the host to make a sandbox vault.
pub const SANDBOX_TARGET: &str = "painit:sandbox";

/// What a row's button asks the host to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpAction {
    /// Open an `http:` or `https:` URL.
    Url(&'static str),
    /// Create or open a temporary sandbox vault.
    Sandbox,
}

impl HelpAction {
    /// The string handed to the host's link handler.
    #[must_use]
    pub const fn target(self) -> &'static str {
        match self {
            Self::Url(url) => url,
            Self::Sandbox => SANDBOX_TARGET,
        }
    }
}

/// What the host should do with a Help row target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpDispatch {
    /// Open the URL in the system browser.
    OpenUrl,
    /// Show a status message because sandbox vaults do not exist yet.
    SandboxUnavailable,
    /// Ignore a target that is not a safe URL.
    Unsupported,
}

/// Decides how the Help card handler treats `target`.
#[must_use]
pub fn classify_target(target: &str) -> HelpDispatch {
    if target == SANDBOX_TARGET {
        return HelpDispatch::SandboxUnavailable;
    }
    if target.starts_with("https://") || target.starts_with("http://") {
        return HelpDispatch::OpenUrl;
    }
    HelpDispatch::Unsupported
}

/// One row of the Help card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpRow {
    /// The row's title.
    pub title: &'static str,
    /// One line explaining what the row opens.
    pub blurb: &'static str,
    /// The button's label.
    pub button: &'static str,
    /// Drawn in the accent, the one row the card singles out.
    pub primary: bool,
    /// What the button does.
    pub action: HelpAction,
}

/// The rows, in Obsidian's order: help first, the sandbox last.
pub const ROWS: &[HelpRow] = &[
    HelpRow {
        title: "Manual",
        blurb: "Read the painit manual: what the app does with a vault, and what it does not yet.",
        button: "Visit",
        primary: true,
        action: HelpAction::Url(MANUAL_URL),
    },
    HelpRow {
        title: "Source code",
        blurb: "painit is open source. Read the code, build it yourself, or send a change.",
        button: "Visit",
        primary: false,
        action: HelpAction::Url(SOURCE_URL),
    },
    HelpRow {
        title: "Report an issue",
        blurb: "Found something Obsidian does that painit does not? Say which note shows it.",
        button: "Visit",
        primary: false,
        action: HelpAction::Url(ISSUES_URL),
    },
    HelpRow {
        title: "Sandbox vault",
        blurb: "Sandbox vaults are not available yet; this row will open a temporary vault later.",
        button: "Unavailable",
        primary: false,
        action: HelpAction::Sandbox,
    },
];

/// The link handler the workspace already uses for note links, reused here
/// for help URLs and the sandbox request.
pub type HelpHandler = Rc<dyn Fn(String, &mut App)>;

/// Renders the Help card.
#[must_use]
pub fn render_help(theme: &Theme, on_action: &HelpHandler) -> AnyElement {
    let mut rows_card = div()
        .flex()
        .flex_col()
        .rounded(px(RADIUS_M))
        .bg(theme.panel_alt)
        .border_1()
        .border_color(theme.border)
        .overflow_hidden();
    for (index, row) in ROWS.iter().enumerate() {
        let handler = Rc::clone(on_action);
        let target = row.action.target().to_owned();
        let is_sandbox = matches!(row.action, HelpAction::Sandbox);
        let mut entry = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(16.0))
            .px(px(16.0))
            .py(px(14.0))
            .hover(|style| style.bg(theme.hover));
        if index > 0 {
            entry = entry.border_t_1().border_color(theme.divider);
        }
        entry = entry
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(row.title),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.muted)
                            .child(row.blurb),
                    ),
            )
            .child({
                let button = div()
                    .id(SharedString::from(format!("help-{}", row.title)))
                    .min_w(px(96.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_M))
                    .border_1()
                    .cursor_pointer()
                    .text_size(px(FONT_UI_SMALL))
                    .child(row.button)
                    .on_click(move |_event, _window, cx| handler(target.clone(), cx));
                if row.primary {
                    button
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(theme.accent)
                        .border_color(theme.accent)
                        .text_color(theme.on_primary)
                        .hover(|style| {
                            style
                                .bg(theme.accent_hover)
                                .border_color(theme.accent_hover)
                                .text_color(theme.on_primary)
                        })
                } else if is_sandbox {
                    button
                        .font_weight(FontWeight::NORMAL)
                        .bg(theme.panel)
                        .border_color(theme.divider)
                        .text_color(theme.muted)
                        .hover(|style| {
                            style
                                .bg(theme.surface_highest)
                                .border_color(theme.border)
                                .text_color(theme.foreground)
                        })
                } else {
                    button
                        .font_weight(FontWeight::MEDIUM)
                        .bg(theme.surface_highest)
                        .border_color(theme.border)
                        .text_color(theme.foreground)
                        .hover(|style| {
                            style
                                .bg(theme.secondary_container)
                                .border_color(theme.outline)
                                .text_color(theme.primary)
                        })
                }
            });
        rows_card = rows_card.child(entry);
    }
    div()
        .flex()
        .flex_col()
        .w(px(600.0))
        .rounded(px(RADIUS_L))
        .bg(theme.surface_high)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .p(px(24.0))
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .justify_between()
                .pb(px(12.0))
                .border_b_1()
                .border_color(theme.divider)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(24.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.foreground)
                                .child("painit"),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALL))
                                .text_color(theme.muted)
                                .child(SharedString::from(format!(
                                    "Version {}",
                                    env!("CARGO_PKG_VERSION")
                                ))),
                        ),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.surface_lowest)
                        .border_1()
                        .border_color(theme.border)
                        .text_size(px(FONT_UI_SMALLER))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted)
                        .child("Esc"),
                ),
        )
        .child(rows_card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        HelpAction, HelpDispatch, ISSUES_URL, MANUAL_URL, ROWS, SANDBOX_TARGET, classify_target,
    };

    #[test]
    fn the_help_card_has_the_expected_rows_and_targets() {
        assert_eq!(ROWS.len(), 4);
        let Some(first) = ROWS.first() else {
            return;
        };
        assert_eq!(first.action, HelpAction::Url(super::MANUAL_URL));
        assert!(first.primary);
        let Some(last) = ROWS.get(3) else {
            return;
        };
        assert_eq!(last.action, HelpAction::Sandbox);
        assert_eq!(last.action.target(), SANDBOX_TARGET);
        let Some(third) = ROWS.get(2) else {
            return;
        };
        assert_eq!(third.action.target(), super::ISSUES_URL);
    }

    #[test]
    fn help_targets_open_safe_urls_and_report_the_sandbox() {
        assert_eq!(classify_target(MANUAL_URL), HelpDispatch::OpenUrl);
        assert_eq!(classify_target(ISSUES_URL), HelpDispatch::OpenUrl);
        assert_eq!(classify_target("http://example.com"), HelpDispatch::OpenUrl);
        assert_eq!(
            classify_target(SANDBOX_TARGET),
            HelpDispatch::SandboxUnavailable
        );
        assert_eq!(
            classify_target("file:///etc/passwd"),
            HelpDispatch::Unsupported
        );
        assert_eq!(
            classify_target("javascript:alert(1)"),
            HelpDispatch::Unsupported
        );
    }
}
