//! Vault-local themes and CSS snippets in the vault's configuration directory:
//! `.obsidian/themes/` and `.obsidian/snippets/` for an Obsidian vault, or
//! `.painit/themes/` and `.painit/snippets/` otherwise.
//!
//! A theme is either a directory `<themes>/<id>/` holding `theme.css` and an
//! optional `manifest.json` (`name`, `author`, `version`), the layout
//! community themes use, or a single `<themes>/<id>.css` file. Snippets are
//! `<snippets>/<name>.css` files. `appearance.json` selects the theme by its
//! `cssTheme` id and the snippets by their `enabledCssSnippets` names.
//!
//! Entry points are confined to the vault so a symlink cannot pull a file from
//! outside it into the theme cascade.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::PlatformError;
use crate::fs_vault::VaultLayout;

/// Directory inside the configuration directory that holds installed themes.
pub const THEMES_DIRECTORY: &str = "themes";
/// Directory inside the configuration directory that holds CSS snippets.
pub const SNIPPETS_DIRECTORY: &str = "snippets";
/// Stylesheet file name inside a theme directory.
pub const THEME_CSS_FILE: &str = "theme.css";
/// Optional metadata file inside a theme directory.
pub const THEME_MANIFEST_FILE: &str = "manifest.json";
/// Maximum accepted size of one theme stylesheet.
pub const MAX_THEME_CSS_BYTES: usize = 512 * 1024;
/// Maximum accepted size of one CSS snippet.
pub const MAX_SNIPPET_CSS_BYTES: usize = 512 * 1024;
/// Largest `manifest.json` read for a theme's name and author.
const MAX_THEME_MANIFEST_BYTES: usize = 64 * 1024;

/// One theme installed in the vault's themes directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultTheme {
    /// Stable theme id, written to `appearance.json` as `cssTheme`: the
    /// directory name, or the file stem of a single `.css` file.
    pub id: String,
    /// Display name from `manifest.json`, or the id when there is none.
    pub name: String,
    /// Author from `manifest.json`, when declared.
    pub author: Option<String>,
    /// Version from `manifest.json`, when declared.
    pub version: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ThemeManifest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    version: Option<String>,
}

/// Lists the themes installed in the vault's themes directory.
///
/// Directory themes (`<id>/theme.css`) take precedence over a flat
/// `<id>.css` file with the same id. Hidden entries and entries that resolve
/// outside the vault are skipped. A missing directory is an empty list.
///
/// # Errors
///
/// Returns an error when the vault root or a theme directory cannot be read.
pub fn list_vault_themes(root: &Path) -> Result<Vec<VaultTheme>, PlatformError> {
    let (layout, directory) = metadata_subdirectory(root, THEMES_DIRECTORY)?;
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(PlatformError::io("read vault themes directory", &error)),
    };

    let mut candidates = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| PlatformError::io("read vault themes directory", &error))?;
        let Some(id) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if !is_safe_id(&id) {
            continue;
        }
        let path = entry.path();
        if layout.ensure_inside(&path).is_err() {
            continue;
        }
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            let css = path.join(THEME_CSS_FILE);
            if !fs::metadata(&css).is_ok_and(|metadata| metadata.is_file()) {
                continue;
            }
            let manifest = read_manifest(&path.join(THEME_MANIFEST_FILE));
            let name = manifest
                .name
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| id.clone());
            candidates.push((
                id.clone(),
                true,
                VaultTheme {
                    id,
                    name,
                    author: clean_manifest_value(manifest.author),
                    version: clean_manifest_value(manifest.version),
                },
            ));
        } else if metadata.is_file() && has_css_extension(&path) {
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if !is_safe_id(stem) {
                continue;
            }
            candidates.push((
                stem.to_owned(),
                false,
                VaultTheme {
                    id: stem.to_owned(),
                    name: stem.to_owned(),
                    author: None,
                    version: None,
                },
            ));
        }
    }

    // A directory theme wins over a flat file with the same id.
    candidates.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| right.1.cmp(&left.1)));
    let mut by_id: BTreeMap<String, VaultTheme> = BTreeMap::new();
    for (id, _, theme) in candidates {
        by_id.entry(id).or_insert(theme);
    }
    let mut themes: Vec<VaultTheme> = by_id.into_values().collect();
    themes.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(themes)
}

