//! What the vault offers for a query.
//!
//! The link suggester lists every note and every alias, and — unlike the quick
//! switcher — no unresolved link targets. An empty query lists every file; a
//! query is fuzzy matched. The tag suggester lists every tag, parent segments
//! included, and the `#` of a heading query lists the target note's headings.

use std::ops::Range;

use crate::callouts::{CalloutRegistry, is_valid_callout_type};
use crate::index::{IndexedNote, VaultIndex};
use crate::markdown::{LinkSubpath, parse_wikilink_body};
use crate::note::NotePath;
use crate::search::fuzzy_match;

use crate::suggest::links::{display_path, folder_of};
use crate::suggest::trigger::{Kind, Triggered};

/// The item limit on every suggester.
pub const LIMIT: usize = 100;

/// What the vault looks like to the suggester: the index and the note the link
/// is being written in.
#[derive(Debug, Clone, Copy)]
pub struct Vault<'a> {
    /// The incremental index of notes, aliases, headings, tags, and attachments.
    pub index: &'a VaultIndex,
    /// The vault path of the note being edited.
    pub source: &'a NotePath,
}

/// What accepting a row links to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A file in the vault, by vault path.
    File {
        /// The target's vault-relative path.
        path: String,
    },
    /// An alias of a file; the alias becomes the link's display text.
    Alias {
        /// The target's vault-relative path.
        path: String,
        /// The frontmatter alias that was picked.
        alias: String,
    },
    /// A heading in a file. `path` is empty for a heading in the note being
    /// edited (`[[#`).
    Heading {
        /// The target's vault-relative path, or empty for the source note.
        path: String,
        /// The heading text, without its hashes.
        heading: String,
    },
    /// A tag, without its `#`.
    Tag {
        /// The tag name.
        tag: String,
    },
    /// The query as typed: a note that does not exist yet, or display text
    /// after a `|` that is not one of the target's aliases.
    Literal,
    /// A callout type, or a metadata word for an existing type.
    Callout {
        /// The callout type to write after `[!`.
        type_name: String,
        /// A metadata word to append after `|`, if one was picked.
        metadata: Option<String>,
    },
}

/// One row of the popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// What accepting the row writes.
    pub item: Item,
    /// What the row reads.
    pub label: String,
    /// The muted text at the end of the row.
    pub detail: Option<String>,
    /// Byte ranges of `label` that the query matched.
    pub ranges: Vec<Range<usize>>,
}

impl Suggestion {
    const fn new(item: Item, label: String, detail: Option<String>) -> Self {
        Self {
            item,
            label,
            detail,
            ranges: Vec::new(),
        }
    }
}

/// Returns the rows to offer for `triggered`, at most [`LIMIT`] of them.
#[must_use]
pub fn suggestions(triggered: &Triggered<'_>, vault: &Vault<'_>) -> Vec<Suggestion> {
    suggestions_with_callouts(triggered, vault, None)
}

/// Returns the rows to offer for `triggered`, using `callouts` for `[!`
/// suggestions and the built-in definitions when absent.
#[must_use]
pub fn suggestions_with_callouts(
    triggered: &Triggered<'_>,
    vault: &Vault<'_>,
    callouts: Option<&CalloutRegistry>,
) -> Vec<Suggestion> {
    let mut out = match triggered.kind {
        Kind::Link | Kind::Embed => link_suggestions(triggered.query, vault),
        Kind::Tag => tag_suggestions(triggered.query, vault),
        Kind::Callout => callout_suggestions(triggered.query, callouts),
    };
    out.truncate(LIMIT);
    out
}

