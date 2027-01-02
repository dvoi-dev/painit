use super::{CaseSensitivity, MatchField, ResolvedTarget, SearchQuery, VaultIndex};
use crate::error::IndexError;
use crate::markdown::Document;
use crate::note::{Note, NoteContent, NoteId, NotePath};

fn parse(path: &str, source: &str) -> (Note, Document) {
    let path = NotePath::parse(path).expect("test path should parse");
    let note = Note::new(path.clone(), NoteContent::new(source));
    let document = Document::parse(source, path.title());
    (note, document)
}

fn insert(index: &mut VaultIndex, path: &str, source: &str) -> NoteId {
    let (note, document) = parse(path, source);
    index
        .upsert_note(&note, &document)
        .expect("note should index");
    note.id().clone()
}

fn resolve_target(index: &VaultIndex, target: &str, source: &str) -> Option<ResolvedTarget> {
    let source = NotePath::parse(source).expect("source path should parse");
    index.resolve_link_from(target, &source)
}

fn resolve_path(index: &VaultIndex, target: &str, source: &str) -> Option<String> {
    resolve_target(index, target, source).map(|target| target.path().to_owned())
}

#[test]
fn links_and_backlinks_are_indexed() {
    let mut index = VaultIndex::new();
    let alpha = insert(
        &mut index,
        "alpha.md",
        "See [[beta]] and [[beta#Intro|B]].\n",
    );
    let beta = insert(&mut index, "beta.md", "# Intro\nBody\n");

    let backlinks = index.backlinks(&beta).expect("beta should exist");
    assert_eq!(backlinks.len(), 2);
    let first = backlinks.first().expect("first backlink");
    assert_eq!(first.source, alpha);
    assert_eq!(first.line, 1);
    assert!(first.snippet.contains("[[beta]]"));

    let outgoing = index.outgoing_links(&alpha).expect("alpha should exist");
    assert_eq!(outgoing.len(), 2);
    assert_eq!(outgoing.first().and_then(|entry| entry.1), Some(&beta));
    assert_eq!(
        outgoing.get(1).and_then(|entry| entry.0.heading.as_deref()),
        Some("Intro")
    );
}

#[test]
fn alias_links_resolve_like_a_full_rebuild() {
    use crate::index_cache::{CachedNote, FileFingerprint};

    let samples = [
        ("a.md", "---\naliases: [Foo]\n---\n"),
        ("long/path/name.md", "---\naliases: [Foo]\n---\n[[Foo]]\n"),
    ];
    let mut index = VaultIndex::new();
    let mut cached_entries = Vec::new();
    let mut contents = super::FxHashMap::default();
    for (raw_path, source) in samples {
        let (note, document) = parse(raw_path, source);
        contents.insert(note.path().clone(), note.content().clone());
        cached_entries.push(CachedNote::from_document(
            note.path().clone(),
            FileFingerprint::unknown(u64::try_from(source.len()).expect("len")),
            note.digest(),
            u64::try_from(source.len()).expect("len"),
            &document,
        ));
        index
            .upsert_note(&note, &document)
            .expect("note should index");
    }
    let id = NoteId::new("long/path/name.md").expect("id");
    let outgoing = index.outgoing_links(&id).expect("links");
    assert_eq!(
        outgoing
            .first()
            .and_then(|entry| entry.1.as_ref())
            .map(|note| note.as_str().to_owned()),
        Some("a.md".to_owned())
    );
    let bulk =
        VaultIndex::from_cached_with_contents(cached_entries, &[], contents).expect("bulk index");
    let bulk_outgoing = bulk.outgoing_links(&id).expect("bulk links");
    assert_eq!(
        bulk_outgoing
            .first()
            .and_then(|entry| entry.1.as_ref())
            .map(|note| note.as_str().to_owned()),
        Some("a.md".to_owned())
    );
}

#[test]
fn removing_and_readding_a_target_restores_backlinks() {
    let mut index = VaultIndex::new();
    let alpha = insert(&mut index, "alpha.md", "[[beta]]\n");
    let beta = insert(&mut index, "beta.md", "body\n");
    assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);

    index.remove_note(&beta).expect("beta should remove");
    let outgoing = index.outgoing_links(&alpha).expect("alpha");
    assert_eq!(outgoing.first().and_then(|entry| entry.1), None);

    insert(&mut index, "beta.md", "body\n");
    let backlinks = index.backlinks(&beta).expect("beta restored");
    assert_eq!(backlinks.len(), 1);
    assert_eq!(
        backlinks.first().map(|backlink| &backlink.source),
        Some(&alpha)
    );
}

#[test]
fn upserting_a_source_updates_its_backlinks() {
    let mut index = VaultIndex::new();
    let beta = insert(&mut index, "beta.md", "body\n");
    let alpha = insert(&mut index, "alpha.md", "no links\n");
    assert_eq!(index.backlinks(&beta).expect("beta").len(), 0);

    let (note, document) = parse("alpha.md", "now links [[beta]]\n");
    index.upsert_note(&note, &document).expect("alpha upsert");
    assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);

    let (note, document) = parse("alpha.md", "removed\n");
    index.upsert_note(&note, &document).expect("alpha upsert");
    assert_eq!(index.backlinks(&beta).expect("beta").len(), 0);
    assert_eq!(
        index
            .outgoing_links(&alpha)
            .expect("alpha")
            .first()
            .and_then(|entry| entry.1),
        None
    );
}