/// Reads the stylesheet of one installed theme.
///
/// Returns `None` when the theme does not exist.
///
/// # Errors
///
/// Returns an error when the id is invalid, the theme resolves outside the
/// vault, or the stylesheet cannot be read or exceeds [`MAX_THEME_CSS_BYTES`].
pub fn read_vault_theme_css(root: &Path, id: &str) -> Result<Option<String>, PlatformError> {
    if !is_safe_id(id) {
        return Ok(None);
    }
    let (layout, directory) = metadata_subdirectory(root, THEMES_DIRECTORY)?;
    let directory_theme = directory.join(id).join(THEME_CSS_FILE);
    layout.ensure_inside(&directory_theme)?;
    if let Some(css) = read_bounded(&directory_theme, MAX_THEME_CSS_BYTES)? {
        return Ok(Some(css));
    }
    let flat_theme = directory.join(format!("{id}.css"));
    layout.ensure_inside(&flat_theme)?;
    read_bounded(&flat_theme, MAX_THEME_CSS_BYTES)
}

/// Lists the CSS snippet names in the vault's snippets directory.
///
/// Names are file stems without the `.css` extension, which is the spelling
/// `appearance.json` stores in `enabledCssSnippets`. A missing directory is
/// an empty list.
///
/// # Errors
///
/// Returns an error when the vault root or the snippets directory cannot be
/// read.
pub fn list_css_snippets(root: &Path) -> Result<Vec<String>, PlatformError> {
    let (layout, directory) = metadata_subdirectory(root, SNIPPETS_DIRECTORY)?;
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(PlatformError::io("read CSS snippets directory", &error)),
    };
    let mut snippets = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| PlatformError::io("read CSS snippets directory", &error))?;
        let path = entry.path();
        if !has_css_extension(&path) || layout.ensure_inside(&path).is_err() {
            continue;
        }
        if !fs::metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !is_safe_id(name) {
            continue;
        }
        snippets.push(name.to_owned());
    }
    snippets.sort_by(|left, right| {
        left.to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right))
    });
    Ok(snippets)
}

/// Reads one CSS snippet by its `enabledCssSnippets` name.
///
/// Returns `None` when the snippet does not exist.
///
/// # Errors
///
/// Returns an error when the name is invalid, the snippet resolves outside
/// the vault, or the file cannot be read or exceeds
/// [`MAX_SNIPPET_CSS_BYTES`].
pub fn read_css_snippet(root: &Path, name: &str) -> Result<Option<String>, PlatformError> {
    if !is_safe_id(name) {
        return Ok(None);
    }
    let (layout, directory) = metadata_subdirectory(root, SNIPPETS_DIRECTORY)?;
    let path = directory.join(format!("{name}.css"));
    layout.ensure_inside(&path)?;
    read_bounded(&path, MAX_SNIPPET_CSS_BYTES)
}

/// Resolves one subdirectory of the configuration directory without creating
/// it.
fn metadata_subdirectory(root: &Path, name: &str) -> Result<(VaultLayout, PathBuf), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let directory = layout.config_dir()?.join(name);
    layout.ensure_inside(&directory)?;
    Ok((layout, directory))
}

