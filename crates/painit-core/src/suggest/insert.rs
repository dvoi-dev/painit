//! The text accepting a suggestion writes.
//!
//! A link's path part follows the vault's `newLinkFormat`, so this reuses
//! [`link_path`] rather than formatting a second kind of link. The three accept
//! keys differ: Enter finishes the link, Tab leaves the cursor inside it so a
//! `#heading` can follow, and Shift+Enter links the text as typed.

use crate::index::VaultIndex;
use crate::markdown::parse_wikilink_body;
use crate::note::NotePath;

use crate::suggest::candidates::{Item, Vault};
use crate::suggest::links::{LinkFormat, basename, is_markdown, link_path};
use crate::suggest::trigger::{Kind, Triggered};

/// Which key accepted the suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// Enter: the whole link, and the cursor after it.
    Whole,
    /// Tab: the same link with the cursor left inside the brackets.
    Inside,
    /// Shift+Enter: ignore the selection and link the query as typed.
    Typed,
}

/// `newLinkFormat` and `useMarkdownLinks` from `app.json`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// How much of the target's path a wikilink writes.
    pub format: LinkFormat,
    /// Whether accepting writes `[text](dest)` instead of `[[dest|text]]`.
    pub markdown_links: bool,
}

/// An edit that replaces the trigger's range, plus `consume` bytes after it,
/// with `text`, leaving the cursor `cursor` bytes into `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insertion {
    /// The text accepting writes.
    pub text: String,
    /// Where the cursor lands, as a byte offset into `text`.
    pub cursor: usize,
    /// A closing `]]` already after the cursor, which the new link replaces
    /// rather than doubling.
    pub consume: usize,
}

/// Only spaces are encoded in a markdown link destination.
fn encode(path: &str) -> String {
    path.replace(' ', "%20")
}

/// Returns the whole link to the file `target` written in the note `source`.
///
/// This is what accepting that file's row in the `[[` popup (or, for
/// [`Kind::Embed`], the `![[` one) writes: the path part in `newLinkFormat`,
/// the display text a folder brings, and `useMarkdownLinks` choosing the shape.
#[must_use]
pub fn file_link(
    index: &VaultIndex,
    target: &str,
    source: &NotePath,
    kind: Kind,
    opts: Options,
) -> String {
    let triggered = Triggered {
        kind: if kind.is_embed() {
            Kind::Embed
        } else {
            Kind::Link
        },
        range: 0..0,
        query_range: 0..0,
        query: "",
        after: "",
    };
    let item = Item::File {
        path: target.to_owned(),
    };
    let parts = file_parts(index, target, source, opts);
    render(&triggered, &item, Accept::Whole, parts, opts).text
}

/// Returns the text `item` writes for `triggered`, and where the cursor lands.
#[must_use]
pub fn insert(
    triggered: &Triggered<'_>,
    item: &Item,
    accept: Accept,
    vault: &Vault<'_>,
    opts: Options,
) -> Insertion {
    match triggered.kind {
        Kind::Tag => tag(triggered, item, accept),
        Kind::Link | Kind::Embed => link(triggered, item, accept, vault, opts),
        Kind::Callout => callout(triggered, item, accept),
    }
}

/// A callout marker is written closed; accepting inside an existing `]`
/// replaces it instead of doubling it.
fn callout(triggered: &Triggered<'_>, item: &Item, accept: Accept) -> Insertion {
    let (type_name, metadata) = if let Item::Callout {
        type_name,
        metadata,
    } = item
    {
        (type_name.clone(), metadata.clone())
    } else {
        let (type_part, word) = triggered
            .query
            .split_once('|')
            .map_or((triggered.query, None), |(ty, rest)| {
                (ty, Some(rest.trim()))
            });
        (
            type_part.trim().to_owned(),
            word.filter(|word| !word.is_empty()).map(str::to_owned),
        )
    };
    let metadata = metadata
        .filter(|word| !word.trim().is_empty())
        .map_or_else(String::new, |word| format!("|{}", word.trim()));
    let text = format!("[!{type_name}{metadata}]");
    let consume = usize::from(triggered.after.starts_with(']'));
    let cursor = match accept {
        Accept::Inside => text.len().saturating_sub(1),
        _ => text.len(),
    };
    Insertion {
        text,
        cursor,
        consume,
    }
}

