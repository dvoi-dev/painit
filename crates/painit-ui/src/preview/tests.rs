use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::theme::Theme;

use super::parse::{
    atx_heading, is_horizontal_rule, list_marker, list_marker_starts_list, parse_inlines,
};
use super::render::block_section;
use super::{
    EmbedResolver, HtmlStyle, InlineSpan, LineBreaks, LinkHandler, ListItem, ListMarker,
    MarkdownBlock, PropertyDisplay, ReadingOptions, TableAlignment, TaskState, parse_markdown,
    parse_note, render_markdown, render_parsed_markdown_with,
};

struct FixtureResolver;

impl EmbedResolver for FixtureResolver {
    fn resolve(&self, _target: &str) -> Option<String> {
        Some("Note.md".to_owned())
    }

    fn read(&self, _path: &str) -> Option<String> {
        Some("embedded **note**".to_owned())
    }

    fn absolute(&self, _path: &str) -> Option<PathBuf> {
        Some(PathBuf::from("/tmp/image.png"))
    }

    fn render_base_embed(&self, _target: &str, _theme: &Theme) -> Option<gpui::AnyElement> {
        use gpui::{IntoElement as _, ParentElement as _};

        Some(gpui::div().child("base").into_any_element())
    }
}

#[test]
fn headings_and_rules_parse() {
    assert_eq!(atx_heading("## Title"), Some((2, "Title")));
    assert_eq!(atx_heading("#NotAHeading"), None);
    assert!(is_horizontal_rule("---"));
    assert!(is_horizontal_rule("* * *"));
    assert!(!is_horizontal_rule("--"));
}

#[test]
fn top_level_thematic_break_offsets_follow_the_parser() {
    let source = "# One\n---\n\nText\n---\n\n```\n---\n```\n\n<div>\n---\n</div>\n\n> ---\n";
    let parsed = parse_markdown(source);
    let breaks = parsed.thematic_break_offsets();
    assert_eq!(breaks.len(), 1, "{parsed:?}");
    assert_eq!(
        breaks
            .first()
            .and_then(|offset| source.get(*offset..offset.saturating_add(3))),
        Some("---")
    );

    let frontmatter = "---\ntitle: x\n---\n# One\n---\n";
    let parsed = parse_markdown(frontmatter);
    let heading = frontmatter.find("# One\n").unwrap_or_default();
    assert_eq!(
        parsed.thematic_break_offsets(),
        &[heading.saturating_add("# One\n".len())]
    );
}

#[test]
fn closing_fences_follow_length_and_trailing_text_rules() {
    let source = "````\n---\n```\n---\n````\n\n```\n``` not a close\n---\n```\n";
    let parsed = parse_markdown(source);
    assert!(parsed.thematic_break_offsets().is_empty(), "{parsed:?}");
    assert!(
        !parsed
            .blocks()
            .iter()
            .any(|block| matches!(block, MarkdownBlock::HorizontalRule)),
        "{parsed:?}"
    );
}

#[test]
fn list_markers_parse() {
    assert_eq!(list_marker("- item"), Some((ListMarker::Unordered, "item")));
    assert_eq!(
        list_marker("3. item"),
        Some((ListMarker::Ordered(3), "item"))
    );
    assert_eq!(list_marker("plain"), None);
    assert_eq!(list_marker("+1. item"), None);
}

#[test]
fn only_number_one_or_unordered_can_start_or_interrupt_lists() {
    assert!(list_marker_starts_list("1. item"));
    assert!(list_marker_starts_list("- item"));
    assert!(!list_marker_starts_list("2026. not a list"));
}

#[test]
fn year_at_block_start_and_mid_paragraph_stays_paragraph() {
    let block_start = parse_markdown("2026. was a year\n");
    assert_eq!(
        block_start.blocks(),
        &[
            MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Text("2026. was a year".to_owned())],
            },
            MarkdownBlock::Blank,
        ]
    );

    let mid_paragraph = parse_markdown("In\n2026. was a year\n");
    assert_eq!(
        mid_paragraph.blocks(),
        &[
            MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Text("In 2026. was a year".to_owned())],
            },
            MarkdownBlock::Blank,
        ]
    );

    let ordered = parse_markdown("1. first\n2. second\n");
    assert_eq!(
        ordered.blocks(),
        &[
            MarkdownBlock::List {
                items: vec![
                    ListItem {
                        marker: ListMarker::Ordered(1),
                        indent_level: 0,
                        line: 1,
                        task: None,
                        inlines: vec![InlineSpan::Text("first".to_owned())],
                    },
                    ListItem {
                        marker: ListMarker::Ordered(2),
                        indent_level: 0,
                        line: 2,
                        task: None,
                        inlines: vec![InlineSpan::Text("second".to_owned())],
                    },
                ],
            },
            MarkdownBlock::Blank,
        ]
    );
}

#[test]
fn inline_code_keeps_wikilinks_literal_regardless_of_position() {
    assert_eq!(
        parse_inlines("`[[x]]`"),
        vec![InlineSpan::Code("[[x]]".to_owned())]
    );
    assert_eq!(
        parse_inlines("foo `[[x]]` bar"),
        vec![
            InlineSpan::Text("foo ".to_owned()),
            InlineSpan::Code("[[x]]".to_owned()),
            InlineSpan::Text(" bar".to_owned()),
        ]
    );
    assert_eq!(
        parse_inlines("`code` [[link|Label]]"),
        vec![
            InlineSpan::Code("code".to_owned()),
            InlineSpan::Text(" ".to_owned()),
            InlineSpan::WikiLink {
                target: "link".to_owned(),
                label: "Label".to_owned(),
            },
        ]
    );
    assert_eq!(
        parse_inlines("**bold** and *italic* then [[target]]"),
        vec![
            InlineSpan::Bold("bold".to_owned()),
            InlineSpan::Text(" and ".to_owned()),
            InlineSpan::Italic("italic".to_owned()),
            InlineSpan::Text(" then ".to_owned()),
            InlineSpan::WikiLink {
                target: "target".to_owned(),
                label: "target".to_owned(),
            },
        ]
    );
    assert_eq!(
        parse_inlines("2 * 3 and [[link]]"),
        vec![
            InlineSpan::Text("2 * 3 and ".to_owned()),
            InlineSpan::WikiLink {
                target: "link".to_owned(),
                label: "link".to_owned(),
            },
        ]
    );
}

#[test]
fn frontmatter_and_bom_are_stripped_before_parsing_blocks() {
    let source = "\u{feff}---\ntitle: Test\n---\n# Heading\n> Quoted\n\n```rust\nlet x = 1;\n```\n";
    let parsed = parse_markdown(source);
    assert_eq!(
        parsed.blocks(),
        &[
            MarkdownBlock::Heading {
                level: 1,
                inlines: vec![InlineSpan::Text("Heading".to_owned())],
            },
            MarkdownBlock::Blockquote {
                inlines: vec![InlineSpan::Text("Quoted".to_owned())],
            },
            MarkdownBlock::Blank,
            MarkdownBlock::CodeBlock {
                language: Some("rust".to_owned()),
                lines: vec!["let x = 1;".to_owned()],
            },
            MarkdownBlock::Blank,
        ]
    );
}

#[test]
fn nested_lists_and_checkboxes_preserve_indentation_levels() {
    let source = "- [ ] root\n  - [x] child\n    * grandchild\n\t- tab child\n";
    let parsed = parse_markdown(source);
    assert_eq!(
        parsed.blocks(),
        &[
            MarkdownBlock::List {
                items: vec![
                    ListItem {
                        marker: ListMarker::Unordered,
                        indent_level: 0,
                        line: 1,
                        task: Some(TaskState::Unchecked),
                        inlines: vec![InlineSpan::Text("root".to_owned())],
                    },
                    ListItem {
                        marker: ListMarker::Unordered,
                        indent_level: 1,
                        line: 2,
                        task: Some(TaskState::Checked),
                        inlines: vec![InlineSpan::Text("child".to_owned())],
                    },
                    ListItem {
                        marker: ListMarker::Unordered,
                        indent_level: 2,
                        line: 3,
                        task: None,
                        inlines: vec![InlineSpan::Text("grandchild".to_owned())],
                    },
                    ListItem {
                        marker: ListMarker::Unordered,
                        indent_level: 2,
                        line: 4,
                        task: None,
                        inlines: vec![InlineSpan::Text("tab child".to_owned())],
                    },
                ],
            },
            MarkdownBlock::Blank,
        ]
    );
}