/// Reads a manifest, returning defaults when it is absent or malformed.
fn read_manifest(path: &Path) -> ThemeManifest {
    let Ok(Some(text)) = read_bounded(path, MAX_THEME_MANIFEST_BYTES) else {
        return ThemeManifest::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Trims a manifest string and drops it when it is empty.
fn clean_manifest_value(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Whether `path` has a case-insensitive `.css` extension.
fn has_css_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
}

/// A single path component that cannot leave its parent directory.
fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains(['/', '\\', '\0'])
}

/// Reads a UTF-8 stylesheet up to `limit` bytes, `None` when it is missing.
fn read_bounded(path: &Path, limit: usize) -> Result<Option<String>, PlatformError> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PlatformError::io("read vault stylesheet", &error)),
    };
    let metadata = file
        .metadata()
        .map_err(|error| PlatformError::io("read vault stylesheet metadata", &error))?;
    if !metadata.is_file() {
        return Ok(None);
    }
    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    if metadata.len() > limit_u64 {
        return Err(PlatformError::Config {
            message: format!(
                "`{}` exceeds the {limit} byte stylesheet limit",
                path.display()
            ),
        });
    }
    let mut text = String::new();
    file.by_ref()
        .take(limit_u64.saturating_add(1))
        .read_to_string(&mut text)
        .map_err(|error| PlatformError::io("read vault stylesheet", &error))?;
    if text.len() > limit {
        return Err(PlatformError::Config {
            message: format!(
                "`{}` exceeds the {limit} byte stylesheet limit",
                path.display()
            ),
        });
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{list_css_snippets, list_vault_themes, read_css_snippet, read_vault_theme_css};

    fn vault() -> TempDir {
        let directory = TempDir::new().expect("temporary vault");
        fs::create_dir_all(directory.path().join(".painit")).expect("metadata directory");
        directory
    }

    #[test]
    fn lists_directory_and_flat_themes() {
        let directory = vault();
        let themes = directory.path().join(".painit/themes");
        fs::create_dir_all(themes.join("nord")).expect("theme directory");
        fs::write(
            themes.join("nord/theme.css"),
            ".theme-dark { --color-base-00: #2e3440; }",
        )
        .expect("theme css");
        fs::write(
            themes.join("nord/manifest.json"),
            r#"{"name": "Nord", "author": "Arctic Ice Studio", "version": "1.0.0"}"#,
        )
        .expect("manifest");
        fs::create_dir_all(themes.join("empty")).expect("empty theme directory");
        fs::write(
            themes.join("solarized.css"),
            "body { --text-normal: #eee8d5; }",
        )
        .expect("flat theme");

        let listed = list_vault_themes(directory.path()).expect("list themes");
        let ids: Vec<&str> = listed.iter().map(|theme| theme.id.as_str()).collect();
        assert_eq!(ids, vec!["nord", "solarized"]);
        let nord = listed.first().expect("first theme");
        assert_eq!(nord.name, "Nord");
        assert_eq!(nord.author.as_deref(), Some("Arctic Ice Studio"));
        assert_eq!(nord.version.as_deref(), Some("1.0.0"));
        let solarized = listed.get(1).expect("second theme");
        assert_eq!(solarized.name, "solarized");
        assert_eq!(
            read_vault_theme_css(directory.path(), "nord")
                .expect("read theme")
                .as_deref(),
            Some(".theme-dark { --color-base-00: #2e3440; }")
        );
        assert_eq!(
            read_vault_theme_css(directory.path(), "solarized")
                .expect("read flat theme")
                .as_deref(),
            Some("body { --text-normal: #eee8d5; }")
        );
    }

    #[test]
    fn reads_themes_and_snippets_from_dot_obsidian_when_present() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir_all(root.join(".obsidian/themes/minimal")).expect("obsidian theme");
        fs::write(
            root.join(".obsidian/themes/minimal/theme.css"),
            "body { --color-base-00: #000000; }",
        )
        .expect("theme css");
        fs::write(
            root.join(".obsidian/themes/minimal/manifest.json"),
            r#"{"name": "Minimal", "author": "Steph Ango", "version": "7.0.0"}"#,
        )
        .expect("manifest");
        fs::create_dir_all(root.join(".obsidian/snippets")).expect("obsidian snippets");
        fs::write(
            root.join(".obsidian/snippets/wide-tables.css"),
            "body { --text-normal: #fff; }",
        )
        .expect("snippet");
        fs::create_dir_all(root.join(".painit/themes/painit-only")).expect("painit theme");
        fs::write(root.join(".painit/themes/painit-only/theme.css"), "body {}")
            .expect("painit theme css");

        let themes = list_vault_themes(root).expect("list themes");
        assert_eq!(
            themes
                .iter()
                .map(|theme| theme.id.as_str())
                .collect::<Vec<_>>(),
            vec!["minimal"]
        );
        assert_eq!(themes.first().expect("theme").name, "Minimal");
        assert_eq!(
            read_vault_theme_css(root, "minimal")
                .expect("read theme")
                .as_deref(),
            Some("body { --color-base-00: #000000; }")
        );
        assert_eq!(
            list_css_snippets(root).expect("list snippets"),
            vec!["wide-tables".to_owned()]
        );
        assert_eq!(
            read_css_snippet(root, "wide-tables")
                .expect("read snippet")
                .as_deref(),
            Some("body { --text-normal: #fff; }")
        );
    }

    #[test]
    fn theme_ids_cannot_escape_the_vault() {
        let directory = vault();
        assert_eq!(
            read_vault_theme_css(directory.path(), "../outside").expect("rejected"),
            None
        );
        assert_eq!(
            read_vault_theme_css(directory.path(), "").expect("rejected"),
            None
        );
        assert_eq!(
            read_css_snippet(directory.path(), "../outside").expect("rejected"),
            None
        );
    }

    #[test]
    fn lists_and_reads_css_snippets_by_stem() {
        let directory = vault();
        let snippets = directory.path().join(".painit/snippets");
        fs::create_dir_all(&snippets).expect("snippets directory");
        fs::write(
            snippets.join("wide-tables.css"),
            "body { --text-normal: #fff; }",
        )
        .expect("snippet");
        fs::write(snippets.join("notes.txt"), "ignored").expect("non-css file");
        fs::create_dir_all(snippets.join("nested.css")).expect("directory with css name");

        assert_eq!(
            list_css_snippets(directory.path()).expect("list snippets"),
            vec!["wide-tables".to_owned()]
        );
        assert_eq!(
            read_css_snippet(directory.path(), "wide-tables")
                .expect("read snippet")
                .as_deref(),
            Some("body { --text-normal: #fff; }")
        );
        assert_eq!(
            read_css_snippet(directory.path(), "missing").expect("missing snippet"),
            None
        );
    }
}
