//! The rows of the backlinks panes: grouping, filtering, sorting and folding.
//!
//! Nothing here draws or reads files. The panes pass in what they know about a
//! note, so every rule can be tested without a window.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use painit_core::{Backlink, NoteId};

use super::NotePaneGroup;
use super::file_tree::{FileSortOrder, natural_cmp};
use crate::panes::{CanvasBacklink, MentionSection};

/// One navigable row of the backlinks pane in render order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BacklinkListRow {
    Group(NotePaneGroup),
    Note {
        id: String,
        title: String,
        note: NoteId,
    },
    Snippet(SnippetRow),
}

/// An excerpt of a note that links to or mentions another one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SnippetRow {
    pub(super) id: String,
    pub(super) text: String,
    pub(super) ranges: Vec<Range<usize>>,
    pub(super) note: NoteId,
    pub(super) line: Option<u32>,
    pub(super) mention: Option<MentionLink>,
}

/// An unlinked mention the Link button can turn into a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MentionLink {
    pub(super) target: NoteId,
    pub(super) source_range: Range<usize>,
    pub(super) mentioned: String,
}

/// The excerpts of one note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BacklinkGroup {
    pub(super) note: NoteId,
    pub(super) title: String,
    pub(super) snippets: Vec<SnippetRow>,
}

/// The two sections of a backlinks pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct BacklinkGroups {
    pub(super) linked: Vec<BacklinkGroup>,
    pub(super) unlinked: Vec<BacklinkGroup>,
}

/// When a note was modified and created, in that order.
pub(super) type NoteTimes = HashMap<NoteId, (u64, u64)>;

impl BacklinkGroups {
    /// Groups links and mentions by the note they are in. Several links on one
    /// line share one excerpt.
    #[cfg(test)]
    pub(super) fn new(
        backlinks: &[Backlink],
        mentions: &MentionSection,
        title: impl Fn(&Backlink) -> String,
        excerpt: impl FnMut(&Backlink) -> String,
    ) -> Self {
        Self::new_with_canvases(backlinks, mentions, &[], title, excerpt)
    }

    /// Groups note backlinks, unlinked mentions, and canvas card links by
    /// source. Canvas groups follow the notes in the linked section; a file
    /// card adds its group without a snippet, and text card links each show
    /// the line that holds them.
    pub(super) fn new_with_canvases(
        backlinks: &[Backlink],
        mentions: &MentionSection,
        canvases: &[CanvasBacklink],
        title: impl Fn(&Backlink) -> String,
        mut excerpt: impl FnMut(&Backlink) -> String,
    ) -> Self {
        let mut linked: Vec<BacklinkGroup> = Vec::new();
        let mut group_at: HashMap<&NoteId, usize> = HashMap::new();
        let mut previous = None;
        for backlink in backlinks {
            let place = Some((&backlink.source, backlink.line));
            if previous == place {
                continue;
            }
            previous = place;
            let index = *group_at.entry(&backlink.source).or_insert_with(|| {
                linked.push(BacklinkGroup {
                    note: backlink.source.clone(),
                    title: title(backlink),
                    snippets: Vec::new(),
                });
                linked.len() - 1
            });
            if let Some(group) = linked.get_mut(index) {
                group.snippets.push(SnippetRow {
                    id: format!("backlink-{}:{}", backlink.source.as_str(), backlink.line),
                    text: excerpt(backlink),
                    ranges: Vec::new(),
                    note: backlink.source.clone(),
                    line: Some(backlink.line),
                    mention: None,
                });
            }
        }
        for backlink in canvases {
            let Ok(source) = NoteId::new(backlink.source.clone()) else {
                continue;
            };
            let index = match linked.iter().position(|group| group.note == source) {
                Some(index) => index,
                None => {
                    linked.push(BacklinkGroup {
                        note: source.clone(),
                        title: backlink.title.clone(),
                        snippets: Vec::new(),
                    });
                    linked.len() - 1
                }
            };
            let Some(text) = &backlink.snippet else {
                continue;
            };
            let Some(group) = linked.get_mut(index) else {
                continue;
            };
            if group.snippets.iter().any(|snippet| snippet.text == *text) {
                continue;
            }
            group.snippets.push(SnippetRow {
                id: format!(
                    "backlink-canvas-{}:{}",
                    source.as_str(),
                    group.snippets.len()
                ),
                text: text.clone(),
                ranges: Vec::new(),
                note: source,
                line: None,
                mention: None,
            });
        }
        Self {
            linked,
            unlinked: mention_groups(mentions),
        }
    }