#[test]
fn task_items_carry_their_source_line_and_toggle_target() {
    let parsed = parse_markdown("---\ntitle: x\n---\n- [ ] task\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::List { .. })
    ));
    let Some(MarkdownBlock::List { items }) = parsed.blocks().first() else {
        return;
    };
    let Some(item) = items.first() else {
        return;
    };
    assert_eq!(item.line, 4);
    let target = format!("{}{}", super::TASK_TOGGLE_PREFIX, item.line);
    let line_of = |target: &str| super::task_toggle(target).map(|task| task.line);
    assert_eq!(line_of(&target), Some(4));
    assert_eq!(line_of("Note.md"), None);
}

#[test]
fn comments_are_hidden_but_code_is_literal() {
    let parsed = parse_markdown("a %% hidden %% b\n\n```\n%% code %%\n```\n");
    assert_eq!(
        parsed.blocks(),
        &[
            MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Text("a  b".to_owned())],
            },
            MarkdownBlock::Blank,
            MarkdownBlock::CodeBlock {
                language: None,
                lines: vec!["%% code %%".to_owned()],
            },
            MarkdownBlock::Blank,
        ]
    );
}

#[test]
fn a_code_fence_inside_a_comment_stays_hidden() {
    let parsed = parse_markdown("%%\n```\nsecret\n```\n%%\n");
    assert!(
        !parsed
            .blocks()
            .iter()
            .any(|block| matches!(block, MarkdownBlock::CodeBlock { .. })),
        "{:?}",
        parsed.blocks()
    );
    assert!(!format!("{:?}", parsed.blocks()).contains("secret"));
}

#[test]
fn comments_span_lines_and_leave_code_spans_alone() {
    assert_eq!(
        parse_markdown("before %% hidden\nstill hidden %% after\n").blocks(),
        &[
            MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Text("before after".to_owned())],
            },
            MarkdownBlock::Blank,
        ]
    );
    assert_eq!(
        parse_markdown("a %%x%% b %%y%% c\n").blocks(),
        &[
            MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Text("a  b  c".to_owned())],
            },
            MarkdownBlock::Blank,
        ]
    );
    assert_eq!(
        parse_markdown("`a %% b` %%c%%\n").blocks(),
        &[
            MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Code("a %% b".to_owned())],
            },
            MarkdownBlock::Blank,
        ]
    );
}

#[test]
fn callouts_carry_fold_and_nested_blocks() {
    let parsed = parse_markdown("> [!tip]- Read me\n> Body text\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::Callout { fold: Some(_), .. })
    ));
}

#[test]
fn heading_and_inline_callouts_parse_into_their_formats() {
    let parsed = parse_markdown(
        "## [!tip] Heading callout\n\nText [!note] and [!warning|pink]{Watch out} end.\n",
    );
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::CalloutHeading {
            level: 2,
            type_name,
            metadata,
            title,
        }) if type_name == "tip"
            && metadata.is_empty()
            && title == &[InlineSpan::Text("Heading callout".to_owned())]
    ));
    assert!(
        matches!(
            parsed.blocks().get(2),
            Some(MarkdownBlock::Paragraph { .. })
        ),
        "paragraph expected"
    );
    let Some(MarkdownBlock::Paragraph { inlines }) = parsed.blocks().get(2) else {
        return;
    };
    assert!(inlines.iter().any(|span| matches!(
        span,
        InlineSpan::Callout { type_name, text, .. }
            if type_name == "note" && text.is_empty()
    )));
    assert!(inlines.iter().any(|span| matches!(
        span,
        InlineSpan::Callout { type_name, metadata, text }
            if type_name == "warning" && metadata == &["pink".to_owned()] && text == "Watch out"
    )));
}

#[test]
fn block_callouts_carry_metadata_words() {
    let parsed = parse_markdown("> [!note|pink] Colored\n> Body\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::Callout { type_name, metadata, title, .. })
            if type_name == "note" && metadata == &["pink".to_owned()] && title == "Colored"
    ));
}

#[test]
fn callout_marker_followed_by_link_syntax_stays_a_link() {
    let parsed = parse_markdown("[!note](https://example.com)\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::Paragraph { inlines })
            if inlines
                == &[InlineSpan::Link {
                    text: "!note".to_owned(),
                    url: "https://example.com".to_owned(),
                }]
    ));
}

#[test]
fn preview_uses_configured_callout_registry() {
    let mut config = painit_core::callouts::CalloutConfig::default();
    config
        .upsert_definition(painit_core::callouts::CalloutDefinition {
            id: "comic".to_owned(),
            name: "Comic".to_owned(),
            aliases: vec!["fun".to_owned()],
            palette: "#ea580c".to_owned(),
            icon: "sparkles".to_owned(),
            formats: painit_core::callouts::CalloutFormats::default(),
        })
        .expect("valid definition");
    let parsed = super::parse_note_with_callouts(
        "Hi [!comic]{Fun}",
        ReadingOptions::default(),
        std::sync::Arc::new(config.registry()),
    );
    let resolved = parsed.callouts().resolve("fun", &[]);
    assert_eq!(resolved.definition_id, "comic");
    assert_eq!(resolved.colors.accent, "#ea580c");
}

#[test]
fn tables_parse_header_alignment_and_rows() {
    let parsed = parse_markdown("| A | B |\n|---|--:|\n| 1 | 2 |\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::Table { .. })
    ));
    let Some(MarkdownBlock::Table {
        alignments, rows, ..
    }) = parsed.blocks().first()
    else {
        return;
    };
    assert_eq!(alignments, &[TableAlignment::None, TableAlignment::Right]);
    assert_eq!(rows.len(), 1);
}

#[test]
fn footnote_references_are_numbered_and_definitions_gathered() {
    let parsed = parse_markdown("Text[^a]\n\n[^a]: note\n");
    assert_eq!(
        parsed.blocks().last(),
        Some(&MarkdownBlock::Footnotes {
            notes: vec![super::Footnote {
                number: 1,
                label: "a".to_owned(),
                line: 3,
                blocks: vec![MarkdownBlock::Paragraph {
                    inlines: vec![InlineSpan::Text("note".to_owned())],
                }],
            }],
        })
    );
}

#[test]
fn footnote_summaries_follow_first_reference_and_flatten_markup() {
    let parsed = parse_markdown(
        "Text[^b] and[^a].\n\n[^a]: **Second** with [[Note|alias]] and `code`.\n[^b]: First\n    continued\n[^orphan]: Never referenced\n",
    );
    let summaries = parsed.footnote_summaries();
    assert_eq!(summaries.len(), 3);
    assert_eq!(
        summaries
            .iter()
            .map(|summary| (summary.number, summary.label.as_str(), summary.line))
            .collect::<Vec<_>>(),
        vec![(1, "b", 4), (2, "a", 3), (3, "orphan", 6)]
    );
    assert_eq!(
        summaries
            .iter()
            .map(|summary| summary.text.as_str())
            .collect::<Vec<_>>(),
        vec![
            "First continued",
            "Second with alias and code.",
            "Never referenced"
        ]
    );
}

#[test]
fn inline_embeds_consume_their_closing_delimiters() {
    assert_eq!(
        parse_inlines("![[note]] tail"),
        vec![
            InlineSpan::Embed(super::Embed {
                target: "note".to_owned(),
                label: None,
                image: false,
                width: None,
                height: None,
            }),
            InlineSpan::Text(" tail".to_owned()),
        ]
    );
    assert_eq!(
        parse_inlines("![alt](image.png) tail"),
        vec![
            InlineSpan::Embed(super::Embed {
                target: "image.png".to_owned(),
                label: Some("alt".to_owned()),
                image: true,
                width: None,
                height: None,
            }),
            InlineSpan::Text(" tail".to_owned()),
        ]
    );
    assert_eq!(
        parse_inlines("![[image.png|alt|300x200]]"),
        vec![InlineSpan::Embed(super::Embed {
            target: "image.png".to_owned(),
            label: Some("alt".to_owned()),
            image: true,
            width: Some(300.0),
            height: Some(200.0),
        })]
    );
}

#[test]
fn standard_links_consume_their_closing_delimiters() {
    assert_eq!(
        parse_inlines("[text](https://example.com) after"),
        vec![
            InlineSpan::Link {
                text: "text".to_owned(),
                url: "https://example.com".to_owned(),
            },
            InlineSpan::Text(" after".to_owned()),
        ]
    );
}

