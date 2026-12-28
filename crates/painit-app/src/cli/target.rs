//! What a path argument names: a vault, or a file in one.
//!
//! A folder argument is a vault. A file is what a file manager hands over
//! (the desktop entry claims `text/markdown`) or what shell completion
//! produces, so the app opens the vault that holds the note and then the note.
//! The vault of a file is the nearest folder above it with a `.painit` in it,
//! a legacy config directory accepted too; failing that, the file's own folder,
//! since any folder is a vault and that is the answer a person opening a loose
//! note wants.

use std::path::{Path, PathBuf};

use painit_core::PlatformPaths as _;
use painit_core::settings::DEFAULT_CONFIG_DIR;

/// A resolved path argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The folder itself.
    Vault(PathBuf),
    /// A file, with the vault that holds it and its vault-relative path.
    File {
        /// The vault folder.
        vault: PathBuf,
        /// Vault-relative path, `/` separated.
        path: String,
    },
}

impl Target {
    /// The vault this target opens.
    #[must_use]
    pub fn vault(&self) -> &Path {
        match self {
            Self::Vault(path) => path,
            Self::File { vault, .. } => vault,
        }
    }

    /// The note to open after the vault, when the target is a file.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        match self {
            Self::Vault(_) => None,
            Self::File { path, .. } => Some(path),
        }
    }
}

/// Resolves one path argument against the remembered vaults.
///
/// # Errors
///
/// Returns a diagnostic when the path does not exist or cannot be made
/// relative to its vault.
pub fn resolve(given: &Path) -> Result<Target, String> {
    resolve_with(given, &known_vaults())
}

/// [`resolve`] against a given list of vaults, so a test never reads the
/// developer's own environment.
///
/// # Errors
///
/// Returns a diagnostic when the path does not exist or cannot be made
/// relative to its vault.
pub fn resolve_with(given: &Path, known: &[PathBuf]) -> Result<Target, String> {
    resolve_within(given, known, None)
}

/// [`resolve_with`] with an optional ceiling for the ancestor vault search, so
/// tests do not depend on a `.painit` or `.obsidian` folder above their
/// temporary directory.
fn resolve_within(
    given: &Path,
    known: &[PathBuf],
    ceiling: Option<&Path>,
) -> Result<Target, String> {
    let path = absolute(given);
    let metadata =
        std::fs::metadata(&path).map_err(|error| format!("{}: {error}", given.display()))?;
    if metadata.is_dir() {
        return Ok(Target::Vault(path));
    }
    let vault = vault_of(&path, known, ceiling)
        .ok_or_else(|| format!("{}: no folder above it to open as a vault", given.display()))?;
    let relative = path
        .strip_prefix(&vault)
        .map_err(|_| format!("{} is not inside {}", given.display(), vault.display()))?;
    Ok(Target::File {
        vault,
        path: slashed(relative),
    })
}

/// The vaults the environment remembers, or an empty list.
#[must_use]
pub fn known_vaults() -> Vec<PathBuf> {
    let mut vaults = Vec::new();
    if let Some(path) = std::env::var_os("PAINIT_VAULT") {
        vaults.push(absolute(Path::new(&path)));
    }
    for key in ["PAINIT_RECENT_VAULTS", "PAINIT_VAULTS"] {
        let Some(value) = std::env::var_os(key) else {
            continue;
        };
        for entry in std::env::split_paths(&value) {
            if !entry.as_os_str().is_empty() {
                vaults.push(absolute(&entry));
            }
        }
    }
    if let Ok(paths) = painit_platform::PlatformPaths::detect()
        && let Ok(config_dir) = paths.config_dir()
    {
        for entry in painit_platform::load_recent_vaults(&config_dir).recent() {
            if !vaults.contains(entry) {
                vaults.push(entry.clone());
            }
        }
    }
    vaults
}

/// A remembered vault whose folder name is `name`.
#[must_use]
pub fn vault_named(name: &str) -> Option<PathBuf> {
    known_vaults().into_iter().find(|vault| {
        vault
            .file_name()
            .is_some_and(|folder| folder.to_string_lossy().eq_ignore_ascii_case(name))
    })
}

