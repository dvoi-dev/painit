//! Desktop binary entrypoint and composition root for `painit`.

#[cfg(unix)]
use std::collections::VecDeque;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
#[cfg(unix)]
use std::sync::Mutex;

use anyhow::Context as _;
use painit_core::PlatformPaths as _;
#[cfg(unix)]
use painit_ui::StartupRequest;
use painit_ui::backend::UiBackend;
use tracing_subscriber::EnvFilter;

mod backend;
mod cli;

use backend::{DesktopBackend, global_plugin_root};
use cli::{args, target, uri, write_stdout};

fn main() -> ExitCode {
    init_tracing();
    install_crash_reporter();

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(?error, "painit exited with an error");
            ExitCode::FAILURE
        }
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "startup resolution reads top to bottom: flags, target, handover, launch"
)]
fn run() -> anyhow::Result<()> {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let raw_args = match cli::capture::rewrite(&raw_args).map_err(anyhow::Error::msg)? {
        cli::capture::CaptureArgs::NotCapture => raw_args,
        cli::capture::CaptureArgs::Done => return Ok(()),
        cli::capture::CaptureArgs::Launch(args) => args,
    };
    if let Some(result) = cli::agent::run_subcommand(&raw_args) {
        return result;
    }
    if let Some(result) = cli::vault_archive::run_subcommand(&raw_args) {
        return result;
    }
    if let Some(result) = cli::plugin::run_subcommand(&raw_args) {
        return result;
    }
    // A restarted instance waits for the process it replaces to release the
    // single-instance socket before it can take over.
    painit_platform::wait_for_restart_parent();
    let options = args::parse(raw_args).map_err(anyhow::Error::msg)?;
    if options.help {
        write_stdout(&args::usage())?;
        return Ok(());
    }
    if options.version {
        write_stdout(&format!("{}\n", args::version()))?;
        return Ok(());
    }

    let mut request = options.request();
    if let Some(path) = options.vault.as_deref() {
        let resolved = target::resolve(path).map_err(anyhow::Error::msg)?;
        request.vault = Some(resolved.vault().to_path_buf());
        if let Some(note) = resolved.note() {
            request.note = Some(note.to_owned());
        }
    }
    if request.vault.is_none()
        && let Some(raw) = options.uri.as_deref()
        && let Ok(parsed) = uri::parse(raw)
        && let Some(name) = parsed.vault()
    {
        request.vault = target::vault_named(name);
    }
    if request.vault.is_none()
        && let Some(path) = std::env::var_os("PAINIT_VAULT").map(PathBuf::from)
    {
        let resolved = target::resolve(&path).map_err(anyhow::Error::msg)?;
        request.vault = Some(resolved.vault().to_path_buf());
        if let Some(note) = resolved.note() {
            request.note = Some(note.to_owned());
        }
    }
    // A bare `painit` reopens the last vault. The chooser still appears on a
    // first run or after the remembered folder was removed.
    if request.vault.is_none()
        && let Ok(paths) = painit_platform::PlatformPaths::detect()
        && let Ok(config_dir) = paths.config_dir()
        && let Some(last) = painit_platform::open_default_vault(&config_dir)
    {
        request.vault = Some(last);
    }

    #[cfg(unix)]
    let forward = forward_target(&options, &request);
    #[cfg(unix)]
    let forwarded = if let Some(forward) = forward.as_deref()
        && options.single_instance()
    {
        matches!(
            cli::instance::forward(forward, request.vault.as_deref())
                .map_err(anyhow::Error::msg)?,
            cli::instance::Forward::Handled
        )
    } else {
        false
    };
    #[cfg(unix)]
    if forwarded {
        return Ok(());
    }
    #[cfg(not(unix))]
    let forwarded = false;
    if options.uri.is_some() && request.vault.is_none() && !forwarded {
        anyhow::bail!("no vault is open for this URI; pass its folder, or set PAINIT_VAULT");
    }

    // A URI is applied locally only after no running window took it, so a
    // `new` note is written once, here or there.
    if let Some(raw) = options.uri.as_deref()
        && let Some(vault) = request.vault.clone()
    {
        let name = vault_name(&vault);
        if let Some(uri_request) = uri::apply(&vault, &name, raw).map_err(anyhow::Error::msg)? {
            request.note = uri_request.note.or(request.note);
            request.search = uri_request.search.or(request.search);
            request.daily = uri_request.daily || request.daily;
            request.edit = uri_request.edit;
        }
    }

    let metadata = painit_core::AppMetadata::current();
    let dev_plugins = resolve_dev_plugins(&options.dev_plugins)?;
    let (config_dir, backend) = build_backend(dev_plugins)?;

    #[cfg(unix)]
    let (requests, vault_listener, agent_queue, wakeup): (
        Option<painit_ui::startup::RequestQueue>,
        Option<painit_ui::startup::VaultListener>,
        Option<painit_ui::agent::AgentQueue>,
        Option<painit_ui::wakeup::WakeupReceiver>,
    ) = if options.single_instance() {
        let queue: painit_ui::startup::RequestQueue = Arc::new(Mutex::new(VecDeque::new()));
        let agents = painit_ui::agent::queue();
        let (wakeup, wakeup_receiver) = painit_ui::wakeup::channel();
        let supervisor = Arc::new(cli::instance::InstanceSupervisor::new(
            Arc::clone(&queue),
            Arc::clone(&agents),
            wakeup,
        ));
        if let Some(vault) = request.vault.as_deref() {
            supervisor.set_vault(vault)?;
        }
        let listener: painit_ui::startup::VaultListener = {
            let supervisor = Arc::clone(&supervisor);
            Arc::new(move |vault: &std::path::Path| {
                if let Err(error) = supervisor.set_vault(vault) {
                    tracing::warn!(
                        %error,
                        vault = %vault.display(),
                        "could not bind the single-instance listener"
                    );
                }
            })
        };
        (
            Some(queue),
            Some(listener),
            Some(agents),
            Some(wakeup_receiver),
        )
    } else {
        (None, None, None, None)
    };
    #[cfg(not(unix))]
    let (requests, vault_listener, agent_queue, wakeup): (
        Option<painit_ui::startup::RequestQueue>,
        Option<painit_ui::startup::VaultListener>,
        Option<painit_ui::agent::AgentQueue>,
        Option<painit_ui::wakeup::WakeupReceiver>,
    ) = (None, None, None, None);

    tracing::info!(
        app = metadata.name(),
        version = metadata.version(),
        config_dir = %config_dir.display(),
        vault = ?request.vault.as_ref().map(|path| path.display().to_string()),
        note = ?request.note,
        "starting painit"
    );

    // The startup request opens the vault itself, so the window must not open
    // it a second time through `AppOptions::initial_vault`.
    let app_options = painit_ui::AppOptions {
        initial_vault: None,
        vault_listener,
        agent_queue,
        wakeup,
    };
    painit_ui::launch_app_with_startup(metadata, backend, app_options, request, requests)
        .context("failed to launch the desktop interface")?;
    Ok(())
}

