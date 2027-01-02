//! The Note composer's pure bytes: what a merge writes into the note it merges
//! into, what an extraction leaves behind and where it puts what it took, and
//! the template both wrap their text in.
//!
//! Every rule here matches the note composer's observed behavior, read off
//! disk after each step:
//!
//! - **The joint** ([`joint`]): the part that comes first is padded to end in
//!   a blank line, and the part that follows is added untouched. The padding is
//!   a bare `\n` even in a CRLF note.
//! - **Two frontmatters** ([`merge_notes`]) become one, at the top, whichever
//!   way the bodies are joined: the target's keys keep their place, the
//!   source's new keys follow, a scalar clash takes the source's value, and a
//!   list clash becomes the union written as a block list.
//! - **The template** ([`expand_template`]) fills `{{fromTitle}}`,
//!   `{{newTitle}}`, `{{date:FORMAT}}`, and `{{content}}`; one without
//!   `{{content}}` gets the content after `\n\n`.
//! - **A heading's section** ([`heading_section`]) runs from the heading line
//!   to the next heading of the same or a higher level, and one newline of it
//!   stays behind with the link.

pub mod properties;

use std::ops::Range;

use crate::index::VaultIndex;
use crate::markdown::Document;
use crate::note::NotePath;
use crate::suggest::links::basename;
use crate::suggest::{Kind, Options as LinkOptions, file_link};
use crate::templates::{Stamp, format};

use properties::{Change, Properties, Property, Value, apply, note_properties, plan};

// ------------------------------------------------------------------ strings

/// The prompt's placeholder, for merging and for both extractions alike.
pub const PLACEHOLDER: &str = "Select file to merge into...";
/// The empty prompt on a vault with no recent files.
pub const NO_RECENT: &str = "No recent files found. Type to search...";
/// A query nothing matches.
pub const NO_FILES: &str = "No files found.";
/// The `suggestion-action` on an extraction's row for a note not yet made.
pub const ENTER_TO_CREATE: &str = "Enter to create";
/// The merge prompt's two instructions, in their order.
pub const MERGE_INSTRUCTIONS: [(&str, &str); 2] = [
    ("ctrl \u{21b5}", "to create new"),
    ("shift \u{21b5}", "to merge at top"),
];
/// The extraction prompt's two instructions, which differ in the second.
pub const EXTRACT_INSTRUCTIONS: [(&str, &str); 2] = [
    ("ctrl \u{21b5}", "to create new"),
    ("shift \u{21b5}", "to move to top"),
];
/// The confirmation's title.
pub const CONFIRM_TITLE: &str = "Merge file";
/// The confirmation's checkbox label.
pub const DONT_ASK_AGAIN: &str = "Don't ask again";
/// The confirmation's primary button.
pub const MERGE: &str = "Merge";
/// The confirmation's cancel button.
pub const CANCEL: &str = "Cancel";

/// Returns the confirmation's text, with the basenames in curly quotes.
#[must_use]
pub fn confirmation(source: &str, target: &str) -> String {
    let (source, target) = (basename(source), basename(target));
    format!(
        "Are you sure you want to merge \u{201c}{source}\u{201d} into \
         \u{201c}{target}\u{201d}? \u{201c}{source}\u{201d} will be deleted."
    )
}

/// The notice an extraction raises for a name it will not create, verbatim:
/// the three characters are separated by no-break spaces.
pub const NAME_ERROR: &str =
    "Error: File name cannot contain any of these characters: \\\u{a0}/\u{a0}:";

/// Refuses a name the composer would not create a note under: one with a `\`,
/// a `/`, or a `:` in it, the three its notice names.
///
/// # Errors
///
/// Returns [`NAME_ERROR`] when `name` contains one of the three characters.
pub fn check_name(name: &str) -> Result<(), &'static str> {
    if name.contains(['\\', '/', ':']) {
        Err(NAME_ERROR)
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------- settings

/// `replacementText` in the Canvas plugin's settings: what an extraction
/// leaves in place of the text it took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Replacement {
    /// "Link to new file", the default.
    #[default]
    Link,
    /// "Embed new file".
    Embed,
    /// "None": the text is simply cut.
    None,
}