/// The vault a file belongs to.
fn vault_of(file: &Path, known: &[PathBuf], ceiling: Option<&Path>) -> Option<PathBuf> {
    let parents = || {
        file.ancestors()
            .skip(1)
            .take_while(|directory| ceiling.is_none_or(|ceiling| directory.starts_with(ceiling)))
    };
    if let Some(root) = parents().find(|directory| is_vault(directory)) {
        return Some(root.to_path_buf());
    }
    if let Some(root) =
        parents().find(|directory| known.iter().any(|entry| same_folder(entry, directory)))
    {
        return Some(root.to_path_buf());
    }
    parents().next().map(Path::to_path_buf)
}

/// Whether a folder carries a recognized vault configuration directory.
fn is_vault(folder: &Path) -> bool {
    folder.join(DEFAULT_CONFIG_DIR).is_dir() || folder.join(".obsidian").is_dir()
}

/// `path` as an absolute path, without resolving symbolic links: a vault
/// reached through a link is that vault by the path the person used.
#[must_use]
pub fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    }
}

/// A vault-relative path with `/` separators and original case.
fn slashed(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn same_folder(left: &Path, right: &Path) -> bool {
    if cfg!(target_os = "windows") {
        left.to_string_lossy().to_lowercase() == right.to_string_lossy().to_lowercase()
    } else {
        left == right
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, resolve_within};
    use std::path::{Path, PathBuf};

    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("a temp dir")
    }

    /// Resolves inside `root`, so an ancestor `.painit` or `.obsidian` folder
    /// above the temporary directory cannot change the answer.
    fn resolve_with(root: &Path, given: &Path, known: &[PathBuf]) -> Result<Target, String> {
        resolve_within(given, known, Some(root))
    }

    #[test]
    fn a_folder_is_a_vault() {
        let directory = tempdir();
        assert_eq!(
            resolve_with(directory.path(), directory.path(), &[]).expect("resolves"),
            Target::Vault(directory.path().to_path_buf())
        );
    }

    #[test]
    fn a_file_is_opened_in_the_vault_that_holds_it() {
        let directory = tempdir();
        let vault = directory.path().join("rocks");
        std::fs::create_dir_all(vault.join(".painit")).expect("the config dir");
        std::fs::create_dir_all(vault.join("Igneous")).expect("a folder");
        let note = vault.join("Igneous/Basalt.md");
        std::fs::write(&note, "# Basalt\n").expect("a note");
        assert_eq!(
            resolve_with(directory.path(), &note, &[]).expect("resolves"),
            Target::File {
                vault: vault.clone(),
                path: "Igneous/Basalt.md".into(),
            }
        );

        let deep = vault.join("Igneous/Flows");
        std::fs::create_dir_all(&deep).expect("a folder");
        std::fs::write(deep.join("Pahoehoe.canvas"), "{}").expect("a canvas");
        assert_eq!(
            resolve_with(directory.path(), &deep.join("Pahoehoe.canvas"), &[]).expect("resolves"),
            Target::File {
                vault,
                path: "Igneous/Flows/Pahoehoe.canvas".into(),
            }
        );
    }

    #[test]
    fn a_remembered_vault_takes_a_file_with_no_config_folder() {
        let directory = tempdir();
        let vault = directory.path().join("notes");
        std::fs::create_dir_all(vault.join("Sub")).expect("a folder");
        let note = vault.join("Sub/Alpha.md");
        std::fs::write(&note, "alpha\n").expect("a note");
        assert_eq!(
            resolve_with(directory.path(), &note, std::slice::from_ref(&vault)).expect("resolves"),
            Target::File {
                vault,
                path: "Sub/Alpha.md".into(),
            }
        );
    }

    #[test]
    fn a_loose_note_opens_its_own_folder() {
        let directory = tempdir();
        let note = directory.path().join("Scratch.md");
        std::fs::write(&note, "scratch\n").expect("a note");
        assert_eq!(
            resolve_with(directory.path(), &note, &[]).expect("resolves"),
            Target::File {
                vault: directory.path().to_path_buf(),
                path: "Scratch.md".into(),
            }
        );
    }

    #[test]
    fn a_missing_path_is_an_error() {
        let directory = tempdir();
        let error = resolve_with(directory.path(), &directory.path().join("nowhere"), &[])
            .expect_err("refused");
        assert!(error.contains("nowhere"), "{error}");
    }
}