#[test]
fn wikilink_subpaths_render_as_paths() {
    assert_eq!(
        parse_inlines("[[Note#Heading]]"),
        vec![InlineSpan::WikiLink {
            target: "Note#Heading".to_owned(),
            label: "Note > Heading".to_owned(),
        }]
    );
    assert_eq!(
        parse_inlines("[[Note#Heading|Alias]]"),
        vec![InlineSpan::WikiLink {
            target: "Note#Heading".to_owned(),
            label: "Alias".to_owned(),
        }]
    );
}

#[test]
fn highlights_tags_and_block_refs_parse() {
    assert_eq!(
        parse_inlines("==🔴red== #tag ((block-a))"),
        vec![
            InlineSpan::Highlight {
                text: "red".to_owned(),
                color: Some(painit_core::markdown::HighlightColor::Red),
            },
            InlineSpan::Text(" ".to_owned()),
            InlineSpan::Tag("#tag".to_owned()),
            InlineSpan::Text(" ".to_owned()),
            InlineSpan::BlockRef("block-a".to_owned()),
        ]
    );
    assert_eq!(
        parse_inlines("C# and snake_case"),
        vec![InlineSpan::Text("C# and snake_case".to_owned())]
    );
    assert_eq!(
        parse_inlines("#café and #日本語"),
        vec![
            InlineSpan::Tag("#café".to_owned()),
            InlineSpan::Text(" and ".to_owned()),
            InlineSpan::Tag("#日本語".to_owned()),
        ]
    );
    assert_eq!(
        parse_inlines("#123 #🔥 foo/#bar"),
        vec![
            InlineSpan::Text("#123 ".to_owned()),
            InlineSpan::Tag("#🔥".to_owned()),
            InlineSpan::Text(" foo/#bar".to_owned()),
        ]
    );
}

#[test]
fn trailing_block_ref_is_split_from_the_paragraph() {
    assert_eq!(
        parse_inlines("body ^block-id"),
        vec![InlineSpan::Text("body ^block-id".to_owned())]
    );
    let math = parse_markdown("x^2\n");
    assert_eq!(
        math.blocks().first(),
        Some(&MarkdownBlock::Paragraph {
            inlines: vec![InlineSpan::Text("x^2".to_owned())],
        })
    );
    let parsed = parse_markdown("body ^block-id\n");
    assert_eq!(
        parsed.blocks().first(),
        Some(&MarkdownBlock::Paragraph {
            inlines: vec![
                InlineSpan::Text("body".to_owned()),
                InlineSpan::BlockRef("block-id".to_owned()),
            ],
        })
    );
}

#[test]
fn nested_callouts_get_distinct_fold_ids() {
    let parsed = parse_markdown("> [!note] Outer\n> > [!tip] Inner\n> > body\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::Callout { .. })
    ));
    let Some(MarkdownBlock::Callout {
        index: outer,
        blocks,
        ..
    }) = parsed.blocks().first()
    else {
        return;
    };
    assert!(matches!(
        blocks.first(),
        Some(MarkdownBlock::Callout { .. })
    ));
    let Some(MarkdownBlock::Callout { index: inner, .. }) = blocks.first() else {
        return;
    };
    assert_ne!(outer, inner);
}

#[test]
fn inline_code_keeps_comment_syntax_literal() {
    assert_eq!(
        parse_markdown("`%%x%%` and %%hidden%%\n").blocks(),
        &[
            MarkdownBlock::Paragraph {
                inlines: vec![
                    InlineSpan::Code("%%x%%".to_owned()),
                    InlineSpan::Text(" and".to_owned()),
                ],
            },
            MarkdownBlock::Blank,
        ]
    );
}

#[test]
fn inline_and_display_math_keep_their_tex() {
    assert_eq!(
        parse_inlines("$x^2$ and $$y+1$$ and cost $5 or $6"),
        vec![
            InlineSpan::Math {
                tex: "x^2".to_owned(),
                display: false,
            },
            InlineSpan::Text(" and ".to_owned()),
            InlineSpan::Math {
                tex: "y+1".to_owned(),
                display: true,
            },
            InlineSpan::Text(" and cost $5 or $6".to_owned()),
        ]
    );
    let parsed = parse_markdown("$$\na + b\n$$\n");
    assert_eq!(
        parsed.blocks().first(),
        Some(&MarkdownBlock::Math {
            tex: "a + b".to_owned(),
        })
    );
}

#[test]
fn unreferenced_footnotes_are_numbered_after_referenced_ones() {
    let parsed = parse_markdown("Text[^b]\n\n[^b]: second\n[^a]: first\n");
    assert!(matches!(
        parsed.blocks().last(),
        Some(MarkdownBlock::Footnotes { .. })
    ));
    let Some(MarkdownBlock::Footnotes { notes }) = parsed.blocks().last() else {
        return;
    };
    assert_eq!(notes.len(), 2);
    let Some(first) = notes.first() else {
        return;
    };
    let Some(second) = notes.get(1) else {
        return;
    };
    assert_eq!(first.label, "b");
    assert_eq!(first.number, 1);
    assert_eq!(second.label, "a");
    assert_eq!(second.number, 2);
}

#[test]
fn block_embeds_select_only_the_referenced_block() {
    let parsed = parse_markdown("first ^one\n\nsecond\n");
    let selected = block_section(parsed.blocks(), "one");
    assert_eq!(selected.len(), 1);
    assert!(matches!(
        selected.first(),
        Some(MarkdownBlock::Paragraph { .. })
    ));
}

