//! Vault backup archives in ZIP format.
//!
//! A backup is a plain ZIP file of vault-relative paths: notes, attachments,
//! and configuration documents. The codec here is deliberately small and
//! strict: entries are stored with UTF-8 names, deflated when that is smaller,
//! and read back with checksum and size verification. Restoring refuses paths
//! that could escape the target folder, encrypted or ZIP64 entries, and
//! archives that exceed the size limits below.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};

use crc32fast::Hasher as Crc32;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use thiserror::Error;

/// File extension of a vault backup archive.
pub const BACKUP_EXTENSION: &str = "zip";

/// Largest single entry, compressed or uncompressed, accepted in bytes.
pub const MAX_ENTRY_BYTES: u64 = 1024 * 1024 * 1024;

/// Largest total uncompressed size accepted for an archive.
pub const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Most entries accepted in an archive.
pub const MAX_ENTRIES: usize = 100_000;

/// Largest central directory accepted in bytes.
const MAX_DIRECTORY_BYTES: u64 = 64 * 1024 * 1024;

/// Largest comment accepted after the end-of-central-directory record.
const MAX_COMMENT_BYTES: u64 = 65_535;

const LOCAL_FILE_HEADER: u32 = 0x0403_4b50;
const CENTRAL_FILE_HEADER: u32 = 0x0201_4b50;
const END_OF_CENTRAL_DIRECTORY: u32 = 0x0605_4b50;
const HEADER_SIZE: usize = 30;
const CENTRAL_HEADER_SIZE: usize = 46;
const END_HEADER_SIZE: usize = 22;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;
const FLAG_UTF8: u16 = 0x0800;
const FLAG_ENCRYPTED: u16 = 0x0001;
const FLAG_PATCHED: u16 = 0x0020;
const FLAG_STRONG_ENCRYPTION: u16 = 0x0040;

/// Fixed DOS timestamp (1980-01-01 00:00) so equal contents give equal bytes.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021;

/// What a finished backup contains.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackupSummary {
    /// Files written into the archive.
    pub files: usize,
    /// Uncompressed bytes of those files.
    pub bytes: u64,
    /// Size of the finished archive in bytes.
    pub archive_bytes: u64,
    /// Vault entries left out because their names cannot be stored in a ZIP.
    pub skipped: usize,
}

/// What a finished restore wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreSummary {
    /// Files restored.
    pub files: usize,
    /// Restored bytes.
    pub bytes: u64,
}

/// Errors raised while writing or reading a backup archive.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BackupError {
    /// An entry path is empty, absolute, or could escape the vault.
    #[error("invalid backup entry path `{path}`: {reason}")]
    InvalidPath {
        /// The refused path.
        path: String,
        /// Why it was refused.
        reason: &'static str,
    },
    /// The bytes are not a ZIP archive.
    #[error("the backup archive is not a ZIP file")]
    NotZip,
    /// The archive structure is damaged.
    #[error("the backup archive is damaged: {message}")]
    Corrupt {
        /// What was wrong.
        message: String,
    },
    /// The archive uses a feature this codec does not support.
    #[error("the backup archive uses an unsupported feature: {feature}")]
    Unsupported {
        /// The unsupported feature.
        feature: &'static str,
    },
    /// Two entries share a path.
    #[error("the backup archive has duplicate entry `{path}`")]
    DuplicateEntry {
        /// The repeated path.
        path: String,
    },
    /// One entry exceeds [`MAX_ENTRY_BYTES`].
    #[error("backup entry `{path}` is larger than the 1 GiB limit")]
    EntryTooLarge {
        /// The oversized entry.
        path: String,
    },
    /// The archive exceeds [`MAX_TOTAL_BYTES`], [`MAX_ENTRIES`], or ZIP32
    /// offsets.
    #[error("the backup archive is too large")]
    TooLarge,
    /// Reading or writing failed.
    #[error("could not access the backup archive: {message}")]
    Io {
        /// Operating-system error message.
        message: String,
    },
}

impl From<std::io::Error> for BackupError {
    fn from(error: std::io::Error) -> Self {
        Self::Io {
            message: error.to_string(),
        }
    }
}

/// One file or folder in a backup archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    path: String,
    directory: bool,
    size: u64,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    offset: u64,
}

