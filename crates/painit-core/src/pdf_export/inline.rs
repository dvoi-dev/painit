//! Inline Markdown of one line, and `%%` comments, as the PDF export reads them.

use super::{Font, Run};

/// Returns the fence marker and length a line opens a code block with.
pub(super) fn opening_fence(trimmed: &str) -> Option<(char, usize)> {
    let marker = trimmed
        .chars()
        .next()
        .filter(|ch| matches!(ch, '`' | '~'))?;
    let length = trimmed.chars().take_while(|ch| *ch == marker).count();
    let info = trimmed.get(length..)?;
    (length >= 3 && (marker != '`' || !info.contains('`'))).then_some((marker, length))
}

/// Whether a line closes the code block `fence` opened.
pub(super) fn closes_fence(trimmed: &str, (marker, length): (char, usize)) -> bool {
    let run = trimmed.chars().take_while(|ch| *ch == marker).count();
    run >= length
        && trimmed
            .get(run..)
            .is_some_and(|rest| rest.trim().is_empty())
}

/// Splits blockquote markers off a line, returning the quote depth and the
/// remaining content.
pub(super) fn strip_quote_prefix(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start_matches(' ');
        if rest.len() - trimmed.len() > 3 {
            break;
        }
        let Some(after) = trimmed.strip_prefix('>') else {
            break;
        };
        depth += 1;
        rest = after.strip_prefix(' ').unwrap_or(after);
    }
    (depth, rest)
}

/// Removes `%%comments%%` outside code. A line left empty by it is dropped.
pub(super) fn strip_comments(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut fence: Option<(char, usize, usize)> = None;
    let mut in_comment = false;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        offset += line.len();
        let text = line.trim_end_matches('\n');
        let (quote_depth, content) = strip_quote_prefix(text);
        if !in_comment {
            let trimmed = content.trim_start();
            if let Some((marker, length, fence_depth)) = fence {
                if quote_depth < fence_depth {
                    fence = None;
                } else {
                    if quote_depth == fence_depth && closes_fence(trimmed, (marker, length)) {
                        fence = None;
                    }
                    out.push_str(line);
                    continue;
                }
            }
            if let Some((marker, length)) = opening_fence(trimmed) {
                fence = Some((marker, length, quote_depth));
                out.push_str(line);
                continue;
            }
        }
        let rest_of_note = body.get(offset..).unwrap_or_default();
        let started_in_comment = in_comment;
        let (kept, commented) = strip_line(text, &mut in_comment, rest_of_note);
        if (commented || started_in_comment) && kept.trim().is_empty() {
            continue;
        }
        out.push_str(&kept);
        out.push('\n');
    }
    out
}

/// Returns the visible part of a line and whether a comment was cut from it.
fn strip_line(line: &str, in_comment: &mut bool, rest_of_note: &str) -> (String, bool) {
    let mut kept = String::with_capacity(line.len());
    let mut commented = false;
    let mut rest = line;
    while !rest.is_empty() {
        if *in_comment {
            commented = true;
            let Some(end) = rest.find("%%") else {
                break;
            };
            *in_comment = false;
            rest = rest.get(end + 2..).unwrap_or_default();
        } else if rest.starts_with('`') {
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let span = code_span_end(rest, ticks).unwrap_or(ticks);
            kept.push_str(rest.get(..span).unwrap_or_default());
            rest = rest.get(span..).unwrap_or_default();
        } else if let Some(after) = rest.strip_prefix("%%") {
            // A lone `%%` in running text is literal; one that starts a line or
            // is closed later opens a comment.
            if kept.trim().is_empty() || after.contains("%%") || rest_of_note.contains("%%") {
                *in_comment = true;
                commented = true;
            } else {
                kept.push_str("%%");
            }
            rest = after;
        } else {
            let mut chars = rest.chars();
            if let Some(ch) = chars.next() {
                kept.push(ch);
                if ch == '\\'
                    && let Some(escaped) = chars.next()
                {
                    kept.push(escaped);
                }
            }
            rest = chars.as_str();
        }
    }
    (kept, commented)
}

/// Returns the byte length of the code span `text` starts with: `ticks`
/// backticks, content, and a run of exactly as many.
fn code_span_end(text: &str, ticks: usize) -> Option<usize> {
    let mut at = ticks;
    while let Some(found) = text.get(at..)?.find('`') {
        let start = at + found;
        let run = text.get(start..)?;
        let length = run.len() - run.trim_start_matches('`').len();
        if length == ticks {
            return Some(start + length);
        }
        at = start + length;
    }
    None
}