#[test]
fn every_rendered_block_kind_builds_without_a_window() {
    let source = "\
# Heading

Paragraph with **bold**, *italic*, ~~gone~~, `code`, ==🟢green==, #tag,
[[Note#Heading|Alias]], [link](https://example.com), [^a], and ((block)).

> [!tip]- Callout
> Nested **body**.

| Left | Right |
|:-----|------:|
| 1 | 2 |

- [x] done
- [ ] todo

![[Note]]

![[Table.base]]

![alt](image.png)

```rust
fn main() {}
```

[^a]: Footnote body.
";
    let parsed = parse_markdown(source);
    let theme = Theme::default();
    let handler: super::LinkHandler = Rc::new(|_target, _app| {});
    let _ = super::render_parsed_markdown_scaled(&parsed, &theme, 16.0, &handler);
    let _ = super::render_parsed_markdown_with(&parsed, &theme, 16.0, &handler, &FixtureResolver);
    let _ = super::render_hover_preview("Note", &parse_markdown(source), &theme, 16.0, &handler);
}

#[test]
fn base_embeds_are_collected_from_nested_blocks() {
    let parsed = parse_markdown("![[Table.base]]\n\n> [!note]\n> ![[Other.base]]\n");
    assert_eq!(
        parsed.base_embed_targets(),
        vec!["Table.base".to_owned(), "Other.base".to_owned()]
    );
}

#[test]
fn contiguous_non_space_inline_tokens_cluster_with_adjacent_punctuation() {
    use super::render::{InlineToken, SpaceEdge, group_inline_clusters};

    let token = |label: &'static str| InlineToken {
        item: label,
        start: if label.starts_with(char::is_whitespace) {
            SpaceEdge::Space
        } else {
            SpaceEdge::None
        },
        end: if label.ends_with(char::is_whitespace) {
            SpaceEdge::Space
        } else {
            SpaceEdge::None
        },
    };

    let clusters = group_inline_clusters(vec![token("See "), token("Alpha"), token(".")]);
    assert_eq!(clusters, vec![vec!["See "], vec!["Alpha", "."]]);

    let broken =
        group_inline_clusters(vec![token("a"), InlineToken::separate("break"), token("b")]);
    assert_eq!(broken, vec![vec!["a"], vec!["break"], vec!["b"]]);

    let wrapped = group_inline_clusters(vec![
        token("("),
        token("Alpha"),
        token("), "),
        token("next"),
    ]);
    assert_eq!(wrapped, vec![vec!["(", "Alpha", "), "], vec!["next"]]);
}

#[test]
fn styled_text_splits_into_word_tokens_so_cells_can_wrap_it() {
    use super::render::{InlineToken, SpaceEdge, push_words};

    let mut tokens: Vec<InlineToken<String>> = Vec::new();
    push_words(&mut tokens, "VS-Basismodul & Scope", str::to_owned);
    let words: Vec<&str> = tokens.iter().map(|token| token.item.as_str()).collect();
    assert_eq!(words, vec!["VS-Basismodul ", "& ", "Scope"]);
    assert_eq!(
        tokens.first().map(|token| token.end),
        Some(SpaceEdge::Space)
    );
    assert_eq!(tokens.get(2).map(|token| token.end), Some(SpaceEdge::None));
}

#[test]
fn html_inline_tags_styles_and_images_parse() {
    let spans = parse_inlines(
        r#"a <sup>2</sup> <sub>x</sub> <small>tiny</small> <span style="color:red;font-weight:bold">red</span> <img src="pic.png" alt="pic">"#,
    );
    assert!(matches!(spans.first(), Some(InlineSpan::Text(text)) if text == "a "));
    assert!(spans.iter().any(|span| matches!(
        span,
        InlineSpan::Html { style, children }
            if style.sup && children == &[InlineSpan::Text("2".to_owned())]
    )));
    assert!(spans.iter().any(|span| matches!(
        span,
        InlineSpan::Html { style, children }
            if style.sub && children == &[InlineSpan::Text("x".to_owned())]
    )));
    assert!(spans.iter().any(|span| matches!(
        span,
        InlineSpan::Html { style, children }
            if style.small && children == &[InlineSpan::Text("tiny".to_owned())]
    )));
    assert!(spans.iter().any(|span| matches!(
        span,
        InlineSpan::Html { style, children }
            if style.bold
                && style.color.as_deref() == Some("red")
                && children == &[InlineSpan::Text("red".to_owned())]
    )));
    assert!(spans.iter().any(|span| matches!(
        span,
        InlineSpan::Image { src, alt, .. } if src == "pic.png" && alt == "pic"
    )));
}

#[test]
fn html_blocks_details_pre_div_and_table_parse() {
    let source = "<details open><summary>More</summary>\n\nBody **bold**\n</details>\n\n<pre>a  b\nc</pre>\n\n<div>hello</div>\n";
    let parsed = parse_markdown(source);
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::Details { open: true, summary, blocks, .. })
            if summary == &[InlineSpan::Text("More".to_owned())]
                && !blocks.is_empty()
    ));
    assert!(parsed.blocks().iter().any(|block| matches!(
        block,
        MarkdownBlock::Preformatted { text } if text == "a  b\nc"
    )));
    assert!(parsed.blocks().iter().any(|block| matches!(
        block,
        MarkdownBlock::HtmlBlock { blocks }
            if blocks.iter().any(|block| matches!(
                block,
                MarkdownBlock::Paragraph { inlines }
                    if inlines == &[InlineSpan::Text("hello".to_owned())]
            ))
    )));

    let table = "<table>\n<caption>Title</caption>\n<tr><th colspan=\"2\">Head</th></tr>\n<tr><td rowspan=\"2\">1</td><td align=\"right\">2</td></tr>\n</table>\n";
    let parsed = parse_markdown(table);
    let Some(MarkdownBlock::HtmlTable { caption, rows }) = parsed.blocks().first() else {
        return;
    };
    assert_eq!(caption, &Some(vec![InlineSpan::Text("Title".to_owned())]));
    assert_eq!(rows.len(), 2);
    let first = rows.first().expect("the first HTML table row");
    let head = first.cells.first().expect("the header cell");
    assert_eq!(head.colspan, 2);
    assert!(head.header);
    let second = rows.get(1).expect("the second HTML table row");
    let first_cell = second.cells.first().expect("the rowspan cell");
    assert_eq!(first_cell.rowspan, 2);
    let second_cell = second.cells.get(1).expect("the aligned cell");
    assert_eq!(second_cell.alignment, TableAlignment::Right);
}

#[test]
fn identical_details_blocks_fold_apart() {
    let source = "<details><summary>More</summary>\n\nBody\n</details>\n\n<details><summary>More</summary>\n\nBody\n</details>\n";
    let parsed = parse_markdown(source);
    let ordinals: Vec<usize> = parsed
        .blocks()
        .iter()
        .filter_map(|block| match block {
            MarkdownBlock::Details { index, .. } => Some(*index),
            _ => None,
        })
        .collect();
    assert_eq!(ordinals.len(), 2, "two details blocks parse: {ordinals:?}");
    let [first, second] = ordinals.as_slice() else {
        unreachable!("the length is checked above");
    };
    assert_ne!(
        first, second,
        "identical details blocks must not share a fold key"
    );
}

#[test]
fn nested_inline_html_tags_close_by_depth_and_keep_following_text() {
    let bold = || HtmlStyle {
        bold: true,
        ..HtmlStyle::default()
    };
    assert_eq!(
        parse_inlines("<b>outer <b>inner</b> tail</b> after"),
        vec![
            InlineSpan::Html {
                style: bold(),
                children: vec![
                    InlineSpan::Text("outer ".to_owned()),
                    InlineSpan::Html {
                        style: bold(),
                        children: vec![InlineSpan::Text("inner".to_owned())],
                    },
                    InlineSpan::Text(" tail".to_owned()),
                ],
            },
            InlineSpan::Text(" after".to_owned()),
        ]
    );
}

#[test]
fn inline_html_closing_tags_must_match_the_opened_name() {
    let bold = HtmlStyle {
        bold: true,
        ..HtmlStyle::default()
    };
    assert_eq!(
        parse_inlines("<b>bold</br> still</b> after"),
        vec![
            InlineSpan::Html {
                style: bold,
                children: vec![InlineSpan::Text("bold</br> still".to_owned())],
            },
            InlineSpan::Text(" after".to_owned()),
        ]
    );
}

#[test]
fn nested_same_name_html_blocks_match_depth_and_keep_trailing_text() {
    let parsed = parse_markdown("<div>\n<div>inner</div>\n</div> after\n\nlater\n");
    assert!(
        matches!(
            parsed.blocks().first(),
            Some(MarkdownBlock::HtmlBlock { blocks })
                if blocks.iter().any(|block| matches!(
                    block,
                    MarkdownBlock::HtmlBlock { blocks }
                        if blocks.iter().any(|inner| matches!(
                            inner,
                            MarkdownBlock::Paragraph { inlines }
                                if inlines == &[InlineSpan::Text("inner".to_owned())]
                        ))
                ))
        ),
        "{parsed:?}"
    );
    let paragraphs: Vec<&[InlineSpan]> = parsed
        .blocks()
        .iter()
        .filter_map(|block| match block {
            MarkdownBlock::Paragraph { inlines } => Some(inlines.as_slice()),
            _ => None,
        })
        .collect();
    let text = |value: &str| [InlineSpan::Text(value.to_owned())];
    assert!(
        paragraphs
            .iter()
            .any(|inlines| *inlines == &text("after")[..]),
        "{parsed:?}"
    );
    assert!(
        paragraphs
            .iter()
            .any(|inlines| *inlines == &text("later")[..]),
        "{parsed:?}"
    );
}

#[test]
fn trailing_text_after_a_closing_tag_is_following_content() {
    let parsed = parse_markdown("<div>hello</div> after\n");
    assert_eq!(
        parsed.blocks(),
        &[
            MarkdownBlock::HtmlBlock {
                blocks: vec![MarkdownBlock::Paragraph {
                    inlines: vec![InlineSpan::Text("hello".to_owned())],
                }],
            },
            MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Text("after".to_owned())],
            },
            MarkdownBlock::Blank,
        ],
        "{parsed:?}"
    );
}

#[test]
fn setext_headings_custom_task_boxes_and_autolinks_parse() {
    let parsed = parse_markdown("Title\n=====\n\nSub\n---\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::Heading { level: 1, inlines })
            if inlines == &[InlineSpan::Text("Title".to_owned())]
    ));
    assert!(parsed.blocks().iter().any(|block| matches!(
        block,
        MarkdownBlock::Heading { level: 2, inlines }
            if inlines == &[InlineSpan::Text("Sub".to_owned())]
    )));

    let parsed = parse_markdown("- [?] question\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::List { items })
            if matches!(items.first().and_then(|item| item.task), Some(TaskState::Custom('?')))
    ));

    assert_eq!(
        parse_inlines("see https://example.com/a_b?q=1."),
        vec![
            InlineSpan::Text("see ".to_owned()),
            InlineSpan::Link {
                text: "https://example.com/a_b?q=1".to_owned(),
                url: "https://example.com/a_b?q=1".to_owned(),
            },
            InlineSpan::Text(".".to_owned()),
        ]
    );
    assert_eq!(
        parse_inlines("mail a.b+c@example.com now"),
        vec![
            InlineSpan::Text("mail ".to_owned()),
            InlineSpan::Link {
                text: "a.b+c@example.com".to_owned(),
                url: "mailto:a.b+c@example.com".to_owned(),
            },
            InlineSpan::Text(" now".to_owned()),
        ]
    );
}

