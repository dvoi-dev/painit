use super::{NoteId, Session, Tab, TabId};

impl Session {
    pub(super) fn retitle_tabs(&mut self, note: &NoteId, title: &str) {
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            if let Some(tab) = self.workspace.tab_mut(tab) {
                tab.set_title(title);
            }
        }
    }

    pub(super) fn mark_tabs_clean(&mut self, note: &NoteId) {
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            if let Some(tab) = self.workspace.tab_mut(tab) {
                tab.mark_clean();
            }
        }
    }

    /// Marks every tab of `note` according to whether it has unsaved edits.
    pub(super) fn sync_dirty_markers(&mut self, note: &NoteId) {
        let dirty = self.is_dirty(note);
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            if let Some(tab) = self.workspace.tab_mut(tab) {
                if dirty {
                    tab.mark_modified();
                } else {
                    tab.mark_clean();
                }
            }
        }
    }
}
