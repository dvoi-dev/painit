use super::*;

/// The six Search result sort orders, matching Obsidian's dropdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SearchSortOrder {
    /// File name, A to Z.
    #[default]
    FileNameAsc,
    /// File name, Z to A.
    FileNameDesc,
    /// Modified time, newest first.
    ModifiedNewest,
    /// Modified time, oldest first.
    ModifiedOldest,
    /// Created time, newest first.
    CreatedNewest,
    /// Created time, oldest first.
    CreatedOldest,
}

impl SearchSortOrder {
    /// The label shown on the sort control.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::FileNameAsc => "File name (A to Z)",
            Self::FileNameDesc => "File name (Z to A)",
            Self::ModifiedNewest => "Modified time (new to old)",
            Self::ModifiedOldest => "Modified time (old to new)",
            Self::CreatedNewest => "Created time (new to old)",
            Self::CreatedOldest => "Created time (old to new)",
        }
    }

    /// The next order in the cycle.
    pub(super) const fn next(self) -> Self {
        match self {
            Self::FileNameAsc => Self::FileNameDesc,
            Self::FileNameDesc => Self::ModifiedNewest,
            Self::ModifiedNewest => Self::ModifiedOldest,
            Self::ModifiedOldest => Self::CreatedNewest,
            Self::CreatedNewest => Self::CreatedOldest,
            Self::CreatedOldest => Self::FileNameAsc,
        }
    }

    /// Whether this order needs file timestamps.
    pub(super) const fn uses_times(self) -> bool {
        !matches!(self, Self::FileNameAsc | Self::FileNameDesc)
    }
}

/// Whether "Copy search results" writes bare names or full vault paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SearchPathMode {
    /// Base name without the `.md` extension.
    #[default]
    NameOnly,
    /// Vault-relative path with extension and folders.
    FullPath,
}

/// Link style of one copied search result line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SearchLinkStyle {
    /// Plain text.
    #[default]
    None,
    /// `[[target]]`.
    Wikilink,
    /// `[name](target)`.
    Markdown,
}

impl SearchLinkStyle {
    /// Every link style in menu order.
    pub(super) const ALL: [Self; 3] = [Self::None, Self::Wikilink, Self::Markdown];

    /// The label shown in the copy dialog.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Wikilink => "Wikilink",
            Self::Markdown => "Markdown link",
        }
    }
}

/// List prefix of one copied search result line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SearchListPrefix {
    /// No prefix.
    #[default]
    None,
    /// `- `.
    Dash,
    /// `* `.
    Asterisk,
    /// `1. `, `2. `, ...
    Numbered,
}

impl SearchListPrefix {
    /// Every list prefix in menu order.
    pub(super) const ALL: [Self; 4] = [Self::None, Self::Dash, Self::Asterisk, Self::Numbered];

    /// The label shown in the copy dialog.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Dash => "Dash (-)",
            Self::Asterisk => "Asterisk (*)",
            Self::Numbered => "Numbered",
        }
    }
}

/// One file line in the "Copy search results" dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CopyEntry {
    /// Vault-relative path with extension.
    pub(super) path: String,
    /// Base name without `.md` (or the full base name for other files).
    pub(super) name: String,
}

/// Collects the file entries of a result list in display order.
pub(super) fn copy_search_entries(hits: &[SearchResult]) -> Vec<CopyEntry> {
    hits.iter()
        .map(|hit| {
            let path = hit.path.clone();
            let base = path.rsplit('/').next().unwrap_or(path.as_str());
            let name = base.strip_suffix(".md").unwrap_or(base).to_owned();
            CopyEntry { path, name }
        })
        .collect()
}

