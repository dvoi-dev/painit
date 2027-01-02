#![allow(
    clippy::indexing_slicing,
    reason = "tests use fixed fixtures and compare exact probe bytes"
)]

use super::properties::{Value, note_properties};
use super::*;
use crate::index::VaultIndex;
use crate::markdown::Document;
use crate::note::NotePath;
use crate::suggest::LinkFormat;
use crate::suggest::Options as LinkOptions;
use crate::templates::Stamp;

fn identity(body: &str) -> String {
    body.to_owned()
}

fn path(value: &str) -> NotePath {
    NotePath::parse(value).expect("a valid vault path")
}

fn index() -> VaultIndex {
    VaultIndex::default()
}

/// `(source, target, place, target after)` for the merges run without links or
/// a template.
const MERGES: &[(&str, &str, Placement, &str)] = &[
    (
        "src line 1\nsrc line 2\n",
        "dst line 1\ndst line 2\n",
        Placement::Append,
        "dst line 1\ndst line 2\n\nsrc line 1\nsrc line 2\n",
    ),
    (
        "src line 1\nsrc line 2\n",
        "dst line 1\ndst line 2\n",
        Placement::Prepend,
        "src line 1\nsrc line 2\n\ndst line 1\ndst line 2\n",
    ),
    (
        "src line 1\nsrc line 2\n",
        "dst line 1\ndst line 2",
        Placement::Append,
        "dst line 1\ndst line 2\n\nsrc line 1\nsrc line 2\n",
    ),
    (
        "src line 1\nsrc line 2\n",
        "dst line 1\ndst line 2",
        Placement::Prepend,
        "src line 1\nsrc line 2\n\ndst line 1\ndst line 2",
    ),
    (
        "src line 1\nsrc line 2",
        "dst line 1\ndst line 2\n",
        Placement::Append,
        "dst line 1\ndst line 2\n\nsrc line 1\nsrc line 2",
    ),
    (
        "src line 1\nsrc line 2",
        "dst line 1\ndst line 2\n",
        Placement::Prepend,
        "src line 1\nsrc line 2\n\ndst line 1\ndst line 2\n",
    ),
    (
        "src line 1\nsrc line 2",
        "dst line 1\ndst line 2",
        Placement::Append,
        "dst line 1\ndst line 2\n\nsrc line 1\nsrc line 2",
    ),
    (
        "src line 1\nsrc line 2",
        "dst line 1\ndst line 2",
        Placement::Prepend,
        "src line 1\nsrc line 2\n\ndst line 1\ndst line 2",
    ),
    (
        "\n\nsrc after two blank lines\n\n",
        "dst with trailing blank lines\n\n\n",
        Placement::Append,
        "dst with trailing blank lines\n\n\n\n\nsrc after two blank lines\n\n",
    ),
    (
        "\n\nsrc after two blank lines\n\n",
        "\n\ndst after two blank lines\n",
        Placement::Prepend,
        "\n\nsrc after two blank lines\n\n\n\ndst after two blank lines\n",
    ),
    (
        "crlf src 1\r\ncrlf src 2\r\n",
        "crlf dst 1\r\ncrlf dst 2\r\n",
        Placement::Append,
        "crlf dst 1\r\ncrlf dst 2\r\n\ncrlf src 1\r\ncrlf src 2\r\n",
    ),
];

#[test]
fn the_joints_pad_the_first_part_to_a_blank_line_and_keep_the_second() {
    assert_eq!(MERGES.len(), 11);
    for (source, target, place, after) in MERGES {
        assert_eq!(
            merge_notes(target, source, *place, &identity),
            *after,
            "{source:?} into {target:?}, {place:?}"
        );
    }
}

#[test]
fn the_padding_is_a_bare_newline_even_between_crlf_parts() {
    assert_eq!(joint("a\r\n", "b\r\n"), "a\r\n\nb\r\n");
}