impl Replacement {
    /// Returns the config value; absent and unknown values are `link`.
    #[must_use]
    pub fn from_config(value: Option<&str>) -> Self {
        match value {
            Some("embed") => Self::Embed,
            Some("none") => Self::None,
            _ => Self::Link,
        }
    }
}

// ------------------------------------------------------------------- joint

/// Which way two notes' bodies are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Enter: the merged text after the target's.
    Append,
    /// Shift+Enter: before it ("to merge at top", "to move to top").
    Prepend,
}

/// Returns `first` padded to end in a blank line, then `second` as it is.
///
/// An empty `first` takes no padding: a merge into the note Ctrl+Enter just
/// created leaves it the source's bytes exactly.
#[must_use]
pub fn joint(first: &str, second: &str) -> String {
    if first.is_empty() {
        return second.to_owned();
    }
    let pad = if first.ends_with("\n\n") {
        ""
    } else if first.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let mut out = String::with_capacity(first.len() + pad.len() + second.len());
    out.push_str(first);
    out.push_str(pad);
    out.push_str(second);
    out
}

/// Returns a note's frontmatter block and the body after it, with a byte order
/// mark left off the body of a note that has no block.
fn split_note(text: &str) -> (Option<Properties>, &str) {
    match note_properties(text) {
        Some(properties) => {
            let end = properties.block.end;
            (Some(properties), text.get(end..).unwrap_or_default())
        }
        None => (None, text.strip_prefix('\u{feff}').unwrap_or(text)),
    }
}

/// Returns the value of a clashing key as list items.
fn items(value: &Value) -> Vec<String> {
    match value {
        Value::List(items) => items.clone(),
        Value::Empty => Vec::new(),
        other => vec![other.display()],
    }
}

/// Returns the text written after `entry`'s key on its own line.
fn written_scalar(text: &str, entry: &Property) -> Option<String> {
    let rest = text.get(entry.key_span.end..entry.span.end)?;
    let value = rest.strip_prefix(':')?.trim();
    let value = value.split(" #").next().unwrap_or(value).trim_end();
    (!value.is_empty() && !value.contains('\n')).then(|| value.to_owned())
}

/// Returns the items of a clashing entry, a number as it was written.
fn entry_items(text: &str, entry: &Property) -> Vec<String> {
    match (&entry.value, written_scalar(text, entry)) {
        (Value::Number(_), Some(written)) => vec![written],
        (value, _) => items(value),
    }
}

/// Whether a property value is empty, including a template placeholder.
const fn is_empty_value(value: &Value) -> bool {
    matches!(value, Value::Empty)
}

/// Returns `target`, a whole note, with `source`'s frontmatter merged into its
/// own.
///
/// A value taken from the source is copied as written: rendering it again from
/// its parsed form would turn `1.10` into `1.1` and round a long id.
#[must_use]
fn merge_blocks(
    target: &str,
    target_props: &Properties,
    source: &str,
    source_props: &Properties,
) -> String {
    let mut changes = Vec::new();
    for entry in &source_props.entries {
        let existing = target_props.get(&entry.key);
        // An empty value in the source is a template placeholder, not a wish
        // to erase the target's real value.
        if is_empty_value(&entry.value) && existing.is_some() {
            continue;
        }
        let value = match existing {
            Some(existing)
                if matches!(existing.value, Value::List(_))
                    || matches!(entry.value, Value::List(_)) =>
            {
                let mut union = entry_items(target, existing);
                for item in entry_items(source, entry) {
                    if !union.contains(&item) {
                        union.push(item);
                    }
                }
                Value::List(union)
            }
            // Numbers that differ only past `f64` precision compare equal, so
            // they are always copied; `plan` drops an edit that changes nothing.
            Some(existing)
                if existing.value == entry.value && !matches!(entry.value, Value::Number(_)) =>
            {
                continue;
            }
            _ => source.get(entry.span.clone()).map_or_else(
                || entry.value.clone(),
                |raw| {
                    Value::Other(
                        raw.replace("\r\n", "\n")
                            .replace('\n', &target_props.newline),
                    )
                },
            ),
        };
        changes.push(Change::Set {
            key: entry.key.clone(),
            value,
        });
    }
    plan(target, target_props, &changes)
        .map_or_else(|| target.to_owned(), |edits| apply(target, &edits))
}

