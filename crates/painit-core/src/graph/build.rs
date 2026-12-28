//! Builds graph nodes and edges from the vault index.
//!
//! The global graph shows every note, attachment, tag, and unresolved link its
//! filters allow; the local graph shows the current note and the neighbors the
//! Depth and direction options reach. Nodes carry a [`NodeKind`] and a degree
//! so the UI can size and classify them, and edges are pairs of indexes into
//! [`Graph::nodes`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::index::VaultIndex;
use crate::note::{NoteContent, strip_markdown_extension};
use crate::search::{NoteQuery, SearchDocument, SearchableNote};

use crate::graph::layout::{Forces, Layout};
use crate::graph::settings::{GraphColor, GraphConfig};

/// What a graph node stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// A Markdown note.
    Note,
    /// A non-note file such as an image or a canvas.
    Attachment,
    /// A link target no note resolves to.
    Unresolved,
    /// A tag, shown as `#tag`.
    Tag,
    /// A folder, shown by its vault-relative path.
    Folder,
}

/// One graph node.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Vault path, `folder:<path>` (or `folder:/` for the vault root),
    /// `unresolved:<lower>`, or `tag:<lower>` for the non-file kinds.
    pub id: String,
    /// What the node reads on screen.
    pub label: String,
    /// What the node stands for.
    pub kind: NodeKind,
    /// How many edges touch it.
    pub degree: usize,
    /// The first `colorGroups` entry that matched, if any.
    pub color: Option<GraphColor>,
}

/// Nodes and edges ready for layout, in painting order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Graph {
    /// The graph's nodes.
    pub nodes: Vec<Node>,
    /// Directed edges, as `(from, to)` indexes into [`Graph::nodes`].
    pub edges: Vec<(usize, usize)>,
    /// Undirected adjacency, one list per node.
    pub neighbors: Vec<Vec<usize>>,
}

impl Graph {
    /// Returns whether the graph has no nodes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns how many nodes the graph has.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns a layout seeded with this graph's nodes and edges.
    #[must_use]
    pub fn layout(&self, forces: Forces) -> Layout {
        Layout::new(self.nodes.len(), self.edges.clone(), forces)
    }

    /// Returns the node at `index`.
    #[must_use]
    pub fn node(&self, index: usize) -> Option<&Node> {
        self.nodes.get(index)
    }
}

/// The local graph's own options, kept in the leaf rather than in
/// `graph.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalOptions {
    /// How many hops out from the center the walk goes.
    pub jumps: u32,
    /// Whether the walk follows links into a node.
    pub backlinks: bool,
    /// Whether the walk follows links out of a node.
    pub forelinks: bool,
    /// Whether edges between two nodes neither reached through the other are
    /// drawn too.
    pub interlinks: bool,
}

impl Default for LocalOptions {
    fn default() -> Self {
        Self {
            jumps: 1,
            backlinks: true,
            forelinks: true,
            interlinks: false,
        }
    }
}

/// Builds the graph for `config`, centered on `local` when it is set.
///
/// `local` is a vault path; a local graph always holds its center, even when
/// the filters would omit it from the global graph, because otherwise the walk
/// would start outside the node list and the graph would come back empty.
/// A note as the graph builder sees it: its resolved and unresolved links,
/// tags, and the text a graph query matches.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceNote {
    /// Vault-relative path.
    pub path: String,
    /// Display label (basename without `.md`).
    pub label: String,
    /// Resolved link targets, as vault paths.
    pub links: Vec<String>,
    /// Link targets that resolve to no note.
    pub unresolved: Vec<String>,
    /// Tags declared by the note.
    pub tags: Vec<String>,
    /// The note as search sees it, for graph queries.
    pub search: Arc<SearchableNote>,
    /// File creation time in Unix milliseconds, when the caller supplied it.
    pub created_ms: Option<u64>,
}

/// An immutable snapshot of the vault data the graph builder needs.
///
/// Capturing it once lets the UI rebuild the graph for a changed `graph.json`
/// without borrowing the live [`VaultIndex`] or the GPUI view that owns it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphSource {
    /// Every indexed note, in index order.
    pub notes: Vec<SourceNote>,
    /// Every registered attachment path.
    pub attachments: Vec<String>,
    /// Creation time of each attachment in Unix milliseconds, aligned with
    /// [`Self::attachments`].
    pub attachment_times: Vec<Option<u64>>,
}