/// `(source, target, place, target after)` for the six frontmatter steps.
const FRONTMATTER: &[(&str, &str, Placement, &str)] = &[
    (
        "---\nsrckey: s\n---\nsrc body\n",
        "---\ndstkey: d\n---\ndst body\n",
        Placement::Append,
        "---\ndstkey: d\nsrckey: s\n---\ndst body\n\nsrc body\n",
    ),
    (
        "---\nsrckey: s\n---\nsrc body\n",
        "---\ndstkey: d\n---\ndst body\n",
        Placement::Prepend,
        "---\ndstkey: d\nsrckey: s\n---\nsrc body\n\ndst body\n",
    ),
    (
        "---\ntitle: from src\ntags:\n  - s1\n  - shared\naliases: [sa]\nonly: s\n---\nsrc body\n",
        "---\ntitle: from dst\ntags:\n  - d1\n  - shared\naliases: [da]\n---\ndst body\n",
        Placement::Append,
        "---\ntitle: from src\ntags:\n  - d1\n  - shared\n  - s1\naliases:\n  - da\n  - sa\nonly: s\n---\ndst body\n\nsrc body\n",
    ),
    (
        "---\ntitle: from src\ntags:\n  - s1\n  - shared\naliases: [sa]\nonly: s\n---\nsrc body\n",
        "---\ntitle: from dst\ntags:\n  - d1\n  - shared\naliases: [da]\n---\ndst body\n",
        Placement::Prepend,
        "---\ntitle: from src\ntags:\n  - d1\n  - shared\n  - s1\naliases:\n  - da\n  - sa\nonly: s\n---\nsrc body\n\ndst body\n",
    ),
    (
        "---\nsrckey: s\n---\nsrc body\n",
        "dst body\n",
        Placement::Append,
        "---\nsrckey: s\n---\ndst body\n\nsrc body\n",
    ),
    (
        "---\nsrckey: s\n---\nsrc body\n",
        "dst body\n",
        Placement::Prepend,
        "---\nsrckey: s\n---\nsrc body\n\ndst body\n",
    ),
];

#[test]
fn two_frontmatters_become_one_with_the_targets_keys_first() {
    for (source, target, place, after) in FRONTMATTER {
        assert_eq!(
            merge_notes(target, source, *place, &identity),
            *after,
            "{source:?} into {target:?}, {place:?}"
        );
    }
}

#[test]
fn an_empty_target_takes_the_text_unpadded() {
    assert_eq!(
        merge_notes("", "k3b src\n", Placement::Append, &identity),
        "k3b src\n"
    );
    assert_eq!(
        merge_notes("", "PICK ME", Placement::Append, &identity),
        "PICK ME"
    );
    let with_block = "---\nk: v\n---\nbody\n";
    assert_eq!(
        merge_notes("", with_block, Placement::Append, &identity),
        with_block
    );
}

fn stamp() -> Stamp {
    Stamp {
        year: 2026,
        month: 11,
        day: 9,
        hour: 20,
        minute: 21,
        second: 0,
        offset_seconds: 0,
    }
}

const COMPOSER: &str = "T:{{fromTitle}}|{{newTitle}}|{{date:YYYY}}|{{content}}|END\n";
const NO_CONTENT: &str = "T:{{fromTitle}}|{{newTitle}}|END\n";

#[test]
fn a_merge_wraps_the_source_in_the_template() {
    let plan = plan_merge(
        "tpl-src.md",
        "tpl src\n",
        "tpl-dst.md",
        "tpl dst\n",
        Placement::Append,
        Some((COMPOSER, stamp())),
        &[],
    );
    assert_eq!(
        plan.target,
        "tpl dst\n\nT:tpl-src|tpl-dst|2026|tpl src\n|END\n"
    );
    let plan = plan_merge(
        "tpl2-src.md",
        "tpl2 src\n",
        "tpl2-dst.md",
        "tpl2 dst\n",
        Placement::Append,
        Some((NO_CONTENT, stamp())),
        &[],
    );
    assert_eq!(
        plan.target,
        "tpl2 dst\n\nT:tpl2-src|tpl2-dst|END\n\n\ntpl2 src\n"
    );
}

#[test]
fn a_template_without_content_gets_it_after_two_newlines() {
    let vars = TemplateVars {
        from_title: "tpl-split2",
        new_title: "tpl-new2",
        at: stamp(),
    };
    assert_eq!(
        expand_template(NO_CONTENT, "PICK ME", &vars),
        "T:tpl-split2|tpl-new2|END\n\n\nPICK ME"
    );
}

#[test]
fn the_content_is_not_expanded_and_unknown_variables_stay() {
    let vars = TemplateVars {
        from_title: "a",
        new_title: "b",
        at: stamp(),
    };
    assert_eq!(
        expand_template("{{content}} {{title}} {{date}}", "{{fromTitle}}", &vars),
        "{{fromTitle}} {{title}} {{date}}"
    );
}

#[derive(Clone, Copy)]
enum MarkdownLinks {
    On,
    Off,
}

fn opts(replacement: Replacement, markdown_links: MarkdownLinks) -> ExtractOptions<'static> {
    ExtractOptions {
        replacement,
        link: LinkOptions {
            format: LinkFormat::Shortest,
            markdown_links: matches!(markdown_links, MarkdownLinks::On),
        },
        template: None,
    }
}

