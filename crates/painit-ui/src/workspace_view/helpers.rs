use super::*;

/// Collects every declarative text input in a plugin panel tree.
pub(super) fn collect_text_inputs(
    node: &DeclarativeUiNode,
    out: &mut Vec<(String, String, Option<String>)>,
) {
    match node {
        DeclarativeUiNode::TextInput {
            id,
            value,
            placeholder,
            ..
        } => out.push((id.clone(), value.clone(), placeholder.clone())),
        DeclarativeUiNode::List { items, .. } => {
            for item in items {
                collect_text_inputs(item, out);
            }
        }
        DeclarativeUiNode::Stack { children, .. } => {
            for child in children {
                collect_text_inputs(child, out);
            }
        }
        DeclarativeUiNode::Text { .. }
        | DeclarativeUiNode::Button { .. }
        | DeclarativeUiNode::Table { .. } => {}
    }
}

/// Collects every note currently displayed in a preview or unfocused split pane.
pub(super) fn collect_preview_notes(workspace: &Workspace, out: &mut Vec<NoteId>) {
    let focused_pane = workspace.focused_pane_id();
    let mut stack = vec![workspace.root()];
    while let Some(node) = stack.pop() {
        match node {
            PaneNode::Leaf(pane) => {
                if let Some(tab) = pane.active_tab()
                    && (pane.id() != focused_pane || tab.view() == ViewMode::Preview)
                {
                    out.push(tab.note().clone());
                }
            }
            PaneNode::Split(split) => {
                stack.push(&split.second);
                stack.push(&split.first);
            }
        }
    }
}

/// Checks that both the global catalog/panel epoch and the per-plugin panel
/// epoch still match the in-flight render task.
pub(super) fn plugin_panel_epoch_matches(
    current_global: u64,
    current_per_plugin: Option<u64>,
    task_global: u64,
    task_per_plugin: u64,
) -> bool {
    current_global == task_global && current_per_plugin == Some(task_per_plugin)
}

/// Removes stale input entities and subscriptions belonging to `plugin` that
/// are no longer present in `active_keys`.
pub(super) fn prune_plugin_input_maps<V, S>(
    inputs: &mut BTreeMap<String, V>,
    subscriptions: &mut BTreeMap<String, S>,
    plugin: &PluginId,
    active_keys: &BTreeSet<String>,
) {
    let prefix = format!("{}:", plugin.as_str());
    inputs.retain(|key, _| !key.starts_with(&prefix) || active_keys.contains(key));
    subscriptions.retain(|key, _| !key.starts_with(&prefix) || active_keys.contains(key));
}

/// Scores a fuzzy subsequence match with the shared `painit-core` matcher.
///
/// Higher is better and `None` means no match. Delegating here keeps command
/// palette ranking aligned with the quick switcher and link completion.
pub(super) fn fuzzy_score(needle: &str, haystack: &str) -> Option<f64> {
    painit_core::fuzzy_match(needle.trim(), haystack).map(|matched| matched.score)
}

/// Returns whether `value` already ends in a Markdown extension, ignoring case.
pub(super) fn has_markdown_extension(value: &str) -> bool {
    value
        .rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

/// Returns the label shown under a full-text result.
pub(super) fn search_field_label(field: SearchField) -> &'static str {
    match field {
        SearchField::Title => "Title",
        SearchField::Alias => "Alias",
        SearchField::Property => "Property",
        SearchField::Tag => "Tag",
        SearchField::Path => "Path",
        SearchField::Content => "Content",
        SearchField::All => "Every note",
    }
}

/// Builds single-line input colors seated on the recessed lowest surface.
pub(super) fn single_line_input_colors(theme: &Theme) -> TextAreaColors {
    let mut colors = TextAreaColors::from_theme(theme);
    colors.background = theme.surface_lowest;
    colors
}

/// Renders a wikilink as it was written in the note.
pub(super) fn link_written(link: &painit_core::WikiLink) -> String {
    let mut out = link.target.clone();
    if let Some(heading) = &link.heading {
        out.push('#');
        out.push_str(heading);
    }
    if let Some(alias) = &link.alias {
        out.push('|');
        out.push_str(alias);
    }
    out
}

/// A row label that truncates instead of widening its sidebar.
pub(super) fn ellipsis_label(label: String) -> gpui::Div {
    div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(label)
}

/// One outline row as rendered, with nested rows hidden under folded headings.
pub(super) struct OutlineRow<'a> {
    pub(super) entry: &'a OutlineEntry,
    pub(super) depth: u8,
    pub(super) foldable: bool,
    pub(super) folded: bool,
}

