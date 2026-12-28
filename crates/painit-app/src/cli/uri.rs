//! `painit://` URIs, with a compatible alternate scheme accepted too.
//!
//! The scheme is `<scheme>://<action>?<params>`, every parameter value
//! percent-encoded:
//!
//! - `open` - `vault` (a folder name), and either `file` (a note's name, the
//!   way a wikilink names it, `.md` implied) or `path` (vault-relative, the
//!   extension included); `action=daily` opens today's daily note instead;
//! - `new` - `vault`, the note as `name`/`file` or `path`, `content`, and the
//!   flags `silent`, `append`, `prepend` and `overwrite`;
//! - `search` - `vault` and `query`;
//!
//! A `vault` naming another vault is refused by the window rather than
//! switching under a URI. Both schemes reach the application as a command
//! line argument, so a second launch hands it to the window already showing
//! the vault.

#[cfg(any(unix, test))]
use std::fmt::Write as _;
use std::path::Path;

use painit_core::ports::VaultStorage as _;
use painit_core::{NoteContent, NotePath, VaultError};
use painit_platform::{FsVault, is_hidden_vault_path};
use painit_ui::{LinkEdit, LinkEditMode, StartupRequest};

/// One parsed URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uri {
    /// Open an existing note.
    Open {
        /// Vault folder name, when the URI names one.
        vault: Option<String>,
        /// Note name, `.md` implied.
        file: Option<String>,
        /// Vault-relative path, extension included.
        path: Option<String>,
    },
    /// Open today's daily note.
    Daily {
        /// Vault folder name, when the URI names one.
        vault: Option<String>,
    },
    /// Create or update a note.
    New {
        /// Vault folder name.
        vault: Option<String>,
        /// Note name, `.md` implied.
        name: Option<String>,
        /// Vault-relative path.
        path: Option<String>,
        /// Initial note content.
        content: Option<String>,
        /// How an existing note is treated.
        flags: NewFlags,
    },
    /// Open the search pane.
    Search {
        /// Vault folder name.
        vault: Option<String>,
        /// Search query.
        query: Option<String>,
    },
}

/// The `new` action's independent flags, kept in one byte so the URI type
/// does not grow four booleans.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NewFlags(u8);

impl NewFlags {
    const SILENT: u8 = 1;
    const APPEND: u8 = 1 << 1;
    const PREPEND: u8 = 1 << 2;
    const OVERWRITE: u8 = 1 << 3;

    /// Adds one flag.
    const fn insert(&mut self, bit: u8) {
        self.0 |= bit;
    }

    /// Whether the note should not be opened after writing.
    #[must_use]
    pub const fn silent(self) -> bool {
        self.0 & Self::SILENT != 0
    }

    /// Whether the content is appended to an existing note.
    #[must_use]
    pub const fn append(self) -> bool {
        self.0 & Self::APPEND != 0
    }

    /// Whether the content is prepended to an existing note.
    #[must_use]
    pub const fn prepend(self) -> bool {
        self.0 & Self::PREPEND != 0
    }

    /// Whether an existing note is replaced.
    #[must_use]
    pub const fn overwrite(self) -> bool {
        self.0 & Self::OVERWRITE != 0
    }
}

impl Uri {
    /// The `vault` parameter.
    #[must_use]
    pub fn vault(&self) -> Option<&str> {
        match self {
            Self::Open { vault, .. }
            | Self::Daily { vault }
            | Self::New { vault, .. }
            | Self::Search { vault, .. } => vault.as_deref(),
        }
    }
}

/// Parses a `painit://` URI or the compatible alternate scheme.
///
/// # Errors
///
/// Returns a diagnostic for another scheme, an unknown action, or a malformed
/// percent escape.
pub fn parse(uri: &str) -> Result<Uri, String> {
    let trimmed = uri.trim();
    let rest = trimmed
        .strip_prefix("painit://")
        .or_else(|| trimmed.strip_prefix("obsidian://"))
        .or_else(|| trimmed.strip_prefix("PAINIT://"))
        .or_else(|| trimmed.strip_prefix("OBSIDIAN://"))
        .ok_or_else(|| format!("not a painit:// URI: {uri}"))?;
    let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
    let action = action.trim_end_matches('/').to_ascii_lowercase();
    let params = parse_params(query);
    let get = |name: &str| -> Option<String> {
        params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .filter(|value| !value.is_empty())
    };
    let flag = |name: &str| params.iter().any(|(key, _)| key == name);
    Ok(match action.as_str() {
        "open" => match get("action").as_deref() {
            Some("daily") => Uri::Daily {
                vault: get("vault"),
            },
            Some(other) => return Err(format!("unknown painit:// action parameter: {other}")),
            None => Uri::Open {
                vault: get("vault"),
                file: get("file"),
                path: get("path"),
            },
        },
        "new" => {
            let mut flags = NewFlags::default();
            if flag("silent") {
                flags.insert(NewFlags::SILENT);
            }
            if flag("append") {
                flags.insert(NewFlags::APPEND);
            }
            if flag("prepend") {
                flags.insert(NewFlags::PREPEND);
            }
            if flag("overwrite") {
                flags.insert(NewFlags::OVERWRITE);
            }
            Uri::New {
                vault: get("vault"),
                name: get("name").or_else(|| get("file")),
                path: get("path"),
                content: get("content"),
                flags,
            }
        }
        "search" => Uri::Search {
            vault: get("vault"),
            query: get("query"),
        },
        other => return Err(format!("unknown painit:// action: {other}")),
    })
}