#[test]
fn a_split_leaves_a_link_an_embed_or_nothing_in_the_vaults_link_format() {
    let index = index();
    let source_text = "before\nPICK ME\nafter\n";
    let cases = [
        (
            "s-link-wiki.md",
            "new-link-wiki.md",
            Replacement::Link,
            false,
            "before\n[[new-link-wiki]]\nafter\n",
        ),
        (
            "s-embed-wiki.md",
            "new-embed-wiki.md",
            Replacement::Embed,
            false,
            "before\n![[new-embed-wiki]]\nafter\n",
        ),
        (
            "s-none-wiki.md",
            "new-none-wiki.md",
            Replacement::None,
            false,
            "before\n\nafter\n",
        ),
        (
            "s-link-md.md",
            "new-link-md.md",
            Replacement::Link,
            true,
            "before\n[new-link-md](new-link-md.md)\nafter\n",
        ),
        (
            "s-embed-md.md",
            "new-embed-md.md",
            Replacement::Embed,
            true,
            "before\n![new-embed-md](new-embed-md.md)\nafter\n",
        ),
    ];
    for (from, to, replacement, markdown, after) in cases {
        let plan = plan_extract(
            &path(from),
            source_text,
            7..14,
            &path(to),
            None,
            Placement::Append,
            &index,
            &opts(
                replacement,
                if markdown {
                    MarkdownLinks::On
                } else {
                    MarkdownLinks::Off
                },
            ),
        );
        assert_eq!(plan.applied(source_text), after, "{from} -> {to}");
        assert_eq!(plan.target_text, "PICK ME");
        assert_eq!(plan.caret(), 7 + plan.replacement.len());
    }
}

#[test]
fn a_split_into_an_existing_note_joins_it_by_the_merge_rule() {
    let index = index();
    let source_text = "before\nPICK ME\nafter\n";
    let plan = plan_extract(
        &path("s-existing.md"),
        source_text,
        7..14,
        &path("s-existing-target.md"),
        Some("existing target\n"),
        Placement::Append,
        &index,
        &opts(Replacement::Link, MarkdownLinks::Off),
    );
    assert_eq!(plan.target_text, "existing target\n\nPICK ME");
    assert_eq!(
        plan.applied(source_text),
        "before\n[[s-existing-target]]\nafter\n"
    );
}

#[test]
fn a_split_into_a_new_note_goes_through_the_template() {
    let index = index();
    let source_text = "before\nPICK ME\nafter\n";
    for (template, want) in [
        (COMPOSER, "T:tpl-split|tpl-new|2026|PICK ME|END\n"),
        (NO_CONTENT, "T:tpl-split|tpl-new|END\n\n\nPICK ME"),
    ] {
        let mut options = opts(Replacement::Link, MarkdownLinks::Off);
        options.template = Some((template, stamp()));
        let plan = plan_extract(
            &path("tpl-split.md"),
            source_text,
            7..14,
            &path("tpl-new.md"),
            None,
            Placement::Append,
            &index,
            &options,
        );
        assert_eq!(plan.target_text, want);
    }
}

#[test]
fn a_headings_section_runs_to_the_next_heading_of_its_level_or_higher() {
    let nested =
        "# Zulu\ntop body\n## Yankee\nmid body\n### Xray\ndeep body\n## Whiskey\nnext body\n";
    let cases = [
        (
            1,
            "Zulu",
            "[[Zulu]]\n",
            "# Zulu\ntop body\n## Yankee\nmid body\n### Xray\ndeep body\n## Whiskey\nnext body",
        ),
        (
            5,
            "Xray",
            "# Zulu\ntop body\n## Yankee\nmid body\n[[Xray]]\n## Whiskey\nnext body\n",
            "### Xray\ndeep body",
        ),
    ];
    let document = Document::parse(nested, "nested");
    for (line, name, after, new_note) in cases {
        let section = heading_section(nested, &document, line).expect("a heading line");
        assert_eq!(section.name, name);
        let target = format!("{name}.md");
        let plan = plan_extract(
            &path("h.md"),
            nested,
            section.range,
            &path(&target),
            None,
            Placement::Append,
            &index(),
            &opts(Replacement::Link, MarkdownLinks::Off),
        );
        assert_eq!(plan.applied(nested), after, "{name}");
        assert_eq!(plan.target_text, new_note, "{name}");
    }
}

#[test]
fn a_typed_name_takes_the_section_all_the_same() {
    let text = "# Zulu\ntop body\n## Papa\npapa body\n";
    let document = Document::parse(text, "h");
    let section = heading_section(text, &document, 3).expect("a heading line");
    let plan = plan_extract(
        &path("h-new.md"),
        text,
        section.range,
        &path("typed-heading-name.md"),
        None,
        Placement::Append,
        &index(),
        &opts(Replacement::Link, MarkdownLinks::Off),
    );
    assert_eq!(
        plan.applied(text),
        "# Zulu\ntop body\n[[typed-heading-name]]\n"
    );
    assert_eq!(plan.target_text, "## Papa\npapa body");
}

