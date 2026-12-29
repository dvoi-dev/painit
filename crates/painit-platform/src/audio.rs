//! Audio playback and recording through the desktop's audio tools.
//!
//! Linux desktops differ in which command-line audio tool they ship. Playback
//! tries the common players in turn and keeps the first one that starts;
//! recording does the same with the common capture tools. No codec or device
//! library is linked into painit, so a missing tool is reported instead of
//! breaking the build.
//!
//! The host owns at most one playback process and one recording process. The
//! UI polls [`AudioHost::playback`] for the current position and calls
//! [`AudioHost::play`] and [`AudioHost::stop_playback`] to control it.
//!
//! A recording stays on disk until [`AudioHost::forget_recording`], so one that
//! a crash or a forced quit cut off can be picked up by the next start.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::PlatformError;
use crate::recordings::{RecordingFile, take_lost};

/// A finished recording, which is still on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioRecording {
    /// The file that keeps the recording until it is forgotten.
    pub path: PathBuf,
    /// The WAV data.
    pub bytes: Vec<u8>,
}

/// Where one audio file currently plays, and how far along it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPlaybackStatus {
    /// Absolute path of the playing file.
    pub path: PathBuf,
    /// Time since playback started, capped at the file's duration when known.
    pub elapsed: Duration,
    /// Length of the file when the container header states it.
    pub duration: Option<Duration>,
}

#[derive(Debug)]
struct PlayerProcess {
    child: Child,
    path: PathBuf,
    started: Instant,
    duration: Option<Duration>,
}

#[derive(Debug)]
struct RecorderProcess {
    child: Child,
    file: RecordingFile,
}

#[derive(Debug, Default)]
struct AudioState {
    player: Option<PlayerProcess>,
    recorder: Option<RecorderProcess>,
    /// Finished recordings the caller has not saved yet.
    finished: Vec<RecordingFile>,
}

/// One desktop audio host shared by the UI backend.
#[derive(Debug)]
pub struct AudioHost {
    recordings: PathBuf,
    state: Mutex<AudioState>,
}

impl AudioHost {
    /// Creates a host with no process running, which keeps recordings in the
    /// folder `recordings` until they are saved.
    #[must_use]
    pub fn new(recordings: PathBuf) -> Self {
        Self {
            recordings,
            state: Mutex::default(),
        }
    }

    /// Starts playing `path`, stopping any earlier playback first.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::UnsupportedDesktopFeature`] when no audio
    /// player is installed, or an I/O error when a player cannot start.
    pub fn play(&self, path: &Path) -> Result<(), PlatformError> {
        {
            let mut state = lock_state(&self.state);
            stop_player(&mut state);
        }
        let duration = audio_duration(path);
        let child = spawn_player(path).ok_or(PlatformError::UnsupportedDesktopFeature {
            feature: "audio playback",
        })?;
        let mut state = lock_state(&self.state);
        state.player = Some(PlayerProcess {
            child,
            path: path.to_path_buf(),
            started: Instant::now(),
            duration,
        });
        drop(state);
        Ok(())
    }

    /// Stops the current playback, if any.
    pub fn stop_playback(&self) {
        let mut state = lock_state(&self.state);
        stop_player(&mut state);
    }

    /// Returns the playing file and elapsed position, or `None` when stopped.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the player process cannot be polled or exits
    /// with a non-zero status.
    pub fn playback(&self) -> Result<Option<AudioPlaybackStatus>, PlatformError> {
        let mut state = lock_state(&self.state);
        let Some(player) = state.player.as_mut() else {
            return Ok(None);
        };
        let result = match player.child.try_wait() {
            Ok(Some(status)) => {
                state.player = None;
                playback_exit(status)
            }
            Ok(None) => {
                let elapsed = player.duration.map_or_else(
                    || player.started.elapsed(),
                    |total| player.started.elapsed().min(total),
                );
                Ok(Some(AudioPlaybackStatus {
                    path: player.path.clone(),
                    elapsed,
                    duration: player.duration,
                }))
            }
            Err(error) => Err(PlatformError::io("poll audio player", &error)),
        };
        drop(state);
        result
    }

