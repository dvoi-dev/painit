//! Syntax highlighting that is computed once per code block text.
//!
//! Views ask for this on every keystroke or frame. A small block is
//! highlighted at once. A large one is highlighted in the background: until
//! that is done its unchanged lines keep the colors they had, and only the
//! changed ones are looked at on their own.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AsyncApp};
use painit_core::highlight::Span;

use crate::editor_lines::{common_prefix, common_suffix};
use crate::editor_preview::SyntaxSpan;

/// Small code blocks remembered before the cache starts over.
const MAX_BLOCKS: usize = 256;

/// Large code blocks remembered, the least recently used going first.
const MAX_LARGE: usize = 8;

/// The largest text highlighted while a view waits for it. The slowest
/// grammars need about a millisecond per kilobyte.
const MAX_WAIT_BYTES: usize = 8 << 10;

/// The tokens of each line of a code block, in columns of that line.
pub(crate) type LineSpans = Rc<[Arc<[SyntaxSpan]>]>;

/// A large block that was asked for.
#[derive(Clone, PartialEq, Eq)]
struct Request {
    info: String,
    code: Arc<str>,
}

struct Large {
    request: Request,
    lines: LineSpans,
    /// Whether `lines` come from highlighting the whole block.
    exact: bool,
}

#[derive(Default)]
struct Highlighter {
    /// Language info string -> code -> lines. Nested so a lookup borrows both
    /// keys instead of cloning the whole block on every frame.
    small: HashMap<String, HashMap<String, LineSpans>>,
    small_len: usize,
    /// Most recently used first.
    large: VecDeque<Large>,
    /// Runs the background work; without it everything is highlighted at once.
    app: Option<AsyncApp>,
    running: Option<Request>,
    /// The latest request while another one runs. An older one it replaces is
    /// asked for again when [`revision`] changes.
    waiting: Option<Request>,
    revision: u64,
}

thread_local! {
    static HIGHLIGHTER: RefCell<Highlighter> = RefCell::default();
}

/// Lets large blocks be highlighted in the background from now on.
pub(crate) fn install(cx: &App) {
    HIGHLIGHTER.with_borrow_mut(|state| {
        state.app = Some(cx.to_async());
        state.running = None;
        state.waiting = None;
    });
}

/// Changes whenever a block that [`lines`] could only guess may be known.
pub(crate) fn revision() -> u64 {
    HIGHLIGHTER.with_borrow(|state| state.revision)
}

/// The tokens of `code` by line, in the language `info` names, and whether
/// they are final. If not, the windows are drawn again once they are.
pub(crate) fn lines(code: &str, info: Option<&str>) -> (LineSpans, bool) {
    let info = info.unwrap_or_default();
    let (lines, start) = HIGHLIGHTER.with_borrow_mut(|state| {
        if code.len() <= MAX_WAIT_BYTES || state.app.is_none() {
            return ((state.small(code, info), true), None);
        }
        let (lines, exact, request) = state.large(code, info);
        let start = (!exact).then(|| state.enqueue(request)).flatten();
        ((lines, exact), start)
    });
    if let Some((app, request)) = start {
        run(&app, request);
    }
    lines
}

impl Highlighter {
    fn small(&mut self, code: &str, info: &str) -> LineSpans {
        if let Some(lines) = self.small.get(info).and_then(|by_code| by_code.get(code)) {
            return Rc::clone(lines);
        }
        let lines: LineSpans = highlight_lines(code, info).into();
        if self.small_len >= MAX_BLOCKS {
            self.small.clear();
            self.small_len = 0;
        }
        self.small
            .entry(info.to_owned())
            .or_default()
            .insert(code.to_owned(), Rc::clone(&lines));
        self.small_len += 1;
        lines
    }

