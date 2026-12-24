//! Keeps external file views and their bookkeeping in step with folder
//! renames and deletes.

use super::*;
use crate::bases_view::{BasesEvent, BasesView};
use crate::canvas_view::{CanvasEvent, CanvasView};

pub(super) fn subscribe_canvas(
    cx: &mut Context<WorkspaceView>,
    entity: &Entity<CanvasView>,
    note: NoteId,
    tab: TabId,
) -> Subscription {
    let event_note = note;
    cx.subscribe(
        entity,
        move |this: &mut WorkspaceView,
              _entity,
              event: &CanvasEvent,
              cx: &mut Context<WorkspaceView>| match event {
            CanvasEvent::Dirty(dirty) => {
                let change = TabDirty::from(*dirty);
                this.set_note_tabs_dirty(&event_note, change);
                this.track_external_dirty(&event_note, change);
                if change.is_dirty() {
                    this.schedule_autosave(cx);
                }
                cx.notify();
            }
            CanvasEvent::RequestSave => {
                let _saved = this.save_external(&event_note, cx);
            }
            CanvasEvent::Close => {
                this.close_tab(tab, &event_note, cx);
            }
        },
    )
}

pub(super) fn subscribe_bases(
    cx: &mut Context<WorkspaceView>,
    entity: &Entity<BasesView>,
    note: NoteId,
    tab: TabId,
) -> Subscription {
    let event_note = note;
    cx.subscribe(
        entity,
        move |this: &mut WorkspaceView,
              _entity,
              event: &BasesEvent,
              cx: &mut Context<WorkspaceView>| match event {
            BasesEvent::Dirty(dirty) => {
                let change = TabDirty::from(*dirty);
                this.set_note_tabs_dirty(&event_note, change);
                this.track_external_dirty(&event_note, change);
                if change.is_dirty() {
                    this.schedule_autosave(cx);
                }
                cx.notify();
            }
            BasesEvent::RequestSave => {
                let _saved = this.save_external(&event_note, cx);
            }
            BasesEvent::Close => {
                this.close_tab(tab, &event_note, cx);
            }
        },
    )
}

impl WorkspaceView {
    /// Follows a folder rename in external views, their subscriptions, and
    /// cached embed state.
    pub(super) fn remap_external_folder(
        &mut self,
        from_prefix: &str,
        to_prefix: &str,
        cx: &mut Context<Self>,
    ) {
        let root = self.session.vault_root().map(std::path::Path::to_path_buf);
        let remap_path = |path: &str| {
            path.strip_prefix(from_prefix)
                .map_or_else(|| path.to_owned(), |rest| format!("{to_prefix}{rest}"))
        };

        let canvas_views = std::mem::take(&mut self.canvas_views);
        for (old, entity) in canvas_views {
            let Some(next) = remap_folder_note_id(&old, from_prefix, to_prefix) else {
                self.canvas_views.insert(old, entity);
                continue;
            };
            if let Some(root) = root.as_deref() {
                let path = root.join(next.as_str());
                entity.update(cx, |view, cx| view.set_path(path, cx));
            }
            if let Some(subscription) = self.external_subscriptions.remove(&old) {
                let tab = subscription.tab;
                let resubscribed = subscribe_canvas(cx, &entity, next.clone(), tab);
                self.external_subscriptions.insert(
                    next.clone(),
                    ExternalSubscription {
                        tab,
                        _subscription: resubscribed,
                    },
                );
            }
            self.canvas_views.insert(next, entity);
        }

        let bases_views = std::mem::take(&mut self.bases_views);
        for (old, entity) in bases_views {
            let Some(next) = remap_folder_note_id(&old, from_prefix, to_prefix) else {
                self.bases_views.insert(old, entity);
                continue;
            };
            if let Some(root) = root.as_deref() {
                let path = root.join(next.as_str());
                entity.update(cx, |view, cx| view.set_path(path, cx));
            }
            if let Some(subscription) = self.external_subscriptions.remove(&old) {
                let tab = subscription.tab;
                let resubscribed = subscribe_bases(cx, &entity, next.clone(), tab);
                self.external_subscriptions.insert(
                    next.clone(),
                    ExternalSubscription {
                        tab,
                        _subscription: resubscribed,
                    },
                );
            }
            self.bases_views.insert(next, entity);
        }

        let pdf_views = std::mem::take(&mut self.pdf_views);
        for (old, entity) in pdf_views {
            let Some(next) = remap_folder_note_id(&old, from_prefix, to_prefix) else {
                self.pdf_views.insert(old, entity);
                continue;
            };
            if let Some(root) = root.as_deref() {
                let path = root.join(next.as_str());
                entity.update(cx, |view, cx| view.set_path(path, cx));
            }
            self.pdf_views.insert(next, entity);
        }

        self.dirty_externals = std::mem::take(&mut self.dirty_externals)
            .into_iter()
            .map(|note| remap_folder_note_id(&note, from_prefix, to_prefix).unwrap_or(note))
            .collect();

        let embeds: Vec<_> = self.base_embeds.borrow_mut().drain().collect();
        let mut remapped_embeds = Vec::with_capacity(embeds.len());
        for ((owner, target), entity) in embeds {
            let owner = remap_folder_note_id(&owner, from_prefix, to_prefix).unwrap_or(owner);
            let next_target = target
                .strip_prefix(from_prefix)
                .map(|rest| format!("{to_prefix}{rest}"));
            if let Some(next) = next_target.as_deref()
                && let Some(root) = root.as_deref()
            {
                let path = root.join(next);
                entity.update(cx, |view, cx| view.set_path(path, cx));
            }
            let target = next_target.unwrap_or(target);
            remapped_embeds.push(((owner, target), entity));
        }
        self.base_embeds.borrow_mut().extend(remapped_embeds);

        let players: Vec<_> = self.audio_players.borrow_mut().drain().collect();
        let mut kept_players = Vec::with_capacity(players.len());
        for ((owner, target), entity) in players {
            let owner = remap_folder_note_id(&owner, from_prefix, to_prefix).unwrap_or(owner);
            if target.strip_prefix(from_prefix).is_some() {
                entity.update(cx, |view, _| view.release());
                continue;
            }
            kept_players.push(((owner, target), entity));
        }
        self.audio_players.borrow_mut().extend(kept_players);

        remap_option(&mut self.revealed_active_note, from_prefix, to_prefix);
        remap_option(&mut self.pending_file_tree_scroll, from_prefix, to_prefix);
        remap_option(&mut self.audio_recording_note, from_prefix, to_prefix);
        remap_option(&mut self.recovery_note, from_prefix, to_prefix);
        remap_option(&mut self.git_note, from_prefix, to_prefix);
        if let Some(document) = self.pane_document.as_mut()
            && let Some(next) = remap_folder_note_id(&document.note, from_prefix, to_prefix)
        {
            document.note = next;
        }
        self.pending_popouts = std::mem::take(&mut self.pending_popouts)
            .into_iter()
            .map(|(note, epoch)| {
                (
                    remap_folder_note_id(&note, from_prefix, to_prefix).unwrap_or(note),
                    epoch,
                )
            })
            .collect();
        for conflict in &mut self.pending_conflicts {
            if let Some(next) = remap_folder_note_id(&conflict.note, from_prefix, to_prefix) {
                conflict.note = next;
            }
            conflict.path = remap_path(&conflict.path);
        }
    }