    /// Starts recording. `owner` says where the recording belongs, and comes
    /// back from [`Self::lost_recordings`] if this process does not finish it.
    ///
    /// Call this from a thread that lives as long as the process: on Linux the
    /// recorder is stopped when the thread that started it ends.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::UnsupportedDesktopFeature`] when no recording
    /// tool is installed, or an I/O error when the tool cannot start.
    pub fn start_recording(&self, owner: &str) -> Result<(), PlatformError> {
        let mut state = lock_state(&self.state);
        if state.recorder.is_some() {
            return Err(PlatformError::Io {
                context: "start audio recording",
                message: "a recording is already in progress".to_owned(),
            });
        }
        let file = RecordingFile::create(&self.recordings, owner)?;
        let Some(child) = spawn_recorder(file.wav()) else {
            file.delete();
            return Err(PlatformError::UnsupportedDesktopFeature {
                feature: "audio recording",
            });
        };
        state.recorder = Some(RecorderProcess { child, file });
        drop(state);
        Ok(())
    }

    /// Returns whether a recording process is still running, clearing a
    /// recorder that exited on its own so another recording can start. What it
    /// recorded is then one of the [`Self::lost_recordings`].
    pub fn is_recording(&self) -> bool {
        let mut state = lock_state(&self.state);
        let Some(recorder) = state.recorder.as_mut() else {
            return false;
        };
        match recorder.child.try_wait() {
            Ok(None) => return true,
            Ok(Some(_)) => {}
            Err(_) => {
                let _killed = recorder.child.kill();
                let _waited = recorder.child.wait();
            }
        }
        state.recorder = None;
        drop(state);
        false
    }

    /// Stops the recording and returns it. It stays on disk until
    /// [`Self::forget_recording`].
    ///
    /// # Errors
    ///
    /// Returns an error when no recording is in progress, the recorder cannot
    /// be stopped, or the recording file cannot be read.
    pub fn stop_recording(&self) -> Result<AudioRecording, PlatformError> {
        let mut state = lock_state(&self.state);
        let recorder = state.recorder.take();
        drop(state);
        let Some(mut recorder) = recorder else {
            return Err(PlatformError::Io {
                context: "stop audio recording",
                message: "no recording is in progress".to_owned(),
            });
        };
        stop_recorder(&mut recorder.child);
        let file = recorder.file;
        let Some(bytes) = file
            .read()
            .map_err(|error| PlatformError::io("read audio recording", &error))?
        else {
            file.delete();
            return Err(PlatformError::Io {
                context: "read audio recording",
                message: "the recorder wrote no audio".to_owned(),
            });
        };
        Ok(self.keep(file, bytes))
    }

    /// Takes over the recordings that a crash, a forced quit or a recorder
    /// that ended on its own left behind, with their owners. Each is returned
    /// once per process; one that is not forgotten is found again by the next.
    pub fn lost_recordings(&self) -> Vec<(String, AudioRecording)> {
        take_lost(&self.recordings)
            .into_iter()
            .filter_map(|(owner, file)| match file.read() {
                Ok(Some(bytes)) => Some((owner, self.keep(file, bytes))),
                Ok(None) => {
                    file.delete();
                    None
                }
                Err(error) => {
                    tracing::warn!(%error, "a lost recording cannot be read");
                    None
                }
            })
            .collect()
    }

    /// Deletes the recording at `path`, which was saved or discarded.
    pub fn forget_recording(&self, path: &Path) {
        let mut state = lock_state(&self.state);
        let at = state.finished.iter().position(|file| file.wav() == path);
        let file = at.map(|at| state.finished.swap_remove(at));
        drop(state);
        if let Some(file) = file {
            file.delete();
        }
    }

    fn keep(&self, file: RecordingFile, bytes: Vec<u8>) -> AudioRecording {
        let path = file.wav().to_path_buf();
        lock_state(&self.state).finished.push(file);
        AudioRecording { path, bytes }
    }
}

