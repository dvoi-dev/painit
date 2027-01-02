use super::{
    FullTextQuery, MAX_SNIPPET_LINES, SearchDocument, SearchField, SearchIndex, SwitcherCandidate,
    SwitcherKind, explain_search, fuzzy_match, fuzzy_match_path, match_lines, parse_search,
    rank_switcher, search_query_error, simple_search, switcher_create_target,
};
use crate::index::CaseSensitivity;
use crate::note::NoteId;

fn score(query: &str, candidate: &str) -> f64 {
    fuzzy_match(query, candidate)
        .map(|matched| matched.score)
        .unwrap_or(f64::NEG_INFINITY)
}

fn note_id(path: &str) -> NoteId {
    NoteId::new(path).expect("test note id should be valid")
}

fn document(path: &str, title: &str, content: &str) -> SearchDocument {
    SearchDocument::new(note_id(path), title, path, content)
}

#[test]
fn fuzzy_characters_must_appear_in_order() {
    assert!(fuzzy_match("abc", "a b c").is_some());
    assert!(fuzzy_match("abc", "cba").is_none());
    assert!(fuzzy_match("abcd", "abc").is_none());
    assert_eq!(fuzzy_match("", "anything").expect("empty query").score, 0.0);
}

#[test]
fn fuzzy_word_starts_and_consecutive_runs_rank_higher() {
    assert!(score("fsn", "File System Notes") > score("fsn", "offsetting now"));
    assert!(score("dev", "Development") > score("dev", "my device"));
    assert!(score("note", "Note") > score("note", "Notebook"));
    assert!(score("mc", "MetadataCache") > score("mc", "machine"));
    assert!(score("plan", "Projects/Plan.md") > score("plan", "Explanation.md"));
}

#[test]
fn fuzzy_ranges_cover_matched_characters() {
    let matched = fuzzy_match("dvl", "Development").expect("a match");
    let shown: Vec<&str> = matched
        .ranges
        .iter()
        .map(|range| &"Development"[range.clone()])
        .collect();
    assert_eq!(shown, vec!["D", "v", "l"]);
    let matched = fuzzy_match("dev", "Development").expect("a match");
    assert_eq!(matched.ranges, vec![0..3]);
}

#[test]
fn a_path_match_reaches_the_extension_and_lights_the_label() {
    let rows = [
        ("Other/Folder/Note.md", "Other/Folder/Note"),
        ("Folder Note md.md", "Folder Note md"),
        ("Note.md", "Note"),
        ("Folder/Sub/Note.md", "Folder/Sub/Note"),
        ("Folder/Notebook.md", "Folder/Notebook"),
        ("Folder/Note.md", "Folder/Note"),
        ("Folder/Note.png", "Folder/Note.png"),
    ];
    let first = |query: &str| -> (&str, Vec<&str>) {
        let mut best: Option<(f64, &str, Vec<std::ops::Range<usize>>)> = None;
        for (path, label) in rows {
            if let Some(matched) = fuzzy_match_path(query, path, label) {
                if best
                    .as_ref()
                    .is_none_or(|current| matched.score > current.0)
                {
                    best = Some((matched.score, label, matched.ranges));
                }
            }
        }
        let (_, label, ranges) = best.expect("a row");
        (
            label,
            ranges.into_iter().map(|range| &label[range]).collect(),
        )
    };
    assert_eq!(
        first("Folder/Note.md"),
        ("Folder/Note", vec!["Folder/Note"])
    );
    assert_eq!(
        first("folder/note.md"),
        ("Folder/Note", vec!["Folder/Note"])
    );
    assert_eq!(
        first("FOLDER/NOTE.MD"),
        ("Folder/Note", vec!["Folder/Note"])
    );
    assert_eq!(first("Note.md"), ("Note", vec!["Note"]));
    assert_eq!(first("Folder/Note"), ("Folder/Note", vec!["Folder/Note"]));
    assert_eq!(first("Folder/Note.png").0, "Folder/Note.png");
    assert_eq!(first("Folder/Notebook.md").0, "Folder/Notebook");

    let matched = fuzzy_match_path("Note.md", "Folder Note md.md", "Folder Note md")
        .expect("the extension is matched");
    let lit: Vec<&str> = matched
        .ranges
        .iter()
        .map(|range| &"Folder Note md"[range.clone()])
        .collect();
    assert_eq!(lit, ["Note"]);

    assert!(fuzzy_match_path("Folder/Note.pdf", "Folder/Note.md", "Folder/Note").is_none());
    assert!(fuzzy_match_path("al", "x.md", "Alias").is_some());
    assert!(fuzzy_match("Folder/Note.md", "Folder/Note").is_none());
}