    /// Keeps the notes whose title, path or excerpts contain `query`.
    pub(super) fn filter<'a>(&mut self, query: &str, path: impl Fn(&NoteId) -> Option<&'a str>) {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return;
        }
        let contains = |text: &str| text.to_lowercase().contains(&query);
        let matches = |group: &BacklinkGroup| {
            contains(&group.title)
                || path(&group.note).is_some_and(contains)
                || group.snippets.iter().any(|snippet| contains(&snippet.text))
        };
        self.linked.retain(matches);
        self.unlinked.retain(matches);
    }

    /// Sorts both sections. `times` is only asked for an order that needs it.
    pub(super) fn sort(&mut self, order: FileSortOrder, times: impl Fn(&[NoteId]) -> NoteTimes) {
        let times = if order.uses_times() {
            let notes: Vec<NoteId> = self
                .linked
                .iter()
                .chain(&self.unlinked)
                .map(|group| group.note.clone())
                .collect();
            times(&notes)
        } else {
            NoteTimes::new()
        };
        let stamp = |group: &BacklinkGroup| times.get(&group.note).copied().unwrap_or((0, 0));
        for groups in [&mut self.linked, &mut self.unlinked] {
            groups.sort_by(|left, right| {
                let by_name = natural_cmp(&left.title, &right.title)
                    .then_with(|| natural_cmp(left.note.as_str(), right.note.as_str()));
                let (left, right) = (stamp(left), stamp(right));
                match order {
                    FileSortOrder::NameAsc => by_name,
                    FileSortOrder::NameDesc => by_name.reverse(),
                    FileSortOrder::ModifiedNewest => right.0.cmp(&left.0).then(by_name),
                    FileSortOrder::ModifiedOldest => left.0.cmp(&right.0).then(by_name),
                    FileSortOrder::CreatedNewest => right.1.cmp(&left.1).then(by_name),
                    FileSortOrder::CreatedOldest => left.1.cmp(&right.1).then(by_name),
                }
            });
        }
    }

    /// Lists the visible rows in render order.
    pub(super) fn into_rows(self, collapsed: &BTreeSet<NotePaneGroup>) -> Vec<BacklinkListRow> {
        let mut rows = Vec::new();
        for (section, prefix, groups) in [
            (NotePaneGroup::Linked, "backlink", self.linked),
            (NotePaneGroup::UnlinkedIncoming, "mentions", self.unlinked),
        ] {
            rows.push(BacklinkListRow::Group(section));
            if collapsed.contains(&section) {
                continue;
            }
            for group in groups {
                rows.push(BacklinkListRow::Note {
                    id: format!("{prefix}-{}", group.note.as_str()),
                    title: group.title,
                    note: group.note,
                });
                rows.extend(group.snippets.into_iter().map(BacklinkListRow::Snippet));
            }
        }
        rows
    }
}

fn mention_groups(mentions: &MentionSection) -> Vec<BacklinkGroup> {
    mentions
        .groups
        .iter()
        .map(|group| {
            let snippets = group
                .matches
                .iter()
                .map(|mention| {
                    let mentioned = mention
                        .ranges
                        .first()
                        .and_then(|range| mention.text.get(range.clone()))
                        .unwrap_or_default()
                        .to_owned();
                    let link = mention
                        .target
                        .clone()
                        .filter(|_| !mentioned.is_empty())
                        .map(|target| MentionLink {
                            target,
                            source_range: mention.source_range.clone(),
                            mentioned,
                        });
                    SnippetRow {
                        id: format!("mention-{}:{}", group.note.as_str(), mention.offset),
                        text: mention.text.clone(),
                        ranges: mention.ranges.clone(),
                        note: group.note.clone(),
                        line: None,
                        mention: link,
                    }
                })
                .collect();
            BacklinkGroup {
                note: group.note.clone(),
                title: group.label.clone(),
                snippets,
            }
        })
        .collect()
}