impl Drop for AudioHost {
    fn drop(&mut self) {
        let mut state = lock_state(&self.state);
        stop_player(&mut state);
        if let Some(mut recorder) = state.recorder.take() {
            // The file stays for the next start.
            stop_recorder(&mut recorder.child);
        }
    }
}

fn lock_state(state: &Mutex<AudioState>) -> std::sync::MutexGuard<'_, AudioState> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn stop_player(state: &mut AudioState) {
    if let Some(mut player) = state.player.take() {
        let _killed = player.child.kill();
        let _waited = player.child.wait();
    }
}

fn stop_recorder(child: &mut Child) {
    #[cfg(unix)]
    {
        // SIGINT lets capture tools finish the WAV header; SIGKILL would leave
        // a truncated stream.
        if interrupt(child.id().to_string().as_ref()) {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
    let _killed = child.kill();
    let _waited = child.wait();
}

/// Sends SIGINT to the process `id` and returns whether that worked.
#[cfg(unix)]
pub(crate) fn interrupt(id: &std::ffi::OsStr) -> bool {
    quiet(Command::new("kill").arg("-INT").arg(id))
        .status()
        .is_ok_and(|status| status.success())
}

fn quiet(command: &mut Command) -> &mut Command {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

fn spawn_player(path: &Path) -> Option<Child> {
    for mut command in player_commands(path) {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(child) = command.spawn() {
            return Some(child);
        }
    }
    None
}

fn playback_exit(
    status: std::process::ExitStatus,
) -> Result<Option<AudioPlaybackStatus>, PlatformError> {
    if status.success() {
        Ok(None)
    } else {
        Err(PlatformError::Io {
            context: "audio playback",
            message: format!("the audio player exited with {status}"),
        })
    }
}

fn player_commands(path: &Path) -> Vec<Command> {
    let target = path.as_os_str();
    let mut commands = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let mut afplay = Command::new("afplay");
        afplay.arg(target);
        commands.push(afplay);
    }
    // Players that decode the common container formats come first so a file
    // the first PulseAudio/PipeWire tool cannot decode still plays.
    let mut ffplay = Command::new("ffplay");
    ffplay
        .args(["-nodisp", "-autoexit", "-loglevel", "quiet"])
        .arg(target);
    commands.push(ffplay);
    let mut mpv = Command::new("mpv");
    mpv.args(["--no-video", "--really-quiet", "--no-terminal"])
        .arg(target);
    commands.push(mpv);
    let mut mpg123 = Command::new("mpg123");
    mpg123.args(["-q"]).arg(target);
    commands.push(mpg123);
    let mut pw_play = Command::new("pw-play");
    pw_play.arg(target);
    commands.push(pw_play);
    let mut paplay = Command::new("paplay");
    paplay.arg(target);
    commands.push(paplay);
    let mut aplay = Command::new("aplay");
    aplay.args(["-q"]).arg(target);
    commands.push(aplay);
    commands
}

fn spawn_recorder(path: &Path) -> Option<Child> {
    let guarded = cfg!(target_os = "linux")
        && quiet(&mut ends_with_painit(&Command::new("true")))
            .status()
            .is_ok_and(|status| status.success());
    recorder_commands(path).into_iter().find_map(|mut command| {
        if guarded {
            // The wrapper always starts, so it cannot tell a missing tool.
            if !is_installed(command.get_program()) {
                return None;
            }
            command = ends_with_painit(&command);
        }
        quiet(&mut command).spawn().ok()
    })
}

/// `command` run so that the system stops it when painit ends in any way: a
/// crash must not leave the microphone on. The recorders finish their file on
/// SIGTERM as they do on SIGINT.
fn ends_with_painit(command: &Command) -> Command {
    let mut wrapped = Command::new("setpriv");
    wrapped
        .args(["--pdeathsig", "TERM"])
        .arg(command.get_program())
        .args(command.get_args());
    wrapped
}

fn is_installed(program: &std::ffi::OsStr) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|folder| folder.join(program).is_file())
    })
}

