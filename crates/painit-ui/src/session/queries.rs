#![allow(
    clippy::redundant_pub_crate,
    reason = "crate-visible query helpers live in this private module"
)]

use std::collections::HashMap;

use painit_core::index::BACKLINK_SNIPPET_CHARS;
use painit_core::{CaseSensitivity, IndexedNote, MatchField, SwitcherKind, VaultIndex};
use rayon::prelude::*;

use super::{
    BTreeSet, Backlink, FullTextQuery, NoteContent, NoteId, NotePath, PARALLEL_HYDRATE_THRESHOLD,
    Path, Ref, SearchCache, SearchDocument, SearchHit, SearchIndex, SearchQuery, SearchResult,
    Session, SwitcherCandidate, SwitcherItem, UiBackend, VaultContext, rank_switcher,
};

impl Session {
    /// Returns incoming backlinks for a note.
    #[must_use]
    pub fn backlinks(&self, note: &NoteId) -> Vec<Backlink> {
        let Some(context) = self.vault.as_ref() else {
            return Vec::new();
        };
        backlinks_in(
            &context.index,
            self.backend.as_ref(),
            context.vault.root(),
            note,
        )
    }

    /// Returns links from `.canvas` cards that resolve to `note`.
    ///
    /// File cards contribute a canvas group without a snippet; text cards
    /// contribute one row per link, showing the line that holds it. Canvases
    /// are visited in vault path order and cards in canvas order.
    #[must_use]
    pub fn canvas_backlinks(&self, note: &NoteId) -> Vec<crate::panes::CanvasBacklink> {
        let Some(context) = self.vault.as_ref() else {
            return Vec::new();
        };
        canvas_backlinks_for(
            &context.index,
            self.backend.as_ref(),
            context.vault.root(),
            note,
        )
    }

