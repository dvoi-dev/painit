//! Desktop binary entrypoint and composition root for `dvoix`.

use std::process::ExitCode;

use anyhow::Context as _;
use dvoix_core::PlatformPaths as _;
use tracing_subscriber::EnvFilter;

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

    tracing::info!(
        app = metadata.name(),
        version = metadata.version(),
        config_dir = %config_dir.display(),
        plugin_engine = ?plugin_host.engine(),
        "starting dvoix"
    );

    dvoix_ui::launch_app(metadata).context("failed to launch the desktop interface")?;

    Ok(())
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    if let Err(error) = tracing_subscriber::fmt().with_env_filter(filter).try_init() {
        tracing::debug!(%error, "tracing subscriber was already initialized");
    }
}