#[test]
fn rename_moves_content_and_reresolves_links_by_new_title() {
    let mut index = VaultIndex::new();
    let alpha = insert(&mut index, "alpha.md", "[[beta]]\n");
    let beta = insert(&mut index, "beta.md", "# Beta\nbody\n");

    let target = NotePath::parse("renamed/gamma.md").expect("path");
    let renamed = index
        .rename_note(&beta, &target)
        .expect("rename should succeed");

    assert!(!index.contains(&beta));
    assert!(index.contains(&renamed));
    assert_eq!(
        index.note(&renamed).map(|note| note.path().as_str()),
        Some("renamed/gamma.md")
    );
    assert_eq!(
        index
            .outgoing_links(&alpha)
            .expect("alpha")
            .first()
            .and_then(|entry| entry.1),
        Some(&renamed)
    );
    assert_eq!(index.backlinks(&renamed).expect("renamed").len(), 1);
}

#[test]
fn titles_aliases_and_stems_resolve_links() {
    let mut index = VaultIndex::new();
    let beta = insert(
        &mut index,
        "notes/beta.md",
        "---\ntitle: Secret Project\naliases: [Alias One]\n---\nbody\n",
    );

    assert_eq!(index.resolve_link("notes/beta"), Some(beta.clone()));
    assert_eq!(index.resolve_link("beta.md"), Some(beta.clone()));
    assert_eq!(index.resolve_link("Secret Project"), Some(beta.clone()));
    assert_eq!(index.resolve_link("alias one"), Some(beta));
    assert_eq!(index.resolve_link("missing"), None);
}

#[test]
fn search_matches_titles_content_and_tags() {
    let mut index = VaultIndex::new();
    insert(&mut index, "alpha.md", "# Alpha Title\nRust content here\n");
    insert(
        &mut index,
        "beta.md",
        "---\ntags: [rust]\n---\nother text\n",
    );
    insert(&mut index, "gamma.md", "# Gamma\nnothing relevant\n");

    let by_title = index.search(&SearchQuery::new("alpha"));
    assert_eq!(by_title.len(), 1);
    assert_eq!(
        by_title.first().map(|hit| hit.matched_field),
        Some(MatchField::Title)
    );

    let by_content = index.search(&SearchQuery::new("relevant"));
    assert_eq!(by_content.len(), 1);
    let content_hit = by_content.first().expect("content hit");
    assert_eq!(content_hit.matched_field, MatchField::Content);
    assert_eq!(content_hit.line, Some(2));
    assert!(
        content_hit
            .snippet
            .as_deref()
            .is_some_and(|snippet| snippet.contains("relevant"))
    );

    let by_tag = index.search(&SearchQuery::new("").with_tag("rust"));
    assert_eq!(by_tag.len(), 1);
    assert_eq!(
        by_tag.first().map(|hit| hit.matched_field),
        Some(MatchField::Tag)
    );

    let limited = index.search(&SearchQuery::new("").with_limit(2));
    assert_eq!(limited.len(), 2);

    let tag_and_text = index.search(&SearchQuery::new("missing").with_tag("rust"));
    assert_eq!(tag_and_text.len(), 0);
}

#[test]
fn search_honors_case_sensitivity() {
    let mut index = VaultIndex::new();
    insert(&mut index, "alpha.md", "# Exact Case\nBody\n");

    let insensitive = index.search(&SearchQuery::new("exact case"));
    assert_eq!(insensitive.len(), 1);

    let sensitive = index
        .search(&SearchQuery::new("exact case").with_case_sensitivity(CaseSensitivity::Sensitive));
    assert_eq!(sensitive.len(), 0);
}

#[test]
fn quick_switch_matches_titles_and_aliases_only() {
    let mut index = VaultIndex::new();
    let alpha = insert(
        &mut index,
        "alpha.md",
        "---\naliases: [First Note]\n---\nbody keyword\n",
    );
    insert(&mut index, "beta.md", "keyword in body\n");

    assert_eq!(index.quick_switch("alpha", 10), vec![alpha.clone()]);
    assert_eq!(index.quick_switch("first", 10), vec![alpha]);
    assert_eq!(index.quick_switch("keyword", 10).len(), 0);
}

#[test]
fn unknown_removals_report_typed_errors() {
    let mut index = VaultIndex::new();
    let id = NoteId::new("missing.md").expect("id");
    assert!(matches!(
        index.remove_note(&id),
        Err(IndexError::NoteNotFound(_))
    ));
}

#[test]
fn tag_index_tracks_notes_by_case_insensitive_tag() {
    let mut index = VaultIndex::new();
    let alpha = insert(&mut index, "alpha.md", "#Rust #rust\n");
    let beta = insert(&mut index, "beta.md", "---\ntags: [RUST]\n---\n");

    let tagged = index.notes_with_tag("#rust");
    assert_eq!(tagged.len(), 2);
    assert!(tagged.contains(&alpha));
    assert!(tagged.contains(&beta));
    assert_eq!(index.tags().collect::<Vec<_>>(), vec![("rust", 2)]);
}

#[test]
fn changing_a_title_invalidates_incoming_title_links() {
    let mut index = VaultIndex::new();
    let alpha = insert(&mut index, "alpha.md", "[[Old Title]]\n");
    let beta = insert(&mut index, "beta.md", "---\ntitle: Old Title\n---\nbody\n");
    assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);

    let (note, document) = parse("beta.md", "---\ntitle: New Title\n---\nbody\n");
    index.upsert_note(&note, &document).expect("beta upsert");

    assert_eq!(
        index
            .outgoing_links(&alpha)
            .expect("alpha")
            .first()
            .and_then(|entry| entry.1),
        None
    );
    assert_eq!(index.backlinks(&beta).expect("beta").len(), 0);
}

#[test]
fn malformed_links_do_not_create_self_backlinks() {
    let mut index = VaultIndex::new();
    let alpha = insert(&mut index, "alpha.md", "[[unclosed\n");
    assert_eq!(index.backlinks(&alpha).expect("alpha").len(), 0);
    assert_eq!(
        index
            .outgoing_links(&alpha)
            .expect("alpha")
            .first()
            .and_then(|entry| entry.1),
        None
    );
}

