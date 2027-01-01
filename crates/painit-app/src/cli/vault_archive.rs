//! Offline vault archive commands: `painit backup`, `painit restore`, and
//! `painit export-html`.
//!
//! Unlike the agent query commands, these work without a running painit
//! window: they read the vault folder directly.

use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::Context as _;

use super::{target, write_stdout};

/// Runs `backup`, `restore`, or `export-html`.
///
/// Returns `None` when the first argument is not one of these commands, so the
/// caller continues with the normal launch path.
pub(crate) fn run_subcommand(args: &[OsString]) -> Option<anyhow::Result<()>> {
    let first = args.first()?.to_string_lossy();
    let rest = args.get(1..).unwrap_or_default();
    match first.as_ref() {
        "backup" => Some(run_backup(rest)),
        "restore" => Some(run_restore(rest)),
        "export-html" => Some(run_export(rest)),
        _ => None,
    }
}

#[derive(Debug, Default)]
struct Parsed {
    vault: Option<String>,
    help: bool,
    positionals: Vec<String>,
}

fn parse(args: &[OsString], command: &str) -> Result<Parsed, String> {
    let mut parsed = Parsed::default();
    let mut literal = false;
    let mut iterator = args.iter();
    while let Some(argument) = iterator.next() {
        let value = argument.to_string_lossy();
        if !literal && value == "--" {
            literal = true;
            continue;
        }
        if !literal && (value == "-h" || value == "--help") {
            parsed.help = true;
            continue;
        }
        if !literal && let Some(inline) = value.strip_prefix("--vault=") {
            if inline.trim().is_empty() {
                return Err("--vault needs a folder path".to_owned());
            }
            parsed.vault = Some(inline.to_owned());
            continue;
        }
        if !literal && value == "--vault" {
            let next = iterator
                .next()
                .ok_or_else(|| "--vault needs a folder path".to_owned())?;
            let next = next.to_string_lossy().into_owned();
            if next.trim().is_empty() {
                return Err("--vault needs a folder path".to_owned());
            }
            parsed.vault = Some(next);
            continue;
        }
        if !literal && value.starts_with('-') && value != "-" {
            return Err(format!(
                "unknown {command} option `{value}`; try `painit {command} --help`"
            ));
        }
        parsed.positionals.push(value.into_owned());
    }
    Ok(parsed)
}

fn resolve_vault(given: Option<&str>) -> anyhow::Result<PathBuf> {
    let raw = match given {
        Some(value) => PathBuf::from(value),
        None => match std::env::var_os("PAINIT_VAULT") {
            Some(value) => PathBuf::from(value),
            None => std::env::current_dir().context("could not determine the current folder")?,
        },
    };
    let resolved = target::resolve(&raw).map_err(anyhow::Error::msg)?;
    Ok(resolved.vault().to_path_buf())
}

fn run_backup(args: &[OsString]) -> anyhow::Result<()> {
    let parsed = parse(args, "backup").map_err(anyhow::Error::msg)?;
    if parsed.help {
        return write_stdout(&backup_usage());
    }
    let [archive] = parsed.positionals.as_slice() else {
        anyhow::bail!("`painit backup` needs one archive path; try `painit backup --help`");
    };
    let vault = resolve_vault(parsed.vault.as_deref())?;
    let archive = target::absolute(std::path::Path::new(archive));
    let summary = painit_platform::create_backup(&vault, &archive)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("could not back up `{}`", vault.display()))?;
    write_stdout(&format!(
        "Backed up {} to {}{}\n",
        count_label(summary.files, "file", "files"),
        archive.display(),
        skipped_suffix(summary.skipped)
    ))
}

fn run_restore(args: &[OsString]) -> anyhow::Result<()> {
    let parsed = parse(args, "restore").map_err(anyhow::Error::msg)?;
    if parsed.help {
        return write_stdout(&restore_usage());
    }
    let [archive, target_folder] = parsed.positionals.as_slice() else {
        anyhow::bail!(
            "`painit restore` needs an archive path and a folder; try `painit restore --help`"
        );
    };
    let archive = target::absolute(std::path::Path::new(archive));
    let target_folder = target::absolute(std::path::Path::new(target_folder));
    let summary = painit_platform::restore_backup(&archive, &target_folder)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("could not restore `{}`", archive.display()))?;
    write_stdout(&format!(
        "Restored {} into {}\n",
        count_label(summary.files, "file", "files"),
        target_folder.display()
    ))
}

