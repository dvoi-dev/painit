use super::{
    CalloutFold, CalloutType, Document, HeadingLevel, HighlightColor, LinkSubpath, TagSource,
    WarningKind, callout_default_title, canonical_callout_type, inline_tag_len,
    parse_wikilink_body,
};

#[test]
fn headings_are_parsed_at_all_levels() {
    let document = Document::parse(
        "# One\n## Two ##\n### Three\n#### Four\n##### Five\n###### Six\n####### Seven\n",
        "note",
    );
    let levels: Vec<_> = document
        .headings
        .iter()
        .map(|heading| heading.level)
        .collect();
    assert_eq!(
        levels,
        [
            HeadingLevel::H1,
            HeadingLevel::H2,
            HeadingLevel::H3,
            HeadingLevel::H4,
            HeadingLevel::H5,
            HeadingLevel::H6,
        ]
    );
    let second = document.headings.get(1).expect("second heading");
    assert_eq!(second.text, "Two");
    assert_eq!(second.line, 2);
}

#[test]
fn headings_inside_code_or_indented_blocks_are_ignored() {
    let source = "```markdown\n# Not a heading\n```\n    # Indented code\n# Real\n";
    let document = Document::parse(source, "note");
    assert_eq!(document.headings.len(), 1);
    assert_eq!(
        document
            .headings
            .first()
            .map(|heading| heading.text.as_str()),
        Some("Real")
    );
}

#[test]
fn wikilink_forms_are_parsed() {
    let source = "See [[note]], [[folder/target#Section]], [[note|Alias]], \
                  [[note#Section|Alias]], and ![[embedded]].\nSelf: [[#Heading]]\n";
    let document = Document::parse(source, "note");

    assert_eq!(document.links.len(), 6);
    let links = &document.links;
    assert_eq!(links.first().map(|link| link.target.as_str()), Some("note"));
    assert_eq!(
        links.get(1).map(|link| link.target.as_str()),
        Some("folder/target")
    );
    assert_eq!(
        links.get(1).and_then(|link| link.heading.as_deref()),
        Some("Section")
    );
    assert_eq!(
        links.get(2).and_then(|link| link.alias.as_deref()),
        Some("Alias")
    );
    assert_eq!(
        links.get(3).and_then(|link| link.heading.as_deref()),
        Some("Section")
    );
    assert_eq!(
        links.get(3).and_then(|link| link.alias.as_deref()),
        Some("Alias")
    );
    assert_eq!(links.get(4).map(|link| link.embed), Some(true));
    assert_eq!(
        links.get(4).map(|link| link.target.as_str()),
        Some("embedded")
    );
    assert_eq!(links.get(5).map(|link| link.target.as_str()), Some(""));
    assert_eq!(
        links.get(5).and_then(|link| link.heading.as_deref()),
        Some("Heading")
    );
}

#[test]
fn links_and_tags_inside_code_are_ignored() {
    let source = "`[[code]]` and `#code`\n```\n[[fenced]] #fenced\n```\n[[real]] #real\n";
    let document = Document::parse(source, "note");
    assert_eq!(document.links.len(), 1);
    assert_eq!(
        document.links.first().map(|link| link.target.as_str()),
        Some("real")
    );
    assert!(document.has_tag("real"));
    assert!(!document.has_tag("code"));
    assert!(!document.has_tag("fenced"));
}

#[test]
fn mid_line_comment_closes_on_a_later_line() {
    let document = Document::parse(
        "Intro %% draft [[Hidden]]\nhidden\n%%\n## Real heading\n[[Target]] #tag\n",
        "note",
    );
    let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
    assert_eq!(targets, ["Target"]);
    assert_eq!(document.headings.len(), 1);
    assert!(document.has_tag("tag"));
    let comment = document.comments.first().expect("comment");
    assert_eq!((comment.start_line, comment.end_line), (1, 3));
}

#[test]
fn text_after_a_closing_block_comment_is_parsed() {
    let source = "%%\nx\n%% see [[Target]] #tag %% a\n[[Hidden]]\nb %% [[Last]]\n";
    let document = Document::parse(source, "note");
    let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
    assert_eq!(targets, ["Target", "Last"]);
    assert!(document.has_tag("tag"));
    let link = document.links.first().expect("link");
    let third_line = source.lines().nth(2).expect("third line");
    assert_eq!(
        third_line.get(link.span.start..link.span.end),
        Some("[[Target]]")
    );
}

