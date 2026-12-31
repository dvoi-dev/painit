//! Offline plugin authoring commands: `painit plugin new` and
//! `painit plugin install`.
//!
//! Unlike the agent query commands, these work without a running painit
//! window: they write a scaffold folder or install a plugin package into a
//! vault folder directly.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use painit_core::PluginId;

use super::{plugin_scaffold, target, write_stdout};
use crate::backend::install_plugin_source;

/// Runs `painit plugin ...`.
///
/// Returns `None` when the first argument is not `plugin`, so the caller
/// continues with the normal launch path.
pub(crate) fn run_subcommand(args: &[OsString]) -> Option<anyhow::Result<()>> {
    let first = args.first()?.to_string_lossy();
    if first != "plugin" {
        return None;
    }
    Some(run_plugin(args.get(1..).unwrap_or_default()))
}

fn run_plugin(args: &[OsString]) -> anyhow::Result<()> {
    let Some(first) = args.first() else {
        return write_stdout(&usage());
    };
    let command = first.to_string_lossy();
    let rest = args.get(1..).unwrap_or_default();
    match command.as_ref() {
        "-h" | "--help" | "help" => write_stdout(&usage()),
        "new" => run_new(rest),
        "install" => run_install(rest),
        other => Err(anyhow::anyhow!(
            "unknown plugin command `{other}`; try `painit plugin --help`"
        )),
    }
}

#[derive(Debug, Default)]
struct Parsed {
    vault: Option<String>,
    tier: Option<String>,
    kind: Option<String>,
    id: Option<String>,
    name: Option<String>,
    help: bool,
    positionals: Vec<String>,
}

fn parse(args: &[OsString], command: &str, value_options: &[&str]) -> Result<Parsed, String> {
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
        if !literal && value.starts_with('-') && value != "-" {
            let (name, inline) = match value.split_once('=') {
                Some((name, inline)) => (name.to_owned(), Some(inline.to_owned())),
                None => (value.clone().into_owned(), None),
            };
            if !value_options.contains(&name.as_str()) {
                return Err(format!(
                    "unknown {command} option `{name}`; try `painit plugin {command} --help`"
                ));
            }
            let option_value = match inline {
                Some(inline) => inline,
                None => iterator
                    .next()
                    .ok_or_else(|| format!("{name} needs a value"))?
                    .to_string_lossy()
                    .into_owned(),
            };
            let option_value = option_value.trim().to_owned();
            if option_value.is_empty() {
                return Err(format!("{name} needs a value"));
            }
            match name.as_str() {
                "--vault" => parsed.vault = Some(option_value),
                "--tier" => parsed.tier = Some(option_value),
                "--kind" => parsed.kind = Some(option_value),
                "--id" => parsed.id = Some(option_value),
                "--name" => parsed.name = Some(option_value),
                _ => {}
            }
            continue;
        }
        parsed.positionals.push(value.into_owned());
    }
    Ok(parsed)
}

fn run_new(args: &[OsString]) -> anyhow::Result<()> {
    let parsed =
        parse(args, "new", &["--tier", "--kind", "--id", "--name"]).map_err(anyhow::Error::msg)?;
    if parsed.help {
        return write_stdout(&new_usage());
    }
    let [folder] = parsed.positionals.as_slice() else {
        anyhow::bail!("`painit plugin new` needs one folder path; try `painit plugin new --help`");
    };
    let target_folder = target::absolute(Path::new(folder));
    let folder_name = target_folder
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow::anyhow!("`{folder}` does not name a plugin folder"))?;
    let kind = plugin_scaffold::ScaffoldKind::parse(parsed.tier.as_deref(), parsed.kind.as_deref())
        .map_err(anyhow::Error::msg)?;
    let id = match parsed.id.as_deref() {
        Some(value) => PluginId::new(value)
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .to_string(),
        None => plugin_scaffold::derive_plugin_id(folder_name).map_err(anyhow::Error::msg)?,
    };
    let display_name = parsed.name.as_deref().map_or_else(
        || plugin_scaffold::derive_display_name(&id),
        |value| value.trim().to_owned(),
    );
    let spec = plugin_scaffold::ScaffoldSpec {
        id: id.clone(),
        display_name,
        kind,
    };
    let files =
        plugin_scaffold::write_scaffold(&target_folder, &spec).map_err(anyhow::Error::msg)?;
    write_stdout(&format!(
        "Created plugin `{id}` in {}\nFiles: {}\nNext: painit plugin install {} --vault <vault>\n",
        target_folder.display(),
        files.join(", "),
        target_folder.display()
    ))
}