#[test]
fn emphasis_and_backtick_edges_parse() {
    assert_eq!(
        parse_inlines("``a ` b``"),
        vec![InlineSpan::Code("a ` b".to_owned())]
    );
    assert_eq!(
        parse_inlines("`  x  `"),
        vec![InlineSpan::Code(" x ".to_owned())]
    );
    assert_eq!(
        parse_inlines("a_b_c"),
        vec![InlineSpan::Text("a_b_c".to_owned())]
    );
    assert_eq!(
        parse_inlines("*a *"),
        vec![InlineSpan::Text("*a *".to_owned())]
    );
    assert_eq!(
        parse_inlines("\\*not italic\\*"),
        vec![InlineSpan::Text("*not italic*".to_owned())]
    );
}

#[test]
fn hostile_nesting_is_cut_off_instead_of_overflowing_the_stack() {
    let nested = |open: &str, close: &str, count: usize| {
        format!("{}x{}\n", open.repeat(count), close.repeat(count))
    };
    let handler: LinkHandler = Rc::new(|_, _| {});
    let theme = Theme::default();
    let tags = (0..2_000).map(|n| format!("<x{n}>")).collect::<Vec<_>>();
    let closers = (0..2_000)
        .rev()
        .map(|n| format!("</x{n}>"))
        .collect::<Vec<_>>();
    for source in [
        nested("<div>", "</div>", 5_000),
        nested("<details>", "</details>", 5_000),
        nested("<b>", "</b>", 5_000),
        format!("{}x{}", tags.concat(), closers.concat()),
        format!("{} [!note] deep\n", ">".repeat(20_000)),
        "<table><tr><td colspan=\"1000000000000\" rowspan=\"1000000000000\">x</td></tr></table>"
            .to_owned(),
    ] {
        let _element = render_markdown(&source, &theme, &handler);
    }
}

#[test]
fn indented_html_blocks_keep_their_text() {
    for source in ["  <p>hello</p>", "   <div>hello</div>"] {
        let parsed = parse_markdown(source);
        assert!(
            parsed.blocks().iter().any(|block| matches!(
                block,
                MarkdownBlock::HtmlBlock { blocks }
                    if blocks.iter().any(|block| matches!(
                        block,
                        MarkdownBlock::Paragraph { inlines }
                            if inlines == &[InlineSpan::Text("hello".to_owned())]
                    ))
            )),
            "{source}: {parsed:?}"
        );
    }
}

/// Every note embeds itself and its neighbours many times.
#[derive(Default)]
struct TangledVault {
    reads: Cell<usize>,
}

impl EmbedResolver for TangledVault {
    fn resolve(&self, target: &str) -> Option<String> {
        Some(target.to_owned())
    }

    fn read(&self, _path: &str) -> Option<String> {
        self.reads.set(self.reads.get() + 1);
        Some("![[a]]\n\n![[b]]\n\n![[c]]\n\n![[d]]\n\n".repeat(20))
    }

    fn absolute(&self, _path: &str) -> Option<std::path::PathBuf> {
        None
    }
}

#[test]
fn embeds_that_include_each_other_stop() {
    let handler: LinkHandler = Rc::new(|_, _| {});
    let theme = Theme::default();
    let vault = TangledVault::default();
    let parsed = parse_markdown(&"![[a]]\n\n".repeat(50));
    let _element = render_parsed_markdown_with(&parsed, &theme, 16.0, &handler, &vault);
    assert_eq!(vault.reads.get(), 200);
}

fn paragraph(source: &str, line_breaks: LineBreaks) -> Vec<InlineSpan> {
    let options = ReadingOptions {
        line_breaks,
        ..ReadingOptions::default()
    };
    match parse_note(source, options).blocks().first() {
        Some(MarkdownBlock::Paragraph { inlines } | MarkdownBlock::Blockquote { inlines }) => {
            inlines.clone()
        }
        _ => Vec::new(),
    }
}

#[test]
fn line_breaks_follow_the_setting() {
    let text = |text: &str| InlineSpan::Text(text.to_owned());
    let broken = [text("one"), InlineSpan::LineBreak, text("two")];
    assert_eq!(paragraph("one\ntwo", LineBreaks::Join), [text("one two")]);
    assert_eq!(paragraph("one\ntwo", LineBreaks::Keep), broken);
    assert_eq!(paragraph("> one\n> two", LineBreaks::Keep), broken);
    for hard in ["one  \ntwo", "one\\\ntwo"] {
        assert_eq!(paragraph(hard, LineBreaks::Join), broken);
    }
    assert_eq!(paragraph("one\\", LineBreaks::Join), [text("one\\")]);
    assert_eq!(
        paragraph("**a\nb** [c\nd](e)", LineBreaks::Keep),
        [
            InlineSpan::Bold("a".to_owned()),
            InlineSpan::LineBreak,
            InlineSpan::Bold("b".to_owned()),
            text(" "),
            InlineSpan::Link {
                text: "c d".to_owned(),
                url: "e".to_owned(),
            },
        ]
    );
}

#[test]
fn properties_show_the_way_the_setting_says() {
    let first = |properties| {
        let options = ReadingOptions {
            properties,
            ..ReadingOptions::default()
        };
        parse_note("---\nstatus: open\n---\nbody", options)
            .blocks()
            .first()
            .cloned()
            .unwrap()
    };
    let cell = |text: &str| vec![InlineSpan::Text(text.to_owned())];
    assert!(matches!(
        first(PropertyDisplay::Hidden),
        MarkdownBlock::Paragraph { .. }
    ));
    assert_eq!(
        first(PropertyDisplay::Source),
        MarkdownBlock::CodeBlock {
            language: Some("yaml".to_owned()),
            lines: vec!["status: open".to_owned()],
        }
    );
    assert!(matches!(
        first(PropertyDisplay::Table),
        MarkdownBlock::Table { rows, .. } if rows == [vec![cell("status"), cell("open")]]
    ));
}

/// The text and source line of every task, in any container.
fn task_lines(blocks: &[MarkdownBlock], out: &mut Vec<(String, usize)>) {
    for block in blocks {
        match block {
            MarkdownBlock::List { items } => out.extend(
                items
                    .iter()
                    .filter(|item| item.task.is_some())
                    .map(|item| (super::inlines_text(&item.inlines), item.line)),
            ),
            MarkdownBlock::Callout { blocks, .. }
            | MarkdownBlock::Details { blocks, .. }
            | MarkdownBlock::HtmlBlock { blocks } => task_lines(blocks, out),
            MarkdownBlock::Footnotes { notes } => {
                for note in notes {
                    task_lines(&note.blocks, out);
                }
            }
            _ => {}
        }
    }
}

#[test]
fn task_lines_match_the_source_in_every_container() {
    let source = "---\nkey: v\n---\n- [ ] top\n\ntext[^1] more[^2]\n\n[^1]: - [ ] footnote\n\
        \n[^2]: first\n    - [ ] continued\n\n\
        <details>\n<summary>\nT\n</summary>\n\n- [ ] details\n\n> [!note]\n> - [ ] callout\n\
        > <details><summary>a\n> b</summary>\n> - [ ] deep\n> </details>\n\n</details>\n\n\
        <div>\n- [ ] div\n</div>\n\n\
        > [!tip]\n> x[^3]\n>\n> [^3]: - [ ] quoted footnote\n";
    let mut found = Vec::new();
    task_lines(parse_markdown(source).blocks(), &mut found);
    assert_eq!(found.len(), 8, "{found:?}");
    for (text, line) in found {
        let shown = source.lines().nth(line - 1).unwrap_or_default();
        assert!(
            shown.ends_with(&format!("- [ ] {text}")),
            "{text} -> {shown:?}"
        );
    }
}