/// Whether heading folding applies to an outline row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OutlineFold {
    Disabled,
    Expanded,
    Folded,
}

/// Flattens outline entries in render order, skipping rows under folded headings.
pub(super) fn visible_outline_rows(
    entries: &[OutlineEntry],
    fold: impl Fn(usize) -> OutlineFold,
) -> Vec<OutlineRow<'_>> {
    let Some(top_level) = entries.iter().map(|entry| entry.level).min() else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    let mut hidden_levels: Vec<u8> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        while hidden_levels
            .last()
            .is_some_and(|level| *level >= entry.level)
        {
            hidden_levels.pop();
        }
        if !hidden_levels.is_empty() {
            continue;
        }
        let line_index = usize::try_from(entry.line.saturating_sub(1)).unwrap_or(usize::MAX);
        let has_children = entries
            .get(index.saturating_add(1))
            .is_some_and(|next| next.level > entry.level);
        let fold_state = fold(line_index);
        let foldable = has_children && fold_state != OutlineFold::Disabled;
        let folded = foldable && fold_state == OutlineFold::Folded;
        if folded {
            hidden_levels.push(entry.level);
        }
        rows.push(OutlineRow {
            entry,
            depth: entry.level.saturating_sub(top_level),
            foldable,
            folded,
        });
    }
    rows
}

/// Keeps the outline rows whose heading text contains the trimmed, lowercased `query`.
pub(super) fn filter_outline_rows<'a>(
    rows: Vec<OutlineRow<'a>>,
    query: &str,
) -> Vec<OutlineRow<'a>> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return rows;
    }
    rows.into_iter()
        .filter(|row| row.entry.text.to_lowercase().contains(&query))
        .collect()
}

/// The line of the last outline entry at or above a one-based source line.
pub(super) fn heading_at_line(outline: &[OutlineEntry], line: u32) -> Option<u32> {
    outline
        .iter()
        .map(|entry| entry.line)
        .take_while(|entry| *entry <= line)
        .last()
}

/// Whether a property value starts with an ISO date.
pub(super) fn looks_like_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 10
        && bytes.iter().take(10).enumerate().all(|(index, byte)| {
            if matches!(index, 4 | 7) {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// The glyph a property row shows for its type.
pub(super) fn property_icon(row: &PropertyRow) -> IconName {
    match row.kind {
        "tags" => IconName::Hash,
        "list" | "object" => IconName::List,
        "bool" => IconName::CheckCircle,
        _ if looks_like_date(&row.value) => IconName::Calendar,
        _ => IconName::FileText,
    }
}

/// Returns the current Unix time in milliseconds for bookmark `ctime`.
pub(super) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Renders `text` with `ranges` highlighted in `color`.
///
/// Ranges outside the text or on a non-character boundary are dropped rather
/// than handed to GPUI, whose debug assertions reject them.
pub(super) fn highlighted_text(
    text: &str,
    ranges: &[Range<usize>],
    color: gpui::Hsla,
) -> AnyElement {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = ranges
        .iter()
        .filter(|range| {
            range.start < range.end
                && range.end <= text.len()
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end)
        })
        .map(|range| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(color),
                    background_color: Some(color.opacity(0.2)),
                    font_weight: Some(gpui::FontWeight::SEMIBOLD),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    if highlights.is_empty() {
        return div()
            .child(SharedString::from(text.to_owned()))
            .into_any_element();
    }
    StyledText::new(text.to_owned())
        .with_highlights(highlights)
        .into_any_element()
}

/// Decorates each matching palette entry with its fuzzy score once, sorts by
/// score descending (then title ascending), and strips the scores.
pub(super) fn rank_command_entries(query: &str, entries: Vec<PaletteEntry>) -> Vec<PaletteEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return entries;
    }
    let mut scored: Vec<(f64, PaletteEntry)> = entries
        .into_iter()
        .filter_map(|entry| {
            let title_score = fuzzy_score(trimmed, &entry.title);
            let detail_score = fuzzy_score(trimmed, &entry.detail);
            let best = match (title_score, detail_score) {
                (Some(title), Some(detail)) => (title + 4.0).max(detail),
                (Some(title), None) => title,
                (None, Some(detail)) => detail,
                (None, None) => return None,
            };
            Some((best, entry))
        })
        .collect();
    scored.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.title.cmp(&right.1.title))
    });
    scored.into_iter().map(|(_, entry)| entry).collect()
}