impl ZipEntry {
    /// Vault-relative path, without a trailing slash for folders.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether this entry is an empty folder rather than a file.
    #[must_use]
    pub const fn is_directory(&self) -> bool {
        self.directory
    }

    /// Uncompressed size in bytes.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.size
    }
}

/// Validates a vault-relative path that may be stored in a backup.
///
/// Paths are `/`-separated and relative. Absolute paths, drive letters,
/// backslashes, empty segments, and `.` or `..` segments are refused.
///
/// # Errors
///
/// Returns [`BackupError::InvalidPath`] when the path is not a safe relative
/// path.
pub fn validate_entry_path(path: &str) -> Result<(), BackupError> {
    let refuse = |reason: &'static str| {
        Err(BackupError::InvalidPath {
            path: path.to_owned(),
            reason,
        })
    };
    if path.is_empty() {
        return refuse("path is empty");
    }
    if path.len() > 4096 {
        return refuse("path is too long");
    }
    if path.starts_with('/') {
        return refuse("path must be relative");
    }
    if path.contains('\\') {
        return refuse("path must use forward slashes");
    }
    if path.chars().any(char::is_control) {
        return refuse("path contains a control character");
    }
    if path.split('/').next().is_some_and(|first| {
        let bytes = first.as_bytes();
        bytes.len() >= 2
            && bytes.first().is_some_and(u8::is_ascii_alphabetic)
            && bytes.get(1) == Some(&b':')
    }) {
        return refuse("path must not start with a drive letter");
    }
    for segment in path.split('/') {
        match segment {
            "" => return refuse("path has an empty segment"),
            "." => return refuse("path has a `.` segment"),
            ".." => return refuse("path has a `..` segment"),
            _ => {}
        }
    }
    Ok(())
}

/// Writes a backup archive to `writer`.
///
/// Entries must be added in the order they should appear; the writer does not
/// sort. A folder entry is added with [`ZipWriter::add_directory`].
#[derive(Debug)]
pub struct ZipWriter<W: Write> {
    writer: W,
    offset: u64,
    entries: Vec<WrittenEntry>,
    names: HashSet<String>,
}

#[derive(Debug)]
struct WrittenEntry {
    name: Vec<u8>,
    method: u16,
    crc32: u32,
    compressed_size: u32,
    size: u32,
    offset: u64,
    directory: bool,
}