#[test]
fn table_cells_keep_backslashes_for_code_math_and_escapes() {
    use super::split_table_row;

    assert_eq!(
        split_table_row(r"| $\frac{a}{b}$ | `C:\Users\me` | a \| b | \* |"),
        [r" $\frac{a}{b}$ ", r" `C:\Users\me` ", " a | b ", r" \* "]
    );
    assert_eq!(split_table_row(r"| a \|"), [" a |"]);
    assert_eq!(split_table_row(r"| a \\| b |"), [r" a \\", " b "]);
    assert_eq!(split_table_row(r"a | b\"), ["a ", r" b\"]);

    let parsed = parse_markdown(
        "| m | c | e |\n| - | - | - |\n| $\\frac{a}{b}$ | `C:\\Users` | \\*x\\* |\n",
    );
    let rows = parsed
        .blocks()
        .iter()
        .find_map(|block| match block {
            MarkdownBlock::Table { rows, .. } => Some(rows),
            _ => None,
        })
        .expect("a table");
    assert_eq!(
        rows.first().cloned().unwrap_or_default(),
        [
            vec![
                InlineSpan::Text(" ".to_owned()),
                InlineSpan::Math {
                    tex: r"\frac{a}{b}".to_owned(),
                    display: false,
                },
                InlineSpan::Text(" ".to_owned()),
            ],
            vec![
                InlineSpan::Text(" ".to_owned()),
                InlineSpan::Code(r"C:\Users".to_owned()),
                InlineSpan::Text(" ".to_owned()),
            ],
            vec![InlineSpan::Text(" *x* ".to_owned())],
        ]
    );
}

#[test]
fn a_backtick_in_the_info_string_is_not_a_fence() {
    let parsed = parse_markdown("```x``` is inline code\n\n# Title %%hidden%%\n");
    assert!(
        matches!(
            parsed.blocks(),
            [
                MarkdownBlock::Paragraph { .. },
                MarkdownBlock::Blank,
                MarkdownBlock::Heading { .. },
                ..
            ]
        ),
        "{parsed:?}"
    );
    assert!(!format!("{parsed:?}").contains("hidden"));
    // Tildes may hold backticks.
    let parsed = parse_markdown("~~~ a`b\ncode\n~~~\n");
    assert!(matches!(
        parsed.blocks().first(),
        Some(MarkdownBlock::CodeBlock { .. })
    ));
}

#[test]
fn a_longer_fence_holds_a_shorter_one() {
    let source = "````md\n```mermaid\n%% kept %%\n```\n````\nafter\n";
    let parsed = parse_markdown(source);
    let lines = parsed
        .blocks()
        .iter()
        .find_map(|block| match block {
            MarkdownBlock::CodeBlock { lines, .. } => Some(lines),
            _ => None,
        })
        .expect("a code block");
    assert_eq!(lines, &["```mermaid", "%% kept %%", "```"]);
    assert!(matches!(
        parsed.blocks().get(1),
        Some(MarkdownBlock::Paragraph { .. })
    ));
}

#[test]
fn embed_subpaths_find_headings_and_block_ids_or_nothing() {
    use super::render::embed_section;

    let source = "## Title ^abc\nunder\n## Other\n\n- one\n- two ^t1\n  - child\n- three\n\n\
        | a |\n| - |\n| 1 |\n^tab\n\n> quoted ^q\n\n> [!note]\n> inner ^in\n\n```\ncode\n```\n\n^code\n";
    let parsed = parse_markdown(source);
    let section = |subpath: &str| {
        embed_section(parsed.blocks(), subpath)
            .map(|blocks| format!("{blocks:?}"))
            .unwrap_or_default()
    };
    for heading in ["Title", "Missing#Title", "^abc"] {
        assert!(section(heading).contains("Title"), "{heading}");
        assert!(!section(heading).contains("Other"), "{heading}");
    }
    let item = section("^t1");
    assert!(item.contains("two") && item.contains("child"), "{item}");
    assert!(
        !item.contains("Text(\"one\")") && !item.contains("three"),
        "{item}"
    );
    assert!(section("^tab").starts_with("[Table"), "{}", section("^tab"));
    assert!(section("^q").starts_with("[Blockquote"));
    assert!(section("^in").starts_with("[Paragraph"));
    assert!(section("^code").starts_with("[CodeBlock"));
    assert_eq!(embed_section(parsed.blocks(), "Nope"), None);
    assert_eq!(embed_section(parsed.blocks(), "^nope"), None);
}

#[test]
fn large_pathological_inputs_parse_in_one_pass() {
    // Each of these took minutes or more when a scan restarted per token.
    const N: usize = 40_000;
    let inputs = [
        "[[link]] word ".repeat(N),
        "http://a.example/x_y plain ".repeat(N),
        "a@b.example [ ".repeat(N),
        "[x ![y [[z [^w ((v ~~s ==h $m ".repeat(N),
        "*a _b **c __d ".repeat(N),
        "`` x ` y ".repeat(N),
        "<b> <i x ".repeat(N),
        "<div>\n\n".repeat(N),
        "<div>\n".repeat(N),
        format!("<table>{}</table>", "<tr><td>c</td></tr>".repeat(N)),
        format!("<table>{}</table>", "<tr><td>c".repeat(N)),
    ];
    let started = std::time::Instant::now();
    for input in &inputs {
        assert_ne!(parse_markdown(input).blocks().len(), 0);
    }
    // Far above what a linear parser needs, far below a quadratic one.
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[test]
fn unclosed_delimiters_do_not_hide_later_matches() {
    assert_eq!(
        parse_inlines("a [ b ==c <b> <b>d</b> *e _f_ ``g `h`"),
        [
            InlineSpan::Text("a [ b ==c <b> ".to_owned()),
            InlineSpan::Html {
                style: HtmlStyle {
                    bold: true,
                    ..HtmlStyle::default()
                },
                children: vec![InlineSpan::Text("d".to_owned())],
            },
            InlineSpan::Text(" *e ".to_owned()),
            InlineSpan::Italic("f".to_owned()),
            InlineSpan::Text(" ``g ".to_owned()),
            InlineSpan::Code("h".to_owned()),
        ]
    );
    assert_eq!(
        parse_inlines("see HTTP://x.example/a_(b)). and me@x.example, or http://y.example!"),
        [
            InlineSpan::Text("see ".to_owned()),
            InlineSpan::Link {
                text: "HTTP://x.example/a_(b)".to_owned(),
                url: "HTTP://x.example/a_(b)".to_owned(),
            },
            InlineSpan::Text("). and ".to_owned()),
            InlineSpan::Link {
                text: "me@x.example".to_owned(),
                url: "mailto:me@x.example".to_owned(),
            },
            InlineSpan::Text(", or ".to_owned()),
            InlineSpan::Link {
                text: "http://y.example".to_owned(),
                url: "http://y.example".to_owned(),
            },
            InlineSpan::Text("!".to_owned()),
        ]
    );
}

#[test]
fn parsed_sections_keep_only_the_named_heading() {
    let parsed = parse_markdown("# One\n\nfirst\n\n## Two\n\nsecond\n\n## Three\n\nthird\n");
    let section = parsed.section("Two").expect("section");
    let text = format!("{:?}", section.blocks());
    assert!(text.contains("second"), "{text}");
    assert!(!text.contains("third"), "{text}");
    assert!(parsed.section("Missing").is_none());
}

#[test]
fn hover_preview_accepts_hover_handlers_and_header_actions() {
    use gpui::{IntoElement as _, ParentElement as _};

    let parsed = parse_markdown("[[Note]]\n");
    let theme = Theme::default();
    let handler: super::LinkHandler = Rc::new(|_, _| {});
    let hover: super::LinkHoverHandler = Rc::new(|_, _, _, _| {});
    let _ = super::render_hover_preview_with(
        "Note",
        &parsed,
        &theme,
        16.0,
        &handler,
        Some(&hover),
        None,
        vec![gpui::div().child("edit").into_any_element()],
    );
    let _ = super::render_hover_preview_editing(
        "Note",
        gpui::div().child("editor").into_any_element(),
        &theme,
        Vec::new(),
    );
}

struct ParagraphProbe {
    parsed: super::ParsedMarkdown,
}

impl gpui::Render for ParagraphProbe {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};

        let theme = Theme::default();
        let handler: super::LinkHandler = Rc::new(|_, _| {});
        gpui::div().w(gpui::px(180.0)).flex().flex_col().child(
            gpui::div()
                .debug_selector(|| "paragraph-probe".into())
                .child(super::render_parsed_markdown_scaled(
                    &self.parsed,
                    &theme,
                    16.0,
                    &handler,
                )),
        )
    }
}

#[gpui::test]
fn text_only_paragraphs_wrap_inside_their_width(cx: &mut gpui::TestAppContext) {
    let source = "one two three four five six seven eight nine ten eleven twelve thirteen \
                  fourteen fifteen sixteen seventeen eighteen nineteen twenty";
    let parsed = parse_markdown(source);
    let (_view, visual) = cx.add_window_view(|_window, _cx| ParagraphProbe { parsed });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds("paragraph-probe")
        .expect("paragraph probe bounds");
    assert!(
        bounds.size.height > gpui::px(40.0),
        "a long text-only paragraph wraps instead of overflowing: {bounds:?}"
    );
}

struct ContentProbe {
    parsed: super::ParsedMarkdown,
    width: f32,
    embedded: bool,
    scroll: gpui::ScrollHandle,
}

impl gpui::Render for ContentProbe {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};

        let theme = Theme::default();
        let handler: super::LinkHandler = Rc::new(|_, _| {});
        let content = if self.embedded {
            super::render::render_parsed_markdown_embedded(
                &self.parsed,
                &theme,
                16.0,
                &handler,
                None,
                Some(&self.scroll),
            )
        } else {
            super::render_parsed_markdown_scaled(&self.parsed, &theme, 16.0, &handler)
        };
        gpui::div().w(gpui::px(self.width)).flex().flex_col().child(
            gpui::div()
                .debug_selector(|| "content-probe".into())
                .child(content),
        )
    }
}