/// Returns the note a merge leaves: `target` and `source` (both whole notes)
/// with one frontmatter at the top and their bodies joined in the order
/// `place` gives.
///
/// `wrap` is applied to the source's body before the join: the template when
/// one is set, the identity otherwise.
#[must_use]
pub fn merge_notes(
    target: &str,
    source: &str,
    place: Placement,
    wrap: &dyn Fn(&str) -> String,
) -> String {
    let (source_props, _) = split_note(source);
    let source_props = source_props.filter(|properties| is_mapping(source, properties));
    merge_parts(target, source, source_props.as_ref(), place, wrap)
}

/// Whether the block between a note's fences is a YAML mapping, or empty, so
/// it holds properties. A block of prose or a sequence does not.
fn is_mapping(text: &str, properties: &Properties) -> bool {
    matches!(
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>(
            text.get(properties.yaml.clone()).unwrap_or_default()
        ),
        Ok(serde_yaml_ng::Value::Mapping(_) | serde_yaml_ng::Value::Null)
    )
}

/// Returns the note a merge leaves, with `source_props` naming the source's
/// frontmatter block when it has one.
fn merge_parts(
    target: &str,
    source: &str,
    source_props: Option<&Properties>,
    place: Placement,
    wrap: &dyn Fn(&str) -> String,
) -> String {
    let (target_props, _) = split_note(target);
    let source_body = source_props.map_or_else(
        || source.strip_prefix('\u{feff}').unwrap_or(source),
        |properties| source.get(properties.block.end..).unwrap_or_default(),
    );
    let source_body = wrap(source_body);
    let (head, target_body) = match (&target_props, source_props) {
        (Some(target_props), Some(source_props)) => {
            let merged = merge_blocks(target, target_props, source, source_props);
            let end = note_properties(&merged).map_or(0, |properties| properties.block.end);
            (
                merged.get(..end).unwrap_or_default().to_owned(),
                merged.get(end..).unwrap_or_default().to_owned(),
            )
        }
        (Some(target_props), None) => (
            target
                .get(..target_props.block.end)
                .unwrap_or_default()
                .to_owned(),
            target
                .get(target_props.block.end..)
                .unwrap_or_default()
                .to_owned(),
        ),
        (None, Some(source_props)) => {
            let mut block = source
                .get(source_props.block.clone())
                .unwrap_or_default()
                .to_owned();
            if !block.ends_with('\n') {
                block.push('\n');
            }
            let body = target.strip_prefix('\u{feff}').unwrap_or(target);
            let bom = if body.len() < target.len() {
                "\u{feff}"
            } else {
                ""
            };
            (format!("{bom}{block}"), body.to_owned())
        }
        (None, None) => (String::new(), target.to_owned()),
    };
    let body = match place {
        Placement::Append => joint(&target_body, &source_body),
        Placement::Prepend => joint(&source_body, &target_body),
    };
    // A closing fence at the very end of the target has no newline to keep the
    // body off its line.
    let newline = target_props
        .as_ref()
        .or(source_props)
        .map_or("\n", |properties| properties.newline.as_str());
    if !head.is_empty() && !head.ends_with('\n') && !body.is_empty() {
        return format!("{head}{newline}{body}");
    }
    head + &body
}

// ---------------------------------------------------------------- template

/// What a composer template's variables read.
#[derive(Debug, Clone, Copy)]
pub struct TemplateVars<'a> {
    /// `{{fromTitle}}`: the basename of the note the text comes from.
    pub from_title: &'a str,
    /// `{{newTitle}}`: the basename of the note it goes into.
    pub new_title: &'a str,
    /// The instant `{{date:FORMAT}}` formats.
    pub at: Stamp,
}

