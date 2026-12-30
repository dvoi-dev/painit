use super::{
    DirtyFlag, PreviewParseCache, WindowLayoutState, WindowPaneState, WindowTabState,
    WorkspaceWindowState, prune_preview_cache,
};

use crate::preview::{ReadingOptions, parse_note};
use painit_core::ContentDigest;
use painit_core::{NoteId, SplitAxis, ViewMode, Workspace};

fn note(path: &str) -> NoteId {
    NoteId::new(path).expect("valid note id")
}

fn layout() -> Workspace {
    let mut workspace = Workspace::new();
    let _alpha = workspace
        .open_note(note("alpha.md"), "Alpha")
        .expect("open alpha");
    let _beta = workspace
        .open_note(note("beta.md"), "Beta")
        .expect("open beta");
    workspace
}

fn pane(workspace: &mut Workspace, dirty_alpha: DirtyFlag) -> WindowPaneState {
    let dirty_alpha = dirty_alpha == DirtyFlag::Modified;
    let alpha = workspace
        .find_tab_in_pane(workspace.focused_pane_id(), &note("alpha.md"))
        .expect("alpha tab");
    let beta = workspace
        .find_tab_in_pane(workspace.focused_pane_id(), &note("beta.md"))
        .expect("beta tab");
    let _activated = workspace.activate_tab(alpha);
    WindowPaneState {
        id: workspace.focused_pane_id(),
        tabs: vec![
            WindowTabState {
                id: alpha,
                note: note("alpha.md"),
                title: "Alpha".to_owned(),
                dirty: dirty_alpha,
                view: ViewMode::Source,
            },
            WindowTabState {
                id: beta,
                note: note("beta.md"),
                title: "Beta".to_owned(),
                dirty: false,
                view: ViewMode::Preview,
            },
        ],
        active: Some(alpha),
        active_note: Some(note("alpha.md")),
        active_title: "Alpha".to_owned(),
        active_content: Some("# Alpha\n".to_owned()),
        active_dirty: dirty_alpha,
        active_view: ViewMode::Source,
    }
}

fn state(dirty_alpha: DirtyFlag) -> (Workspace, WorkspaceWindowState) {
    let mut workspace = layout();
    let pane = pane(&mut workspace, dirty_alpha);
    let focused_pane = pane.id;
    let state = WorkspaceWindowState {
        key: 1,
        title: "Alpha".to_owned(),
        focused_pane,
        root: WindowLayoutState::Leaf(pane),
        move_targets: Vec::new(),
        closing_unsaved: Vec::new(),
    };
    (workspace, state)
}

#[test]
fn state_lists_open_notes_in_tab_order_without_duplicates() {
    let (_workspace, mut state) = state(DirtyFlag::Clean);
    state.closing_unsaved = vec![note("alpha.md")];
    assert_eq!(state.open_notes(), vec![note("alpha.md"), note("beta.md")]);
    assert_eq!(
        state.focused_tab().map(|tab| tab.title.as_str()),
        Some("Alpha")
    );
    assert!(state.pane(state.focused_pane).is_some());
    let mut other = Workspace::new();
    let missing = other
        .split(SplitAxis::Horizontal, None)
        .expect("second pane");
    assert!(state.pane(missing).is_none());
}

#[test]
fn active_dirty_transitions_update_the_status() {
    assert_eq!(
        super::status_after_state("Unsaved changes", true, false),
        "Saved"
    );
    assert_eq!(
        super::status_after_state("Ready", true, false),
        "Saved",
        "an autosave is reported as saved even after another status"
    );
    assert_eq!(
        super::status_after_state("Ready", false, true),
        "Unsaved changes"
    );
    assert_eq!(
        super::status_after_state("Unsaved changes", true, true),
        "Unsaved changes"
    );
    assert_eq!(
        super::status_after_state("Unsaved changes", false, false),
        "Ready"
    );
    assert_eq!(
        super::status_after_state("Note opened", false, false),
        "Note opened"
    );
}