/// Callout type rows, or palette metadata words after a `|`.
fn callout_suggestions(query: &str, callouts: Option<&CalloutRegistry>) -> Vec<Suggestion> {
    let builtin = CalloutRegistry::builtin();
    let registry = callouts.unwrap_or(&builtin);
    if let Some((type_part, word_query)) = query.split_once('|') {
        let type_name = type_part.trim();
        if !is_valid_callout_type(type_name) {
            return Vec::new();
        }
        let word_query = word_query.trim();
        let mut out = Vec::new();
        for word in registry.metadata_words() {
            let ranges = if word_query.is_empty() {
                Vec::new()
            } else {
                match fuzzy_match(word_query, word) {
                    Some(found) => found.ranges,
                    None => continue,
                }
            };
            out.push(Suggestion {
                item: Item::Callout {
                    type_name: type_name.to_owned(),
                    metadata: Some(word.to_owned()),
                },
                label: word.to_owned(),
                detail: Some("metadata word".to_owned()),
                ranges,
            });
        }
        return out;
    }
    let query = query.trim();
    let mut scored: Vec<(f64, Suggestion)> = Vec::new();
    for definition in registry.definitions() {
        let matches = if query.is_empty() {
            Some(crate::search::FuzzyMatch {
                score: 0.0,
                ranges: Vec::new(),
            })
        } else {
            fuzzy_match(query, &definition.id).or_else(|| {
                definition.aliases.iter().find_map(|alias| {
                    // The row shows the definition id, so a match on an alias
                    // cannot provide ranges into the label.
                    fuzzy_match(query, alias).map(|mut found| {
                        found.ranges.clear();
                        found
                    })
                })
            })
        };
        let Some(found) = matches else {
            continue;
        };
        let detail = if definition.name.trim().is_empty() {
            None
        } else {
            Some(definition.name.clone())
        };
        scored.push((
            found.score,
            Suggestion {
                item: Item::Callout {
                    type_name: definition.id.clone(),
                    metadata: None,
                },
                label: definition.id.clone(),
                detail,
                ranges: found.ranges,
            },
        ));
    }
    if !query.is_empty() {
        scored.sort_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then_with(|| left.1.label.cmp(&right.1.label))
        });
    }
    let mut out: Vec<Suggestion> = scored
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect();
    if out.is_empty() && !query.is_empty() && is_valid_callout_type(query) {
        out.push(Suggestion {
            item: Item::Callout {
                type_name: query.to_owned(),
                metadata: None,
            },
            label: query.to_owned(),
            detail: Some("New callout".to_owned()),
            ranges: Vec::new(),
        });
    }
    out
}

/// The link suggester splits the one query itself: `Alpha#First` asks for a
/// heading, `Alpha|disp` for display text.
fn link_suggestions(query: &str, vault: &Vault<'_>) -> Vec<Suggestion> {
    // A `|` always starts display text, even when nothing is typed after it.
    if let Some((before, typed)) = query.split_once('|') {
        let target = parse_wikilink_body(before).target;
        return alias_suggestions(&target, typed, vault);
    }
    let parsed = parse_wikilink_body(query);
    match parsed.subpath {
        // painit-core does not index block positions yet, so a `#^` query has
        // no rows; accepting the text as typed still writes the block link.
        Some(LinkSubpath::Block(_)) => Vec::new(),
        Some(LinkSubpath::Headings(headings)) => {
            let typed = headings.last().map_or("", String::as_str);
            heading_suggestions(&parsed.target, typed, vault)
        }
        None => file_suggestions(query.trim(), vault),
    }
}

/// Every note, alias and attachment: in index order while the query is empty
/// and fuzzy matched once it is not.
fn file_suggestions(query: &str, vault: &Vault<'_>) -> Vec<Suggestion> {
    let mut scored: Vec<(f64, Suggestion)> = Vec::new();
    for note in vault.index.notes() {
        let path = note.path().as_str();
        let folder = folder_detail(path);
        push_scored(
            &mut scored,
            query,
            Item::File {
                path: path.to_owned(),
            },
            display_path(path),
            folder,
        );
        for alias in note.aliases() {
            push_scored(
                &mut scored,
                query,
                Item::Alias {
                    path: path.to_owned(),
                    alias: alias.clone(),
                },
                alias,
                Some(format!("alias of {}", display_path(path))),
            );
        }
    }
    for path in vault.index.attachments() {
        push_scored(
            &mut scored,
            query,
            Item::File {
                path: path.to_owned(),
            },
            display_path(path),
            folder_detail(path),
        );
    }
    if !query.is_empty() {
        scored.sort_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then_with(|| left.1.label.cmp(&right.1.label))
        });
    }
    let mut out: Vec<Suggestion> = scored
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect();
    // A query nothing matches offers to link it as typed; no file is created
    // until the link is followed.
    if out.is_empty() && !query.is_empty() {
        out.push(Suggestion::new(
            Item::Literal,
            query.to_owned(),
            Some("Not created yet".to_owned()),
        ));
    }
    out
}

