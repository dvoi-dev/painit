//! Scale tests for a generated 5,000-note vault.
//!
//! `vault_5000_notes_index_consistently` runs with the normal test suite and
//! checks that indexing, search, backlinks, and the index cache stay correct
//! at roadmap scale.
//!
//! `vault_5000_notes_meet_time_budgets` is ignored by default because wall-clock
//! timings are only meaningful in an optimized build. Run it with:
//!
//! ```sh
//! cargo test -p painit-core --release --test vault_5000 -- --ignored --nocapture
//! ```
//!
//! On Linux it also checks the process's peak resident set size (`VmHWM`)
//! against [`PEAK_RSS_BUDGET_BYTES`]. CI runs it in the `Rust Checks`
//! job.

#![allow(
    clippy::expect_used,
    clippy::format_push_string,
    clippy::indexing_slicing,
    reason = "test code: panicking on generated fixtures is the intended failure mode"
)]

use std::time::{Duration, Instant};

use painit_core::{
    CachedNote, Document, FileFingerprint, FullTextQuery, IndexCacheSnapshot, Note, NoteContent,
    NoteId, NotePath, SearchDocument, SearchIndex, SearchQuery, VaultIndex, decode_snapshot,
    encode_snapshot,
};
use rustc_hash::FxHashMap;

const NOTE_COUNT: usize = 5_000;
const FOLDERS: usize = 50;
const LINKS_PER_NOTE: usize = 5;
const TOPICS: [&str; 8] = [
    "rust", "linux", "garden", "music", "travel", "reading", "cooking", "work",
];

/// One generated note: its parsed form plus the raw source.
struct Generated {
    note: Note,
    document: Document,
}

fn note_name(index: usize) -> String {
    format!("note-{index:04}")
}

fn note_path(index: usize) -> String {
    format!("folder-{:02}/{}.md", index % FOLDERS, note_name(index))
}

/// Builds deterministic Markdown with frontmatter, headings, tags, wikilinks
/// (including one unresolved link), and a few paragraphs of filler text.
fn note_source(index: usize) -> String {
    let topic = TOPICS[index % TOPICS.len()];
    let mut source = format!(
        "---\ntags: [{topic}, generated]\naliases: [alias-{index:04}]\n---\n\
         # {name}\n\nIntro for {name} about {topic}. Unique token uniq{index:04}x.\n\n",
        name = note_name(index),
    );
    for section in 0..4 {
        source.push_str(&format!("## Section {section}\n\n"));
        for line in 0..5 {
            source.push_str(&format!(
                "Line {line} of section {section} in {name} covers shared vault text and #{topic}.\n",
                name = note_name(index),
            ));
        }
        source.push('\n');
    }
    source.push_str("## Links\n\n");
    // Every other note links to the hub once; other targets never hit the hub.
    if index != 0 {
        source.push_str("- [[note-0000]] is the hub\n");
    }
    for link in 1..LINKS_PER_NOTE {
        let target = 1 + (index * 7 + link * 13) % (NOTE_COUNT - 1);
        source.push_str(&format!(
            "- see [[{}#Section {}]]\n",
            note_name(target),
            link % 4
        ));
    }
    source.push_str(&format!("- missing [[ghost-{index:04}]]\n"));
    source
}

fn generate_vault() -> Vec<Generated> {
    (0..NOTE_COUNT)
        .map(|index| {
            let path = NotePath::parse(&note_path(index)).expect("generated path should parse");
            let source = note_source(index);
            let document = Document::parse(&source, path.title());
            let note = Note::new(path, NoteContent::new(source));
            Generated { note, document }
        })
        .collect()
}

fn build_incremental(vault: &[Generated]) -> VaultIndex {
    let mut index = VaultIndex::new();
    for generated in vault {
        index
            .upsert_note(&generated.note, &generated.document)
            .expect("generated note should index");
    }
    index
}

