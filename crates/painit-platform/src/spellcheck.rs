//! Hunspell dictionary discovery and reads.
//!
//! Dictionaries are pairs of `<id>.aff` and `<id>.dic` files. They are looked
//! up in the vault's configuration directory first, then the user's Hunspell
//! directories, then the system directories. The first directory that has a
//! given id wins, so a vault can pin its own copy of a language.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use directories::BaseDirs;
use painit_core::spellcheck::{DictionaryFiles, DictionaryInfo, dictionary_name};

use crate::error::PlatformError;
use crate::fs_vault::VaultLayout;

/// Directory inside the vault's configuration directory that holds
/// vault-local dictionaries.
pub const DICTIONARIES_DIRECTORY: &str = "dictionaries";

/// Largest `.aff` or `.dic` file accepted, in bytes.
pub const MAX_DICTIONARY_BYTES: u64 = 32 * 1024 * 1024;

/// One discovered Hunspell dictionary and the files behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellcheckDictionary {
    /// Public description of the dictionary.
    pub info: DictionaryInfo,
    /// Path to the `.aff` file.
    pub aff: PathBuf,
    /// Path to the `.dic` file.
    pub dic: PathBuf,
}

/// Lists the Hunspell dictionaries available to a vault.
///
/// A missing or unreadable directory is skipped. The result is sorted by id
/// and contains at most one entry per id.
#[must_use]
pub fn discover_spellcheck_dictionaries(vault_root: Option<&Path>) -> Vec<SpellcheckDictionary> {
    let dirs = candidate_directories(vault_root);
    discover_in_directories(&dirs)
}

/// Reads the `.aff` and `.dic` files of the dictionary `id`.
///
/// Returns `Ok(None)` when no dictionary with that id is installed.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when a file cannot be read and
/// [`PlatformError::VaultPathEscape`] when a vault-local dictionary escapes
/// the vault.
pub fn read_spellcheck_dictionary(
    vault_root: Option<&Path>,
    id: &str,
) -> Result<Option<DictionaryFiles>, PlatformError> {
    let Some(dictionary) = discover_spellcheck_dictionaries(vault_root)
        .into_iter()
        .find(|dictionary| dictionary.info.id == id)
    else {
        return Ok(None);
    };
    if let Some(root) = vault_root
        && let Ok(layout) = VaultLayout::new(root)
        && dictionary.aff.starts_with(layout.root())
    {
        layout.ensure_inside(&dictionary.aff)?;
        layout.ensure_inside(&dictionary.dic)?;
    }
    let aff = read_bounded(&dictionary.aff)?;
    let dic = read_bounded(&dictionary.dic)?;
    Ok(Some(DictionaryFiles { aff, dic }))
}

/// Picks the dictionary matching the system locale, or the first available.
#[must_use]
pub fn default_spellcheck_language(available: &[DictionaryInfo]) -> Option<String> {
    let locale = system_locale();
    match_locale(locale.as_deref(), available)
}

/// Matches a locale such as `en_US.UTF-8` against the available dictionaries.
fn match_locale(locale: Option<&str>, available: &[DictionaryInfo]) -> Option<String> {
    let locale = locale
        .map(normalize_locale)
        .filter(|locale| !locale.is_empty());
    if let Some(locale) = &locale {
        if let Some(exact) = available
            .iter()
            .find(|dictionary| dictionary.id.eq_ignore_ascii_case(locale))
        {
            return Some(exact.id.clone());
        }
        let language = locale.split('_').next().unwrap_or(locale);
        if let Some(same_language) = available.iter().find(|dictionary| {
            dictionary
                .id
                .split('_')
                .next()
                .is_some_and(|id_language| id_language.eq_ignore_ascii_case(language))
        }) {
            return Some(same_language.id.clone());
        }
    }
    available.first().map(|dictionary| dictionary.id.clone())
}

/// Reads the first non-empty locale environment variable.
fn system_locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find_map(|value| {
            value
                .split(':')
                .map(str::trim)
                .find(|part| !part.is_empty())
                .map(ToOwned::to_owned)
        })
}

/// Normalizes a POSIX locale to a Hunspell id: `en_US.UTF-8` becomes `en_US`.
fn normalize_locale(locale: &str) -> String {
    let locale = locale.split('@').next().unwrap_or(locale);
    let locale = locale.split('.').next().unwrap_or(locale);
    locale.replace('-', "_")
}

/// Builds the ordered list of directories to search.
fn candidate_directories(vault_root: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(root) = vault_root
        && let Ok(layout) = VaultLayout::new(root)
        && let Ok(config) = layout.config_dir()
    {
        let local = config.join(DICTIONARIES_DIRECTORY);
        if layout.ensure_inside(&local).is_ok() {
            dirs.push(local);
        }
    }
    if let Some(base) = BaseDirs::new() {
        let home = base.home_dir();
        dirs.push(home.join(".local/share/hunspell"));
        dirs.push(home.join(".local/share/myspell"));
        dirs.push(home.join(".hunspell"));
        dirs.push(home.join("Library/Spelling"));
        dirs.push(base.data_dir().join("hunspell"));
        dirs.push(base.data_dir().join("myspell"));
    }
    dirs.push(PathBuf::from("/usr/share/hunspell"));
    dirs.push(PathBuf::from("/usr/share/myspell"));
    dirs.push(PathBuf::from("/usr/share/myspell/dicts"));
    dirs.push(PathBuf::from("/usr/local/share/hunspell"));
    dirs.push(PathBuf::from("/usr/local/share/myspell"));
    dirs.push(PathBuf::from("/Library/Spelling"));
    dirs.push(PathBuf::from("/System/Library/Spelling"));
    if let Ok(data_dirs) = std::env::var("XDG_DATA_DIRS") {
        for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
            dirs.push(Path::new(dir).join("hunspell"));
            dirs.push(Path::new(dir).join("myspell"));
        }
    }
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    dirs
}