    fn large(&mut self, code: &str, info: &str) -> (LineSpans, bool, Request) {
        let known = self
            .large
            .iter()
            .position(|entry| entry.request.info == info && *entry.request.code == *code);
        let entry = known
            .and_then(|at| self.large.remove(at))
            .unwrap_or_else(|| self.guess(code, info));
        let found = (Rc::clone(&entry.lines), entry.exact, entry.request.clone());
        self.large.push_front(entry);
        self.large.truncate(MAX_LARGE);
        found
    }

    /// The colors of the most similar block, for the lines both have.
    fn guess(&mut self, code: &str, info: &str) -> Large {
        let request = Request {
            info: info.to_owned(),
            code: code.into(),
        };
        let similar = self
            .large
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.request.info == info)
            .map(|(at, entry)| {
                let (old, new) = (entry.request.code.as_bytes(), code.as_bytes());
                let prefix = common_prefix(old, new);
                let suffix = common_suffix(
                    old.get(prefix..).unwrap_or_default(),
                    new.get(prefix..).unwrap_or_default(),
                );
                (at, prefix, suffix)
            })
            .max_by_key(|(_, prefix, suffix)| prefix + suffix);
        let count = code.split('\n').count();
        let mut lines: Vec<Arc<[SyntaxSpan]>> = vec![Arc::default(); count];
        if let Some((at, prefix, suffix)) = similar {
            let (above, rest) = code.split_at(line_start(code, prefix));
            let below = code.len() - suffix;
            let below = code
                .as_bytes()
                .get(below..)
                .and_then(|tail| tail.iter().position(|byte| *byte == b'\n'))
                .map_or(code.len(), |newline| below + newline);
            let head = newlines(above);
            let tail = newlines(code.get(below..).unwrap_or_default());
            let changed = rest.get(..below - above.len()).unwrap_or_default();
            let changed = if changed.len() <= MAX_WAIT_BYTES {
                highlight_lines(changed, info)
            } else {
                Vec::new()
            };
            if let Some(old) = self.large.get(at) {
                let kept = old.lines.iter().take(head).chain(changed.iter());
                for (line, old) in lines.iter_mut().zip(kept) {
                    line.clone_from(old);
                }
                for (line, old) in lines
                    .iter_mut()
                    .rev()
                    .zip(old.lines.iter().rev())
                    .take(tail)
                {
                    line.clone_from(old);
                }
                // Most likely the same block one keystroke ago.
                if !old.exact {
                    self.large.remove(at);
                }
            }
        }
        Large {
            request,
            lines: lines.into(),
            exact: false,
        }
    }

    /// Returns what to start now, if anything.
    fn enqueue(&mut self, request: Request) -> Option<(AsyncApp, Request)> {
        if self.running.is_some() {
            self.waiting = (self.running.as_ref() != Some(&request)).then_some(request);
            return None;
        }
        self.running = Some(request.clone());
        Some((self.app.clone()?, request))
    }

    /// Stores the result of `request` and returns what to start next.
    fn finish(
        &mut self,
        request: Request,
        mut lines: Vec<Arc<[SyntaxSpan]>>,
    ) -> Option<(AsyncApp, Request)> {
        if let Some(at) = self.large.iter().position(|entry| entry.request == request)
            && let Some(guess) = self.large.remove(at)
        {
            // Lines that were right keep comparing equal without a look.
            for (line, guess) in lines.iter_mut().zip(guess.lines.iter()) {
                if line == guess {
                    line.clone_from(guess);
                }
            }
        }
        self.large.push_front(Large {
            request,
            lines: lines.into(),
            exact: true,
        });
        self.large.truncate(MAX_LARGE);
        self.revision = self.revision.wrapping_add(1);
        self.running = None;
        let next = self.waiting.take()?;
        self.enqueue(next)
    }
}

fn run(app: &AsyncApp, request: Request) {
    app.spawn(async move |cx| {
        let work = request.clone();
        let lines = cx
            .background_executor()
            .spawn(async move { highlight_lines(&work.code, &work.info) })
            .await;
        let next = HIGHLIGHTER.with_borrow_mut(|state| state.finish(request, lines));
        if let Some((app, request)) = next {
            run(&app, request);
        }
        cx.update(App::refresh_windows);
    })
    .detach();
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|byte| *byte == b'\n').count()
}

