//! Audio recorder commands.
//!
//! Recording runs in the desktop backend. Starting captures the note that will
//! receive the recording; stopping saves the WAV as an attachment of that note
//! and inserts an audio embed at the cursor.

use super::*;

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
        let Some(note) = self.attachable_note() else {
            self.status = "Open a Markdown note to record audio into".to_owned();
            cx.notify();
            return;
        };
        match self.backend.start_audio_recording() {
            Ok(()) => {
                self.audio_recording_note = Some(note);
                self.status = "Recording audio; run Audio recorder: Stop recording audio to finish"
                    .to_owned();
            }
            Err(error) => {
                self.audio_recording_note = None;
                self.status = error.to_string();
            }
        }
        cx.notify();
    }

    /// Stops the running recording and embeds it in the note it started from.
    pub(super) fn stop_audio_recording(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if !self.backend.audio_recording() {
            self.audio_recording_note = None;
            self.status = "No audio recording is in progress".to_owned();
            cx.notify();
            return;
        }
        let note = self
            .audio_recording_note
            .clone()
            .or_else(|| self.attachable_note());
        self.audio_recording_note = None;
        let Some(note) = note else {
            let backend = self.backend.clone();
            let task = cx.background_spawn(async move { backend.stop_audio_recording() });
            cx.spawn(async move |this, cx| {
                let _discarded = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.status = "Recording discarded: no note is open".to_owned();
                    cx.notify();
                });
            })
            .detach();
            self.status = "Stopping recording".to_owned();
            cx.notify();
            return;
        };
        self.status = "Saving recording…".to_owned();
        let backend = self.backend.clone();
        let task = cx.background_spawn(async move { backend.stop_audio_recording() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_audio_recording(&note, result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_audio_recording(
        &mut self,
        note: &NoteId,
        result: Result<Vec<u8>, BackendError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(bytes) => {
                let stem = super::attachments::recording_stem();
                match self
                    .session
                    .save_attachment_bytes(note, &stem, "wav", &bytes)
                {
                    Ok(path) => {
                        self.refresh_embed_sources(cx);
                        let inserted =
                            self.insert_attachments(note, std::slice::from_ref(&path), cx);
                        self.status = if inserted {
                            format!("Recorded {path}")
                        } else {
                            format!("Saved recording at {path}")
                        };
                    }
                    Err(error) => self.status = format!("Could not save recording: {error}"),
                }
            }
            Err(error) => self.status = format!("Recording failed: {error}"),
        }
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }
}