impl<W: Write> ZipWriter<W> {
    /// Starts a new archive.
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            offset: 0,
            entries: Vec::new(),
            names: HashSet::new(),
        }
    }

    /// Adds one file entry.
    ///
    /// # Errors
    ///
    /// Returns [`BackupError::InvalidPath`] for an unsafe path,
    /// [`BackupError::DuplicateEntry`] when the path was already added,
    /// [`BackupError::EntryTooLarge`] when `data` exceeds [`MAX_ENTRY_BYTES`],
    /// [`BackupError::TooLarge`] when the archive would pass ZIP32 limits, and
    /// [`BackupError::Io`] when writing fails.
    pub fn add_file(&mut self, path: &str, data: &[u8]) -> Result<(), BackupError> {
        validate_entry_path(path)?;
        if path.ends_with('/') {
            return Err(BackupError::InvalidPath {
                path: path.to_owned(),
                reason: "a file path must not end with a slash",
            });
        }
        if !self.names.insert(path.to_owned()) {
            return Err(BackupError::DuplicateEntry {
                path: path.to_owned(),
            });
        }
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        if size > MAX_ENTRY_BYTES {
            return Err(BackupError::EntryTooLarge {
                path: path.to_owned(),
            });
        }
        if self.entries.len() >= usize::from(u16::MAX) {
            return Err(BackupError::TooLarge);
        }
        let crc32 = crc32(data);
        let compressed = deflate(data)?;
        let (method, payload): (u16, &[u8]) = if compressed.len() < data.len() {
            (METHOD_DEFLATE, compressed.as_slice())
        } else {
            (METHOD_STORED, data)
        };
        let size = u32::try_from(data.len()).map_err(|_| BackupError::EntryTooLarge {
            path: path.to_owned(),
        })?;
        let compressed_size =
            u32::try_from(payload.len()).map_err(|_| BackupError::EntryTooLarge {
                path: path.to_owned(),
            })?;
        self.write_entry(
            path.as_bytes(),
            method,
            crc32,
            compressed_size,
            size,
            payload,
            false,
        )
    }

    /// Adds one folder entry, preserving an otherwise empty folder.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`ZipWriter::add_file`]; `path` is the folder
    /// path without a trailing slash.
    pub fn add_directory(&mut self, path: &str) -> Result<(), BackupError> {
        validate_entry_path(path)?;
        let name = format!("{path}/");
        if !self.names.insert(path.to_owned()) {
            return Err(BackupError::DuplicateEntry {
                path: path.to_owned(),
            });
        }
        if self.entries.len() >= usize::from(u16::MAX) {
            return Err(BackupError::TooLarge);
        }
        self.write_entry(name.as_bytes(), METHOD_STORED, 0, 0, 0, &[], true)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one local file header is written from its fields"
    )]
    fn write_entry(
        &mut self,
        name: &[u8],
        method: u16,
        crc32: u32,
        compressed_size: u32,
        size: u32,
        payload: &[u8],
        directory: bool,
    ) -> Result<(), BackupError> {
        let name_len = u16::try_from(name.len()).map_err(|_| BackupError::TooLarge)?;
        let offset = self.offset;
        let next = offset
            .checked_add(HEADER_SIZE as u64)
            .and_then(|value| value.checked_add(u64::from(name_len)))
            .and_then(|value| value.checked_add(payload.len() as u64))
            .ok_or(BackupError::TooLarge)?;
        if next > u64::from(u32::MAX) {
            return Err(BackupError::TooLarge);
        }
        let mut header = [0u8; HEADER_SIZE];
        put_u32(&mut header, 0, LOCAL_FILE_HEADER);
        put_u16(&mut header, 4, 20);
        put_u16(&mut header, 6, FLAG_UTF8);
        put_u16(&mut header, 8, method);
        put_u16(&mut header, 10, DOS_TIME);
        put_u16(&mut header, 12, DOS_DATE);
        put_u32(&mut header, 14, crc32);
        put_u32(&mut header, 18, compressed_size);
        put_u32(&mut header, 22, size);
        put_u16(&mut header, 26, name_len);
        put_u16(&mut header, 28, 0);
        self.write_all(&header)?;
        self.write_all(name)?;
        self.write_all(payload)?;
        self.entries.push(WrittenEntry {
            name: name.to_vec(),
            method,
            crc32,
            compressed_size,
            size,
            offset,
            directory,
        });
        Ok(())
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), BackupError> {
        self.writer.write_all(bytes)?;
        self.offset = self
            .offset
            .checked_add(bytes.len() as u64)
            .ok_or(BackupError::TooLarge)?;
        Ok(())
    }

    /// Writes the central directory and returns the finished writer.
    ///
    /// # Errors
    ///
    /// Returns [`BackupError::TooLarge`] when the directory would pass ZIP32
    /// limits and [`BackupError::Io`] when writing fails.
    pub fn finish(mut self) -> Result<W, BackupError> {
        let directory_offset = self.offset;
        let entries = std::mem::take(&mut self.entries);
        for entry in &entries {
            let name_len = u16::try_from(entry.name.len()).map_err(|_| BackupError::TooLarge)?;
            let mut header = [0u8; CENTRAL_HEADER_SIZE];
            put_u32(&mut header, 0, CENTRAL_FILE_HEADER);
            put_u16(&mut header, 4, 20);
            put_u16(&mut header, 6, 20);
            put_u16(&mut header, 8, FLAG_UTF8);
            put_u16(&mut header, 10, entry.method);
            put_u16(&mut header, 12, DOS_TIME);
            put_u16(&mut header, 14, DOS_DATE);
            put_u32(&mut header, 16, entry.crc32);
            put_u32(&mut header, 20, entry.compressed_size);
            put_u32(&mut header, 24, entry.size);
            put_u16(&mut header, 28, name_len);
            put_u16(&mut header, 30, 0);
            put_u16(&mut header, 32, 0);
            put_u16(&mut header, 34, 0);
            put_u16(&mut header, 36, 0);
            put_u32(&mut header, 38, if entry.directory { 0x10 } else { 0 });
            let offset = u32::try_from(entry.offset).map_err(|_| BackupError::TooLarge)?;
            put_u32(&mut header, 42, offset);
            self.write_all(&header)?;
            self.write_all(&entry.name)?;
        }
        let directory_size = self.offset - directory_offset;
        let count = u16::try_from(entries.len()).map_err(|_| BackupError::TooLarge)?;
        let directory_offset_u32 =
            u32::try_from(directory_offset).map_err(|_| BackupError::TooLarge)?;
        let directory_size_u32 =
            u32::try_from(directory_size).map_err(|_| BackupError::TooLarge)?;
        let mut end = [0u8; END_HEADER_SIZE];
        put_u32(&mut end, 0, END_OF_CENTRAL_DIRECTORY);
        put_u16(&mut end, 4, 0);
        put_u16(&mut end, 6, 0);
        put_u16(&mut end, 8, count);
        put_u16(&mut end, 10, count);
        put_u32(&mut end, 12, directory_size_u32);
        put_u32(&mut end, 16, directory_offset_u32);
        put_u16(&mut end, 20, 0);
        self.write_all(&end)?;
        Ok(self.writer)
    }
}