    /// Drops external views, subscriptions, and cached embeds whose file was
    /// inside a deleted folder.
    pub(super) fn close_external_folder(&mut self, prefix: &str, cx: &mut Context<Self>) {
        self.canvas_views
            .retain(|note, _| !note.as_str().starts_with(prefix));
        self.bases_views
            .retain(|note, _| !note.as_str().starts_with(prefix));
        self.pdf_views
            .retain(|note, _| !note.as_str().starts_with(prefix));
        self.external_subscriptions
            .retain(|note, _| !note.as_str().starts_with(prefix));
        self.dirty_externals
            .retain(|note| !note.as_str().starts_with(prefix));
        self.base_embeds.borrow_mut().retain(|(owner, target), _| {
            !owner.as_str().starts_with(prefix) && !target.starts_with(prefix)
        });
        self.release_audio_players(
            |(owner, target)| owner.as_str().starts_with(prefix) || target.starts_with(prefix),
            cx,
        );
        clear_option(&mut self.revealed_active_note, prefix);
        clear_option(&mut self.pending_file_tree_scroll, prefix);
        clear_option(&mut self.audio_recording_note, prefix);
        clear_option(&mut self.recovery_note, prefix);
        clear_option(&mut self.git_note, prefix);
        if self
            .pane_document
            .as_ref()
            .is_some_and(|document| document.note.as_str().starts_with(prefix))
        {
            self.pane_document = None;
        }
        self.pending_popouts
            .retain(|note, _| !note.as_str().starts_with(prefix));
        self.pending_conflicts
            .retain(|conflict| !conflict.note.as_str().starts_with(prefix));
    }
}

fn remap_option(note: &mut Option<NoteId>, from_prefix: &str, to_prefix: &str) {
    if let Some(current) = note.as_ref()
        && let Some(next) = remap_folder_note_id(current, from_prefix, to_prefix)
    {
        *note = Some(next);
    }
}

fn clear_option(note: &mut Option<NoteId>, prefix: &str) {
    if note
        .as_ref()
        .is_some_and(|current| current.as_str().starts_with(prefix))
    {
        *note = None;
    }
}
