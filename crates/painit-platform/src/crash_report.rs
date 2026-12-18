//! Local crash reports written when the app panics.
//!
//! Reports stay on this machine: one plain-text file per panic under
//! `<data_dir>/crash-reports/`, nothing is uploaded. On Unix the directory is
//! created with mode `0o700` and every report with mode `0o600`, because a
//! panic message can mention note paths. Only the newest
//! [`MAX_CRASH_REPORTS`] reports are kept.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::PlatformError;

/// Name of the crash report directory inside the OS data directory.
pub const CRASH_REPORT_DIR: &str = "crash-reports";

/// Number of crash reports kept after writing a new one.
pub const MAX_CRASH_REPORTS: usize = 20;

const REPORT_PREFIX: &str = "crash-";
const REPORT_SUFFIX: &str = ".txt";

/// Facts about one panic, collected by the panic hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashReport {
    /// Application version, for example `0.8.0`.
    pub version: String,
    /// Seconds since the Unix epoch when the panic happened.
    pub unix_seconds: u64,
    /// Process id of the crashed process.
    pub pid: u32,
    /// Name of the panicking thread, if it had one.
    pub thread: Option<String>,
    /// Panic payload rendered as text.
    pub message: String,
    /// `file:line:column` of the panic, if known.
    pub location: Option<String>,
    /// Captured backtrace text.
    pub backtrace: String,
}

impl CrashReport {
    /// Renders the report as the plain text stored on disk.
    #[must_use]
    pub fn render(&self) -> String {
        format!(
            "painit crash report\n\
             version: {}\n\
             os: {} ({})\n\
             time (unix seconds): {}\n\
             pid: {}\n\
             thread: {}\n\
             location: {}\n\
             \n\
             message:\n{}\n\
             \n\
             backtrace:\n{}\n",
            self.version,
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.unix_seconds,
            self.pid,
            self.thread.as_deref().unwrap_or("<unnamed>"),
            self.location.as_deref().unwrap_or("<unknown>"),
            self.message,
            self.backtrace.trim_end(),
        )
    }

    /// File name used for this report, sortable by time.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!(
            "{REPORT_PREFIX}{:020}-{}{REPORT_SUFFIX}",
            self.unix_seconds, self.pid
        )
    }
}

/// Writes `report` into `dir`, creating it if needed, then prunes old reports.
///
/// Returns the path of the new report.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the directory or the report file cannot
/// be created or written. Pruning failures are ignored.
pub fn write_crash_report(dir: &Path, report: &CrashReport) -> Result<PathBuf, PlatformError> {
    create_private_dir(dir)?;
    let path = dir.join(report.file_name());
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| io_error("create crash report", &error))?;
    file.write_all(report.render().as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| io_error("write crash report", &error))?;
    prune_crash_reports(dir, MAX_CRASH_REPORTS);
    Ok(path)
}

/// Lists crash reports in `dir`, oldest first. A missing directory is empty.
#[must_use]
pub fn list_crash_reports(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut reports: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with(REPORT_PREFIX) && name.ends_with(REPORT_SUFFIX)
                })
        })
        .collect();
    reports.sort();
    reports
}

fn prune_crash_reports(dir: &Path, keep: usize) {
    let reports = list_crash_reports(dir);
    let excess = reports.len().saturating_sub(keep);
    for path in reports.into_iter().take(excess) {
        if let Err(error) = fs::remove_file(&path) {
            tracing::debug!(%error, path = %path.display(), "could not prune crash report");
        }
    }
}

fn create_private_dir(dir: &Path) -> Result<(), PlatformError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|error| io_error("create crash report directory", &error))
}

fn io_error(context: &'static str, error: &std::io::Error) -> PlatformError {
    PlatformError::Io {
        context,
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{CrashReport, MAX_CRASH_REPORTS, list_crash_reports, write_crash_report};

    fn report(unix_seconds: u64) -> CrashReport {
        CrashReport {
            version: "0.8.0".to_owned(),
            unix_seconds,
            pid: 42,
            thread: Some("main".to_owned()),
            message: "boom".to_owned(),
            location: Some("src/main.rs:1:1".to_owned()),
            backtrace: "frame 0\n".to_owned(),
        }
    }

    #[test]
    fn render_contains_the_key_facts() {
        let text = report(7).render();
        for needle in [
            "version: 0.8.0",
            "pid: 42",
            "thread: main",
            "src/main.rs:1:1",
            "boom",
            "frame 0",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }
    }

    #[test]
    fn writes_report_into_new_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("crash-reports");
        let path = write_crash_report(&dir, &report(1)).expect("write");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("boom"));
        assert_eq!(list_crash_reports(&dir), vec![path]);
    }

    #[cfg(unix)]
    #[test]
    fn report_files_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("crash-reports");
        let path = write_crash_report(&dir, &report(1)).expect("write");
        let file_mode = std::fs::metadata(&path).expect("meta").permissions().mode();
        let dir_mode = std::fs::metadata(&dir).expect("meta").permissions().mode();
        assert_eq!(file_mode & 0o777, 0o600);
        assert_eq!(dir_mode & 0o777, 0o700);
    }

    #[test]
    fn keeps_only_the_newest_reports() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().to_path_buf();
        std::fs::write(dir.join("unrelated.txt"), "keep").expect("write");
        let total = MAX_CRASH_REPORTS as u64 + 3;
        for seconds in 1..=total {
            write_crash_report(&dir, &report(seconds)).expect("write");
        }
        let reports = list_crash_reports(&dir);
        assert_eq!(reports.len(), MAX_CRASH_REPORTS);
        assert_eq!(
            reports.first().and_then(|path| path.file_name()),
            Some(report(4).file_name().as_ref())
        );
        assert!(dir.join("unrelated.txt").exists());
    }

    #[test]
    fn missing_directory_lists_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            list_crash_reports(&temp.path().join("absent")),
            Vec::<std::path::PathBuf>::new()
        );
    }
}