#[test]
fn prompts_and_name_checks_are_obsidians_words() {
    assert_eq!(
        confirmation("Notes/Source.md", "Target.md"),
        "Are you sure you want to merge \u{201c}Source\u{201d} into \
         \u{201c}Target\u{201d}? \u{201c}Source\u{201d} will be deleted."
    );
    assert!(check_name("fine name").is_ok());
    assert_eq!(check_name("a/b"), Err(NAME_ERROR));
    assert_eq!(Replacement::from_config(Some("embed")), Replacement::Embed);
    assert_eq!(Replacement::from_config(Some("bogus")), Replacement::Link);
}

#[test]
fn a_merge_with_a_target_rewrite_uses_the_rewritten_bytes() {
    let rewrites = [Rewrite {
        old_path: "dst.md".into(),
        text: "dst with [[src]]\n".into(),
        links: 1,
    }];
    let plan = plan_merge(
        "src.md",
        "body\n",
        "dst.md",
        "stale\n",
        Placement::Append,
        None,
        &rewrites,
    );
    assert_eq!(plan.target, "dst with [[src]]\n\nbody\n");
    assert_eq!(counts(&rewrites), (1, 1));
}

#[test]
fn a_list_clash_takes_the_union_and_a_scalar_clash_the_source() {
    let target = "---\ntags: [a]\ntitle: dst\n---\nbody\n";
    let source = "---\ntags:\n  - b\ntitle: src\n---\nsrc\n";
    assert_eq!(
        merge_notes(target, source, Placement::Append, &identity),
        "---\ntags:\n  - a\n  - b\ntitle: src\n---\nbody\n\nsrc\n"
    );
    let properties = super::properties::note_properties(target).expect("frontmatter");
    assert_eq!(
        properties
            .get("tags")
            .map(|property| property.value.clone()),
        Some(Value::List(vec!["a".into()]))
    );
}

#[test]
fn a_target_ending_at_its_closing_fence_keeps_it_on_its_own_line() {
    for (source, place) in [
        ("Body", Placement::Append),
        ("Body", Placement::Prepend),
        ("---\nb: 2\n---\nBody", Placement::Append),
        ("---\nb: 2\n---\nBody", Placement::Prepend),
    ] {
        let merged = merge_notes("---\na: 1\n---", source, place, &identity);
        assert!(merged.trim_end().ends_with("---\nBody"), "{merged:?}");
        assert!(note_properties(&merged).is_some_and(|props| props.get("a").is_some()));
    }
    let crlf = merge_notes("---\r\na: 1\r\n---", "Body", Placement::Append, &identity);
    assert_eq!(crlf, "---\r\na: 1\r\n---\r\nBody");
}

#[test]
fn merged_numbers_keep_their_written_text() {
    let source = "---\nversion: 1.10\nid: 12345678901234567890\nbig: 12345678901234567891\n---\n";
    let target = "---\nversion: 2\nbig: 12345678901234567890\n---\n";
    let merged = merge_notes(target, source, Placement::Append, &identity);
    assert_eq!(
        merged,
        "---\nversion: 1.10\nbig: 12345678901234567891\nid: 12345678901234567890\n---\n"
    );
}

#[test]
fn probe_extract_with_rules_keeps_text() {
    let source_text = "intro\n\n---\nMeeting went well.\n---\nafter\n";
    let start = source_text.find("---").expect("rule");
    let end = source_text.find("after").expect("end");
    let plan = plan_extract(
        &path("s.md"),
        source_text,
        start..end,
        &path("t.md"),
        Some("---\ntitle: T\n---\nbody\n"),
        Placement::Append,
        &index(),
        &opts(Replacement::Link, MarkdownLinks::Off),
    );
    assert!(
        plan.target_text.contains("Meeting went well."),
        "target={:?} source={:?}",
        plan.target_text,
        plan.applied(source_text)
    );
}

#[test]
fn merging_a_note_with_empty_properties_keeps_target_values() {
    let target = "---\nstatus: done\ntitle: Target\n---\nbody\n";
    let source = "---\nstatus:\ntitle:\n---\nsource\n";
    let merged = merge_notes(target, source, Placement::Append, &identity);
    let properties = note_properties(&merged).expect("frontmatter");
    assert!(
        properties
            .get("status")
            .is_some_and(|entry| entry.value == Value::Text("done".to_owned())),
        "{merged:?}"
    );
    assert!(
        properties
            .get("title")
            .is_some_and(|entry| entry.value == Value::Text("Target".to_owned())),
        "{merged:?}"
    );
}
