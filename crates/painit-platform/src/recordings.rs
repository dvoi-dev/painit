//! Audio recordings on disk that are not in a vault yet.
//!
//! Each recording is a WAV file and an owner file next to it, which says where
//! the recording belongs and is locked for as long as a painit process looks
//! after it. The system drops the lock with the process, so an owner file that
//! can be locked marks a recording that a crash or a forced quit left behind.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::PlatformError;

const OWNER_EXTENSION: &str = "owner";

/// A recording this process looks after.
#[derive(Debug)]
pub(crate) struct RecordingFile {
    wav: PathBuf,
    /// Holds the lock.
    owner: File,
}

impl RecordingFile {
    /// Reserves a new WAV path in `folder` for a recorder to write to.
    pub(crate) fn create(folder: &Path, owner: &str) -> Result<Self, PlatformError> {
        let failed = |error: &std::io::Error| PlatformError::io("prepare audio recording", error);
        create_private_folder(folder).map_err(|error| failed(&error))?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        let wav = folder.join(format!("{stamp}-{}.wav", std::process::id()));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(wav.with_extension(OWNER_EXTENSION))
            .map_err(|error| failed(&error))?;
        // Before the owner is written: a file without one is not touched.
        file.try_lock()
            .map_err(|error| failed(&std::io::Error::from(error)))?;
        file.write_all(owner.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| failed(&error))?;
        Ok(Self { wav, owner: file })
    }

    pub(crate) fn wav(&self) -> &Path {
        &self.wav
    }

    /// The recorded audio with a complete header, or `None` when the recorder
    /// wrote no sound.
    pub(crate) fn read(&self) -> std::io::Result<Option<Vec<u8>>> {
        let mut bytes = match fs::read(&self.wav) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read?,
        };
        Ok(repair_wav(&mut bytes).then_some(bytes))
    }

    /// Deletes the recording. The owner file goes last, so nothing is left
    /// behind that names no owner.
    pub(crate) fn delete(self) {
        let _missing = fs::remove_file(&self.wav);
        let owner = self.wav.with_extension(OWNER_EXTENSION);
        drop(self);
        let _missing = fs::remove_file(owner);
    }
}

impl Drop for RecordingFile {
    fn drop(&mut self) {
        // Closing is not enough: a process that is being started right now
        // still has a copy of the open file, and with it the lock.
        let _unlocked = self.owner.unlock();
    }
}

/// Takes over the recordings in `folder` that no process looks after, oldest
/// first, with their owners.
pub(crate) fn take_lost(folder: &Path) -> Vec<(String, RecordingFile)> {
    let mut owners: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension() == Some(OsStr::new(OWNER_EXTENSION)))
        .collect();
    owners.sort();
    owners.iter().filter_map(|path| take(path)).collect()
}

fn take(path: &Path) -> Option<(String, RecordingFile)> {
    let mut file = OpenOptions::new().read(true).write(true).open(path).ok()?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return None,
        Err(TryLockError::Error(error)) => {
            tracing::warn!(%error, "cannot tell whether a recording is in use");
            return None;
        }
    }
    let mut owner = String::new();
    file.read_to_string(&mut owner).ok()?;
    if owner.is_empty() {
        return None;
    }
    let wav = path.with_extension("wav");
    #[cfg(target_os = "linux")]
    stop_orphan(&wav);
    Some((owner, RecordingFile { wav, owner: file }))
}

fn create_private_folder(folder: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(folder)
}