#[test]
fn self_links_count_as_backlinks() {
    let mut index = VaultIndex::new();
    let alpha = insert(&mut index, "alpha.md", "Jump to [[#Details]]\n## Details\n");
    let backlinks = index.backlinks(&alpha).expect("alpha");
    assert_eq!(backlinks.len(), 1);
    assert_eq!(
        backlinks.first().map(|backlink| &backlink.source),
        Some(&alpha)
    );
    assert_eq!(
        backlinks
            .first()
            .and_then(|backlink| backlink.heading.as_deref()),
        Some("Details")
    );
}

#[test]
fn inserting_a_higher_priority_note_reranks_existing_links() {
    let mut index = VaultIndex::new();
    let stem_only = insert(&mut index, "notes/beta.md", "body\n");
    let source = insert(&mut index, "source.md", "See [[beta]].\n");
    assert_eq!(index.resolve_link("beta"), Some(stem_only.clone()));

    let path_note = insert(&mut index, "beta.md", "body\n");
    assert_eq!(index.resolve_link("beta"), Some(path_note.clone()));
    assert_eq!(
        index
            .outgoing_links(&source)
            .expect("source")
            .first()
            .and_then(|entry| entry.1),
        Some(&path_note)
    );
    assert_eq!(index.backlinks(&path_note).expect("path note").len(), 1);
    assert_eq!(index.backlinks(&stem_only).expect("stem note").len(), 0);
}

#[test]
fn same_tier_ties_rerank_to_the_smallest_note_id() {
    let mut index = VaultIndex::new();
    let late = insert(&mut index, "notes/z/beta.md", "body\n");
    let source = insert(&mut index, "source.md", "See [[beta]].\n");
    assert_eq!(index.resolve_link("beta"), Some(late.clone()));

    let early = insert(&mut index, "notes/a/beta.md", "body\n");
    assert_eq!(index.resolve_link("beta"), Some(early.clone()));
    assert_eq!(
        index
            .outgoing_links(&source)
            .expect("source")
            .first()
            .and_then(|entry| entry.1),
        Some(&early)
    );
    assert_eq!(index.backlinks(&late).expect("late").len(), 0);
}

#[test]
fn body_only_updates_do_not_reindex_incoming_sources() {
    let mut index = VaultIndex::new();
    let beta = insert(&mut index, "beta.md", "# Beta\nold body\n");
    let source = insert(&mut index, "source.md", "See [[beta]].\n");
    index.reindex_calls = 0;

    let (note, document) = parse("beta.md", "# Beta\nnew body with more text\n");
    index.upsert_note(&note, &document).expect("beta upsert");

    assert_eq!(index.reindex_calls, 0, "body edits must not re-index");
    assert_eq!(
        index
            .outgoing_links(&source)
            .expect("source")
            .first()
            .and_then(|entry| entry.1),
        Some(&beta)
    );
    assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);
}

#[test]
fn title_alias_swaps_rerank_against_competing_titles() {
    let mut index = VaultIndex::new();
    let alpha = insert(
        &mut index,
        "a.md",
        "---\ntitle: Beta\naliases: [Foo]\n---\nbody\n",
    );
    let beta = insert(&mut index, "b.md", "---\ntitle: Beta\n---\nbody\n");
    let source = insert(&mut index, "source.md", "See [[beta]].\n");
    assert_eq!(index.resolve_link("beta"), Some(alpha));

    let (note, document) = parse("a.md", "---\ntitle: Foo\naliases: [Beta]\n---\nbody\n");
    index.upsert_note(&note, &document).expect("alpha upsert");

    assert_eq!(index.resolve_link("beta"), Some(beta.clone()));
    assert_eq!(
        index
            .outgoing_links(&source)
            .expect("source")
            .first()
            .and_then(|entry| entry.1),
        Some(&beta)
    );
}

#[test]
fn generation_tracks_every_index_mutation() {
    let mut index = VaultIndex::new();
    assert_eq!(index.generation(), 0);
    let alpha = insert(&mut index, "alpha.md", "body\n");
    assert_eq!(index.generation(), 1);
    insert(&mut index, "alpha.md", "changed\n");
    assert_eq!(index.generation(), 2);

    let beta = insert(&mut index, "beta.md", "other\n");
    assert_eq!(index.generation(), 3);

    // Failed operations must not bump the generation.
    let missing_id = NoteId::new("missing.md").unwrap();
    assert!(matches!(
        index.remove_note(&missing_id),
        Err(IndexError::NoteNotFound(_))
    ));
    assert_eq!(index.generation(), 3);

    let target = NotePath::parse("gamma.md").unwrap();
    let beta_path = NotePath::parse("beta.md").unwrap();
    assert!(matches!(
        index.rename_note(&missing_id, &target),
        Err(IndexError::NoteNotFound(_))
    ));
    assert_eq!(index.generation(), 3);

    assert!(matches!(
        index.rename_note(&alpha, &beta_path),
        Err(IndexError::PathConflict { .. })
    ));
    assert_eq!(index.generation(), 3);

    let renamed = index.rename_note(&alpha, &target).expect("rename");
    assert_eq!(index.generation(), 4);

    index.remove_note(&renamed).expect("remove renamed");
    assert_eq!(index.generation(), 5);
    index.remove_note(&beta).expect("remove beta");
    assert_eq!(index.generation(), 6);
}

#[test]
fn pending_entries_are_pruned_by_source() {
    let mut index = VaultIndex::new();
    let source = insert(
        &mut index,
        "source.md",
        "See [[missing]] and [[also-missing]].\n",
    );
    assert_eq!(index.pending.len(), 2);
    assert_eq!(
        index
            .pending_by_source
            .get(&source)
            .map(std::collections::BTreeSet::len),
        Some(2)
    );

    index.remove_note(&source).expect("source should remove");
    assert!(index.pending.is_empty(), "no stale pending keys");
    assert!(
        index.pending_by_source.is_empty(),
        "no stale per-source keys"
    );
}