/// Keeps the file selection on a note that still exists, preferring the active
/// note and then the first note when the previous selection disappeared.
pub(super) fn resolve_file_selection(
    selected: Option<&NoteId>,
    active: Option<&NoteId>,
    notes: &[NoteId],
) -> Option<NoteId> {
    selected
        .filter(|note| notes.contains(note))
        .or_else(|| active.filter(|note| notes.contains(note)))
        .or_else(|| notes.first())
        .cloned()
}

/// Picks a focus target that corresponds to a rendered surface.
pub(super) fn focus_target_for_view(view: Option<ViewMode>) -> FocusTarget {
    match view {
        Some(ViewMode::Source) => FocusTarget::Editor,
        Some(ViewMode::Preview) | None => FocusTarget::Workspace,
    }
}

/// Whether the active tab is pinned and must stay fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActiveTabPin {
    Unpinned,
    Pinned,
}

/// Pinned active tabs stay fixed, so a normal open falls back to a new tab.
pub(super) const fn resolve_open_target(target: OpenTarget, pin: ActiveTabPin) -> OpenTarget {
    match pin {
        ActiveTabPin::Pinned => OpenTarget::NewTab,
        ActiveTabPin::Unpinned => target,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExternalKind {
    Canvas,
    Bases,
    Pdf,
    /// painit cannot show it, but the system may.
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TabDirty {
    Clean,
    Dirty,
}

impl TabDirty {
    pub(super) const fn is_dirty(self) -> bool {
        matches!(self, Self::Dirty)
    }
}

impl From<bool> for TabDirty {
    fn from(dirty: bool) -> Self {
        if dirty { Self::Dirty } else { Self::Clean }
    }
}

/// The current local civil date and time.
pub(super) fn local_now() -> jiff::civil::DateTime {
    jiff::Zoned::now().datetime()
}

/// Adds whole days to a civil date-time, saturating on overflow.
pub(super) fn add_days(at: jiff::civil::DateTime, days: i64) -> jiff::civil::DateTime {
    jiff::SignedDuration::try_from_hours(days.saturating_mul(24))
        .and_then(|span| at.checked_add(span).ok())
        .unwrap_or(at)
}

/// Adds whole minutes to a civil date-time, saturating on overflow.
pub(super) fn add_minutes(at: jiff::civil::DateTime, minutes: i64) -> jiff::civil::DateTime {
    jiff::SignedDuration::try_from_mins(minutes)
        .and_then(|span| at.checked_add(span).ok())
        .unwrap_or(at)
}

pub(super) fn recovery_time(created_ms: u64) -> String {
    let Ok(millis) = i64::try_from(created_ms) else {
        return format!("{created_ms} ms");
    };
    jiff::Timestamp::from_millisecond(millis).map_or_else(
        |_| format!("{created_ms} ms"),
        |at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

/// Formats a Unix timestamp in seconds for Git history rows.
pub(super) fn git_time(timestamp: i64) -> String {
    jiff::Timestamp::from_second(timestamp).map_or_else(
        |_| timestamp.to_string(),
        |at| {
            at.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

pub(super) fn stamp_from(at: &jiff::civil::DateTime) -> painit_core::templates::Stamp {
    painit_core::templates::Stamp {
        year: i64::from(at.year()),
        month: u32::try_from(at.month()).unwrap_or_default(),
        day: u32::try_from(at.day()).unwrap_or_default(),
        hour: u32::try_from(at.hour()).unwrap_or_default(),
        minute: u32::try_from(at.minute()).unwrap_or_default(),
        second: u32::try_from(at.second()).unwrap_or_default(),
    }
}

pub(super) fn workspace_node_value(node: &PaneNode) -> Value {
    match node {
        PaneNode::Leaf(pane) => {
            let active = pane
                .active_tab_id()
                .and_then(|id| pane.tabs().iter().position(|tab| tab.id() == id));
            let tabs: Vec<Value> = pane
                .tabs()
                .iter()
                .map(|tab| {
                    json!({
                        "note": tab.note().as_str(),
                        "title": tab.title(),
                        "view": match tab.view() {
                            ViewMode::Source => "source",
                            ViewMode::Preview => "preview",
                        },
                    })
                })
                .collect();
            json!({"type": "leaf", "active": active, "tabs": tabs})
        }
        PaneNode::Split(split) => json!({
            "type": "split",
            "axis": match split.direction {
                SplitAxis::Horizontal => "horizontal",
                SplitAxis::Vertical => "vertical",
            },
            "first": workspace_node_value(&split.first),
            "second": workspace_node_value(&split.second),
        }),
    }
}

pub(super) fn restore_workspace_node(
    workspace: &mut Workspace,
    pane: PaneId,
    value: &Value,
) -> Result<(), String> {
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if kind == "split" {
        let axis = match value.get("axis").and_then(Value::as_str) {
            Some("horizontal") => SplitAxis::Horizontal,
            Some("vertical") => SplitAxis::Vertical,
            _ => return Err("Saved workspace has an invalid split axis".to_owned()),
        };
        workspace
            .focus_pane(pane)
            .map_err(|error| error.to_string())?;
        let second = workspace
            .split(axis, None)
            .map_err(|error| error.to_string())?;
        let (Some(first_value), Some(second_value)) = (value.get("first"), value.get("second"))
        else {
            return Err("Saved workspace split has no children".to_owned());
        };
        restore_workspace_node(workspace, pane, first_value)?;
        restore_workspace_node(workspace, second, second_value)?;
        return Ok(());
    }
    let Some(tabs) = value.get("tabs").and_then(Value::as_array) else {
        return Err("Saved workspace leaf has no tabs".to_owned());
    };
    let mut tab_ids = Vec::new();
    for tab in tabs {
        let Some(note) = tab.get("note").and_then(Value::as_str) else {
            continue;
        };
        let Ok(note_id) = NoteId::new(note.to_owned()) else {
            continue;
        };
        let title = tab
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(note)
            .to_owned();
        if let Ok(tab_id) = workspace.open_note_in_pane(pane, note_id, title.clone()) {
            if let Some(saved) = workspace.tab_mut(tab_id) {
                saved.set_view(
                    if tab.get("view").and_then(Value::as_str) == Some("preview") {
                        ViewMode::Preview
                    } else {
                        ViewMode::Source
                    },
                );
            }
            tab_ids.push(tab_id);
        }
    }
    if let Some(active) = value
        .get("active")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| tab_ids.get(index))
    {
        let _already_active = workspace.activate_tab(*active);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct FolderTreeNode {
    subfolders: BTreeMap<String, Self>,
    files: Vec<FileTreeLeaf>,
}

/// The six file-explorer sort orders, matching Obsidian's File explorer menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum FileSortOrder {
    /// File name, A to Z.
    #[default]
    NameAsc,
    /// File name, Z to A.
    NameDesc,
    /// Modified time, newest first.
    ModifiedNewest,
    /// Modified time, oldest first.
    ModifiedOldest,
    /// Created time, newest first.
    CreatedNewest,
    /// Created time, oldest first.
    CreatedOldest,
}

impl FileSortOrder {
    /// Every order in menu order.
    pub(super) const ALL: [Self; 6] = [
        Self::NameAsc,
        Self::NameDesc,
        Self::ModifiedNewest,
        Self::ModifiedOldest,
        Self::CreatedNewest,
        Self::CreatedOldest,
    ];

    /// The label shown in the sort menu.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::NameAsc => "File name (A to Z)",
            Self::NameDesc => "File name (Z to A)",
            Self::ModifiedNewest => "Modified time (new to old)",
            Self::ModifiedOldest => "Modified time (old to new)",
            Self::CreatedNewest => "Created time (new to old)",
            Self::CreatedOldest => "Created time (old to new)",
        }
    }

    /// Whether this order needs file timestamps.
    pub(super) const fn uses_times(self) -> bool {
        !matches!(self, Self::NameAsc | Self::NameDesc)
    }

    /// The string the persisted workspace state records.
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::NameAsc => "alphabetical",
            Self::NameDesc => "alphabeticalReverse",
            Self::ModifiedNewest => "byModifiedTime",
            Self::ModifiedOldest => "byModifiedTimeReverse",
            Self::CreatedNewest => "byCreatedTime",
            Self::CreatedOldest => "byCreatedTimeReverse",
        }
    }

    /// Parses a stored sort order, returning `None` for unknown strings.
    pub(super) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|order| order.as_str() == value)
    }

    /// The next order in the cycle.
    pub(super) const fn next(self) -> Self {
        match self {
            Self::NameAsc => Self::NameDesc,
            Self::NameDesc => Self::ModifiedNewest,
            Self::ModifiedNewest => Self::ModifiedOldest,
            Self::ModifiedOldest => Self::CreatedNewest,
            Self::CreatedNewest => Self::CreatedOldest,
            Self::CreatedOldest => Self::NameAsc,
        }
    }
}

pub(super) enum FileTreeLeaf {
    Note {
        path: NotePath,
        note: NoteId,
        title: String,
    },
    External {
        path: String,
        note: NoteId,
        title: String,
        kind: ExternalKind,
    },
}

impl FileTreeLeaf {
    pub(super) fn title_and_path(&self) -> (&str, &str) {
        match self {
            Self::Note { path, title, .. } => (title.as_str(), path.as_str()),
            Self::External { path, title, .. } => (title.as_str(), path.as_str()),
        }
    }

    pub(super) fn cmp_natural(&self, other: &Self) -> std::cmp::Ordering {
        let (left_title, left_path) = self.title_and_path();
        let (right_title, right_path) = other.title_and_path();
        natural_cmp(left_title, right_title).then_with(|| natural_cmp(left_path, right_path))
    }
}

pub(super) fn natural_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    let mut left_rest = left;
    let mut right_rest = right;

    while !left_rest.is_empty() && !right_rest.is_empty() {
        let left_is_digit = left_rest.as_bytes().first().is_some_and(u8::is_ascii_digit);
        let right_is_digit = right_rest
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit);

        if left_is_digit && right_is_digit {
            let left_len = left_rest.bytes().take_while(u8::is_ascii_digit).count();
            let right_len = right_rest.bytes().take_while(u8::is_ascii_digit).count();
            let (left_run, next_left) = left_rest.split_at(left_len);
            let (right_run, next_right) = right_rest.split_at(right_len);

            let left_trimmed = left_run.trim_start_matches('0');
            let right_trimmed = right_run.trim_start_matches('0');
            let ordering = left_trimmed
                .len()
                .cmp(&right_trimmed.len())
                .then_with(|| left_trimmed.cmp(right_trimmed))
                .then_with(|| left_run.len().cmp(&right_run.len()));
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_rest = next_left;
            right_rest = next_right;
        } else {
            let mut left_chars = left_rest.chars();
            let mut right_chars = right_rest.chars();
            let Some(lc) = left_chars.next() else {
                break;
            };
            let Some(rc) = right_chars.next() else {
                break;
            };
            let ordering = lc.to_lowercase().cmp(rc.to_lowercase());
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_rest = left_chars.as_str();
            right_rest = right_chars.as_str();
        }
    }

    left_rest
        .len()
        .cmp(&right_rest.len())
        .then_with(|| left.cmp(right))
}

