//! Tests for vault backup, restore, and static HTML export dialogs.

use std::sync::Arc;

use super::*;
use crate::backend::VaultSettings;
use crate::session::test_support::{MemoryBackend, session_with};

fn workspace(
    cx: &mut gpui::TestAppContext,
    notes: &[(&str, &str)],
) -> (Arc<MemoryBackend>, gpui::Entity<WorkspaceView>) {
    let (memory, mut session) = session_with(notes, VaultSettings::default());
    memory.disable_watcher();
    let first = NoteId::new(notes.first().expect("a note").0).expect("note id");
    let _tab = session.open_note(first).expect("open note");
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view
    });
    (memory, view)
}

#[gpui::test]
fn backup_dialog_prefills_a_sibling_archive_and_reports_the_result(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "A\n")]);
    view.update(cx, |view, cx| {
        view.open_backup_vault_dialog(cx);
        assert_eq!(view.overlay, Overlay::Dialog(DialogMode::BackupVault));
        let initial = view.dialog_input.read(cx).content().to_owned();
        assert!(initial.contains("mock-vault-backup-"), "{initial}");
        assert!(initial.ends_with(".zip"), "{initial}");
        view.submit_dialog("/backups/vault.zip".to_owned(), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        memory.backup_calls.lock().expect("calls").as_slice(),
        [("/mock-vault".to_owned(), "/backups/vault.zip".to_owned())]
    );
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Backed up 2 files to /backups/vault.zip");
        assert_eq!(view.overlay, Overlay::None);
    });
}

#[gpui::test]
fn backup_dialog_reports_backend_failures(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "A\n")]);
    *memory.backup_result.lock().expect("result") = Some(Err("disk full".to_owned()));
    view.update(cx, |view, cx| {
        view.open_backup_vault_dialog(cx);
        view.submit_dialog("/backups/vault.zip".to_owned(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Could not back up the vault: disk full");
    });
}

#[gpui::test]
fn backup_dialog_rejects_an_empty_path(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "A\n")]);
    view.update(cx, |view, cx| {
        view.open_backup_vault_dialog(cx);
        view.submit_dialog("   ".to_owned(), cx);
        assert_eq!(view.status, "Enter a path");
        assert_eq!(view.overlay, Overlay::Dialog(DialogMode::BackupVault));
    });
    assert!(memory.backup_calls.lock().expect("calls").is_empty());
}

#[gpui::test]
fn restore_dialog_asks_for_the_archive_then_the_target_folder(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "A\n")]);
    let folder = tempfile::tempdir().expect("folder");
    let archive = folder.path().join("vault-backup.zip");
    std::fs::write(&archive, b"not read by the test backend").expect("archive");
    let archive_text = archive.display().to_string();
    let target_text = folder
        .path()
        .join("vault-backup-restored")
        .display()
        .to_string();

    view.update(cx, |view, cx| {
        view.open_restore_backup_dialog(cx);
        assert_eq!(
            view.overlay,
            Overlay::Dialog(DialogMode::RestoreBackup(None))
        );
        view.submit_dialog(folder.path().join("missing.zip").display().to_string(), cx);
        assert!(
            view.status.starts_with("Backup archive not found:"),
            "{}",
            view.status
        );
        assert_eq!(
            view.overlay,
            Overlay::Dialog(DialogMode::RestoreBackup(None))
        );

        view.submit_dialog(archive_text.clone(), cx);
        assert_eq!(
            view.overlay,
            Overlay::Dialog(DialogMode::RestoreBackup(Some(archive_text.clone())))
        );
        assert_eq!(view.dialog_input.read(cx).content(), target_text.as_str());

        view.submit_dialog(target_text.clone(), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        memory.restore_calls.lock().expect("calls").as_slice(),
        [(archive_text, target_text.clone())]
    );
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, format!("Restored 2 files into {target_text}"));
        assert_eq!(view.overlay, Overlay::None);
    });
}

#[gpui::test]
fn export_dialog_writes_the_vault_as_static_html(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "A\n")]);
    let folder = tempfile::tempdir().expect("folder");
    let target = folder.path().join("vault-html").display().to_string();
    view.update(cx, |view, cx| {
        view.open_export_vault_html_dialog(cx);
        assert_eq!(view.overlay, Overlay::Dialog(DialogMode::ExportVaultHtml));
        view.submit_dialog(target.clone(), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        memory.export_calls.lock().expect("calls").as_slice(),
        [("/mock-vault".to_owned(), target.clone())]
    );
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.status,
            format!("Exported 3 pages and 1 attachment to {target}")
        );
        assert_eq!(view.overlay, Overlay::None);
    });
}