impl GraphSource {
    /// Drops every file `excluded` names, and the links to it.
    pub fn exclude(&mut self, excluded: impl Fn(&str) -> bool) {
        let mut kept_attachments = Vec::new();
        let mut kept_times = Vec::new();
        for (index, path) in self.attachments.iter().enumerate() {
            if excluded(path) {
                continue;
            }
            kept_attachments.push(path.clone());
            kept_times.push(self.attachment_times.get(index).copied().flatten());
        }
        self.attachments = kept_attachments;
        self.attachment_times = kept_times;
        self.notes.retain(|note| !excluded(&note.path));
        for note in &mut self.notes {
            note.links.retain(|path| !excluded(path));
        }
    }

    /// Records creation times from `lookup` for every note and attachment.
    pub fn set_created_times(&mut self, mut lookup: impl FnMut(&str) -> Option<u64>) {
        for note in &mut self.notes {
            note.created_ms = lookup(&note.path);
        }
        self.attachment_times = self.attachments.iter().map(|path| lookup(path)).collect();
    }

    /// Captures the graph-relevant parts of `index`.
    #[must_use]
    pub fn capture(index: &VaultIndex) -> Self {
        let mut notes = Vec::with_capacity(index.len());
        for note in index.notes() {
            let path = note.path().as_str().to_owned();
            let mut links = Vec::new();
            let mut unresolved = Vec::new();
            for link in note.links() {
                if let Some(resolved) = index.resolve_link_from(&link.target, note.path()) {
                    links.push(resolved.path().to_owned());
                } else {
                    let target = link.target.trim();
                    if !target.is_empty() && !unresolved.iter().any(|seen| seen == target) {
                        unresolved.push(target.to_owned());
                    }
                }
            }
            if let Ok(extra) = index.unresolved_links(note.id()) {
                for link in extra {
                    let target = link.target.trim();
                    if !target.is_empty() && !unresolved.iter().any(|seen| seen == target) {
                        unresolved.push(target.to_owned());
                    }
                }
            }
            let tags: Vec<String> = note.tags().iter().cloned().collect();
            let body = note.content().map_or("", NoteContent::as_str);
            let search = Arc::new(SearchableNote::new(SearchDocument::for_note(note, body)));
            let label = label_of(&path);
            notes.push(SourceNote {
                path,
                label,
                links,
                unresolved,
                tags,
                search,
                created_ms: None,
            });
        }
        let attachments: Vec<String> = index.attachments().map(str::to_owned).collect();
        Self {
            notes,
            attachment_times: vec![None; attachments.len()],
            attachments,
        }
    }
}

/// A graph query in the search syntax. A lone `#tag` means `tag:#tag`.
/// `None` for an empty query.
fn graph_query(query: &str) -> Option<NoteQuery> {
    let query = query.trim();
    if query.is_empty() {
        None
    } else if query.starts_with('#') && !query.contains(char::is_whitespace) {
        Some(NoteQuery::new(&format!("tag:{query}")))
    } else {
        Some(NoteQuery::new(query))
    }
}

/// Builds the graph directly from a live index.
#[must_use]
pub fn build(
    index: &VaultIndex,
    config: &GraphConfig,
    local: Option<&str>,
    local_options: LocalOptions,
) -> Graph {
    build_source(&GraphSource::capture(index), config, local, local_options)
}

