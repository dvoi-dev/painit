//! Editor snippets from enabled declarative snippet packs.

use std::collections::BTreeSet;

use painit_core::snippet::Snippet;

use crate::backend::{PluginCatalog, PluginTier, UiBackend};

/// Collects the snippets of enabled declarative snippet packs in plugin id
/// order, keeping the first definition of a repeated trigger.
pub(super) fn collect(backend: &dyn UiBackend, catalog: &PluginCatalog) -> Vec<Snippet> {
    let mut packs: Vec<_> = catalog
        .plugins
        .iter()
        .filter(|plugin| {
            plugin.enabled
                && plugin.tier == PluginTier::Declarative
                && plugin.kind.as_deref() == Some("snippets")
        })
        .collect();
    packs.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    let mut seen = BTreeSet::new();
    let mut snippets = Vec::new();
    for plugin in packs {
        let Ok(pack) = backend.snippets_for(&plugin.id) else {
            continue;
        };
        for snippet in pack {
            if seen.insert(snippet.trigger.clone()) {
                snippets.push(Snippet {
                    trigger: snippet.trigger,
                    body: snippet.body,
                    description: snippet.description,
                });
            }
        }
    }
    snippets
}