/// Adds one scored row, or nothing when `query` does not match its label.
fn push_scored(
    scored: &mut Vec<(f64, Suggestion)>,
    query: &str,
    item: Item,
    label: &str,
    detail: Option<String>,
) {
    if query.is_empty() {
        scored.push((0.0, Suggestion::new(item, label.to_owned(), detail)));
        return;
    }
    if let Some(found) = fuzzy_match(query, label) {
        let mut suggestion = Suggestion::new(item, label.to_owned(), detail);
        suggestion.ranges = found.ranges;
        scored.push((found.score, suggestion));
    }
}

/// Returns the folder part of a file's path, which a row shows as its detail.
fn folder_detail(path: &str) -> Option<String> {
    let folder = folder_of(path);
    (!folder.is_empty()).then(|| folder.to_owned())
}

/// The headings of the note the query points at, in document order. An empty
/// path means the note being edited (`[[#`).
fn heading_suggestions(path: &str, query: &str, vault: &Vault<'_>) -> Vec<Suggestion> {
    let Some(target) = target_note(path, vault) else {
        return Vec::new();
    };
    let shown_path = if path.is_empty() {
        String::new()
    } else {
        target.path().as_str().to_owned()
    };
    let mut out = Vec::new();
    for heading in target.headings() {
        let mut suggestion = Suggestion::new(
            Item::Heading {
                path: shown_path.clone(),
                heading: heading.clone(),
            },
            heading.clone(),
            None,
        );
        if !query.is_empty() {
            match fuzzy_match(query, heading) {
                Some(found) => suggestion.ranges = found.ranges,
                None => continue,
            }
        }
        out.push(suggestion);
    }
    out
}

/// The note a `#` query points at: the one named, or the one being edited when
/// the path is empty.
fn target_note<'a>(path: &str, vault: &'a Vault<'_>) -> Option<&'a IndexedNote> {
    let resolved = vault.index.resolve_link_from(path, vault.source)?;
    let id = resolved.note_id()?;
    vault.index.note(id)
}

/// The target's aliases, or the text typed after the `|` as display text.
fn alias_suggestions(path: &str, typed: &str, vault: &Vault<'_>) -> Vec<Suggestion> {
    let mut out = Vec::new();
    if let Some(target) = target_note(path, vault) {
        let target_path = target.path().as_str();
        for alias in target.aliases() {
            let mut suggestion = Suggestion::new(
                Item::Alias {
                    path: target_path.to_owned(),
                    alias: alias.clone(),
                },
                alias.clone(),
                Some("alias".to_owned()),
            );
            if !typed.is_empty() {
                match fuzzy_match(typed, alias) {
                    Some(found) => suggestion.ranges = found.ranges,
                    None => continue,
                }
            }
            out.push(suggestion);
        }
    }
    if out.is_empty() && !typed.is_empty() {
        out.push(Suggestion::new(
            Item::Literal,
            typed.to_owned(),
            Some("display text".to_owned()),
        ));
    }
    out
}

/// Every tag in the vault, parent segments included, alphabetically.
fn tag_suggestions(query: &str, vault: &Vault<'_>) -> Vec<Suggestion> {
    let counts: Vec<(&str, usize)> = vault.index.tags().collect();
    // `project/alpha` also offers `project`; the tag pane counts them the same
    // way.
    let mut names: Vec<String> = Vec::new();
    for (name, _) in &counts {
        let mut at = 0;
        while let Some(offset) = name.get(at..).and_then(|rest| rest.find('/')) {
            if let Some(parent) = name.get(..at + offset) {
                names.push(parent.to_owned());
            }
            at += offset + 1;
        }
        names.push((*name).to_owned());
    }
    names.sort();
    names.dedup();
    let mut out = Vec::new();
    for tag in names {
        let count = counts
            .iter()
            .find(|(name, _)| *name == tag)
            .map(|(_, count)| *count);
        let mut suggestion = Suggestion::new(
            Item::Tag { tag: tag.clone() },
            tag.clone(),
            count.map(|count| count.to_string()),
        );
        if !query.is_empty() {
            match fuzzy_match(query, &tag) {
                Some(found) => suggestion.ranges = found.ranges,
                None => continue,
            }
        }
        out.push(suggestion);
    }
    if !query.is_empty() {
        out.sort_by(|left, right| {
            left.label
                .len()
                .cmp(&right.label.len())
                .then_with(|| left.label.cmp(&right.label))
        });
    }
    out
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index rows they just asserted on their own fixtures"
)]
mod tests {
    use super::*;
    use crate::markdown::Document;
    use crate::note::Note;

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