fn parse_params(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) => (decode(key).to_ascii_lowercase(), decode(value)),
            None => (decode(pair).to_ascii_lowercase(), String::new()),
        })
        .collect()
}

/// Percent-decoding, with `+` left alone: a space is encoded as
/// `%20`, and a `+` in a note's name is a `+`.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'%'
            && let Some(hex) = value.get(index + 1..index + 3)
            && let Ok(decoded) = u8::from_str_radix(hex, 16)
        {
            out.push(decoded);
            index += 3;
            continue;
        }
        out.push(byte);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `vault` names this vault: its folder name, compared without regard
/// to case.
#[must_use]
pub fn names_vault(vault: Option<&str>, vault_name: &str) -> bool {
    vault.is_none_or(|name| name.eq_ignore_ascii_case(vault_name))
}

/// The clipboard URI for the vault-relative `path` in the vault folder
/// `vault_name`. `.md` is dropped while any other extension stays, matching
/// the alternate scheme.
#[cfg(any(unix, test))]
#[must_use]
pub fn open_url(vault_name: &str, path: &str) -> String {
    let file = painit_core::strip_markdown_extension(path);
    format!(
        "painit://open?vault={}&file={}",
        encode_component(vault_name),
        encode_component(file)
    )
}

/// `encodeURIComponent`: every byte of the UTF-8 text escaped as `%XX` in
/// upper-case hex, bar the letters, digits and `-_.!~*'()`.
#[cfg(any(unix, test))]
#[must_use]
pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// Resolves one URI against a vault.
///
/// A `new` URI writes its note; `None` means the URI asked for no visible
/// change, such as a silent new note.
///
/// # Errors
///
/// Returns a diagnostic when the URI is malformed, names another vault, or
/// cannot write its note.
pub fn apply(vault: &Path, vault_name: &str, raw: &str) -> Result<Option<StartupRequest>, String> {
    if raw.trim() == "activate" {
        return Ok(Some(StartupRequest::new(
            Some(vault.to_path_buf()),
            None,
            None,
        )));
    }
    let parsed = parse(raw)?;
    if !names_vault(parsed.vault(), vault_name) {
        return Err(format!(
            "this window shows {vault_name}, not {}",
            parsed.vault().unwrap_or_default()
        ));
    }
    match parsed {
        Uri::Open { file, path, .. } => {
            let note = path.or_else(|| file.map(ensure_markdown));
            Ok(Some(StartupRequest::new(
                Some(vault.to_path_buf()),
                note,
                None,
            )))
        }
        Uri::Daily { .. } => Ok(Some(
            StartupRequest::new(Some(vault.to_path_buf()), None, None).with_daily(),
        )),
        Uri::New {
            name,
            path,
            content,
            flags,
            ..
        } => {
            let relative = path
                .or_else(|| name.map(note_file_name))
                .ok_or_else(|| "the new URI names no note".to_owned())?;
            let note = writable_note(&relative)?;
            let content = content.unwrap_or_default();
            if let Some(edit) = write_new_note(vault, &note, content, flags)? {
                let open = (!flags.silent()).then(|| note.as_str().to_owned());
                return Ok(Some(
                    StartupRequest::new(Some(vault.to_path_buf()), open, None).with_edit(edit),
                ));
            }
            if flags.silent() {
                return Ok(None);
            }
            Ok(Some(StartupRequest::new(
                Some(vault.to_path_buf()),
                Some(note.as_str().to_owned()),
                None,
            )))
        }
        Uri::Search { query, .. } => Ok(Some(StartupRequest::new(
            Some(vault.to_path_buf()),
            None,
            query,
        ))),
    }
}

fn ensure_markdown(name: String) -> String {
    if Path::new(&name).extension().is_some() {
        name
    } else {
        format!("{name}.md")
    }
}