/// Renders the copied text for every combination of path mode, link style,
/// and list prefix. Lines are joined by `\n` with no trailing newline.
pub(super) fn copy_search_text(
    entries: &[CopyEntry],
    path_mode: SearchPathMode,
    link: SearchLinkStyle,
    prefix: SearchListPrefix,
) -> String {
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let target = match path_mode {
                SearchPathMode::NameOnly => entry.name.as_str(),
                SearchPathMode::FullPath => entry.path.as_str(),
            };
            let body = match link {
                SearchLinkStyle::None => target.to_owned(),
                SearchLinkStyle::Wikilink => format!("[[{target}]]"),
                SearchLinkStyle::Markdown => format!("[{}]({target})", entry.name),
            };
            match prefix {
                SearchListPrefix::None => body,
                SearchListPrefix::Dash => format!("- {body}"),
                SearchListPrefix::Asterisk => format!("* {body}"),
                SearchListPrefix::Numbered => format!("{}. {body}", index.saturating_add(1)),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Orders results the way Obsidian's Search dropdown does.
pub(super) fn sort_search_results(
    results: &mut [SearchResult],
    order: SearchSortOrder,
    times: &HashMap<String, (u64, u64)>,
) {
    let tie = |left: &SearchResult, right: &SearchResult| right.path.cmp(&left.path);
    let stamps = |hit: &SearchResult| times.get(&hit.path).copied().unwrap_or((0, 0));
    match order {
        SearchSortOrder::FileNameAsc => results.sort_by(|left, right| {
            search_natural_cmp(&left.title, &right.title).then_with(|| tie(left, right))
        }),
        SearchSortOrder::FileNameDesc => results.sort_by(|left, right| {
            search_natural_cmp(&right.title, &left.title).then_with(|| tie(left, right))
        }),
        SearchSortOrder::ModifiedNewest => {
            results.sort_by_key(|hit| std::cmp::Reverse(stamps(hit).0));
        }
        SearchSortOrder::ModifiedOldest => results.sort_by_key(|hit| stamps(hit).0),
        SearchSortOrder::CreatedNewest => {
            results.sort_by_key(|hit| std::cmp::Reverse(stamps(hit).1));
        }
        SearchSortOrder::CreatedOldest => results.sort_by_key(|hit| stamps(hit).1),
    }
}

/// Compares two note names the way Obsidian's numeric locale collation does:
/// punctuation before digits before letters, digit runs by value, case last.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
pub(super) fn search_natural_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    let mut left_chars = left.chars().peekable();
    let mut right_chars = right.chars().peekable();
    let mut tertiary = std::cmp::Ordering::Equal;
    loop {
        let (left_char, right_char) =
            match (left_chars.peek().copied(), right_chars.peek().copied()) {
                (Some(left_char), Some(right_char)) => (left_char, right_char),
                (None, None) => return tertiary,
                (None, Some(_)) => return std::cmp::Ordering::Less,
                (Some(_), None) => return std::cmp::Ordering::Greater,
            };
        if left_char.is_ascii_digit() && right_char.is_ascii_digit() {
            let left_digits = take_digits(&mut left_chars);
            let right_digits = take_digits(&mut right_chars);
            let ordering = numeric_compare(&left_digits, &right_digits);
            if ordering == std::cmp::Ordering::Equal {
                if tertiary == std::cmp::Ordering::Equal {
                    tertiary = left_digits.len().cmp(&right_digits.len());
                }
            } else {
                return ordering;
            }
            continue;
        }
        let class_order = collation_class(left_char).cmp(&collation_class(right_char));
        if class_order != std::cmp::Ordering::Equal {
            return class_order;
        }
        let fold_order = fold_char(left_char).cmp(&fold_char(right_char));
        if fold_order != std::cmp::Ordering::Equal {
            return fold_order;
        }
        if tertiary == std::cmp::Ordering::Equal && left_char != right_char {
            tertiary = right_char.is_lowercase().cmp(&left_char.is_lowercase());
        }
        left_chars.next();
        right_chars.next();
    }
}

fn collation_class(character: char) -> u8 {
    match (character.is_alphabetic(), character.is_numeric()) {
        (true, _) => 2,
        (false, true) => 1,
        (false, false) => 0,
    }
}

fn fold_char(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

fn take_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut out = String::new();
    while let Some(character) = chars.peek().copied() {
        if !character.is_ascii_digit() {
            break;
        }
        out.push(character);
        chars.next();
    }
    out
}

fn numeric_compare(left: &str, right: &str) -> std::cmp::Ordering {
    let left = left.trim_start_matches('0');
    let right = right.trim_start_matches('0');
    left.len().cmp(&right.len()).then_with(|| left.cmp(right))
}

impl WorkspaceView {
    /// Opens the Search pane scoped to `folder` and its subfolders.
    pub(super) fn search_in_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        let folder = folder.trim_matches('/').to_owned();
        if folder.is_empty() {
            return;
        }
        self.left_visible = true;
        self.sidebar_tab = SidebarTab::Search;
        self.search_folder = Some(folder.clone());
        self.pending_focus = Some(FocusTarget::Search);
        self.status = format!("Searching in {folder}");
        cx.notify();
    }

    pub(super) fn search_is_collapsed(&self, note: &NoteId) -> bool {
        self.search_collapse_all ^ self.search_collapsed.contains(note)
    }

    /// Toggles one file group's fold in the Search pane.
    pub(super) fn toggle_search_fold(&mut self, note: NoteId, cx: &mut Context<Self>) {
        if !self.search_collapsed.remove(&note) {
            self.search_collapsed.insert(note);
        }
        cx.notify();
    }

    /// Opens the "Copy search results" dialog with its defaults reset.
    pub(super) fn open_copy_search_results(&mut self, cx: &mut Context<Self>) {
        self.search_copy_show_path = false;
        self.search_copy_link = SearchLinkStyle::default();
        self.search_copy_prefix = SearchListPrefix::default();
        self.overlay = Overlay::CopySearchResults;
        self.pending_focus = Some(FocusTarget::Workspace);
        cx.notify();
    }

    /// The text the copy dialog previews and copies, in current display order.
    pub(super) fn search_copy_text(&self) -> String {
        let entries = copy_search_entries(&self.sidebar_cache.search.hits);
        let path_mode = if self.search_copy_show_path {
            SearchPathMode::FullPath
        } else {
            SearchPathMode::NameOnly
        };
        copy_search_text(
            &entries,
            path_mode,
            self.search_copy_link,
            self.search_copy_prefix,
        )
    }

    /// A small toggle chip used by the Search pane toolbar.
    pub(super) fn search_chip(
        &self,
        id: &'static str,
        label: &'static str,
        state: OnOff,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state.is_on();
        let chip = div()
            .id(id)
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALLER))
            .cursor_pointer()
            .on_click(handler)
            .child(label);
        if active {
            chip.bg(theme.secondary_container)
                .text_color(theme.primary)
                .into_any_element()
        } else {
            chip.text_color(theme.muted)
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                .into_any_element()
        }
    }

    /// A small icon button used by the Search pane toolbar and modal.
    pub(super) fn search_icon_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(id)
            .size(px(24.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(handler)
            .child(icon(icon_name, 14.0, theme.muted))
            .into_any_element()
    }

    /// Renders the "Copy search results" modal.
    pub(super) fn render_copy_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let preview = self.search_copy_text();
        let shown = if preview.is_empty() {
            "No results to copy".to_owned()
        } else {
            preview.clone()
        };
        self
            .style_modal_card(div().id("copy-results-card"), 560.0)
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .pb(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Copy search results"),
                    )
                    .child(self.styled_button(
                        "copy-results-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("copy-results-preview")
                    .h(px(110.0))
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.foreground)
                    .child(shown),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().text_size(px(FONT_UI_SMALL)).text_color(theme.foreground).child("Show path"))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child("Display full path of the file rather than just the file name."),
                            ),
                    )
                    .child(self.render_toggle_switch(
                        "copy-results-show-path",
                        OnOff::from(self.search_copy_show_path),
                        cx.listener(|this, _event, _window, cx| {
                            this.search_copy_show_path = !this.search_copy_show_path;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().text_size(px(FONT_UI_SMALL)).text_color(theme.foreground).child("Link style"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .children(SearchLinkStyle::ALL.into_iter().map(|style| {
                                self.search_chip(
                                    match style {
                                        SearchLinkStyle::None => "copy-link-none",
                                        SearchLinkStyle::Wikilink => "copy-link-wikilink",
                                        SearchLinkStyle::Markdown => "copy-link-markdown",
                                    },
                                    style.label(),
                                    OnOff::from(self.search_copy_link == style),
                                    cx.listener(move |this, _event, _window, cx| {
                                        this.search_copy_link = style;
                                        cx.notify();
                                    }),
                                )
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().text_size(px(FONT_UI_SMALL)).text_color(theme.foreground).child("List prefix"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .children(SearchListPrefix::ALL.into_iter().map(|prefix| {
                                self.search_chip(
                                    match prefix {
                                        SearchListPrefix::None => "copy-prefix-none",
                                        SearchListPrefix::Dash => "copy-prefix-dash",
                                        SearchListPrefix::Asterisk => "copy-prefix-asterisk",
                                        SearchListPrefix::Numbered => "copy-prefix-numbered",
                                    },
                                    prefix.label(),
                                    OnOff::from(self.search_copy_prefix == prefix),
                                    cx.listener(move |this, _event, _window, cx| {
                                        this.search_copy_prefix = prefix;
                                        cx.notify();
                                    }),
                                )
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(self.styled_button(
                        "copy-results-done",
                        "Done",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "copy-results-copy",
                        "Copy results",
                        ButtonTone::Primary,
                        cx.listener(move |this, _event, _window, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(preview.clone()));
                            this.status = "Results copied to your clipboard.".to_owned();
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }
}
