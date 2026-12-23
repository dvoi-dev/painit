//! Relevance scoring for full-text and quick-switcher searches.

use super::{
    BACKLINK_SNIPPET_CHARS, CaseSensitivity, ContentMatch, IndexedNote, MatchField, SearchHit,
};

/// Scores a note for a full-text search, including the tag-filter bonus.
pub(super) fn score_note(
    note: &IndexedNote,
    needle: &str,
    sensitivity: CaseSensitivity,
    tag_bonus: usize,
) -> Option<SearchHit> {
    let tag_bonus = u32::try_from(tag_bonus).map_or(u32::MAX, |count| count.saturating_mul(300));

    let mut best_score = 0;
    let mut matched_field = MatchField::Content;
    let mut content = ContentMatch {
        line: None,
        snippet: None,
    };

    if let Some(score) = title_score(note, needle, sensitivity) {
        best_score = score;
        matched_field = MatchField::Title;
    }
    if let Some(score) = alias_score(note, needle, sensitivity)
        && score > best_score
    {
        best_score = score;
        matched_field = MatchField::Alias;
    }
    let note_path_score = path_score(note, needle, sensitivity);
    if note_path_score > best_score {
        best_score = note_path_score;
        matched_field = MatchField::Path;
    }
    if let Some(found) = content_match(note, needle, sensitivity) {
        if best_score == 0 {
            best_score = 100;
            matched_field = MatchField::Content;
        }
        content = found;
    }

    if best_score == 0 {
        return None;
    }

    Some(SearchHit {
        note: note.id.clone(),
        title: note.title.clone(),
        score: best_score.saturating_add(tag_bonus),
        matched_field,
        line: content.line,
        snippet: content.snippet,
    })
}

/// Returns the score for a title match.
pub(super) fn title_score(
    note: &IndexedNote,
    needle: &str,
    sensitivity: CaseSensitivity,
) -> Option<u32> {
    let title = match sensitivity {
        CaseSensitivity::Sensitive => note.title.as_str(),
        CaseSensitivity::Insensitive => note.title_lower.as_str(),
    };
    if title == needle {
        Some(1000)
    } else if title.starts_with(needle) {
        Some(900)
    } else if title.contains(needle) {
        Some(800)
    } else {
        None
    }
}

/// Returns the score for an alias match.
pub(super) fn alias_score(
    note: &IndexedNote,
    needle: &str,
    sensitivity: CaseSensitivity,
) -> Option<u32> {
    note.aliases
        .iter()
        .zip(note.aliases_lower.iter())
        .filter_map(|(alias, alias_lower)| {
            let value = match sensitivity {
                CaseSensitivity::Sensitive => alias.as_str(),
                CaseSensitivity::Insensitive => alias_lower.as_str(),
            };
            if value == needle {
                Some(700)
            } else if value.contains(needle) {
                Some(600)
            } else {
                None
            }
        })
        .max()
}

/// Returns the score for a path match.
pub(super) fn path_score(note: &IndexedNote, needle: &str, sensitivity: CaseSensitivity) -> u32 {
    let matched = match sensitivity {
        CaseSensitivity::Sensitive => note.path.as_str().contains(needle),
        CaseSensitivity::Insensitive => note.path_lower.contains(needle),
    };
    if matched { 500 } else { 0 }
}

pub(super) fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let needle_bytes = needle.as_bytes();
    if needle_bytes.is_empty() {
        return Some(0);
    }
    haystack
        .as_bytes()
        .windows(needle_bytes.len())
        .position(|window| window.eq_ignore_ascii_case(needle_bytes))
}

/// Finds the first content line matching `needle`.
pub(super) fn content_match(
    note: &IndexedNote,
    needle: &str,
    sensitivity: CaseSensitivity,
) -> Option<ContentMatch> {
    let content = note.content.as_ref()?;
    let text = content.as_str();
    let line_offset = match sensitivity {
        CaseSensitivity::Sensitive => {
            let byte_index = text.find(needle)?;
            text.get(..byte_index)
                .map_or(0, |prefix| prefix.matches('\n').count())
        }
        CaseSensitivity::Insensitive if text.is_ascii() && needle.is_ascii() => {
            let byte_index = find_ascii_case_insensitive(text, needle)?;
            text.get(..byte_index)
                .map_or(0, |prefix| prefix.matches('\n').count())
        }
        CaseSensitivity::Insensitive => {
            let lowered = text.to_lowercase();
            let byte_index = lowered.find(needle)?;
            lowered
                .get(..byte_index)
                .map_or(0, |prefix| prefix.matches('\n').count())
        }
    };
    let line = u32::try_from(line_offset).map_or(u32::MAX, |offset| offset.saturating_add(1));
    Some(ContentMatch {
        line: Some(line),
        snippet: content.snippet(line, BACKLINK_SNIPPET_CHARS),
    })
}

/// Scores a note for the quick switcher.
pub(super) fn quick_switch_score(note: &IndexedNote, needle: &str) -> Option<u32> {
    if needle.is_empty() {
        return Some(0);
    }
    if note.title_lower == needle {
        return Some(1000);
    }
    if note.title_lower.starts_with(needle) {
        return Some(900);
    }
    if note.title_lower.contains(needle) {
        return Some(800);
    }
    if note
        .aliases_lower
        .iter()
        .any(|alias| alias.contains(needle))
    {
        return Some(700);
    }
    if note.path_lower.contains(needle) {
        return Some(600);
    }
    None
}