#[derive(Debug)]
enum Token {
    /// Text with a font of its own, or the surrounding emphasis when `None`.
    Text(String, Option<Font>),
    Delimiter(Delimiter),
}

/// A run of `*` or `_` that may open or close emphasis.
#[derive(Debug)]
struct Delimiter {
    marker: char,
    /// Characters not yet used by a pair; they are printed.
    left: usize,
    length: usize,
    can_open: bool,
    can_close: bool,
    /// One per pair opened or closed here; `true` for bold.
    opens: Vec<bool>,
    closes: Vec<bool>,
}

/// Splits a line into runs. Only matched delimiters are consumed, and nothing
/// inside a code span is read as markup.
pub(super) fn parse_inline(text: &str, base: Font) -> Vec<Run> {
    let mut tokens = Vec::new();
    tokenize(text, &mut tokens);
    pair_delimiters(&mut tokens);

    let mut bold = usize::from(matches!(base, Font::Bold | Font::BoldItalic));
    let mut italic = usize::from(matches!(base, Font::Italic | Font::BoldItalic));
    let mut runs: Vec<Run> = Vec::new();
    for token in tokens {
        let (text, font) = match token {
            Token::Text(text, font) => (text, font.unwrap_or_else(|| compose(bold, italic))),
            Token::Delimiter(delimiter) => {
                for strong in &delimiter.closes {
                    let depth = if *strong { &mut bold } else { &mut italic };
                    *depth = depth.saturating_sub(1);
                }
                let literal = delimiter.marker.to_string().repeat(delimiter.left);
                let font = compose(bold, italic);
                for strong in &delimiter.opens {
                    *(if *strong { &mut bold } else { &mut italic }) += 1;
                }
                (literal, font)
            }
        };
        if text.is_empty() {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.font == font => run.text.push_str(&text),
            _ => runs.push(Run { text, font }),
        }
    }
    runs
}

const fn compose(bold: usize, italic: usize) -> Font {
    match (bold > 0, italic > 0) {
        (true, true) => Font::BoldItalic,
        (true, false) => Font::Bold,
        (false, true) => Font::Italic,
        (false, false) => Font::Regular,
    }
}

fn push_text(tokens: &mut Vec<Token>, text: &str) {
    if let Some(Token::Text(last, None)) = tokens.last_mut() {
        last.push_str(text);
    } else {
        tokens.push(Token::Text(text.to_owned(), None));
    }
}

fn tokenize(text: &str, tokens: &mut Vec<Token>) {
    let mut previous = None;
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let consumed = match ch {
            '\\' => match rest.chars().nth(1) {
                Some(escaped) if escaped.is_ascii_punctuation() => {
                    push_text(tokens, &escaped.to_string());
                    2
                }
                _ => {
                    push_text(tokens, "\\");
                    1
                }
            },
            '`' => code_token(rest, tokens),
            '*' | '_' => delimiter_token(rest, ch, previous, tokens),
            '!' | '[' => link_token(rest, tokens).unwrap_or_else(|| {
                push_text(tokens, &ch.to_string());
                1
            }),
            _ => {
                push_text(tokens, &ch.to_string());
                ch.len_utf8()
            }
        };
        previous = rest
            .get(..consumed)
            .and_then(|used| used.chars().next_back());
        rest = rest.get(consumed..).unwrap_or_default();
    }
}

fn code_token(rest: &str, tokens: &mut Vec<Token>) -> usize {
    let ticks = rest.len() - rest.trim_start_matches('`').len();
    let Some(end) = code_span_end(rest, ticks) else {
        push_text(tokens, rest.get(..ticks).unwrap_or_default());
        return ticks;
    };
    let mut code = rest.get(ticks..end - ticks).unwrap_or_default();
    if let Some(inner) = code
        .strip_prefix(' ')
        .and_then(|code| code.strip_suffix(' '))
        && !inner.trim().is_empty()
    {
        code = inner;
    }
    tokens.push(Token::Text(code.to_owned(), Some(Font::Mono)));
    end
}

