//! The Backlinks pane and linking an unlinked mention.

use super::sidebar_note_panes::SnippetNavigation;
use super::*;

/// One navigable row of the backlinks pane in render order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BacklinkListRow {
    Group(NotePaneGroup),
    Note {
        id: String,
        title: String,
        note: NoteId,
    },
    Snippet {
        id: String,
        text: String,
        ranges: Vec<Range<usize>>,
        note: NoteId,
        line: Option<u32>,
        mention: Option<MentionLink>,
    },
}

/// An unlinked mention the Link button can turn into a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MentionLink {
    pub(super) target: NoteId,
    pub(super) source_range: Range<usize>,
    pub(super) mentioned: String,
}

impl WorkspaceView {
    /// Toggles whether backlinks show the surrounding lines.
    pub(super) fn toggle_backlink_context(&mut self, cx: &mut Context<Self>) {
        self.backlink_state.extra_context = !self.backlink_state.extra_context;
        self.sidebar_cache.mentions.key = None;
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Toggles whether every backlinks section starts collapsed.
    pub(super) fn toggle_backlink_collapse_all(&mut self, cx: &mut Context<Self>) {
        self.backlink_state.collapse_all = !self.backlink_state.collapse_all;
        self.backlink_state.linked_collapsed = self.backlink_state.collapse_all;
        self.backlink_state.unlinked_collapsed = self.backlink_state.collapse_all;
        self.collapsed_groups.remove(&NotePaneGroup::Linked);
        self.collapsed_groups
            .remove(&NotePaneGroup::UnlinkedIncoming);
        if self.backlink_state.collapse_all {
            self.collapsed_groups.insert(NotePaneGroup::Linked);
            self.collapsed_groups
                .insert(NotePaneGroup::UnlinkedIncoming);
        }
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Cycles the Backlinks pane's sort order.
    pub(super) fn cycle_backlink_sort(&mut self, cx: &mut Context<Self>) {
        self.backlink_state.sort = self.backlink_state.sort.next();
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Shows or hides the Backlinks pane's search filter.
    pub(super) fn toggle_backlink_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backlink_state.show_search = !self.backlink_state.show_search;
        if self.backlink_state.show_search {
            let handle = self.backlink_filter_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Empties the Backlinks pane's filter while keeping its field focused.
    pub(super) fn clear_backlink_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backlink_filter_input
            .update(cx, |input, cx| input.load_content("", cx));
        self.backlink_state.search_query.clear();
        self.backlink_selection = None;
        let handle = self.backlink_filter_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// The trimmed, lowercased Backlinks pane filter.
    fn backlink_query(&self) -> String {
        self.backlink_state.search_query.trim().to_lowercase()
    }

    /// The Backlinks pane header's collapse, context, sort, and filter controls.
    pub(super) fn backlink_pane_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let state = &self.backlink_state;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(self.pane_chip(
                "backlinks-collapse",
                "Collapse",
                state.collapse_all,
                cx.listener(|this, _event, _window, cx| this.toggle_backlink_collapse_all(cx)),
            ))
            .child(self.pane_chip(
                "backlinks-context",
                "Context",
                state.extra_context,
                cx.listener(|this, _event, _window, cx| this.toggle_backlink_context(cx)),
            ))
            .child(
                div()
                    .id("backlinks-sort")
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.outline)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(|this, _event, _window, cx| this.cycle_backlink_sort(cx)))
                    .child(SharedString::from(format!("Sort: {}", state.sort.label()))),
            )
            .child(self.pane_chip(
                "backlinks-filter",
                "Filter",
                state.show_search,
                cx.listener(|this, _event, window, cx| this.toggle_backlink_search(window, cx)),
            ))
            .into_any_element()
    }

    /// The Backlinks pane's in-pane search filter field.
    pub(super) fn render_backlink_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let has_query = !self.backlink_state.search_query.is_empty();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.recessed_input_well(self.backlink_filter_input.clone())),
            )
            .when(has_query, |row| {
                row.child(
                    div()
                        .id("backlinks-filter-clear")
                        .size(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.clear_backlink_filter(window, cx);
                        }))
                        .child(icon(IconName::X, 12.0, theme.muted)),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_backlinks(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        if self.session.active_note().is_none() {
            return (
                None,
                self.empty_note_pane(IconName::Backlink, "No note is open"),
            );
        }
        let backlinks = &self.sidebar_cache.backlinks.backlinks;
        let mentions = &self.sidebar_cache.mentions.incoming;
        let rows = self.backlink_list_rows();
        let mut linked = Vec::new();
        let mut unlinked = Vec::new();
        let mut linked_index = None;
        let mut unlinked_index = None;
        let mut in_linked = true;
        for (index, row) in rows.iter().enumerate() {
            let element = match row {
                BacklinkListRow::Group(NotePaneGroup::Linked) => {
                    linked_index = Some(index);
                    continue;
                }
                BacklinkListRow::Group(_) => {
                    unlinked_index = Some(index);
                    in_linked = false;
                    continue;
                }
                BacklinkListRow::Note { id, title, note } => {
                    self.linked_note_row(id.clone(), title.clone(), note.clone(), Some(index), cx)
                }
                BacklinkListRow::Snippet {
                    id,
                    text,
                    ranges,
                    note,
                    line,
                    mention,
                } => self.snippet_row(
                    id.clone(),
                    text,
                    ranges,
                    note.clone(),
                    Some(SnippetNavigation { index, line: *line }),
                    mention.as_ref(),
                    cx,
                ),
            };
            if in_linked {
                linked.push(element);
            } else {
                unlinked.push(element);
            }
        }
        let mut children = self.note_pane_group_rows(
            NotePaneGroup::Linked,
            "Linked mentions",
            backlinks.len(),
            linked,
            linked_index,
            cx,
        );
        children.extend(self.note_pane_group_rows(
            NotePaneGroup::UnlinkedIncoming,
            "Unlinked mentions",
            mentions.count,
            unlinked,
            unlinked_index,
            cx,
        ));
        let content = div()
            .id("backlink-list")
            .track_focus(&self.backlink_list_focus)
            .key_context("BacklinkList")
            .track_scroll(&self.backlink_scroll)
            .on_action(cx.listener(Self::backlink_list_up))
            .on_action(cx.listener(Self::backlink_list_down))
            .on_action(cx.listener(Self::backlink_list_open))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .children(children);
        (Some(backlinks.len()), content.into_any_element())
    }

    /// The modification and creation times of `notes`, read from disk once per
    /// index state. The panes ask on every frame.
    pub(super) fn backlink_times<'a>(
        &self,
        notes: impl Iterator<Item = &'a NoteId>,
    ) -> HashMap<NoteId, (u64, u64)> {
        let key = IndexCacheKey::from_vault_key(self.session.cache_key());
        let mut cache = self.backlink_times.borrow_mut();
        if cache.0 != Some(key) {
            *cache = (Some(key), HashMap::new());
        }
        let root = self.session.vault_root();
        notes
            .map(|note| {
                let times = *cache.1.entry(note.clone()).or_insert_with(|| {
                    root.zip(self.session.note_path(note))
                        .and_then(|(root, path)| self.backend.file_times(root, path.as_str()))
                        .unwrap_or((0, 0))
                });
                (note.clone(), times)
            })
            .collect()
    }

    /// Sorts backlink or mention groups in the given order.
    fn sort_backlink_groups(
        &self,
        groups: &mut [(NoteId, String, Vec<BacklinkListRow>)],
        order: FileSortOrder,
    ) {
        let stamps = match order {
            FileSortOrder::NameAsc | FileSortOrder::NameDesc => HashMap::new(),
            _ => self.backlink_times(groups.iter().map(|(note, _, _)| note)),
        };
        groups.sort_by(|(left_note, left_title, _), (right_note, right_title, _)| {
            let by_name = natural_cmp(left_title, right_title)
                .then_with(|| natural_cmp(left_note.as_str(), right_note.as_str()));
            let left_stamp = stamps.get(left_note).copied().unwrap_or((0, 0));
            let right_stamp = stamps.get(right_note).copied().unwrap_or((0, 0));
            match order {
                FileSortOrder::NameAsc => by_name,
                FileSortOrder::NameDesc => by_name.reverse(),
                FileSortOrder::ModifiedNewest => right_stamp.0.cmp(&left_stamp.0).then(by_name),
                FileSortOrder::ModifiedOldest => left_stamp.0.cmp(&right_stamp.0).then(by_name),
                FileSortOrder::CreatedNewest => right_stamp.1.cmp(&left_stamp.1).then(by_name),
                FileSortOrder::CreatedOldest => left_stamp.1.cmp(&right_stamp.1).then(by_name),
            }
        });
    }

    /// Builds the linked and unlinked groups from cached backlink data.
    #[allow(
        clippy::fn_params_excessive_bools,
        reason = "One flag selects the wider context without a wrapper type"
    )]
    pub(super) fn build_backlink_group_lists(
        &self,
        backlinks: &[Backlink],
        mentions: &MentionSection,
        extra: bool,
        query: &str,
        order: FileSortOrder,
    ) -> (
        Vec<(NoteId, String, Vec<BacklinkListRow>)>,
        Vec<(NoteId, String, Vec<BacklinkListRow>)>,
    ) {
        let mut linked_groups: Vec<(NoteId, String, Vec<BacklinkListRow>)> = Vec::new();
        let mut group_at: HashMap<NoteId, usize> = HashMap::new();
        let mut source_texts: HashMap<NoteId, Option<String>> = HashMap::new();
        let mut previous: Option<(&NoteId, u32)> = None;
        for backlink in backlinks {
            let place = (&backlink.source, backlink.line);
            // Several links on one line share one excerpt.
            if previous == Some(place) {
                continue;
            }
            let group_index = match group_at.get(&backlink.source).copied() {
                Some(index) => index,
                None => {
                    let title = self
                        .session
                        .note_title(&backlink.source)
                        .unwrap_or_else(|| backlink.source_path.as_str())
                        .to_owned();
                    let index = linked_groups.len();
                    linked_groups.push((backlink.source.clone(), title, Vec::new()));
                    group_at.insert(backlink.source.clone(), index);
                    index
                }
            };
            previous = Some(place);
            let text = if extra {
                source_texts
                    .entry(backlink.source.clone())
                    .or_insert_with(|| self.note_source_text(&backlink.source))
                    .as_deref()
                    .and_then(|text| line_context(text, backlink.line, true))
                    .unwrap_or_else(|| backlink.snippet.clone())
            } else {
                backlink.snippet.clone()
            };
            if let Some((_, _, snippets)) = linked_groups.get_mut(group_index) {
                snippets.push(BacklinkListRow::Snippet {
                    id: format!("backlink-{}:{}", backlink.source.as_str(), backlink.line),
                    text,
                    ranges: Vec::new(),
                    note: backlink.source.clone(),
                    line: Some(backlink.line),
                    mention: None,
                });
            }
        }
        let unlinked_groups: Vec<(NoteId, String, Vec<BacklinkListRow>)> = mentions
            .groups
            .iter()
            .map(|group| {
                let snippets = group
                    .matches
                    .iter()
                    .map(|mention| {
                        let mentioned = mention
                            .ranges
                            .first()
                            .and_then(|range| mention.text.get(range.clone()))
                            .unwrap_or_default()
                            .to_owned();
                        let mention_link = mention
                            .target
                            .clone()
                            .filter(|_| !mentioned.is_empty())
                            .map(|target| MentionLink {
                                target,
                                source_range: mention.source_range.clone(),
                                mentioned,
                            });
                        BacklinkListRow::Snippet {
                            id: format!("mention-{}:{}", group.note.as_str(), mention.offset),
                            text: mention.text.clone(),
                            ranges: mention.ranges.clone(),
                            note: group.note.clone(),
                            line: None,
                            mention: mention_link,
                        }
                    })
                    .collect();
                (group.note.clone(), group.label.clone(), snippets)
            })
            .collect();
        let filter = |groups: Vec<(NoteId, String, Vec<BacklinkListRow>)>| {
            let query = query.trim().to_lowercase();
            if query.is_empty() {
                return groups;
            }
            groups
                .into_iter()
                .filter(|(note, title, snippets)| {
                    title.to_lowercase().contains(&query)
                        || self
                            .session
                            .note_path(note)
                            .is_some_and(|path| path.as_str().to_lowercase().contains(&query))
                        || snippets.iter().any(|row| match row {
                            BacklinkListRow::Snippet { text, .. } => {
                                text.to_lowercase().contains(&query)
                            }
                            _ => false,
                        })
                })
                .collect()
        };
        let mut linked_groups = filter(linked_groups);
        let mut unlinked_groups = filter(unlinked_groups);
        self.sort_backlink_groups(&mut linked_groups, order);
        self.sort_backlink_groups(&mut unlinked_groups, order);
        (linked_groups, unlinked_groups)
    }

    /// Flattens the visible backlinks pane rows in render order.
    fn backlink_list_rows(&self) -> Vec<BacklinkListRow> {
        let (linked_groups, unlinked_groups) = self.build_backlink_group_lists(
            &self.sidebar_cache.backlinks.backlinks,
            &self.sidebar_cache.mentions.incoming,
            self.backlink_state.extra_context,
            &self.backlink_query(),
            self.backlink_state.sort,
        );
        let mut rows = vec![BacklinkListRow::Group(NotePaneGroup::Linked)];
        if !self.collapsed_groups.contains(&NotePaneGroup::Linked) {
            for (note, title, snippets) in linked_groups {
                rows.push(BacklinkListRow::Note {
                    id: format!("backlink-{}", note.as_str()),
                    title,
                    note,
                });
                rows.extend(snippets);
            }
        }
        rows.push(BacklinkListRow::Group(NotePaneGroup::UnlinkedIncoming));
        if !self
            .collapsed_groups
            .contains(&NotePaneGroup::UnlinkedIncoming)
        {
            for (note, title, snippets) in unlinked_groups {
                rows.push(BacklinkListRow::Note {
                    id: format!("mentions-{}", note.as_str()),
                    title,
                    note,
                });
                rows.extend(snippets);
            }
        }
        rows
    }

    /// Returns a note's source text for building wider backlink context.
    fn note_source_text(&self, note: &NoteId) -> Option<String> {
        if let Some(content) = self.session.note_content(note) {
            return Some(content.to_owned());
        }
        if let Some(content) = self.session.index().and_then(|index| index.content(note)) {
            return Some(content.to_owned());
        }
        let root = self.session.vault_root()?;
        let path = self.session.note_path(note)?;
        self.backend
            .read_note(root, path)
            .ok()
            .map(painit_core::NoteContent::into_string)
    }

    /// Turns an unlinked mention of `target` in `source` into a link.
    pub(super) fn link_mention(
        &mut self,
        source: NoteId,
        target: NoteId,
        range: Range<usize>,
        mentioned: String,
        cx: &mut Context<Self>,
    ) {
        let format = LinkFormat::from_config(
            self.session
                .vault_settings()
                .and_then(|settings| settings.app.new_link_format.as_deref()),
        );
        let markdown = self
            .session
            .vault_settings()
            .and_then(|settings| settings.app.use_markdown_links)
            .unwrap_or(false);
        let link = self.session.index().and_then(|index| {
            link_for_mention(index, &target, &source, &mentioned, format, markdown)
        });
        let Some(link) = link else {
            self.status = "Could not build a link for that mention".to_owned();
            cx.notify();
            return;
        };
        // The mention was found in the file's bytes; the edit happens in the
        // editor's form of the text.
        let range = self
            .session
            .index()
            .and_then(|index| index.content(&source))
            .map_or_else(
                || range.clone(),
                |raw| {
                    painit_core::text::FileText::offset_in_text(raw, range.start)
                        ..painit_core::text::FileText::offset_in_text(raw, range.end)
                },
            );
        let active_loaded = self.session.active_note() == Some(&source)
            && self.loaded_note.as_ref() == Some(&source);
        if active_loaded {
            let content = self.editor.read(cx).content().to_owned();
            if content.get(range.clone()) != Some(mentioned.as_str()) {
                self.status = format!("{} changed; not linked", source.as_str());
                cx.notify();
                return;
            }
            self.editor.update(cx, |editor, cx| {
                editor.replace_text_at(range, &link, cx);
            });
        } else {
            match self
                .session
                .replace_note_span(&source, range, &mentioned, &link)
            {
                Ok(()) => {}
                Err(error) => {
                    self.status = error.to_string();
                    cx.notify();
                    return;
                }
            }
        }
        self.sidebar_cache.backlinks.key = None;
        self.sidebar_cache.mentions.key = None;
        self.sidebar_cache.doc_backlinks.clear();
        self.sync_popouts_from_session(cx);
        self.status = "Linked mention".to_owned();
        cx.notify();
    }

    /// The direct child index inside the backlinks scroll container for a
    /// flattened row, accounting for placeholders and group spacers.
    pub(super) fn backlink_child_index(
        rows: &[BacklinkListRow],
        collapsed_groups: &BTreeSet<NotePaneGroup>,
        row_index: usize,
    ) -> Option<usize> {
        let mut child = 0usize;
        let mut index = 0usize;
        while let Some(row) = rows.get(index) {
            let BacklinkListRow::Group(group) = row else {
                if index == row_index {
                    return Some(child);
                }
                child += 1;
                index += 1;
                continue;
            };
            if index == row_index {
                return Some(child);
            }
            child += 1;
            index += 1;
            let rows_start = index;
            while let Some(next) = rows.get(index)
                && !matches!(next, BacklinkListRow::Group(_))
            {
                if index == row_index {
                    return Some(child);
                }
                child += 1;
                index += 1;
            }
            if rows_start == index && !collapsed_groups.contains(group) {
                // The "None" placeholder takes a child slot.
                child += 1;
            }
            // The group's bottom spacer takes a child slot.
            child += 1;
        }
        None
    }

    /// Opens a backlink target and, when known, moves the caret to its line.
    pub(super) fn open_backlink_note(
        &mut self,
        note: NoteId,
        line: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        let target = note.clone();
        self.open_note(note, cx);
        if let Some(line) = line
            && self.session.active_note() == Some(&target)
        {
            self.jump_to_heading(line, cx);
        }
    }

    fn move_backlink_selection(&mut self, step: FileTreeStep, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let rows = self.backlink_list_rows();
        let len = rows.len();
        self.backlink_selection = step_list_selection(self.backlink_selection, len, step);
        if let Some(row_index) = self.backlink_selection
            && let Some(child_index) =
                Self::backlink_child_index(&rows, &self.collapsed_groups, row_index)
        {
            self.backlink_scroll.scroll_to_item(child_index);
        }
        cx.notify();
    }

    fn backlink_list_up(
        &mut self,
        _: &SidebarListUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_backlink_selection(FileTreeStep::Previous, cx);
    }

    fn backlink_list_down(
        &mut self,
        _: &SidebarListDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_backlink_selection(FileTreeStep::Next, cx);
    }

    fn backlink_list_open(
        &mut self,
        _: &SidebarListOpen,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        let rows = self.backlink_list_rows();
        let selection = self.backlink_selection.filter(|index| *index < rows.len());
        if self.backlink_selection != selection {
            self.backlink_selection = selection;
            cx.notify();
        }
        let Some(row) = selection.and_then(|index| rows.get(index)) else {
            return;
        };
        match row {
            BacklinkListRow::Group(group) => {
                self.toggle_note_pane_group(*group, cx);
            }
            BacklinkListRow::Note { note, .. } => {
                self.open_backlink_note(note.clone(), None, cx);
            }
            BacklinkListRow::Snippet { note, line, .. } => {
                self.open_backlink_note(note.clone(), *line, cx);
            }
        }
        cx.notify();
    }
}