#[test]
fn unmatched_percent_pairs_in_code_or_escapes_open_no_comment() {
    for source in [
        "`%%` then\n[[Target]]\n",
        "100\\%% done\n[[Target]]\n",
        "text\n\n    printf(\"%%\");\n\n[[Target]]\n",
    ] {
        let document = Document::parse(source, "note");
        assert_eq!(document.links.len(), 1, "{source:?}");
        assert!(document.comments.is_empty(), "{source:?}");
    }
    let nested = Document::parse("- item\n\n    %%\n    [[Hidden]]\n    %%\n", "note");
    assert_eq!(nested.links, Vec::new());
}

#[test]
fn fences_inside_quotes_and_callouts_hide_their_contents() {
    let source = "> [!example]\n> ```c\n> #include <stdio.h>\n> x = a[[0]];\n> [p](a.png)\n> ```\n\
                  > > ~~~\n> > [[Nested]] #nested\n> > ~~~\n> [[Real]] #real\n";
    let document = Document::parse(source, "note");
    let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
    assert_eq!(targets, ["Real"]);
    let tags: Vec<_> = document.tags.iter().map(|tag| &tag.name).collect();
    assert_eq!(tags, ["real"]);
    assert_eq!(document.file_links, Vec::<String>::new());
}

#[test]
fn a_quoted_fence_ends_with_its_quote() {
    let source = "> ```\n> code\n[[After]] [p](a.png)\n```\n> ```\n[[Hidden]]\n```\n[[Last]]\n";
    let document = Document::parse(source, "note");
    let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
    assert_eq!(targets, ["After", "Last"]);
    assert_eq!(document.file_links, ["a.png"]);
}

#[test]
fn setext_underlines_need_a_paragraph_above() {
    for source in [
        "- buy milk\n---\n",
        "* a\n===\n",
        "+ a\n-\n",
        "1. one\n---\n",
        "2) two\n===\n",
        "- a\nlazy\n---\n",
        "- a\n\n    nested\n---\n",
        "> quote\nlazy\n===\n",
        "***\n===\n",
        "text\n\n    code\n---\n",
        "text\n    ---\n",
        "```\ncode\n```\n---\n",
        "%% c %%\n---\n",
    ] {
        let document = Document::parse(source, "note");
        assert!(document.headings.is_empty(), "{source:?}");
        assert_eq!(document.title, "note", "{source:?}");
    }
}

#[test]
fn setext_headings_after_paragraphs_are_kept() {
    let source = "Title\n===\n---\n- item\n```\n```\nAfter fence\n===\n- item\n\nSection\n   ---  \n# A\nB\n---\n";
    let document = Document::parse(source, "note");
    let texts: Vec<_> = document
        .headings
        .iter()
        .map(|heading| &heading.text)
        .collect();
    assert_eq!(texts, ["Title", "After fence", "Section", "A", "B"]);
}

#[test]
fn destinations_and_html_attributes_are_not_tags() {
    let source = "- [Setup](#setup) [b](<#two words> \"see #title\") [c](#My (old) #Heading)\n\
                  <span style=\"color: #ff0000\">x</span> <a href='#top' data-x=#y>\n\
                  <http://e.com/(#auto)> <!-- #hidden -->\n[ref]: #defined\n";
    let document = Document::parse(source, "note");
    assert!(document.tags.is_empty(), "{:?}", document.tags);
}

#[test]
fn tags_around_links_and_html_are_kept() {
    let source = "[#text](url) (#paren) <b>#bold</b> a <b and #less > c\n[^1]: #footnote\n";
    let document = Document::parse(source, "note");
    let tags: Vec<_> = document.tags.iter().map(|tag| &tag.name).collect();
    assert_eq!(tags, ["text", "paren", "bold", "less", "footnote"]);
}