/// Stops a recorder that outlived its painit process and still writes `wav`.
#[cfg(target_os = "linux")]
fn stop_orphan(wav: &Path) {
    use std::os::unix::ffi::OsStrExt as _;
    use std::time::{Duration, Instant};

    let writes_wav = |process: &Path| {
        fs::read(process.join("cmdline")).is_ok_and(|command| {
            command
                .split(|byte| *byte == 0)
                .any(|argument| argument == wav.as_os_str().as_bytes())
        })
    };
    let recorders = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|process| {
            process
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
                && writes_wav(process)
        });
    for process in recorders {
        let Some(id) = process.file_name() else {
            continue;
        };
        if !crate::audio::interrupt(id) {
            continue;
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while writes_wav(&process) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

/// Completes the sizes in the header of a WAV whose recorder was killed before
/// it could write them. Returns whether there is any sound. Other formats are
/// left alone.
fn repair_wav(bytes: &mut [u8]) -> bool {
    if !(bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE")) {
        return !bytes.is_empty();
    }
    let total = bytes.len();
    let mut at = 12_usize;
    while let Some(header) = bytes.get(at..at.saturating_add(8)) {
        let (kind, size) = header.split_at(4);
        let size = size
            .first_chunk()
            .map_or(0, |size| u32::from_le_bytes(*size));
        let body = at.saturating_add(8);
        let end = body.saturating_add(usize::try_from(size).unwrap_or(usize::MAX));
        if kind == b"data" {
            let left = total.saturating_sub(body);
            if size == 0 || end > total {
                write_size(bytes, at.saturating_add(4), left);
                write_size(bytes, 4, total.saturating_sub(8));
            }
            return left > 0;
        }
        // Chunks are padded to an even length.
        at = end.saturating_add(end % 2);
    }
    false
}

fn write_size(bytes: &mut [u8], at: usize, size: usize) {
    let size = u32::try_from(size).unwrap_or(u32::MAX).to_le_bytes();
    if let Some(slot) = bytes.get_mut(at..at.saturating_add(size.len())) {
        slot.copy_from_slice(&size);
    }
}

#[cfg(test)]
mod tests {
    use super::{RecordingFile, repair_wav, take_lost};

    fn wav(riff: u32, data: u32, samples: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(riff.to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16_u32.to_le_bytes());
        bytes.extend([0; 16]);
        bytes.extend(b"data");
        bytes.extend(data.to_le_bytes());
        bytes.extend(samples);
        bytes
    }

    #[test]
    fn an_unfinished_header_is_completed() {
        let finished = wav(44, 8, &[7; 8]);
        // What recorders leave: nothing yet, a placeholder, or an old size.
        for (riff, data) in [(0, 0), (u32::MAX, u32::MAX), (36, 0), (44, 8), (100, 64)] {
            let mut bytes = wav(riff, data, &[7; 8]);
            assert!(repair_wav(&mut bytes));
            assert_eq!(bytes, finished, "{riff} {data}");
        }
    }

    #[test]
    fn a_finished_file_and_other_formats_stay_as_they_are() {
        let mut tagged = wav(56, 8, &[7; 8]);
        tagged.extend(b"LIST\x04\0\0\0abcd");
        for bytes in [tagged, b"OggS".to_vec(), b"RIFF".to_vec()] {
            let mut repaired = bytes.clone();
            assert!(repair_wav(&mut repaired));
            assert_eq!(repaired, bytes);
        }
        assert!(!repair_wav(&mut []));
        assert!(!repair_wav(&mut wav(36, 0, &[])));
        assert!(!repair_wav(&mut b"RIFF\0\0\0\0WAVEfmt ".to_vec()));
    }

    #[test]
    fn only_a_recording_nobody_looks_after_is_lost() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("recordings");
        assert!(take_lost(&folder).is_empty());
        let file = RecordingFile::create(&folder, "note").unwrap();
        std::fs::write(file.wav(), b"sound").unwrap();
        assert!(take_lost(&folder).is_empty(), "still recording");
        // What the end of the process does.
        drop(file);
        let mut lost = take_lost(&folder);
        assert!(take_lost(&folder).is_empty(), "already taken");
        let (owner, file) = lost.remove(0);
        assert_eq!(owner, "note");
        assert_eq!(file.read().unwrap().as_deref(), Some(b"sound".as_slice()));
        file.delete();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn recordings_are_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt as _;

        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("data/recordings");
        let _file = RecordingFile::create(&folder, "note").unwrap();
        let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_recorder_that_outlived_painit_is_stopped() {
        let folder = tempfile::tempdir().unwrap();
        let file = RecordingFile::create(folder.path(), "note").unwrap();
        std::fs::write(file.wav(), b"sound").unwrap();
        let mut recorder = std::process::Command::new("sh")
            .args(["-c", "trap 'exit 0' INT; while :; do sleep 0.02; done"])
            .arg(file.wav())
            .spawn()
            .unwrap();
        // Its shell has to be running to be found and to set the trap.
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(file);
        assert_eq!(take_lost(folder.path()).len(), 1);
        let status = recorder.try_wait().unwrap();
        if status.is_none() {
            let _killed = recorder.kill();
            let _waited = recorder.wait();
        }
        assert!(status.is_some(), "the recorder has ended");
    }
}
