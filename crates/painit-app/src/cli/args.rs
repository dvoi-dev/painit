//! Command-line flags, written down once.
//!
//! [`FLAGS`] is the only place a flag, whether it takes a value, and its help
//! text are recorded. [`parse`] consults that table, and [`usage`] prints the
//! same table, so a flag cannot work and be undocumented, or be documented and
//! silently ignored. The parser is strict: an unknown flag, a missing value, or
//! a third positional argument is an error naming the problem.

use std::ffi::OsString;
use std::path::PathBuf;

use painit_ui::StartupRequest;

/// One flag of the command line.
#[derive(Debug, Clone, Copy)]
pub struct Flag {
    /// How it is written, `--` included.
    pub name: &'static str,
    /// A second spelling.
    pub alias: Option<&'static str>,
    /// What its value is called in help text; `None` makes it a switch.
    pub value: Option<&'static str>,
    /// The section it is listed under.
    pub section: &'static str,
    /// One line of help.
    pub help: &'static str,
}

const fn f(
    name: &'static str,
    value: Option<&'static str>,
    section: &'static str,
    help: &'static str,
) -> Flag {
    Flag {
        name,
        alias: None,
        value,
        section,
        help,
    }
}

const fn alias(mut flag: Flag, alias: &'static str) -> Flag {
    flag.alias = Some(alias);
    flag
}

const OPENING: &str = "Opening";
const WINDOW: &str = "The window";
const PLUGIN_DEV: &str = "Plugin development";

/// Every flag, in help order.
pub const FLAGS: &[Flag] = &[
    f(
        "--note",
        Some("<name>"),
        OPENING,
        "Open this note after the vault has indexed: a vault-relative path or a note name, `.md` implied",
    ),
    f(
        "--uri",
        Some("<uri>"),
        OPENING,
        "Act on a `painit://` (or `obsidian://`) URI; a bare argument of either scheme does the same",
    ),
    f(
        "--search",
        Some("<query>"),
        OPENING,
        "Open the Search pane with this query",
    ),
    f(
        "--new-window",
        None,
        WINDOW,
        "Start another painit instead of handing the arguments to the window already showing this vault",
    ),
    alias(f("--help", None, WINDOW, "Print this help"), "-h"),
    alias(f("--version", None, WINDOW, "Print the version"), "-V"),
    f(
        "--dev-plugin",
        Some("<folder>"),
        PLUGIN_DEV,
        "Load and enable a plugin from this folder, and reload it when its files change; repeatable",
    ),
];

/// Parsed command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    /// A vault folder, or a file inside one, resolved by `target::resolve`.
    pub vault: Option<PathBuf>,
    /// A note name passed with `--note`.
    pub note: Option<String>,
    /// A URI passed with `--uri` or as a bare argument.
    pub uri: Option<String>,
    /// A search query.
    pub search: Option<String>,
    /// Plugin folders loaded for development and watched for changes.
    pub dev_plugins: Vec<PathBuf>,
    /// Start a second window instead of handing over.
    pub new_window: bool,
    /// Help was requested.
    pub help: bool,
    /// The version was requested.
    pub version: bool,
}

impl Args {
    /// Whether this run takes part in the one-window-per-vault handover.
    #[cfg(unix)]
    #[must_use]
    pub fn single_instance(&self) -> bool {
        !self.new_window
            && self.dev_plugins.is_empty()
            && !matches!(
                std::env::var("PAINIT_SINGLE_INSTANCE").as_deref(),
                Ok("0" | "no" | "false")
            )
    }

    /// Converts the opening flags into a UI startup request.
    #[must_use]
    pub fn request(&self) -> StartupRequest {
        StartupRequest::new(self.vault.clone(), self.note.clone(), self.search.clone())
    }
}

/// The flag `arg` names, by either spelling.
#[must_use]
pub fn flag(arg: &str) -> Option<&'static Flag> {
    FLAGS
        .iter()
        .find(|flag| flag.name == arg || flag.alias == Some(arg))
}

/// Parses a command line without the program name.
///
/// # Errors
///
/// Returns a diagnostic for an unknown flag, a missing value, or too many
/// positional arguments.
pub fn parse<I, S>(args: I) -> Result<Args, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut out = Args::default();
    let mut positional: Vec<OsString> = Vec::new();
    let mut iterator = args.into_iter().map(Into::into);
    let mut literal = false;
    while let Some(argument) = iterator.next() {
        let text = argument.to_string_lossy().into_owned();
        if !literal && text == "--" {
            literal = true;
            continue;
        }
        if !literal && is_uri(&text) {
            out.uri = Some(text);
            continue;
        }
        if !literal && text.starts_with('-') && text != "-" {
            let (name, inline) = match text.split_once('=') {
                Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
                None => (text.clone(), None),
            };
            let Some(spec) = flag(&name) else {
                return Err(format!("unknown flag {name}; try --help"));
            };
            match (spec.value, inline) {
                (None, Some(_)) => return Err(format!("{} takes no value", spec.name)),
                (None, None) => match spec.name {
                    "--help" => out.help = true,
                    "--version" => out.version = true,
                    "--new-window" => out.new_window = true,
                    _ => {}
                },
                (Some(metavar), Some(value)) => assign(&mut out, spec.name, &value, metavar)?,
                (Some(metavar), None) => {
                    let value = iterator
                        .next()
                        .ok_or_else(|| format!("{} needs {metavar}", spec.name))?;
                    assign(&mut out, spec.name, &value.to_string_lossy(), metavar)?;
                }
            }
            continue;
        }
        positional.push(argument);
    }
    let mut positional = positional.into_iter();
    out.vault = positional.next().map(PathBuf::from);
    out.note = positional
        .next()
        .map(|note| note.to_string_lossy().into_owned())
        .or(out.note);
    if positional.next().is_some() {
        return Err("too many arguments; expected [<vault>] [<note>]".to_owned());
    }
    Ok(out)
}

