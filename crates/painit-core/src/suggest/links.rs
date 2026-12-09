// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Link paths, in the shapes `app.json` asks for.
//!
//! `newLinkFormat` chooses how much of a file's vault path a link writes:
//! `shortest` whenever the basename resolves to the same file, `relative` by
//! climbing from the source's folder, or `absolute` as the full vault path.
//! This mirrors Obsidian's `fileToLinktext`, which is also what the note
//! composer uses, so the two kinds of link cannot drift apart.

use crate::index::VaultIndex;
use crate::note::NotePath;

/// `newLinkFormat` from `app.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkFormat {
    /// The basename when it is unique in the vault, else the full path.
    #[default]
    Shortest,
    /// Relative to the note the link is written in (`../Other/Note`).
    Relative,
    /// The full vault path.
    Absolute,
}

impl LinkFormat {
    /// Parses the config value; `None` and unknown strings are Obsidian's
    /// default, `shortest`.
    #[must_use]
    pub fn from_config(value: Option<&str>) -> Self {
        match value {
            Some("relative") => Self::Relative,
            Some("absolute") => Self::Absolute,
            _ => Self::Shortest,
        }
    }
}

/// Returns the file name without folder or extension (`Sub/Note.md` -> `Note`,
/// `pic.png` -> `pic`), Obsidian's `TFile.basename`.
#[must_use]
pub fn basename(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// Returns a note's path without `.md`, or the path unchanged for anything
/// else. This is what a link writes and what the suggester matches.
#[must_use]
pub fn display_path(path: &str) -> &str {
    path.strip_suffix(".md")
        .or_else(|| path.strip_suffix(".MD"))
        .unwrap_or(path)
}

/// Returns whether `path` names a Markdown note.
#[must_use]
pub fn is_markdown(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("md"))
}

/// Returns the folder part of a vault path (`""` at the root).
#[must_use]
pub fn folder_of(path: &str) -> &str {
    path.rfind('/')
        .map_or("", |index| path.get(..index).unwrap_or_default())
}

/// Returns `path` relative to `folder`, climbing with `..` as needed.
fn relative_path(folder: &str, path: &str) -> String {
    let from: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    let to: Vec<&str> = path.split('/').collect();
    let common = from
        .iter()
        .zip(to.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out: Vec<&str> = vec![".."; from.len().saturating_sub(common)];
    if let Some(rest) = to.get(common..) {
        out.extend_from_slice(rest);
    }
    out.join("/")
}

/// Returns the path part of a link to `target` written in `source`, as
/// Obsidian's `fileToLinktext` generates it: without `.md` for notes, with the
/// extension for everything else, in the given format.
#[must_use]
pub fn link_path(
    index: &VaultIndex,
    target: &str,
    source: &NotePath,
    format: LinkFormat,
) -> String {
    let display = display_path(target);
    match format {
        LinkFormat::Absolute => display.to_owned(),
        LinkFormat::Relative => relative_path(folder_of(source.as_str()), display),
        LinkFormat::Shortest => {
            let short = display.rsplit('/').next().unwrap_or(display);
            if index
                .resolve_link_from(short, source)
                .is_some_and(|resolved| resolved.path() == target)
            {
                short.to_owned()
            } else {
                display.to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::Document;
    use crate::note::Note;

    fn index() -> VaultIndex {
        let mut index = VaultIndex::new();
        for path in ["A.md", "Sub/S.md", "Dup.md", "Other/Dup.md"] {
            let path = NotePath::parse(path).expect("a valid fixture path");
            let document = Document::parse("", path.file_stem());
            let note = Note::from_source(path, "");
            index
                .upsert_note(&note, &document)
                .expect("an indexed note");
        }
        assert!(index.insert_attachment("pic.png"));
        index
    }

    fn source(path: &str) -> NotePath {
        NotePath::parse(path).expect("a valid fixture path")
    }

    #[test]
    fn link_paths_per_format() {
        let index = index();
        let sub = source("Sub/S.md");
        assert_eq!(link_path(&index, "A.md", &sub, LinkFormat::Shortest), "A");
        assert_eq!(
            link_path(&index, "A.md", &sub, LinkFormat::Relative),
            "../A"
        );
        assert_eq!(
            link_path(&index, "Sub/S.md", &source("A.md"), LinkFormat::Relative),
            "Sub/S"
        );
        assert_eq!(
            link_path(
                &index,
                "Sub/S.md",
                &source("Sub/T.md"),
                LinkFormat::Relative
            ),
            "S"
        );
        assert_eq!(
            link_path(&index, "Sub/S.md", &source("A.md"), LinkFormat::Absolute),
            "Sub/S"
        );
        assert_eq!(
            link_path(
                &index,
                "Other/Dup.md",
                &source("A.md"),
                LinkFormat::Shortest
            ),
            "Other/Dup"
        );
        assert_eq!(
            link_path(
                &index,
                "Other/Dup.md",
                &source("Other/C.md"),
                LinkFormat::Shortest
            ),
            "Other/Dup",
            "`Dup` from Other/C.md resolves to the root file, so the path is needed"
        );
        assert_eq!(
            link_path(&index, "pic.png", &sub, LinkFormat::Shortest),
            "pic.png"
        );
        assert_eq!(
            LinkFormat::from_config(Some("relative")),
            LinkFormat::Relative
        );
        assert_eq!(LinkFormat::from_config(None), LinkFormat::Shortest);
    }

    #[test]
    fn basenames_and_display_paths() {
        assert_eq!(basename("Sub/Note v1.2.md"), "Note v1.2");
        assert_eq!(basename("pic.png"), "pic");
        assert_eq!(display_path("Sub/Note.md"), "Sub/Note");
        assert_eq!(display_path("Note.MD"), "Note");
        assert_eq!(display_path("pic.png"), "pic.png");
        assert!(is_markdown("A.md"));
        assert!(is_markdown("A.MD"));
        assert!(!is_markdown("pic.png"));
        assert_eq!(folder_of("Sub/Note.md"), "Sub");
        assert_eq!(folder_of("Note.md"), "");
    }
}