fn recorder_commands(path: &Path) -> Vec<Command> {
    let target = path.as_os_str();
    let mut commands = Vec::new();
    let mut parec = Command::new("parec");
    parec
        .args([
            "--file-format=wav",
            "--rate=44100",
            "--channels=1",
            "--format=s16le",
        ])
        .arg(target);
    commands.push(parec);
    let mut pw_record = Command::new("pw-record");
    pw_record
        .args(["--format=s16", "--rate=44100", "--channels=1"])
        .arg(target);
    commands.push(pw_record);
    let mut arecord = Command::new("arecord");
    arecord
        .args(["-q", "-f", "S16_LE", "-r", "44100", "-c", "1", "-t", "wav"])
        .arg(target);
    commands.push(arecord);
    let mut ffmpeg_pulse = Command::new("ffmpeg");
    ffmpeg_pulse
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "pulse",
            "-i",
            "default",
            "-ac",
            "1",
            "-ar",
            "44100",
        ])
        .arg(target);
    commands.push(ffmpeg_pulse);
    let mut ffmpeg_alsa = Command::new("ffmpeg");
    ffmpeg_alsa
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "alsa",
            "-i",
            "default",
            "-ac",
            "1",
            "-ar",
            "44100",
        ])
        .arg(target);
    commands.push(ffmpeg_alsa);
    commands
}

/// Returns the duration stated by an audio file's container header.
///
/// Supports WAV, FLAC, Ogg Vorbis/Opus, and a constant-bitrate estimate for
/// MP3. Returns `None` for other formats or a damaged header.
#[must_use]
pub fn audio_duration(path: &Path) -> Option<Duration> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut head = vec![0_u8; usize::try_from(len.min(65_536)).ok()?];
    file.read_exact(&mut head).ok()?;
    if head.starts_with(b"RIFF") {
        return wav_duration(&mut file, len);
    }
    if head.starts_with(b"fLaC") {
        return flac_duration(&head);
    }
    if let Some(duration) = ogg_duration(&mut file, len, &head) {
        return Some(duration);
    }
    mp3_duration(&head, len)
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([*slice.first()?, *slice.get(1)?]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([
        *slice.first()?,
        *slice.get(1)?,
        *slice.get(2)?,
        *slice.get(3)?,
    ]))
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Option<u64> {
    let low = u64::from(read_u32_le(bytes, offset)?);
    let high = u64::from(read_u32_le(bytes, offset.checked_add(4)?)?);
    Some(low | (high << 32))
}

fn seconds_with_samples(samples: u64, rate: u32) -> Option<Duration> {
    if rate == 0 || samples == 0 {
        return None;
    }
    let rate = u64::from(rate);
    let secs = samples / rate;
    let rem = samples % rate;
    let nanos = rem.checked_mul(1_000_000_000)?.checked_div(rate)?;
    Some(Duration::new(secs, u32::try_from(nanos).ok()?))
}

fn wav_duration(file: &mut File, len: u64) -> Option<Duration> {
    let mut byte_rate = None;
    let mut data_size = None;
    let mut offset = 12_u64;
    let mut header = [0_u8; 8];
    while offset.checked_add(8)? <= len {
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.read_exact(&mut header).ok()?;
        let size = u64::from(read_u32_le(&header, 4)?);
        let kind = header.get(..4)?;
        if kind == b"fmt " {
            if size < 16 {
                return None;
            }
            let mut fmt = [0_u8; 16];
            file.read_exact(&mut fmt).ok()?;
            byte_rate = read_u32_le(&fmt, 8);
        } else if kind == b"data" {
            data_size = Some(size);
        }
        if byte_rate.is_some() && data_size.is_some() {
            break;
        }
        offset = offset.checked_add(8)?.checked_add(size)?;
        if size % 2 == 1 {
            offset = offset.checked_add(1)?;
        }
    }
    let byte_rate = byte_rate?;
    let data_size = data_size?;
    if byte_rate == 0 || data_size == 0 {
        return None;
    }
    let byte_rate = u64::from(byte_rate);
    let secs = data_size / byte_rate;
    let rem = data_size % byte_rate;
    let nanos = rem.checked_mul(1_000_000_000)?.checked_div(byte_rate)?;
    Some(Duration::new(secs, u32::try_from(nanos).ok()?))
}

