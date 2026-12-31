//! Command line, URI, path resolution, and one-window handover.
#![allow(
    unreachable_pub,
    clippy::redundant_pub_crate,
    reason = "the CLI modules are private to the painit binary"
)]

pub(crate) mod agent;
pub(crate) mod args;
pub(crate) mod capture;
#[cfg(unix)]
pub(crate) mod instance;
pub(crate) mod mcp;
pub(crate) mod plugin;
pub(crate) mod plugin_scaffold;
pub(crate) mod target;
pub(crate) mod uri;
pub(crate) mod vault_archive;

use std::io::Write as _;

/// Writes `text` to standard output and flushes it.
pub(crate) fn write_stdout(text: &str) -> anyhow::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()?;
    Ok(())
}