/// Reads a backup archive from `reader`.
///
/// The central directory is parsed when the archive is opened, so every entry
/// path is validated before any data is read.
#[derive(Debug)]
pub struct ZipReader<R: Read + Seek> {
    reader: R,
    entries: Vec<ZipEntry>,
}

impl<R: Read + Seek> ZipReader<R> {
    /// Opens an archive and validates its directory.
    ///
    /// # Errors
    ///
    /// Returns [`BackupError::NotZip`] when the bytes are not a ZIP archive,
    /// [`BackupError::Unsupported`] for encrypted or ZIP64 archives,
    /// [`BackupError::Corrupt`] for damaged headers, [`BackupError::InvalidPath`]
    /// for unsafe entry paths, [`BackupError::DuplicateEntry`] for repeated
    /// paths, [`BackupError::EntryTooLarge`] and [`BackupError::TooLarge`] for
    /// oversized archives, and [`BackupError::Io`] when reading fails.
    pub fn open(mut reader: R) -> Result<Self, BackupError> {
        let length = reader.seek(SeekFrom::End(0))?;
        if length < END_HEADER_SIZE as u64 {
            return Err(BackupError::NotZip);
        }
        let tail_length = length.min(END_HEADER_SIZE as u64 + MAX_COMMENT_BYTES);
        let tail_start = length - tail_length;
        reader.seek(SeekFrom::Start(tail_start))?;
        let mut tail = vec![0u8; usize::try_from(tail_length).map_err(|_| BackupError::TooLarge)?];
        reader.read_exact(&mut tail)?;
        let end = find_end_record(&tail).ok_or(BackupError::NotZip)?;
        let disk = read_u16(&tail, end + 4).ok_or_else(corrupt_end)?;
        let directory_disk = read_u16(&tail, end + 6).ok_or_else(corrupt_end)?;
        let on_disk = read_u16(&tail, end + 8).ok_or_else(corrupt_end)?;
        let total = read_u16(&tail, end + 10).ok_or_else(corrupt_end)?;
        let directory_size = read_u32(&tail, end + 12).ok_or_else(corrupt_end)?;
        let directory_offset = read_u32(&tail, end + 16).ok_or_else(corrupt_end)?;
        if disk != 0 || directory_disk != 0 {
            return Err(BackupError::Unsupported {
                feature: "multi-disk archives",
            });
        }
        if on_disk != total {
            return Err(BackupError::Unsupported {
                feature: "multi-disk archives",
            });
        }
        if directory_size == u32::MAX || directory_offset == u32::MAX {
            return Err(BackupError::Unsupported { feature: "ZIP64" });
        }
        let entry_count = usize::from(total);
        if entry_count > MAX_ENTRIES {
            return Err(BackupError::TooLarge);
        }
        let directory_size = u64::from(directory_size);
        let directory_offset = u64::from(directory_offset);
        if directory_size > MAX_DIRECTORY_BYTES {
            return Err(BackupError::TooLarge);
        }
        let directory_end = directory_offset
            .checked_add(directory_size)
            .ok_or(BackupError::TooLarge)?;
        if directory_end > length {
            return Err(BackupError::Corrupt {
                message: "the central directory is outside the file".to_owned(),
            });
        }
        reader.seek(SeekFrom::Start(directory_offset))?;
        let mut directory =
            vec![0u8; usize::try_from(directory_size).map_err(|_| BackupError::TooLarge)?];
        reader.read_exact(&mut directory)?;
        let entries = parse_directory(&directory, entry_count, length)?;
        Ok(Self { reader, entries })
    }