#[test]
fn table_escaped_pipes_leave_no_backslash() {
    let source = "| [[My Alias\\|x]] | [[Note#Section\\|y]] | [[Note#^id\\|z]] |\n";
    let document = Document::parse(source, "note");
    let parts: Vec<_> = document
        .links
        .iter()
        .map(|link| (link.target.as_str(), link.heading.as_deref()))
        .collect();
    assert_eq!(
        parts,
        [
            ("My Alias", None),
            ("Note", Some("Section")),
            ("Note", Some("^id")),
        ]
    );
    assert_eq!(parse_wikilink_body("a\\|b").alias.as_deref(), Some("b"));
}

#[test]
fn a_bom_does_not_hide_a_fence_or_definition_on_the_first_line() {
    let fenced = "\u{feff}```\ncode\n```\n[pic](img.png)\n";
    assert_eq!(Document::parse(fenced, "note").file_links, ["img.png"]);
    for source in ["\u{feff}[pic](img.png)\n", "\u{feff}[ref]: img.png\n"] {
        let links = super::markdown_links(source);
        let link = links.first().expect("link");
        assert_eq!(
            source.get(link.span.start..link.span.end),
            Some("img.png"),
            "{source:?}"
        );
    }
}

#[test]
fn malformed_links_warn_without_failing() {
    let document = Document::parse("[[unclosed\n[[|alias]]\n", "note");
    assert_eq!(document.links.len(), 2);
    assert_eq!(document.warnings.len(), 2);
    assert!(
        document
            .warnings
            .iter()
            .all(|warning| warning.kind == WarningKind::Link)
    );
}

#[test]
fn an_unclosed_link_does_not_hide_later_tags() {
    let document = Document::parse("[[unclosed #real\n", "note");
    assert_eq!(document.links.len(), 1);
    assert_eq!(document.warnings.len(), 1);
    assert!(document.has_tag("real"));
}

#[test]
fn tabs_and_unicode_whitespace_are_not_heading_indent() {
    let document = Document::parse("\t# tabbed\n\u{a0}# non-breaking\n# real\n", "note");
    let headings: Vec<_> = document
        .headings
        .iter()
        .map(|heading| heading.text.as_str())
        .collect();
    assert_eq!(headings, ["real"]);
}

#[test]
fn closing_fences_may_be_indented_at_most_three_spaces() {
    let source = "```\n# still code\n    ```\n# also code\n```\n# after\n";
    let document = Document::parse(source, "note");
    let headings: Vec<_> = document
        .headings
        .iter()
        .map(|heading| heading.text.as_str())
        .collect();
    assert_eq!(headings, ["after"]);
}

#[test]
fn backtick_info_strings_reject_backticks() {
    let document = Document::parse("```a`b\n# heading\n", "note");
    let headings: Vec<_> = document
        .headings
        .iter()
        .map(|heading| heading.text.as_str())
        .collect();
    assert_eq!(headings, ["heading"]);
}

#[test]
fn inline_tags_respect_boundaries_and_character_rules() {
    let source = "# Heading #heading-tag\nrust #rust #rust-lang #nested/tag #123 C# foo#bar\n";
    let document = Document::parse(source, "note");
    let names: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
    assert_eq!(names, ["heading-tag", "rust", "rust-lang", "nested/tag"]);
    assert!(
        document
            .tags
            .iter()
            .all(|tag| tag.source == TagSource::Inline)
    );
    assert_eq!(document.tags.first().and_then(|tag| tag.line), Some(1));
}

#[test]
fn frontmatter_tags_and_aliases_are_merged() {
    let source = "---\ntitle: Frontmatter Title\naliases: [Alias]\ntags: [yaml, shared]\n---\n\
                  # Body #shared #inline\n";
    let document = Document::parse(source, "file-stem");

    assert_eq!(document.title, "Frontmatter Title");
    assert_eq!(document.frontmatter.aliases, ["Alias"]);
    assert!(document.has_tag("yaml"));
    assert!(document.has_tag("shared"));
    assert!(document.has_tag("inline"));
    assert_eq!(
        document
            .tags
            .iter()
            .filter(|tag| tag.name == "shared")
            .count(),
        1
    );
    assert_eq!(
        document.headings.first().map(|heading| heading.line),
        Some(6)
    );
}