#[test]
fn simple_search_needs_every_token() {
    assert_eq!(
        simple_search("sys fi", "File System"),
        Some(vec![0..2, 5..8])
    );
    assert_eq!(simple_search("zzz", "File System"), None);
    assert_eq!(simple_search("ß", "Straße"), Some(vec![4..6]));
    assert_eq!(simple_search("", "x"), Some(Vec::new()));

    let city = "İstanbul";
    let hit = simple_search("stan", city).expect("a match");
    assert_eq!(&city[hit[0].clone()], "stan");
    let dot = simple_search("\u{307}", city).expect("a match");
    assert_eq!(&city[dot[0].clone()], "İ");
}

#[test]
fn switcher_recent_files_come_first_and_excluded_files_are_left_out() {
    let candidates = vec![
        SwitcherCandidate::file("Archive/Old.md").mark_downranked(),
        SwitcherCandidate::file("Archive/Older.md").mark_downranked(),
        SwitcherCandidate::file("Old twin.md"),
        SwitcherCandidate::file("Other/Archive/Nested.md"),
        SwitcherCandidate::file("Keep.md"),
    ];
    let paths = |items: Vec<super::SwitcherItem>| -> Vec<String> {
        items.into_iter().map(|item| item.path).collect()
    };
    assert_eq!(
        paths(rank_switcher(&candidates, &[], "old", 10)),
        ["Old twin.md", "Archive/Old.md", "Archive/Older.md"]
    );
    let all = paths(rank_switcher(&candidates, &[], "o", 10));
    assert_eq!(
        &all[all.len().saturating_sub(2)..],
        ["Archive/Old.md", "Archive/Older.md"]
    );
    let recent = vec!["Archive/Old.md".to_owned(), "Keep.md".to_owned()];
    assert_eq!(
        paths(rank_switcher(&candidates, &recent, "", 10)),
        ["Keep.md"]
    );
}

#[test]
fn switcher_prefers_labels_and_penalizes_aliases_and_unresolved_targets() {
    let candidates = vec![
        SwitcherCandidate::new("One.md", "Project Plan", SwitcherKind::File),
        SwitcherCandidate::alias("One.md", "Project Plan alias"),
        SwitcherCandidate::unresolved("Project Plan missing"),
    ];
    let items = rank_switcher(&candidates, &[], "project plan", 10);
    assert_eq!(items[0].kind, SwitcherKind::File);
    assert_eq!(items[1].kind, SwitcherKind::Alias);
    assert_eq!(items[2].kind, SwitcherKind::Unresolved);
}

#[test]
fn switcher_file_labels_strip_one_markdown_extension_ignoring_case() {
    let label = |path: &str| SwitcherCandidate::file(path).label;
    assert_eq!(label("Sub/Note.md"), "Note");
    assert_eq!(label("Sub/Note.MD"), "Note");
    assert_eq!(label("Sub/Note.Md"), "Note");
    assert_eq!(label("Sub/Note.md.md"), "Note.md");
    assert_eq!(label("Sub/pic.png"), "pic.png");
}

#[test]
fn shift_enter_target_is_trimmed_and_never_empty() {
    assert_eq!(
        switcher_create_target("  Gate D1 Scoria ").as_deref(),
        Some("Gate D1 Scoria")
    );
    assert_eq!(switcher_create_target(""), None);
    assert_eq!(switcher_create_target("   "), None);
}

