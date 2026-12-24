//! Audio recorder commands.
//!
//! Recording runs in the desktop backend. Starting captures the vault and note
//! that will receive the recording; stopping saves the WAV as an attachment of
//! that note and embeds it, even after a rename or a vault switch. A recording
//! that cannot be written is kept in memory until a later stop saves it.

use painit_core::paste;

use super::*;

/// Where a recording belongs, fixed when it starts.
#[derive(Debug, Clone)]
pub(super) struct RecordingTarget {
    root: PathBuf,
    note: NoteId,
    /// The attachment folder setting of the recording's vault.
    folder: Option<String>,
}

/// The recording in progress and the ones still to be written.
#[derive(Debug, Default)]
pub(super) struct Recorder {
    pub(super) target: Option<RecordingTarget>,
    saving: bool,
    unsaved: Vec<(RecordingTarget, Vec<u8>)>,
}

impl Recorder {
    fn targets(&mut self) -> impl Iterator<Item = &mut RecordingTarget> {
        self.target
            .iter_mut()
            .chain(self.unsaved.iter_mut().map(|(target, _)| target))
    }

    /// Follows a renamed or moved note.
    pub(super) fn rename(&mut self, from: &NoteId, to: &NoteId) {
        for target in self.targets().filter(|target| target.note == *from) {
            target.note = to.clone();
        }
    }

    /// Follows a renamed or moved folder; prefixes end with `/`.
    pub(super) fn rename_folder(&mut self, from_prefix: &str, to_prefix: &str) {
        for target in self.targets() {
            if let Some(next) = remap_folder_note_id(&target.note, from_prefix, to_prefix) {
                target.note = next;
            }
        }
    }
}

/// Appends an embed of `path` on a line of its own.
fn with_embed(content: &str, embed: &str) -> String {
    let newline = if content.is_empty() || content.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{content}{newline}{embed}\n")
}

/// Writes a recording into a vault that is not the open one, and returns the
/// status to show. Blocks on the filesystem.
fn write_to_closed_vault(
    backend: &dyn UiBackend,
    target: &RecordingTarget,
    stem: &str,
    bytes: &[u8],
) -> Result<String, BackendError> {
    let folder = paste::folder_for(target.folder.as_deref(), target.note.as_str());
    let join = |name: &str| {
        if folder.is_empty() {
            name.to_owned()
        } else {
            format!("{folder}/{name}")
        }
    };
    let name = paste::unique_name(stem, "wav", |name| {
        backend.vault_entry_exists(&target.root, &join(name))
    });
    let path = join(&name);
    backend.write_attachment(&target.root, &path, bytes)?;
    let embedded = NotePath::parse(target.note.as_str()).ok().and_then(|note| {
        let content = backend.read_note(&target.root, &note).ok()?;
        let next = with_embed(content.as_str(), &format!("![[{path}]]"));
        backend
            .write_note(&target.root, &note, &painit_core::NoteContent::new(next))
            .ok()
    });
    let vault = target.root.display();
    Ok(if embedded.is_some() {
        format!("Recorded {path} in {vault}")
    } else {
        format!("Saved recording at {path} in {vault}")
    })
}

impl WorkspaceView {
    /// Stops and removes the audio cards whose key matches `remove`.
    pub(super) fn release_audio_players(
        &mut self,
        remove: impl Fn(&(NoteId, String)) -> bool,
        cx: &mut Context<Self>,
    ) {
        let released: Vec<_> = {
            let mut players = self.audio_players.borrow_mut();
            let mut released = Vec::new();
            players.retain(|key, view| {
                if remove(key) {
                    released.push(view.clone());
                    false
                } else {
                    true
                }
            });
            released
        };
        for player in released {
            player.update(cx, |view, _| view.release());
        }
    }

    /// Starts recording audio for the active Markdown note.
    pub(super) fn start_audio_recording(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.backend.audio_recording() {
            self.status = "Already recording audio".to_owned();
            cx.notify();
            return;
        }
        if self.audio.saving {
            self.status = "Still saving the last recording".to_owned();
            cx.notify();
            return;
        }
        let Some(target) = self
            .attachable_note()
            .and_then(|note| self.recording_target(note))
        else {
            self.status = "Open a Markdown note to record audio into".to_owned();
            cx.notify();
            return;
        };
        match self.backend.start_audio_recording() {
            Ok(()) => {
                self.audio.target = Some(target);
                self.status = "Recording audio; run Audio recorder: Stop recording audio to finish"
                    .to_owned();
            }
            Err(error) => {
                self.audio.target = None;
                self.status = error.to_string();
            }
        }
        cx.notify();
    }

