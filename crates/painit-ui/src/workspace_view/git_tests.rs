//! Regression tests for the Git manager and its backend wiring.

use gpui::TestAppContext;
use painit_core::NoteId;
use painit_core::git::{FileDiff, GitChangeKind, GitCommit, GitStatus, GitStatusEntry};

use super::save_tests::setup_memory;
use super::{GitActivity, GitRepoView, Overlay, WorkspaceView};

fn commit(id: &str, summary: &str) -> GitCommit {
    GitCommit {
        id: id.to_owned(),
        summary: summary.to_owned(),
        author: "Tester".to_owned(),
        timestamp: 0,
    }
}

fn repository() -> GitStatus {
    GitStatus {
        branch: Some("main".to_owned()),
        head: Some("1111111111111111".to_owned()),
        entries: vec![GitStatusEntry {
            path: "a.md".to_owned(),
            kind: GitChangeKind::Modified,
            original_path: None,
        }],
    }
}

#[gpui::test]
fn committing_flushes_edits_and_reports_the_commit(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    memory.seed_git_status(Some(repository()));
    memory.seed_git_commit(commit("abcdef0123456789", "Update"));
    memory.seed_git_history("a.md", vec![commit("abcdef0123456789", "Update")]);
    memory.seed_git_diff(
        "a.md",
        None,
        FileDiff {
            path: "a.md".to_owned(),
            additions: 1,
            ..FileDiff::default()
        },
    );

    view.update(cx, WorkspaceView::open_git);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.git_repo, Some(GitRepoView::Repository(repository())));
        assert_eq!(view.git_activity, GitActivity::Idle);
        assert_eq!(view.git_history, vec![commit("abcdef0123456789", "Update")]);
        assert_eq!(view.git_diff.as_ref().map(|diff| diff.additions), Some(1));
    });

    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.git_message_input
            .clone()
            .update(cx, |input, cx| input.load_content("Update", cx));
        view.submit_git_commit(cx);
    });
    cx.run_until_parked();

    assert_eq!(memory.note("a.md").as_deref(), Some("typed body\n"));
    assert_eq!(memory.git_commit_messages(), vec!["Update".to_owned()]);
    view.read_with(cx, |view, cx| {
        assert_eq!(view.status, "Committed abcdef0");
        assert_eq!(view.git_message_input.read(cx).content(), "");
        assert_eq!(view.git_activity, GitActivity::Idle);
    });
}

#[gpui::test]
fn a_failed_commit_keeps_the_message_and_reports_the_error(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    memory.seed_git_status(Some(repository()));
    memory.seed_git_commit_error("nothing to commit");

    view.update(cx, WorkspaceView::open_git);
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        view.git_message_input
            .clone()
            .update(cx, |input, cx| input.load_content("Update", cx));
        view.submit_git_commit(cx);
    });
    cx.run_until_parked();

    assert_eq!(memory.git_commit_messages(), vec!["Update".to_owned()]);
    view.read_with(cx, |view, cx| {
        assert_eq!(view.status, "nothing to commit");
        assert_eq!(view.git_message_input.read(cx).content(), "Update");
        assert_eq!(view.git_activity, GitActivity::Idle);
    });
}

#[gpui::test]
fn restoring_a_version_puts_the_revision_in_the_editor(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "new\n")]);
    let old = commit("1234567890abcdef", "Old version");
    memory.seed_git_status(Some(repository()));
    memory.seed_git_history("a.md", vec![old.clone()]);
    memory.seed_git_version("a.md", &old.id, Some("old\r\n"));

    view.update(cx, WorkspaceView::open_git);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.git_history, vec![old.clone()]);
        assert_eq!(view.overlay, Overlay::Git);
    });

    view.update(cx, |view, cx| {
        view.git_history_selection = Some(0);
        view.restore_git_version(cx);
    });
    cx.run_until_parked();

    assert_eq!(
        memory.git_version_requests(),
        vec![("a.md".to_owned(), old.id.clone())]
    );
    assert_eq!(memory.note("a.md").as_deref(), Some("new\n"));
    view.read_with(cx, |view, cx| {
        // The editor reports the restored draft as unsaved after the change event.
        assert_eq!(view.status, "Unsaved changes");
        assert_eq!(view.overlay, Overlay::None);
        assert_eq!(view.editor.read(cx).content(), "old\n");
        assert_eq!(
            view.session
                .note_content(&NoteId::new("a.md").expect("note id")),
            Some("old\n")
        );
    });
}

#[gpui::test]
fn restoring_a_version_without_markdown_content_reports_it(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "new\n")]);
    let old = commit("1234567890abcdef", "Binary version");
    memory.seed_git_status(Some(repository()));
    memory.seed_git_history("a.md", vec![old.clone()]);
    memory.seed_git_version("a.md", &old.id, None);

    view.update(cx, WorkspaceView::open_git);
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        view.git_history_selection = Some(0);
        view.restore_git_version(cx);
    });
    cx.run_until_parked();

    view.read_with(cx, |view, cx| {
        assert_eq!(view.status, "That version has no Markdown content");
        assert_eq!(view.overlay, Overlay::Git);
        assert_eq!(view.editor.read(cx).content(), "new\n");
    });
}

#[gpui::test]
fn initializing_git_reports_success_and_failure(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    memory.seed_git_init(Ok(()));
    view.update(cx, WorkspaceView::init_git);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Initialized Git repository");
    });
    assert_eq!(memory.git_init_calls(), 1);

    memory.seed_git_init(Err("git is not installed"));
    view.update(cx, |view, cx| {
        view.overlay = Overlay::None;
        WorkspaceView::init_git(view, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "git is not installed");
    });
    assert_eq!(memory.git_init_calls(), 2);
}
