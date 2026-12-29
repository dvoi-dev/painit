//! Persistent PDF annotations: highlights with optional notes.
//!
//! An annotation names text on one page the same way a `selection=` link
//! does, so it stays anchored when the viewer loads the page's text items
//! again. The annotations of a PDF live in a JSON sidecar next to it,
//! `<name>.pdf.annotations.json`, written by `painit-ui` through the vault
//! backend. This module owns the format, the store operations, and the quote
//! text inserted into a note; it stays free of the filesystem and the viewer.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Appended to a PDF's file name to name its annotation sidecar.
pub const ANNOTATIONS_SUFFIX: &str = ".annotations.json";

/// The sidecar format version this build writes.
pub const ANNOTATIONS_VERSION: u32 = 1;

/// The largest sidecar file painit reads, in bytes.
pub const MAX_ANNOTATIONS_BYTES: u64 = 4 * 1024 * 1024;

const fn current_version() -> u32 {
    ANNOTATIONS_VERSION
}

/// The text an annotation covers: from character `start_offset` of text item
/// `start_item` to character `end_offset` of item `end_item` on its page,
/// zero-based, with UTF-16 offsets as in a `selection=` link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfSelection {
    /// Zero-based text item the selection starts in.
    pub start_item: usize,
    /// UTF-16 offset in the start item.
    pub start_offset: usize,
    /// Zero-based text item the selection ends in.
    pub end_item: usize,
    /// UTF-16 offset in the end item.
    pub end_offset: usize,
}

/// One highlight on a PDF page, with an optional note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfAnnotation {
    /// Stable identifier within the document, assigned by [`PdfAnnotations::add`].
    pub id: u64,
    /// Zero-based page.
    pub page: usize,
    /// The text the highlight covers.
    pub selection: PdfSelection,
    /// The quoted text as the text layer read it, line breaks included.
    pub text: String,
    /// The user's note attached to the highlight, empty when there is none.
    #[serde(default)]
    pub note: String,
    /// Creation time in Unix milliseconds.
    #[serde(default)]
    pub created_ms: u64,
    /// Last change time in Unix milliseconds.
    #[serde(default)]
    pub modified_ms: u64,
}

impl PdfAnnotation {
    /// What inserting this annotation into a note writes: the quoted text
    /// with line breaks as spaces, the note when there is one, and `link`.
    #[must_use]
    pub fn quote(&self, link: &str) -> String {
        let quoted = self.text.replace('\n', " ");
        let note = self.note.trim();
        if note.is_empty() {
            format!("> {quoted}\n\n{link}")
        } else {
            format!("> {quoted}\n\n{note}\n\n{link}")
        }
    }
}

/// Every annotation of one PDF, as stored in its sidecar file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfAnnotations {
    /// Sidecar format version.
    #[serde(default = "current_version")]
    pub version: u32,
    /// The annotations, in creation order.
    #[serde(default)]
    pub annotations: Vec<PdfAnnotation>,
}

impl Default for PdfAnnotations {
    fn default() -> Self {
        Self {
            version: ANNOTATIONS_VERSION,
            annotations: Vec::new(),
        }
    }
}

impl PdfAnnotations {
    /// Parses a sidecar file. Unknown keys are ignored, and a missing note or
    /// timestamp counts as empty.
    ///
    /// # Errors
    ///
    /// Returns a message for the user when the text is not the expected JSON.
    pub fn parse(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|error| format!("invalid PDF annotations: {error}"))
    }

    /// Renders the sidecar file, pretty-printed with a trailing newline.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned());
        text.push('\n');
        text
    }

    /// Adds a highlight of `text` at `selection` on `page` and returns its id.
    pub fn add(
        &mut self,
        page: usize,
        selection: PdfSelection,
        text: impl Into<String>,
        now_ms: u64,
    ) -> u64 {
        let id = self
            .annotations
            .iter()
            .map(|annotation| annotation.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        self.annotations.push(PdfAnnotation {
            id,
            page,
            selection,
            text: text.into(),
            note: String::new(),
            created_ms: now_ms,
            modified_ms: now_ms,
        });
        id
    }

    /// Replaces an annotation's note and returns whether it changed.
    pub fn set_note(&mut self, id: u64, note: impl Into<String>, now_ms: u64) -> bool {
        let note = note.into();
        let Some(annotation) = self.annotations.iter_mut().find(|item| item.id == id) else {
            return false;
        };
        if annotation.note == note {
            return false;
        }
        annotation.note = note;
        annotation.modified_ms = now_ms;
        true
    }

    /// Removes an annotation and returns whether it was there.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.annotations.len();
        self.annotations.retain(|annotation| annotation.id != id);
        self.annotations.len() != before
    }

    /// Returns the annotation with `id`.
    #[must_use]
    pub fn get(&self, id: u64) -> Option<&PdfAnnotation> {
        self.annotations
            .iter()
            .find(|annotation| annotation.id == id)
    }

    /// Returns the annotations on `page`, in creation order.
    pub fn on_page(&self, page: usize) -> impl Iterator<Item = &PdfAnnotation> {
        self.annotations
            .iter()
            .filter(move |annotation| annotation.page == page)
    }

    /// Returns every annotation in sidebar order: by page, then by where the
    /// selection starts in the page's text.
    #[must_use]
    pub fn sorted(&self) -> Vec<&PdfAnnotation> {
        let mut sorted: Vec<&PdfAnnotation> = self.annotations.iter().collect();
        sorted.sort_by_key(|annotation| {
            (
                annotation.page,
                annotation.selection.start_item,
                annotation.selection.start_offset,
                annotation.id,
            )
        });
        sorted
    }
}

