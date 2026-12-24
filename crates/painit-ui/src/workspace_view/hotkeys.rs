//! Interactive hotkey editing for the Settings overlay.
//!
//! Recording runs through a GPUI keystroke interceptor so a new combination is
//! captured before any command binding can fire, then written to
//! `.painit/hotkeys.json` and applied to the live keymap.

use gpui::Keystroke;
use painit_core::commands;
use painit_core::settings::Hotkey;

use super::*;

/// How a command's binding list changes when recording finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HotkeyRecordMode {
    /// The recorded combination replaces every current binding.
    Replace,
    /// The recorded combination is added beside the current bindings.
    Append,
}

/// The command currently waiting for a recorded keystroke.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HotkeyRecording {
    pub(super) command_id: String,
    pub(super) mode: HotkeyRecordMode,
}

/// One edit to a command's binding list in `hotkeys.json`.
enum HotkeyEdit {
    Replace(Hotkey),
    Append(Hotkey),
    Unbind,
    Reset,
}

/// Which platform modifier layout converts a recorded keystroke into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlatformFamily {
    Mac,
    NonMac,
}

impl WorkspaceView {
    /// Starts recording a new binding for `command_id`.
    pub(super) fn start_hotkey_recording(
        &mut self,
        command_id: String,
        mode: HotkeyRecordMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.vault().is_none() {
            self.status = "Open a vault to change hotkeys".to_owned();
            cx.notify();
            return;
        }
        self.hotkey_recording = Some(HotkeyRecording { command_id, mode });
        self.hotkey_escape_consumed = false;
        let workspace = cx.weak_entity();
        let subscription = cx.intercept_keystrokes(move |event, _window, app| {
            let escape = event.keystroke.key == "escape";
            let mut consumed = false;
            let _ = workspace.update(app, |this, cx| {
                if this.hotkey_recording.is_some() {
                    consumed = this.handle_recorded_keystroke(&event.keystroke, cx);
                    this.hotkey_escape_consumed = consumed && escape;
                }
            });
            if consumed {
                app.stop_propagation();
            }
        });
        self.hotkey_interceptor = Some(subscription);
        self.pending_focus = Some(FocusTarget::Settings);
        window.focus(&self.settings_focus, cx);
        cx.notify();
    }

    /// Stops recording without changing the binding.
    pub(super) fn cancel_hotkey_recording(&mut self, cx: &mut Context<Self>) {
        if self.hotkey_recording.is_none() && self.hotkey_interceptor.is_none() {
            return;
        }
        self.hotkey_recording = None;
        self.hotkey_interceptor = None;
        self.hotkey_escape_consumed = false;
        cx.notify();
    }

    /// Restores a command's default bindings by removing its override entry.
    pub(super) fn reset_hotkey(&mut self, command_id: &str, cx: &mut Context<Self>) {
        self.apply_hotkey_edit(command_id, HotkeyEdit::Reset, cx);
    }