/// Builds the graph from a captured source snapshot.
#[allow(
    clippy::too_many_lines,
    reason = "one declarative pass over the snapshot keeps the filter interaction visible"
)]
#[must_use]
pub fn build_source(
    source: &GraphSource,
    config: &GraphConfig,
    local: Option<&str>,
    local_options: LocalOptions,
) -> Graph {
    let search = config.search.as_deref().and_then(graph_query);
    let groups: Vec<(NoteQuery, GraphColor)> = config
        .color_groups
        .iter()
        .filter_map(|group| Some((graph_query(&group.query)?, group.color)))
        .collect();

    let mut nodes = Vec::new();
    let mut lookup: HashMap<String, usize> = HashMap::new();

    for note in &source.notes {
        if search
            .as_ref()
            .is_some_and(|query| !query.matches(&note.search))
        {
            continue;
        }
        let color = groups
            .iter()
            .find(|(query, _)| query.matches(&note.search))
            .map(|(_, color)| *color);
        add_node(
            &mut nodes,
            &mut lookup,
            note.path.clone(),
            note.label.clone(),
            NodeKind::Note,
            color,
        );
    }

    if config.show_attachments() {
        for path in &source.attachments {
            add_node(
                &mut nodes,
                &mut lookup,
                path.clone(),
                label_of(path),
                NodeKind::Attachment,
                None,
            );
        }
    }

    if let Some(center) = local {
        let kind = if is_markdown(center) {
            NodeKind::Note
        } else {
            NodeKind::Attachment
        };
        add_node(
            &mut nodes,
            &mut lookup,
            center.to_owned(),
            label_of(center),
            kind,
            None,
        );
    }

    let mut edge_set: HashSet<(usize, usize)> = HashSet::new();
    for note in &source.notes {
        let Some(&from) = lookup.get(&note.path) else {
            continue;
        };
        for target in &note.links {
            let target_is_markdown = is_markdown(target);
            let is_center = local == Some(target.as_str());
            // An edge into the center is drawn whatever the filters say about
            // its kind, for the same reason the node is.
            if !target_is_markdown && !config.show_attachments() && !is_center {
                continue;
            }
            let to = match lookup.get(target) {
                Some(&index) => index,
                None if target_is_markdown => continue, // filtered out
                None => add_node(
                    &mut nodes,
                    &mut lookup,
                    target.clone(),
                    label_of(target),
                    NodeKind::Attachment,
                    None,
                ),
            };
            if from != to {
                edge_set.insert((from, to));
            }
        }
        if !config.hide_unresolved() {
            for target in &note.unresolved {
                add_unresolved(&mut nodes, &mut lookup, &mut edge_set, from, target);
            }
        }
        if config.show_tags() {
            for tag in &note.tags {
                let id = format!("tag:{}", tag.trim_start_matches('#').to_lowercase());
                let label = format!("#{}", tag.trim_start_matches('#'));
                let to = add_node(&mut nodes, &mut lookup, id, label, NodeKind::Tag, None);
                if from != to {
                    edge_set.insert((from, to));
                }
            }
        }
    }

    if config.show_folders() {
        add_folder_hierarchy(&mut nodes, &mut lookup, &mut edge_set);
    }

    let mut edges: Vec<(usize, usize)> = edge_set.into_iter().collect();
    edges.sort_unstable();

    if let Some(center) = local {
        let Some(&center_index) = lookup.get(center) else {
            return Graph::default();
        };
        let (keep, edges) = local_subgraph(&edges, center_index, local_options);
        return finish(nodes, edges, Some(&keep), OrphanPolicy::Show);
    }
    let orphans = if config.show_orphans() {
        OrphanPolicy::Show
    } else {
        OrphanPolicy::Hide
    };
    finish(nodes, edges, None, orphans)
}

/// Adds an unresolved link node and its edge, when the target is not empty.
fn add_unresolved(
    nodes: &mut Vec<Node>,
    lookup: &mut HashMap<String, usize>,
    edges: &mut HashSet<(usize, usize)>,
    from: usize,
    target: &str,
) {
    let target = target.trim();
    if target.is_empty() {
        return;
    }
    let to = add_node(
        nodes,
        lookup,
        format!("unresolved:{}", target.to_lowercase()),
        target.to_owned(),
        NodeKind::Unresolved,
        None,
    );
    if from != to {
        edges.insert((from, to));
    }
}

/// Adds a folder node for every folder that holds a file in the graph, links
/// each folder to its parent folder, and links each file to its direct folder.
///
/// This follows Obsidian's folders2graph plugin: the vault root is a node, the
/// folders form a tree, and notes and attachments hang under the folder they
/// live in. The tree keeps a large vault's clusters apart in the layout.
fn add_folder_hierarchy(
    nodes: &mut Vec<Node>,
    lookup: &mut HashMap<String, usize>,
    edges: &mut HashSet<(usize, usize)>,
) {
    let files: Vec<(String, usize)> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| matches!(node.kind, NodeKind::Note | NodeKind::Attachment))
        .map(|(index, node)| (node.id.clone(), index))
        .collect();
    if files.is_empty() {
        return;
    }
    let root = add_folder(nodes, lookup, "");
    for (path, file) in files {
        let folder = folder_of(&path).unwrap_or("");
        let direct = add_folder(nodes, lookup, folder);
        let mut current = folder;
        let mut child = direct;
        while let Some(parent) = parent_folder(current) {
            let parent_index = add_folder(nodes, lookup, parent);
            if parent_index != child {
                edges.insert((parent_index, child));
            }
            current = parent;
            child = parent_index;
        }
        if root != child {
            edges.insert((root, child));
        }
        if direct != file {
            edges.insert((direct, file));
        }
    }
}