/// Returns `template` with its four variables filled in around `content`.
///
/// `{{content}}` is the text as it is; a template that never names it gets the
/// content after `\n\n`. The content is inserted, never scanned, so a `{{` in a
/// note stays text. Only the four variables the settings tab names are filled:
/// `{{title}}`, `{{time}}`, and a bare `{{date}}` are left as written.
#[must_use]
pub fn expand_template(template: &str, content: &str, vars: &TemplateVars<'_>) -> String {
    let mut out = String::with_capacity(template.len() + content.len());
    let mut had_content = false;
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(rest.get(..open).unwrap_or_default());
        let after = rest.get(open + 2..).unwrap_or_default();
        let Some(close) = after.find("}}") else {
            out.push_str("{{");
            rest = after;
            continue;
        };
        let body = after.get(..close).unwrap_or_default();
        let filled = match body {
            "content" => {
                had_content = true;
                Some(content.to_owned())
            }
            "fromTitle" => Some(vars.from_title.to_owned()),
            "newTitle" => Some(vars.new_title.to_owned()),
            _ => body
                .strip_prefix("date:")
                .filter(|format| !format.is_empty())
                .map(|format| format_moment(format, &vars.at)),
        };
        if let Some(text) = filled {
            out.push_str(&text);
            rest = after.get(close + 2..).unwrap_or_default();
        } else {
            out.push_str("{{");
            rest = after;
        }
    }
    out.push_str(rest);
    if !had_content {
        out.push_str("\n\n");
        out.push_str(content);
    }
    out
}

/// Returns a moment-format string rendered at `at`.
fn format_moment(pattern: &str, at: &Stamp) -> String {
    format(pattern, at)
}

// ----------------------------------------------------------------- heading

/// The text extract-heading takes for a heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadingSection {
    /// What is cut and replaced: the heading line to the end of the line before
    /// the next heading of its level or higher (or the end of the note), less
    /// the one newline that stays behind with the link.
    pub range: Range<usize>,
    /// The default name the prompt offers: the heading's text as written,
    /// inline markup and all.
    pub name: String,
}

/// Returns the section of the heading on one-based `line`; `None` when the line
/// is not a heading.
#[must_use]
pub fn heading_section(text: &str, document: &Document, line: usize) -> Option<HeadingSection> {
    let index = document
        .headings
        .iter()
        .position(|heading| heading.line as usize == line)?;
    let heading = document.headings.get(index)?;
    let starts = line_starts(text);
    let start = *starts.get(line.checked_sub(1)?)?;
    let next = document
        .headings
        .iter()
        .skip(index + 1)
        .find(|candidate| candidate.level.number() <= heading.level.number());
    let end = next.map_or(text.len(), |candidate| {
        starts
            .get(candidate.line.saturating_sub(1) as usize)
            .copied()
            .unwrap_or(text.len())
    });
    let mut stop = end;
    if text
        .get(start..stop)
        .is_some_and(|slice| slice.ends_with('\n'))
    {
        stop = stop.saturating_sub(1);
        if text
            .get(start..stop)
            .is_some_and(|slice| slice.ends_with('\r'))
        {
            stop = stop.saturating_sub(1);
        }
    }
    Some(HeadingSection {
        range: start..stop,
        name: heading.text.clone(),
    })
}

/// Returns the byte offset at which every one-based line starts.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        text.match_indices('\n')
            .map(|(index, _)| index.saturating_add(1)),
    );
    starts
}

// ------------------------------------------------------------------- plans

/// One note whose links a merge rewrites, and its new bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewrite {
    /// The note's vault path before the merge.
    pub old_path: String,
    /// The note's new text.
    pub text: String,
    /// How many links the note held.
    pub links: usize,
}

/// Returns the `(files, links)` counts the "Update links" question shows.
#[must_use]
pub fn counts(rewrites: &[Rewrite]) -> (usize, usize) {
    (
        rewrites.len(),
        rewrites.iter().map(|rewrite| rewrite.links).sum(),
    )
}

/// What one merge writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePlan {
    /// The target's new bytes.
    pub target: String,
    /// The other notes whose links to the source now point at the target, with
    /// their new bytes. The source's own rewrite is not here.
    pub others: Vec<Rewrite>,
}

