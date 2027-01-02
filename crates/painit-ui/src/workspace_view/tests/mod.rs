#![allow(
    clippy::assert_is_empty,
    clippy::indexing_slicing,
    clippy::redundant_closure_for_method_calls,
    reason = "tests index fixed fixtures and assert on small collections"
)]

use std::collections::{BTreeMap, BTreeSet, HashSet};

use painit_core::{PluginId, SplitAxis, Tab, ViewMode, Workspace};

use super::editor_menu::{
    EditorMenuContext, LinkActionContext, TableContext, clamp_submenu_position,
    estimate_editor_menu_height, link_action_context,
};
use super::file_tree::{FileSortOrder, build_file_tree_rows_sorted, natural_cmp};
use super::helpers::{
    ActiveTabPin, BookmarkTarget, encode_uri_component, fuzzy_score, looks_like_date,
    obsidian_open_url, resolve_bookmark_target, resolve_open_target, safe_web_url, subpath_line,
    system_path,
};
use super::keybinding_actions::{SuggestionStep, editor_fallback_action, editor_vertical_action};

use super::{
    CoreCommand, DialogMode, ExternalKind, FileTreeCacheKey, FileTreeRow, FileTreeStep,
    FocusTarget, IndexCacheKey, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, NoteId, NotePath, OpenTarget,
    Overlay, PaletteAction, PaletteCacheKey, PaletteEntry, PaletteMode, SearchCacheKey,
    SidebarEdge, SuggestAcceptKind, VaultCacheKey, build_file_tree_rows,
    clamp_context_menu_position, clamp_sidebar_width, collect_preview_notes, core_command_for,
    external_kind, focus_target_for_view, has_markdown_extension, is_hidden_vault_path,
    overlay_focus_target, plugin_input_value_changed, plugin_panel_epoch_matches,
    prune_plugin_input_maps, rank_command_entries, resized_sidebar_width, resolve_file_selection,
    resolve_inline_folder_target, restore_workspace_node, status_statistics_labels,
    step_list_selection, workspace_node_value,
};

use super::*;

/// Opens `notes` in a workspace with the first one active in the editor.
fn workspace_with(
    cx: &mut gpui::TestAppContext,
    notes: &[(&str, &str)],
) -> (
    std::sync::Arc<crate::session::test_support::MemoryBackend>,
    gpui::Entity<super::WorkspaceView>,
) {
    use gpui::AppContext as _;

    let (memory, mut session) =
        crate::session::test_support::session_with(notes, crate::backend::VaultSettings::default());
    memory.disable_watcher();
    let (first, _) = notes.first().expect("a note");
    let first = NoteId::new(*first).expect("note id");
    let _tab = session.open_note(first).expect("open note");
    let backend: std::sync::Arc<dyn crate::backend::UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = super::WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.sync_editor(super::EditorSyncMode::ForceReloadActive, cx);
        view
    });
    (memory, view)
}

fn value_edit(note: &str, key: &str, kind: &'static str, initial: &str) -> super::PropertyEdit {
    super::PropertyEdit {
        note: NoteId::new(note).expect("note id"),
        target: super::PropertyEditTarget::Value {
            key: key.to_owned(),
            kind,
        },
        initial: initial.to_owned(),
    }
}

mod commands;
mod menus;
mod properties;
mod sidebar;
mod sidebar_background;
mod vault;