/// Adds the folder node for `folder`, or returns the existing one. The empty
/// path is the vault root.
fn add_folder(nodes: &mut Vec<Node>, lookup: &mut HashMap<String, usize>, folder: &str) -> usize {
    let (id, label) = if folder.is_empty() {
        ("folder:/".to_owned(), "/".to_owned())
    } else {
        (format!("folder:{folder}"), format!("/{folder}"))
    };
    add_node(nodes, lookup, id, label, NodeKind::Folder, None)
}

/// Adds one node unless its id is already present.
fn add_node(
    nodes: &mut Vec<Node>,
    lookup: &mut HashMap<String, usize>,
    id: String,
    label: String,
    kind: NodeKind,
    color: Option<GraphColor>,
) -> usize {
    if let Some(&index) = lookup.get(&id) {
        return index;
    }
    let index = nodes.len();
    lookup.insert(id.clone(), index);
    nodes.push(Node {
        id,
        label,
        kind,
        degree: 0,
        color,
    });
    index
}

/// Returns the node label a file path reads as: its basename without `.md`.
fn label_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    strip_markdown_extension(name).to_owned()
}

/// Returns whether `path` names a Markdown note.
fn is_markdown(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("md"))
}

/// Returns the vault-relative folder `path` lives in, or `None` at the root.
fn folder_of(path: &str) -> Option<&str> {
    path.rsplit_once('/')
        .map(|(folder, _)| folder)
        .filter(|folder| !folder.is_empty())
}

/// Returns the folder that contains `folder`, or `None` for a top-level folder.
fn parent_folder(folder: &str) -> Option<&str> {
    folder
        .rsplit_once('/')
        .map(|(parent, _)| parent)
        .filter(|parent| !parent.is_empty())
}

/// Returns the local graph's kept nodes and edges around `center`.
///
/// Nodes come from a breadth-first walk out to `options.jumps` hops, which
/// leaves a node along a link out of it only with Outgoing links on and along
/// a link into it only with Incoming links on; each node keeps the depth it
/// was first reached at.
///
/// Edges follow the same rule: with Neighbor
/// links on, every edge between two kept nodes; with it off, only an edge
/// between a node at depth `d` and one at depth `d + 1`, an edge the walk
/// itself could have crossed. That hides links between two neighbors of the
/// center while keeping every edge that joins one hop to the next.
fn local_subgraph(
    edges: &[(usize, usize)],
    center: usize,
    options: LocalOptions,
) -> (HashSet<usize>, Vec<(usize, usize)>) {
    let mut outgoing: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut incoming: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(from, to) in edges {
        outgoing.entry(from).or_default().push(to);
        incoming.entry(to).or_default().push(from);
    }
    let max_jumps = usize::try_from(options.jumps).unwrap_or(usize::MAX);
    let mut depth: HashMap<usize, usize> = HashMap::new();
    let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
    depth.insert(center, 0);
    queue.push_back((center, 0));
    while let Some((node, node_depth)) = queue.pop_front() {
        if node_depth >= max_jumps {
            continue;
        }
        let forward = options
            .forelinks
            .then(|| outgoing.get(&node))
            .flatten()
            .into_iter()
            .flatten();
        let backward = options
            .backlinks
            .then(|| incoming.get(&node))
            .flatten()
            .into_iter()
            .flatten();
        for &other in forward.chain(backward) {
            if let std::collections::hash_map::Entry::Vacant(slot) = depth.entry(other) {
                slot.insert(node_depth + 1);
                queue.push_back((other, node_depth + 1));
            }
        }
    }
    let kept: Vec<(usize, usize)> = edges
        .iter()
        .copied()
        .filter(|&(from, to)| {
            let (Some(&from_depth), Some(&to_depth)) = (depth.get(&from), depth.get(&to)) else {
                return false;
            };
            options.interlinks || from_depth.abs_diff(to_depth) == 1
        })
        .collect();
    (depth.into_keys().collect(), kept)
}

/// What [`finish`] does with nodes that have no edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrphanPolicy {
    /// Keep them, as a fresh vault's `showOrphans` does.
    Show,
    /// Drop them.
    Hide,
}