    /// Aggregates every frontmatter property key across the vault.
    ///
    /// Loads any unhydrated note bodies first so a warm cache does not hide
    /// frontmatter keys from the All properties pane.
    pub fn all_properties(&mut self) -> Vec<crate::panes::VaultPropertyEntry> {
        self.ensure_all_bodies_loaded();
        let types = self
            .vault_settings()
            .and_then(|settings| settings.types.as_ref());
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            crate::panes::all_properties_with_types(&context.index, types)
        })
    }

    /// Runs a full-text search.
    #[must_use]
    pub fn search(&self, query: &SearchQuery) -> Vec<SearchHit> {
        let Some(context) = self.vault.as_ref() else {
            return Vec::new();
        };
        if query.text.trim().is_empty()
            || context.index.notes().all(|note| note.content().is_some())
        {
            return context.index.search(query);
        }
        let Some(prepared) = self.full_text_index() else {
            return Vec::new();
        };
        search_with_prepared_bodies(&context.index, &prepared, query)
    }

    /// Returns quick-switcher matches.
    #[must_use]
    pub fn quick_switch(&self, query: &str, limit: usize) -> Vec<NoteId> {
        let mut seen = BTreeSet::new();
        self.quick_switch_items(query, limit)
            .into_iter()
            .filter(|item| item.kind != SwitcherKind::Unresolved)
            .filter_map(|item| {
                let path = NotePath::parse(item.path.as_str()).ok()?;
                let note = NoteId::from_path(&path);
                seen.insert(note.clone()).then_some(note)
            })
            .collect()
    }

    /// Returns ordered quick-switcher rows for `query`.
    ///
    /// File names and frontmatter aliases are ranked by
    /// [`painit_core::rank_switcher`], alongside unresolved link targets that
    /// no note resolves to (listed only for non-empty queries); an empty query
    /// lists the notes open in the workspace first. Each row carries the byte
    /// ranges to highlight in its label.
    #[must_use]
    pub fn quick_switch_items(&self, query: &str, limit: usize) -> Vec<SwitcherItem> {
        let open: Vec<NoteId> = self
            .workspace
            .tabs()
            .map(|tab| tab.note().clone())
            .collect();
        self.quick_switch_items_with_open(&open, query, limit)
    }

    /// Returns ordered quick-switcher rows, listing `open` notes first for an empty query.
    ///
    /// Secondary workspace windows pass the notes open in their own tabs so the
    /// empty-query list follows that window's tabs.
    #[must_use]
    pub fn quick_switch_items_with_open(
        &self,
        open: &[NoteId],
        query: &str,
        limit: usize,
    ) -> Vec<SwitcherItem> {
        let Some(context) = self.vault.as_ref() else {
            return Vec::new();
        };
        let switcher = self.vault_settings().map_or_else(
            painit_core::settings::SwitcherConfig::defaults,
            crate::backend::VaultSettings::switcher,
        );
        // Excluded files come last, so they stay reachable without being in
        // the way.
        let show_attachments = switcher.show_attachments();
        let show_all = switcher.show_all_file_types();
        let attachments = context
            .index
            .attachments()
            .filter(move |path| show_all || common_attachment(path))
            .map(SwitcherCandidate::file)
            .filter(move |_| show_attachments);
        let (hidden, mut listed): (Vec<_>, Vec<_>) = context
            .index
            .notes()
            .flat_map(|note| {
                let path = note.path().as_str();
                let mut rows = Vec::with_capacity(note.aliases().len().saturating_add(1));
                rows.push(SwitcherCandidate::file(path));
                rows.extend(
                    note.aliases()
                        .iter()
                        .map(|alias| SwitcherCandidate::alias(path, alias.clone())),
                );
                rows
            })
            .chain(attachments)
            .partition(|candidate| self.is_excluded(&candidate.path));
        if !query.trim().is_empty() && !switcher.show_existing_only() {
            let mut seen_targets = BTreeSet::new();
            for note in context.index.notes() {
                let Ok(links) = context.index.unresolved_links(note.id()) else {
                    continue;
                };
                for link in links {
                    let target = link.target.trim();
                    if target.is_empty() || !seen_targets.insert(unresolved_target_key(target)) {
                        continue;
                    }
                    listed.push(SwitcherCandidate::unresolved(target));
                }
            }
        }
        let mut seen = BTreeSet::new();
        let mut recent: Vec<String> = open
            .iter()
            .filter(|note| seen.insert((*note).clone()))
            .map(|note| note.as_str().to_owned())
            .collect();
        if query.trim().is_empty() {
            for note in context.index.notes() {
                if seen.insert(note.id().clone()) {
                    recent.push(note.path().as_str().to_owned());
                }
            }
        }
        let mut rows = rank_switcher(&listed, &recent, query, limit);
        if !hidden.is_empty() && rows.len() < limit {
            rows.extend(rank_switcher(&hidden, &recent, query, limit - rows.len()));
        }
        rows
    }

    /// Runs a full-text query against the prepared [`SearchIndex`].
    ///
    /// The index is rebuilt lazily when the vault index changes, so repeated
    /// keystrokes do not re-fold note bodies.
    #[must_use]
    pub fn search_full_text(&self, query: &FullTextQuery) -> Vec<SearchResult> {
        let Some(index) = self.full_text_index() else {
            return Vec::new();
        };
        if self.excluded_files().is_empty() {
            return index.search(query);
        }
        let mut hits = index.search(&query.clone().with_limit(0));
        hits.retain(|hit| !self.is_excluded(&hit.path));
        if query.limit > 0 {
            hits.truncate(query.limit);
        }
        hits
    }

    /// Returns the prepared full-text index, rebuilding it when stale.
    pub(super) fn full_text_index(&self) -> Option<Ref<'_, SearchIndex>> {
        let context = self.vault.as_ref()?;
        let stale = {
            let cache = context.search.borrow();
            cache.generation != context.index.generation()
                || cache.canvas_generation != context.canvas_generation
                || self.canvases_changed_on_disk(context, &cache)
        };
        if stale {
            self.update_search_cache(context, &mut context.search.borrow_mut());
        }
        Some(Ref::map(context.search.borrow(), |cache| &cache.index))
    }

    /// Marks a canvas as changed so the next full-text query re-reads its text
    /// cards, even when its file times cannot be read or did not move.
    pub fn invalidate_canvas_search(&mut self, canvas: &NoteId) {
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        context.search.borrow_mut().canvases.remove(canvas);
        context.canvas_generation = context.canvas_generation.wrapping_add(1);
    }

    /// Returns whether any indexed canvas has file times that differ from the
    /// ones its text cards were prepared from.
    fn canvases_changed_on_disk(&self, context: &VaultContext, cache: &SearchCache) -> bool {
        let root = context.vault.root();
        for attachment in context.index.attachments() {
            if !attachment.ends_with(".canvas") {
                continue;
            }
            let Ok(id) = NoteId::new(attachment.to_owned()) else {
                continue;
            };
            let Some(known) = cache.canvases.get(&id) else {
                return true;
            };
            let Some(times) = self.backend.file_times(root, attachment) else {
                continue;
            };
            if *known != Some(times) {
                return true;
            }
        }
        false
    }

    /// Brings the full-text index up to date. Only notes whose text changed
    /// and canvases whose file changed are prepared again.
    fn update_search_cache(&self, context: &VaultContext, cache: &mut SearchCache) {
        let root = context.vault.root();
        let changed: Vec<&IndexedNote> = context
            .index
            .notes()
            .filter(|note| cache.notes.get(note.id()) != Some(&note.content_digest()))
            .collect();
        let unloaded: Vec<&NotePath> = changed
            .iter()
            .filter(|note| note.content().is_none())
            .map(|note| note.path())
            .collect();
        let loaded_bodies = if unloaded.is_empty() {
            HashMap::new()
        } else {
            read_note_bodies_borrowed(self.backend.as_ref(), root, unloaded)
        };
        for note in changed {
            let body = note
                .content()
                .or_else(|| loaded_bodies.get(note.path()))
                .map(NoteContent::as_str);
            // A note that could not be read is tried again next time.
            if body.is_some() {
                cache.notes.insert(note.id().clone(), note.content_digest());
            }
            let document = SearchDocument::for_note(note, body.unwrap_or_default());
            cache.index.upsert(document);
        }
        let mut canvases = HashMap::new();
        for attachment in context.index.attachments() {
            if !attachment.ends_with(".canvas") {
                continue;
            }
            let Ok(id) = NoteId::new(attachment.to_owned()) else {
                continue;
            };
            let times = self.backend.file_times(root, attachment);
            let known = cache.canvases.get(&id).copied().flatten();
            canvases.insert(id.clone(), times);
            if known.is_some() && known == times {
                continue;
            }
            let cards = self
                .backend
                .read_attachment_text(root, attachment)
                .ok()
                .flatten()
                .and_then(|text| painit_core::Canvas::from_json(&text).ok())
                .map_or_else(Vec::new, |canvas| {
                    canvas
                        .nodes
                        .into_iter()
                        .filter(|node| node.kind == painit_core::NodeType::Text)
                        .filter_map(|node| node.text)
                        .collect()
                });
            let title = attachment.rsplit('/').next().unwrap_or(attachment);
            let document = SearchDocument::new(id, title, attachment, "").with_cards(cards);
            cache.index.upsert(document);
        }
        cache.canvases = canvases;
        let gone: Vec<NoteId> = cache
            .index
            .documents()
            .map(|document| &document.id)
            .filter(|id| context.index.note(id).is_none() && !cache.canvases.contains_key(*id))
            .cloned()
            .collect();
        for id in gone {
            cache.index.remove(&id);
            cache.notes.remove(&id);
        }
        cache.generation = context.index.generation();
        cache.canvas_generation = context.canvas_generation;
    }

    /// Returns known tags and their note counts.
    #[must_use]
    pub fn tags(&self) -> Vec<(String, usize)> {
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            context
                .index
                .tags()
                .map(|(tag, count)| (tag.to_owned(), count))
                .collect()
        })
    }

    /// Returns every note path in the active vault.
    #[must_use]
    pub fn note_paths(&self) -> Vec<NotePath> {
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            context
                .index
                .notes()
                .map(|note| note.path().clone())
                .collect()
        })
    }

    /// Returns note identifiers carrying a tag.
    #[must_use]
    pub fn notes_with_tag(&self, tag: &str) -> BTreeSet<NoteId> {
        self.vault
            .as_ref()
            .map_or_else(BTreeSet::new, |context| context.index.notes_with_tag(tag))
    }
}

