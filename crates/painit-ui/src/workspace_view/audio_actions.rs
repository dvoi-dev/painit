//! Audio recorder commands.
//!
//! Recording runs in the desktop backend. Starting captures the vault and note
//! that will receive the recording; stopping saves the WAV as an attachment of
//! that note and embeds it, even after a rename or a vault switch. When that
//! fails the WAV is written under a free name in the same vault, and only a
//! recording that cannot be written at all is kept in memory. Closing the
//! window saves a running or kept recording first, and asks to retry or discard
//! when it cannot. What a crash or a forced quit cut off is saved the same way
//! at the next start.

use painit_core::paste;

use crate::backend::{AudioRecording, RecordingOwner};

use super::*;

/// A finished recording that is not in a vault yet.
#[derive(Debug)]
struct Take {
    target: RecordingOwner,
    recording: AudioRecording,
    /// It comes from an earlier session.
    recovered: bool,
}

/// The recording in progress and the ones still to be written.
#[derive(Debug, Default)]
pub(super) struct Recorder {
    pub(super) target: Option<RecordingOwner>,
    /// Recordings being stopped or written in the background.
    saving: usize,
    unsaved: Vec<Take>,
    /// Why the last recording could not be written.
    pub(super) error: String,
}

impl Recorder {
    fn targets(&mut self) -> impl Iterator<Item = &mut RecordingOwner> {
        self.target
            .iter_mut()
            .chain(self.unsaved.iter_mut().map(|take| &mut take.target))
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

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// The folders a recording may go to, best first: the attachment folder of its
/// note, then the vault root.
fn fallback_folders(target: &RecordingOwner) -> Vec<String> {
    let folder = paste::folder_for(target.folder.as_deref(), target.note.as_str());
    if folder.is_empty() {
        vec![folder]
    } else {
        vec![folder, String::new()]
    }
}

/// Writes a recording into a vault that is not the open one, and returns the
/// status to show. Blocks on the filesystem.
fn write_to_closed_vault(
    backend: &dyn UiBackend,
    target: &RecordingOwner,
    stem: &str,
    bytes: &[u8],
) -> Result<String, BackendError> {
    let write = |folder: &str| {
        let name = paste::unique_name(stem, "wav", |name| {
            backend.vault_entry_exists(&target.root, &join(folder, name))
        });
        let path = join(folder, &name);
        backend
            .write_attachment(&target.root, &path, bytes)
            .map(|()| path)
    };
    let mut folders = fallback_folders(target).into_iter();
    let first = folders.next().unwrap_or_default();
    let path = folders.fold(write(&first), |result, folder| {
        result.or_else(|_| write(&folder))
    })?;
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

/// What was closing when a recording could not be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CloseRoute {
    /// Closing the window, saving unsaved notes.
    Window,
    /// Closing the window after the user chose to discard unsaved notes.
    DiscardingNotes,
    /// Restarting into an installed update.
    Restart,
}

/// Whether a save may leave the UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    Background,
    /// The window is closing: finish before returning.
    Now,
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
        if self.audio.saving > 0 {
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
        match self.backend.start_audio_recording(&target) {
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

    fn recording_target(&self, note: NoteId) -> Option<RecordingOwner> {
        Some(RecordingOwner {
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
                if self.audio.saving == 0 {
                    self.audio.target = None;
                    self.status = "No audio recording is in progress".to_owned();
                    // Unless the recorder ended on its own.
                    self.recover_recordings(cx);
                }
                cx.notify();
                return;
            }
            for take in unsaved {
                self.save_recording(take, Write::Background, cx);
            }
            return;
        }
        if !self.ensure_recording_target() {
            self.status = "Open a vault to save the recording".to_owned();
            cx.notify();
            return;
        }
        self.audio.saving += 1;
        self.status = "Saving recording…".to_owned();
        let backend = self.backend.clone();
        let task = cx.background_spawn(async move { backend.stop_audio_recording() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.audio.saving = this.audio.saving.saturating_sub(1);
                // Taken only now: a rename while stopping has updated it.
                let target = this.audio.target.take();
                match (target, result) {
                    (Some(target), Ok(recording)) => {
                        let take = Take {
                            target,
                            recording,
                            recovered: false,
                        };
                        this.save_recording(take, Write::Background, cx);
                    }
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

    /// Picks a target for a recording this window did not start: the active
    /// note, or the attachment folder of the open vault. Returns whether there
    /// is a target.
    fn ensure_recording_target(&mut self) -> bool {
        if self.audio.target.is_none() {
            let note = self
                .attachable_note()
                .or_else(|| NoteId::new("Recording.md").ok());
            self.audio.target = note.and_then(|note| self.recording_target(note));
        }
        self.audio.target.is_some()
    }

    /// Stops and writes every recording before the window goes away. Returns
    /// `false` while one is not on disk yet, asking what to do when it cannot
    /// be written.
    pub(super) fn save_recordings_before_close(
        &mut self,
        route: CloseRoute,
        cx: &mut Context<Self>,
    ) -> bool {
        // Taken first, so a recording that fails just below is not retried at once.
        let kept = std::mem::take(&mut self.audio.unsaved);
        if self.backend.audio_recording() && self.ensure_recording_target() {
            let target = self.audio.target.take();
            match (target, self.backend.stop_audio_recording()) {
                (Some(target), Ok(recording)) => {
                    let take = Take {
                        target,
                        recording,
                        recovered: false,
                    };
                    self.save_recording(take, Write::Now, cx);
                }
                (_, Err(error)) => {
                    // Nothing was captured, so there is nothing to wait for.
                    tracing::warn!(%error, "recording failed while closing");
                }
                (None, Ok(_)) => {}
            }
        }
        for take in kept {
            self.save_recording(take, Write::Now, cx);
        }
        if self.audio.saving > 0 {
            "Still saving the recording; close again in a moment".clone_into(&mut self.status);
            cx.notify();
            return false;
        }
        if self.audio.unsaved.is_empty() {
            return true;
        }
        self.overlay = Overlay::ConfirmDiscardRecording(route);
        self.pending_focus = Some(FocusTarget::Workspace);
        cx.notify();
        false
    }

    /// Closes again. Returns whether the window was removed.
    pub(super) fn retry_close(
        &mut self,
        route: CloseRoute,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.overlay = Overlay::None;
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
        match route {
            CloseRoute::Window => {
                let may_close = self.request_close_window(cx);
                if may_close {
                    window.remove_window();
                }
                may_close
            }
            CloseRoute::DiscardingNotes => self.close_discarding_notes(window, cx),
            CloseRoute::Restart => {
                self.restart_after_update(cx);
                false
            }
        }
    }

    /// Drops the recordings that could not be written, then closes. Unsaved
    /// notes are still handled as `route` says.
    pub(super) fn discard_recording_and_close(
        &mut self,
        route: CloseRoute,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for take in std::mem::take(&mut self.audio.unsaved) {
            self.backend.forget_audio_recording(&take.recording.path);
        }
        self.retry_close(route, window, cx)
    }

    /// Saves the recordings that an earlier session did not get to save.
    pub(super) fn recover_recordings(&self, cx: &Context<Self>) {
        let backend = self.backend.clone();
        let task = cx.background_spawn(async move { backend.lost_audio_recordings() });
        cx.spawn(async move |this, cx| {
            let lost = task.await;
            let _ = this.update(cx, |this, cx| {
                for (target, recording) in lost {
                    let take = Take {
                        target,
                        recording,
                        recovered: true,
                    };
                    this.save_recording(take, Write::Background, cx);
                }
            });
        })
        .detach();
    }

    fn save_recording(&mut self, take: Take, write: Write, cx: &mut Context<Self>) {
        let stem = super::attachments::recording_stem();
        if self.session.vault_root() != Some(take.target.root.as_path()) {
            self.save_to_closed_vault(take, stem, write, cx);
            return;
        }
        let Take {
            target,
            recording: AudioRecording { bytes, .. },
            recovered,
        } = &take;
        let indexed = self
            .session
            .index()
            .is_some_and(|index| index.contains(&target.note));
        let mut note_error = None;
        let mut saved = None;
        if indexed {
            match self
                .session
                .save_attachment_bytes(&target.note, &stem, "wav", bytes)
            {
                Ok(path) => saved = Some(path),
                Err(error) => note_error = Some(error.to_string()),
            }
        }
        let with_note = saved.is_some();
        if !recovered {
            self.pending_focus = Some(self.note_focus_target());
        }
        let saved = saved.map_or_else(|| self.save_loose_recording(target, &stem, bytes), Ok);
        match saved {
            Ok(path) => {
                self.refresh_embed_sources(cx);
                self.sidebar_cache.file_tree.key = None;
                let status =
                    if with_note && self.embed_recording(&target.note, &path, !recovered, cx) {
                        format!("Recorded {path}")
                    } else if let Some(error) = note_error {
                        format!("Saved recording at {path}; not with its note: {error}")
                    } else {
                        format!("Saved recording at {path}")
                    };
                self.finish_recording(&take, status);
            }
            Err(error) => self.keep_recording(take, &error),
        }
        cx.notify();
    }

    fn save_to_closed_vault(
        &mut self,
        take: Take,
        stem: String,
        write: Write,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let work = move || {
            let result =
                write_to_closed_vault(backend.as_ref(), &take.target, &stem, &take.recording.bytes);
            (take, result)
        };
        if write == Write::Now {
            let (take, result) = work();
            self.finish_closed_vault_save(take, result, cx);
            return;
        }
        self.audio.saving += 1;
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let (take, result) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.audio.saving = this.audio.saving.saturating_sub(1);
                this.finish_closed_vault_save(take, result, cx);
            });
        })
        .detach();
    }

    fn finish_closed_vault_save(
        &mut self,
        take: Take,
        result: Result<String, BackendError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(status) => self.finish_recording(&take, status),
            Err(error) => self.keep_recording(take, &error.to_string()),
        }
        cx.notify();
    }

    /// Lets go of a recording that is in its vault now.
    fn finish_recording(&mut self, take: &Take, status: String) {
        self.backend.forget_audio_recording(&take.recording.path);
        self.status = if take.recovered {
            format!("Recovered a recording that was cut off. {status}")
        } else {
            status
        };
    }

    /// Writes a recording that cannot go with its note: into the attachment
    /// folder, else the vault root.
    fn save_loose_recording(
        &mut self,
        target: &RecordingOwner,
        stem: &str,
        bytes: &[u8],
    ) -> Result<String, String> {
        let mut last_error = String::new();
        for folder in fallback_folders(target) {
            let name = paste::unique_name(stem, "wav", |name| {
                self.vault_path_is_taken(&join(&folder, name))
            });
            let path = join(&folder, &name);
            match self.session.create_vault_file(&path, bytes) {
                Ok(()) => return Ok(path),
                Err(error) => last_error = error.to_string(),
            }
        }
        Err(last_error)
    }

    fn keep_recording(&mut self, take: Take, error: &str) {
        if take.recovered {
            // Its vault may be gone for good, so it must not hold up closing.
            self.status = format!(
                "Could not save a recovered recording: {error}. It is kept at {} and tried again \
                 at the next start",
                take.recording.path.display()
            );
            return;
        }
        self.audio.unsaved.push(take);
        error.clone_into(&mut self.audio.error);
        self.status = format!(
            "Could not save recording: {error}. It is kept; run Stop recording audio to retry"
        );
    }

    /// Embeds `path` in `note`: at the cursor if `at_cursor` and the editor
    /// shows the note, else at its end.
    fn embed_recording(
        &mut self,
        note: &NoteId,
        path: &str,
        at_cursor: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let attachment = path.to_owned();
        if at_cursor && self.insert_attachments(note, std::slice::from_ref(&attachment), cx) {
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