/// Drops nodes outside `keep` and, under [`OrphanPolicy::Hide`], nodes without
/// edges; then renumbers edges, counts degrees, and builds adjacency.
fn finish(
    nodes: Vec<Node>,
    edges: Vec<(usize, usize)>,
    keep: Option<&HashSet<usize>>,
    orphans: OrphanPolicy,
) -> Graph {
    let mut degree = vec![0usize; nodes.len()];
    for &(from, to) in &edges {
        if let Some(value) = degree.get_mut(from) {
            *value = value.saturating_add(1);
        }
        if let Some(value) = degree.get_mut(to) {
            *value = value.saturating_add(1);
        }
    }

    let mut remap: Vec<Option<usize>> = vec![None; nodes.len()];
    let mut out_nodes = Vec::new();
    for (index, mut node) in nodes.into_iter().enumerate() {
        let kept = keep.is_none_or(|kept| kept.contains(&index));
        let orphan = degree.get(index).copied().unwrap_or(0) == 0;
        if !kept || (orphan && orphans == OrphanPolicy::Hide) {
            continue;
        }
        node.degree = degree.get(index).copied().unwrap_or(0);
        if let Some(slot) = remap.get_mut(index) {
            *slot = Some(out_nodes.len());
        }
        out_nodes.push(node);
    }

    let mut out_edges = Vec::new();
    let mut neighbors = vec![Vec::new(); out_nodes.len()];
    for (from, to) in edges {
        let (Some(from), Some(to)) = (
            remap.get(from).copied().flatten(),
            remap.get(to).copied().flatten(),
        ) else {
            continue;
        };
        out_edges.push((from, to));
        if let Some(list) = neighbors.get_mut(from) {
            list.push(to);
        }
        if let Some(list) = neighbors.get_mut(to) {
            list.push(from);
        }
    }
    for (index, node) in out_nodes.iter_mut().enumerate() {
        node.degree = neighbors.get(index).map_or(0, Vec::len);
    }
    Graph {
        nodes: out_nodes,
        edges: out_edges,
        neighbors,
    }
}

/// Returns the index of `id` in `nodes`, if present.
#[must_use]
pub fn node_index(graph: &Graph, id: &str) -> Option<usize> {
    graph.nodes.iter().position(|node| node.id == id)
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index the fixed node lists they just asserted on"
)]
mod tests {
    use super::{Graph, LocalOptions, build, is_markdown, label_of, local_subgraph, node_index};
    use crate::graph::layout::Forces;
    use crate::graph::settings::{GraphColor, GraphConfig, parse};
    use crate::index::VaultIndex;
    use crate::markdown::Document;
    use crate::note::{Note, NotePath};

    const NOTES: &[(&str, &str)] = &[
        (
            "Alpha.md",
            "# Alpha\n\n[[Beta]], [[Leaf]], and [[Missing]].\n\n#shared\n",
        ),
        (
            "Beta.md",
            "# Beta\n\n[[Alpha]] and [[pic.png]].\n\n#shared\n",
        ),
        ("Leaf.md", "# Leaf\n\nNo outgoing links.\n"),
        ("Orphan.md", "# Orphan\n\nNo links here.\n"),
        ("Sub/Gamma.md", "# Gamma\n\n## Details\n\n[[Alpha]]\n"),
    ];

    fn vault() -> VaultIndex {
        let mut index = VaultIndex::new();
        for &(path, source) in NOTES {
            let path = NotePath::parse(path).expect("a valid fixture path");
            let document = Document::parse(source, path.file_stem());
            let note = Note::from_source(path, source);
            index
                .upsert_note(&note, &document)
                .expect("an indexed note");
        }
        assert!(index.insert_attachment("pic.png"));
        index
    }

    fn node_labels(graph: &Graph) -> Vec<&str> {
        graph.nodes.iter().map(|node| node.label.as_str()).collect()
    }