    /// Every entry, in archive order.
    #[must_use]
    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    /// Reads and verifies one entry's uncompressed bytes.
    ///
    /// # Errors
    ///
    /// Returns [`BackupError::Corrupt`] when the local header, checksum, or
    /// size does not match the directory, and [`BackupError::Io`] when reading
    /// fails.
    pub fn read_entry(&mut self, index: usize) -> Result<Vec<u8>, BackupError> {
        let entry = self
            .entries
            .get(index)
            .cloned()
            .ok_or_else(|| BackupError::Corrupt {
                message: "entry index is out of range".to_owned(),
            })?;
        if entry.directory {
            return Ok(Vec::new());
        }
        self.reader.seek(SeekFrom::Start(entry.offset))?;
        let mut header = [0u8; HEADER_SIZE];
        self.reader.read_exact(&mut header)?;
        if read_u32(&header, 0) != Some(LOCAL_FILE_HEADER) {
            return Err(BackupError::Corrupt {
                message: format!("entry `{}` has no local header", entry.path),
            });
        }
        let flags = read_u16(&header, 6).unwrap_or_default();
        let method = read_u16(&header, 8).unwrap_or_default();
        let name_len = usize::from(read_u16(&header, 26).unwrap_or_default());
        let extra_len = usize::from(read_u16(&header, 28).unwrap_or_default());
        if flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTION) != 0 {
            return Err(BackupError::Unsupported {
                feature: "encrypted entries",
            });
        }
        if method != entry.method {
            return Err(BackupError::Corrupt {
                message: format!("entry `{}` changed compression method", entry.path),
            });
        }
        let mut name = vec![0u8; name_len];
        self.reader.read_exact(&mut name)?;
        if name != entry.path.as_bytes() {
            return Err(BackupError::Corrupt {
                message: format!("entry `{}` does not match its local header", entry.path),
            });
        }
        let skip = u64::try_from(extra_len).map_err(|_| BackupError::TooLarge)?;
        if skip > 0 {
            self.reader.seek(SeekFrom::Current(
                i64::try_from(skip).map_err(|_| BackupError::TooLarge)?,
            ))?;
        }
        let compressed_len =
            usize::try_from(entry.compressed_size).map_err(|_| BackupError::TooLarge)?;
        let mut compressed = vec![0u8; compressed_len];
        self.reader.read_exact(&mut compressed)?;
        let size = usize::try_from(entry.size).map_err(|_| BackupError::TooLarge)?;
        let data = match entry.method {
            METHOD_STORED => {
                if compressed.len() != size {
                    return Err(BackupError::Corrupt {
                        message: format!("entry `{}` has the wrong stored size", entry.path),
                    });
                }
                compressed
            }
            METHOD_DEFLATE => {
                let mut decoder = DeflateDecoder::new(compressed.as_slice());
                let mut data = Vec::with_capacity(size.min(64 * 1024));
                let read = decoder
                    .by_ref()
                    .take(entry.size.saturating_add(1))
                    .read_to_end(&mut data)?;
                if read != size {
                    return Err(BackupError::Corrupt {
                        message: format!("entry `{}` has the wrong uncompressed size", entry.path),
                    });
                }
                data
            }
            _ => {
                return Err(BackupError::Unsupported {
                    feature: "compression methods other than stored and deflate",
                });
            }
        };
        if crc32(&data) != entry.crc32 {
            return Err(BackupError::Corrupt {
                message: format!("entry `{}` failed its checksum", entry.path),
            });
        }
        Ok(data)
    }
}

fn corrupt_end() -> BackupError {
    BackupError::Corrupt {
        message: "the end-of-central-directory record is truncated".to_owned(),
    }
}

fn find_end_record(tail: &[u8]) -> Option<usize> {
    if tail.len() < END_HEADER_SIZE {
        return None;
    }
    let last = tail.len() - END_HEADER_SIZE;
    for start in (0..=last).rev() {
        if read_u32(tail, start) == Some(END_OF_CENTRAL_DIRECTORY) {
            let comment = usize::from(read_u16(tail, start + 20)?);
            if start + END_HEADER_SIZE + comment == tail.len() {
                return Some(start);
            }
        }
    }
    None
}