/// The start of the line that holds byte `at`.
fn line_start(text: &str, at: usize) -> usize {
    text.as_bytes()
        .get(..at)
        .and_then(|before| before.iter().rposition(|byte| *byte == b'\n'))
        .map_or(0, |newline| newline + 1)
}

fn highlight_lines(code: &str, info: &str) -> Vec<Arc<[SyntaxSpan]>> {
    let spans = painit_core::highlight::highlight(code, Some(info));
    let lengths: Vec<usize> = code.split('\n').map(str::len).collect();
    by_line(&spans, &lengths)
        .into_iter()
        .map(|spans| {
            spans
                .into_iter()
                .map(|span| SyntaxSpan {
                    range: span.start..span.end,
                    kind: span.kind,
                })
                .collect()
        })
        .collect()
}

/// Splits `spans` by line, in columns of that line and in their given order.
/// `lines` are the lengths of the lines, which one newline each separates.
fn by_line(spans: &[Span], lines: &[usize]) -> Vec<Vec<Span>> {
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
    use super::{LineSpans, MAX_WAIT_BYTES, by_line, highlight_lines, install, lines};

    #[test]
    fn spans_are_split_by_line_and_keep_their_order() {
        let code = "/* a\n\nb */ let x = 1;\nlet s = \"t\";";
        let all = painit_core::highlight::highlight(code, Some("rust"));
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

    fn code(changed: &str) -> String {
        let line = "let value = 1; // note\n";
        let half = line.repeat(MAX_WAIT_BYTES / line.len());
        format!("{half}{changed}\n{half}")
    }

    fn exact(code: &str) -> LineSpans {
        highlight_lines(code, "rust").into()
    }

    #[gpui::test]
    fn a_large_block_is_highlighted_in_the_background(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| install(cx));
        let first = code("let a = 1;");
        let (plain, done) = lines(&first, Some("rust"));
        assert!(!done);
        assert!(plain.iter().all(|line| line.is_empty()));
        assert_eq!(plain.len(), first.split('\n').count());
        cx.run_until_parked();
        assert_eq!(lines(&first, Some("rust")), (exact(&first), true));

        // Edits keep the colors of the other lines, and the changed ones are
        // highlighted on their own.
        for changed in ["let ab = 1;", "let ab = 1;\n\nlet c = 2;", "", "// é"] {
            let edited = code(changed);
            let (guess, done) = lines(&edited, Some("rust"));
            assert!(!done);
            assert_eq!(guess, exact(&edited), "{changed:?}");
        }
    }

    #[gpui::test]
    fn an_edit_that_changes_the_lines_below_is_corrected(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| install(cx));
        let exact = |code: &str| -> LineSpans { highlight_lines(code, "javascript").into() };
        let first = code("x");
        let _guess = lines(&first, Some("javascript"));
        cx.run_until_parked();
        let opened = code("/* open");
        let (guess, done) = lines(&opened, Some("javascript"));
        assert!(!done);
        assert_ne!(guess, exact(&opened));
        assert_eq!(guess.len(), opened.split('\n').count());
        cx.run_until_parked();
        assert_eq!(lines(&opened, Some("javascript")), (exact(&opened), true));
    }

    #[gpui::test]
    fn blocks_asked_for_together_are_all_finished(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| install(cx));
        let blocks = [code("let a = 1;"), code("let b = 2;"), code("let c = 3;")];
        for _ in 0..blocks.len() {
            for block in &blocks {
                let _guess = lines(block, Some("rust"));
            }
            cx.run_until_parked();
        }
        for block in &blocks {
            assert_eq!(lines(block, Some("rust")), (exact(block), true));
        }
    }
}