#[test]
fn frontmatter_wikilinks_are_document_links() {
    let source = "---\nproject: \"[[Project]]\"\n---\nbody [[Other]]\n";
    let document = Document::parse(source, "note");
    let targets: Vec<_> = document
        .links
        .iter()
        .map(|link| link.target.as_str())
        .collect();
    assert_eq!(targets, ["Project", "Other"]);
    assert_eq!(document.links.first().map(|link| link.line), Some(2));
    assert_eq!(document.links.get(1).map(|link| link.line), Some(4));
}

#[test]
fn fences_in_list_items_are_code() {
    let document = Document::parse("- ```sh\n  echo\n  ```\n\n[[Real]] #real\n", "n");
    assert_eq!(document.links.len(), 1);
    assert!(document.has_tag("real"));
    let nested = Document::parse("1. s\n\n    ```\n    [[x]]\n    ```\n", "n");
    assert_eq!(nested.links.len(), 0);
}

#[test]
fn title_falls_back_to_first_h1_then_file_stem() {
    let heading = Document::parse("## Sub\n# Real Title\n", "stem");
    assert_eq!(heading.title, "Real Title");

    let fallback = Document::parse("## Sub\n", "stem");
    assert_eq!(fallback.title, "stem");
}

#[test]
fn malformed_frontmatter_degrades_to_a_warning() {
    let source = "---\ntitle: [broken\n---\n# Body\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.title, "Body");
    assert_eq!(document.warnings.len(), 1);
    assert_eq!(
        document.warnings.first().map(|warning| warning.kind),
        Some(WarningKind::Frontmatter)
    );
}

#[test]
fn unterminated_frontmatter_degrades_to_a_warning() {
    let source = "---\ntitle: Missing close\n# Body\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.title, "Body");
    assert_eq!(document.warnings.len(), 1);
    assert_eq!(
        document.warnings.first().map(|warning| warning.kind),
        Some(WarningKind::Frontmatter)
    );
}

#[test]
fn lines_are_counted_from_the_original_note() {
    let source = "---\ntitle: T\n---\nline four [[target]] #tag\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.links.first().map(|link| link.line), Some(4));
    assert_eq!(document.tags.first().and_then(|tag| tag.line), Some(4));
    assert_eq!(document.links.first().map(|link| link.column), Some(11));
}

#[test]
fn find_heading_is_case_insensitive() {
    let document = Document::parse("# Design Notes\n", "stem");
    assert!(document.find_heading("design notes").is_some());
    assert!(document.find_heading("missing").is_none());
}

#[test]
fn find_heading_compares_the_link_safe_form() {
    let document = Document::parse("## Meeting [[Alice]]\n\n## A | B\n\n## Plain\n", "stem");
    assert!(document.find_heading("Meeting Alice").is_some());
    assert!(document.find_heading("A B").is_some());
    assert!(document.find_heading("Plain").is_some());
}

#[test]
fn bom_shifts_first_line_link_spans_to_raw_offsets() {
    let source = "\u{feff}[[old]] #tag\n";
    let document = Document::parse(source, "stem");
    let link = document.links.first().expect("link");
    assert_eq!(link.span.start, 3);
    assert_eq!(link.span.end, 10);
    assert_eq!(&source[link.span.start..link.span.end], "[[old]]");
    // The tag after the link must survive link masking.
    assert!(document.has_tag("tag"));
}

#[test]
fn bom_before_heading_still_parses_the_heading() {
    let document = Document::parse("\u{feff}# Heading\n[[old]]\n", "stem");
    assert_eq!(
        document
            .headings
            .first()
            .map(|heading| heading.text.as_str()),
        Some("Heading")
    );
    let link = document.links.first().expect("link");
    assert_eq!(link.line, 2);
    assert_eq!(link.span.start, 0);
}

#[test]
fn bom_with_multibyte_prefix_keeps_span_in_sync() {
    let source = "\u{feff}\u{65e5} [[old]]\n";
    let document = Document::parse(source, "stem");
    let link = document.links.first().expect("link");
    assert_eq!(&source[link.span.start..link.span.end], "[[old]]");
    assert_eq!(link.column, 3);
}