/// The position of a row among the children of the scroll container, which also
/// holds a placeholder for an empty open section and a spacer after each one.
pub(super) fn scroll_child_index(
    rows: &[BacklinkListRow],
    collapsed: &BTreeSet<NotePaneGroup>,
    row_index: usize,
) -> Option<usize> {
    let mut extra = 0;
    let mut open_section = None;
    for (index, row) in rows.iter().enumerate() {
        if let BacklinkListRow::Group(group) = row {
            if let Some((start, empty_note)) = open_section {
                extra += 1 + usize::from(start + 1 == index && empty_note);
            }
            open_section = Some((index, !collapsed.contains(group)));
        }
        if index == row_index {
            return Some(index + extra);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::assert_is_empty,
        clippy::indexing_slicing,
        clippy::redundant_closure_for_method_calls,
        reason = "tests index fixed fixtures and assert on small collections"
    )]

    use std::collections::BTreeSet;

    use painit_core::{Backlink, NoteId, NotePath};

    use super::super::NotePaneGroup;
    use super::{
        BacklinkGroups, BacklinkListRow, FileSortOrder, NoteTimes, SnippetRow, scroll_child_index,
    };
    use crate::panes::{MentionGroup, MentionMatch, MentionSection};

    fn id(path: &str) -> NoteId {
        NoteId::new(path).expect("note id")
    }

    fn link(source: &str, line: u32) -> Backlink {
        Backlink {
            source: id(source),
            source_path: NotePath::parse(source).expect("path"),
            line,
            snippet: format!("{source} line {line}"),
            heading: None,
            block_id: None,
            embed: false,
            link_text: "target".to_owned(),
        }
    }

    /// One mention of the word at the start of `text`.
    fn mention(note: &str, text: &str, word: usize) -> MentionSection {
        MentionSection {
            groups: vec![MentionGroup {
                note: id(note),
                label: note.trim_end_matches(".md").to_owned(),
                matches: vec![MentionMatch {
                    text: text.to_owned(),
                    ranges: std::iter::once(0..word).collect(),
                    offset: 7,
                    source_range: 7..7 + word,
                    target: Some(id("target.md")),
                }],
            }],
            count: 1,
            capped: false,
        }
    }

    fn groups(links: &[Backlink], mentions: &MentionSection) -> BacklinkGroups {
        BacklinkGroups::new(
            links,
            mentions,
            |link| link.source_path.title().to_owned(),
            |link| link.snippet.clone(),
        )
    }

    fn linked_titles(groups: &BacklinkGroups) -> Vec<&str> {
        let titles = groups.linked.iter().map(|group| group.title.as_str());
        titles.collect()
    }

    #[test]
    fn links_are_grouped_by_note_and_share_an_excerpt_per_line() {
        let links = [
            link("a.md", 1),
            link("a.md", 1),
            link("b.md", 4),
            link("a.md", 9),
        ];
        let groups = groups(&links, &MentionSection::default());
        assert_eq!(linked_titles(&groups), ["a", "b"]);
        let lines = |index: usize| -> Vec<_> {
            let snippets = groups.linked.get(index).map(|group| &group.snippets);
            snippets.into_iter().flatten().map(|row| row.line).collect()
        };
        assert_eq!(lines(0), [Some(1), Some(9)]);
        assert_eq!(lines(1), [Some(4)]);
    }

    #[test]
    fn canvas_groups_follow_notes_and_dedup_card_lines() {
        use crate::panes::CanvasBacklink;

        let links = [link("a.md", 1)];
        let canvases = [
            CanvasBacklink {
                source: "Board.canvas".to_owned(),
                title: "Board.canvas".to_owned(),
                snippet: None,
                link_text: "target.md".to_owned(),
            },
            CanvasBacklink {
                source: "Board.canvas".to_owned(),
                title: "Board.canvas".to_owned(),
                snippet: Some("See [[target]]".to_owned()),
                link_text: "target".to_owned(),
            },
            CanvasBacklink {
                source: "Board.canvas".to_owned(),
                title: "Board.canvas".to_owned(),
                snippet: Some("See [[target]]".to_owned()),
                link_text: "target".to_owned(),
            },
        ];
        let groups = BacklinkGroups::new_with_canvases(
            &links,
            &MentionSection::default(),
            &canvases,
            |link| link.source_path.title().to_owned(),
            |link| link.snippet.clone(),
        );
        assert_eq!(linked_titles(&groups), ["a", "Board.canvas"]);
        let canvas = groups.linked.get(1).expect("canvas group");
        assert_eq!(canvas.snippets.len(), 1);
        assert_eq!(canvas.snippets[0].text, "See [[target]]");
        assert_eq!(canvas.snippets[0].line, None);
    }

    #[test]
    fn a_mention_can_be_linked_unless_its_word_is_empty() {
        let link_of = |word| {
            let groups = groups(&[], &mention("m.md", "target here", word));
            let snippets = groups.unlinked.into_iter().flat_map(|group| group.snippets);
            snippets.map(|row| row.mention).next().flatten()
        };
        let link = link_of(6).expect("a link");
        assert_eq!(link.mentioned, "target");
        assert_eq!(link.source_range, 7..13);
        assert_eq!(link_of(0), None);
    }

    #[test]
    fn the_filter_looks_at_titles_paths_and_excerpts() {
        let links = [link("a.md", 1), link("folder/b.md", 2), link("c.md", 33)];
        for (query, expected) in [
            ("  ", vec!["a", "b", "c"]),
            ("FOLDER", vec!["b"]),
            ("line 33", vec!["c"]),
            ("nothing", vec![]),
        ] {
            let mut groups = groups(&links, &mention("m.md", "target here", 6));
            groups.filter(query, |note| {
                links
                    .iter()
                    .map(|link| link.source_path.as_str())
                    .find(|path| *path == note.as_str())
            });
            assert_eq!(linked_titles(&groups), expected, "{query}");
        }
    }

    #[test]
    fn sorting_uses_the_name_for_equal_times() {
        let links = [link("a10.md", 1), link("a2.md", 1), link("b.md", 1)];
        let times = |_: &[NoteId]| {
            NoteTimes::from([
                (id("a10.md"), (5, 1)),
                (id("a2.md"), (5, 2)),
                (id("b.md"), (9, 3)),
            ])
        };
        for (order, expected) in [
            (FileSortOrder::NameAsc, ["a2", "a10", "b"]),
            (FileSortOrder::NameDesc, ["b", "a10", "a2"]),
            (FileSortOrder::ModifiedNewest, ["b", "a2", "a10"]),
            (FileSortOrder::ModifiedOldest, ["a2", "a10", "b"]),
            (FileSortOrder::CreatedNewest, ["b", "a2", "a10"]),
            (FileSortOrder::CreatedOldest, ["a10", "a2", "b"]),
        ] {
            let mut groups = groups(&links, &MentionSection::default());
            groups.sort(order, times);
            assert_eq!(linked_titles(&groups), expected, "{order:?}");
        }
    }

    #[test]
    fn names_are_sorted_without_reading_times() {
        let mut groups = groups(&[link("a.md", 1)], &MentionSection::default());
        let asked = std::cell::Cell::new(0);
        groups.sort(FileSortOrder::NameAsc, |_| {
            asked.set(asked.get() + 1);
            NoteTimes::new()
        });
        assert_eq!(asked.get(), 0);
    }

    #[test]
    fn a_folded_section_keeps_only_its_header() {
        let groups = groups(&[link("a.md", 1)], &mention("m.md", "target here", 6));
        let kinds = |rows: &[BacklinkListRow]| -> String {
            let kind = |row: &BacklinkListRow| match row {
                BacklinkListRow::Group(_) => 'g',
                BacklinkListRow::Note { .. } => 'n',
                BacklinkListRow::Snippet(SnippetRow { .. }) => 's',
            };
            rows.iter().map(kind).collect()
        };
        let folded = BTreeSet::from([NotePaneGroup::Linked]);
        assert_eq!(kinds(&groups.clone().into_rows(&BTreeSet::new())), "gnsgns");
        assert_eq!(kinds(&groups.into_rows(&folded)), "ggns");
    }

    #[test]
    fn scrolling_counts_placeholders_and_spacers() {
        // Header, "None", spacer, header, note, snippet, spacer.
        let rows = groups(&[], &mention("m.md", "target here", 6)).into_rows(&BTreeSet::new());
        let open = |index| scroll_child_index(&rows, &BTreeSet::new(), index);
        assert_eq!([open(0), open(1), open(3)], [Some(0), Some(3), Some(5)]);
        assert_eq!(open(4), None);
        // A folded section has no placeholder.
        let folded = BTreeSet::from([NotePaneGroup::Linked]);
        assert_eq!(scroll_child_index(&rows, &folded, 1), Some(2));
    }
}