#[gpui::test]
fn long_list_items_wrap_inside_their_width(cx: &mut gpui::TestAppContext) {
    let source = "1. Äußere Loop automatisieren: Erst dann Orchestrierung ergänzen (z. B. \
                  Connectors, Routines mit Cursor Cloud Agents, automatisches \
                  Release-Fuzzing mit Fix-PRs und automatischem Merge).\n";
    let parsed = parse_markdown(source);
    let (_view, visual) = cx.add_window_view(|_window, _cx| ContentProbe {
        parsed,
        width: 300.0,
        embedded: false,
        scroll: gpui::ScrollHandle::new(),
    });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds("content-probe")
        .expect("content probe bounds");
    assert!(
        bounds.size.height > gpui::px(120.0),
        "a long list item wraps instead of overflowing: {bounds:?}"
    );
}

#[gpui::test]
fn long_details_summaries_wrap_inside_their_width(cx: &mut gpui::TestAppContext) {
    let source = "<details>\n<summary>one two three four five six seven eight nine ten \
                  eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen \
                  nineteen twenty</summary>\n\nbody\n</details>\n";
    let parsed = parse_markdown(source);
    let (_view, visual) = cx.add_window_view(|_window, _cx| ContentProbe {
        parsed,
        width: 300.0,
        embedded: false,
        scroll: gpui::ScrollHandle::new(),
    });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds("content-probe")
        .expect("content probe bounds");
    assert!(
        bounds.size.height > gpui::px(120.0),
        "a long details summary wraps instead of overflowing: {bounds:?}"
    );
}

#[gpui::test]
fn wide_tables_scroll_instead_of_squeezing_columns(cx: &mut gpui::TestAppContext) {
    let source = "| Rang | Konsolidiertes Problemfeld | Zentrale verifizierte Belege (2025/2026) | \
                  Lösungsstatus (Kat. A-C) | Existierende Lösungen (Auswahl) | Ungelöste \
                  Kernlücken (White Spaces) | Chance für Software-Lösungen |\n\
                  | --- | --- | --- | --- | --- | --- | --- |\n\
                  | 1 | Bürokratie, Behörden & Regulierung | 65 % Top-Risiko (DMB); 58 % \
                  Investitionshemmnis (KfW) | C (Behörden/Recht) / B (RegTech) | ELSTER, DATEV, \
                  Lexware, Clockodo | Kein flächendeckendes Once-Only/NOOTS | Sehr hoch |\n";
    let parsed = parse_markdown(source);
    let natural_width = parsed
        .blocks()
        .iter()
        .find_map(|block| match block {
            MarkdownBlock::Table { header, rows, .. } => {
                let columns = header
                    .len()
                    .max(rows.iter().map(Vec::len).max().unwrap_or(0));
                let mut chars = vec![0_usize; columns];
                for (index, cell) in header.iter().enumerate() {
                    if let Some(width) = chars.get_mut(index) {
                        *width = (*width).max(super::inlines_chars(cell));
                    }
                }
                for row in rows {
                    for (index, cell) in row.iter().enumerate() {
                        if let Some(width) = chars.get_mut(index) {
                            *width = (*width).max(super::inlines_chars(cell));
                        }
                    }
                }
                Some(
                    chars
                        .iter()
                        .map(|&chars| super::render::table_basis_width(chars, 16.0))
                        .sum::<f32>()
                        + 2.0,
                )
            }
            _ => None,
        })
        .expect("a table");
    let (_view, visual) = cx.add_window_view(|_window, _cx| ContentProbe {
        parsed,
        width: 500.0,
        embedded: false,
        scroll: gpui::ScrollHandle::new(),
    });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let scroll = visual
        .debug_bounds("table-scroll")
        .expect("table scroll bounds");
    let table = visual.debug_bounds("preview-table").expect("table bounds");
    assert!(
        (f32::from(scroll.size.width) - 452.0).abs() < 1.0,
        "the scroll container keeps the pane width: {scroll:?}"
    );
    assert!(
        (f32::from(table.size.width) - natural_width).abs() < 2.0,
        "a wide table keeps its natural width: {table:?} vs {natural_width}"
    );
    assert!(
        table.size.width > scroll.size.width,
        "the table overflows the scroll container so it can scroll: {table:?} {scroll:?}"
    );
}

#[gpui::test]
fn live_preview_tables_scroll_instead_of_squeezing(cx: &mut gpui::TestAppContext) {
    let source = "| Rang | Konsolidiertes Problemfeld | Zentrale verifizierte Belege (2025/2026) | \
                  Lösungsstatus (Kat. A-C) | Existierende Lösungen (Auswahl) | Ungelöste \
                  Kernlücken (White Spaces) | Chance für Software-Lösungen |\n\
                  | --- | --- | --- | --- | --- | --- | --- |\n\
                  | 1 | Bürokratie, Behörden & Regulierung | 65 % Top-Risiko (DMB); 58 % \
                  Investitionshemmnis (KfW) | C (Behörden/Recht) / B (RegTech) | ELSTER, DATEV, \
                  Lexware, Clockodo | Kein flächendeckendes Once-Only/NOOTS | Sehr hoch |\n";
    let parsed = parse_markdown(source);
    let (_view, visual) = cx.add_window_view(|_window, _cx| ContentProbe {
        parsed,
        width: 500.0,
        embedded: true,
        scroll: gpui::ScrollHandle::new(),
    });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let scroll = visual
        .debug_bounds("table-scroll")
        .expect("table scroll bounds");
    let table = visual.debug_bounds("preview-table").expect("table bounds");
    assert!(
        (f32::from(scroll.size.width) - 500.0).abs() < 1.0,
        "the scroll container keeps the editor width: {scroll:?}"
    );
    assert!(
        table.size.width > scroll.size.width,
        "a live preview table keeps its natural width and scrolls: {table:?} {scroll:?}"
    );
}

struct TableScrollProbe {
    parsed: super::ParsedMarkdown,
    outer: gpui::ScrollHandle,
    table: gpui::ScrollHandle,
}

impl gpui::Render for TableScrollProbe {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{
            InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
            Styled as _,
        };

        let theme = Theme::default();
        let handler: super::LinkHandler = Rc::new(|_, _| {});
        let content = super::render::render_parsed_markdown_embedded(
            &self.parsed,
            &theme,
            16.0,
            &handler,
            None,
            Some(&self.table),
        );
        gpui::div()
            .id("outer-scroll")
            .w(gpui::px(500.0))
            .h(gpui::px(200.0))
            .overflow_y_scroll()
            .track_scroll(&self.outer)
            .child(gpui::div().h(gpui::px(1000.0)).child(content))
    }
}