pub(super) fn is_hidden_vault_path(path: &str) -> bool {
    path.split('/').any(|segment| segment.starts_with('.'))
}

/// Encodes a URI component the way `encodeURIComponent` does.
pub(super) fn encode_uri_component(value: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// Builds the `Obsidian URL` copied by the file explorer for a vault path.
///
/// `.md` is dropped while every other extension stays, as Obsidian does.
pub(super) fn obsidian_open_url(vault_name: &str, path: &str) -> String {
    let file = path.strip_suffix(".md").unwrap_or(path);
    format!(
        "obsidian://open?vault={}&file={}",
        encode_uri_component(vault_name),
        encode_uri_component(file)
    )
}

/// Joins a vault-relative path onto the vault root for a system path copy.
pub(super) fn system_path(root: &std::path::Path, relative: &str) -> String {
    root.join(relative).display().to_string()
}

/// Joins a vault-relative parent folder and one child name.
pub(super) fn join_folder_child(parent: &str, child: &str) -> String {
    let parent = parent.trim_matches('/');
    if parent.is_empty() {
        child.to_owned()
    } else {
        format!("{parent}/{child}")
    }
}

pub(super) fn collect_ancestor_folders(dir_path: &str, out: &mut BTreeSet<String>) {
    let mut prefix = String::new();
    for segment in dir_path
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
    {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(segment);
        out.insert(prefix.clone());
    }
}

pub(super) fn ensure_folder_node<'a>(
    root: &'a mut FolderTreeNode,
    dir_path: &str,
) -> &'a mut FolderTreeNode {
    let mut current = root;
    for segment in dir_path
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
    {
        current = current.subfolders.entry(segment.to_owned()).or_default();
    }
    current
}

