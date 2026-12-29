//! "Show debug info" (`app:show-debug-info`): a modal holding one read-only
//! text block with the values a bug report needs.
//!
//! The shape follows Obsidian's debug info: `SYSTEM INFO:`, a tab before
//! every value line, a blank line before `RECOMMENDATIONS:`, and a final
//! newline, while the values are painit's own. The first line names painit
//! and its version, so a report pasted from it can never be mistaken for one
//! from Obsidian.

use std::sync::OnceLock;

/// The recommendation shown under a community theme or enabled snippets.
pub const THEME_RECOMMENDATION: &str = "Custom theme and snippets: for cosmetic issues, please first try updating your theme and disabling your snippets. If still not fixed, please try to make the issue happen in a new vault or disable community theme and snippets.";

/// What the debug info modal reports, gathered when it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemInfo {
    /// painit's own version.
    pub version: String,
    /// The operating system line.
    pub os: String,
    /// `app.json`'s `livePreview`, on when absent.
    pub live_preview: bool,
    /// `appearance.json`'s `theme`.
    pub base_theme: Option<String>,
    /// `appearance.json`'s `cssTheme`; empty is none.
    pub community_theme: Option<String>,
    /// How many names `enabledCssSnippets` lists.
    pub snippets: usize,
    /// How many community plugins are enabled.
    pub plugins: usize,
    /// The open vault's root path, when a vault is open.
    pub vault: Option<String>,
}

/// `Base theme:`'s value. painit's default palette is dark; `moonstone` is its
/// light palette and `system` follows the desktop.
#[must_use]
pub fn base_theme_label(theme: Option<&str>) -> &'static str {
    match theme {
        Some("moonstone") => "light",
        Some("system") => "adapt to system",
        _ => "dark",
    }
}

/// The modal's text.
#[must_use]
pub fn debug_text(info: &SystemInfo) -> String {
    let theme = info.community_theme.as_deref().filter(|t| !t.is_empty());
    let mut lines = vec![
        "SYSTEM INFO:".to_string(),
        format!("\tpainit version: {}", info.version),
        format!("\tOperating system: {}", info.os),
        // painit's interface is in English only.
        "\tLanguage: en".to_string(),
        format!(
            "\tLive preview: {}",
            if info.live_preview { "on" } else { "off" }
        ),
        format!(
            "\tBase theme: {}",
            base_theme_label(info.base_theme.as_deref())
        ),
        format!("\tCommunity theme: {}", theme.unwrap_or("none")),
        format!("\tSnippets enabled: {}", info.snippets),
        format!("\tCommunity plugins enabled: {}", info.plugins),
        format!("\tVault: {}", info.vault.as_deref().unwrap_or("none")),
        String::new(),
        "RECOMMENDATIONS:".to_string(),
    ];
    if theme.is_some() || info.snippets > 0 {
        lines.push(format!("\t{THEME_RECOMMENDATION}"));
    } else {
        lines.push("\tnone".to_string());
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// The operating system line: on Linux the kernel's `version` and
/// `osrelease`; elsewhere the platform's name and architecture.
#[must_use]
pub fn operating_system() -> String {
    static OS: OnceLock<String> = OnceLock::new();
    OS.get_or_init(|| {
        let read = |name: &str| {
            std::fs::read_to_string(format!("/proc/sys/kernel/{name}"))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        if cfg!(target_os = "linux")
            && let (Some(version), Some(release)) = (read("version"), read("osrelease"))
        {
            return format!("{version} {release}");
        }
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::{SystemInfo, THEME_RECOMMENDATION, base_theme_label, debug_text, operating_system};

    fn fresh() -> SystemInfo {
        SystemInfo {
            version: "0.5.0".into(),
            os: "#1-NixOS SMP 6.18.60".into(),
            live_preview: true,
            base_theme: None,
            community_theme: None,
            snippets: 0,
            plugins: 0,
            vault: Some("/home/me/Vault".into()),
        }
    }

    #[test]
    fn a_fresh_vaults_text_has_obsidians_shape_and_painits_values() {
        assert_eq!(
            debug_text(&fresh()),
            "SYSTEM INFO:\n\
             \tpainit version: 0.5.0\n\
             \tOperating system: #1-NixOS SMP 6.18.60\n\
             \tLanguage: en\n\
             \tLive preview: on\n\
             \tBase theme: dark\n\
             \tCommunity theme: none\n\
             \tSnippets enabled: 0\n\
             \tCommunity plugins enabled: 0\n\
             \tVault: /home/me/Vault\n\
             \n\
             RECOMMENDATIONS:\n\
             \tnone\n"
        );
    }

    #[test]
    fn the_text_never_claims_to_be_obsidian() {
        let text = debug_text(&fresh());
        assert!(!text.contains("Obsidian"), "{text}");
        assert!(text.contains("painit version: "));
    }

    #[test]
    fn a_theme_or_a_snippet_brings_the_theme_recommendation() {
        let themed = SystemInfo {
            live_preview: false,
            base_theme: Some("moonstone".into()),
            community_theme: Some("nord".into()),
            snippets: 2,
            ..fresh()
        };
        let text = debug_text(&themed);
        assert!(text.contains("\tLive preview: off\n"));
        assert!(text.contains("\tBase theme: light\n"));
        assert!(text.contains("\tCommunity theme: nord\n"));
        assert!(text.contains("\tSnippets enabled: 2\n"));
        assert!(text.contains(THEME_RECOMMENDATION));

        let snippet_only = SystemInfo {
            snippets: 1,
            ..fresh()
        };
        assert!(debug_text(&snippet_only).contains(THEME_RECOMMENDATION));
        assert!(debug_text(&fresh()).ends_with("\tnone\n"));
    }

    #[test]
    fn base_theme_labels_cover_the_known_values() {
        assert_eq!(base_theme_label(Some("moonstone")), "light");
        assert_eq!(base_theme_label(Some("obsidian")), "dark");
        assert_eq!(base_theme_label(Some("system")), "adapt to system");
        assert_eq!(base_theme_label(None), "dark");
    }

    #[test]
    fn the_operating_system_line_is_not_empty() {
        let os = operating_system();
        assert_ne!(os.trim(), "");
    }
}