#[allow(
    clippy::too_many_lines,
    reason = "one central directory header is parsed in a single pass"
)]
fn parse_directory(
    directory: &[u8],
    expected: usize,
    archive_len: u64,
) -> Result<Vec<ZipEntry>, BackupError> {
    let mut entries = Vec::with_capacity(expected);
    let mut names = HashSet::new();
    let mut total = 0u64;
    let mut position = 0usize;
    while position < directory.len() {
        let header = directory
            .get(position..position + CENTRAL_HEADER_SIZE)
            .ok_or_else(|| BackupError::Corrupt {
                message: "a central directory entry is truncated".to_owned(),
            })?;
        if read_u32(header, 0) != Some(CENTRAL_FILE_HEADER) {
            return Err(BackupError::Corrupt {
                message: "a central directory entry has the wrong signature".to_owned(),
            });
        }
        let flags = read_u16(header, 8).unwrap_or_default();
        let method = read_u16(header, 10).unwrap_or_default();
        let crc32 = read_u32(header, 16).unwrap_or_default();
        let compressed_size = u64::from(read_u32(header, 20).unwrap_or_default());
        let size = u64::from(read_u32(header, 24).unwrap_or_default());
        let name_len = usize::from(read_u16(header, 28).unwrap_or_default());
        let extra_len = usize::from(read_u16(header, 30).unwrap_or_default());
        let comment_len = usize::from(read_u16(header, 32).unwrap_or_default());
        let disk_start = read_u16(header, 34).unwrap_or_default();
        let offset = u64::from(read_u32(header, 42).unwrap_or_default());
        if flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTION) != 0 {
            return Err(BackupError::Unsupported {
                feature: "encrypted entries",
            });
        }
        if flags & FLAG_PATCHED != 0 {
            return Err(BackupError::Unsupported {
                feature: "patched data",
            });
        }
        if disk_start != 0 {
            return Err(BackupError::Unsupported {
                feature: "multi-disk archives",
            });
        }
        if method != METHOD_STORED && method != METHOD_DEFLATE {
            return Err(BackupError::Unsupported {
                feature: "compression methods other than stored and deflate",
            });
        }
        if compressed_size == u64::from(u32::MAX) || size == u64::from(u32::MAX) {
            return Err(BackupError::Unsupported { feature: "ZIP64" });
        }
        let name_start = position + CENTRAL_HEADER_SIZE;
        let name_end = name_start + name_len;
        let name_bytes =
            directory
                .get(name_start..name_end)
                .ok_or_else(|| BackupError::Corrupt {
                    message: "a central directory entry name is truncated".to_owned(),
                })?;
        position = name_end + extra_len + comment_len;
        if position > directory.len() {
            return Err(BackupError::Corrupt {
                message: "a central directory entry is truncated".to_owned(),
            });
        }
        let raw_name =
            String::from_utf8(name_bytes.to_vec()).map_err(|_| BackupError::Corrupt {
                message: "an entry name is not UTF-8".to_owned(),
            })?;
        let directory_entry = raw_name.ends_with('/');
        let path = if directory_entry {
            raw_name
                .strip_suffix('/')
                .unwrap_or(raw_name.as_str())
                .to_owned()
        } else {
            raw_name
        };
        validate_entry_path(&path)?;
        if directory_entry && (size != 0 || compressed_size != 0) {
            return Err(BackupError::Corrupt {
                message: format!("folder entry `{path}` has data"),
            });
        }
        if !names.insert(path.clone()) {
            return Err(BackupError::DuplicateEntry { path });
        }
        if size > MAX_ENTRY_BYTES || compressed_size > MAX_ENTRY_BYTES {
            return Err(BackupError::EntryTooLarge { path });
        }
        total = total.checked_add(size).ok_or(BackupError::TooLarge)?;
        if total > MAX_TOTAL_BYTES {
            return Err(BackupError::TooLarge);
        }
        if entries.len() >= MAX_ENTRIES {
            return Err(BackupError::TooLarge);
        }
        let end = offset
            .checked_add(HEADER_SIZE as u64)
            .and_then(|value| value.checked_add(name_bytes.len() as u64))
            .and_then(|value| value.checked_add(compressed_size))
            .ok_or(BackupError::TooLarge)?;
        if end > archive_len {
            return Err(BackupError::Corrupt {
                message: format!("entry `{path}` lies outside the archive"),
            });
        }
        entries.push(ZipEntry {
            path,
            directory: directory_entry,
            size,
            method,
            crc32,
            compressed_size,
            offset,
        });
    }
    if entries.len() != expected {
        return Err(BackupError::Corrupt {
            message: "the central directory entry count does not match".to_owned(),
        });
    }
    Ok(entries)
}

