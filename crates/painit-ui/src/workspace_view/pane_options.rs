//! Display options of the backlinks panes and how they are stored.

use super::FileSortOrder;

/// Persisted state of the right sidebar's Backlinks pane.
#[allow(
    clippy::struct_excessive_bools,
    reason = "The persisted pane state is a flat JSON-compatible view model"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct BacklinkPaneState {
    pub(super) collapse_all: bool,
    pub(super) extra_context: bool,
    pub(super) sort: FileSortOrder,
    pub(super) show_search: bool,
    pub(super) search_query: String,
    pub(super) linked_collapsed: bool,
    pub(super) unlinked_collapsed: bool,
}

impl BacklinkPaneState {
    pub(super) fn from_config(state: Option<&painit_core::settings::PaneState>) -> Self {
        let mut out = Self::default();
        let Some(state) = state else {
            return out;
        };
        if let Some(value) = state.collapse_all {
            out.collapse_all = value;
        }
        if let Some(value) = state.extra_context {
            out.extra_context = value;
        }
        if let Some(value) = state.sort_order.as_deref().and_then(FileSortOrder::parse) {
            out.sort = value;
        }
        if let Some(value) = state.show_search {
            out.show_search = value;
        }
        if let Some(value) = &state.search_query {
            out.search_query.clone_from(value);
        }
        if let Some(value) = state.backlink_collapsed {
            out.linked_collapsed = value;
        }
        if let Some(value) = state.unlinked_collapsed {
            out.unlinked_collapsed = value;
        }
        out
    }

    pub(super) fn to_config(&self) -> painit_core::settings::PaneState {
        painit_core::settings::PaneState {
            collapse_all: Some(self.collapse_all),
            extra_context: Some(self.extra_context),
            sort_order: Some(self.sort.as_str().to_owned()),
            show_search: Some(self.show_search),
            search_query: Some(self.search_query.clone()),
            backlink_collapsed: Some(self.linked_collapsed),
            unlinked_collapsed: Some(self.unlinked_collapsed),
            ..painit_core::settings::PaneState::default()
        }
    }
}

/// Persisted options of one note's in-document backlinks block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct DocBacklinkState {
    pub(super) shown: Option<bool>,
    pub(super) extra_context: bool,
    pub(super) sort: FileSortOrder,
    pub(super) linked_collapsed: bool,
    pub(super) unlinked_collapsed: bool,
}

impl DocBacklinkState {
    pub(super) fn from_config(state: Option<&painit_core::settings::PaneState>) -> Self {
        let mut out = Self::default();
        let Some(state) = state else {
            return out;
        };
        out.shown = state.shown;
        if let Some(value) = state.extra_context {
            out.extra_context = value;
        }
        if let Some(value) = state.sort_order.as_deref().and_then(FileSortOrder::parse) {
            out.sort = value;
        }
        if let Some(value) = state.backlink_collapsed {
            out.linked_collapsed = value;
        }
        if let Some(value) = state.unlinked_collapsed {
            out.unlinked_collapsed = value;
        }
        out
    }

    pub(super) fn to_config(&self) -> painit_core::settings::PaneState {
        painit_core::settings::PaneState {
            shown: self.shown,
            extra_context: Some(self.extra_context),
            sort_order: Some(self.sort.as_str().to_owned()),
            backlink_collapsed: Some(self.linked_collapsed),
            unlinked_collapsed: Some(self.unlinked_collapsed),
            ..painit_core::settings::PaneState::default()
        }
    }
}
