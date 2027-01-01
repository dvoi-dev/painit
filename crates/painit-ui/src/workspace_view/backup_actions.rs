//! `painit:backup-vault`, `painit:restore-backup`, and
//! `painit:export-vault-html`: archive the vault as a ZIP file, restore a
//! backup into a new folder, and export the whole vault as static HTML.

use std::path::Path;

use super::*;

impl WorkspaceView {
    pub(super) fn open_backup_vault_dialog(&mut self, cx: &mut Context<Self>) {
        self.open_dialog(DialogMode::BackupVault, cx);
    }

    pub(super) fn open_restore_backup_dialog(&mut self, cx: &mut Context<Self>) {
        self.open_dialog(DialogMode::RestoreBackup(None), cx);
    }

    pub(super) fn open_export_vault_html_dialog(&mut self, cx: &mut Context<Self>) {
        self.open_dialog(DialogMode::ExportVaultHtml, cx);
    }

    /// Writes the vault as a ZIP archive at `path`.
    pub(super) fn start_backup_vault(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            self.status = "No vault is open".to_owned();
            cx.notify();
            return;
        };
        let archive = PathBuf::from(path);
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        self.status = format!("Backing up vault to {}…", archive.display());
        let backend = Arc::clone(&self.backend);
        let epoch = self.session.cache_key().vault_epoch;
        let task_root = root.clone();
        let task_archive = archive.clone();
        let task =
            cx.background_spawn(async move { backend.backup_vault(&task_root, &task_archive) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch == epoch {
                    match result {
                        Ok(summary) => {
                            this.status = format!(
                                "Backed up {} to {}{}",
                                count_label(summary.files, "file", "files"),
                                archive.display(),
                                skipped_suffix(summary.skipped)
                            );
                        }
                        Err(error) => {
                            this.status = format!("Could not back up the vault: {error}");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Restores the backup at `archive` into the new or empty folder `target`.
    pub(super) fn start_restore_backup(
        &mut self,
        archive: PathBuf,
        target: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        self.status = format!("Restoring backup into {}…", target.display());
        let backend = Arc::clone(&self.backend);
        let task_archive = archive.clone();
        let task_target = target.clone();
        let task =
            cx.background_spawn(async move { backend.restore_backup(&task_archive, &task_target) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(summary) => {
                        this.status = format!(
                            "Restored {} into {}",
                            count_label(summary.files, "file", "files"),
                            target.display()
                        );
                    }
                    Err(error) => {
                        this.status = format!("Could not restore the backup: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Exports the whole vault as static HTML into `target`.
    pub(super) fn start_export_vault_html(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            self.status = "No vault is open".to_owned();
            cx.notify();
            return;
        };
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        self.status = format!("Exporting vault to {}…", target.display());
        let backend = Arc::clone(&self.backend);
        let epoch = self.session.cache_key().vault_epoch;
        let task_root = root.clone();
        let task_target = target.clone();
        let task =
            cx.background_spawn(async move { backend.export_vault_html(&task_root, &task_target) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch == epoch {
                    match result {
                        Ok(summary) => {
                            this.status = format!(
                                "Exported {} and {} to {}{}",
                                count_label(summary.pages, "page", "pages"),
                                count_label(summary.attachments, "attachment", "attachments"),
                                target.display(),
                                skipped_suffix(summary.skipped)
                            );
                        }
                        Err(error) => {
                            this.status = format!("Could not export the vault: {error}");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// Names entries an archive had to leave out, or nothing when all fit.
fn skipped_suffix(skipped: usize) -> String {
    if skipped == 0 {
        String::new()
    } else {
        format!(", skipped {}", count_label(skipped, "entry", "entries"))
    }
}

/// Default archive path for a backup: beside the vault folder, stamped with
/// the local date and time.
pub(super) fn default_backup_path(root: &Path) -> String {
    let name = vault_folder_name(root);
    let stamp = jiff::Zoned::now().strftime("%Y%m%d-%H%M%S").to_string();
    let base = format!("{name}-backup-{stamp}");
    unique_sibling(root, &base, Some("zip"))
        .display()
        .to_string()
}

/// Default folder for a static HTML export: beside the vault folder.
pub(super) fn default_export_path(root: &Path) -> String {
    let base = format!("{}-html", vault_folder_name(root));
    unique_sibling(root, &base, None).display().to_string()
}

/// Default folder for restoring `archive`: a new sibling of the archive.
pub(super) fn default_restore_target(archive: &Path) -> String {
    let stem = archive.file_stem().map_or_else(
        || "restored-vault".to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let base = format!("{stem}-restored");
    unique_sibling(archive, &base, None).display().to_string()
}

fn vault_folder_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || "vault".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn count_label(count: usize, singular: &'static str, plural: &'static str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

fn unique_sibling(reference: &Path, base: &str, extension: Option<&str>) -> PathBuf {
    let parent = reference
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let candidate = |suffix: Option<usize>| {
        let name = match (suffix, extension) {
            (Some(suffix), Some(extension)) => format!("{base}-{suffix}.{extension}"),
            (Some(suffix), None) => format!("{base}-{suffix}"),
            (None, Some(extension)) => format!("{base}.{extension}"),
            (None, None) => base.to_owned(),
        };
        parent.join(name)
    };
    let first = candidate(None);
    if !first.exists() {
        return first;
    }
    let mut suffix = 2usize;
    loop {
        let path = candidate(Some(suffix));
        if !path.exists() {
            return path;
        }
        suffix = suffix.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_backup_and_export_paths_sit_beside_the_vault() {
        let parent = tempfile::tempdir().expect("parent");
        let vault = parent.path().join("My Vault");
        std::fs::create_dir_all(&vault).expect("vault");
        let backup = default_backup_path(&vault);
        assert!(
            backup.starts_with(parent.path().to_str().expect("utf8")),
            "{backup}"
        );
        assert!(backup.contains("My Vault-backup-"), "{backup}");
        assert!(backup.ends_with(".zip"), "{backup}");
        let export = default_export_path(&vault);
        assert_eq!(
            export,
            parent.path().join("My Vault-html").display().to_string()
        );
        std::fs::create_dir_all(parent.path().join("My Vault-html")).expect("existing export");
        assert_eq!(
            default_export_path(&vault),
            parent.path().join("My Vault-html-2").display().to_string()
        );
    }

    #[test]
    fn default_restore_target_is_a_new_sibling_of_the_archive() {
        let parent = tempfile::tempdir().expect("parent");
        let archive = parent.path().join("notes-backup.zip");
        assert_eq!(
            default_restore_target(&archive),
            parent
                .path()
                .join("notes-backup-restored")
                .display()
                .to_string()
        );
        std::fs::create_dir_all(parent.path().join("notes-backup-restored")).expect("existing");
        assert_eq!(
            default_restore_target(&archive),
            parent
                .path()
                .join("notes-backup-restored-2")
                .display()
                .to_string()
        );
    }
}