#[test]
fn link_resolution_matches_obsidian_path_rules() {
    let mut index = VaultIndex::new();
    for path in [
        "Note.md",
        "Projects/Note.md",
        "Projects/Plan.md",
        "Deep/Nested/Plan.md",
        "Aa/Dup.md",
        "Bb/Dup.md",
        "Zz/Dup.md",
        "Zed.md",
        "Long/Way/Down/Zed.md",
        "Long/Deep.md",
        "Long/Way/Deep.md",
        "Mid/X.md",
        "Long/Way/Down/X.md",
        "Other/Z.md",
        "Long/Way/Z.md",
        "Aaaa/Bbbb/W.md",
        "Long/Way/W.md",
        "P.md",
    ] {
        insert(&mut index, path, "body\n");
    }
    assert!(index.insert_attachment("Long/Way/Down/P.png"));

    let deep = "Long/Way/Down/C.md";
    assert_eq!(
        resolve_path(&index, "Note", "Other.md"),
        Some("Note.md".into())
    );
    assert_eq!(
        resolve_path(&index, "Plan", "Other.md"),
        Some("Projects/Plan.md".into()),
        "the shorter path elsewhere wins"
    );
    assert_eq!(
        resolve_path(&index, "Plan", "Deep/Nested/C.md"),
        Some("Deep/Nested/Plan.md".into()),
        "the source folder wins"
    );
    assert_eq!(
        resolve_path(&index, "Dup", "Bb/C.md"),
        Some("Bb/Dup.md".into()),
        "the source folder breaks an ambiguous name"
    );
    assert_eq!(
        resolve_path(&index, "Dup", "Root.md"),
        Some("Aa/Dup.md".into()),
        "path order breaks a remaining tie"
    );
    assert_eq!(
        resolve_path(&index, "Zed", deep),
        Some("Zed.md".into()),
        "the vault root wins"
    );
    assert_eq!(
        resolve_path(&index, "Deep", deep),
        Some("Long/Deep.md".into()),
        "the shortest path wins"
    );
    assert_eq!(
        resolve_path(&index, "X", deep),
        Some("Long/Way/Down/X.md".into()),
        "the source folder beats a shorter path"
    );
    assert_eq!(resolve_path(&index, "Z", deep), Some("Other/Z.md".into()));
    assert_eq!(
        resolve_path(&index, "W", deep),
        Some("Long/Way/W.md".into())
    );
    assert_eq!(
        resolve_path(&index, "P", deep),
        Some("P.md".into()),
        "Markdown wins when no extension is written"
    );
    assert_eq!(
        resolve_path(&index, "P.png", deep),
        Some("Long/Way/Down/P.png".into())
    );
    assert_eq!(
        resolve_path(&index, "P.PNG", deep),
        Some("Long/Way/Down/P.png".into()),
        "resolution ignores case"
    );
    assert_eq!(resolve_path(&index, "Missing", deep), None);
}

#[test]
fn relative_and_absolute_links_follow_obsidian_rules() {
    let mut index = VaultIndex::new();
    for path in [
        "Note.md",
        "Projects/Note.md",
        "Projects/Plan.md",
        "Deep/Other.md",
        "Deep/Nested/Plan.md",
    ] {
        insert(&mut index, path, "body\n");
    }

    assert_eq!(
        resolve_path(&index, "./Note.md", "Projects/Plan.md"),
        Some("Projects/Note.md".into())
    );
    assert_eq!(
        resolve_path(&index, "/Note.md", "Projects/Plan.md"),
        Some("Note.md".into())
    );
    assert_eq!(
        resolve_path(&index, "../Note", "Projects/Plan.md"),
        Some("Note.md".into())
    );
    assert_eq!(
        resolve_path(&index, "../Note", "Other.md"),
        None,
        "relative links cannot leave the vault"
    );
    assert_eq!(
        resolve_path(&index, "/Plan", "Projects/Plan.md"),
        None,
        "an absolute link never falls back to a basename lookup"
    );
    assert_eq!(
        resolve_path(&index, "./Plan.md", "Projects/Plan.md"),
        Some("Projects/Plan.md".into())
    );
    assert_eq!(
        resolve_path(&index, "Nested/Plan", "Deep/Other.md"),
        Some("Deep/Nested/Plan.md".into())
    );
    assert_eq!(
        resolve_path(&index, "projects/note", "x.md"),
        Some("Projects/Note.md".into())
    );
}

#[test]
fn attachments_resolve_and_rerank_with_note_links() {
    let mut index = VaultIndex::new();
    let home = insert(
        &mut index,
        "Home.md",
        "![[pic.png]] and [[Board]] and [[missing.png]] and [[pic]]\n",
    );
    assert_eq!(
        index.unresolved_links(&home).expect("home").len(),
        4,
        "everything is unresolved before attachments are known"
    );
    assert_eq!(index.resolve_link("pic.png"), None);

    assert!(index.insert_attachment("Assets/pic.png"));
    assert!(index.insert_attachment("Board.canvas"));
    assert_eq!(index.attachments().count(), 2);
    assert!(index.contains_attachment("Assets/pic.png"));

    let targets = index.outgoing_targets(&home).expect("home");
    assert_eq!(targets.len(), 4);
    let first = targets.first().expect("first target");
    let second = targets.get(1).expect("second target");
    let third = targets.get(2).expect("third target");
    let fourth = targets.get(3).expect("fourth target");
    assert!(first.0.embed);
    assert_eq!(first.1.map(ResolvedTarget::path), Some("Assets/pic.png"));
    assert_eq!(second.1.map(ResolvedTarget::path), Some("Board.canvas"));
    assert!(third.1.is_none());
    assert_eq!(fourth.1.map(ResolvedTarget::path), Some("Assets/pic.png"));
    assert_eq!(
        resolve_path(&index, "pic.png", "Home.md"),
        Some("Assets/pic.png".into())
    );
    assert_eq!(
        resolve_path(&index, "pic", "Home.md"),
        Some("Assets/pic.png".into()),
        "extensionless attachment links resolve"
    );
    assert_eq!(index.unresolved_links(&home).expect("home").len(), 1);

    assert!(index.insert_attachment("pic.png"));
    assert_eq!(
        resolve_path(&index, "pic.png", "Home.md"),
        Some("pic.png".into()),
        "a shorter root attachment reranks existing links"
    );
    assert!(index.remove_attachment("pic.png"));
    assert_eq!(
        resolve_path(&index, "pic.png", "Home.md"),
        Some("Assets/pic.png".into())
    );
    assert!(index.remove_attachment("Assets/pic.png"));
    assert!(index.remove_attachment("Board.canvas"));
    assert_eq!(index.unresolved_links(&home).expect("home").len(), 4);
}