    /// Removes one binding from a command, dropping the override when the
    /// remaining bindings are the defaults again.
    pub(super) fn remove_hotkey_binding(
        &mut self,
        command_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change hotkeys".to_owned();
            self.stop_hotkey_recording();
            cx.notify();
            return;
        };
        let Some((next, defaults, name)) =
            self.session.commands().get(command_id).and_then(|command| {
                if index >= command.hotkeys.len() {
                    return None;
                }
                let mut next = command.hotkeys.clone();
                next.remove(index);
                Some((next, command.default_hotkeys.clone(), command.name.clone()))
            })
        else {
            return;
        };
        if next == defaults {
            settings.hotkeys.shift_remove(command_id);
        } else {
            settings.hotkeys.insert(command_id.to_owned(), next);
        }
        match self.session.update_vault_settings(settings) {
            Ok(()) => {
                crate::bind_vault_hotkeys(cx, Some(self.session.commands()));
                self.status = format!("Hotkey removed: {name}");
            }
            Err(error) => self.status = error.to_string(),
        }
        self.stop_hotkey_recording();
        self.pending_focus = Some(FocusTarget::Settings);
        cx.notify();
    }

    /// Clears every override so all commands use their default bindings again.
    pub(super) fn reset_all_hotkeys(&mut self, cx: &mut Context<Self>) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change hotkeys".to_owned();
            self.stop_hotkey_recording();
            cx.notify();
            return;
        };
        if settings.hotkeys.is_empty() {
            self.status = "Hotkeys already use their defaults".to_owned();
            self.stop_hotkey_recording();
            cx.notify();
            return;
        }
        settings.hotkeys.clear();
        match self.session.update_vault_settings(settings) {
            Ok(()) => {
                crate::bind_vault_hotkeys(cx, Some(self.session.commands()));
                self.status = "All hotkeys reset to default".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        self.stop_hotkey_recording();
        self.pending_focus = Some(FocusTarget::Settings);
        cx.notify();
    }

    /// The names of the other commands `hotkey` already runs.
    fn commands_sharing(&self, command_id: &str, hotkey: &Hotkey) -> Vec<String> {
        let Some(stroke) = painit_core::commands::keystroke(hotkey) else {
            return Vec::new();
        };
        self.session
            .commands()
            .iter()
            .filter(|command| {
                command.id != command_id && crate::command_action(&command.id).is_some()
            })
            .filter(|command| {
                command.hotkeys.iter().any(|other| {
                    painit_core::commands::keystroke(other).as_deref() == Some(stroke.as_str())
                })
            })
            .map(|command| command.name.clone())
            .collect()
    }

    fn stop_hotkey_recording(&mut self) {
        self.hotkey_recording = None;
        self.hotkey_interceptor = None;
        self.hotkey_escape_consumed = false;
    }

    /// Consumes one keystroke while recording, returning whether it was handled.
    fn handle_recorded_keystroke(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(recording) = self.hotkey_recording.clone() else {
            return false;
        };
        // A bare modifier press is part of building a combination, not a
        // complete binding; let the platform keep tracking modifier state.
        if is_modifier_key(&keystroke.key) {
            return false;
        }
        if !keystroke.modifiers.modified() {
            match keystroke.key.as_str() {
                "escape" => {
                    self.stop_hotkey_recording();
                    self.status = "Hotkey edit cancelled".to_owned();
                    self.pending_focus = Some(FocusTarget::Settings);
                    cx.notify();
                    return true;
                }
                "backspace" | "delete" => {
                    self.apply_hotkey_edit(&recording.command_id, HotkeyEdit::Unbind, cx);
                    return true;
                }
                _ => {}
            }
        }
        let platform = if cx.platform_info().is_mac() {
            PlatformFamily::Mac
        } else {
            PlatformFamily::NonMac
        };
        let Some(hotkey) = hotkey_from_keystroke(keystroke, platform) else {
            self.status = "That key cannot be bound".to_owned();
            cx.notify();
            return true;
        };
        if !is_bindable_shortcut(&hotkey) {
            self.status = "Hold Ctrl, Alt, or Meta, or use a function key".to_owned();
            cx.notify();
            return true;
        }
        let edit = match recording.mode {
            HotkeyRecordMode::Replace => HotkeyEdit::Replace(hotkey),
            HotkeyRecordMode::Append => HotkeyEdit::Append(hotkey),
        };
        self.apply_hotkey_edit(&recording.command_id, edit, cx);
        true
    }

    fn apply_hotkey_edit(&mut self, command_id: &str, edit: HotkeyEdit, cx: &mut Context<Self>) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change hotkeys".to_owned();
            self.stop_hotkey_recording();
            cx.notify();
            return;
        };
        let current = self
            .session
            .commands()
            .get(command_id)
            .map_or_else(Vec::new, |command| command.hotkeys.clone());
        let description = match &edit {
            HotkeyEdit::Replace(_) => "Hotkey saved",
            HotkeyEdit::Append(_) => "Hotkey added",
            HotkeyEdit::Unbind => "Hotkey unbound",
            HotkeyEdit::Reset => "Hotkey reset to default",
        };
        let shared = match &edit {
            HotkeyEdit::Replace(hotkey) | HotkeyEdit::Append(hotkey) => {
                self.commands_sharing(command_id, hotkey)
            }
            HotkeyEdit::Unbind | HotkeyEdit::Reset => Vec::new(),
        };
        match hotkey_after_edit(&current, &edit) {
            Some(bindings) => {
                settings.hotkeys.insert(command_id.to_owned(), bindings);
            }
            None => {
                settings.hotkeys.shift_remove(command_id);
            }
        }
        match self.session.update_vault_settings(settings) {
            Ok(()) => {
                crate::bind_vault_hotkeys(cx, Some(self.session.commands()));
                let name = self
                    .session
                    .commands()
                    .get(command_id)
                    .map_or_else(|| command_id.to_owned(), |command| command.name.clone());
                self.status = format!("{description}: {name}");
                if !shared.is_empty() {
                    self.status.push_str(". Also used by ");
                    self.status.push_str(&shared.join(", "));
                }
            }
            Err(error) => self.status = error.to_string(),
        }
        self.stop_hotkey_recording();
        self.pending_focus = Some(FocusTarget::Settings);
        cx.notify();
    }
}