#[allow(
    clippy::too_many_arguments,
    reason = "the recursive tree walk carries the shared sort context alongside its node"
)]
pub(super) fn flatten_folder_node(
    node: &FolderTreeNode,
    prefix: &str,
    depth: usize,
    expanded_folders: &HashSet<String>,
    order: FileSortOrder,
    times: &HashMap<String, (u64, u64)>,
    rows: &mut Vec<FileTreeRow>,
) {
    let mut subfolders: Vec<(&String, &FolderTreeNode)> = node.subfolders.iter().collect();
    subfolders.sort_by(|(left, _), (right, _)| natural_cmp(left, right));
    for (name, child) in subfolders {
        let folder_path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let collapsed = !expanded_folders.contains(&folder_path);
        rows.push(FileTreeRow::Directory {
            path: folder_path.clone(),
            name: name.clone(),
            depth,
            collapsed,
        });
        if !collapsed {
            flatten_folder_node(
                child,
                &folder_path,
                depth + 1,
                expanded_folders,
                order,
                times,
                rows,
            );
        }
    }
    let mut files: Vec<&FileTreeLeaf> = node.files.iter().collect();
    sort_file_leaves(&mut files, order, times);
    for leaf in files {
        rows.push(match leaf {
            FileTreeLeaf::Note { path, note, title } => FileTreeRow::Note {
                path: path.clone(),
                note: note.clone(),
                title: title.clone(),
                depth,
            },
            FileTreeLeaf::External {
                path,
                note,
                title,
                kind,
            } => FileTreeRow::External {
                path: path.clone(),
                note: note.clone(),
                title: title.clone(),
                kind: *kind,
                depth,
            },
        });
    }
}