fn flac_duration(bytes: &[u8]) -> Option<Duration> {
    let mut offset = 4_usize;
    for _ in 0..32 {
        let header = bytes.get(offset..offset.checked_add(4)?)?;
        let last = header.first()? & 0x80 != 0;
        let kind = header.first()? & 0x7F;
        let length = (usize::from(*header.get(1)?) << 16)
            | (usize::from(*header.get(2)?) << 8)
            | usize::from(*header.get(3)?);
        let payload =
            bytes.get(offset.checked_add(4)?..offset.checked_add(4)?.checked_add(length)?)?;
        if kind == 0 {
            let bits = payload.get(10..18)?;
            let rate = (u32::from(*bits.first()?) << 12)
                | (u32::from(*bits.get(1)?) << 4)
                | (u32::from(*bits.get(2)?) >> 4);
            let samples = (u64::from(*bits.get(3)? & 0x0F) << 32)
                | (u64::from(*bits.get(4)?) << 24)
                | (u64::from(*bits.get(5)?) << 16)
                | (u64::from(*bits.get(6)?) << 8)
                | u64::from(*bits.get(7)?);
            return seconds_with_samples(samples, rate);
        }
        if last {
            break;
        }
        offset = offset.checked_add(4)?.checked_add(length)?;
    }
    None
}

fn ogg_duration(file: &mut File, len: u64, head: &[u8]) -> Option<Duration> {
    let first = head.windows(4).position(|window| window == b"OggS")?;
    let segments = usize::from(*head.get(first.checked_add(26)?)?);
    let table_start = first.checked_add(27)?;
    let payload = table_start.checked_add(segments)?;
    let mut payload_len = 0_usize;
    for index in 0..segments {
        payload_len =
            payload_len.checked_add(usize::from(*head.get(table_start.checked_add(index)?)?))?;
    }
    let codec = head.get(payload..payload.checked_add(payload_len)?)?;
    let (rate, pre_skip) = if codec.starts_with(b"OpusHead") {
        let pre_skip = u64::from(read_u16_le(codec, 10)?);
        (48_000_u32, pre_skip)
    } else if codec.starts_with(b"\x01vorbis") {
        (read_u32_le(codec, 12)?, 0)
    } else if codec.starts_with(b"\x7fFLAC") {
        // Ogg FLAC packet: 0x7fFLAC, version bytes, the two-byte header packet
        // count, "fLaC", the STREAMINFO block header, then its 34-byte payload
        // whose sample rate starts ten bytes in.
        let rate_bits = codec.get(27..30)?;
        let rate = (u32::from(*rate_bits.first()?) << 12)
            | (u32::from(*rate_bits.get(1)?) << 4)
            | (u32::from(*rate_bits.get(2)?) >> 4);
        (rate, 0)
    } else {
        return None;
    };
    let tail_len = usize::try_from(len.min(65_536)).ok()?;
    let mut tail = vec![0_u8; tail_len];
    file.seek(SeekFrom::Start(len.saturating_sub(len.min(65_536))))
        .ok()?;
    file.read_exact(&mut tail).ok()?;
    let last = tail.windows(4).rposition(|window| window == b"OggS")?;
    let granule = read_u64_le(&tail, last.checked_add(6)?)?;
    if granule == u64::MAX || granule <= pre_skip {
        return None;
    }
    seconds_with_samples(granule - pre_skip, rate)
}

fn mp3_bitrate(version: u8, layer: u8, index: u8) -> Option<u32> {
    const MPEG1_LAYER3: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG2_LAYER3: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let index = usize::from(index);
    if index == 0 || index == 15 || layer != 1 {
        return None;
    }
    let table = if version == 3 {
        MPEG1_LAYER3
    } else {
        MPEG2_LAYER3
    };
    table.get(index).copied().map(|kbps| kbps * 1000)
}