/// Applies an edit to the current binding list; `None` means remove the
/// command's override so its defaults return.
fn hotkey_after_edit(current: &[Hotkey], edit: &HotkeyEdit) -> Option<Vec<Hotkey>> {
    match edit {
        HotkeyEdit::Replace(hotkey) => Some(vec![hotkey.clone()]),
        HotkeyEdit::Append(hotkey) => {
            let mut next = current.to_vec();
            if !next.contains(hotkey) {
                next.push(hotkey.clone());
            }
            Some(next)
        }
        HotkeyEdit::Unbind => Some(Vec::new()),
        HotkeyEdit::Reset => None,
    }
}

/// Converts a GPUI keystroke into the binding shape `hotkeys.json` stores.
fn hotkey_from_keystroke(keystroke: &Keystroke, platform: PlatformFamily) -> Option<Hotkey> {
    if is_modifier_key(&keystroke.key) {
        return None;
    }
    let key = obsidian_key_name(&keystroke.key)?;
    let secondary = match platform {
        PlatformFamily::Mac => keystroke.modifiers.platform,
        PlatformFamily::NonMac => keystroke.modifiers.control,
    };
    let mut modifiers = Vec::new();
    if secondary {
        modifiers.push("Mod".to_owned());
    }
    if keystroke.modifiers.control && !secondary {
        modifiers.push("Ctrl".to_owned());
    }
    if keystroke.modifiers.platform && !secondary {
        modifiers.push("Meta".to_owned());
    }
    if keystroke.modifiers.alt {
        modifiers.push("Alt".to_owned());
    }
    if keystroke.modifiers.shift {
        modifiers.push("Shift".to_owned());
    }
    let hotkey = Hotkey { modifiers, key };
    commands::keystroke(&hotkey)?;
    Some(hotkey)
}

/// Returns whether a keystroke key name is a modifier by itself.
fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "shift"
            | "control"
            | "ctrl"
            | "alt"
            | "option"
            | "cmd"
            | "command"
            | "super"
            | "win"
            | "platform"
            | "fn"
            | "function"
    )
}

/// Maps a GPUI key name onto the `KeyboardEvent.key` name stored in `hotkeys.json`.
fn obsidian_key_name(key: &str) -> Option<String> {
    let mapped = match key {
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "enter" => "Enter",
        "escape" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Insert",
        "space" => " ",
        _ if is_function_key_name(key) => return Some(key.to_ascii_uppercase()),
        _ => {
            let mut chars = key.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            return Some(if first.is_ascii_alphabetic() {
                first.to_ascii_uppercase().to_string()
            } else {
                first.to_string()
            });
        }
    };
    Some(mapped.to_owned())
}