fn sort_file_leaves(
    files: &mut Vec<&FileTreeLeaf>,
    order: FileSortOrder,
    times: &HashMap<String, (u64, u64)>,
) {
    let stamp = |leaf: &FileTreeLeaf| {
        times
            .get(leaf.title_and_path().1)
            .copied()
            .unwrap_or((0, 0))
    };
    let natural = |left: &FileTreeLeaf, right: &FileTreeLeaf| left.cmp_natural(right);
    match order {
        FileSortOrder::NameAsc => files.sort_by(|left, right| {
            natural(left, right).then_with(|| left.title_and_path().1.cmp(right.title_and_path().1))
        }),
        FileSortOrder::NameDesc => files.sort_by(|left, right| natural(right, left)),
        FileSortOrder::ModifiedNewest => files.sort_by(|left, right| {
            stamp(right)
                .0
                .cmp(&stamp(left).0)
                .then_with(|| natural(left, right))
        }),
        FileSortOrder::ModifiedOldest => files.sort_by(|left, right| {
            stamp(left)
                .0
                .cmp(&stamp(right).0)
                .then_with(|| natural(left, right))
        }),
        FileSortOrder::CreatedNewest => files.sort_by(|left, right| {
            stamp(right)
                .1
                .cmp(&stamp(left).1)
                .then_with(|| natural(left, right))
        }),
        FileSortOrder::CreatedOldest => files.sort_by(|left, right| {
            stamp(left)
                .1
                .cmp(&stamp(right).1)
                .then_with(|| natural(left, right))
        }),
    }
}

#[cfg(test)]
pub(super) fn build_file_tree_rows(
    notes: impl IntoIterator<Item = (NotePath, NoteId, String)>,
    externals: impl IntoIterator<Item = (String, NoteId, String, ExternalKind)>,
    created_folders: &BTreeSet<String>,
    expanded_folders: &HashSet<String>,
) -> Vec<FileTreeRow> {
    build_file_tree_rows_sorted(
        notes,
        externals,
        created_folders,
        expanded_folders,
        FileSortOrder::NameAsc,
        &HashMap::new(),
    )
}

pub(super) fn build_file_tree_rows_sorted(
    notes: impl IntoIterator<Item = (NotePath, NoteId, String)>,
    externals: impl IntoIterator<Item = (String, NoteId, String, ExternalKind)>,
    created_folders: &BTreeSet<String>,
    expanded_folders: &HashSet<String>,
    order: FileSortOrder,
    times: &HashMap<String, (u64, u64)>,
) -> Vec<FileTreeRow> {
    let mut root = FolderTreeNode::default();
    for (path, note, title) in notes {
        if is_hidden_vault_path(path.as_str()) {
            continue;
        }
        let parent = path.parent().unwrap_or_default().to_owned();
        ensure_folder_node(&mut root, &parent)
            .files
            .push(FileTreeLeaf::Note { path, note, title });
    }
    for (path, note, title, kind) in externals {
        if is_hidden_vault_path(&path) {
            continue;
        }
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|dir| dir.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        ensure_folder_node(&mut root, &parent)
            .files
            .push(FileTreeLeaf::External {
                path,
                note,
                title,
                kind,
            });
    }
    for folder in created_folders {
        if is_hidden_vault_path(folder) {
            continue;
        }
        let _ = ensure_folder_node(&mut root, folder);
    }
    let mut rows = Vec::new();
    flatten_folder_node(&root, "", 0, expanded_folders, order, times, &mut rows);
    rows
}

