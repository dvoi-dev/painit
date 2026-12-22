//! Per-vault window state saved between launches.
//!
//! The zoom level, floating window geometry, always-on-top flag, and each
//! floating window's tab layout live in the application configuration
//! directory, not inside the vault, so copying or syncing a vault does not
//! carry machine-local window placement with it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Position and inner size of a floating window in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WindowGeometry {
    /// Left edge on the desktop.
    pub x: i32,
    /// Top edge on the desktop.
    pub y: i32,
    /// Inner width.
    pub width: i32,
    /// Inner height.
    pub height: i32,
}

/// Saved state of one floating (secondary) window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FloatingWindowState {
    /// Last known desktop geometry, when one was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<WindowGeometry>,
    /// Whether the window was maximized.
    #[serde(default)]
    pub maximized: bool,
    /// Whether the window stays above other windows.
    #[serde(default, rename = "alwaysOnTop")]
    pub always_on_top: bool,
    /// Saved compact workspace layout (`workspace_node_value`).
    #[serde(default)]
    pub layout: Value,
}

/// Per-vault window state restored when the vault opens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct VaultWindowState {
    /// Main window zoom level; `0.0` is 100%.
    #[serde(default)]
    pub zoom: f32,
    /// Floating windows restored on launch, in creation order.
    #[serde(default, rename = "floating", skip_serializing_if = "Vec::is_empty")]
    pub floating: Vec<FloatingWindowState>,
}

#[cfg(test)]
mod tests {
    use super::{FloatingWindowState, VaultWindowState, WindowGeometry};

    #[test]
    fn window_state_round_trips_its_float_fields() {
        let state = VaultWindowState {
            zoom: 1.5,
            floating: vec![FloatingWindowState {
                geometry: Some(WindowGeometry {
                    x: -40,
                    y: 20,
                    width: 900,
                    height: 700,
                }),
                maximized: false,
                always_on_top: true,
                layout: serde_json::json!({"type": "leaf", "tabs": []}),
            }],
        };
        let text = serde_json::to_string(&state).expect("serialize window state");
        let parsed: VaultWindowState = serde_json::from_str(&text).expect("parse window state");
        assert_eq!(parsed, state);
    }

    #[test]
    fn an_empty_window_state_omits_floating_windows() {
        let state = VaultWindowState::default();
        assert_eq!(
            serde_json::to_string(&state).expect("serialize window state"),
            r#"{"zoom":0.0}"#
        );
    }
}