fn crc32(data: &[u8]) -> u32 {
    let mut hasher = Crc32::new();
    hasher.update(data);
    hasher.finalize()
}

fn deflate(data: &[u8]) -> Result<Vec<u8>, BackupError> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

fn put_u16(buffer: &mut [u8], offset: usize, value: u16) {
    if let Some(slot) = buffer.get_mut(offset..offset + 2) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
    if let Some(slot) = buffer.get_mut(offset..offset + 4) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

fn read_u16(buffer: &[u8], offset: usize) -> Option<u16> {
    buffer
        .get(offset..offset.checked_add(2)?)
        .and_then(|slot| <[u8; 2]>::try_from(slot).ok())
        .map(u16::from_le_bytes)
}

fn read_u32(buffer: &[u8], offset: usize) -> Option<u32> {
    buffer
        .get(offset..offset.checked_add(4)?)
        .and_then(|slot| <[u8; 4]>::try_from(slot).ok())
        .map(u32::from_le_bytes)
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index fixed offsets in hand-built ZIP headers"
)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Vec::new());
        for (path, data) in entries {
            writer.add_file(path, data).expect("add file");
        }
        writer.finish().expect("finish")
    }

    #[test]
    fn entry_paths_with_colons_in_names_are_accepted() {
        let mut writer = ZipWriter::new(Vec::new());
        assert!(writer.add_file("Meeting 10:00.md", b"x").is_ok());
        assert!(writer.add_directory("Project: X").is_ok());
        assert!(writer.add_file("C:evil.md", b"z").is_err());
    }

    #[test]
    fn round_trips_files_and_folders() {
        let mut writer = ZipWriter::new(Vec::new());
        writer.add_directory("notes").expect("folder");
        writer
            .add_file("notes/alpha.md", b"# Alpha\n")
            .expect("note");
        writer.add_file("empty.txt", b"").expect("empty");
        let bytes = writer.finish().expect("finish");

        let mut reader = ZipReader::open(Cursor::new(bytes)).expect("open");
        let paths: Vec<_> = reader
            .entries()
            .iter()
            .map(|entry| (entry.path().to_owned(), entry.is_directory(), entry.size()))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("notes".to_owned(), true, 0),
                ("notes/alpha.md".to_owned(), false, 8),
                ("empty.txt".to_owned(), false, 0),
            ]
        );
        assert_eq!(reader.read_entry(1).expect("read"), b"# Alpha\n");
        assert_eq!(reader.read_entry(2).expect("read"), b"");
        assert_eq!(reader.read_entry(0).expect("folder"), b"");
    }

    #[test]
    fn compresses_repetitive_data_and_stores_tiny_data() {
        let repetitive = vec![b'a'; 4096];
        let bytes = archive(&[("big.txt", &repetitive), ("tiny.txt", b"x")]);
        assert!(
            bytes.len() < 4096 + 200,
            "archive stayed small: {}",
            bytes.len()
        );

        let mut reader = ZipReader::open(Cursor::new(bytes)).expect("open");
        assert_eq!(reader.read_entry(0).expect("read"), repetitive);
        assert_eq!(reader.read_entry(1).expect("read"), b"x");
    }

    #[test]
    fn preserves_unicode_paths_and_is_deterministic() {
        let first = archive(&[("notizen/grüße.md", "ü".as_bytes())]);
        let second = archive(&[("notizen/grüße.md", "ü".as_bytes())]);
        assert_eq!(first, second);
        let reader = ZipReader::open(Cursor::new(first)).expect("open");
        assert_eq!(reader.entries()[0].path(), "notizen/grüße.md");
    }

    #[test]
    fn refuses_unsafe_and_duplicate_paths() {
        for path in [
            "",
            "/absolute.md",
            "../escape.md",
            "a/../b.md",
            "a/./b.md",
            "a//b.md",
            "a\\b.md",
            "C:/evil.md",
            "notes/",
        ] {
            assert!(
                matches!(
                    validate_entry_path(path),
                    Err(BackupError::InvalidPath { .. })
                ),
                "{path}"
            );
        }
        assert!(validate_entry_path("notes/ok.md").is_ok());
        assert!(validate_entry_path("Meeting 10:00.md").is_ok());
        assert!(validate_entry_path("Project: X/notes.md").is_ok());
        assert!(validate_entry_path("C:note.md").is_err());
        ZipWriter::new(Vec::new())
            .add_file("Meeting 10:00.md", b"x")
            .expect("a colon outside a drive prefix is allowed");
        let mut writer = ZipWriter::new(Vec::new());
        writer.add_file("a.md", b"one").expect("first");
        assert!(matches!(
            writer.add_file("a.md", b"two"),
            Err(BackupError::DuplicateEntry { .. })
        ));
    }

    #[test]
    fn rejects_archives_that_are_not_zip() {
        assert_eq!(
            ZipReader::open(Cursor::new(b"not a zip at all".to_vec())).unwrap_err(),
            BackupError::NotZip
        );
    }

    #[test]
    fn rejects_corrupt_entry_data_and_truncated_archives() {
        let bytes = archive(&[("a.md", b"hello world")]);
        let mut corrupt = bytes.clone();
        corrupt[HEADER_SIZE + "a.md".len()] ^= 0xff;
        let mut reader = ZipReader::open(Cursor::new(corrupt)).expect("directory intact");
        assert!(matches!(
            reader.read_entry(0),
            Err(BackupError::Corrupt { .. } | BackupError::Io { .. })
        ));

        let truncated = &bytes[..bytes.len() / 2];
        assert!(matches!(
            ZipReader::open(Cursor::new(truncated.to_vec())),
            Err(BackupError::NotZip | BackupError::Corrupt { .. })
        ));
    }

    #[test]
    fn rejects_traversal_entries_from_foreign_archives() {
        // Build a valid archive by hand with a `..` name, since our writer
        // refuses it.
        let mut bytes = Vec::new();
        let name = b"../evil.md";
        let data = b"boom";
        let offset = 0u32;
        let mut header = [0u8; HEADER_SIZE];
        put_u32(&mut header, 0, LOCAL_FILE_HEADER);
        put_u16(&mut header, 4, 20);
        put_u16(&mut header, 6, FLAG_UTF8);
        put_u16(&mut header, 8, METHOD_STORED);
        put_u16(
            &mut header,
            26,
            u16::try_from(name.len()).expect("name length"),
        );
        put_u32(&mut header, 14, crc32(data));
        let data_len = u32::try_from(data.len()).expect("data length");
        put_u32(&mut header, 18, data_len);
        put_u32(&mut header, 22, data_len);
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(name);
        bytes.extend_from_slice(data);
        let directory_offset = u32::try_from(bytes.len()).expect("offset");
        let mut central = [0u8; CENTRAL_HEADER_SIZE];
        put_u32(&mut central, 0, CENTRAL_FILE_HEADER);
        put_u16(&mut central, 4, 20);
        put_u16(&mut central, 6, 20);
        put_u16(&mut central, 8, FLAG_UTF8);
        put_u16(&mut central, 10, METHOD_STORED);
        put_u16(
            &mut central,
            28,
            u16::try_from(name.len()).expect("name length"),
        );
        put_u32(&mut central, 16, crc32(data));
        put_u32(&mut central, 20, data_len);
        put_u32(&mut central, 24, data_len);
        put_u32(&mut central, 42, offset);
        bytes.extend_from_slice(&central);
        bytes.extend_from_slice(name);
        let directory_size = u32::try_from(bytes.len()).expect("size") - directory_offset;
        let mut end = [0u8; END_HEADER_SIZE];
        put_u32(&mut end, 0, END_OF_CENTRAL_DIRECTORY);
        put_u16(&mut end, 8, 1);
        put_u16(&mut end, 10, 1);
        put_u32(&mut end, 12, directory_size);
        put_u32(&mut end, 16, directory_offset);
        bytes.extend_from_slice(&end);

        assert!(matches!(
            ZipReader::open(Cursor::new(bytes)),
            Err(BackupError::InvalidPath { .. })
        ));
    }
}