fn cached_notes(index: &VaultIndex) -> Vec<CachedNote> {
    index
        .notes()
        .map(|note| {
            note.to_cached(FileFingerprint {
                len: 0,
                modified_secs: Some(0),
                modified_nanos: Some(0),
            })
        })
        .collect()
}

fn build_bulk(vault: &[Generated], cached: Vec<CachedNote>) -> VaultIndex {
    let contents: FxHashMap<NotePath, NoteContent> = vault
        .iter()
        .map(|generated| {
            (
                generated.note.path().clone(),
                generated.note.content().clone(),
            )
        })
        .collect();
    VaultIndex::from_cached_with_contents(cached, &[], contents)
        .expect("cached vault should rebuild")
}

fn search_index(vault: &[Generated]) -> SearchIndex {
    let mut search = SearchIndex::new();
    for generated in vault {
        let path = generated.note.path();
        let tags = generated.document.tags.iter().map(|tag| tag.name.clone());
        search.upsert(
            SearchDocument::new(
                generated.note.id().clone(),
                generated.document.title.clone(),
                path.as_str(),
                generated.note.content().as_str(),
            )
            .with_tags(tags),
        );
    }
    search
}

fn hub_id(vault: &[Generated]) -> NoteId {
    vault[0].note.id().clone()
}

#[test]
fn vault_5000_notes_index_consistently() {
    let vault = generate_vault();
    let index = build_incremental(&vault);
    assert_eq!(index.len(), NOTE_COUNT);

    let hub = hub_id(&vault);
    assert_eq!(
        index.backlink_count(&hub).expect("hub is indexed"),
        NOTE_COUNT - 1
    );
    let backlinks = index.backlinks(&hub).expect("hub is indexed");
    assert_eq!(backlinks.len(), NOTE_COUNT - 1);

    let ghost = index
        .unresolved_links(vault[42].note.id())
        .expect("note is indexed");
    assert_eq!(ghost.len(), 1);

    let topic_count = index.notes_with_tag("rust").len();
    assert_eq!(topic_count, NOTE_COUNT / TOPICS.len());
    assert_eq!(index.notes_with_tag("generated").len(), NOTE_COUNT);

    let unique = index.search(&SearchQuery::new("uniq4321x"));
    assert_eq!(unique.len(), 1);
    assert_eq!(&unique[0].note, vault[4321].note.id());

    let full_text = search_index(&vault);
    assert_eq!(full_text.len(), NOTE_COUNT);
    let hits = full_text.search(&FullTextQuery::new("uniq0777x"));
    assert_eq!(hits.len(), 1);
    assert_eq!(&hits[0].id, vault[777].note.id());
    let tagged = full_text.search(&FullTextQuery::new("shared vault").with_tag("music"));
    assert_eq!(tagged.len(), NOTE_COUNT / TOPICS.len());

    let snapshot = IndexCacheSnapshot::new(cached_notes(&index));
    let bytes = encode_snapshot(&snapshot).expect("snapshot should encode");
    let decoded = decode_snapshot(&bytes).expect("snapshot should decode");
    assert_eq!(decoded.notes.len(), NOTE_COUNT);
    let rebuilt = build_bulk(&vault, decoded.notes);
    assert_eq!(rebuilt.summaries(), index.summaries());
}

/// Generous release-build budgets for a 5,000-note vault. They catch
/// order-of-magnitude regressions, not small slowdowns. Incremental indexing
/// measures about 0.25 s on GitHub runners since backlinks are inserted in
/// sorted order; its budget leaves 6x headroom and still fails the old
/// quadratic re-sort, which took 1.8-2.4 s there.
const BUDGETS: [(&str, Duration); 8] = [
    ("parse", Duration::from_secs(3)),
    ("index incremental", Duration::from_millis(1500)),
    ("cache encode+decode", Duration::from_secs(1)),
    ("index from cache", Duration::from_secs(2)),
    ("metadata search", Duration::from_millis(500)),
    ("full-text search", Duration::from_millis(500)),
    ("hub backlinks", Duration::from_millis(500)),
    ("single-note edit", Duration::from_millis(100)),
];

