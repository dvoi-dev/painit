// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Syntax highlighting for fenced code, compatible with Obsidian's.
//!
//! Obsidian highlights a rendered code block with Prism.js, so a community
//! theme styles `.token.keyword` and the **token names are the compatibility
//! surface**. This module is a port of Prism rather than a wrapper round
//! another highlighter: [`engine`] is its tokenizer and [`languages`] its
//! grammars, ported from the same upstream source.
//!
//! A language with no ported grammar comes back as no spans at all, which
//! renders the block plain — what Obsidian does for a fence whose language
//! Prism has not got.

pub mod compiled;
pub mod engine;
pub mod grammar;
mod hooks;
pub mod languages;

pub use engine::{Node, Span, Token, spans, to_html, tokenize};
pub use languages::{LANGUAGES, grammar as grammar_for, resolve};

/// Returns the language a fence's info string names: its first word,
/// lowercased.
///
/// Obsidian takes the first word and lowercases it, and a word holding
/// anything but `[A-Za-z0-9_-]` does not resolve at all — `c#` and `C++` are
/// `language-none`.
#[must_use]
pub fn language_of(info: Option<&str>) -> Option<String> {
    let word = info?.split_whitespace().next()?;
    if word.is_empty()
        || !word.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
    {
        return None;
    }
    Some(word.to_ascii_lowercase())
}

/// Returns `code` tokenized as the language `name` resolves to, or `None` when
/// no grammar is ported for the name.
///
/// Hooks are not ported: Scoria's PHP, JSX and fenced-Markdown passes rewrite
/// tokens after the grammar runs. The base grammar still produces the Prism
/// token names a theme styles.
#[must_use]
pub fn tokenize_language(code: &str, name: &str) -> Option<Vec<Node>> {
    hooks::tokenize_language(code, name)
}

/// Returns every token span in `code`, for the fence's info string.
///
/// The info string is resolved the way Obsidian resolves it (the first word,
/// lowercased), and a name no grammar is ported for gives no spans. Spans are
/// flat and in painting order: a nested token comes after the one that holds
/// it, so a painter applying them in sequence ends on the innermost, which is
/// how the cascade resolves a nested span.
#[must_use]
pub fn highlight(code: &str, info: Option<&str>) -> Vec<Span> {
    language_of(info)
        .and_then(|name| tokenize_language(code, &name))
        .map_or_else(Vec::new, |nodes| spans(&nodes))
}

#[cfg(test)]
mod tests {
    use super::{highlight, language_of, tokenize_language};
    use crate::highlight::engine::spans;

    fn kinds(code: &str, language: &str) -> Vec<&'static str> {
        tokenize_language(code, language).map_or_else(Vec::new, |nodes| {
            spans(&nodes).into_iter().map(|span| span.kind).collect()
        })
    }

    #[test]
    fn the_info_string_resolves_the_way_obsidian_resolves_it() {
        assert_eq!(language_of(Some("rust")), Some("rust".to_owned()));
        assert_eq!(language_of(Some("Rust ignore")), Some("rust".to_owned()));
        assert_eq!(language_of(Some("  js  ")), Some("js".to_owned()));
        assert_eq!(language_of(Some("c++")), None);
        assert_eq!(language_of(Some("c#")), None);
        assert_eq!(language_of(Some("")), None);
        assert_eq!(language_of(None), None);
    }

    #[test]
    fn a_language_with_no_grammar_has_no_spans() {
        assert_eq!(highlight("fn main() {}", Some("brainfuck")), Vec::new());
        assert_eq!(highlight("fn main() {}", None), Vec::new());
    }

    #[test]
    fn rust_names_keywords_comments_strings_and_numbers() {
        let code = "// note\nfn main() { let s = \"hi\"; let n = 42; }";
        let kinds = kinds(code, "rust");
        assert!(kinds.contains(&"comment"), "{kinds:?}");
        assert!(kinds.contains(&"keyword"), "{kinds:?}");
        assert!(kinds.contains(&"string"), "{kinds:?}");
        assert!(kinds.contains(&"number"), "{kinds:?}");
    }

    #[test]
    fn python_names_keywords_and_strings() {
        let kinds = kinds("def greet(name):\n    return f\"hi {name}\"\n", "python");
        assert!(kinds.contains(&"keyword"), "{kinds:?}");
        assert!(kinds.contains(&"string"), "{kinds:?}");
    }

    #[test]
    fn json_and_yaml_name_their_structural_tokens() {
        let json = kinds(r#"{"a": true, "b": 2, "c": null}"#, "json");
        assert!(json.contains(&"property"), "{json:?}");
        assert!(json.contains(&"boolean"), "{json:?}");
        assert!(json.contains(&"number"), "{json:?}");
        assert!(json.contains(&"null"), "{json:?}");

        let yaml = kinds("key: value\nlist:\n  - one\n", "yaml");
        assert!(yaml.contains(&"key"), "{yaml:?}");
    }

    #[test]
    fn toml_names_keys_and_tables() {
        let kinds = kinds(
            "[package]\nname = \"painit\"\nversion = \"0.1.0\"\n",
            "toml",
        );
        assert!(kinds.contains(&"key"), "{kinds:?}");
        assert!(kinds.contains(&"string"), "{kinds:?}");
    }

    #[test]
    fn bash_names_comments_variables_and_strings() {
        let kinds = kinds("#!/bin/sh\n# note\necho \"$HOME\"\n", "bash");
        assert!(kinds.contains(&"shebang"), "{kinds:?}");
        assert!(kinds.contains(&"comment"), "{kinds:?}");
        assert!(kinds.contains(&"string"), "{kinds:?}");
    }

    #[test]
    fn clike_languages_name_keywords_and_comments() {
        for language in ["c", "cpp", "go", "java"] {
            let kinds = kinds("// note\nint main() { return 0; }\n", language);
            assert!(kinds.contains(&"comment"), "{language}: {kinds:?}");
            assert!(kinds.contains(&"keyword"), "{language}: {kinds:?}");
        }
    }

    #[test]
    fn html_and_css_name_tags_attributes_and_selectors() {
        let html = kinds("<p class=\"note\">hi</p>", "html");
        assert!(html.contains(&"tag"), "{html:?}");
        assert!(html.contains(&"attr-name"), "{html:?}");

        let css = kinds("p { color: red; }", "css");
        assert!(css.contains(&"selector"), "{css:?}");
        assert!(css.contains(&"property"), "{css:?}");
    }

    #[test]
    fn markdown_names_headings_and_urls() {
        let kinds = kinds("# Title\n\n[link](https://example.com)\n", "markdown");
        assert!(kinds.contains(&"title"), "{kinds:?}");
        assert!(kinds.contains(&"url"), "{kinds:?}");
    }

    #[test]
    fn sql_and_diff_name_their_own_tokens() {
        let sql = kinds("-- note\nSELECT * FROM users WHERE id = 1;", "sql");
        assert!(sql.contains(&"comment"), "{sql:?}");
        assert!(sql.contains(&"keyword"), "{sql:?}");

        // Prism names the marker `deleted-sign` / `inserted-sign` and
        // carries `deleted` / `inserted` as its alias class.
        let diff = kinds("-old line\n+new line\n", "diff");
        assert!(diff.contains(&"deleted-sign"), "{diff:?}");
        assert!(diff.contains(&"inserted-sign"), "{diff:?}");
    }

    #[test]
    fn aliases_select_the_same_grammar() {
        assert_eq!(kinds("let x = 1;", "js"), kinds("let x = 1;", "javascript"));
        assert_eq!(kinds("key = 1", "yml"), kinds("key = 1", "yaml"));
    }
}
