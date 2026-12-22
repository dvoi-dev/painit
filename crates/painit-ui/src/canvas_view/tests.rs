use super::{clean_preview_line, load_preview, parse_canvas, resolve_path, wrap_text};
use std::path::Path;

#[test]
fn a_canvas_embed_builds_only_when_the_canvas_has_cards() {
    let theme = crate::theme::Theme::default();
    assert!(super::embed_minimap("", theme).is_none());
    assert!(super::embed_minimap(r#"{"nodes":[],"edges":[]}"#, theme).is_none());
    let board = r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"A"}],"edges":[]}"#;
    assert!(super::embed_minimap(board, theme).is_some());
}

#[test]
fn an_empty_file_is_an_empty_canvas() {
    assert_eq!(parse_canvas("").expect("empty").nodes.len(), 0);
    assert_eq!(parse_canvas("  \n").expect("blank").edges.len(), 0);
}

#[test]
fn a_relative_path_resolves_against_the_vault() {
    assert_eq!(
        resolve_path(Path::new("Board.canvas"), Path::new("/vault")),
        Path::new("/vault/Board.canvas")
    );
    assert_eq!(
        resolve_path(Path::new("/tmp/Board.canvas"), Path::new("/vault")),
        Path::new("/tmp/Board.canvas")
    );
}

#[test]
fn previews_strip_markdown_markers() {
    assert_eq!(clean_preview_line("## Heading"), "Heading");
    assert_eq!(clean_preview_line("> quote"), "quote");
    assert_eq!(clean_preview_line("- item"), "item");
}

#[test]
fn previews_can_select_a_heading_section() {
    let dir = std::env::temp_dir().join(format!("painit-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("note.md");
    std::fs::write(
        &path,
        "---\ntitle: x\n---\n# A\nalpha\n# B\nbeta\ngamma\n# C\n",
    )
    .expect("note");
    let preview = load_preview(&dir, "note.md", Some("B"));
    assert_eq!(preview.lines, ["B", "beta", "gamma"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn text_wraps_on_words_and_keeps_blank_lines() {
    assert_eq!(wrap_text("one two three", 7), ["one two", "three"]);
    assert_eq!(wrap_text("a\n\nb", 4), ["a", "", "b"]);
}