/// Returns whether `key` names a function key such as `f2`.
fn is_function_key_name(key: &str) -> bool {
    key.strip_prefix('f')
        .or_else(|| key.strip_prefix('F'))
        .is_some_and(|digits| {
            !digits.is_empty() && digits.chars().all(|digit| digit.is_ascii_digit())
        })
}

/// Rejects bare typing keys and Shift-only combinations so recording cannot
/// shadow ordinary text input in the editor.
fn is_bindable_shortcut(hotkey: &Hotkey) -> bool {
    is_function_key_name(&hotkey.key) || hotkey.modifiers.iter().any(|modifier| modifier != "Shift")
}

/// A catalog command triggered from the registry's generic action mapping.
#[derive(Clone, PartialEq, Eq, Debug, gpui::Action)]
#[action(namespace = painit_workspace, no_json)]
pub(super) struct CoreCommandAction {
    command: CoreCommand,
}

impl WorkspaceView {
    pub(super) fn core_command_action(
        &mut self,
        action: &CoreCommandAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.execute_core(action.command, cx);
    }
}

/// Builds the generic action for an implemented catalog command.
#[allow(
    clippy::redundant_pub_crate,
    reason = "re-exported to the crate root; wider pub would be unreachable"
)]
pub(crate) fn core_command_action_for(command: &str) -> Option<Box<dyn gpui::Action>> {
    let command = super::core_command_for(command)?;
    Some(Box::new(CoreCommandAction { command }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{Entity, Keystroke, TestAppContext, VisualTestContext};
    use painit_core::settings::Hotkey;

    use super::{
        HotkeyEdit, HotkeyRecordMode, PlatformFamily, hotkey_after_edit, hotkey_from_keystroke,
        is_bindable_shortcut, is_modifier_key, obsidian_key_name,
    };
    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, SettingsTab, WorkspaceView};

    const COMMAND: &str = "editor:save-file";

    fn key(modifiers: &[&str], key: &str) -> Hotkey {
        Hotkey {
            modifiers: modifiers.iter().map(|m| (*m).to_owned()).collect(),
            key: key.to_owned(),
        }
    }

    fn open_hotkey_settings(
        cx: &mut TestAppContext,
    ) -> (Entity<WorkspaceView>, &mut VisualTestContext) {
        let (memory, session) =
            session_with(&[("notes/alpha.md", "# Alpha\n")], VaultSettings::default());
        let backend: Arc<dyn UiBackend> = memory;
        cx.add_window_view(|_window, cx| {
            let mut view = WorkspaceView::new(cx, backend);
            view.session = session;
            view.overlay = Overlay::Settings;
            view.settings_tab = SettingsTab::Hotkeys;
            view
        })
    }

    fn record(
        view: &Entity<WorkspaceView>,
        visual: &mut VisualTestContext,
        command_id: &str,
        mode: HotkeyRecordMode,
        keys: &str,
    ) {
        let command_id = command_id.to_owned();
        visual.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.start_hotkey_recording(command_id, mode, window, cx);
            });
        });
        visual.simulate_keystrokes(keys);
    }

    fn effective_bindings(
        view: &Entity<WorkspaceView>,
        visual: &VisualTestContext,
        command_id: &str,
    ) -> (Vec<Hotkey>, bool) {
        view.read_with(visual, |view, _| {
            let command = view
                .session
                .commands()
                .get(command_id)
                .expect("command is registered");
            (command.hotkeys.clone(), command.custom)
        })
    }

    #[gpui::test]
    fn recording_adds_a_second_binding_and_reset_restores_defaults(cx: &mut TestAppContext) {
        let (view, visual) = open_hotkey_settings(cx);
        let (defaults, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(defaults, vec![key(&["Mod"], "S")]);
        assert!(!custom);

        record(&view, visual, COMMAND, HotkeyRecordMode::Append, "alt-j");
        let (bindings, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(bindings, vec![key(&["Mod"], "S"), key(&["Alt"], "J")]);
        assert!(custom);

        record(
            &view,
            visual,
            COMMAND,
            HotkeyRecordMode::Append,
            "ctrl-alt-k",
        );
        let (bindings, _) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(
            bindings,
            vec![
                key(&["Mod"], "S"),
                key(&["Alt"], "J"),
                key(&["Mod", "Alt"], "K")
            ]
        );

        view.update(visual, |view, cx| view.reset_hotkey(COMMAND, cx));
        let (bindings, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(bindings, defaults);
        assert!(!custom);
    }

    #[gpui::test]
    fn recording_names_the_commands_that_already_use_the_keys(cx: &mut TestAppContext) {
        let (view, visual) = open_hotkey_settings(cx);
        let status =
            |visual: &VisualTestContext| view.read_with(visual, |view, _| view.status.clone());
        record(&view, visual, COMMAND, HotkeyRecordMode::Append, "ctrl-g");
        assert!(status(visual).ends_with(". Also used by Graph view: Open graph view"));
        record(&view, visual, COMMAND, HotkeyRecordMode::Append, "alt-j");
        assert!(!status(visual).contains("Also used by"));
    }

    #[gpui::test]
    fn recording_replaces_every_binding(cx: &mut TestAppContext) {
        let (view, visual) = open_hotkey_settings(cx);
        record(&view, visual, COMMAND, HotkeyRecordMode::Append, "alt-j");
        record(
            &view,
            visual,
            COMMAND,
            HotkeyRecordMode::Replace,
            "ctrl-shift-f",
        );
        let (bindings, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(bindings, vec![key(&["Mod", "Shift"], "F")]);
        assert!(custom);
    }

    #[gpui::test]
    fn escape_cancels_and_delete_unbinds(cx: &mut TestAppContext) {
        let (view, visual) = open_hotkey_settings(cx);
        record(&view, visual, COMMAND, HotkeyRecordMode::Replace, "ctrl-j");
        record(&view, visual, COMMAND, HotkeyRecordMode::Replace, "escape");
        let (bindings, _) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(bindings, vec![key(&["Mod"], "J")]);

        record(&view, visual, COMMAND, HotkeyRecordMode::Replace, "delete");
        let (bindings, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(bindings, Vec::<Hotkey>::new());
        assert!(custom);
    }

    #[gpui::test]
    fn removing_one_binding_keeps_the_rest_and_drops_the_override_at_defaults(
        cx: &mut TestAppContext,
    ) {
        let (view, visual) = open_hotkey_settings(cx);
        record(&view, visual, COMMAND, HotkeyRecordMode::Append, "alt-j");
        record(
            &view,
            visual,
            COMMAND,
            HotkeyRecordMode::Append,
            "ctrl-alt-k",
        );

        view.update(visual, |view, cx| {
            view.remove_hotkey_binding(COMMAND, 1, cx);
        });
        let (bindings, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(
            bindings,
            vec![key(&["Mod"], "S"), key(&["Mod", "Alt"], "K")]
        );
        assert!(custom);

        view.update(visual, |view, cx| {
            view.remove_hotkey_binding(COMMAND, 1, cx);
        });
        let (bindings, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(bindings, vec![key(&["Mod"], "S")]);
        assert!(!custom);

        // Removing the default binding leaves the command unbound.
        view.update(visual, |view, cx| {
            view.remove_hotkey_binding(COMMAND, 0, cx);
        });
        let (bindings, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(bindings, Vec::<Hotkey>::new());
        assert!(custom);
    }

    #[gpui::test]
    fn reset_all_restores_every_command(cx: &mut TestAppContext) {
        let (view, visual) = open_hotkey_settings(cx);
        record(&view, visual, COMMAND, HotkeyRecordMode::Append, "alt-j");
        record(
            &view,
            visual,
            "editor:toggle-bold",
            HotkeyRecordMode::Replace,
            "ctrl-shift-b",
        );
        assert!(effective_bindings(&view, visual, COMMAND).1);
        assert!(effective_bindings(&view, visual, "editor:toggle-bold").1);

        view.update(visual, WorkspaceView::reset_all_hotkeys);
        let (save, custom) = effective_bindings(&view, visual, COMMAND);
        assert_eq!(save, vec![key(&["Mod"], "S")]);
        assert!(!custom);
        let (bold, custom) = effective_bindings(&view, visual, "editor:toggle-bold");
        assert_eq!(bold, vec![key(&["Mod"], "B")]);
        assert!(!custom);
        assert!(view.read_with(visual, |view, _| {
            view.session
                .vault_settings()
                .is_some_and(|settings| settings.hotkeys.is_empty())
        }));
    }

    #[test]
    fn recorded_keystrokes_use_obsidian_hotkey_names() {
        let ctrl_shift_f = Keystroke::parse("ctrl-shift-f").expect("valid keystroke");
        assert_eq!(
            hotkey_from_keystroke(&ctrl_shift_f, PlatformFamily::NonMac),
            Some(key(&["Mod", "Shift"], "F"))
        );
        let cmd_alt_left = Keystroke::parse("cmd-alt-left").expect("valid keystroke");
        assert_eq!(
            hotkey_from_keystroke(&cmd_alt_left, PlatformFamily::Mac),
            Some(key(&["Mod", "Alt"], "ArrowLeft"))
        );
        let ctrl_f2 = Keystroke::parse("ctrl-f2").expect("valid keystroke");
        assert_eq!(
            hotkey_from_keystroke(&ctrl_f2, PlatformFamily::Mac),
            Some(key(&["Ctrl"], "F2"))
        );
        let backslash = Keystroke::parse("ctrl-\\").expect("valid keystroke");
        assert_eq!(
            hotkey_from_keystroke(&backslash, PlatformFamily::NonMac),
            Some(key(&["Mod"], "\\"))
        );
        assert_eq!(obsidian_key_name("space").as_deref(), Some(" "));
        assert_eq!(obsidian_key_name("pagedown").as_deref(), Some("PageDown"));
        assert_eq!(obsidian_key_name("unknown-key"), None);
        assert!(
            hotkey_from_keystroke(&Keystroke::parse("shift").unwrap(), PlatformFamily::Mac)
                .is_none()
        );
        assert!(is_modifier_key("shift"));
        assert!(is_modifier_key("platform"));
        assert!(is_bindable_shortcut(&key(&["Mod"], "S")));
        assert!(is_bindable_shortcut(&key(&[], "F2")));
        assert!(!is_bindable_shortcut(&key(&[], "S")));
        assert!(!is_bindable_shortcut(&key(&["Shift"], "S")));
    }

    #[test]
    fn edits_replace_append_unbind_and_reset() {
        let current = vec![key(&["Mod"], "S")];
        let alt_j = key(&["Alt"], "J");
        assert_eq!(
            hotkey_after_edit(&current, &HotkeyEdit::Replace(alt_j.clone())),
            Some(vec![alt_j.clone()])
        );
        assert_eq!(
            hotkey_after_edit(&current, &HotkeyEdit::Append(alt_j.clone())),
            Some(vec![key(&["Mod"], "S"), alt_j.clone()])
        );
        assert_eq!(
            hotkey_after_edit(
                std::slice::from_ref(&alt_j),
                &HotkeyEdit::Append(alt_j.clone())
            ),
            Some(vec![alt_j])
        );
        assert_eq!(
            hotkey_after_edit(&current, &HotkeyEdit::Unbind),
            Some(Vec::new())
        );
        assert_eq!(hotkey_after_edit(&current, &HotkeyEdit::Reset), None);
    }
}