/// A tag is written with a trailing space on Enter and without one on Tab.
fn tag(triggered: &Triggered<'_>, item: &Item, accept: Accept) -> Insertion {
    let name = match item {
        Item::Tag { tag } => tag.clone(),
        _ => triggered.query.to_owned(),
    };
    let text = match accept {
        Accept::Whole => format!("#{name} "),
        _ => format!("#{name}"),
    };
    Insertion {
        cursor: text.len(),
        text,
        consume: 0,
    }
}

/// The path, subpath and display text a link to an item is written with.
struct Parts {
    /// The path part, in the vault's `newLinkFormat`.
    path: String,
    /// `#Heading`, if any.
    subpath: String,
    /// The text after `|`, or the markdown link's text.
    display: Option<String>,
    /// Whether a file stands behind the link at all.
    resolved: bool,
    /// Whether the target is a note (`.md` is kept in a markdown link).
    markdown: bool,
}

/// Returns the parts of a link to the file `path` written in `source`.
fn file_parts(index: &VaultIndex, path: &str, source: &NotePath, opts: Options) -> Parts {
    let written = link_path(index, path, source, opts.format);
    let markdown = is_markdown(path);
    // The display text is added exactly when the path part carries a folder,
    // and only for notes: `[[Sub/Alpha|Alpha]]`, but `[[../pic.png]]` with none.
    let display = (markdown && written.contains('/')).then(|| basename(path).to_owned());
    Parts {
        path: written,
        subpath: String::new(),
        display,
        resolved: true,
        markdown,
    }
}

/// Returns the parts of a link to `item` written in the vault.
fn parts(triggered: &Triggered<'_>, item: &Item, vault: &Vault<'_>, opts: Options) -> Parts {
    match item {
        Item::File { path } => file_parts(vault.index, path, vault.source, opts),
        Item::Alias { path, alias } => Parts {
            path: link_path(vault.index, path, vault.source, opts.format),
            subpath: String::new(),
            display: Some(alias.clone()),
            resolved: true,
            markdown: is_markdown(path),
        },
        // A heading pick is the exception twice over: the path stays exactly as
        // it was typed rather than being reformatted, and it never takes
        // display text. `[[Sub/Gamma#` keeps `Sub/Gamma` even where `shortest`
        // would have written `Gamma`.
        Item::Heading { heading, .. } => Parts {
            path: parse_wikilink_body(triggered.query).target,
            subpath: format!("#{}", crate::markdown::link_safe_heading(heading)),
            display: None,
            resolved: true,
            markdown: true,
        },
        // Nothing resolved: the query is linked as it was typed. A `|` in it
        // still splits, so `[[Alpha|disp` keeps `disp` as the display text and
        // links `Alpha` even though no file was picked.
        Item::Tag { .. } | Item::Literal | Item::Callout { .. } => {
            let parsed = parse_wikilink_body(triggered.query);
            Parts {
                path: parsed.target,
                subpath: String::new(),
                display: parsed.alias,
                resolved: false,
                markdown: false,
            }
        }
    }
}

/// Renders the link for a link or embed trigger.
fn link(
    triggered: &Triggered<'_>,
    item: &Item,
    accept: Accept,
    vault: &Vault<'_>,
    opts: Options,
) -> Insertion {
    // Shift+Enter links the text as typed, whatever is selected.
    let parts = if accept == Accept::Typed {
        Parts {
            path: triggered.query.to_owned(),
            subpath: String::new(),
            display: None,
            resolved: false,
            markdown: false,
        }
    } else {
        parts(triggered, item, vault, opts)
    };
    render(triggered, item, accept, parts, opts)
}

