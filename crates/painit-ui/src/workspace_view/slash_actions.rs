use super::*;
use crate::slash_popover::{SlashAction, SlashRow};
use painit_core::slash::{self, Command};

impl WorkspaceView {
    /// Builds the slash-menu rows for `query`.
    pub(super) fn slash_rows(&self, query: &str) -> Vec<SlashRow> {
        let mut rows: Vec<SlashRow> = slash::suggestions(query)
            .into_iter()
            .filter(|suggestion| {
                suggestion
                    .command
                    .plugin()
                    .is_none_or(|plugin| self.session.core_plugin_enabled(plugin))
            })
            .map(|suggestion| SlashRow {
                action: SlashAction::Command(suggestion.command),
                label: suggestion.label,
                detail: suggestion.detail,
                ranges: suggestion.ranges,
            })
            .collect();
        if !query.trim().is_empty() {
            let mut extra: Vec<(f64, SlashRow)> = Vec::new();
            let templates = self.slash_templates();
            for (note, title) in &templates {
                let label = format!("Template: {title}");
                if let Some(matched) = painit_core::fuzzy_match(query, &label) {
                    extra.push((
                        matched.score,
                        SlashRow {
                            action: SlashAction::Template(note.clone()),
                            label,
                            detail: "Templates".to_owned(),
                            ranges: matched.ranges,
                        },
                    ));
                }
            }
            if !templates.is_empty() {
                rows.retain(|row| !matches!(row.action, SlashAction::Command(Command::Template)));
            }
            for snippet in self.session.snippets() {
                let label = snippet.trigger.clone();
                let label_match = painit_core::fuzzy_match(query, &label);
                let detail_match = snippet
                    .description
                    .as_deref()
                    .and_then(|description| painit_core::fuzzy_match(query, description));
                let (score, ranges) = match (label_match, detail_match) {
                    (Some(label), Some(detail)) if detail.score > label.score => {
                        (detail.score, Vec::new())
                    }
                    (Some(label), _) => (label.score, label.ranges),
                    (None, Some(detail)) => (detail.score, Vec::new()),
                    (None, None) => continue,
                };
                extra.push((
                    score,
                    SlashRow {
                        action: SlashAction::Snippet(snippet.trigger.clone()),
                        label,
                        detail: snippet
                            .description
                            .clone()
                            .unwrap_or_else(|| "Snippet".to_owned()),
                        ranges,
                    },
                ));
            }
            if !extra.is_empty() {
                extra.sort_by(|left, right| right.0.total_cmp(&left.0));
                let mut combined: Vec<SlashRow> = extra.into_iter().map(|(_, row)| row).collect();
                combined.extend(rows);
                rows = combined;
            }
        }
        rows.truncate(slash::LIMIT);
        rows
    }