/// Scans `dirs` in order, keeping the first dictionary for each id.
fn discover_in_directories(dirs: &[PathBuf]) -> Vec<SpellcheckDictionary> {
    let mut found: BTreeMap<String, SpellcheckDictionary> = BTreeMap::new();
    for dir in dirs {
        for dictionary in dictionaries_in_directory(dir) {
            found
                .entry(dictionary.info.id.clone())
                .or_insert(dictionary);
        }
    }
    found.into_values().collect()
}

/// Lists the dictionaries in one directory.
fn dictionaries_in_directory(dir: &Path) -> Vec<SpellcheckDictionary> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !has_extension(&path, "aff") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if stem.is_empty() || stem.starts_with('.') {
            continue;
        }
        let dic = path.with_extension("dic");
        if !fs::metadata(&path).is_ok_and(|metadata| metadata.is_file())
            || !fs::metadata(&dic).is_ok_and(|metadata| metadata.is_file())
        {
            continue;
        }
        let id = stem.to_owned();
        out.push(SpellcheckDictionary {
            info: DictionaryInfo {
                name: dictionary_name(&id),
                id,
            },
            aff: path,
            dic,
        });
    }
    out
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

/// Reads a dictionary file, refusing files above [`MAX_DICTIONARY_BYTES`].
fn read_bounded(path: &Path) -> Result<Vec<u8>, PlatformError> {
    let metadata = fs::metadata(path)
        .map_err(|error| PlatformError::io("read dictionary metadata", &error))?;
    if metadata.len() > MAX_DICTIONARY_BYTES {
        return Err(PlatformError::Io {
            context: "read dictionary file",
            message: format!(
                "{} is larger than the {} byte limit",
                path.display(),
                MAX_DICTIONARY_BYTES
            ),
        });
    }
    fs::read(path).map_err(|error| PlatformError::io("read dictionary file", &error))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use painit_core::spellcheck::DictionaryInfo;

    use super::{
        DICTIONARIES_DIRECTORY, default_spellcheck_language, discover_in_directories,
        discover_spellcheck_dictionaries, match_locale, normalize_locale,
        read_spellcheck_dictionary,
    };

    fn write_dictionary(dir: &Path, id: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(format!("{id}.aff")), "SET UTF-8\n").unwrap();
        fs::write(dir.join(format!("{id}.dic")), "1\nword\n").unwrap();
    }

    #[test]
    fn discovery_prefers_earlier_directories_and_sorts_by_id() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        write_dictionary(&first, "en_US");
        write_dictionary(&first, "de_DE");
        write_dictionary(&second, "en_US");
        write_dictionary(&second, "fr_FR");
        let found = discover_in_directories(&[first.clone(), second.clone()]);
        let ids: Vec<&str> = found.iter().map(|d| d.info.id.as_str()).collect();
        assert_eq!(ids, ["de_DE", "en_US", "fr_FR"]);
        let english = found.iter().find(|d| d.info.id == "en_US").unwrap();
        assert_eq!(english.aff, first.join("en_US.aff"));
        assert_eq!(english.info.name, "English (United States)");
    }

    #[test]
    fn a_missing_dic_file_is_ignored() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("dicts");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("en_US.aff"), "SET UTF-8\n").unwrap();
        assert!(discover_in_directories(&[dir]).is_empty());
    }

    #[test]
    fn vault_dictionaries_are_discovered_and_read() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join(".painit").join(DICTIONARIES_DIRECTORY);
        write_dictionary(&dir, "xx_YY");
        let found = discover_spellcheck_dictionaries(Some(root));
        assert!(found.iter().any(|d| d.info.id == "xx_YY"));
        let files = read_spellcheck_dictionary(Some(root), "xx_YY")
            .unwrap()
            .expect("vault dictionary");
        assert_eq!(files.aff, b"SET UTF-8\n");
        assert_eq!(files.dic, b"1\nword\n");
        assert!(
            read_spellcheck_dictionary(Some(root), "missing")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn locales_normalize_and_match_language_prefixes() {
        assert_eq!(normalize_locale("en_US.UTF-8"), "en_US");
        assert_eq!(normalize_locale("de-DE@euro"), "de_DE");
        let available = vec![
            DictionaryInfo {
                id: "de_DE".to_owned(),
                name: "German (Germany)".to_owned(),
            },
            DictionaryInfo {
                id: "en_GB".to_owned(),
                name: "English (United Kingdom)".to_owned(),
            },
        ];
        assert_eq!(
            match_locale(Some("en_GB.UTF-8"), &available).as_deref(),
            Some("en_GB")
        );
        assert_eq!(
            match_locale(Some("en_US.UTF-8"), &available).as_deref(),
            Some("en_GB")
        );
        assert_eq!(
            match_locale(Some("de_AT"), &available).as_deref(),
            Some("de_DE")
        );
        assert_eq!(
            match_locale(Some("ja_JP"), &available).as_deref(),
            Some("de_DE")
        );
        assert_eq!(match_locale(None, &available).as_deref(), Some("de_DE"));
        assert_eq!(match_locale(None, &[]), None);
    }

    #[test]
    fn default_language_uses_the_system_locale_when_available() {
        let available = vec![DictionaryInfo {
            id: "en_US".to_owned(),
            name: "English (United States)".to_owned(),
        }];
        assert_eq!(
            default_spellcheck_language(&available).as_deref(),
            Some("en_US")
        );
    }
}
