// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The names a pasted or dropped attachment is saved under, before the
//! attachment folder numbers a taken one.
//!
//! Observed in Obsidian 1.14.4 and later:
//!
//! - An image on the system clipboard is always saved as a PNG named
//!   `Pasted image ` plus the paste's **local** time as fourteen digits,
//!   `yyyyMMddHHmmss`: `Pasted image 20261025103853.png`.
//! - A file, dragged in from a file manager or picked, keeps its own name:
//!   `photo.png`, `notes.txt`, `Outside Note.md`.
//! - Several files dropped at once are embedded in the order they came, one
//!   blank line between two embeds (`![[a.png]]\n\n![[b.txt]]`).

/// A local civil time, to the second: what a pasted image is named after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    /// Calendar year.
    pub year: i32,
    /// Month of the year, 1-12.
    pub month: u32,
    /// Day of the month, 1-31.
    pub day: u32,
    /// Hour of the day, 0-23.
    pub hour: u32,
    /// Minute of the hour, 0-59.
    pub minute: u32,
    /// Second of the minute, 0-59.
    pub second: u32,
}

/// What came in, as far as its name goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Incoming<'a> {
    /// Image data on the clipboard, with no file behind it.
    ClipboardImage,
    /// A file, by its file name (`photo.png`).
    File(&'a str),
}

/// Returns the stem every pasted image shares: `Pasted image 20261025103853`.
#[must_use]
pub fn pasted_image_stem(at: Civil) -> String {
    format!(
        "Pasted image {:04}{:02}{:02}{:02}{:02}{:02}",
        at.year, at.month, at.day, at.hour, at.minute, at.second
    )
}

/// Returns the stem and extension `item` is saved under, pasted or dropped at
/// `at`.
#[must_use]
pub fn saved_name(item: Incoming<'_>, at: Civil) -> (String, String) {
    match item {
        Incoming::ClipboardImage => (pasted_image_stem(at), "png".to_owned()),
        Incoming::File(name) => split_name(name),
    }
}

/// Splits a file name at its last dot into stem and extension; a name with no
/// dot, or only a leading one (`.gitignore`), is all stem.
#[must_use]
pub fn split_name(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_owned(), extension.to_owned()),
        _ => (name.to_owned(), String::new()),
    }
}

/// Returns the vault-relative folder attachments are saved in for the
/// configured `attachmentFolderPath` and the note receiving them.
///
/// Obsidian's three forms are accepted: an empty value or `/` is the vault
/// root, a value starting with `./` is resolved next to the current note (and
/// `./` alone is the note's own folder), and any other value is a vault-relative
/// folder. Paths that would escape the vault are treated as the vault root.
#[must_use]
pub fn folder_for(config: Option<&str>, note_path: &str) -> String {
    let configured = config.unwrap_or_default().trim().replace('\\', "/");
    if configured.is_empty() || configured == "/" {
        return String::new();
    }
    let note_parent = note_path
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent)
        .trim_matches('/');
    if let Some(rest) = configured.strip_prefix("./") {
        let rest = normalize_folder(rest);
        if contains_parent(&rest) {
            return String::new();
        }
        if rest.is_empty() {
            return normalize_folder(note_parent);
        }
        return join_folder(note_parent, &rest);
    }
    let normalized = normalize_folder(configured.trim_start_matches('/'));
    if contains_parent(&normalized) {
        return String::new();
    }
    normalized
}

/// Returns a file name under `stem`/`extension` that no candidate in `taken`
/// already uses.
///
/// Names go `photo.png`, then `photo 1.png`, `photo 2.png`, and so on,
/// numbering before the extension. A stem with no extension stays bare.
#[must_use]
pub fn unique_name(stem: &str, extension: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    let compose = |suffix: Option<usize>| {
        let mut name = stem.to_owned();
        if let Some(suffix) = suffix {
            name.push(' ');
            name.push_str(&suffix.to_string());
        }
        if !extension.is_empty() {
            name.push('.');
            name.push_str(extension);
        }
        name
    };
    let first = compose(None);
    if !taken(&first) {
        return first;
    }
    let mut number = 1_usize;
    loop {
        let candidate = compose(Some(number));
        if !taken(&candidate) {
            return candidate;
        }
        number = number.saturating_add(1);
    }
}