fn delimiter_token(
    rest: &str,
    marker: char,
    previous: Option<char>,
    tokens: &mut Vec<Token>,
) -> usize {
    let length = rest.len() - rest.trim_start_matches(marker).len();
    let next = rest.get(length..).and_then(|after| after.chars().next());
    let space = |ch: Option<char>| ch.is_none_or(char::is_whitespace);
    let punct = |ch: Option<char>| ch.is_some_and(|ch| ch.is_ascii_punctuation());
    let left = !space(next) && (!punct(next) || space(previous) || punct(previous));
    let right = !space(previous) && (!punct(previous) || space(next) || punct(next));
    let (can_open, can_close) = if marker == '_' {
        (
            left && (!right || punct(previous)),
            right && (!left || punct(next)),
        )
    } else if length == 1
        && previous.is_some_and(char::is_alphanumeric)
        && next.is_some_and(char::is_alphanumeric)
    {
        // `w*h*d` is arithmetic, not emphasis.
        (false, false)
    } else {
        (left, right)
    };
    tokens.push(Token::Delimiter(Delimiter {
        marker,
        left: length,
        length,
        can_open,
        can_close,
        opens: Vec::new(),
        closes: Vec::new(),
    }));
    length
}

/// Reads an embed, wikilink or Markdown link at the start of `rest`.
fn link_token(rest: &str, tokens: &mut Vec<Token>) -> Option<usize> {
    if let Some(inner) = rest.strip_prefix("![[") {
        let end = inner.find("]]")?;
        tokens.push(Token::Text(
            embed_label(inner.get(..end)?),
            Some(Font::Italic),
        ));
        return Some(end + 5);
    }
    if let Some(inner) = rest.strip_prefix("[[") {
        let end = inner.find("]]")?;
        push_text(tokens, &wiki_label(inner.get(..end)?));
        return Some(end + 4);
    }
    let inner = rest.strip_prefix('[')?;
    let label_end = inner.find(']')?;
    let label = inner.get(..label_end)?;
    let target = inner.get(label_end + 1..)?.strip_prefix('(')?;
    let mut depth = 0_usize;
    let (end, _) = target.char_indices().find(|&(_, ch)| match ch {
        '(' => {
            depth += 1;
            false
        }
        ')' if depth == 0 => true,
        ')' => {
            depth -= 1;
            false
        }
        _ => false,
    })?;
    let destination = target.get(..end)?;
    if label.is_empty() {
        push_text(tokens, destination);
    } else {
        tokenize(label, tokens);
        if !destination.is_empty() && destination != label {
            push_text(tokens, &format!(" ({destination})"));
        }
    }
    // Both brackets and both parentheses.
    Some(label.len() + destination.len() + 4)
}

fn wiki_label(target: &str) -> String {
    let (name, alias) = target
        .split_once('|')
        .map_or((target, None), |(name, alias)| (name, Some(alias)));
    let name = name.split('#').next().unwrap_or(name);
    alias.unwrap_or(name).to_owned()
}

fn embed_label(target: &str) -> String {
    let (name, alias) = target
        .split_once('|')
        .map_or((target, None), |(name, alias)| (name, Some(alias)));
    let clean = name.split('#').next().unwrap_or(name);
    alias.map_or_else(
        || format!("[Embedded: {clean}]"),
        |alias| format!("[{alias}]"),
    )
}

/// Matches closers to the nearest opener, as `CommonMark` does.
fn pair_delimiters(tokens: &mut [Token]) {
    for index in 0..tokens.len() {
        let (before, rest) = tokens.split_at_mut(index);
        let Some(Token::Delimiter(closer)) = rest.first_mut() else {
            continue;
        };
        while closer.can_close && closer.left > 0 {
            let found = before.iter().rposition(|token| {
                matches!(token, Token::Delimiter(opener)
                    if opener.marker == closer.marker
                        && opener.can_open
                        && opener.left > 0
                        && !((opener.can_close || closer.can_open)
                            && (opener.length + closer.length).is_multiple_of(3)
                            && !closer.length.is_multiple_of(3)))
            });
            let Some(found) = found else {
                break;
            };
            let Some((Token::Delimiter(opener), between)) =
                before.get_mut(found..).and_then(<[Token]>::split_first_mut)
            else {
                break;
            };
            let strong = opener.left >= 2 && closer.left >= 2;
            let used = if strong { 2 } else { 1 };
            opener.left -= used;
            closer.left -= used;
            opener.opens.push(strong);
            closer.closes.push(strong);
            // Delimiters inside a pair cannot pair across it.
            for token in between {
                if let Token::Delimiter(inner) = token {
                    inner.can_open = false;
                    inner.can_close = false;
                }
            }
        }
    }
}
