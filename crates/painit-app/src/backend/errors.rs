//! Mapping platform and update failures into backend errors.

use std::path::Path;

use painit_core::settings::TrashOption;
use painit_platform::PlatformError;
use painit_ui::backend::BackendError;

/// Converts a platform adapter failure into the UI backend error.
pub(super) fn update_error(error: &painit_platform::UpdateError) -> BackendError {
    BackendError::Update {
        message: error.to_string(),
    }
}

pub(super) fn platform_error(error: PlatformError) -> BackendError {
    match error {
        PlatformError::ProjectDirsUnavailable => BackendError::ProjectDirsUnavailable,
        PlatformError::InvalidVaultRoot { path, reason } => BackendError::InvalidPath {
            message: format!("vault root `{}` is invalid: {reason}", path.display()),
        },
        PlatformError::VaultPathEscape { path } => BackendError::PathEscape { path },
        PlatformError::InvalidVaultPath { path, reason } => BackendError::InvalidPath {
            message: format!("invalid vault path `{}`: {reason}", path.display()),
        },
        PlatformError::Io { context, message } => BackendError::Io { context, message },
        PlatformError::Config { message } => BackendError::Config { message },
        PlatformError::IndexCache { message } => BackendError::Io {
            context: "access index cache",
            message,
        },
        PlatformError::WatcherUnavailable { message } => BackendError::Watcher { message },
        PlatformError::Encryption { message } => BackendError::Encryption { message },
        PlatformError::Keychain { message } => BackendError::Config { message },
        PlatformError::Git { message } => BackendError::Git { message },
        PlatformError::Download { message } => BackendError::Download { message },
        PlatformError::UnsupportedDesktopFeature { feature } => {
            BackendError::Unsupported { feature }
        }
        PlatformError::Backup { message } | PlatformError::VaultExport { message } => {
            BackendError::Archive { message }
        }
    }
}

/// Reads `app.json`'s `trashOption` for a deletion, falling back to the OS
/// trash when the file is missing or unreadable so a broken config never turns
/// a delete into a permanent one.
pub(super) fn delete_trash_option(root: &Path) -> TrashOption {
    match painit_platform::load_app_config(root) {
        Ok(app) => app.trash(),
        Err(error) => {
            tracing::warn!(
                %error,
                vault = %root.display(),
                "vault app settings unreadable; deleting with the system trash"
            );
            TrashOption::default()
        }
    }
}