#[test]
fn full_text_search_ranks_title_matches_above_content() {
    let mut index = SearchIndex::new();
    index.upsert(document("alpha.md", "Alpha", "Body mentions beta once."));
    index.upsert(document("beta.md", "Beta", "Nothing about the query here."));

    let results = index.search(&FullTextQuery::new("beta"));
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].title, "Beta");
    assert_eq!(results[0].matched_field, SearchField::Title);
    assert_eq!(results[1].matched_field, SearchField::Content);
    assert_eq!(results[1].lines[0].line, 1);
    assert_eq!(results[1].lines[0].snippet, "Body mentions beta once.");
}

#[test]
fn full_text_search_requires_every_term_and_honors_exclusions() {
    let mut index = SearchIndex::new();
    index.upsert(document("one.md", "One", "alpha beta"));
    index.upsert(document("two.md", "Two", "alpha gamma"));
    index.upsert(document("three.md", "Three", "beta gamma"));

    let hits = index.search(&FullTextQuery::new("alpha beta"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("one.md"));

    let hits = index.search(&FullTextQuery::new("alpha -gamma"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("one.md"));
}

#[test]
fn full_text_search_supports_phrases_and_scopes() {
    let mut index = SearchIndex::new();
    index.upsert(document(
        "projects/plan.md",
        "Release Plan",
        "The exact phrase appears here.",
    ));
    index.upsert(document(
        "daily/note.md",
        "Daily Note",
        "A phrase exact elsewhere.",
    ));

    let hits = index.search(&FullTextQuery::new("\"exact phrase\""));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("projects/plan.md"));

    let hits = index.search(&FullTextQuery::new("path:daily"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("daily/note.md"));

    let hits = index.search(&FullTextQuery::new("file:release"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("projects/plan.md"));
}

#[test]
fn full_text_search_filters_by_tag_and_normalizes_it() {
    let mut index = SearchIndex::new();
    index.upsert(document("tagged.md", "Tagged", "Body").with_tags(["Projects/Alpha".to_owned()]));
    index.upsert(document("plain.md", "Plain", "Body"));

    let hits = index.search(&FullTextQuery::new("").with_tag("#projects"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("tagged.md"));
    assert_eq!(hits[0].matched_field, SearchField::Tag);

    let hits = index.search(&FullTextQuery::new("tag:projects/alpha"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("tagged.md"));

    let hits = index.search(&FullTextQuery::new("-tag:projects/alpha"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("plain.md"));
}

#[test]
fn full_text_search_respects_case_sensitivity() {
    let mut index = SearchIndex::new();
    index.upsert(document("case.md", "Case", "Needle and needle"));

    let insensitive = index.search(&FullTextQuery::new("NEEDLE"));
    assert_eq!(insensitive.len(), 1);

    let sensitive = index
        .search(&FullTextQuery::new("NEEDLE").with_case_sensitivity(CaseSensitivity::Sensitive));
    assert_eq!(sensitive.len(), 0);

    let sensitive = index
        .search(&FullTextQuery::new("Needle").with_case_sensitivity(CaseSensitivity::Sensitive));
    assert_eq!(sensitive.len(), 1);
}

#[test]
fn full_text_search_keeps_snippet_lines_bounded() {
    let mut index = SearchIndex::new();
    let content = (0..10)
        .map(|index| format!("line {index} needle"))
        .collect::<Vec<_>>()
        .join("\n");
    index.upsert(document("many.md", "Many", &content));

    let hits = index.search(&FullTextQuery::new("needle"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].lines.len(), MAX_SNIPPET_LINES);
    assert_eq!(hits[0].content_ranges.len(), 10);
}

#[test]
fn index_upsert_replaces_and_remove_returns_the_document() {
    let mut index = SearchIndex::new();
    let first = document("note.md", "First", "old");
    index.upsert(first.clone());
    assert_eq!(index.len(), 1);
    assert_eq!(index.get(&first.id), Some(&first));

    let replacement = document("note.md", "Second", "new");
    let previous = index
        .upsert(replacement.clone())
        .expect("previous document");
    assert_eq!(previous.title, "First");
    assert_eq!(index.get(&first.id).expect("document").title, "Second");

    assert_eq!(index.remove(&first.id), Some(replacement));
    assert!(index.is_empty());
}

#[test]
fn snippets_window_around_hits_on_character_boundaries() {
    let text = "alpha beta\ngamma delta epsilon\nzeta";
    let delta = text.find("delta").expect("needle in text");
    let zeta = text.find("zeta").expect("needle in text");
    let lines = match_lines(
        text,
        &[delta..delta + 5, delta + 6..delta + 7, zeta..zeta + 4],
    );
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].line, 2);
    assert_eq!(lines[0].offset, 11);
    assert_eq!(lines[0].snippet, "gamma delta epsilon");
    assert_eq!(lines[0].ranges, vec![6..11, 12..13]);
    assert_eq!(lines[1].line, 3);
    assert_eq!(lines[1].snippet, "zeta");

    let long = format!("{} needle {}", "x".repeat(100), "y".repeat(300));
    let needle = long.find("needle").expect("needle in text");
    let lines = match_lines(&long, &[needle..needle + 6]);
    assert!(lines[0].snippet.starts_with('\u{2026}'));
    assert_eq!(&lines[0].snippet[lines[0].ranges[0].clone()], "needle");
    assert!(lines[0].snippet.len() < 200);
}

#[test]
fn snippets_never_split_multibyte_spaces_or_characters() {
    for space in ['\u{a0}', '\u{2009}', '\u{3000}'] {
        let text = format!("{}{space}needle tail", "a".repeat(45));
        let needle = text.find("needle").expect("needle in text");
        let lines = match_lines(&text, &[needle..needle + 6]);
        assert_eq!(&lines[0].snippet[lines[0].ranges[0].clone()], "needle");
    }

    let text = format!("{}needle{}", "\u{65e5}".repeat(100), "\u{672c}".repeat(300));
    let needle = text.find("needle").expect("needle in text");
    let lines = match_lines(&text, &[needle..needle + 6]);
    assert_eq!(&lines[0].snippet[lines[0].ranges[0].clone()], "needle");
}

fn frontmatter_document(path: &str, title: &str, content: &str) -> SearchDocument {
    let yaml = content
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map(|(yaml, _)| yaml)
        .unwrap_or("");
    let frontmatter = crate::frontmatter::parse_yaml(yaml).unwrap_or_default();
    document(path, title, content).with_frontmatter(frontmatter)
}

#[test]
fn boolean_or_parentheses_and_precedence() {
    let mut index = SearchIndex::new();
    index.upsert(document("a.md", "Alpha", "apple apple"));
    index.upsert(document("b.md", "Beta", "banana"));
    index.upsert(document("c.md", "Gamma", "cherry"));

    let ids = |query: &str| -> Vec<String> {
        index
            .search(&FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    assert_eq!(ids("apple OR cherry").len(), 2);
    assert_eq!(ids("apple OR banana cherry").len(), 1);
    assert_eq!(ids("(apple OR banana) cherry").len(), 0);
    assert_eq!(ids("apple banana OR cherry").len(), 1);
    assert!(
        parse_search("a b OR c")
            .explain()
            .starts_with("Match any of\n  Match all of\n")
    );
    assert!(parse_search("   ").is_empty());
    assert!(!parse_search("foo OR").is_empty());
}

#[test]
fn regex_flags_and_case_operators() {
    let mut index = SearchIndex::new();
    index.upsert(document("a.md", "Alpha", "2026-12-21\nMiXeD Case"));
    index.upsert(document("b.md", "Beta", "plain"));

    let hits = index.search(&FullTextQuery::new(r"/\d{4}-\d{2}-\d{2}/"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note_id("a.md"));
    assert_eq!(
        hits[0].lines[0].ranges.len(),
        1,
        "the regex match is highlighted"
    );
    assert_eq!(
        index.search(&FullTextQuery::new(r"/\d{4}-\d{2}/i")).len(),
        1
    );
    assert_eq!(
        index.search(&FullTextQuery::new("match-case:mixed")).len(),
        0
    );
    assert_eq!(
        index.search(&FullTextQuery::new("match-case:MiXeD")).len(),
        1
    );
    assert_eq!(
        index.search(&FullTextQuery::new("ignore-case:MIXED")).len(),
        1
    );
    assert!(search_query_error("/(/").is_some());
    assert!(search_query_error("plain").is_none());
}

#[test]
fn scoped_operators_match_lines_blocks_sections_and_tasks() {
    let content =
        "# One\nquick fox\n- [ ] buy milk\n- [x] call Bob\n\n## Two\nquick again\nfox apart\n";
    let mut index = SearchIndex::new();
    index.upsert(document("note.md", "Note", content));
    let matches = |query: &str| index.search(&FullTextQuery::new(query)).len();

    assert_eq!(matches("line:(quick fox)"), 1);
    assert_eq!(matches("line:(quick apart)"), 0);
    assert_eq!(matches("block:(quick apart)"), 1);
    assert_eq!(matches("section:(milk quick)"), 1);
    assert_eq!(matches("section:(milk again)"), 0);
    assert_eq!(matches("task:milk"), 1);
    assert_eq!(matches("task-done:milk"), 0);
    assert_eq!(matches("task-done:bob"), 1);
    assert_eq!(matches("task-todo:bob"), 0);
    assert_eq!(matches("-line:(quick fox)"), 0);
}

#[test]
fn inline_triple_backticks_do_not_open_a_fence() {
    let mut index = SearchIndex::new();
    index.upsert(document(
        "note.md",
        "Note",
        "```foo``` is a command\n- [ ] buy milk\n",
    ));
    assert_eq!(index.search(&FullTextQuery::new("task-todo:milk")).len(), 1);
}

#[test]
fn a_shorter_fence_inside_a_longer_fence_stays_code() {
    let mut index = SearchIndex::new();
    index.upsert(document(
        "note.md",
        "Note",
        "````md\n```\n- [ ] example\n```\n````\n- [ ] real\n",
    ));
    let matches = |query: &str| index.search(&FullTextQuery::new(query)).len();
    assert_eq!(matches("task-todo:example"), 0);
    assert_eq!(matches("task-todo:real"), 1);
}

#[test]
fn property_queries_compare_booleans_empties_and_numbers() {
    let content = "---\nstatus: Done\nrating: 7\nwhen: 2026-10-16\nlist: [a, b]\nempty:\ndone: true\n---\n# Heading\nbody\n";
    let mut index = SearchIndex::new();
    index.upsert(frontmatter_document("note.md", "Note", content));
    index.upsert(document("plain.md", "Plain", "no frontmatter"));
    let hits = |query: &str| index.search(&FullTextQuery::new(query));

    assert_eq!(hits("[status]").len(), 1);
    assert_eq!(hits("[\"Status\"]").len(), 1);
    assert_eq!(hits("[missing]").len(), 0);
    assert_eq!(hits("[status:done]").len(), 1);
    assert_eq!(hits("[status:don]").len(), 1);
    assert_eq!(hits("[list:b]").len(), 1);
    assert_eq!(hits("[empty:null]").len(), 1);
    assert_eq!(hits("[status:null]").len(), 0);
    assert_eq!(hits("[rating:>5]").len(), 1);
    assert_eq!(hits("[rating:<5]").len(), 0);
    assert_eq!(hits("[when:>2026-01-01]").len(), 1);
    assert_eq!(hits("[done:true]").len(), 1);
    assert_eq!(hits("[done:false]").len(), 0);
    assert_eq!(hits("[rating:true]").len(), 0);
    let hit = hits("[status]").into_iter().next().expect("property hit");
    assert_eq!(hit.matched_field, SearchField::Property);
    assert!(hit.lines[0].snippet.contains("status"));
}

#[test]
fn a_single_quoted_property_key_is_highlighted_without_its_quotes() {
    let content = "---\n'status': done\n---\nbody\n";
    let mut index = SearchIndex::new();
    index.upsert(frontmatter_document("quoted.md", "Quoted", content));
    let hits = index.search(&FullTextQuery::new("[status]"));
    assert_eq!(hits.len(), 1);
    let shown: Vec<&str> = hits[0]
        .content_ranges
        .iter()
        .map(|range| &content[range.clone()])
        .collect();
    assert_eq!(shown, ["status"]);
}

#[test]
fn tag_search_includes_child_tags_and_explains() {
    let mut index = SearchIndex::new();
    index.upsert(
        document("tagged.md", "Tagged", "See #project/scoria here")
            .with_tags(["project/scoria".to_owned()]),
    );
    let hits = index.search(&FullTextQuery::new("tag:#project"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].matched_field, SearchField::Tag);
    assert_eq!(hits[0].lines[0].snippet, "See #project/scoria here");

    let tree = explain_search(r#"-file:draft (tag:#work OR "exact one") match-case:Case"#);
    assert!(tree.contains("Excluding"));
    assert!(tree.contains("Match any of"));
    assert!(tree.contains("Match tag"));
    assert!(tree.contains("Matches text: \"Case\""));
}

#[test]
fn tag_highlights_cover_emoji_tags() {
    let mut index = SearchIndex::new();
    index.upsert(document("emoji.md", "Emoji", "See #🔥 here").with_tags(["🔥".to_owned()]));
    let hits = index.search(&FullTextQuery::new("tag:🔥"));
    assert_eq!(hits.len(), 1);
    let text = "See #🔥 here";
    let shown: Vec<&str> = hits[0]
        .content_ranges
        .iter()
        .map(|range| &text[range.clone()])
        .collect();
    assert_eq!(shown, ["#🔥"]);
}

#[test]
fn frontmatter_tag_highlights_ignore_case() {
    let content = "---\ntags:\n  - Project/Alpha\n---\nBody\n";
    let mut index = SearchIndex::new();
    index.upsert(
        frontmatter_document("tagged.md", "Tagged", content)
            .with_tags(["Project/Alpha".to_owned()]),
    );
    let hits = index.search(&FullTextQuery::new("tag:#project"));
    assert_eq!(hits.len(), 1);
    let shown: Vec<&str> = hits[0]
        .content_ranges
        .iter()
        .map(|range| &content[range.clone()])
        .collect();
    assert_eq!(shown, ["Project/Alpha"]);
}

#[test]
fn canvas_text_cards_are_searched_card_by_card() {
    let mut index = SearchIndex::new();
    index.upsert(
        SearchDocument::new(note_id("Board.canvas"), "Board.canvas", "Board.canvas", "")
            .with_cards([
                "needle first\nsecond line".to_owned(),
                "needle two".to_owned(),
                "## Heading needle\n#cardtag".to_owned(),
            ]),
    );
    index.upsert(
        SearchDocument::new(
            note_id("Needle board.canvas"),
            "Needle board.canvas",
            "Needle board.canvas",
            "",
        )
        .with_cards(["nothing here".to_owned()]),
    );
    index.upsert(
        SearchDocument::new(note_id("Empty.canvas"), "Empty.canvas", "Empty.canvas", "")
            .with_canvas(),
    );

    let ids = |query: &str| -> Vec<String> {
        index
            .search(&FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    let hits = index.search(&FullTextQuery::new("needle"));
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter()
            .any(|hit| hit.id.as_str() == "Needle board.canvas")
    );
    let board = hits
        .iter()
        .find(|hit| hit.id.as_str() == "Board.canvas")
        .expect("board result");
    assert_eq!(board.lines.len(), MAX_SNIPPET_LINES);
    assert!(ids("section:(heading needle)").contains(&"Board.canvas".to_owned()));
    assert!(ids("tag:#cardtag").contains(&"Board.canvas".to_owned()));
    assert_eq!(ids("needle two"), vec!["Board.canvas".to_owned()]);
    assert_eq!(ids("nothing -needle"), Vec::<String>::new());
    assert_eq!(
        ids("nothing -absent"),
        vec!["Needle board.canvas".to_owned()]
    );
    assert!(ids("file:board two").contains(&"Board.canvas".to_owned()));
    assert!(ids("-needle").contains(&"Empty.canvas".to_owned()));
}

#[test]
fn full_text_search_folder_scope_includes_subfolders_and_excludes_others() {
    let mut index = SearchIndex::new();
    index.upsert(document("projects/a.md", "A", "needle"));
    index.upsert(document("projects/sub/b.md", "B", "needle"));
    index.upsert(document("projects-other/c.md", "C", "needle"));
    index.upsert(document("other/d.md", "D", "needle"));

    let ids = |query: FullTextQuery| -> Vec<String> {
        index
            .search(&query)
            .into_iter()
            .map(|hit| hit.path)
            .collect()
    };
    let mut scoped = ids(FullTextQuery::new("needle").with_folder("projects"));
    scoped.sort();
    assert_eq!(scoped, vec!["projects/a.md", "projects/sub/b.md"]);
    let mut scoped_case = ids(FullTextQuery::new("needle").with_folder("Projects/"));
    scoped_case.sort();
    assert_eq!(scoped_case, vec!["projects/a.md", "projects/sub/b.md"]);
    let unscoped = ids(FullTextQuery::new("needle"));
    assert_eq!(unscoped.len(), 4);
}

#[test]
fn match_lines_carry_one_line_of_context_each_side() {
    let text = "before line\nmatching line\nafter line\n\ntail";
    let match_at = text.find("matching").expect("needle");
    let lines = match_lines(text, &[match_at..match_at + 8]);
    assert_eq!(lines[0].before.as_deref(), Some("before line"));
    assert_eq!(lines[0].after.as_deref(), Some("after line"));

    let tail_at = text.find("tail").expect("tail");
    let lines = match_lines(text, &[tail_at..tail_at + 4]);
    assert_eq!(lines[0].before, None);
    assert_eq!(lines[0].after, None);
}

#[test]
fn deeply_nested_queries_parse_without_overflowing_the_stack() {
    for unit in ["(", "-", "file:", "-(", "[a:"] {
        let parsed = parse_search(&unit.repeat(100_000));
        let _ = parsed.is_empty();
    }
    assert!(!parse_search("((((needle))))").is_empty());
}

#[test]
fn a_negation_vetoes_a_canvas_whose_cards_hold_the_term() {
    let mut index = SearchIndex::new();
    index.upsert(
        SearchDocument::new(note_id("Board.canvas"), "Board", "Board.canvas", "").with_cards([
            "plain card".to_owned(),
            "secret plan draft #cardtag".to_owned(),
        ]),
    );
    index.upsert(
        SearchDocument::new(note_id("roadmap.canvas"), "roadmap", "roadmap.canvas", "")
            .with_cards(["a draft".to_owned()]),
    );
    let ids = |query: &str| index.search(&FullTextQuery::new(query)).len();
    assert_eq!(ids("-secret"), 1);
    assert_eq!(ids("roadmap -draft"), 0);
    assert_eq!(ids("plain -secret"), 0);
    assert_eq!(ids("-tag:#cardtag roadmap"), 1);
    assert_eq!(ids("-line:(secret plan)"), 1);
    assert_eq!(ids("-absent"), 2);
    assert_eq!(ids("plain -absent"), 1);
}

#[test]
fn a_frontmatter_tag_highlight_covers_the_tag() {
    for text in [
        "---\ntags: [project]\n---\n",
        "\u{feff}---\r\ntags:\r\n  - project\r\n---\r\n",
    ] {
        let mut index = SearchIndex::new();
        index.upsert(
            SearchDocument::new(note_id("a.md"), "a", "a.md", text)
                .with_tags(["project".to_owned()]),
        );
        let hits = index.search(&FullTextQuery::new("tag:project"));
        let shown: Vec<&str> = hits[0]
            .content_ranges
            .iter()
            .map(|range| &text[range.clone()])
            .collect();
        assert_eq!(shown, ["project"]);
    }
}
