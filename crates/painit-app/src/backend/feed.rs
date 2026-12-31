//! The change feed that adapts a vault watcher to the UI backend port.

use std::path::PathBuf;
use std::time::Duration;

use painit_core::{NotePath, VaultChangeBatch};
use painit_platform::VaultWatcher;
use painit_platform::plugin_watcher::PluginWatcher;
use painit_ui::backend::{ChangeFeed, PluginChangeFeed};

/// Watcher adapter implementing the UI change-feed port.
pub(super) struct WatcherFeed {
    pub(super) watcher: VaultWatcher,
}

impl std::fmt::Debug for WatcherFeed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WatcherFeed")
            .finish_non_exhaustive()
    }
}

impl ChangeFeed for WatcherFeed {
    fn drain(&self) -> Result<VaultChangeBatch, String> {
        self.watcher
            .drain_changes()
            .map_err(|error| error.to_string())
    }

    fn wait_changed(&self, timeout: Duration) -> Result<VaultChangeBatch, String> {
        self.watcher
            .wait_for_change(timeout)
            .map_err(|error| error.to_string())
    }

    fn reseed_known_notes(&self, notes: &[NotePath]) {
        self.watcher.reseed_known_notes(notes.iter().cloned());
    }
}

/// Watcher adapter implementing the UI plugin change-feed port.
pub(super) struct PluginWatcherFeed {
    pub(super) watcher: PluginWatcher,
}

impl std::fmt::Debug for PluginWatcherFeed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PluginWatcherFeed")
            .finish_non_exhaustive()
    }
}

impl PluginChangeFeed for PluginWatcherFeed {
    fn wait_changed(&self, timeout: Duration) -> Vec<PathBuf> {
        self.watcher.wait_changed(timeout)
    }
}
