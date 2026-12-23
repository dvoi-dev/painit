use super::{find_literal, replace_literal};
use crate::index::CaseSensitivity;

#[test]
fn replaces_literally_and_counts_each_hit() {
    let (text, count) = replace_literal(
        "cat sat on the CAT mat",
        "cat",
        "dog",
        CaseSensitivity::Insensitive,
    );
    assert_eq!(count, 2);
    assert_eq!(text, "dog sat on the dog mat");

    let (text, count) = replace_literal("cat CAT", "cat", "dog", CaseSensitivity::Sensitive);
    assert_eq!(count, 1);
    assert_eq!(text, "dog CAT");
}

#[test]
fn empty_needle_changes_nothing() {
    assert_eq!(
        find_literal("abc", "", CaseSensitivity::Sensitive),
        Vec::<std::ops::Range<usize>>::new()
    );
    let (text, count) = replace_literal("abc", "", "x", CaseSensitivity::Insensitive);
    assert_eq!(text, "abc");
    assert_eq!(count, 0);
}

#[test]
fn unicode_folding_keeps_whole_character_ranges() {
    let ranges = find_literal("Grüße GEMÜSE", "grüße", CaseSensitivity::Insensitive);
    assert_eq!(ranges, vec![0.."Grüße".len()]);
}

#[test]
fn deeply_nested_queries_parse_without_overflowing_the_stack() {
    for unit in ["(", "-", "file:", "-(", "[a:"] {
        let parsed = super::parse_search(&unit.repeat(100_000));
        let _ = parsed.is_empty();
    }
    assert!(!super::parse_search("((((needle))))").is_empty());
}