/// Returns the text the link parts are written as, in the shape `opts` asks
/// for.
fn render(
    triggered: &Triggered<'_>,
    item: &Item,
    accept: Accept,
    parts: Parts,
    opts: Options,
) -> Insertion {
    let bang = if triggered.kind.is_embed() { "!" } else { "" };
    let (text, cursor) = if opts.markdown_links {
        // `[Beta Note](Beta%20Note.md)`: the text is the basename, the alias or
        // the heading, and a pick with no file behind it writes none.
        let shown = match (&parts.display, parts.resolved, item) {
            (Some(display), _, _) => display.clone(),
            (None, true, Item::Heading { heading, .. }) => {
                crate::markdown::link_safe_heading(heading)
            }
            (None, true, _) => basename(&parts.path).to_owned(),
            (None, false, _) => String::new(),
        };
        let mut destination = parts.path.clone();
        if parts.markdown && parts.resolved {
            destination.push_str(".md");
        }
        destination.push_str(&parts.subpath);
        let text = format!("{bang}[{shown}]({})", encode(&destination));
        // There is nowhere to stand inside a markdown link, so Tab lands where
        // Enter does — except with no text to show, where the cursor goes
        // between the brackets, that being the part left to fill in.
        let cursor = if shown.is_empty() {
            bang.len() + 1
        } else {
            text.len()
        };
        (text, cursor)
    } else {
        let display = parts
            .display
            .map_or_else(String::new, |display| format!("|{display}"));
        let text = format!("{bang}[[{}{}{}]]", parts.path, parts.subpath, display);
        let cursor = match accept {
            Accept::Inside => text.len().saturating_sub(2),
            _ => text.len(),
        };
        (text, cursor)
    };
    // Accepting inside `[[be|]]` must not leave four brackets.
    let consume = if triggered.after.starts_with("]]") {
        2
    } else {
        0
    };
    Insertion {
        text,
        cursor,
        consume,
    }
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index ranges on their own fixed fixtures"
)]
mod tests {
    use super::*;
    use crate::markdown::Document;
    use crate::note::Note;
    use crate::suggest::candidates::suggestions;
    use crate::suggest::trigger::trigger;

    const NOTES: &[(&str, &str)] = &[
        (
            "Alpha.md",
            "---\naliases:\n  - Alpha Alias\n  - Second Name\ntags:\n  - project/alpha\n---\n\n\
             # Alpha\n\nSome text with #inline-tag and #project/alpha here.\n\n\
             ## First Heading\n\nA paragraph. ^blockone\n\n\
             ### Nested Heading\n\nAnother paragraph. ^block-two\n",
        ),
        ("Beta Note.md", "# Beta Note\n\nBody with #beta-tag.\n"),
        (
            "Sub/Alpha.md",
            "---\naliases:\n  - Sub Alias\n---\n\n# Sub Alpha\n\nDuplicate basename on purpose.\n",
        ),
        ("Sub/Gamma.md", "# Gamma\n\n## Gamma Heading\n"),
        ("Sub/Source.md", "# Source\n"),
        ("Scratch.md", "typing happens here\n"),
    ];