fn assign(out: &mut Args, name: &str, value: &str, metavar: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() && metavar != "<query>" {
        return Err(format!("{name} needs {metavar}"));
    }
    match name {
        "--note" => out.note = Some(value.to_owned()),
        "--uri" => out.uri = Some(value.to_owned()),
        "--search" => out.search = Some(value.to_owned()),
        "--dev-plugin" => out.dev_plugins.push(PathBuf::from(value)),
        other => return Err(format!("{other} is not a value flag")),
    }
    Ok(())
}

/// Whether `text` names one of the two accepted URI schemes.
#[must_use]
pub fn is_uri(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.starts_with("painit://") || lower.starts_with("obsidian://")
}

/// `painit <version>`.
#[must_use]
pub fn version() -> String {
    format!("painit {}", env!("PAINIT_VERSION"))
}

/// The help text, written from [`FLAGS`].
#[must_use]
pub fn usage() -> String {
    let width = FLAGS
        .iter()
        .map(|flag| flag.name.len() + flag.value.map_or(0, |value| value.len() + 1))
        .max()
        .unwrap_or(16);
    let mut out = format!(
        "{}: a local-first Markdown vault on Obsidian's file format\n\
         \n\
         Usage:\n\
         \u{20} painit [options] [<vault>] [<note>]\n\
         \u{20} painit [options] <file>       a note; its vault is the nearest folder above it\n\
         \u{20}                                      holding .painit or .obsidian\n\
         \u{20} painit [options] painit://open?file=Note\n\
         \n\
         With no vault painit reopens the last vault, or opens the vault chooser when none is\n\
         remembered. A second run on a vault that is already open hands it the note or URI and\n\
         raises its window; --new-window opts out.\n",
        version()
    );
    let mut section = "";
    for flag in FLAGS {
        if flag.section != section {
            section = flag.section;
            out.push('\n');
            out.push_str(section);
            out.push_str(":\n");
        }
        let name = flag.value.map_or_else(
            || flag.name.to_owned(),
            |metavar| format!("{} {metavar}", flag.name),
        );
        let line = format!("  {name:width$}  {}\n", flag.help);
        out.push_str(&line);
        if let Some(alias) = flag.alias {
            let line = format!("  {alias:width$}  The same flag\n");
            out.push_str(&line);
        }
    }
    out.push_str(
        "\nEnvironment:\n\
         \u{20} PAINIT_VAULT              Vault to open when no path argument is given\n\
         \u{20} PAINIT_SINGLE_INSTANCE=0  Like --new-window, for a whole session\n",
    );
    out.push('\n');
    out.push_str(&super::agent::usage());
    out.push('\n');
    out.push_str(&super::vault_archive::usage());
    out.push('\n');
    out.push_str(&super::plugin::usage());
    out
}

#[cfg(test)]
mod tests {
    use super::{parse, usage};

    fn args(values: &[&str]) -> super::Args {
        parse(values.iter().copied()).expect("parses")
    }

    #[test]
    fn a_vault_and_note_are_positional() {
        let parsed = args(&["/v", "Daily"]);
        assert_eq!(parsed.vault.as_deref(), Some(std::path::Path::new("/v")));
        assert_eq!(parsed.note.as_deref(), Some("Daily"));
    }

    #[test]
    fn a_uri_is_recognized_wherever_it_stands() {
        assert_eq!(
            args(&["/v", "painit://open?file=A"]).uri.as_deref(),
            Some("painit://open?file=A")
        );
        assert_eq!(
            args(&["obsidian://search?query=x"]).uri.as_deref(),
            Some("obsidian://search?query=x")
        );
    }

    #[test]
    fn inline_values_and_flags_parse() {
        assert_eq!(args(&["--note=Daily", "/v"]).note.as_deref(), Some("Daily"));
        assert!(args(&["/v", "--new-window"]).new_window);
        assert!(args(&["--help"]).help);
    }

    #[test]
    fn dev_plugin_flags_are_repeatable_and_skip_handover() {
        let parsed = args(&["--dev-plugin", "/plugins/a", "--dev-plugin=/plugins/b"]);
        assert_eq!(
            parsed.dev_plugins,
            [
                std::path::PathBuf::from("/plugins/a"),
                std::path::PathBuf::from("/plugins/b")
            ]
        );
        #[cfg(unix)]
        assert!(!parsed.single_instance());
    }

    #[test]
    fn unknown_flags_and_missing_values_are_refused() {
        assert!(parse(["--surce"]).is_err());
        assert!(parse(["--note"]).is_err());
        assert!(parse(["a", "b", "c"]).is_err());
    }

    #[test]
    fn version_reports_the_embedded_build_identity() {
        let version = super::version();
        assert!(version.starts_with(&format!("painit v{}", env!("PAINIT_SEMVER"))));
        assert!(version.contains(env!("PAINIT_GIT_HASH")));
    }

    #[test]
    fn help_lists_every_flag() {
        let help = usage();
        for flag in super::FLAGS {
            assert!(help.contains(flag.name), "{} missing", flag.name);
        }
    }

    #[test]
    fn help_lists_the_offline_archive_commands() {
        let help = usage();
        for command in ["painit backup", "painit restore", "painit export-html"] {
            assert!(help.contains(command), "{command} missing");
        }
    }
}