    /// Template notes in the configured templates folder, sorted by title.
    fn slash_templates(&self) -> Vec<(NoteId, String)> {
        if !self.session.core_plugin_enabled("templates") {
            return Vec::new();
        }
        let folder = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::templates)
            .unwrap_or_default()
            .folder()
            .trim_matches('/')
            .to_owned();
        if folder.is_empty() {
            return Vec::new();
        }
        let Some(index) = self.session.index() else {
            return Vec::new();
        };
        let prefix = format!("{folder}/");
        let mut templates: Vec<(NoteId, String)> = index
            .notes()
            .filter(|note| note.path().as_str().starts_with(&prefix))
            .map(|note| (note.id().clone(), note.title().to_owned()))
            .collect();
        templates.sort_by(|left, right| {
            left.1
                .to_lowercase()
                .cmp(&right.1.to_lowercase())
                .then_with(|| left.0.cmp(&right.0))
        });
        templates
    }

    /// Accepts the slash-menu row at `index`.
    pub(super) fn accept_slash_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.slash_popover.row(index).cloned() else {
            return;
        };
        let Some((line, line_start, column)) = self.suggest_line(cx) else {
            self.slash_popover.clear();
            return;
        };
        let Some(triggered) = slash::trigger(&line, column) else {
            self.slash_popover.clear();
            return;
        };
        let (command, payload) = match row.action {
            SlashAction::Template(note) => {
                let title = self
                    .session
                    .active_note()
                    .and_then(|active| self.session.note_title(active))
                    .unwrap_or_default()
                    .to_owned();
                match self.expand_template(note.as_str(), &title) {
                    Ok(text) => (Command::Template, text),
                    Err(error) => return self.refuse_slash(error, cx),
                }
            }
            SlashAction::Snippet(trigger) => {
                let Some(body) = self
                    .session
                    .snippets()
                    .iter()
                    .find(|snippet| snippet.trigger == trigger)
                    .map(|snippet| snippet.body.clone())
                else {
                    self.status = "The snippet is no longer available".to_owned();
                    self.slash_popover.clear();
                    cx.notify();
                    return;
                };
                let content = self.editor.read(cx).content().to_owned();
                let caret = line_start.saturating_add(column);
                match self.expand_snippet_text(&body) {
                    Ok(text) => {
                        let applied = slash::insert(&content, caret, &triggered, &text);
                        self.editor.update(cx, |editor, cx| {
                            editor.apply_edit_plan(applied.edits, applied.selection, cx);
                        });
                        self.slash_popover.clear();
                        self.suggest_popover.clear();
                        cx.notify();
                        return;
                    }
                    Err(error) => return self.refuse_slash(error, cx),
                }
            }
            SlashAction::Command(Command::Template) => {
                self.status = if self.slash_templates().is_empty() {
                    "No templates found in the templates folder".to_owned()
                } else {
                    "No template matched".to_owned()
                };
                self.slash_popover.clear();
                cx.notify();
                return;
            }
            SlashAction::Command(Command::CurrentDate) => match self.template_date_text() {
                Ok(text) => (Command::CurrentDate, text),
                Err(error) => return self.refuse_slash(error, cx),
            },
            SlashAction::Command(Command::CurrentTime) => match self.template_time_text() {
                Ok(text) => (Command::CurrentTime, text),
                Err(error) => return self.refuse_slash(error, cx),
            },
            SlashAction::Command(command) => (command, String::new()),
        };
        let content = self.editor.read(cx).content().to_owned();
        let caret = line_start.saturating_add(column);
        let applied = slash::apply(&content, caret, &triggered, command, &payload);
        self.editor.update(cx, |editor, cx| {
            editor.apply_edit_plan(applied.edits, applied.selection, cx);
        });
        self.slash_popover.clear();
        self.suggest_popover.clear();
        cx.notify();
    }

    /// Expands a snippet body with the active note's title and the vault's
    /// template date and time formats.
    pub(super) fn expand_snippet_text(&self, body: &str) -> Result<String, String> {
        let formats = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::templates)
            .unwrap_or_default();
        let title = self
            .session
            .active_note()
            .and_then(|active| self.session.note_title(active))
            .unwrap_or_default()
            .to_owned();
        painit_core::snippet::expand(
            body,
            &painit_core::templates::Context {
                at: stamp_from(&local_now()),
                date_format: formats.date_format(),
                time_format: formats.time_format(),
                title: &title,
            },
        )
        .map_err(|error| error.to_string())
    }

    /// Expands the snippet whose trigger ends at the caret, as `Tab` does.
    ///
    /// Returns `false` when no snippet applies so the editor keeps its normal
    /// indentation behavior.
    pub(super) fn expand_snippet_tab(&mut self, cx: &mut Context<Self>) -> bool {
        if self.session.snippets().is_empty() {
            return false;
        }
        let in_table = {
            let editor = self.editor.read(cx);
            if !editor.selection_range().is_empty() {
                return false;
            }
            painit_core::text::table::table_at(editor.content(), editor.cursor_offset()).is_some()
        };
        if in_table {
            return false;
        }
        let Some((line, line_start, column)) = self.suggest_line(cx) else {
            return false;
        };
        let Some(before) = line.get(..column) else {
            return false;
        };
        let (body, range) = {
            let snippets = self.session.snippets();
            let Some(triggered) = painit_core::snippet::trigger(before, snippets) else {
                return false;
            };
            let Some(snippet) = snippets.get(triggered.index) else {
                return false;
            };
            (snippet.body.clone(), triggered.range)
        };
        let text = match self.expand_snippet_text(&body) {
            Ok(text) => text,
            Err(error) => {
                self.status = error;
                self.slash_popover.clear();
                self.suggest_popover.clear();
                cx.notify();
                return true;
            }
        };
        let start = line_start.saturating_add(range.start);
        let end = line_start.saturating_add(range.end);
        let caret = start.saturating_add(text.len());
        self.editor.update(cx, |editor, cx| {
            editor.replace_text_at(start..end, &text, cx);
            editor.set_selection(caret, caret, cx);
        });
        self.slash_popover.clear();
        self.suggest_popover.clear();
        cx.notify();
        true
    }

    /// Closes the slash menu with `reason` in the status bar.
    fn refuse_slash(&mut self, reason: String, cx: &mut Context<Self>) {
        self.status = reason;
        self.slash_popover.clear();
        cx.notify();
    }

    fn template_date_text(&self) -> Result<String, String> {
        let format = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::templates)
            .unwrap_or_default()
            .date_format()
            .to_owned();
        painit_core::templates::try_format(&format, &stamp_from(&local_now()))
            .map_err(|error| error.to_string())
    }

    fn template_time_text(&self) -> Result<String, String> {
        let format = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::templates)
            .unwrap_or_default()
            .time_format()
            .to_owned();
        painit_core::templates::try_format(&format, &stamp_from(&local_now()))
            .map_err(|error| error.to_string())
    }

    /// Inserts the current date at the caret.
    pub(super) fn insert_current_date(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        match self.template_date_text() {
            Ok(text) => self
                .editor
                .update(cx, |editor, cx| editor.insert_text(&text, cx)),
            Err(error) => self.status = error,
        }
        cx.notify();
    }

    /// Inserts the current time at the caret.
    pub(super) fn insert_current_time(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        match self.template_time_text() {
            Ok(text) => self
                .editor
                .update(cx, |editor, cx| editor.insert_text(&text, cx)),
            Err(error) => self.status = error,
        }
        cx.notify();
    }

    /// Toggles focus mode: hide chrome and dim inactive paragraphs.
    pub(super) fn toggle_focus_mode(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.focus_mode = !self.focus_mode;
        let enabled = self.focus_mode;
        self.editor
            .update(cx, |editor, cx| editor.set_focus_mode(enabled, cx));
        self.status = if enabled {
            "Focus mode on".to_owned()
        } else {
            "Focus mode off".to_owned()
        };
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    /// Toggles typewriter mode: keep the active line centred.
    pub(super) fn toggle_typewriter_mode(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.typewriter = !self.typewriter;
        let enabled = self.typewriter;
        self.editor
            .update(cx, |editor, cx| editor.set_typewriter(enabled, cx));
        self.status = if enabled {
            "Typewriter mode on".to_owned()
        } else {
            "Typewriter mode off".to_owned()
        };
        cx.notify();
    }

    pub(super) fn show_footnotes_action(
        &mut self,
        _: &ShowFootnotes,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::ShowFootnotes, cx);
    }

    pub(super) fn toggle_focus_mode_action(
        &mut self,
        _: &ToggleFocusMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_focus_mode(cx);
    }

    pub(super) fn toggle_typewriter_mode_action(
        &mut self,
        _: &ToggleTypewriterMode,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_typewriter_mode(cx);
    }

    pub(super) fn insert_current_date_action(
        &mut self,
        _: &InsertCurrentDate,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::InsertCurrentDate, cx);
    }

    pub(super) fn insert_current_time_action(
        &mut self,
        _: &InsertCurrentTime,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(CoreCommand::InsertCurrentTime, cx);
    }
}