#[test]
fn attachment_paths_are_validated_and_unique_case_insensitively() {
    let mut index = VaultIndex::new();
    insert(&mut index, "Note.md", "body\n");

    assert!(!index.insert_attachment(""));
    assert!(!index.insert_attachment("../outside.png"));
    assert!(!index.insert_attachment("/absolute.png"));
    assert!(!index.insert_attachment("not-an-attachment.md"));
    assert!(!index.insert_attachment("note.md"), "collides with a note");
    assert!(index.insert_attachment("Assets/pic.png"));
    assert!(!index.insert_attachment("Assets/pic.png"));
    assert!(
        !index.insert_attachment("assets/PIC.PNG"),
        "case-insensitive duplicate"
    );
}

#[test]
fn heading_and_block_subpaths_resolve_to_notes_and_keep_backlink_context() {
    let mut index = VaultIndex::new();
    let target = insert(&mut index, "Target.md", "## Intro\nBlock ^block-1\n");
    let alpha = insert(
        &mut index,
        "alpha.md",
        "[[Target#Intro]]\n[[Target#^block-1]]\n[[#Local]]\n[[#^local-1]]\n## Local\n",
    );
    assert!(index.insert_attachment("image.png"));
    let embedded = insert(&mut index, "beta.md", "![[image.png]]\n");

    let targets = index.outgoing_targets(&alpha).expect("alpha");
    assert_eq!(
        targets
            .iter()
            .take(2)
            .filter_map(|(_, target)| target.and_then(ResolvedTarget::note_id))
            .collect::<Vec<_>>(),
        [&target, &target]
    );
    assert_eq!(
        targets
            .get(2)
            .and_then(|(_, target)| target.and_then(ResolvedTarget::note_id)),
        Some(&alpha)
    );
    assert_eq!(
        targets
            .get(3)
            .and_then(|(_, target)| target.and_then(ResolvedTarget::note_id)),
        Some(&alpha)
    );
    assert_eq!(
        resolve_target(&index, "Target#Intro", "alpha.md"),
        Some(ResolvedTarget::Note(target.clone()))
    );

    let backlinks = index.backlinks(&target).expect("target");
    assert_eq!(backlinks.len(), 2);
    let heading_link = backlinks.first().expect("heading backlink");
    let block_link = backlinks.get(1).expect("block backlink");
    assert_eq!(heading_link.heading.as_deref(), Some("Intro"));
    assert_eq!(heading_link.block_id, None);
    assert_eq!(block_link.heading.as_deref(), Some("^block-1"));
    assert_eq!(block_link.block_id.as_deref(), Some("block-1"));
    assert!(!heading_link.embed);

    let embeds = index.backlinks(&alpha).expect("alpha");
    assert_eq!(embeds.len(), 2);
    assert_eq!(
        index
            .outgoing_targets(&embedded)
            .expect("beta")
            .first()
            .and_then(|(link, target)| {
                link.embed
                    .then(|| target.map(ResolvedTarget::path))
                    .flatten()
            }),
        Some("image.png")
    );
}

#[test]
fn unresolved_links_become_resolved_when_a_target_is_inserted() {
    let mut index = VaultIndex::new();
    let source = insert(&mut index, "source.md", "See [[later]].\n");
    assert_eq!(index.unresolved_links(&source).expect("source").len(), 1);

    let later = insert(&mut index, "later.md", "body\n");
    assert_eq!(index.unresolved_links(&source).expect("source").len(), 0);
    assert_eq!(
        index
            .outgoing_links(&source)
            .expect("source")
            .first()
            .and_then(|(_, target)| target.cloned()),
        Some(later)
    );
}

const CACHED_SAMPLES: &[(&str, &str)] = &[
    (
        "Home.md",
        "---\ntitle: Vault Home\naliases: [Start, Index]\ntags: [hub]\n---\nSee [[Alpha]], [[AliasName]], [[sub/Deep#H2]], [[#Top]], [[#^blk]], ![[Assets/pic.png]], and [[Missing]]. #inline\n# Top\nBlock ^blk\n",
    ),
    (
        "Alpha.md",
        "# Alpha Heading\nLinks to [[Home]] and [[./SameFolder]] and [[Shared]].\n",
    ),
    ("SameFolder.md", "Back to [[Start]].\n"),
    ("Shared.md", "Root shared note.\n"),
    (
        "sub/Deep.md",
        "---\naliases: [AliasName]\n---\n## H2\nRelative [[../Alpha]] and [[Shared]] and [[sub-only]].\n",
    ),
    ("sub/Shared.md", "Nested shared note.\n"),
];

