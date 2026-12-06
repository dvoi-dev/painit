//! Desktop binary entrypoint and composition root for `dvoix`.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use dvoix_core::PlatformPaths as _;
use dvoix_ui::backend::UiBackend;
use tracing_subscriber::EnvFilter;

mod backend;

use backend::{DesktopBackend, global_plugin_root};

fn main() -> ExitCode {
    init_tracing();

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(?error, "dvoix exited with an error");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let metadata = dvoix_core::AppMetadata::current();
    let platform_paths = dvoix_platform::PlatformPaths::detect()
        .context("failed to resolve OS-standard application directories")?;
    let plugin_host = dvoix_plugin_host::PluginHost::new()
        .context("failed to initialize the WebAssembly plugin runtime")?;
    let config_dir = platform_paths
        .config_dir()
        .context("failed to resolve the configuration directory")?;
    let global_plugins = plugin_root(platform_paths, &config_dir);
    let initial_vault = initial_vault_from_environment();
    let desktop = Arc::new(DesktopBackend::new(plugin_host, global_plugins));
    let backend_handle: Arc<dyn UiBackend> = desktop.clone();
    let backend = backend_handle;

    tracing::info!(
        app = metadata.name(),
        version = metadata.version(),
        config_dir = %config_dir.display(),
        vault = ?initial_vault.as_ref().map(|path| path.display().to_string()),
        "starting dvoix"
    );

    spawn_epoch_ticker(desktop);

    let options = dvoix_ui::AppOptions { initial_vault };
    dvoix_ui::launch_app(metadata, backend, options)
        .context("failed to launch the desktop interface")?;

    Ok(())
}

/// Resolves the user-global plugin directory.
fn plugin_root(
    platform_paths: dvoix_platform::PlatformPaths,
    config_dir: &std::path::Path,
) -> PathBuf {
    if let Some(override_path) = std::env::var_os("DVOIX_PLUGIN_DIR") {
        return PathBuf::from(override_path);
    }
    platform_paths
        .plugins_dir()
        .unwrap_or_else(|_| global_plugin_root(config_dir))
}

/// Resolves an optional vault supplied on the command line or in `DVOIX_VAULT`.
fn initial_vault_from_environment() -> Option<PathBuf> {
    let argument = std::env::args_os().nth(1).map(PathBuf::from);
    argument.or_else(|| std::env::var_os("DVOIX_VAULT").map(PathBuf::from))
}

/// Periodically advances the Wasm epoch for capability-sandboxed plugins.
fn spawn_epoch_ticker(backend: Arc<DesktopBackend>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(DURATION);
            backend.increment_epoch();
        }
    });
}

/// Epoch tick interval for interrupting long-running plugins.
const DURATION: Duration = Duration::from_millis(100);

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    if let Err(error) = tracing_subscriber::fmt().with_env_filter(filter).try_init() {
        tracing::debug!(%error, "tracing subscriber was already initialized");
    }
}
