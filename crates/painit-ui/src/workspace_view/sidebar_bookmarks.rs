use super::*;

impl WorkspaceView {
    pub(super) fn render_bookmarks(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let items = self
            .session
            .vault_settings()
            .map_or_else(Vec::new, |settings| settings.bookmarks.items.clone());
        let rows = bookmark_rows(&items, &self.bookmark_collapsed, "");
        let mut list = div()
            .id("bookmark-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .gap(px(1.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(4.0))
                    .pt(px(2.0))
                    .pb(px(6.0))
                    .mb(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider.opacity(0.6))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.outline)
                            .child("Bookmarks"),
                    )
                    .child(self.action_button(
                        "bookmark-active",
                        "Bookmark note",
                        cx.listener(|this, _event, _window, cx| {
                            this.bookmark_active_note(cx);
                        }),
                    )),
            );
        if rows.is_empty() {
            list = list.child(
                div()
                    .px(px(6.0))
                    .py(px(8.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("Bookmark the active note to keep it here"),
            );
        }
        for row in &rows {
            list = list.child(self.render_bookmark_row(row, cx));
        }
        list.into_any_element()
    }

    /// Renders one bookmark row.
    pub(super) fn render_bookmark_row(
        &self,
        row: &BookmarkRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth = f32::from(u16::try_from(row.depth).unwrap_or(0));
        let item = row.item.clone();
        let at = row.at.clone();
        let key = row.key.clone();
        let group = item.kind() == "group";
        let label = item.display_title();
        let mut line = div()
            .id(SharedString::from(format!("bookmark-{}", row.key)))
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pl(px(f32::mul_add(depth, 12.0, 6.0)))
            .pr(px(4.0))
            .py(px(3.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover));
        let row_icon = if group {
            if row.collapsed {
                icon(IconName::ChevronRight, 12.0, theme.muted)
            } else {
                icon(IconName::ChevronDown, 12.0, theme.muted)
            }
        } else {
            let kind_icon = match item.kind() {
                "file" => IconName::FileText,
                "folder" => IconName::Folder,
                "search" => IconName::Search,
                "graph" => IconName::Graph,
                _ => IconName::Bookmark,
            };
            icon(kind_icon, 13.0, theme.muted)
        };
        line = line.child(
            div()
                .w(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(row_icon),
        );
        if group {
            line = line
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    if this.bookmark_collapsed.contains(&key) {
                        this.bookmark_collapsed.remove(&key);
                    } else {
                        this.bookmark_collapsed.insert(key.clone());
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.muted)
                        .child(label),
                );
        } else {
            line = line.child(
                div()
                    .id(SharedString::from(format!("bookmark-open-{}", row.key)))
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(theme.foreground)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.open_bookmark(&item, cx);
                    }))
                    .child(label),
            );
            line = line.child(
                div()
                    .id(SharedString::from(format!("bookmark-remove-{}", row.key)))
                    .size(px(18.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.surface_highest))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.remove_bookmark_at(&at, cx);
                    }))
                    .child(icon(IconName::X, 12.0, theme.outline)),
            );
        }
        line.into_any_element()
    }

    /// Adds the active note to `bookmarks.json`.
    pub(super) fn bookmark_active_note(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(path) = self
            .session
            .index()
            .and_then(|index| index.note(&note))
            .map(|index| index.path().as_str().to_owned())
        else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        if self
            .session
            .vault_settings()
            .is_some_and(|settings| settings.bookmarks.has_file(&path))
        {
            self.status = "This note is already bookmarked".to_owned();
            cx.notify();
            return;
        }
        let bookmark = painit_core::Bookmark::file(&path, None, None, now_millis());
        self.mutate_bookmarks(move |bookmarks| bookmarks.push(bookmark), cx);
    }

    /// Adds the current Search pane query to `bookmarks.json`.
    pub(super) fn bookmark_current_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).content().trim().to_owned();
        if query.is_empty() {
            self.status = "No search to bookmark".to_owned();
            cx.notify();
            return;
        }
        let already = self.session.vault_settings().is_some_and(|settings| {
            settings
                .bookmarks
                .items
                .iter()
                .any(|item| item.kind() == "search" && item.query() == Some(query.as_str()))
        });
        if already {
            self.status = "This search is already bookmarked".to_owned();
            cx.notify();
            return;
        }
        let bookmark = painit_core::Bookmark::search(&query, None, now_millis());
        self.mutate_bookmarks(move |bookmarks| bookmarks.push(bookmark), cx);
    }

    /// Removes the active note's bookmark.
    pub(super) fn remove_active_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .session
            .active_note()
            .and_then(|note| self.session.index().and_then(|index| index.note(note)))
            .map(|index| index.path().as_str().to_owned())
        else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        self.mutate_bookmarks(
            move |bookmarks| {
                let _removed = bookmarks.remove_last_file(&path);
            },
            cx,
        );
    }

    /// Removes the bookmark at an index path.
    pub(super) fn remove_bookmark_at(&mut self, at: &[usize], cx: &mut Context<Self>) {
        let at = at.to_vec();
        self.mutate_bookmarks(
            move |bookmarks| {
                let _removed = bookmarks.remove_at(&at);
            },
            cx,
        );
    }

    /// Applies one bookmark change and writes `bookmarks.json`.
    pub(super) fn mutate_bookmarks(
        &mut self,
        mutate: impl FnOnce(&mut painit_core::Bookmarks),
        cx: &mut Context<Self>,
    ) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        mutate(&mut settings.bookmarks);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = "Saved bookmarks".to_owned(),
            Err(error) => self.status = format!("Could not save bookmarks: {error}"),
        }
        cx.notify();
    }

    /// Opens a bookmark's target.
    pub(super) fn open_bookmark(
        &mut self,
        bookmark: &painit_core::Bookmark,
        cx: &mut Context<Self>,
    ) {
        match resolve_bookmark_target(bookmark) {
            BookmarkTarget::File { path, subpath } => {
                self.open_bookmark_file(&path, subpath.as_deref(), cx);
            }
            BookmarkTarget::Search { query } => {
                self.search_input
                    .update(cx, |input, cx| input.load_content(query.clone(), cx));
                self.search_query = query;
                self.sidebar_tab = SidebarTab::Search;
                self.left_visible = true;
                self.pending_focus = Some(FocusTarget::Search);
                cx.notify();
            }
            BookmarkTarget::Url { url } => {
                cx.open_url(&url);
                self.status = format!("Opening {url}");
                cx.notify();
            }
            BookmarkTarget::Folder { path } => {
                self.expand_folder_and_ancestors(&path);
                self.sidebar_tab = SidebarTab::Files;
                self.left_visible = true;
                self.pending_focus = Some(FocusTarget::FileTree);
                self.status = format!("Opened folder {path}");
                cx.notify();
            }
            BookmarkTarget::Graph => self.open_graph(cx),
            BookmarkTarget::Invalid(message) => {
                self.status = message.to_owned();
                cx.notify();
            }
            BookmarkTarget::Unknown => {}
        }
    }

    /// Opens a `file` bookmark: a Markdown note (optionally at a `#subpath`)
    /// or a non-Markdown vault file such as a canvas, base, or PDF.
    fn open_bookmark_file(&mut self, path: &str, subpath: Option<&str>, cx: &mut Context<Self>) {
        if external_kind(std::path::Path::new(path)).is_some() {
            let full = subpath.map_or_else(|| path.to_owned(), |sub| format!("{path}{sub}"));
            self.open_external(PathBuf::from(full), cx);
            return;
        }
        let Ok(note_path) = NotePath::parse(path) else {
            self.status = "Bookmark path is invalid".to_owned();
            cx.notify();
            return;
        };
        let note = NoteId::from_path(&note_path);
        if !self
            .session
            .index()
            .is_some_and(|index| index.contains(&note))
        {
            self.status = format!("No note found for {path}");
            cx.notify();
            return;
        }
        self.open_note(note.clone(), cx);
        if let Some(subpath) = subpath
            && self.loaded_note.as_ref() == Some(&note)
        {
            self.jump_to_subpath(subpath, cx);
        }
    }

    /// Moves the caret to the heading or block a `#subpath` names.
    fn jump_to_subpath(&mut self, subpath: &str, cx: &mut Context<Self>) {
        let content = self.editor.read(cx).content().to_owned();
        let Some(line) = subpath_line(&content, subpath) else {
            self.status = format!("Subpath not found: {subpath}");
            cx.notify();
            return;
        };
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(painit_core::CursorPosition { line, column: 1 }, cx);
        });
        cx.notify();
    }
}