/// Generous peak resident set size for the whole test process (test harness,
/// generated sources, parsed documents, two indexes, the cache snapshot, and
/// the full-text index). Linux only; read from `/proc/self/status`.
const PEAK_RSS_BUDGET_BYTES: u64 = 768 * 1024 * 1024;

/// Peak resident set size of this process in bytes, if the platform reports it.
fn peak_rss_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kib: u64 = line
        .trim_start_matches("VmHWM:")
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    kib.checked_mul(1024)
}

fn timed<T>(
    timings: &mut Vec<(&'static str, Duration)>,
    label: &'static str,
    run: impl FnOnce() -> T,
) -> T {
    let start = Instant::now();
    let value = run();
    timings.push((label, start.elapsed()));
    value
}

#[test]
#[ignore = "timing budgets; run with --release -- --ignored --nocapture"]
fn vault_5000_notes_meet_time_budgets() {
    let mut timings = Vec::new();
    let vault = timed(&mut timings, "parse", generate_vault);
    let mut index = timed(&mut timings, "index incremental", || {
        build_incremental(&vault)
    });
    let decoded = timed(&mut timings, "cache encode+decode", || {
        let bytes = encode_snapshot(&IndexCacheSnapshot::new(cached_notes(&index)))
            .expect("snapshot should encode");
        decode_snapshot(&bytes).expect("snapshot should decode")
    });
    let rebuilt = timed(&mut timings, "index from cache", || {
        build_bulk(&vault, decoded.notes)
    });
    assert_eq!(rebuilt.len(), NOTE_COUNT);

    let hits = timed(&mut timings, "metadata search", || {
        index.search(&SearchQuery::new("shared vault"))
    });
    assert_eq!(hits.len(), NOTE_COUNT);
    let full_text = search_index(&vault);
    let results = timed(&mut timings, "full-text search", || {
        full_text.search(&FullTextQuery::new("\"shared vault text\" -uniq0001x"))
    });
    assert_eq!(results.len(), NOTE_COUNT - 1);

    let hub = hub_id(&vault);
    let backlinks = timed(&mut timings, "hub backlinks", || {
        index.backlinks(&hub).expect("hub")
    });
    assert_eq!(backlinks.len(), NOTE_COUNT - 1);

    timed(&mut timings, "single-note edit", || {
        let edited = format!("{}\nEdited line with [[note-0001]].\n", note_source(10));
        let path = vault[10].note.path().clone();
        let document = Document::parse(&edited, path.title());
        let note = Note::new(path, NoteContent::new(edited));
        index
            .upsert_note(&note, &document)
            .expect("edit should index");
    });

    let optimized = !cfg!(debug_assertions);
    let mut over_budget = Vec::new();
    println!(
        "5,000-note vault ({} build):",
        if optimized { "release" } else { "debug" }
    );
    for (label, elapsed) in &timings {
        let budget = BUDGETS
            .iter()
            .find(|(name, _)| name == label)
            .map(|(_, budget)| *budget)
            .expect("every timing has a budget");
        println!("  {label:<20} {elapsed:>10.2?}  (budget {budget:?})");
        if elapsed > &budget {
            over_budget.push(*label);
        }
    }
    match peak_rss_bytes() {
        Some(peak) => {
            println!(
                "  {:<20} {:>7} MiB  (budget {} MiB)",
                "peak RSS",
                peak / (1024 * 1024),
                PEAK_RSS_BUDGET_BYTES / (1024 * 1024)
            );
            if peak > PEAK_RSS_BUDGET_BYTES {
                over_budget.push("peak RSS");
            }
        }
        None => println!("  peak RSS             not reported on this platform"),
    }
    if optimized {
        assert!(over_budget.is_empty(), "over budget: {over_budget:?}");
    } else if !over_budget.is_empty() {
        println!("  debug build: budgets not enforced (over: {over_budget:?})");
    }
}
