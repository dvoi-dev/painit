//! Quick capture from the command line.
//!
//! `painit capture <text>` and `painit new <text>` turn text into a
//! `painit://new?text=...` URI and hand it to the normal launch path, so they
//! behave like the URI: a new note is created and opened, and an existing
//! note is never changed.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use super::{target, uri};

/// What [`rewrite`] decided for the command line.
#[derive(Debug)]
pub(crate) enum CaptureArgs {
    /// Not a capture command; keep the original arguments.
    NotCapture,
    /// Printed help; exit successfully.
    Done,
    /// Arguments for the normal launch path.
    Launch(Vec<OsString>),
}

/// Rewrites a leading `capture` or `new` command into a quick-capture URI.
///
/// # Errors
///
/// Returns a diagnostic for an unknown option, a missing text, or a vault
/// folder that does not exist.
pub(crate) fn rewrite(args: &[OsString]) -> Result<CaptureArgs, String> {
    let Some(first) = args.first() else {
        return Ok(CaptureArgs::NotCapture);
    };
    let first = first.to_string_lossy();
    if first != "capture" && first != "new" {
        return Ok(CaptureArgs::NotCapture);
    }
    let mut vault: Option<String> = None;
    let mut text_parts: Vec<String> = Vec::new();
    let mut literal = false;
    let mut iterator = args.iter().skip(1);
    while let Some(argument) = iterator.next() {
        let value = argument.to_string_lossy();
        if !literal && value == "--" {
            literal = true;
            continue;
        }
        if !literal && (value == "-h" || value == "--help") {
            write_stdout(&usage())?;
            return Ok(CaptureArgs::Done);
        }
        if !literal && let Some(inline) = value.strip_prefix("--vault=") {
            if inline.trim().is_empty() {
                return Err("--vault needs a folder path or name".to_owned());
            }
            vault = Some(inline.to_owned());
            continue;
        }
        if !literal && value == "--vault" {
            let next = iterator
                .next()
                .ok_or_else(|| "--vault needs a folder path or name".to_owned())?;
            let next = next.to_string_lossy().into_owned();
            if next.trim().is_empty() {
                return Err("--vault needs a folder path or name".to_owned());
            }
            vault = Some(next);
            continue;
        }
        if !literal && value.starts_with('-') && value != "-" {
            return Err(format!(
                "unknown capture option `{value}`; try `painit capture --help`"
            ));
        }
        text_parts.push(value.into_owned());
    }
    let text = text_parts.join(" ");
    if text.trim().is_empty() {
        return Err("`painit capture` needs text to capture".to_owned());
    }
    let mut uri_text = format!("painit://new?text={}", uri::encode_component(&text));
    let mut launch: Vec<OsString> = Vec::new();
    if let Some(vault) = vault {
        let trimmed = vault.trim();
        let candidate = target::absolute(Path::new(trimmed));
        if candidate.exists() {
            let resolved = target::resolve(&candidate)?;
            let root = resolved.vault().to_path_buf();
            let name = root
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            if !name.is_empty() {
                let _ = write!(uri_text, "&vault={}", uri::encode_component(&name));
            }
            launch.push(root.into_os_string());
        } else if trimmed.contains(['/', '\\']) || trimmed.starts_with('.') {
            return Err(format!("vault folder `{trimmed}` does not exist"));
        } else {
            let _ = write!(uri_text, "&vault={}", uri::encode_component(trimmed));
        }
    }
    launch.push(OsString::from("--uri"));
    launch.push(OsString::from(uri_text));
    Ok(CaptureArgs::Launch(launch))
}

fn usage() -> String {
    format!(
        "painit {} quick capture\n\
         \n\
         Usage:\n\
         \u{20} painit capture [options] <text>\n\
         \u{20} painit new [options] <text>\n\
         \n\
         Creates a new note from the text and opens it, like\n\
         `painit://new?text=...`. The note is named after the first line; an\n\
         existing name gets a numbered suffix, so capture never changes a note.\n\
         \n\
         Options:\n\
         \u{20} --vault <path|name>   open vault folder, or its folder name\n\
         \u{20} -h, --help            print this help\n",
        env!("PAINIT_VERSION")
    )
}

fn write_stdout(text: &str) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{CaptureArgs, rewrite};
    use std::ffi::OsString;

    fn os(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    fn launched(args: &[&str]) -> Vec<String> {
        match rewrite(&os(args)).expect("rewrites") {
            CaptureArgs::Launch(args) => args
                .into_iter()
                .map(|value| value.to_string_lossy().into_owned())
                .collect(),
            CaptureArgs::NotCapture => unreachable!("expected launch"),
            CaptureArgs::Done => unreachable!("expected launch, not help"),
        }
    }

    #[test]
    fn capture_becomes_a_quick_capture_uri() {
        assert_eq!(
            launched(&["capture", "Buy", "milk"]),
            ["--uri", "painit://new?text=Buy%20milk"]
        );
        assert_eq!(
            launched(&["new", "Buy milk"]),
            ["--uri", "painit://new?text=Buy%20milk"]
        );
        assert_eq!(
            launched(&["capture", "--", "-not-an-option"]),
            ["--uri", "painit://new?text=-not-an-option"]
        );
    }

    #[test]
    fn capture_keeps_a_named_vault_in_the_uri() {
        assert_eq!(
            launched(&["capture", "--vault", "Notes", "Buy milk"]),
            ["--uri", "painit://new?text=Buy%20milk&vault=Notes"]
        );
        assert_eq!(
            launched(&["capture", "--vault=Notes", "Buy milk"]),
            ["--uri", "painit://new?text=Buy%20milk&vault=Notes"]
        );
    }

    #[test]
    fn capture_with_a_vault_path_launches_that_folder() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let vault_text = vault.to_string_lossy().into_owned();
        assert_eq!(
            launched(&["capture", "--vault", &vault_text, "Buy milk"]),
            [
                vault_text.as_str(),
                "--uri",
                "painit://new?text=Buy%20milk&vault=Notes"
            ]
        );
    }

    #[test]
    fn other_commands_are_left_alone_and_errors_are_reported() {
        assert!(matches!(
            rewrite(&os(&["search", "x"])).expect("not capture"),
            CaptureArgs::NotCapture
        ));
        assert!(rewrite(&os(&["capture"])).is_err());
        assert!(rewrite(&os(&["capture", "   "])).is_err());
        assert!(rewrite(&os(&["capture", "--nope", "x"])).is_err());
        assert!(rewrite(&os(&["capture", "--vault"])).is_err());
        assert!(rewrite(&os(&["capture", "--vault", "/definitely/not/here", "x"])).is_err());
        assert!(matches!(
            rewrite(&os(&["capture", "--help"])).expect("help"),
            CaptureArgs::Done
        ));
    }
}