    fn vault() -> VaultIndex {
        let mut index = VaultIndex::new();
        for &(path, source) in NOTES {
            let path = NotePath::parse(path).expect("a valid fixture path");
            let document = Document::parse(source, path.file_stem());
            let note = Note::from_source(path, source);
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

    fn wiki(format: LinkFormat) -> Options {
        Options {
            format,
            markdown_links: false,
        }
    }

    fn markdown(format: LinkFormat) -> Options {
        Options {
            format,
            markdown_links: true,
        }
    }

    /// Types `line` in `source`, picks the first row whose label contains
    /// `want`, presses `accept`, and returns the line that leaves.
    fn accept(
        index: &VaultIndex,
        source_path: &str,
        line: &str,
        want: &str,
        accept: Accept,
        opts: Options,
    ) -> String {
        let path = source(source_path);
        let vault = Vault {
            index,
            source: &path,
        };
        let (line, col) = match line.find('|') {
            // A `|` in the case marks the cursor when it is not at the end.
            Some(index) if line.ends_with("]]") => (line.replace('|', ""), index),
            _ => (line.to_owned(), line.len()),
        };
        let triggered = trigger(&line, col).expect("the line triggers a suggester");
        let rows = suggestions(&triggered, &vault);
        let item = rows
            .iter()
            .find(|row| row.label.contains(want))
            .expect("a row matching the label");
        let insertion = insert(&triggered, &item.item, accept, &vault, opts);
        let mut out = line.clone();
        out.replace_range(
            triggered.range.start..triggered.range.end + insertion.consume,
            &insertion.text,
        );
        out
    }

    #[test]
    fn wikilinks_in_the_shortest_format() {
        let index = vault();
        let opts = wiki(LinkFormat::Shortest);
        let at = |line, want| accept(&index, "Scratch.md", line, want, Accept::Whole, opts);
        assert_eq!(at("[[beta no", "Beta"), "[[Beta Note]]");
        assert_eq!(at("[[ga", "Gamma"), "[[Gamma]]");
        // A path with a folder takes the basename as display text.
        assert_eq!(at("[[al", "Sub/Alpha"), "[[Sub/Alpha|Alpha]]");
        assert_eq!(at("[[al", "Alpha"), "[[Alpha]]");
        assert_eq!(at("[[alpha ali", "Alpha Alias"), "[[Alpha|Alpha Alias]]");
        assert_eq!(at("[[sub alias", "Sub Alias"), "[[Sub/Alpha|Sub Alias]]");
        assert_eq!(at("[[Alpha|", "Alpha Alias"), "[[Alpha|Alpha Alias]]");
        assert_eq!(at("[[Alpha|disp", "disp"), "[[Alpha|disp]]");
        assert_eq!(
            at("[[Alpha#first", "First Heading"),
            "[[Alpha#First Heading]]"
        );
        // An attachment never takes display text.
        assert_eq!(at("[[pi", "pic.png"), "[[pic.png]]");
        assert_eq!(at("![[beta no", "Beta"), "![[Beta Note]]");
        assert_eq!(at("![[pi", "pic.png"), "![[pic.png]]");
        // Nothing matched: the query is linked as typed, and no note is
        // created.
        assert_eq!(
            at("[[No Such Note At All", "No Such"),
            "[[No Such Note At All]]"
        );
    }

    #[test]
    fn a_heading_keeps_the_path_as_typed() {
        let index = vault();
        for format in [
            LinkFormat::Shortest,
            LinkFormat::Relative,
            LinkFormat::Absolute,
        ] {
            let opts = wiki(format);
            assert_eq!(
                accept(
                    &index,
                    "Scratch.md",
                    "[[Gamma#gamma h",
                    "Gamma Heading",
                    Accept::Whole,
                    opts
                ),
                "[[Gamma#Gamma Heading]]"
            );
            assert_eq!(
                accept(
                    &index,
                    "Scratch.md",
                    "[[Sub/Gamma#",
                    "Gamma Heading",
                    Accept::Whole,
                    opts
                ),
                "[[Sub/Gamma#Gamma Heading]]"
            );
        }
    }

    #[test]
    fn a_heading_with_link_syntax_is_written_safely() {
        let mut index = VaultIndex::new();
        let source = "## Meeting [[Alice]]\n\n## A | B\n";
        let path = NotePath::parse("Weird.md").expect("path");
        let document = Document::parse(source, "Weird");
        let note = Note::from_source(path, source);
        index
            .upsert_note(&note, &document)
            .expect("an indexed note");
        let opts = wiki(LinkFormat::Shortest);
        let inserted = accept(
            &index,
            "Scratch.md",
            "[[Weird#Meet",
            "Meeting",
            Accept::Whole,
            opts,
        );
        assert_eq!(inserted, "[[Weird#Meeting Alice]]");
        let parsed = Document::parse(&inserted, "");
        assert_eq!(parsed.links.len(), 1);
        assert_eq!(parsed.links[0].heading.as_deref(), Some("Meeting Alice"));
        assert!(document.find_heading("Meeting Alice").is_some());

        let inserted = accept(
            &index,
            "Scratch.md",
            "[[Weird#A",
            "A | B",
            Accept::Whole,
            opts,
        );
        assert_eq!(inserted, "[[Weird#A B]]");
        let parsed = Document::parse(&inserted, "");
        assert_eq!(parsed.links.len(), 1);
        assert_eq!(parsed.links[0].heading.as_deref(), Some("A B"));
        assert!(document.find_heading("A B").is_some());
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "the format matrix is clearer in one observed sequence"
    )]
    fn wikilinks_in_the_other_formats() {
        let index = vault();
        let relative = wiki(LinkFormat::Relative);
        let absolute = wiki(LinkFormat::Absolute);
        // From the root, `relative` and `absolute` both name the folder.
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "[[ga",
                "Gamma",
                Accept::Whole,
                relative
            ),
            "[[Sub/Gamma|Gamma]]"
        );
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "[[ga",
                "Gamma",
                Accept::Whole,
                absolute
            ),
            "[[Sub/Gamma|Gamma]]"
        );
        // From inside `Sub`, only `relative` climbs out.
        assert_eq!(
            accept(
                &index,
                "Sub/Source.md",
                "[[beta no",
                "Beta",
                Accept::Whole,
                relative
            ),
            "[[../Beta Note|Beta Note]]"
        );
        assert_eq!(
            accept(
                &index,
                "Sub/Source.md",
                "[[ga",
                "Gamma",
                Accept::Whole,
                relative
            ),
            "[[Gamma]]"
        );
        assert_eq!(
            accept(
                &index,
                "Sub/Source.md",
                "[[al",
                "Sub/Alpha",
                Accept::Whole,
                relative
            ),
            "[[Alpha]]"
        );
        assert_eq!(
            accept(
                &index,
                "Sub/Source.md",
                "[[al",
                "Alpha",
                Accept::Whole,
                relative
            ),
            "[[../Alpha|Alpha]]"
        );
        // An attachment keeps its extension and still takes no display text.
        assert_eq!(
            accept(
                &index,
                "Sub/Source.md",
                "[[pi",
                "pic.png",
                Accept::Whole,
                relative
            ),
            "[[../pic.png]]"
        );
        assert_eq!(
            accept(
                &index,
                "Sub/Source.md",
                "[[beta no",
                "Beta",
                Accept::Whole,
                absolute
            ),
            "[[Beta Note]]"
        );
        assert_eq!(
            accept(
                &index,
                "Sub/Source.md",
                "[[ga",
                "Gamma",
                Accept::Whole,
                absolute
            ),
            "[[Sub/Gamma|Gamma]]"
        );
    }

    #[test]
    fn markdown_links() {
        let index = vault();
        let opts = markdown(LinkFormat::Shortest);
        let at = |line, want| accept(&index, "Scratch.md", line, want, Accept::Whole, opts);
        // The text is the basename, the destination keeps `.md`, and only
        // spaces are encoded.
        assert_eq!(at("[[beta no", "Beta"), "[Beta Note](Beta%20Note.md)");
        assert_eq!(at("[[ga", "Gamma"), "[Gamma](Gamma.md)");
        assert_eq!(at("[[al", "Sub/Alpha"), "[Alpha](Sub/Alpha.md)");
        assert_eq!(at("[[alpha ali", "Alpha Alias"), "[Alpha Alias](Alpha.md)");
        assert_eq!(
            at("[[Alpha#first", "First Heading"),
            "[First Heading](Alpha.md#First%20Heading)"
        );
        // An attachment's text drops the extension; the destination keeps it.
        assert_eq!(at("[[pi", "pic.png"), "[pic](pic.png)");
        assert_eq!(at("![[beta no", "Beta"), "![Beta Note](Beta%20Note.md)");
        assert_eq!(at("![[pi", "pic.png"), "![pic](pic.png)");
        // With no file behind it: no `.md`, and no text.
        assert_eq!(
            at("[[No Such Note At All", "No Such"),
            "[](No%20Such%20Note%20At%20All)"
        );
        assert_eq!(at("[[Alpha|disp", "disp"), "[disp](Alpha)");
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "[[Sub/Gamma#",
                "Gamma Heading",
                Accept::Whole,
                opts
            ),
            "[Gamma Heading](Sub/Gamma.md#Gamma%20Heading)"
        );
    }

    #[test]
    fn the_three_accept_keys_differ() {
        let index = vault();
        let opts = wiki(LinkFormat::Shortest);
        let case = |key: Accept| accept(&index, "Scratch.md", "[[beta no", "Beta", key, opts);
        assert_eq!(case(Accept::Whole), "[[Beta Note]]");
        assert_eq!(case(Accept::Inside), "[[Beta Note]]");
        // Shift+Enter ignores the row and links the query as typed.
        assert_eq!(case(Accept::Typed), "[[beta no]]");
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "[[alpha ali",
                "Alpha Alias",
                Accept::Typed,
                opts
            ),
            "[[alpha ali]]"
        );
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "[[be",
                "Beta",
                Accept::Typed,
                markdown(LinkFormat::Shortest)
            ),
            "[](be)"
        );
    }

    #[test]
    fn the_cursor_lands_where_obsidian_leaves_it() {
        let index = vault();
        let path = source("Scratch.md");
        let vault = Vault {
            index: &index,
            source: &path,
        };
        let line = "[[beta no";
        let triggered = trigger(line, line.len()).expect("triggers");
        let rows = suggestions(&triggered, &vault);
        let item = &rows
            .iter()
            .find(|row| row.label.contains("Beta"))
            .expect("Beta Note is offered")
            .item;
        let opts = wiki(LinkFormat::Shortest);
        // Enter sits after the brackets; Tab inside them, so a `#heading` can
        // follow what was just accepted.
        assert_eq!(
            insert(&triggered, item, Accept::Whole, &vault, opts).cursor,
            "[[Beta Note]]".len()
        );
        assert_eq!(
            insert(&triggered, item, Accept::Inside, &vault, opts).cursor,
            "[[Beta Note".len()
        );
        // A markdown link has nowhere to stand, so Tab lands where Enter does.
        let opts = markdown(LinkFormat::Shortest);
        let whole = insert(&triggered, item, Accept::Whole, &vault, opts);
        assert_eq!(whole.cursor, whole.text.len());
        assert_eq!(
            insert(&triggered, item, Accept::Inside, &vault, opts).cursor,
            whole.text.len()
        );
        // With no text to show the cursor goes between the brackets.
        let typed = insert(&triggered, &Item::Literal, Accept::Whole, &vault, opts);
        assert_eq!((typed.text.as_str(), typed.cursor), ("[](beta%20no)", 1));
    }

    #[test]
    fn an_existing_closing_pair_is_consumed() {
        let index = vault();
        let opts = wiki(LinkFormat::Shortest);
        // The `|` marks the cursor: `[[be|]]`.
        assert_eq!(
            accept(&index, "Scratch.md", "[[be|]]", "Beta", Accept::Whole, opts),
            "[[Beta Note]]"
        );
        let line = "[[be]]";
        let triggered = trigger(line, 4).expect("triggers inside the brackets");
        assert_eq!(triggered.after, "]]");
        let path = source("Scratch.md");
        let vault = Vault {
            index: &index,
            source: &path,
        };
        assert_eq!(
            insert(&triggered, &Item::Literal, Accept::Whole, &vault, opts).consume,
            2
        );
    }

    #[test]
    fn tags_are_written_with_a_space_on_enter_only() {
        let index = vault();
        let opts = wiki(LinkFormat::Shortest);
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "#inl",
                "inline-tag",
                Accept::Whole,
                opts
            ),
            "#inline-tag "
        );
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "#inl",
                "inline-tag",
                Accept::Inside,
                opts
            ),
            "#inline-tag"
        );
    }

    #[test]
    fn accepting_a_callout_row_closes_the_marker_and_keeps_metadata() {
        let index = vault();
        let opts = wiki(LinkFormat::Shortest);
        assert_eq!(
            accept(&index, "Scratch.md", "> [!ti", "tip", Accept::Whole, opts),
            "> [!tip]"
        );
        assert_eq!(
            accept(
                &index,
                "Scratch.md",
                "Text [!note|pi",
                "pink",
                Accept::Whole,
                opts
            ),
            "Text [!note|pink]"
        );
        // A closing bracket already after the cursor is consumed, not doubled.
        let line = "## [!tip]";
        let triggered = trigger(line, 8).expect("triggers inside the marker");
        let path = source("Scratch.md");
        let vault = Vault {
            index: &index,
            source: &path,
        };
        let insertion = insert(
            &triggered,
            &Item::Callout {
                type_name: "tip".to_owned(),
                metadata: None,
            },
            Accept::Whole,
            &vault,
            opts,
        );
        assert_eq!((insertion.text.as_str(), insertion.consume), ("[!tip]", 1));
    }
}