/// The file a `new` URI's note name stands for. Unlike [`ensure_markdown`], a
/// dot in the name is part of it: `v1.2` names `v1.2.md`.
fn note_file_name(name: String) -> String {
    let is_markdown = Path::new(&name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
    if is_markdown {
        name
    } else {
        format!("{name}.md")
    }
}

/// Accepts only a Markdown note inside the vault and outside hidden and
/// internal directories.
///
/// Any web page can open a `painit://` link, so a URI must never create a note
/// that the scanner, explorer, and watcher refuse to index, or reach files
/// that other programs act on, such as `.git/config`.
fn writable_note(path: &str) -> Result<NotePath, String> {
    let note = NotePath::parse(path).map_err(|error| error.to_string())?;
    if is_hidden_vault_path(note.as_str()) {
        return Err(format!(
            "{path} is inside a hidden or internal vault directory"
        ));
    }
    Ok(note)
}

/// Creates the note through [`FsVault`], which writes it atomically and
/// refuses symlinks that would lead outside the vault.
///
/// A note that already exists is never changed here. The returned edit is for
/// the window to confirm with the user, because the link may come from a web
/// page.
fn write_new_note(
    vault: &Path,
    note: &NotePath,
    content: String,
    flags: NewFlags,
) -> Result<Option<LinkEdit>, String> {
    let storage = FsVault::new(vault).map_err(|error| error.to_string())?;
    match storage.read(note) {
        Ok(_existing) => {
            let mode = if flags.overwrite() {
                LinkEditMode::Overwrite
            } else if flags.prepend() {
                LinkEditMode::Prepend
            } else if flags.append() {
                LinkEditMode::Append
            } else {
                return Ok(None);
            };
            Ok(Some(LinkEdit {
                note: note.clone(),
                content,
                mode,
            }))
        }
        Err(VaultError::NotFound { .. }) => storage
            .write_atomically(note, &NoteContent::new(content))
            .map(|_digest| None)
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{NewFlags, Uri, names_vault, open_url, parse, writable_note};

    #[test]
    fn open_accepts_both_schemes_and_a_vault_name() {
        assert_eq!(
            parse("painit://open?vault=Notes&file=Daily%20Note").expect("parses"),
            Uri::Open {
                vault: Some("Notes".into()),
                file: Some("Daily Note".into()),
                path: None,
            }
        );
        assert_eq!(
            parse("obsidian://open?path=Sub%2FNote.md").expect("parses"),
            Uri::Open {
                vault: None,
                file: None,
                path: Some("Sub/Note.md".into()),
            }
        );
    }

    #[test]
    fn open_action_daily_names_the_daily_note() {
        assert_eq!(
            parse("painit://open?vault=Notes&action=daily").expect("parses"),
            Uri::Daily {
                vault: Some("Notes".into()),
            }
        );
        assert_eq!(
            parse("obsidian://open?action=daily").expect("parses"),
            Uri::Daily { vault: None }
        );
        assert!(parse("painit://open?action=weekly").is_err());
    }

    #[test]
    fn new_keeps_every_flag_and_file_alias() {
        let uri = parse("painit://new?vault=V&file=Note&content=hi%20there&silent&overwrite")
            .expect("parses");
        let Uri::New {
            name,
            content,
            flags,
            ..
        } = uri
        else {
            unreachable!("expected new");
        };
        assert_eq!(name.as_deref(), Some("Note"));
        assert_eq!(content.as_deref(), Some("hi there"));
        assert_eq!(
            (
                flags.silent(),
                flags.append(),
                flags.prepend(),
                flags.overwrite()
            ),
            (true, false, false, true)
        );
        assert!(!NewFlags::default().silent());
    }

    #[test]
    fn search_parses_under_either_scheme() {
        assert_eq!(
            parse("PAINIT://SEARCH?vault=V&query=tag%3Ap").expect("parses"),
            Uri::Search {
                vault: Some("V".into()),
                query: Some("tag:p".into()),
            }
        );
        assert!(parse("obsidian://daily?vault=V").is_err());
    }

    #[test]
    fn other_schemes_and_actions_are_refused() {
        assert!(parse("https://example.com").is_err());
        assert!(parse("painit://export").is_err());
    }

    #[test]
    fn a_vault_name_matches_without_case() {
        assert!(names_vault(None, "Notes"));
        assert!(names_vault(Some("notes"), "Notes"));
        assert!(!names_vault(Some("Other"), "Notes"));
    }

    #[test]
    fn the_copied_url_encodes_both_parts_and_drops_only_md() {
        assert_eq!(
            open_url("Probe Vault", "Sub/My Note.md"),
            "painit://open?vault=Probe%20Vault&file=Sub%2FMy%20Note"
        );
        assert_eq!(
            open_url("Probe Vault", "Sub/Caf\u{e9} & Bar #2.md"),
            "painit://open?vault=Probe%20Vault&file=Sub%2FCaf%C3%A9%20%26%20Bar%20%232"
        );
        assert_eq!(
            open_url("Probe Vault", "img/pic.png"),
            "painit://open?vault=Probe%20Vault&file=img%2Fpic.png"
        );
        assert_eq!(
            open_url("Probe Vault", "Sub/Note.MD"),
            "painit://open?vault=Probe%20Vault&file=Sub%2FNote"
        );
        assert_eq!(
            open_url("Probe Vault", "Sub/Note.md.md"),
            "painit://open?vault=Probe%20Vault&file=Sub%2FNote.md"
        );
    }

    #[test]
    fn writable_note_rejects_hidden_paths() {
        for hidden in [
            ".hidden.md",
            ".hidden/note.md",
            ".git/config.md",
            ".painit/x.md",
            ".obsidian/app.md",
        ] {
            assert!(writable_note(hidden).is_err(), "{hidden} must be refused");
        }
        assert!(writable_note("visible/notes.md").is_ok());
    }
}