/// The URI a second launch hands over, if this run asks the window to do
/// anything at all.
#[cfg(unix)]
fn forward_target(options: &args::Args, request: &StartupRequest) -> Option<String> {
    if let Some(raw) = options.uri.as_deref() {
        return Some(raw.to_owned());
    }
    let vault = request.vault.as_ref().map(|path| vault_name(path));
    if let Some(note) = request.note.as_deref() {
        return Some(vault.as_deref().map_or_else(
            || format!("painit://open?file={}", uri::encode_component(note)),
            |name| uri::open_url(name, note),
        ));
    }
    if let Some(query) = request.search.as_deref() {
        return Some(format!(
            "painit://search?vault={}&query={}",
            uri::encode_component(vault.as_deref().unwrap_or_default()),
            uri::encode_component(query)
        ));
    }
    if request.daily {
        return Some(format!(
            "painit://open?vault={}&action=daily",
            uri::encode_component(vault.as_deref().unwrap_or_default())
        ));
    }
    request.vault.as_ref().map(|_| "activate".to_owned())
}

fn vault_name(vault: &std::path::Path) -> String {
    vault
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

fn resolve_dev_plugins(paths: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {
    paths
        .iter()
        .map(|path| {
            let resolved = std::fs::canonicalize(path).with_context(|| {
                format!("--dev-plugin folder `{}` does not exist", path.display())
            })?;
            if !resolved.is_dir() {
                anyhow::bail!("--dev-plugin `{}` is not a folder", path.display());
            }
            Ok(resolved)
        })
        .collect()
}

fn build_backend(dev_plugins: Vec<PathBuf>) -> anyhow::Result<(PathBuf, Arc<dyn UiBackend>)> {
    let platform_paths = painit_platform::PlatformPaths::detect()
        .context("failed to resolve OS-standard application directories")?;
    let plugin_host = painit_plugin_host::PluginHost::new()
        .context("failed to initialize the WebAssembly plugin runtime")?;
    let config_dir = platform_paths
        .config_dir()
        .context("failed to resolve the configuration directory")?;
    let index_cache = match painit_platform::IndexCacheStore::from_platform_paths(&platform_paths) {
        Ok(store) => Some(store),
        Err(error) => {
            tracing::warn!(%error, "persistent index cache disabled; cache directory unavailable");
            None
        }
    };
    let data_dir = platform_paths.data_dir();
    let global_plugins = plugin_root(platform_paths, &config_dir);
    let mut desktop = DesktopBackend::new(plugin_host, global_plugins)
        .with_config_dir(config_dir.clone())
        .with_dev_plugins(dev_plugins);
    match data_dir {
        Ok(data_dir) => desktop = desktop.with_data_dir(data_dir),
        Err(error) => tracing::warn!(%error, "plugin permissions unavailable"),
    }
    if let Some(store) = index_cache {
        desktop = desktop.with_index_cache(store);
    }
    Ok((config_dir, Arc::new(desktop)))
}

/// Resolves the user-global plugin directory.
fn plugin_root(
    platform_paths: painit_platform::PlatformPaths,
    config_dir: &std::path::Path,
) -> PathBuf {
    if let Some(override_path) = std::env::var_os("PAINIT_PLUGIN_DIR") {
        return PathBuf::from(override_path);
    }
    platform_paths
        .plugins_dir()
        .unwrap_or_else(|_| global_plugin_root(config_dir))
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    if let Err(error) = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init()
    {
        tracing::debug!(%error, "tracing subscriber was already initialized");
    }
}

/// Chains a panic hook that writes a local crash report before the default
/// hook prints the panic. Reports go to `<data_dir>/crash-reports/`.
fn install_crash_reporter() {
    let Ok(data_dir) = painit_platform::PlatformPaths::detect()
        .map_err(|error| error.to_string())
        .and_then(|paths| paths.data_dir().map_err(|error| error.to_string()))
    else {
        tracing::debug!("no data directory; crash reports are disabled");
        return;
    };
    let dir = data_dir.join(painit_platform::CRASH_REPORT_DIR);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = painit_platform::CrashReport {
            version: env!("PAINIT_VERSION").to_owned(),
            unix_seconds: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
            pid: std::process::id(),
            thread: std::thread::current().name().map(str::to_owned),
            message: panic_message(info.payload()),
            location: info.location().map(ToString::to_string),
            backtrace: std::backtrace::Backtrace::force_capture().to_string(),
        };
        match painit_platform::write_crash_report(&dir, &report) {
            Ok(path) => {
                let _ = writeln!(std::io::stderr(), "painit crash report: {}", path.display());
            }
            Err(error) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "painit could not write a crash report: {error}"
                );
            }
        }
        previous(info);
    }));
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "<non-string panic payload>".to_owned())
}
