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
            let templates = self.slash_templates();
            let mut template_rows: Vec<(f64, SlashRow)> = templates
                .into_iter()
                .filter_map(|(note, title)| {
                    let label = format!("Template: {title}");
                    let matched = painit_core::fuzzy_match(query, &label)?;
                    Some((
                        matched.score,
                        SlashRow {
                            action: SlashAction::Template(note),
                            label,
                            detail: "Templates".to_owned(),
                            ranges: matched.ranges,
                        },
                    ))
                })
                .collect();
            if !template_rows.is_empty() {
                rows.retain(|row| !matches!(row.action, SlashAction::Command(Command::Template)));
                template_rows.sort_by(|left, right| right.0.total_cmp(&left.0));
                let mut combined: Vec<SlashRow> =
                    template_rows.into_iter().map(|(_, row)| row).collect();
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
