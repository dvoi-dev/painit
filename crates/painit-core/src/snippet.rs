//! Declarative snippet packs: trigger matching and body expansion.
//!
//! A snippet pack maps a short trigger, such as `;todo`, to a Markdown body.
//! The editor expands a snippet when `Tab` is pressed with the trigger ending
//! at the caret, or when the snippet is chosen from the `/` slash menu. The
//! body uses the same `{{date}}`, `{{time}}`, and `{{title}}` placeholders as
//! template notes.

use std::ops::Range;

use crate::templates::{self, Context, UnsupportedTokens};

/// One Markdown snippet from a declarative snippet pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// Text typed in the editor to trigger expansion.
    pub trigger: String,
    /// Markdown inserted when the trigger fires.
    pub body: String,
    /// Optional description shown in the slash menu.
    pub description: Option<String>,
}

/// A snippet trigger ending at the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Triggered {
    /// Index of the matching snippet in the searched slice.
    pub index: usize,
    /// Byte range of the trigger on its line, ending at the caret.
    pub range: Range<usize>,
}

/// Finds the snippet whose trigger ends at the end of `before`, the line text
/// from the line start to the caret.
///
/// The longest matching trigger wins; equal lengths keep pack order. A trigger
/// that starts with a word character must start a word, so `todo` expands
/// after a space or at the line start but not inside `mytodo`.
#[must_use]
pub fn trigger(before: &str, snippets: &[Snippet]) -> Option<Triggered> {
    let mut best: Option<Triggered> = None;
    for (index, snippet) in snippets.iter().enumerate() {
        let trigger = snippet.trigger.as_str();
        if trigger.is_empty() || !before.ends_with(trigger) {
            continue;
        }
        let Some(start) = before.len().checked_sub(trigger.len()) else {
            continue;
        };
        if !before.is_char_boundary(start) {
            continue;
        }
        let starts_word = trigger
            .chars()
            .next()
            .is_some_and(|character| character.is_alphanumeric() || character == '_');
        if starts_word
            && let Some(previous) = before
                .get(..start)
                .and_then(|prefix| prefix.chars().next_back())
            && (previous.is_alphanumeric() || previous == '_')
        {
            continue;
        }
        let candidate = Triggered {
            index,
            range: start..before.len(),
        };
        if best
            .as_ref()
            .is_none_or(|current| candidate.range.len() > current.range.len())
        {
            best = Some(candidate);
        }
    }
    best
}

/// Expands a snippet body with template placeholders.
///
/// # Errors
///
/// Returns [`UnsupportedTokens`] when a `{{date}}` or `{{time}}` format holds
/// a moment token painit cannot render.
pub fn expand(body: &str, cx: &Context<'_>) -> Result<String, UnsupportedTokens> {
    templates::try_expand(body, cx)
}

#[cfg(test)]
mod tests {
    use super::{Snippet, expand, trigger};
    use crate::templates::{Context, DEFAULT_DATE_FORMAT, DEFAULT_TIME_FORMAT, Stamp};

    fn snippet(trigger: &str, body: &str) -> Snippet {
        Snippet {
            trigger: trigger.to_owned(),
            body: body.to_owned(),
            description: None,
        }
    }

    #[test]
    fn the_longest_trigger_at_the_caret_wins() {
        let snippets = vec![
            snippet(";", "semicolon"),
            snippet(";todo", "- [ ] "),
            snippet("todo", "plain"),
        ];
        let found = trigger(";todo", &snippets).expect("triggers");
        assert_eq!(found.index, 1);
        assert_eq!(found.range, 0..5);
        let found = trigger(";", &snippets).expect("triggers");
        assert_eq!(found.index, 0);
        assert_eq!(found.range, 0..1);
        assert!(trigger(";todo ", &snippets).is_none());
    }

    #[test]
    fn word_triggers_do_not_expand_inside_a_word() {
        let snippets = vec![snippet("todo", "- [ ] ")];
        assert!(trigger("todo", &snippets).is_some());
        assert!(trigger("do todo", &snippets).is_some());
        assert!(trigger("(todo", &snippets).is_some());
        assert!(trigger("mytodo", &snippets).is_none());
        assert!(trigger("my_todo", &snippets).is_none());
    }

    #[test]
    fn a_trigger_starting_with_an_underscore_still_needs_a_word_start() {
        let snippets = vec![snippet("_todo", "- [ ] ")];
        assert!(trigger("_todo", &snippets).is_some());
        assert!(trigger("do _todo", &snippets).is_some());
        assert!(trigger("(_todo", &snippets).is_some());
        assert!(trigger("my_todo", &snippets).is_none());
        assert!(trigger("x_todo", &snippets).is_none());
    }

    #[test]
    fn punctuation_triggers_expand_after_any_character() {
        let snippets = vec![snippet(";todo", "- [ ] ")];
        assert!(trigger(";todo", &snippets).is_some());
        assert!(trigger("see;todo", &snippets).is_some());
        assert!(trigger(";tod", &snippets).is_none());
    }

    #[test]
    fn multibyte_text_before_a_trigger_keeps_byte_ranges() {
        let snippets = vec![snippet(";todo", "- [ ] ")];
        let before = "héllo ;todo";
        let found = trigger(before, &snippets).expect("triggers");
        assert_eq!(before.get(found.range), Some(";todo"));
    }

    #[test]
    fn bodies_expand_template_placeholders() {
        let cx = Context {
            at: Stamp {
                year: 2026,
                month: 10,
                day: 18,
                hour: 16,
                minute: 58,
                second: 13,
                offset_seconds: 0,
            },
            date_format: DEFAULT_DATE_FORMAT,
            time_format: DEFAULT_TIME_FORMAT,
            title: "Journal",
        };
        assert_eq!(
            expand("## {{date}} {{title}} {{time}}", &cx).expect("expands"),
            "## 2026-10-18 Journal 16:58"
        );
        assert!(expand("{{date:invalid-token}}", &cx).is_err());
    }
}
