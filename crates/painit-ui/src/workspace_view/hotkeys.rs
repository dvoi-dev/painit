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

/// Maps a GPUI key name onto the `KeyboardEvent.key` name Obsidian stores.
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
    use super::{
        HotkeyEdit, PlatformFamily, hotkey_after_edit, hotkey_from_keystroke, is_bindable_shortcut,
        is_modifier_key, obsidian_key_name,
    };
    use gpui::Keystroke;
    use painit_core::settings::Hotkey;

    fn key(modifiers: &[&str], key: &str) -> Hotkey {
        Hotkey {
            modifiers: modifiers.iter().map(|m| (*m).to_owned()).collect(),
            key: key.to_owned(),
        }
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