#[test]
fn wikilinks_support_nested_headings_blocks_and_embeds() {
    let source = "[[Note#H1#H2|Alias]] [[Note#^abc-1]] [[#^local]] ![[image.png|300]]\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.links.len(), 4);

    let nested = document.links.first().expect("nested heading link");
    assert_eq!(nested.target, "Note");
    assert_eq!(nested.heading.as_deref(), Some("H1#H2"));
    assert_eq!(nested.heading_path(), ["H1", "H2"]);
    assert_eq!(nested.alias.as_deref(), Some("Alias"));

    let block = document.links.get(1).expect("block link");
    assert_eq!(block.heading.as_deref(), Some("^abc-1"));
    assert_eq!(block.block_id(), Some("abc-1"));
    assert!(block.is_block_reference());

    let local = document.links.get(2).expect("same-note block link");
    assert_eq!(local.target, "");
    assert_eq!(local.block_id(), Some("local"));

    let embed = document.links.get(3).expect("embed");
    assert!(embed.embed);
    assert_eq!(embed.target, "image.png");
    assert_eq!(embed.alias.as_deref(), Some("300"));
}

#[test]
fn wikilink_body_parts_are_exposed_for_resolution() {
    let nested = parse_wikilink_body("Note#H1#H2|Alias");
    assert_eq!(nested.target, "Note");
    assert_eq!(
        nested.subpath,
        Some(LinkSubpath::Headings(vec![
            "H1".to_owned(),
            "H2".to_owned()
        ]))
    );
    assert_eq!(nested.alias.as_deref(), Some("Alias"));

    let block = parse_wikilink_body("#^abc");
    assert_eq!(block.target, "");
    assert_eq!(block.subpath, Some(LinkSubpath::Block("abc".to_owned())));
    assert_eq!(block.alias, None);
}

#[test]
fn callouts_capture_type_alias_fold_title_and_block_id() {
    let source = "> [!tip]- Custom title\n> body\n> [!warning]+\n> [!tldr] Summary\n\
                  > [!note] Title ^note-1\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.callouts.len(), 4);

    let first = document.callouts.first().expect("tip callout");
    assert_eq!(first.callout_type, "tip");
    assert_eq!(first.canonical_type, CalloutType::Tip);
    assert_eq!(first.fold, Some(CalloutFold::Collapsed));
    assert_eq!(first.title, "Custom title");
    assert_eq!(first.line, 1);
    assert_eq!(first.display_title().as_ref(), "Custom title");

    let second = document.callouts.get(1).expect("warning callout");
    assert_eq!(second.canonical_type, CalloutType::Warning);
    assert_eq!(second.fold, Some(CalloutFold::Expanded));
    assert_eq!(second.title, "");
    assert_eq!(second.display_title().as_ref(), "Warning");

    let third = document.callouts.get(2).expect("abstract callout");
    assert_eq!(third.canonical_type, CalloutType::Abstract);
    assert_eq!(third.display_title().as_ref(), "Summary");

    let fourth = document.callouts.get(3).expect("block id callout");
    assert_eq!(fourth.title, "Title");
    assert_eq!(fourth.block_id.as_deref(), Some("note-1"));
    assert_eq!(document.block_ids.len(), 1);
    assert_eq!(
        document.block_ids.first().map(|id| id.id.as_str()),
        Some("note-1")
    );
}

#[test]
fn callouts_and_comments_do_not_leak_out_of_verbatim_blocks() {
    let source = "```\n> [!note] fenced\n```\n%%\n> [!tip] hidden\n%%\n> [!info] real\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.callouts.len(), 1);
    assert_eq!(
        document
            .callouts
            .first()
            .map(|callout| callout.canonical_type),
        Some(CalloutType::Info)
    );
    assert_eq!(document.comments.len(), 1);
    assert_eq!(
        document
            .comments
            .first()
            .map(|comment| comment.text.as_str()),
        Some("> [!tip] hidden")
    );
}

#[test]
fn highlights_parse_plain_and_coloured_spans() {
    let source = "==plain== ==🔴red== `==code==` \\==escaped== ==  ==\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.highlights.len(), 2);

    let plain = document.highlights.first().expect("plain highlight");
    assert_eq!(plain.text, "plain");
    assert_eq!(plain.color, None);

    let coloured = document.highlights.get(1).expect("coloured highlight");
    assert_eq!(coloured.text, "red");
    assert_eq!(coloured.color, Some(HighlightColor::Red));
}