pub(super) fn external_kind(path: &std::path::Path) -> Option<ExternalKind> {
    if crate::canvas_view::handles(path) {
        Some(ExternalKind::Canvas)
    } else if crate::bases_view::handles(path) {
        Some(ExternalKind::Bases)
    } else if crate::rich::pdf_view::handles(path) {
        Some(ExternalKind::Pdf)
    } else {
        None
    }
}

/// A bookmark resolved into the action its row click performs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BookmarkTarget {
    File {
        path: String,
        subpath: Option<String>,
    },
    Search {
        query: String,
    },
    Url {
        url: String,
    },
    Folder {
        path: String,
    },
    Graph,
    Invalid(&'static str),
    Unknown,
}

/// A URL that is safe to hand to the system browser: `http` or `https`.
pub(super) fn safe_web_url(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    (trimmed.starts_with("https://") || trimmed.starts_with("http://")).then_some(trimmed)
}

fn bookmark_subpath(subpath: &str) -> Option<String> {
    let trimmed = subpath.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('#') {
        Some(trimmed.to_owned())
    } else {
        Some(format!("#{trimmed}"))
    }
}

/// Resolves a bookmark into its kind-specific action.
pub(super) fn resolve_bookmark_target(bookmark: &painit_core::Bookmark) -> BookmarkTarget {
    match bookmark.kind() {
        "file" => {
            let raw = bookmark
                .path()
                .map(str::trim)
                .unwrap_or_default()
                .trim_start_matches('/');
            let (path, fragment) = match raw.split_once('#') {
                Some((path, fragment)) => (
                    path.trim(),
                    bookmark
                        .subpath()
                        .and_then(bookmark_subpath)
                        .or_else(|| bookmark_subpath(fragment)),
                ),
                None => (raw.trim(), bookmark.subpath().and_then(bookmark_subpath)),
            };
            if path.is_empty() {
                return BookmarkTarget::Invalid("Bookmark path is invalid");
            }
            BookmarkTarget::File {
                path: path.to_owned(),
                subpath: fragment,
            }
        }
        "search" => BookmarkTarget::Search {
            query: bookmark.query().unwrap_or_default().to_owned(),
        },
        "url" => safe_web_url(bookmark.url().unwrap_or_default()).map_or(
            BookmarkTarget::Invalid("Bookmark URL is invalid"),
            |url| BookmarkTarget::Url {
                url: url.to_owned(),
            },
        ),
        "folder" => {
            let path = bookmark
                .path()
                .map(str::trim)
                .unwrap_or_default()
                .trim_matches('/')
                .to_owned();
            if path.is_empty() {
                BookmarkTarget::Invalid("Bookmark folder path is invalid")
            } else {
                BookmarkTarget::Folder { path }
            }
        }
        "graph" => BookmarkTarget::Graph,
        _ => BookmarkTarget::Unknown,
    }
}

/// One-based line a `#Heading` or `#^block` subpath points to.
/// `content` with the task box on one-based `line` flipped, or `None` when the
/// line holds no task.
pub(super) fn with_toggled_task(content: &str, line: usize) -> Option<String> {
    let index = line.checked_sub(1)?;
    let start: usize = content
        .split_inclusive('\n')
        .take(index)
        .map(str::len)
        .sum();
    let text = content.get(start..)?.split_inclusive('\n').next()?;
    let (at, mark) = text.char_indices().find_map(|(at, ch)| {
        if ch != '[' {
            return None;
        }
        let mut chars = text.get(at + 1..)?.chars();
        let mark = chars.next()?;
        if chars.next()? != ']' {
            return None;
        }
        chars
            .next()
            .is_none_or(|ch| matches!(ch, ' ' | '\n'))
            .then_some((at, mark))
    })?;
    let mark_at = start + at + 1;
    let next = if mark == ' ' { "x" } else { " " };
    let mut updated = content.to_owned();
    updated.replace_range(mark_at..mark_at + mark.len_utf8(), next);
    Some(updated)
}

pub(super) fn subpath_line(content: &str, subpath: &str) -> Option<u32> {
    let trimmed = subpath.trim().trim_start_matches('#');
    if trimmed.is_empty() {
        return None;
    }
    let document = painit_core::Document::parse(content, "");
    if let Some(id) = trimmed.strip_prefix('^') {
        let id = id.trim();
        return document
            .block_ids
            .iter()
            .find(|block| block.id == id)
            .map(|block| block.line);
    }
    let heading = trimmed.rsplit('#').next().unwrap_or(trimmed).trim();
    document.find_heading(heading).map(|heading| heading.line)
}