/// The sidecar file that holds `pdf`'s annotations: `paper.pdf` becomes
/// `paper.pdf.annotations.json` beside it.
#[must_use]
pub fn annotations_path(pdf: &Path) -> PathBuf {
    let mut name = pdf
        .file_name()
        .map_or_default(std::ffi::OsStr::to_os_string);
    name.push(ANNOTATIONS_SUFFIX);
    pdf.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::{
        ANNOTATIONS_VERSION, PdfAnnotation, PdfAnnotations, PdfSelection, annotations_path,
    };
    use std::path::Path;

    fn selection(start: usize, end: usize) -> PdfSelection {
        PdfSelection {
            start_item: 1,
            start_offset: start,
            end_item: 1,
            end_offset: end,
        }
    }

    #[test]
    fn a_store_assigns_ids_and_updates_notes_and_removals() {
        let mut store = PdfAnnotations::default();
        let first = store.add(0, selection(0, 4), "page", 100);
        let second = store.add(2, selection(5, 9), "other", 200);
        assert_eq!((first, second), (1, 2));
        assert_eq!(store.annotations.len(), 2);
        assert_eq!(
            store.get(first).map(|item| item.text.as_str()),
            Some("page")
        );

        assert!(store.set_note(first, "my note", 300));
        assert!(!store.set_note(first, "my note", 400));
        assert!(!store.set_note(999, "missing", 500));
        let updated = store.get(first).expect("first");
        assert_eq!(updated.note, "my note");
        assert_eq!(updated.created_ms, 100);
        assert_eq!(updated.modified_ms, 300);

        assert!(store.remove(second));
        assert!(!store.remove(second));
        assert_eq!(store.annotations.len(), 1);

        // The next id stays unique among the annotations still stored.
        assert_eq!(store.add(1, selection(0, 1), "new", 600), 2);
    }

    #[test]
    fn annotations_sort_by_page_then_selection() {
        let mut store = PdfAnnotations::default();
        let late = store.add(1, selection(0, 2), "page two", 1);
        let early = store.add(0, selection(4, 8), "page one later", 2);
        let start = store.add(0, selection(0, 3), "page one first", 3);
        let ids: Vec<u64> = store.sorted().into_iter().map(|item| item.id).collect();
        assert_eq!(ids, vec![start, early, late]);
        let on_zero: Vec<u64> = store.on_page(0).map(|item| item.id).collect();
        assert_eq!(on_zero, vec![early, start]);
    }

    #[test]
    fn the_sidecar_round_trips_and_ignores_unknown_keys() {
        let mut store = PdfAnnotations::default();
        let id = store.add(3, selection(2, 7), "quoted\ntext", 1_000);
        store.set_note(id, "a note", 2_000);
        let json = store.render();
        assert!(json.ends_with('\n'));
        let parsed = PdfAnnotations::parse(&json).expect("round trip");
        assert_eq!(parsed, store);
        assert_eq!(parsed.version, ANNOTATIONS_VERSION);

        let sparse = r#"{
            "future": true,
            "annotations": [{
                "id": 7,
                "page": 1,
                "selection": {"startItem": 2, "startOffset": 0, "endItem": 3, "endOffset": 4},
                "text": "hello",
                "extra": "ignored"
            }]
        }"#;
        let parsed = PdfAnnotations::parse(sparse).expect("sparse sidecar");
        assert_eq!(parsed.version, ANNOTATIONS_VERSION);
        assert_eq!(parsed.annotations.len(), 1);
        let annotation = parsed.annotations.first().expect("parsed annotation");
        assert_eq!(annotation.id, 7);
        assert_eq!(annotation.note, "");
        assert_eq!(annotation.created_ms, 0);
    }

    #[test]
    fn damaged_sidecar_text_is_an_error_not_a_panic() {
        assert!(PdfAnnotations::parse("not json").is_err());
        assert!(PdfAnnotations::parse(r#"{"annotations": "no"}"#).is_err());
        assert_eq!(
            PdfAnnotations::parse("{}").expect("empty object"),
            PdfAnnotations::default()
        );
    }

    #[test]
    fn the_quote_keeps_line_breaks_as_spaces_and_includes_a_note() {
        let annotation = PdfAnnotation {
            id: 1,
            page: 0,
            selection: selection(0, 4),
            text: "first line\nsecond line".to_owned(),
            note: String::new(),
            created_ms: 0,
            modified_ms: 0,
        };
        assert_eq!(
            annotation.quote("[[x.pdf#page=1|page 1]]"),
            "> first line second line\n\n[[x.pdf#page=1|page 1]]"
        );
        let with_note = PdfAnnotation {
            note: "  what it means \n".to_owned(),
            ..annotation
        };
        assert_eq!(
            with_note.quote("[[x]]"),
            "> first line second line\n\nwhat it means\n\n[[x]]"
        );
    }

    #[test]
    fn the_sidecar_sits_beside_the_pdf_with_its_extension_kept() {
        assert_eq!(
            annotations_path(Path::new("/vault/notes/paper.pdf")),
            Path::new("/vault/notes/paper.pdf.annotations.json")
        );
        assert_eq!(
            annotations_path(Path::new("paper.pdf")),
            Path::new("paper.pdf.annotations.json")
        );
    }
}