/// Returns the merge of `source` into `target`.
///
/// `rewrites` is what link updating produced, or empty when the links are not
/// updated; the target's own rewrite, if any, is applied before the source's
/// text joins it. `target_text` is empty for the note Ctrl+Enter makes.
#[must_use]
pub fn plan_merge(
    source: &str,
    source_text: &str,
    target: &str,
    target_text: &str,
    place: Placement,
    template: Option<(&str, Stamp)>,
    rewrites: &[Rewrite],
) -> MergePlan {
    let base = rewrites
        .iter()
        .find(|rewrite| rewrite.old_path == target)
        .map_or(target_text, |rewrite| rewrite.text.as_str());
    let wrap = |body: &str| match template {
        Some((template, at)) => expand_template(
            template,
            body,
            &TemplateVars {
                from_title: basename(source),
                new_title: basename(target),
                at,
            },
        ),
        None => body.to_owned(),
    };
    MergePlan {
        target: merge_notes(base, source_text, place, &wrap),
        others: rewrites
            .iter()
            .filter(|rewrite| rewrite.old_path != source && rewrite.old_path != target)
            .cloned()
            .collect(),
    }
}

/// What one extraction writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractPlan {
    /// The range of the source to replace, and what goes there.
    pub range: Range<usize>,
    /// The text left behind.
    pub replacement: String,
    /// The note the text goes into.
    pub target: String,
    /// The target note's new bytes.
    pub target_text: String,
}

impl ExtractPlan {
    /// Returns the source with the replacement made.
    #[must_use]
    pub fn applied(&self, source_text: &str) -> String {
        let (Some(prefix), Some(suffix)) = (
            source_text.get(..self.range.start),
            source_text.get(self.range.end..),
        ) else {
            return source_text.to_owned();
        };
        format!("{prefix}{}{suffix}", self.replacement)
    }

    /// Returns where the caret is left: after the replacement.
    #[must_use]
    pub const fn caret(&self) -> usize {
        self.range.start.saturating_add(self.replacement.len())
    }
}

/// The note settings an extraction reads.
#[derive(Debug, Clone, Copy)]
pub struct ExtractOptions<'a> {
    /// What the extraction leaves in place of the taken text.
    pub replacement: Replacement,
    /// The link format and shape an extraction writes.
    pub link: LinkOptions,
    /// The template's text, if `template` names one, and the instant its dates
    /// read.
    pub template: Option<(&'a str, Stamp)>,
}

/// Whether `range.start` is where the note begins, allowing for a byte order
/// mark.
fn starts_note(source: &str, start: usize) -> bool {
    start == 0 || (source.starts_with('\u{feff}') && start == '\u{feff}'.len_utf8())
}

/// Moves `range` of `source_text` into `target`.
///
/// `target_text` is `None` for a note the extraction creates, which then holds
/// the text (through the template) and nothing else; otherwise the note's
/// current bytes join the text by [`merge_notes`]' rules. `index` must already
/// know `target`, so the link left behind is the shortest one that reaches it.
#[must_use]
#[allow(
    clippy::too_many_arguments,
    reason = "the extraction's source, target, placement, index, and options are all distinct inputs"
)]
pub fn plan_extract(
    source: &NotePath,
    source_text: &str,
    range: Range<usize>,
    target: &NotePath,
    target_text: Option<&str>,
    place: Placement,
    index: &VaultIndex,
    options: &ExtractOptions<'_>,
) -> ExtractPlan {
    let taken = source_text.get(range.clone()).unwrap_or_default();
    let content = match options.template {
        Some((template, at)) => expand_template(
            template,
            taken,
            &TemplateVars {
                from_title: basename(source.as_str()),
                new_title: basename(target.as_str()),
                at,
            },
        ),
        None => taken.to_owned(),
    };
    let target_text = if starts_note(source_text, range.start) {
        merge_notes(target_text.unwrap_or(""), &content, place, &str::to_owned)
    } else {
        // A selection that does not begin the note has no frontmatter, so a
        // leading `---` block is text and joins the target as body.
        merge_parts(
            target_text.unwrap_or(""),
            &content,
            None,
            place,
            &str::to_owned,
        )
    };
    let replacement = match options.replacement {
        Replacement::None => String::new(),
        Replacement::Link | Replacement::Embed => {
            let kind = if options.replacement == Replacement::Embed {
                Kind::Embed
            } else {
                Kind::Link
            };
            file_link(index, target.as_str(), source, kind, options.link)
        }
    };
    ExtractPlan {
        range,
        replacement,
        target: target.as_str().to_owned(),
        target_text,
    }
}

#[cfg(test)]
mod tests;