#[gpui::test]
fn a_wheel_over_a_scrollable_table_scrolls_only_the_table(cx: &mut gpui::TestAppContext) {
    let source = "| Rang | Konsolidiertes Problemfeld | Zentrale verifizierte Belege (2025/2026) | \
                  Lösungsstatus (Kat. A-C) | Existierende Lösungen (Auswahl) | Ungelöste \
                  Kernlücken (White Spaces) | Chance für Software-Lösungen |\n\
                  | --- | --- | --- | --- | --- | --- | --- |\n\
                  | 1 | Bürokratie, Behörden & Regulierung | 65 % Top-Risiko (DMB); 58 % \
                  Investitionshemmnis (KfW) | C (Behörden/Recht) / B (RegTech) | ELSTER, DATEV, \
                  Lexware, Clockodo | Kein flächendeckendes Once-Only/NOOTS | Sehr hoch |\n";
    let parsed = parse_markdown(source);
    let outer = gpui::ScrollHandle::new();
    let table = gpui::ScrollHandle::new();
    let (_view, visual) = cx.add_window_view(|_window, _cx| TableScrollProbe {
        parsed,
        outer: outer.clone(),
        table: table.clone(),
    });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let scroll = visual
        .debug_bounds("table-scroll")
        .expect("table scroll bounds");
    let point = gpui::point(
        scroll.origin.x + scroll.size.width / 2.0,
        scroll.origin.y + scroll.size.height / 2.0,
    );
    visual.simulate_event(gpui::ScrollEvent {
        position: point,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(-40.0))),
        ..Default::default()
    });
    visual.run_until_parked();
    assert!(
        table.offset().x < gpui::px(0.0),
        "the table scrolls horizontally: {:?}",
        table.offset()
    );
    assert_eq!(
        outer.offset().y,
        gpui::px(0.0),
        "the page does not scroll with the table: {:?}",
        outer.offset()
    );
}

struct LiveTableProbe {
    source: String,
    width: f32,
    scroll: gpui::ScrollHandle,
}

impl gpui::Render for LiveTableProbe {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};

        let theme = Theme::default();
        let widget = crate::editor_widgets::detect(&self.source, 99).remove(0);
        let height = widget.height(
            gpui::px(self.width),
            16.0,
            gpui::px(24.0),
            &theme,
            None,
            window,
        );
        let element = widget.element(&theme, 16.0, None, None, Some(&self.scroll));
        gpui::div()
            .w(gpui::px(self.width))
            .h(height)
            .font(gpui::font(crate::fonts::UI_FONT))
            .text_size(gpui::px(16.0))
            .line_height(gpui::px(24.0))
            .overflow_hidden()
            .debug_selector(|| "row-probe".into())
            .child(element)
    }
}

#[gpui::test]
fn live_preview_tables_fit_their_row_height(cx: &mut gpui::TestAppContext) {
    let source = "| flag | meaning | default |\n| --- | --- | --- |\n| -d, --delay | Pause zwischen Video-Frames in ms | automatisch |\n| -h, --help | Hilfe | - |";
    for width in [360.0_f32, 500.0, 900.0] {
        let (_view, visual) = cx.add_window_view(|_window, _cx| LiveTableProbe {
            source: source.to_owned(),
            width,
            scroll: gpui::ScrollHandle::new(),
        });
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
        let row = visual.debug_bounds("row-probe").expect("row bounds");
        let table = visual.debug_bounds("preview-table").expect("table bounds");
        // The table's bounds exclude its 6px top and bottom margins.
        assert!(
            table.size.height + gpui::px(12.0) <= row.size.height + gpui::px(0.5),
            "width={width}: table {table:?} taller than row {row:?}"
        );
        let scroll = visual
            .debug_bounds("table-scroll")
            .expect("table scroll bounds");
        assert!(
            (f32::from(scroll.size.width) - width).abs() < 1.0,
            "width={width}: the scroll container keeps the row width: {scroll:?}"
        );
    }
}

/// A resolver that maps three generated test images into a temp directory.
struct TableImageResolver {
    /// Kept alive so the generated images outlive the resolver.
    _dir: tempfile::TempDir,
    square: PathBuf,
    wide: PathBuf,
    tall: PathBuf,
}

impl TableImageResolver {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let save = |name: &str, width: u32, height: u32| {
            let path = dir.path().join(name);
            let image =
                image::RgbaImage::from_pixel(width, height, image::Rgba([200, 100, 50, 255]));
            image.save(&path).expect("save test image");
            path
        };
        let square = save("square.png", 128, 128);
        let wide = save("wide.png", 400, 100);
        let tall = save("tall.png", 100, 400);
        Self {
            _dir: dir,
            square,
            wide,
            tall,
        }
    }
}

impl EmbedResolver for TableImageResolver {
    fn resolve(&self, target: &str) -> Option<String> {
        matches!(target, "square.png" | "wide.png" | "tall.png").then(|| target.to_owned())
    }

    fn read(&self, _path: &str) -> Option<String> {
        None
    }

    fn absolute(&self, path: &str) -> Option<PathBuf> {
        match path {
            "square.png" => Some(self.square.clone()),
            "wide.png" => Some(self.wide.clone()),
            "tall.png" => Some(self.tall.clone()),
            _ => None,
        }
    }
}

struct LiveTableImageProbe {
    source: String,
    width: f32,
    scroll: gpui::ScrollHandle,
    resolver: Rc<TableImageResolver>,
}

impl gpui::Render for LiveTableImageProbe {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};

        let theme = Theme::default();
        let widget = crate::editor_widgets::detect(&self.source, 99).remove(0);
        let embed: Rc<dyn EmbedResolver> = self.resolver.clone();
        let height = widget.height(
            gpui::px(self.width),
            16.0,
            gpui::px(24.0),
            &theme,
            Some(embed.as_ref()),
            window,
        );
        let element = widget.element(&theme, 16.0, Some(&embed), None, Some(&self.scroll));
        gpui::div()
            .w(gpui::px(self.width))
            .h(height)
            .font(gpui::font(crate::fonts::UI_FONT))
            .text_size(gpui::px(16.0))
            .line_height(gpui::px(24.0))
            .overflow_hidden()
            .debug_selector(|| "row-probe".into())
            .child(element)
    }
}

#[gpui::test]
fn live_preview_tables_fit_their_row_height_with_spaces_and_images(cx: &mut gpui::TestAppContext) {
    let resolver = Rc::new(TableImageResolver::new());
    let sources = [
        // Cells holding only spaces still draw a line, as the table does.
        "| Spalte A | Spalte B |  |\n| --- | --- | --- |\n| 1 | 2 |  |\n| 3 | 4 |  |\n|  |  |  |",
        "| Spalte A | Spalte B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n| | |",
        // Images in cells, alone and with text around them.
        "| Bild | Text |\n| --- | --- |\n| ![[square.png]] | hallo |",
        "| Bild | Text |\n| --- | --- |\n| ![[wide.png]] | hallo |",
        "| Bild | Text |\n| --- | --- |\n| ![[tall.png]] | hallo |",
        "| Bild | Text |\n| --- | --- |\n| ![alt](square.png) | hallo |",
        "| Bild | Text |\n| --- | --- |\n| ![alt](tall.png) | hallo |",
        "| Bild | Text |\n| --- | --- |\n| ![[wide.png]] caption text | hallo |",
        // Inline widgets with padding of their own.
        "| Code | B |\n| --- | --- |\n| `let x = 1` | x |",
        "| Tag | B |\n| --- | --- |\n| #tag | x |",
        "| Code | Tag |\n| --- | --- |\n| `let x = 1` | #tag |",
        // Long text that wraps at a narrow width.
        "| A | B |\n| --- | --- |\n| ein langer Text der umbrechen muss | x |",
    ];
    for source in sources {
        for width in [360.0_f32, 900.0] {
            let (_view, visual) = cx.add_window_view(|_window, _cx| LiveTableImageProbe {
                source: source.to_owned(),
                width,
                scroll: gpui::ScrollHandle::new(),
                resolver: resolver.clone(),
            });
            visual.update(|window, _| window.refresh());
            visual.run_until_parked();
            let row = visual.debug_bounds("row-probe").expect("row bounds");
            let table = visual.debug_bounds("preview-table").expect("table bounds");
            // The table's bounds exclude its 6px top and bottom margins.
            let needed = table.size.height + gpui::px(12.0);
            assert!(
                needed <= row.size.height + gpui::px(0.5),
                "width={width} source={source:?}: table {table:?} taller than row {row:?}"
            );
            assert!(
                row.size.height - needed <= gpui::px(1.0),
                "width={width} source={source:?}: row {row:?} taller than table {table:?}"
            );
        }
    }
}