    #[test]
    fn the_filter_understands_the_search_syntax() {
        let index = vault();
        let shown = |query: &str| {
            let config = GraphConfig {
                search: Some(query.to_owned()),
                ..GraphConfig::default()
            };
            let graph = build(&index, &config, None, LocalOptions::default());
            graph
                .nodes
                .iter()
                .filter(|node| node.kind == super::NodeKind::Note)
                .map(|node| node.label.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(shown("path:Sub"), ["Gamma"]);
        assert_eq!(shown("orphan OR leaf -shared"), ["Leaf", "Orphan"]);
        assert_eq!(shown("tag:#shared -file:beta"), ["Alpha"]);
        assert_eq!(shown("#shared"), ["Alpha", "Beta"]);
        assert_eq!(shown("\"no outgoing\""), ["Leaf"]);
    }

    #[test]
    fn excluded_files_and_links_to_them_are_left_out() {
        let mut source = super::GraphSource::capture(&vault());
        source.exclude(|path| path == "Alpha.md" || path == "pic.png");
        let graph = super::build_source(
            &source,
            &GraphConfig::default(),
            None,
            LocalOptions::default(),
        );
        let labels = node_labels(&graph);
        assert!(!labels.contains(&"Alpha") && !labels.contains(&"pic.png"));
        assert!(labels.contains(&"Beta") && labels.contains(&"Gamma"));
        assert_eq!(graph.edges.len(), 0);
    }

    #[test]
    fn the_global_graph_has_notes_links_and_unresolved_targets() {
        let index = vault();
        let graph = build(
            &index,
            &GraphConfig::default(),
            None,
            LocalOptions::default(),
        );
        let labels = node_labels(&graph);
        assert!(labels.contains(&"Alpha"));
        assert!(labels.contains(&"Beta"));
        assert!(labels.contains(&"Gamma"));
        assert!(labels.contains(&"Orphan"));
        assert!(labels.contains(&"Missing"));
        assert!(!labels.contains(&"pic.png"), "attachments are off");

        let alpha = node_index(&graph, "Alpha.md").expect("Alpha is present");
        let beta = node_index(&graph, "Beta.md").expect("Beta is present");
        let missing = node_index(&graph, "unresolved:missing").expect("the unresolved link");
        assert!(graph.edges.contains(&(alpha, beta)));
        assert!(graph.edges.contains(&(beta, alpha)));
        assert!(graph.edges.contains(&(alpha, missing)));
        assert_eq!(graph.nodes[beta].degree, 2);
        assert_eq!(graph.nodes[alpha].degree, 5);
    }

    #[test]
    fn tags_and_attachments_are_filters() {
        let index = vault();
        let config = parse(r#"{"showTags":true,"showAttachments":true,"hideUnresolved":true}"#)
            .expect("valid graph.json");
        let graph = build(&index, &config, None, LocalOptions::default());
        let labels = node_labels(&graph);
        assert!(labels.contains(&"#shared"));
        assert!(labels.contains(&"pic.png"));
        assert!(!labels.contains(&"Missing"));
        let beta = node_index(&graph, "Beta.md").expect("Beta");
        let picture = node_index(&graph, "pic.png").expect("the attachment");
        assert!(graph.edges.contains(&(beta, picture)));
        let alpha = node_index(&graph, "Alpha.md").expect("Alpha");
        let tag = node_index(&graph, "tag:shared").expect("the tag");
        assert!(graph.edges.contains(&(alpha, tag)));
    }

    #[test]
    fn folders_form_a_tree_and_connect_the_notes_inside_them() {
        let mut index = vault();
        for (path, source) in [
            ("Sub/Delta.md", "# Delta\n\nNo links.\n"),
            ("Sub/Deep/Epsilon.md", "# Epsilon\n\nNo links.\n"),
        ] {
            let path = NotePath::parse(path).expect("a valid fixture path");
            let document = Document::parse(source, path.file_stem());
            let note = Note::from_source(path, source);
            index
                .upsert_note(&note, &document)
                .expect("an indexed note");
        }

        let off = build(
            &index,
            &GraphConfig::default(),
            None,
            LocalOptions::default(),
        );
        assert!(node_index(&off, "folder:/").is_none());
        assert!(node_index(&off, "folder:Sub").is_none());

        let config =
            parse(r#"{"showFolders":true,"hideUnresolved":true}"#).expect("valid graph.json");
        let graph = build(&index, &config, None, LocalOptions::default());
        let root = node_index(&graph, "folder:/").expect("the root folder node");
        let sub = node_index(&graph, "folder:Sub").expect("the Sub folder node");
        let deep = node_index(&graph, "folder:Sub/Deep").expect("the Sub/Deep folder node");
        let gamma = node_index(&graph, "Sub/Gamma.md").expect("Gamma");
        let delta = node_index(&graph, "Sub/Delta.md").expect("Delta");
        let epsilon = node_index(&graph, "Sub/Deep/Epsilon.md").expect("Epsilon");
        let alpha = node_index(&graph, "Alpha.md").expect("Alpha");
        assert_eq!(graph.nodes[root].kind, super::NodeKind::Folder);
        assert_eq!(graph.nodes[root].label, "/");
        assert_eq!(graph.nodes[sub].label, "/Sub");
        assert_eq!(graph.nodes[deep].label, "/Sub/Deep");
        assert!(graph.edges.contains(&(root, sub)));
        assert!(graph.edges.contains(&(sub, deep)));
        assert!(graph.edges.contains(&(sub, gamma)));
        assert!(graph.edges.contains(&(sub, delta)));
        assert!(graph.edges.contains(&(deep, epsilon)));
        assert!(graph.edges.contains(&(root, alpha)));
        assert!(node_index(&graph, "folder:").is_none());
    }

    #[test]
    fn attachments_hang_under_their_folder() {
        let mut index = vault();
        assert!(index.insert_attachment("Sub/pic2.png"));
        let config = parse(r#"{"showFolders":true,"showAttachments":true,"hideUnresolved":true}"#)
            .expect("valid graph.json");
        let graph = build(&index, &config, None, LocalOptions::default());
        let sub = node_index(&graph, "folder:Sub").expect("Sub");
        let nested = node_index(&graph, "Sub/pic2.png").expect("the nested attachment");
        assert!(graph.edges.contains(&(sub, nested)));
        let root = node_index(&graph, "folder:/").expect("root");
        let top = node_index(&graph, "pic.png").expect("the root attachment");
        assert!(graph.edges.contains(&(root, top)));
    }

    #[test]
    #[allow(
        clippy::cast_precision_loss,
        reason = "the test's node counts are far below f32's exact integer range"
    )]
    fn folder_hierarchy_clusters_notes_by_folder() {
        let mut index = VaultIndex::new();
        for folder in ["One", "Two", "Three"] {
            for number in 0..10 {
                let next = (number + 1) % 10;
                let source = format!("# Note{number}\n\n[[{folder}/Note{next}]]\n");
                let path = NotePath::parse(&format!("{folder}/Note{number}.md"))
                    .expect("a valid fixture path");
                let document = Document::parse(&source, path.file_stem());
                let note = Note::from_source(path, source.as_str());
                index
                    .upsert_note(&note, &document)
                    .expect("an indexed note");
            }
        }
        let config =
            parse(r#"{"showFolders":true,"hideUnresolved":true}"#).expect("valid graph.json");
        let graph = build(&index, &config, None, LocalOptions::default());
        let forces = Forces {
            link_distance: 30.0,
            ..Forces::default()
        };
        let mut layout = graph.layout(forces);
        for _ in 0..600 {
            layout.step();
        }
        let folder_of = |id: &str| id.rsplit_once('/').map(|(folder, _)| folder.to_owned());
        let mut same = (0.0f32, 0usize);
        let mut different = (0.0f32, 0usize);
        for (a, node_a) in graph.nodes.iter().enumerate() {
            if node_a.kind != super::NodeKind::Note {
                continue;
            }
            for (b, node_b) in graph.nodes.iter().enumerate().skip(a + 1) {
                if node_b.kind != super::NodeKind::Note {
                    continue;
                }
                let (Some(first), Some(second)) = (layout.bodies.get(a), layout.bodies.get(b))
                else {
                    continue;
                };
                let distance = (first.x - second.x).hypot(first.y - second.y);
                if folder_of(&node_a.id) == folder_of(&node_b.id) {
                    same.0 += distance;
                    same.1 += 1;
                } else {
                    different.0 += distance;
                    different.1 += 1;
                }
            }
        }
        let same_average = same.0 / same.1 as f32;
        let different_average = different.0 / different.1 as f32;
        assert!(
            same_average < different_average,
            "same {same_average} different {different_average}"
        );
    }

    #[test]
    fn orphans_are_dropped_when_the_filter_says_so() {
        let index = vault();
        let config = parse(r#"{"showOrphans":false}"#).expect("valid graph.json");
        let graph = build(&index, &config, None, LocalOptions::default());
        assert!(!node_labels(&graph).contains(&"Orphan"));
        assert!(node_labels(&graph).contains(&"Alpha"));
    }

    #[test]
    fn the_search_filter_narrows_the_note_set() {
        let index = vault();
        let config = parse(r#"{"search":"Gamma"}"#).expect("valid graph.json");
        let graph = build(&index, &config, None, LocalOptions::default());
        let labels = node_labels(&graph);
        assert_eq!(labels, ["Gamma"]);
        assert!(graph.edges.is_empty(), "the only edge leaves the set");
    }

    #[test]
    fn color_groups_color_the_first_matching_note() {
        let index = vault();
        let config = parse(
            r##"{"colorGroups":[{"query":"#shared","color":{"a":0.5,"rgb":15132390}},{"query":"Beta","color":{"rgb":1}}]}"##,
        )
        .expect("valid graph.json");
        let graph = build(&index, &config, None, LocalOptions::default());
        let first = Some(GraphColor {
            a: 0.5,
            rgb: 15_132_390,
        });
        let alpha = node_index(&graph, "Alpha.md").expect("Alpha");
        assert_eq!(graph.nodes[alpha].color, first);
        let beta = node_index(&graph, "Beta.md").expect("Beta");
        assert_eq!(
            graph.nodes[beta].color, first,
            "the first group whose query matches wins"
        );
    }

    #[test]
    fn a_local_graph_reaches_one_hop_by_default() {
        let index = vault();
        let config =
            parse(r#"{"showAttachments":true,"hideUnresolved":true}"#).expect("valid graph.json");
        let graph = build(&index, &config, Some("Alpha.md"), LocalOptions::default());
        let labels = node_labels(&graph);
        assert!(labels.contains(&"Alpha"));
        assert!(labels.contains(&"Beta"));
        assert!(labels.contains(&"Gamma"), "a backlink is one hop");
        assert!(
            !labels.contains(&"pic.png"),
            "reached through Beta is two hops"
        );
        assert!(!labels.contains(&"Orphan"));
        assert_eq!(node_index(&graph, "Alpha.md"), Some(0));
    }

    #[test]
    fn local_direction_toggles_choose_the_walk() {
        let index = vault();
        let config = parse(r#"{"hideUnresolved":true}"#).expect("valid graph.json");
        let mut options = LocalOptions {
            forelinks: false,
            ..LocalOptions::default()
        };
        let graph = build(&index, &config, Some("Alpha.md"), options);
        let labels = node_labels(&graph);
        assert!(labels.contains(&"Gamma"), "Gamma links into Alpha");
        assert!(labels.contains(&"Beta"), "Beta also links into Alpha");
        assert!(!labels.contains(&"Leaf"), "Alpha links out to Leaf");

        options.forelinks = true;
        options.backlinks = false;
        let graph = build(&index, &config, Some("Alpha.md"), options);
        let next = node_labels(&graph);
        assert!(next.contains(&"Leaf"), "Alpha links out to Leaf");
        assert!(!next.contains(&"Gamma"), "nothing links to Gamma");
    }

    #[test]
    fn a_two_hop_walk_reaches_the_second_ring() {
        let index = vault();
        let config =
            parse(r#"{"showAttachments":true,"hideUnresolved":true}"#).expect("valid graph.json");
        let options = LocalOptions {
            jumps: 2,
            ..LocalOptions::default()
        };
        let graph = build(&index, &config, Some("Alpha.md"), options);
        assert!(node_labels(&graph).contains(&"pic.png"));
    }

    #[test]
    fn interlinks_keep_edges_between_the_same_hop() {
        // 1 and 2 are both one hop from the center and linked to each other.
        let edges = vec![(0, 1), (0, 2), (1, 2)];
        let options = LocalOptions {
            jumps: 1,
            backlinks: true,
            forelinks: true,
            interlinks: false,
        };
        let (_, kept) = local_subgraph(&edges, 0, options);
        assert_eq!(kept, [(0, 1), (0, 2)]);
        let options = LocalOptions {
            interlinks: true,
            ..options
        };
        let (_, kept) = local_subgraph(&edges, 0, options);
        assert_eq!(kept, [(0, 1), (0, 2), (1, 2)]);
    }

    #[test]
    fn labels_and_markdown_detection() {
        assert_eq!(label_of("Sub/Gamma.md"), "Gamma");
        assert_eq!(label_of("Sub/Gamma.MD"), "Gamma");
        assert_eq!(label_of("Sub/Gamma.Md"), "Gamma");
        assert_eq!(label_of("Sub/Gamma.md.md"), "Gamma.md");
        assert_eq!(label_of("pic.png"), "pic.png");
        assert!(is_markdown("A.MD"));
        assert!(!is_markdown("pic.png"));
    }
}
