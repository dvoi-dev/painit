//! Syntax highlighting that is computed once per code block text.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use painit_core::highlight::Span;

/// Code blocks remembered before the cache starts over.
const MAX_BLOCKS: usize = 256;

type Blocks = HashMap<(String, String), Rc<[Span]>>;

thread_local! {
    static BLOCKS: RefCell<Blocks> = RefCell::new(HashMap::new());
}

/// The token spans of `code` in the language `info` names. Views ask for this
/// on every keystroke or frame, mostly for text that did not change.
pub(crate) fn spans(code: &str, info: Option<&str>) -> Rc<[Span]> {
    let key = (info.unwrap_or_default().to_owned(), code.to_owned());
    BLOCKS.with_borrow_mut(|blocks| {
        if let Some(spans) = blocks.get(&key) {
            return Rc::clone(spans);
        }
        let spans: Rc<[Span]> = painit_core::highlight::highlight(code, info).into();
        if blocks.len() >= MAX_BLOCKS {
            blocks.clear();
        }
        blocks.insert(key, Rc::clone(&spans));
        spans
    })
}

/// Splits `spans` by line, in columns of that line and in their given order.
/// `lines` are the lengths of the lines, which one newline each separates.
pub(crate) fn by_line(spans: &[Span], lines: &[usize]) -> Vec<Vec<Span>> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut offset = 0_usize;
    for len in lines {
        starts.push(offset);
        offset = offset.saturating_add(*len).saturating_add(1);
    }
    let mut out = vec![Vec::new(); lines.len()];
    for span in spans {
        let first = starts
            .partition_point(|start| *start <= span.start)
            .saturating_sub(1);
        let rows = out.iter_mut().zip(starts.iter().zip(lines)).skip(first);
        for (row, (start, len)) in rows {
            if *start >= span.end {
                break;
            }
            let end = start.saturating_add(*len);
            if span.start < end && span.end > *start {
                row.push(Span {
                    start: span.start.saturating_sub(*start),
                    end: span.end.min(end).saturating_sub(*start),
                    ..*span
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{by_line, spans};

    #[test]
    fn spans_are_split_by_line_and_keep_their_order() {
        let code = "/* a\n\nb */ let x = 1;\nlet s = \"t\";";
        let all = spans(code, Some("rust"));
        let lines: Vec<&str> = code.split('\n').collect();
        let lengths: Vec<usize> = lines.iter().map(|line| line.len()).collect();
        let split = by_line(&all, &lengths);
        assert_eq!(split.len(), 4);
        let mut offset = 0;
        for (line, found) in lines.iter().zip(&split) {
            // What a scan over every span finds for this line.
            let expected: Vec<_> = all
                .iter()
                .filter(|span| span.start < offset + line.len() && span.end > offset)
                .map(|span| {
                    (
                        span.start.saturating_sub(offset),
                        span.end.min(offset + line.len()) - offset,
                        span.kind,
                    )
                })
                .collect();
            let found: Vec<_> = found
                .iter()
                .map(|span| (span.start, span.end, span.kind))
                .collect();
            assert_eq!(found, expected);
            offset += line.len() + 1;
        }
    }
}