#[test]
fn dirty_flags_can_be_reset_locally_after_save() {
    let (_workspace, mut state) = state(DirtyFlag::Modified);
    assert!(state.has_dirty_tabs());
    state.set_local_dirty(&note("alpha.md"), DirtyFlag::Clean);
    assert!(!state.has_dirty_tabs());
    assert!(state.focused_pane().is_some());
    let focused = state.focused_pane().expect("focused pane");
    assert!(!focused.active_dirty);
    assert!(focused.tabs.first().is_some_and(|tab| !tab.dirty));
}

#[test]
fn preview_parse_cache_is_keyed_by_pane_note_and_digest() {
    let mut workspace = layout();
    let first = workspace.focused_pane_id();
    let second = workspace
        .split(SplitAxis::Horizontal, None)
        .expect("second pane");
    let alpha = note("alpha.md");
    let beta = note("beta.md");
    let alpha_digest = ContentDigest::of(b"# Alpha\n");
    let beta_digest = ContentDigest::of(b"# Beta\n");
    let mut cache = PreviewParseCache::default();
    cache.store(
        first,
        alpha.clone(),
        alpha_digest,
        parse_note("# Alpha\n", ReadingOptions::default()),
    );
    cache.store(
        second,
        beta.clone(),
        beta_digest,
        parse_note("# Beta\n", ReadingOptions::default()),
    );
    assert!(
        cache.parsed(first, &alpha, alpha_digest).is_some(),
        "the first pane keeps its own parse"
    );
    assert!(
        cache.parsed(second, &beta, beta_digest).is_some(),
        "the second pane keeps its own parse"
    );
    assert!(
        cache.parsed(first, &beta, beta_digest).is_none(),
        "another note is a miss even with the same digest"
    );
    assert!(
        cache
            .parsed(first, &alpha, ContentDigest::of(b"# Changed\n"))
            .is_none(),
        "changed content is a miss"
    );

    let changed_digest = ContentDigest::of(b"# Changed\n");
    cache.store(
        first,
        alpha.clone(),
        changed_digest,
        parse_note("# Changed\n", ReadingOptions::default()),
    );
    assert!(cache.parsed(first, &alpha, alpha_digest).is_none());
    assert!(cache.parsed(first, &alpha, changed_digest).is_some());
    assert!(
        cache.parsed(second, &beta, beta_digest).is_some(),
        "replacing one pane's parse leaves the other pane alone"
    );
}

#[test]
fn preview_parse_cache_drops_removed_panes() {
    let mut workspace = layout();
    let first = workspace.focused_pane_id();
    let second = workspace
        .split(SplitAxis::Horizontal, None)
        .expect("second pane");
    let removed = workspace
        .split(SplitAxis::Vertical, None)
        .expect("third pane");
    let alpha = note("alpha.md");
    let digest = ContentDigest::of(b"# Alpha\n");
    let mut cache = PreviewParseCache::default();
    for pane in [first, second, removed] {
        cache.store(
            pane,
            alpha.clone(),
            digest,
            parse_note("# Alpha\n", ReadingOptions::default()),
        );
    }
    let leaf = |id| {
        WindowLayoutState::Leaf(WindowPaneState {
            id,
            tabs: Vec::new(),
            active: None,
            active_note: None,
            active_title: String::new(),
            active_content: None,
            active_dirty: false,
            active_view: ViewMode::Source,
        })
    };
    let root = WindowLayoutState::Split {
        direction: SplitAxis::Horizontal,
        ratio_basis_points: 5_000,
        first: Box::new(leaf(first)),
        second: Box::new(leaf(second)),
    };
    prune_preview_cache(&mut cache, &root);
    assert!(cache.parsed(first, &alpha, digest).is_some());
    assert!(cache.parsed(second, &alpha, digest).is_some());
    assert!(
        cache.parsed(removed, &alpha, digest).is_none(),
        "a pane missing from the layout is pruned"
    );
}