pub(super) fn remap_folder_entry(
    entry: &str,
    from_norm: &str,
    to_norm: &str,
    from_prefix: &str,
    to_prefix: &str,
) -> String {
    if entry == from_norm {
        to_norm.to_owned()
    } else if let Some(rest) = entry.strip_prefix(from_prefix) {
        format!("{to_prefix}{rest}")
    } else {
        entry.to_owned()
    }
}

pub(super) fn remap_folder_note_id(
    note: &NoteId,
    from_prefix: &str,
    to_prefix: &str,
) -> Option<NoteId> {
    let rest = note.as_str().strip_prefix(from_prefix)?;
    NoteId::new(format!("{to_prefix}{rest}")).ok()
}

pub(super) fn remap_note_map<V>(map: &mut HashMap<NoteId, V>, from_prefix: &str, to_prefix: &str) {
    let entries: Vec<(NoteId, V)> = map
        .drain()
        .map(|(note_id, value)| {
            let next_id = remap_folder_note_id(&note_id, from_prefix, to_prefix).unwrap_or(note_id);
            (next_id, value)
        })
        .collect();
    map.extend(entries);
}

/// Resolves an inline folder rename input into a new vault-relative folder path.
pub(super) fn resolve_inline_folder_target(current_path: &str, input: &str) -> Option<String> {
    let current = current_path.trim_matches('/');
    let input = input.trim_matches('/');
    if input.trim().trim_matches('/').is_empty() {
        return None;
    }
    let target = if input.contains('/') {
        input.to_owned()
    } else {
        current.rsplit_once('/').map_or_else(
            || input.to_owned(),
            |(parent, _)| format!("{parent}/{input}"),
        )
    };
    if target == current {
        return None;
    }
    Some(target)
}

/// Returns the focus target that keeps an open overlay keyboard-modal.
pub(super) fn overlay_focus_target(overlay: &Overlay) -> Option<FocusTarget> {
    match overlay {
        Overlay::None => None,
        Overlay::Welcome => Some(FocusTarget::Welcome),
        Overlay::Palette(_) => Some(FocusTarget::Palette),
        Overlay::Settings => Some(FocusTarget::Settings),
        Overlay::Conflict => Some(FocusTarget::Conflict),
        Overlay::ConfirmUnsaved(_) => Some(FocusTarget::ConfirmUnsaved),
        Overlay::Dialog(_) | Overlay::Composer(ComposerPrompt::Pick(_)) => {
            Some(FocusTarget::Dialog)
        }
        Overlay::CreateLink(_)
        | Overlay::FileMenu { .. }
        | Overlay::SidebarMenu { .. }
        | Overlay::EditorMenu { .. }
        | Overlay::PreviewMenu { .. }
        | Overlay::ConfirmDelete(_)
        | Overlay::ConfirmDeleteFolder(_)
        | Overlay::ConfirmReplaceAll(_)
        | Overlay::ConfirmLinkEdit(_)
        | Overlay::Recovery
        | Overlay::Git
        | Overlay::Help
        | Overlay::Diagnostics
        | Overlay::EncryptedFiles
        | Overlay::CopySearchResults
        | Overlay::Composer(ComposerPrompt::ConfirmMerge { .. }) => Some(FocusTarget::Workspace),
        Overlay::Slides => Some(FocusTarget::Slides),
    }
}

/// Formats the status bar's word, character, and reading-time labels.
pub(super) fn status_statistics_labels(
    stats: painit_core::text::TextStatistics,
) -> (String, String, String) {
    let words = match stats.words {
        1 => "1 word".to_owned(),
        count => format!("{count} words"),
    };
    let characters = match stats.characters {
        1 => "1 character".to_owned(),
        count => format!("{count} characters"),
    };
    let reading = match stats.reading_minutes {
        1 => "1 min read".to_owned(),
        count => format!("{count} min read"),
    };
    (words, characters, reading)
}

/// Moves a list selection one row with wrap-around. Without a selection,
/// `Next` lands on the first row and `Previous` on the last.
pub(super) fn step_list_selection(
    current: Option<usize>,
    len: usize,
    step: FileTreeStep,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let next = match (current.filter(|index| *index < len), step) {
        (None, FileTreeStep::Next) => 0,
        (None, FileTreeStep::Previous) => len - 1,
        (Some(index), FileTreeStep::Next) => (index + 1) % len,
        (Some(index), FileTreeStep::Previous) => (index + len - 1) % len,
    };
    Some(next)
}