fn cached_fixture() -> (
    VaultIndex,
    Vec<crate::index_cache::CachedNote>,
    super::FxHashMap<NotePath, NoteContent>,
    [String; 4],
) {
    use crate::index_cache::{CachedNote, FileFingerprint};

    let attachments = [
        "Assets/pic.png".to_owned(),
        "Board.canvas".to_owned(),
        "../invalid.png".to_owned(),
        "Home.md".to_owned(),
    ];

    let mut incremental = VaultIndex::new();
    for attachment in &attachments {
        let _ = incremental.insert_attachment(attachment);
    }
    let mut cached_entries = Vec::new();
    let mut contents = super::FxHashMap::default();
    for (raw_path, source) in CACHED_SAMPLES {
        let (note, document) = parse(raw_path, source);
        incremental
            .upsert_note(&note, &document)
            .expect("incremental upsert");
        contents.insert(note.path().clone(), note.content().clone());
        cached_entries.push(CachedNote::from_document(
            note.path().clone(),
            FileFingerprint::unknown(u64::try_from(source.len()).expect("len")),
            note.digest(),
            u64::try_from(source.len()).expect("len"),
            &document,
        ));
    }
    (incremental, cached_entries, contents, attachments)
}

#[test]
fn from_cached_lazy_backlinks_match_incremental() {
    let (incremental, cached_entries, contents, attachments) = cached_fixture();
    let lazy =
        VaultIndex::from_cached(cached_entries, &attachments).expect("from_cached lazy build");
    assert_eq!(lazy.unloaded_note_paths().len(), CACHED_SAMPLES.len());
    for (raw_path, _) in CACHED_SAMPLES {
        let id = NoteId::from_path(&NotePath::parse(raw_path).expect("path"));
        let expected_backlinks = incremental.backlinks(&id).expect("inc backlinks");
        assert_eq!(
            lazy.backlink_count(&id).expect("lazy count"),
            expected_backlinks.len()
        );
        assert_eq!(
            lazy.backlink_sources(&id).expect("lazy sources"),
            expected_backlinks
                .iter()
                .map(|backlink| backlink.source.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            lazy.backlinks_with_reader(&id, |path| {
                contents.get(path).cloned().ok_or("missing")
            })
            .expect("lazy backlinks_with_reader"),
            expected_backlinks
        );
    }
}

#[test]
fn from_cached_matches_incremental_index_and_keeps_incremental_edits_working() {
    let (incremental, cached_entries, contents, attachments) = cached_fixture();
    let mut bulk = VaultIndex::from_cached_with_contents(cached_entries, &attachments, contents)
        .expect("from_cached_with_contents build");

    assert!(bulk.generation() > 0);
    assert_eq!(bulk.unloaded_note_paths(), Vec::<NotePath>::new());
    assert_eq!(bulk.len(), incremental.len());
    assert_eq!(
        bulk.attachments().collect::<Vec<_>>(),
        incremental.attachments().collect::<Vec<_>>()
    );
    assert_eq!(bulk.summaries(), incremental.summaries());
    assert_eq!(
        bulk.tags().collect::<Vec<_>>(),
        incremental.tags().collect::<Vec<_>>()
    );
    assert_eq!(
        bulk.search(&SearchQuery::new("AliasName")),
        incremental.search(&SearchQuery::new("AliasName"))
    );
    assert_eq!(
        bulk.quick_switch("deep", 10),
        incremental.quick_switch("deep", 10)
    );

    for (raw_path, _) in CACHED_SAMPLES {
        let id = NoteId::from_path(&NotePath::parse(raw_path).expect("path"));
        assert_eq!(
            bulk.backlinks(&id).expect("bulk backlinks"),
            incremental.backlinks(&id).expect("inc backlinks"),
            "backlink mismatch for {raw_path}"
        );
        assert_eq!(
            bulk.outgoing_targets(&id).expect("bulk outgoing"),
            incremental.outgoing_targets(&id).expect("inc outgoing"),
            "outgoing mismatch for {raw_path}"
        );
        assert_eq!(
            bulk.unresolved_links(&id).expect("bulk unresolved"),
            incremental.unresolved_links(&id).expect("inc unresolved"),
            "unresolved mismatch for {raw_path}"
        );
    }

    // Adding the missing note incrementally must resolve the previously pending link.
    let home = NoteId::from_path(&NotePath::parse("Home.md").expect("home"));
    assert_eq!(bulk.unresolved_links(&home).expect("home").len(), 1);
    let missing = insert(&mut bulk, "Missing.md", "# Missing now present\n");
    assert_eq!(bulk.unresolved_links(&home).expect("home").len(), 0);
    assert_eq!(bulk.backlinks(&missing).expect("missing").len(), 1);
}

#[test]
fn from_cached_rejects_duplicate_paths_and_handles_empty_input() {
    use crate::index_cache::{CachedNote, FileFingerprint};

    let empty = VaultIndex::from_cached(Vec::new(), &[]).expect("empty bulk index");
    assert_eq!(empty.generation(), 0);
    assert!(empty.is_empty());

    let (note, document) = parse("alpha.md", "# Alpha\n");
    let cached = CachedNote::from_document(
        note.path().clone(),
        FileFingerprint::unknown(8),
        note.digest(),
        8,
        &document,
    );
    let error = VaultIndex::from_cached(vec![cached.clone(), cached], &[])
        .expect_err("duplicate path should fail");
    assert!(matches!(error, IndexError::PathConflict { ref path, .. } if path == "alpha.md"));
}

#[test]
fn from_cached_parallel_bulk_and_deferred_mutation_match_incremental() {
    use crate::index_cache::{CachedNote, FileFingerprint};

    let mut incremental = VaultIndex::new();
    let mut cached_entries = Vec::new();
    let mut contents = super::FxHashMap::default();
    for idx in 0..270_u32 {
        let path = format!("folder_{:02}/note_{idx:03}.md", idx % 10);
        let target = (idx + 1) % 270;
        let body = format!("# Note {idx}\nSee [[note_{target:03}]] and [[LateTarget]].\n");
        let (note, document) = parse(&path, &body);
        incremental.upsert_note(&note, &document).expect("upsert");
        contents.insert(note.path().clone(), note.content().clone());
        cached_entries.push(CachedNote::from_document(
            note.path().clone(),
            FileFingerprint::unknown(u64::try_from(body.len()).expect("len")),
            note.digest(),
            u64::try_from(body.len()).expect("len"),
            &document,
        ));
    }

    let mut bulk = VaultIndex::from_cached(cached_entries, &[]).expect("parallel bulk build");
    assert_eq!(bulk.summaries(), incremental.summaries());

    let sample_target = NoteId::from_path(&NotePath::parse("folder_01/note_001.md").expect("path"));
    assert_eq!(
        bulk.backlinks_with_reader(&sample_target, |path| {
            contents.get(path).cloned().ok_or("missing")
        })
        .expect("reader"),
        incremental.backlinks(&sample_target).expect("inc")
    );

    let late_inc = insert(&mut incremental, "folder_00/LateTarget.md", "# Late\n");
    let late_bulk = insert(&mut bulk, "folder_00/LateTarget.md", "# Late\n");
    assert_eq!(
        bulk.backlink_sources(&late_bulk).expect("bulk late"),
        incremental.backlink_sources(&late_inc).expect("inc late")
    );
    assert_eq!(bulk.backlink_count(&late_bulk).expect("count"), 270);
}

#[test]
fn wikilink_target_slice_matches_parse_wikilink_body_edge_cases() {
    use super::resolution::wikilink_target_slice;
    use crate::markdown::parse_wikilink_body;

    for body in [
        "Note#H|A",
        "Note|A",
        "#Heading",
        "  sub/Note  #H#Sub ",
        "  Note  |  Alias  ",
        "  #Heading | Alias ",
        "  |Alias",
        "Note#",
        "Plain",
        "",
    ] {
        assert_eq!(
            wikilink_target_slice(body),
            parse_wikilink_body(body).target,
            "target slice mismatch for `{body}`"
        );
    }
}

#[test]
fn name_key_helpers_match_normalize_name_and_deduplicate_tags() {
    use super::resolution::{normalize_name, path_name_key, stem_name_key};

    for raw in [
        "Alpha.md",
        "Notes/Alpha.MD",
        " dir/ note.md",
        " dir/note.md",
        "a/b.md.md",
        "a/b.MD.md",
        ".hidden.md",
        "a/.md.md",
    ] {
        let path = NotePath::parse(raw).expect("valid path");
        let lower = path.as_str().to_lowercase();
        assert_eq!(path_name_key(&lower), normalize_name(path.as_str()));
        assert_eq!(stem_name_key(&lower), normalize_name(path.file_stem()));
    }

    let mut index = VaultIndex::new();
    let alpha = insert(&mut index, "alpha.md", "#Rust #rust\n---\n---\n");
    let beta = insert(
        &mut index,
        "beta.md",
        "---\ntags: [Rust, rust, RUST]\n---\n",
    );
    let hits = index.search(&SearchQuery::new("").with_tag("rust"));
    assert_eq!(hits.len(), 2);
    assert_eq!(
        hits.iter().map(|hit| &hit.note).collect::<Vec<_>>(),
        vec![&alpha, &beta]
    );
}

#[test]
fn id_bucket_and_resolver_bucket_collapse_cleanly_on_removals() {
    let mut index = VaultIndex::new();
    let a = insert(
        &mut index,
        "z/shared.md",
        "---\ntitle: SharedTitle\naliases: [SameAlias]\n---\n",
    );
    let b = insert(
        &mut index,
        "m/shared.md",
        "---\ntitle: SharedTitle\naliases: [SameAlias]\n---\n",
    );
    let c = insert(
        &mut index,
        "a/shared.md",
        "---\ntitle: SharedTitle\naliases: [SameAlias]\n---\n",
    );
    assert!(index.insert_attachment("shared.png"));
    assert_eq!(index.resolve_link("shared"), Some(c.clone()));
    assert_eq!(index.resolve_link("SharedTitle"), Some(c.clone()));
    assert_eq!(index.resolve_link("SameAlias"), Some(c.clone()));
    assert_eq!(
        resolve_path(&index, "shared.png", "z/shared.md"),
        Some("shared.png".to_owned())
    );

    index.remove_note(&c).expect("remove c");
    assert_eq!(index.resolve_link("shared"), Some(b.clone()));
    assert_eq!(index.resolve_link("SharedTitle"), Some(b.clone()));
    assert_eq!(index.resolve_link("SameAlias"), Some(b.clone()));

    index.remove_note(&b).expect("remove b");
    assert_eq!(index.resolve_link("shared"), Some(a.clone()));
    assert_eq!(index.resolve_link("SharedTitle"), Some(a.clone()));
    assert_eq!(index.resolve_link("SameAlias"), Some(a.clone()));

    assert!(index.remove_attachment("shared.png"));
    assert_eq!(resolve_path(&index, "shared.png", "z/shared.md"), None);
    assert_eq!(index.resolve_link("shared"), Some(a.clone()));

    index.remove_note(&a).expect("remove a");
    assert_eq!(index.resolve_link("shared"), None);
    assert_eq!(index.resolve_link("SharedTitle"), None);
    assert_eq!(index.resolve_link("SameAlias"), None);
}

#[test]
fn unsorted_from_cached_with_contents_matches_incremental_across_threshold() {
    use crate::index_cache::{CachedNote, FileFingerprint};

    let mut incremental = VaultIndex::new();
    let mut cached_entries = Vec::new();
    let mut contents = super::FxHashMap::default();
    for idx in 0..270_u32 {
        let path = format!("Folder_{:02}/Note_{idx:03}.MD", idx % 7);
        let target = (idx + 5) % 270;
        let body = format!(
            "---\ntags: [Topic, topic]\n---\n# Note {idx}\nSee [[Note_{target:03}#H|A]] and [[#Local]].\n"
        );
        let (note, document) = parse(&path, &body);
        incremental.upsert_note(&note, &document).expect("upsert");
        contents.insert(note.path().clone(), note.content().clone());
        cached_entries.push(CachedNote::from_document(
            note.path().clone(),
            FileFingerprint::unknown(u64::try_from(body.len()).expect("len")),
            note.digest(),
            u64::try_from(body.len()).expect("len"),
            &document,
        ));
    }
    // Reverse so input to from_cached_with_contents is deliberately unsorted.
    cached_entries.reverse();

    let bulk = VaultIndex::from_cached_with_contents(cached_entries, &[], contents)
        .expect("unsorted parallel bulk build");
    assert_eq!(bulk.summaries(), incremental.summaries());
    assert_eq!(
        bulk.tags().collect::<Vec<_>>(),
        incremental.tags().collect::<Vec<_>>()
    );
    assert_eq!(
        bulk.search(&SearchQuery::new("").with_tag("topic")),
        incremental.search(&SearchQuery::new("").with_tag("topic"))
    );
    let sample = NoteId::from_path(&NotePath::parse("Folder_01/Note_001.MD").expect("path"));
    assert_eq!(
        bulk.backlinks(&sample).expect("bulk backlinks"),
        incremental.backlinks(&sample).expect("inc backlinks")
    );
}

#[test]
fn table_escaped_pipes_resolve_aliases_and_targets() {
    let mut index = VaultIndex::new();
    let aliased = insert(&mut index, "target.md", "---\naliases: [My Alias]\n---\n");
    insert(
        &mut index,
        "source.md",
        "| [[My Alias\\|x]] | [[Missing\\|y]] |\n",
    );
    let source = NoteId::new("source.md").expect("id");
    assert_eq!(index.backlink_count(&aliased), Ok(1));
    let unresolved: Vec<_> = index
        .unresolved_links(&source)
        .expect("source is indexed")
        .into_iter()
        .map(|link| link.target.as_str())
        .collect();
    assert_eq!(unresolved, ["Missing"]);
    assert_eq!(index.resolve_link("target\\|label"), Some(aliased));
}

#[test]
fn removing_one_of_two_case_variants_keeps_the_other_resolvable() {
    for removed in ["dir/Todo.md", "dir/todo.md"] {
        let mut index = VaultIndex::new();
        insert(&mut index, "dir/Todo.md", "");
        insert(&mut index, "dir/todo.md", "");
        insert(&mut index, "source.md", "[[dir/todo]]\n");
        assert_eq!(
            resolve_path(&index, "dir/Todo", "source.md").as_deref(),
            Some("dir/Todo.md")
        );
        assert_eq!(
            resolve_path(&index, "dir/todo.md", "source.md").as_deref(),
            Some("dir/todo.md")
        );

        let kept = if removed == "dir/Todo.md" {
            "dir/todo.md"
        } else {
            "dir/Todo.md"
        };
        index
            .remove_note(&NoteId::new(removed).expect("id"))
            .expect("note is indexed");

        for target in ["dir/todo", "dir/Todo", "dir/TODO.md"] {
            assert_eq!(
                resolve_path(&index, target, "source.md").as_deref(),
                Some(kept),
                "{target} after removing {removed}"
            );
        }
        let kept = NoteId::new(kept).expect("id");
        assert_eq!(index.backlink_count(&kept), Ok(1));
    }
}

#[test]
fn batch_folder_moves_resolve_a_linking_note_once() {
    const NOTES: usize = 40;
    let hub = (0..NOTES)
        .map(|n| format!("[[n{n}]]\n"))
        .collect::<Vec<_>>()
        .concat();
    let mut index = VaultIndex::new();
    let hub_id = insert(&mut index, "hub.md", &hub);
    let old: Vec<NoteId> = (0..NOTES)
        .map(|n| insert(&mut index, &format!("a/n{n}.md"), "[[hub]]\n"))
        .collect();

    let before = index.reindex_calls;
    index.remove_notes(&old).expect("notes are indexed");
    assert_eq!(index.reindex_calls - before, 1);
    assert_eq!(index.unresolved_links(&hub_id).expect("hub").len(), NOTES);
    assert_eq!(index.backlink_count(&hub_id), Ok(0));

    let moved: Vec<_> = (0..NOTES)
        .map(|n| parse(&format!("b/n{n}.md"), "[[hub]]\n"))
        .collect();
    let before = index.reindex_calls;
    index.update_batch(&[], &moved).expect("paths are free");
    // Each new note and the hub, once each.
    assert_eq!(index.reindex_calls - before, NOTES + 1);
    assert_eq!(index.unresolved_links(&hub_id).expect("hub").len(), 0);
    assert_eq!(index.backlink_count(&hub_id), Ok(NOTES));
    for (note, _) in &moved {
        assert_eq!(index.backlink_count(note.id()), Ok(1));
    }

    let renamed: Vec<_> = (0..NOTES)
        .map(|n| parse(&format!("c/n{n}.md"), "[[hub]]\n"))
        .collect();
    let ids: Vec<NoteId> = moved.iter().map(|(note, _)| note.id().clone()).collect();
    let before = index.reindex_calls;
    index.update_batch(&ids, &renamed).expect("rename");
    assert_eq!(index.reindex_calls - before, NOTES + 1);
    assert_eq!(index.len(), NOTES + 1);
    assert_eq!(index.backlink_count(&hub_id), Ok(NOTES));
    for (note, _) in &renamed {
        assert_eq!(index.backlink_count(note.id()), Ok(1));
    }
}

#[test]
fn a_batch_with_an_unknown_note_changes_nothing() {
    let mut index = VaultIndex::new();
    let known = insert(&mut index, "a.md", "");
    let unknown = NoteId::new("missing.md").expect("id");
    let generation = index.generation();
    assert_eq!(
        index.remove_notes(&[known.clone(), unknown.clone()]),
        Err(IndexError::NoteNotFound(unknown))
    );
    assert!(index.contains(&known));
    assert_eq!(index.generation(), generation);
}