fn run_install(args: &[OsString]) -> anyhow::Result<()> {
    let parsed = parse(args, "install", &["--vault"]).map_err(anyhow::Error::msg)?;
    if parsed.help {
        return write_stdout(&install_usage());
    }
    let [source] = parsed.positionals.as_slice() else {
        anyhow::bail!(
            "`painit plugin install` needs a folder, ZIP archive, or URL; try `painit plugin install --help`"
        );
    };
    let vault = resolve_vault(parsed.vault.as_deref())?;
    let installed = install_plugin_source(&vault, source, None)
        .with_context(|| format!("could not install plugin into `{}`", vault.display()))?;
    let verb = if installed.updated {
        "Updated"
    } else {
        "Installed"
    };
    write_stdout(&format!(
        "{verb} plugin {} ({}) in {}\n",
        installed.name,
        installed.id,
        vault.display()
    ))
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

/// The top-level help block for the plugin authoring commands.
pub(crate) fn usage() -> String {
    format!(
        "{} plugin commands (offline, no running window needed):\n\
         \n\
         \u{20} painit plugin new [options] <folder>         create a plugin scaffold in <folder>\n\
         \u{20} painit plugin install [options] <source>     install a plugin folder, ZIP archive, or URL\n\
         \n\
         Run a command with --help for its options.\n",
        args_version()
    )
}

fn args_version() -> String {
    format!("painit {}", env!("PAINIT_VERSION"))
}

fn new_usage() -> String {
    "painit plugin new\n\
     \n\
     Usage:\n\
     \u{20} painit plugin new [options] <folder>\n\
     \n\
     Creates a plugin folder with plugin.toml, a starter entry file, and a README.\n\
     The folder must not exist yet.\n\
     \n\
     Options:\n\
     \u{20} --tier <tier>  declarative (default) or wasm\n\
     \u{20} --kind <kind>  snippets (default), theme, or keymap for declarative plugins\n\
     \u{20} --id <id>      Plugin id (default: derived from the folder name)\n\
     \u{20} --name <name>  Display name (default: derived from the plugin id)\n\
     \u{20} -h, --help     Print this help\n"
        .to_owned()
}

fn install_usage() -> String {
    "painit plugin install\n\
     \n\
     Usage:\n\
     \u{20} painit plugin install [options] <source>\n\
     \n\
     Installs or updates a plugin into the vault's .painit/plugins/<id>/ folder.\n\
     <source> is a plugin folder, a .zip archive, or an http(s) URL to a .zip archive.\n\
     Installing a plugin id that is already present replaces that vault-local copy.\n\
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
    fn parses_value_options_and_positionals() {
        let parsed = parse(
            &args(&[
                "--tier=wasm",
                "--name",
                "My Plugin",
                "--id",
                "com.example.a",
                "out",
            ]),
            "new",
            &["--tier", "--kind", "--id", "--name"],
        )
        .expect("parse");
        assert_eq!(parsed.tier.as_deref(), Some("wasm"));
        assert_eq!(parsed.name.as_deref(), Some("My Plugin"));
        assert_eq!(parsed.id.as_deref(), Some("com.example.a"));
        assert_eq!(parsed.positionals, ["out"]);
    }

    #[test]
    fn rejects_unknown_options_and_missing_values() {
        let unknown = parse(&args(&["--bogus"]), "install", &["--vault"]).expect_err("refused");
        assert!(unknown.contains("unknown install option"), "{unknown}");
        let missing = parse(&args(&["--vault"]), "install", &["--vault"]).expect_err("refused");
        assert!(missing.contains("--vault needs a value"), "{missing}");
    }

    #[test]
    fn leaves_other_subcommands_to_the_launch_path() {
        assert!(run_subcommand(&args(&["search"])).is_none());
        assert!(run_subcommand(&args(&["--vault", "/vault"])).is_none());
    }

    #[test]
    fn usages_name_the_real_commands() {
        assert!(usage().contains("painit plugin new"));
        assert!(usage().contains("painit plugin install"));
        assert!(new_usage().starts_with("painit plugin new\n"));
        assert!(install_usage().starts_with("painit plugin install\n"));
    }

    #[test]
    fn new_creates_a_valid_plugin_folder() {
        let workspace = tempfile::tempdir().expect("temp dir");
        let folder = workspace.path().join("journal-snippets");
        run_new(&args(&[folder.to_str().expect("utf8 path")])).expect("scaffold");
        assert!(folder.join("plugin.toml").is_file());
        assert!(folder.join("README.md").is_file());
        let descriptor = painit_plugin_host::load_descriptor(&folder.join("plugin.toml"))
            .expect("valid scaffold manifest");
        assert_eq!(descriptor.id().as_str(), "journal-snippets");
    }

    #[test]
    fn new_creates_a_wasm_plugin_with_a_compiled_component() {
        let workspace = tempfile::tempdir().expect("temp dir");
        let folder = workspace.path().join("hello-plugin");
        run_new(&args(&[
            folder.to_str().expect("utf8 path"),
            "--tier",
            "wasm",
            "--name",
            "Hello Plugin",
        ]))
        .expect("scaffold wasm plugin");
        let descriptor = painit_plugin_host::load_descriptor(&folder.join("plugin.toml"))
            .expect("valid wasm scaffold manifest");
        assert_eq!(descriptor.tier(), painit_plugin_host::PluginTier::Wasm);
        assert_eq!(descriptor.manifest().name, "Hello Plugin");
        assert!(folder.join("component.wat").is_file());
        assert!(folder.join("component.wasm").is_file());
    }

    #[test]
    fn install_accepts_a_folder_and_a_zip_archive() {
        let workspace = tempfile::tempdir().expect("temp dir");
        let vault = workspace.path().join("vault");
        painit_platform::VaultLayout::create(&vault).expect("create vault");
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins/theme");

        run_install(&args(&[
            "--vault",
            vault.to_str().expect("utf8 vault"),
            fixture.to_str().expect("utf8 fixture"),
        ]))
        .expect("install folder");
        let installed = vault.join(".painit/plugins/com.example.nord/plugin.toml");
        assert!(installed.is_file());

        let archive = workspace.path().join("nord.zip");
        let mut writer = painit_core::backup::ZipWriter::new(Vec::new());
        for name in ["plugin.toml", "theme.toml"] {
            let bytes = std::fs::read(fixture.join(name)).expect("fixture file");
            writer.add_file(name, &bytes).expect("add zip entry");
        }
        let bytes = writer.finish().expect("finish zip");
        std::fs::write(&archive, bytes).expect("write zip");

        let second = workspace.path().join("second-vault");
        painit_platform::VaultLayout::create(&second).expect("create second vault");
        run_install(&args(&[
            "--vault",
            second.to_str().expect("utf8 vault"),
            archive.to_str().expect("utf8 archive"),
        ]))
        .expect("install zip");
        assert!(
            second
                .join(".painit/plugins/com.example.nord/plugin.toml")
                .is_file()
        );
    }
}