    fn recording_target(&self, note: NoteId) -> Option<RecordingTarget> {
        Some(RecordingTarget {
            root: self.session.vault_root()?.to_path_buf(),
            folder: self
                .session
                .vault_settings()
                .and_then(|settings| settings.app.attachment_folder_path.clone()),
            note,
        })
    }

    /// Stops the running recording and embeds it in the note it started from,
    /// or retries the recordings that could not be written.
    pub(super) fn stop_audio_recording(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if !self.backend.audio_recording() {
            let unsaved = std::mem::take(&mut self.audio.unsaved);
            if unsaved.is_empty() {
                if !self.audio.saving {
                    self.audio.target = None;
                    self.status = "No audio recording is in progress".to_owned();
                }
                cx.notify();
                return;
            }
            for (target, bytes) in unsaved {
                self.save_recording(target, bytes, cx);
            }
            return;
        }
        // A recording this window did not start goes to the active note, or to
        // the attachment folder of the open vault.
        if self.audio.target.is_none() {
            let note = self
                .attachable_note()
                .or_else(|| NoteId::new("Recording.md").ok());
            self.audio.target = note.and_then(|note| self.recording_target(note));
        }
        if self.audio.target.is_none() {
            self.status = "Open a vault to save the recording".to_owned();
            cx.notify();
            return;
        }
        self.audio.saving = true;
        self.status = "Saving recording…".to_owned();
        let backend = self.backend.clone();
        let task = cx.background_spawn(async move { backend.stop_audio_recording() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.audio.saving = false;
                // Taken only now: a rename while stopping has updated it.
                let target = this.audio.target.take();
                match (target, result) {
                    (Some(target), Ok(bytes)) => this.save_recording(target, bytes, cx),
                    (_, Err(error)) => {
                        this.status = format!("Recording failed: {error}");
                        cx.notify();
                    }
                    (None, Ok(_)) => {}
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn save_recording(&mut self, target: RecordingTarget, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let stem = super::attachments::recording_stem();
        if self.session.vault_root() != Some(target.root.as_path()) {
            let backend = self.backend.clone();
            let task = cx.background_spawn(async move {
                let result = write_to_closed_vault(backend.as_ref(), &target, &stem, &bytes);
                result.map_err(|error| (error, target, bytes))
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    match result {
                        Ok(status) => this.status = status,
                        Err((error, target, bytes)) => {
                            this.keep_recording(target, bytes, &error.to_string());
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let indexed = self
            .session
            .index()
            .is_some_and(|index| index.contains(&target.note));
        let saved = if indexed {
            self.session
                .save_attachment_bytes(&target.note, &stem, "wav", &bytes)
                .map_err(|error| error.to_string())
        } else {
            self.save_orphaned_recording(&target, &stem, &bytes)
        };
        match saved {
            Ok(path) => {
                self.refresh_embed_sources(cx);
                self.sidebar_cache.file_tree.key = None;
                self.status = if indexed && self.embed_recording(&target.note, &path, cx) {
                    format!("Recorded {path}")
                } else {
                    format!("Saved recording at {path}")
                };
            }
            Err(error) => self.keep_recording(target, bytes, &error),
        }
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    /// Writes a recording whose note no longer exists.
    fn save_orphaned_recording(
        &mut self,
        target: &RecordingTarget,
        stem: &str,
        bytes: &[u8],
    ) -> Result<String, String> {
        let folder = paste::folder_for(target.folder.as_deref(), target.note.as_str());
        let prefix = if folder.is_empty() {
            folder
        } else {
            format!("{folder}/")
        };
        let name = paste::unique_name(stem, "wav", |name| {
            self.vault_path_is_taken(&format!("{prefix}{name}"))
        });
        let path = format!("{prefix}{name}");
        self.session
            .create_vault_file(&path, bytes)
            .map_err(|error| error.to_string())?;
        Ok(path)
    }

    fn keep_recording(&mut self, target: RecordingTarget, bytes: Vec<u8>, error: &str) {
        self.audio.unsaved.push((target, bytes));
        self.status = format!(
            "Could not save recording: {error}. It is kept; run Stop recording audio to retry"
        );
    }

    /// Embeds `path` in `note`: at the cursor when the editor shows it, else at
    /// the end of the note.
    fn embed_recording(&mut self, note: &NoteId, path: &str, cx: &mut Context<Self>) -> bool {
        let attachment = path.to_owned();
        if self.insert_attachments(note, std::slice::from_ref(&attachment), cx) {
            return true;
        }
        self.session.ensure_draft(note);
        let Some(content) = self.session.note_content(note) else {
            return false;
        };
        let next = with_embed(content, &self.session.attachment_embed(note, path));
        let _modified = self.session.set_note_content(note, next);
        let saved = self.save_note_draft(note, super::autosave::SaveTrigger::Requested, cx);
        self.sync_workspace_windows_from_session(cx);
        saved
    }
}