/// Collapses repeated and leading/trailing `/` separators, dropping `.` parts.
fn normalize_folder(folder: &str) -> String {
    folder
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

fn contains_parent(folder: &str) -> bool {
    folder.split('/').any(|part| part == "..")
}

fn join_folder(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.to_owned()
    } else if child.is_empty() {
        parent.to_owned()
    } else {
        format!("{parent}/{child}")
    }
}

/// Returns the text a paste or a drop of several attachments writes: their
/// embeds in order, a blank line between two.
#[must_use]
pub fn joined_embeds<S: AsRef<str>>(embeds: &[S]) -> String {
    embeds
        .iter()
        .map(AsRef::as_ref)
        .collect::<Vec<&str>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::{
        Civil, Incoming, folder_for, joined_embeds, pasted_image_stem, saved_name, split_name,
        unique_name,
    };

    const AT: Civil = Civil {
        year: 2026,
        month: 10,
        day: 25,
        hour: 10,
        minute: 38,
        second: 3,
    };

    #[test]
    fn a_clipboard_image_is_a_png_named_after_the_local_second() {
        assert_eq!(
            saved_name(Incoming::ClipboardImage, AT),
            ("Pasted image 20261025103803".to_owned(), "png".to_owned())
        );
        let early = Civil {
            year: 2027,
            month: 1,
            day: 2,
            hour: 3,
            minute: 4,
            second: 5,
        };
        assert_eq!(pasted_image_stem(early), "Pasted image 20270102030405");
    }

    #[test]
    fn a_file_keeps_its_own_name() {
        for (name, stem, extension) in [
            ("photo.png", "photo", "png"),
            ("second shot.png", "second shot", "png"),
            ("notes.txt", "notes", "txt"),
            ("Outside Note.md", "Outside Note", "md"),
            ("archive.tar.gz", "archive.tar", "gz"),
            ("README", "README", ""),
            (".gitignore", ".gitignore", ""),
        ] {
            assert_eq!(
                split_name(name),
                (stem.to_owned(), extension.to_owned()),
                "{name}"
            );
        }
    }

    #[test]
    fn several_embeds_are_a_blank_line_apart() {
        assert_eq!(
            joined_embeds(&["![[photo 3.png]]", "![[notes 1.txt]]"]),
            "![[photo 3.png]]\n\n![[notes 1.txt]]"
        );
        assert_eq!(joined_embeds(&["![[one.png]]"]), "![[one.png]]");
        assert_eq!(joined_embeds::<&str>(&[]), "");
    }

    #[test]
    fn the_attachment_folder_follows_obsidians_three_forms() {
        assert_eq!(folder_for(None, "notes/one.md"), "");
        assert_eq!(folder_for(Some(""), "notes/one.md"), "");
        assert_eq!(folder_for(Some("/"), "notes/one.md"), "");
        assert_eq!(folder_for(Some("Assets"), "notes/one.md"), "Assets");
        assert_eq!(folder_for(Some("/Assets/"), "notes/one.md"), "Assets");
        assert_eq!(
            folder_for(Some("Assets/Pictures"), "notes/one.md"),
            "Assets/Pictures"
        );
        assert_eq!(folder_for(Some("./"), "notes/one.md"), "notes");
        assert_eq!(folder_for(Some("./"), "one.md"), "");
        assert_eq!(
            folder_for(Some("./Attachments"), "notes/one.md"),
            "notes/Attachments"
        );
        assert_eq!(folder_for(Some("./Attachments"), "one.md"), "Attachments");
        assert_eq!(folder_for(Some("../outside"), "notes/one.md"), "");
        assert_eq!(folder_for(Some("Assets/../outside"), "notes/one.md"), "");
        assert_eq!(folder_for(Some("./../outside"), "notes/one.md"), "");
        assert_eq!(
            folder_for(Some("./Attachments/../outside"), "notes/one.md"),
            ""
        );
    }

    #[test]
    fn a_taken_name_is_numbered_before_its_extension() {
        let taken = ["photo.png", "photo 1.png", "notes.txt", "notes 1.txt"];
        assert_eq!(
            unique_name("photo", "png", |name| taken.contains(&name)),
            "photo 2.png"
        );
        assert_eq!(
            unique_name("notes", "txt", |name| taken.contains(&name)),
            "notes 2.txt"
        );
        assert_eq!(
            unique_name("fresh", "png", |name| taken.contains(&name)),
            "fresh.png"
        );
        assert_eq!(
            unique_name("README", "", |name| name == "README"),
            "README 1"
        );
    }
}