    fn rows(index: &VaultIndex, line: &str) -> Vec<Suggestion> {
        let path = source("Scratch.md");
        let vault = Vault {
            index,
            source: &path,
        };
        let triggered = crate::suggest::trigger::trigger(line, line.len()).expect("triggers");
        suggestions(&triggered, &vault)
    }

    fn labels(index: &VaultIndex, line: &str) -> Vec<String> {
        rows(index, line).into_iter().map(|row| row.label).collect()
    }

    #[test]
    fn files_aliases_and_attachments_are_offered() {
        let index = vault();
        let labels = labels(&index, "[[");
        assert!(labels.iter().any(|label| label == "Alpha"));
        assert!(labels.iter().any(|label| label == "Sub/Alpha"));
        assert!(labels.iter().any(|label| label == "Alpha Alias"));
        assert!(labels.iter().any(|label| label == "Beta Note"));
        assert!(labels.iter().any(|label| label == "pic.png"));
        // The first row is the index's first note.
        assert_eq!(labels.first().map(String::as_str), Some("Alpha"));
    }

    #[test]
    fn a_query_fuzzy_matches_labels() {
        let index = vault();
        let labels = labels(&index, "[[ga");
        assert!(labels.iter().any(|label| label == "Sub/Gamma"));
        let literal = rows(&index, "[[No Such Note At All");
        assert_eq!(
            literal.first().map(|row| &row.item),
            Some(&Item::Literal),
            "nothing matched, so the typed query is the row"
        );
    }

    #[test]
    fn a_headings_query_lists_the_target_s_heading_names() {
        let index = vault();
        let found = rows(&index, "[[Alpha#first");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "First Heading");
        assert_eq!(
            found[0].item,
            Item::Heading {
                path: "Alpha.md".to_owned(),
                heading: "First Heading".to_owned()
            }
        );
    }

    #[test]
    fn a_same_note_heading_query_keeps_the_path_empty() {
        let index = vault();
        let path = source("Alpha.md");
        let vault = Vault {
            index: &index,
            source: &path,
        };
        let triggered = crate::suggest::trigger::trigger("[[#first", 8).expect("triggers");
        let rows = suggestions(&triggered, &vault);
        assert_eq!(
            rows.first().map(|row| row.item.clone()),
            Some(Item::Heading {
                path: String::new(),
                heading: "First Heading".to_owned()
            })
        );
    }

    #[test]
    fn an_alias_query_offers_the_target_s_aliases() {
        let index = vault();
        let found = rows(&index, "[[Alpha|");
        let alias = found
            .iter()
            .find(|row| row.label == "Alpha Alias")
            .expect("the alias is offered");
        assert_eq!(
            alias.item,
            Item::Alias {
                path: "Alpha.md".to_owned(),
                alias: "Alpha Alias".to_owned()
            }
        );
        // Typed text that is not an alias is offered as display text.
        let found = rows(&index, "[[Alpha|disp");
        assert_eq!(found.first().map(|row| &row.item), Some(&Item::Literal));
    }

    #[test]
    fn tags_include_parent_segments_and_counts() {
        let index = vault();
        let rows = rows(&index, "#");
        let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(
            labels,
            ["beta-tag", "inline-tag", "project", "project/alpha"]
        );
        let project = rows
            .iter()
            .find(|row| row.label == "project")
            .expect("the parent tag");
        assert_eq!(
            project.item,
            Item::Tag {
                tag: "project".to_owned()
            }
        );
    }

    #[test]
    fn callout_triggers_offer_types_and_metadata_words() {
        let index = vault();
        let all = labels(&index, "[!");
        assert!(all.iter().any(|label| label == "note"));
        assert!(all.iter().any(|label| label == "warning"));
        let typed = labels(&index, "[!ti");
        assert!(typed.iter().any(|label| label == "tip"));
        let words = labels(&index, "[!note|pi");
        assert!(words.iter().any(|label| label == "pink"));
        // An alias matches the row that writes the definition's id, but the
        // alias's ranges cannot point into that different label.
        let rows = rows(&index, "[!faq");
        let row = rows
            .iter()
            .find(|row| row.label == "question")
            .expect("the alias row");
        assert!(row.ranges.is_empty(), "{:?}", row.ranges);
    }
}