#[test]
fn tags_and_links_inside_highlights_are_still_visible() {
    let document = Document::parse("==see [[Note]] and #tag==\n", "stem");
    assert_eq!(document.links.len(), 1);
    assert!(document.has_tag("tag"));
    assert_eq!(document.highlights.len(), 1);
}

#[test]
fn comments_are_parsed_inline_and_across_lines() {
    let source = "before %%hidden #no [[no]]%% after #yes\n%%\nblock [[no]] #no\n%%\nend\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.comments.len(), 2);

    let inline = document.comments.first().expect("inline comment");
    assert_eq!(inline.text, "hidden #no [[no]]");
    assert_eq!((inline.start_line, inline.end_line), (1, 1));

    let block = document.comments.get(1).expect("block comment");
    assert_eq!(block.text, "block [[no]] #no");
    assert_eq!((block.start_line, block.end_line), (2, 4));

    assert_eq!(document.links.len(), 0);
    let tags: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
    assert_eq!(tags, ["yes"]);
}

#[test]
fn block_ids_attach_to_lines_and_can_stand_alone() {
    let source = "Paragraph text ^para-1\n^alone\nSentence\nNot an id ^bad!\n`code ^no`\n";
    let document = Document::parse(source, "stem");
    assert_eq!(document.block_ids.len(), 2);

    let paragraph = document.block_ids.first().expect("paragraph id");
    assert_eq!(paragraph.id, "para-1");
    assert_eq!(paragraph.line, 1);
    assert_eq!(paragraph.column, 16);

    let alone = document.block_ids.get(1).expect("standalone id");
    assert_eq!(alone.id, "alone");
    assert_eq!(alone.line, 2);
    assert_eq!(alone.column, 1);
}

#[test]
fn unterminated_block_comment_is_flushed_at_eof() {
    let document = Document::parse("%%\nhidden\n", "stem");
    assert_eq!(document.comments.len(), 1);
    let comment = document.comments.first().expect("unterminated comment");
    assert_eq!(comment.text, "hidden");
    assert_eq!((comment.start_line, comment.end_line), (1, 2));
}

#[test]
fn tags_allow_unicode_and_require_a_non_digit() {
    let document = Document::parse("#123 #abc123 #🔥 #naïve #nested/tag\n", "stem");
    let names: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
    assert_eq!(names, ["abc123", "🔥", "naïve", "nested/tag"]);
}

#[test]
fn tags_deduplicate_and_match_ignoring_unicode_case() {
    let document = Document::parse("#Über #über\n", "stem");
    let names: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
    assert_eq!(names, ["Über"]);
    assert!(document.has_tag("über"));
    assert!(document.has_tag("#ÜBER"));
}

#[test]
fn inline_tag_len_matches_the_document_scanner() {
    assert_eq!(inline_tag_len("#tag"), Some(4));
    assert_eq!(inline_tag_len("#🔥"), Some(5));
    assert_eq!(inline_tag_len("#123"), None);
    assert_eq!(inline_tag_len("#123a"), Some(5));
    assert_eq!(inline_tag_len("#"), None);
    assert_eq!(inline_tag_len("tag"), None);
    assert_eq!(inline_tag_len("#nested/tag rest"), Some(11));
}

#[test]
fn callout_aliases_and_default_titles_match_obsidian() {
    assert_eq!(canonical_callout_type("TLDR"), CalloutType::Abstract);
    assert_eq!(canonical_callout_type("cite"), CalloutType::Quote);
    assert_eq!(canonical_callout_type("custom"), CalloutType::Note);
    assert_eq!(callout_default_title("bad-type-two"), "Bad type two");
    assert_eq!(callout_default_title("bad_type"), "Bad_type");
}
#[test]
fn setext_underlines_become_headings() {
    let document = Document::parse("Title\n=====\n\nSub\n---\n", "note");
    let headings: Vec<_> = document
        .headings
        .iter()
        .map(|heading| (heading.level, heading.text.as_str(), heading.line))
        .collect();
    assert_eq!(
        headings,
        [(HeadingLevel::H1, "Title", 1), (HeadingLevel::H2, "Sub", 4)]
    );
}