fn mp3_duration(head: &[u8], len: u64) -> Option<Duration> {
    let offset = if head.starts_with(b"ID3") {
        let size_bytes = head.get(6..10)?;
        let first = *size_bytes.first()?;
        let second = *size_bytes.get(1)?;
        let third = *size_bytes.get(2)?;
        let fourth = *size_bytes.get(3)?;
        let size = (usize::from(first & 0x7F) << 21)
            | (usize::from(second & 0x7F) << 14)
            | (usize::from(third & 0x7F) << 7)
            | usize::from(fourth & 0x7F);
        10_usize.checked_add(size)?
    } else {
        0_usize
    };
    let mut cursor = offset;
    while cursor.checked_add(4)? <= head.len().min(65_536) {
        let header = head.get(cursor..cursor.checked_add(4)?)?;
        let (&first, &second, &third) = (header.first()?, header.get(1)?, header.get(2)?);
        let version = (second >> 3) & 0x03;
        let layer = (second >> 1) & 0x03;
        let bitrate_index = (third >> 4) & 0x0F;
        let sample_index = (third >> 2) & 0x03;
        if first == 0xFF
            && (second & 0xE0) == 0xE0
            && version != 1
            && sample_index != 3
            && let Some(bitrate) = mp3_bitrate(version, layer, bitrate_index)
        {
            let audio_bytes = len.saturating_sub(u64::try_from(cursor).ok()?);
            let bits = audio_bytes.checked_mul(8)?;
            let bitrate = u64::from(bitrate);
            let secs = bits / bitrate;
            let rem = bits % bitrate;
            let nanos = rem.checked_mul(1_000_000_000)?.checked_div(bitrate)?;
            return Some(Duration::new(secs, u32::try_from(nanos).ok()?));
        }
        cursor = cursor.saturating_add(1);
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::indexing_slicing,
        reason = "test fixtures write bytes at fixed offsets"
    )]

    #[cfg(target_os = "linux")]
    use super::ends_with_painit;
    use super::{AudioHost, audio_duration, player_commands};
    #[cfg(unix)]
    use super::{AudioState, RecorderProcess, RecordingFile, lock_state, playback_exit};
    use std::path::Path;
    #[cfg(unix)]
    use std::process::Command;
    #[cfg(unix)]
    use std::sync::Mutex;
    use std::time::Duration;
    #[cfg(unix)]
    use std::time::Instant;

    #[test]
    fn a_wav_header_states_its_duration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tone.wav");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36_u32 + 88_200).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&44_100_u32.to_le_bytes());
        bytes.extend_from_slice(&88_200_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&88_200_u32.to_le_bytes());
        bytes.resize(bytes.len() + 88_200, 0);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(audio_duration(&path), Some(Duration::from_secs(1)));
    }

    #[test]
    fn a_flac_streaminfo_states_its_duration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tone.flac");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"fLaC");
        bytes.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
        let mut info = [0_u8; 34];
        info[10] = 0x0A;
        info[11] = 0xC4;
        info[12] = 0x40;
        info[15] = 0x01;
        info[16] = 0x58;
        info[17] = 0x88;
        bytes.extend_from_slice(&info);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(audio_duration(&path), Some(Duration::from_secs(2)));
    }

    #[test]
    fn an_ogg_flac_stream_states_its_duration() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tone.oga");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"OggS");
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&88_200_u64.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.push(1);
        bytes.push(51);
        let mut packet = Vec::new();
        packet.extend_from_slice(b"\x7fFLAC");
        packet.extend_from_slice(&[1, 0]);
        packet.extend_from_slice(&1_u16.to_be_bytes());
        packet.extend_from_slice(b"fLaC");
        packet.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
        let mut info = [0_u8; 34];
        // 44_100 Hz (20 bits) and 88_200 samples (36 bits).
        info[10] = 0x0A;
        info[11] = 0xC4;
        info[12] = 0x40;
        info[15] = 0x01;
        info[16] = 0x58;
        info[17] = 0x88;
        packet.extend_from_slice(&info);
        assert_eq!(packet.len(), 51);
        bytes.extend_from_slice(&packet);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(audio_duration(&path), Some(Duration::from_secs(2)));
    }

    #[cfg(unix)]
    #[test]
    fn a_recorder_that_exits_on_its_own_stops_blocking_a_new_one() {
        let directory = tempfile::tempdir().unwrap();
        let host = recording(directory.path(), ":");
        let deadline = Instant::now() + Duration::from_secs(10);
        while host.is_recording() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!host.is_recording());
        assert!(lock_state(&host.state).recorder.is_none());
        // What it recorded is not lost.
        let lost = host.lost_recordings();
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].0, "owner");
        assert_eq!(lost[0].1.bytes, b"sound");
    }

    /// A host in `folder` whose recorder is the shell script `script`.
    #[cfg(unix)]
    fn recording(folder: &Path, script: &str) -> AudioHost {
        let file = RecordingFile::create(folder, "owner").unwrap();
        std::fs::write(file.wav(), b"sound").unwrap();
        let child = Command::new("sh").args(["-c", script]).spawn().unwrap();
        AudioHost {
            recordings: folder.to_path_buf(),
            state: Mutex::new(AudioState {
                recorder: Some(RecorderProcess { child, file }),
                ..AudioState::default()
            }),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_stays_on_disk_until_it_is_forgotten() {
        let directory = tempfile::tempdir().unwrap();
        let host = recording(directory.path(), "exec sleep 30");
        let next = AudioHost::new(directory.path().to_path_buf());
        assert!(next.lost_recordings().is_empty(), "still running");
        let stopped = host.stop_recording().unwrap();
        assert_eq!(stopped.bytes, b"sound");
        assert!(next.lost_recordings().is_empty(), "not saved yet");
        // The process ends before the recording was saved.
        drop(host);
        let lost = next.lost_recordings();
        assert_eq!(lost, [("owner".to_owned(), stopped.clone())]);
        next.forget_recording(&stopped.path);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn quitting_while_recording_leaves_the_recording_for_the_next_start() {
        let directory = tempfile::tempdir().unwrap();
        drop(recording(directory.path(), "exec sleep 30"));
        let next = AudioHost::new(directory.path().to_path_buf());
        assert_eq!(next.lost_recordings().len(), 1);
    }

    /// The recorder must stop even when painit is killed.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_recorder_ends_with_the_process_that_started_it() {
        let mut recorder = Command::new("sleep");
        recorder.arg("30");
        let recorder = ends_with_painit(&recorder);
        let line = std::iter::once(recorder.get_program())
            .chain(recorder.get_args())
            .map(|part| part.to_str().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        let parent = Command::new("sh")
            .args([
                "-c",
                &format!("{line} >/dev/null 2>&1 & echo $!; sleep 0.3; kill -9 $$"),
            ])
            .output()
            .unwrap();
        let id = String::from_utf8(parent.stdout).unwrap();
        let process = Path::new("/proc").join(id.trim()).join("cmdline");
        let runs = || std::fs::read(&process).is_ok_and(|line| line.starts_with(b"sleep"));
        let deadline = Instant::now() + Duration::from_secs(5);
        while runs() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!runs(), "the recorder is still running");
    }

    #[test]
    fn a_missing_file_has_no_duration() {
        assert_eq!(
            audio_duration(std::path::Path::new("/no/such/file.mp3")),
            None
        );
        let host = AudioHost::new(std::env::temp_dir());
        assert!(host.playback().unwrap().is_none());
    }

    #[test]
    fn broad_format_players_come_before_device_players() {
        let names: Vec<String> = player_commands(Path::new("/tmp/clip.m4a"))
            .iter()
            .map(|command| command.get_program().to_string_lossy().into_owned())
            .collect();
        let position = |name: &str| names.iter().position(|item| item == name).expect(name);
        assert!(position("ffplay") < position("pw-play"));
        assert!(position("mpv") < position("pw-play"));
        assert!(position("ffplay") < position("aplay"));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_player_exit_is_reported() {
        let success = Command::new("sh")
            .args(["-c", "exit 0"])
            .status()
            .expect("spawn sh");
        assert_eq!(playback_exit(success).unwrap(), None);

        let failure = Command::new("sh")
            .args(["-c", "exit 3"])
            .status()
            .expect("spawn sh");
        let error = playback_exit(failure).expect_err("a failed player reports an error");
        assert!(error.to_string().contains("audio playback"));
    }
}