/// Returns incoming backlinks for `note` from an index snapshot, reading
/// unhydrated source bodies through `backend`.
#[must_use]
pub(crate) fn backlinks_in(
    index: &VaultIndex,
    backend: &dyn UiBackend,
    root: &std::path::Path,
    note: &NoteId,
) -> Vec<Backlink> {
    index
        .backlinks_with_reader(note, |path| backend.read_note(root, path))
        .unwrap_or_default()
}

/// Returns links from `.canvas` cards that resolve to `note`, reading the
/// canvases through `backend`.
#[must_use]
pub(crate) fn canvas_backlinks_for(
    index: &VaultIndex,
    backend: &dyn UiBackend,
    root: &std::path::Path,
    note: &NoteId,
) -> Vec<crate::panes::CanvasBacklink> {
    if index.note(note).is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for attachment in index.attachments() {
        if !attachment.ends_with(".canvas") {
            continue;
        }
        let Some(text) = backend
            .read_attachment_text(root, attachment)
            .ok()
            .flatten()
        else {
            continue;
        };
        let Ok(canvas) = painit_core::Canvas::from_json(&text) else {
            continue;
        };
        let title = attachment
            .rsplit('/')
            .next()
            .unwrap_or(attachment)
            .to_owned();
        for node in canvas.nodes {
            match node.kind {
                painit_core::NodeType::File => {
                    let Some(file) = node.file else {
                        continue;
                    };
                    if resolves_to_note(index, &file, attachment, note) {
                        out.push(crate::panes::CanvasBacklink {
                            source: attachment.to_owned(),
                            title: title.clone(),
                            snippet: None,
                            link_text: file,
                        });
                    }
                }
                painit_core::NodeType::Text => {
                    let Some(card) = node.text else {
                        continue;
                    };
                    let document = painit_core::Document::parse(&card, "");
                    for link in document.links {
                        if resolves_to_note(index, &link.target, attachment, note) {
                            out.push(crate::panes::CanvasBacklink {
                                source: attachment.to_owned(),
                                title: title.clone(),
                                snippet: card_line(&card, link.line),
                                link_text: link.target,
                            });
                        }
                    }
                    for link in painit_core::markdown::markdown_links(&card) {
                        if resolves_to_note(index, &link.path, attachment, note) {
                            out.push(crate::panes::CanvasBacklink {
                                source: attachment.to_owned(),
                                title: title.clone(),
                                snippet: card_line(&card, link.line),
                                link_text: link.path,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn read_note_bodies_borrowed<'a>(
    backend: &dyn UiBackend,
    root: &Path,
    paths: Vec<&'a NotePath>,
) -> HashMap<&'a NotePath, NoteContent> {
    if paths.len() >= PARALLEL_HYDRATE_THRESHOLD {
        paths
            .into_par_iter()
            .filter_map(|path| {
                backend
                    .read_note(root, path)
                    .ok()
                    .map(|content| (path, content))
            })
            .collect()
    } else {
        paths
            .into_iter()
            .filter_map(|path| {
                backend
                    .read_note(root, path)
                    .ok()
                    .map(|content| (path, content))
            })
            .collect()
    }
}

fn search_with_prepared_bodies(
    index: &VaultIndex,
    prepared: &SearchIndex,
    query: &SearchQuery,
) -> Vec<SearchHit> {
    let needle = match query.case_sensitivity {
        CaseSensitivity::Sensitive => query.text.trim().to_owned(),
        CaseSensitivity::Insensitive => query.text.trim().to_lowercase(),
    };
    let tags: Vec<String> = query
        .tags
        .iter()
        .map(|tag| normalize_tag(tag))
        .filter(|tag| !tag.is_empty())
        .collect();

    let mut hits = Vec::new();
    for note in index.notes() {
        let has_tags = tags.iter().all(|tag| {
            note.tags()
                .iter()
                .any(|note_tag| normalize_tag(note_tag) == *tag)
        });
        if !has_tags {
            continue;
        }
        let fallback_body = prepared
            .get(note.id())
            .map(|document| document.content.as_str());
        if let Some(hit) = score_note_with_body(
            note,
            fallback_body,
            &needle,
            query.case_sensitivity,
            tags.len(),
        ) {
            hits.push(hit);
        }
    }

    hits.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.note.cmp(&right.note))
    });
    if query.limit > 0 {
        hits.truncate(query.limit);
    }
    hits
}

fn score_note_with_body(
    note: &IndexedNote,
    fallback_body: Option<&str>,
    needle: &str,
    sensitivity: CaseSensitivity,
    tag_bonus: usize,
) -> Option<SearchHit> {
    let tag_bonus = u32::try_from(tag_bonus).map_or(u32::MAX, |count| count.saturating_mul(300));
    let mut best_score = 0;
    let mut matched_field = MatchField::Content;
    let mut line = None;
    let mut snippet = None;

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
    if let Some((matched_line, matched_snippet)) =
        content_match_with_body(note, fallback_body, needle, sensitivity)
    {
        if best_score == 0 {
            best_score = 100;
            matched_field = MatchField::Content;
        }
        line = Some(matched_line);
        snippet = matched_snippet;
    }

    if best_score == 0 {
        return None;
    }

    Some(SearchHit {
        note: note.id().clone(),
        title: note.title().to_owned(),
        score: best_score.saturating_add(tag_bonus),
        matched_field,
        line,
        snippet,
    })
}

fn fold_for_sensitivity(text: &str, sensitivity: CaseSensitivity) -> std::borrow::Cow<'_, str> {
    match sensitivity {
        CaseSensitivity::Sensitive => std::borrow::Cow::Borrowed(text),
        CaseSensitivity::Insensitive => std::borrow::Cow::Owned(text.to_lowercase()),
    }
}

fn title_score(note: &IndexedNote, needle: &str, sensitivity: CaseSensitivity) -> Option<u32> {
    let title = fold_for_sensitivity(note.title(), sensitivity);
    if title.as_ref() == needle {
        Some(1000)
    } else if title.starts_with(needle) {
        Some(900)
    } else if title.contains(needle) {
        Some(800)
    } else {
        None
    }
}

fn alias_score(note: &IndexedNote, needle: &str, sensitivity: CaseSensitivity) -> Option<u32> {
    note.aliases()
        .iter()
        .filter_map(|alias| {
            let value = fold_for_sensitivity(alias, sensitivity);
            if value.as_ref() == needle {
                Some(700)
            } else if value.contains(needle) {
                Some(600)
            } else {
                None
            }
        })
        .max()
}

fn path_score(note: &IndexedNote, needle: &str, sensitivity: CaseSensitivity) -> u32 {
    let matched = fold_for_sensitivity(note.path().as_str(), sensitivity).contains(needle);
    if matched { 500 } else { 0 }
}

fn content_match_with_body(
    note: &IndexedNote,
    fallback_body: Option<&str>,
    needle: &str,
    sensitivity: CaseSensitivity,
) -> Option<(u32, Option<String>)> {
    let text = note.content().map(NoteContent::as_str).or(fallback_body)?;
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
    let snippet = note.content().map_or_else(
        || NoteContent::new(text).snippet(line, BACKLINK_SNIPPET_CHARS),
        |content| content.snippet(line, BACKLINK_SNIPPET_CHARS),
    );
    Some((line, snippet))
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let needle_bytes = needle.as_bytes();
    if needle_bytes.is_empty() {
        return Some(0);
    }
    haystack
        .as_bytes()
        .windows(needle_bytes.len())
        .position(|window| window.eq_ignore_ascii_case(needle_bytes))
}

fn normalize_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('#').to_lowercase()
}

/// Returns the case-insensitive key used to dedupe unresolved link targets.
///
/// Mirrors the index's name normalization: trimmed, `/` separators, no leading
/// `./` or `/`, lowercased, and without a trailing `.md`.
fn unresolved_target_key(target: &str) -> String {
    let normalized = target.trim().trim_start_matches("./").replace('\\', "/");
    let lowered = normalized.trim_start_matches('/').to_lowercase();
    lowered
        .strip_suffix(".md")
        .unwrap_or(&lowered)
        .trim()
        .to_owned()
}

/// Whether `path` is an attachment type the Quick switcher lists without
/// `showAllFileTypes`: notes' common embeds plus painit's own file views.
fn common_attachment(path: &str) -> bool {
    let path = std::path::Path::new(path);
    if crate::canvas_view::handles(path)
        || crate::bases_view::handles(path)
        || crate::rich::pdf_view::handles(path)
    {
        return true;
    }
    let Some(extension) = path.extension().and_then(std::ffi::OsStr::to_str) else {
        return false;
    };
    [
        "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "mp3", "wav", "ogg", "flac",
        "m4a", "mp4", "webm", "mov", "mkv",
    ]
    .iter()
    .any(|known| extension.eq_ignore_ascii_case(known))
}

/// Whether `target` written in the vault file `source` resolves to `note`.
fn resolves_to_note(index: &VaultIndex, target: &str, source: &str, note: &NoteId) -> bool {
    index
        .resolve_link_from_path(target, source)
        .and_then(|target| target.note_id().cloned())
        .as_ref()
        == Some(note)
}

/// The trimmed text of a one-based line in a canvas text card.
fn card_line(text: &str, line: u32) -> Option<String> {
    let index = usize::try_from(line.saturating_sub(1)).ok()?;
    let line = text.lines().nth(index)?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}
