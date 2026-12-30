//! Replaces fenced code blocks claimed by plugins with their Markdown output.

/// Replaces fenced blocks of claimed languages with each plugin's Markdown.
pub(super) fn apply_code_block_renderers(
    source: &str,
    languages: &[String],
    mut render: impl FnMut(&str, &str) -> Result<String, String>,
) -> String {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut out = String::with_capacity(source.len());
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        let trimmed = line.trim_start();
        if let Some((marker, marker_len, info)) = code_fence_open(trimmed)
            && let Some(end) =
                find_code_fence_close(&lines, index.saturating_add(1), marker, marker_len)
        {
            let language = info.split_whitespace().next().unwrap_or_default();
            if languages
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(language))
            {
                let block = lines
                    .get(index.saturating_add(1)..end)
                    .unwrap_or_default()
                    .join("\n");
                match render(language, &block) {
                    Ok(markdown) => {
                        out.push_str(markdown.trim_end_matches('\n'));
                        if end.saturating_add(1) < lines.len() {
                            out.push('\n');
                        }
                        index = end.saturating_add(1);
                        continue;
                    }
                    Err(message) => {
                        out.push_str("> **Plugin error:** ");
                        out.push_str(
                            message
                                .lines()
                                .next()
                                .unwrap_or("code block renderer failed"),
                        );
                        out.push_str("\n\n");
                        push_source_lines(&mut out, &lines, index, end);
                        if end.saturating_add(1) < lines.len() {
                            out.push('\n');
                        }
                        index = end.saturating_add(1);
                        continue;
                    }
                }
            }
        }
        out.push_str(line);
        if index.saturating_add(1) < lines.len() {
            out.push('\n');
        }
        index = index.saturating_add(1);
    }
    out
}

fn code_fence_open(line: &str) -> Option<(char, usize, &str)> {
    let marker = line.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = line.chars().take_while(|ch| *ch == marker).count();
    if count < 3 {
        return None;
    }
    let info = line.get(count..)?.trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    Some((marker, count, info))
}

fn find_code_fence_close(
    lines: &[&str],
    start: usize,
    marker: char,
    marker_len: usize,
) -> Option<usize> {
    let mut index = start;
    while let Some(line) = lines.get(index) {
        let trimmed = line.trim_start();
        let count = trimmed.chars().take_while(|ch| *ch == marker).count();
        if count >= marker_len
            && trimmed
                .get(count..)
                .is_some_and(|rest| rest.trim().is_empty())
        {
            return Some(index);
        }
        index = index.saturating_add(1);
    }
    None
}

fn push_source_lines(out: &mut String, lines: &[&str], start: usize, end: usize) {
    let mut index = start;
    while index <= end {
        let Some(line) = lines.get(index) else {
            break;
        };
        if index > start {
            out.push('\n');
        }
        out.push_str(line);
        index = index.saturating_add(1);
    }
}