fn run_export(args: &[OsString]) -> anyhow::Result<()> {
    let parsed = parse(args, "export-html").map_err(anyhow::Error::msg)?;
    if parsed.help {
        return write_stdout(&export_usage());
    }
    let [target_folder] = parsed.positionals.as_slice() else {
        anyhow::bail!(
            "`painit export-html` needs one output folder; try `painit export-html --help`"
        );
    };
    let vault = resolve_vault(parsed.vault.as_deref())?;
    let target_folder = target::absolute(std::path::Path::new(target_folder));
    let input = painit_platform::read_vault_export_input(&vault)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("could not read `{}`", vault.display()))?;
    let pages = painit_ui::render_vault_export(&input);
    let summary =
        painit_platform::write_vault_export(&vault, &target_folder, &pages, &input.attachments)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("could not export to `{}`", target_folder.display()))?;
    write_stdout(&format!(
        "Exported {} and {} to {}{}\n",
        count_label(summary.pages, "page", "pages"),
        count_label(summary.attachments, "attachment", "attachments"),
        target_folder.display(),
        skipped_suffix(summary.skipped)
    ))
}

fn count_label(count: usize, singular: &'static str, plural: &'static str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

/// Names entries an archive had to leave out, or nothing when all fit.
fn skipped_suffix(skipped: usize) -> String {
    if skipped == 0 {
        String::new()
    } else {
        format!(", skipped {}", count_label(skipped, "entry", "entries"))
    }
}

/// The top-level help block for the offline vault archive commands.
pub(crate) fn usage() -> String {
    format!(
        "{} archive commands (offline, no running window needed):\n\
         \n\
         \u{20} painit backup [options] <archive.zip>     back up the vault to a ZIP file outside it\n\
         \u{20} painit restore <archive.zip> <folder>      restore a backup into a missing or empty folder\n\
         \u{20} painit export-html [options] <folder>     export the whole vault as static HTML pages\n\
         \n\
         backup and export-html take --vault <folder>; without it they use PAINIT_VAULT, and\n\
         otherwise the current folder. Each command prints a one-line summary. Run a command\n\
         with --help for its options.\n",
        args_version()
    )
}

fn args_version() -> String {
    format!("painit {}", env!("PAINIT_VERSION"))
}

fn backup_usage() -> String {
    "painit backup\n\
     \n\
     Usage:\n\
     \u{20} painit backup [options] <archive.zip>\n\
     \n\
     Writes every regular file of the vault into a ZIP archive outside the vault.\n\
     `.git`, `.trash`, and symbolic links are left out.\n\
     \n\
     Options:\n\
     \u{20} --vault <folder>  Vault folder (default: PAINIT_VAULT, else the current folder)\n\
     \u{20} -h, --help        Print this help\n"
        .to_owned()
}

fn restore_usage() -> String {
    "painit restore\n\
     \n\
     Usage:\n\
     \u{20} painit restore <archive.zip> <folder>\n\
     \n\
     Restores a backup into a folder that is missing or empty. Entry paths are\n\
     checked, so an archive cannot write outside the target folder.\n\
     \n\
     Options:\n\
     \u{20} -h, --help  Print this help\n"
        .to_owned()
}

fn export_usage() -> String {
    "painit export-html\n\
     \n\
     Usage:\n\
     \u{20} painit export-html [options] <folder>\n\
     \n\
     Writes every visible Markdown note as an HTML page in <folder>, copies\n\
     attachments, and rewrites links between notes. The folder must be missing\n\
     or empty.\n\
     \n\
     Options:\n\
     \u{20} --vault <folder>  Vault folder (default: PAINIT_VAULT, else the current folder)\n\
     \u{20} -h, --help        Print this help\n"
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_vault_option_and_positionals() {
        let parsed = parse(&args(&["--vault", "/vault", "out.zip"]), "backup").expect("parse");
        assert_eq!(parsed.vault.as_deref(), Some("/vault"));
        assert_eq!(parsed.positionals, ["out.zip"]);
        let inline = parse(&args(&["--vault=/vault", "out.zip"]), "backup").expect("parse");
        assert_eq!(inline.vault.as_deref(), Some("/vault"));
        let help = parse(&args(&["--help"]), "backup").expect("parse");
        assert!(help.help);
    }

    #[test]
    fn rejects_unknown_options_and_missing_values() {
        let unknown = parse(&args(&["--bogus"]), "backup").expect_err("refused");
        assert!(unknown.contains("unknown backup option"), "{unknown}");
        let missing = parse(&args(&["--vault"]), "backup").expect_err("refused");
        assert!(missing.contains("--vault needs a folder path"), "{missing}");
    }

    #[test]
    fn leaves_other_subcommands_to_the_launch_path() {
        assert!(run_subcommand(&args(&["search"])).is_none());
        assert!(run_subcommand(&args(&["--vault", "/vault"])).is_none());
    }

    #[test]
    fn per_command_help_uses_the_real_command_names() {
        assert!(backup_usage().starts_with("painit backup\n"));
        assert!(restore_usage().starts_with("painit restore\n"));
        assert!(export_usage().starts_with("painit export-html\n"));
        let backup = backup_usage();
        assert!(backup.contains("every regular file"), "{backup}");
        assert!(backup.contains("symbolic links"), "{backup}");
    }
}
