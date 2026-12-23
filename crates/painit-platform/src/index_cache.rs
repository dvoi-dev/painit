//! Persistent per-vault index cache stored under the OS cache directory.
//!
//! Each vault gets one versioned binary snapshot keyed by the SHA-256 digest of
//! its canonical root path. Snapshots are written atomically through a same-
//! directory temporary file and `sync_all`. On Unix, the cache directory uses
//! `0o700` permissions and temporary files are created with `0o600` permissions
//! so cached note contents stay private to the user.

use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use painit_core::index_cache::MAX_CACHE_BYTES;
use painit_core::{ContentDigest, IndexCacheSnapshot, decode_snapshot, encode_snapshot};

use crate::error::PlatformError;
use crate::paths::PlatformPaths;

/// File store for per-vault [`IndexCacheSnapshot`] files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexCacheStore {
    dir: PathBuf,
}

impl IndexCacheStore {
    /// Creates a store rooted at `dir`.
    #[must_use]
    pub const fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Creates a store under `<cache_dir>/index`.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::ProjectDirsUnavailable`] when the operating
    /// system does not expose a cache directory.
    pub fn from_platform_paths(paths: &PlatformPaths) -> Result<Self, PlatformError> {
        paths
            .cache_dir()
            .map(|dir| Self::new(dir.join("index")))
            .map_err(|_| PlatformError::ProjectDirsUnavailable)
    }

    /// Returns the directory holding cached vault snapshots.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Returns the deterministic snapshot file path for `vault_root`.
    #[must_use]
    pub fn cache_path(&self, vault_root: &Path) -> PathBuf {
        let canonical = fs::canonicalize(vault_root).unwrap_or_else(|_| vault_root.to_path_buf());
        let digest = ContentDigest::of(canonical.as_os_str().as_encoded_bytes());
        self.dir.join(format!("{}.bin", digest.to_hex()))
    }

    /// Loads and verifies the cached snapshot for `vault_root`, if present.
    ///
    /// Returns `Ok(None)` when no cache file exists yet. Corrupt, truncated,
    /// oversized, or incompatible cache files return [`PlatformError::IndexCache`]
    /// so callers can log the issue and rebuild from disk.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::IndexCache`] when the file exceeds
    /// [`MAX_CACHE_BYTES`] or fails decoding/verification, and
    /// [`PlatformError::Io`] on unexpected filesystem errors.
    pub fn load(&self, vault_root: &Path) -> Result<Option<IndexCacheSnapshot>, PlatformError> {
        let path = self.cache_path(vault_root);
        let mut file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(PlatformError::io("open index cache", &error)),
        };
        let metadata = file
            .metadata()
            .map_err(|error| PlatformError::io("read index cache metadata", &error))?;
        if !metadata.is_file() {
            return Err(PlatformError::IndexCache {
                message: format!("cache path `{}` is not a regular file", path.display()),
            });
        }
        let max_bytes = u64::try_from(MAX_CACHE_BYTES).unwrap_or(u64::MAX);
        if metadata.len() > max_bytes {
            return Err(PlatformError::IndexCache {
                message: format!(
                    "index cache `{}` is {} bytes, exceeding limit of {MAX_CACHE_BYTES} bytes",
                    path.display(),
                    metadata.len()
                ),
            });
        }

        let initial_cap = usize::try_from(metadata.len()).unwrap_or(0);
        let mut bytes = Vec::with_capacity(initial_cap);
        file.read_to_end(&mut bytes)
            .map_err(|error| PlatformError::io("read index cache", &error))?;
        let snapshot = decode_snapshot(&bytes).map_err(|error| PlatformError::IndexCache {
            message: error.to_string(),
        })?;
        Ok(Some(snapshot))
    }

    /// Encodes and atomically persists `snapshot` for `vault_root`.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::IndexCache`] when encoding fails and
    /// [`PlatformError::Io`] when creating the directory or replacing the file fails.
    pub fn save(
        &self,
        vault_root: &Path,
        snapshot: &IndexCacheSnapshot,
    ) -> Result<(), PlatformError> {
        let encoded = encode_snapshot(snapshot).map_err(|error| PlatformError::IndexCache {
            message: error.to_string(),
        })?;
        ensure_cache_dir(&self.dir)?;
        let target = self.cache_path(vault_root);
        write_atomic_bytes(&target, &encoded)
    }

    /// Deletes the cached snapshot for `vault_root`, ignoring a missing file.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::Io`] when an existing file cannot be removed.
    pub fn clear(&self, vault_root: &Path) -> Result<(), PlatformError> {
        let path = self.cache_path(vault_root);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(PlatformError::io("remove index cache", &error)),
        }
    }
}

fn ensure_cache_dir(dir: &Path) -> Result<(), PlatformError> {
    fs::create_dir_all(dir)
        .map_err(|error| PlatformError::io("create index cache directory", &error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
    let Some(directory) = path.parent() else {
        return Err(PlatformError::IndexCache {
            message: format!("cache path `{}` has no parent", path.display()),
        });
    };
    let mut temporary = tempfile::Builder::new()
        .prefix(".painit-index-")
        .suffix(".tmp")
        .tempfile_in(directory)
        .map_err(|error| PlatformError::io("create temporary index cache", &error))?;
    temporary
        .write_all(bytes)
        .map_err(|error| PlatformError::io("write index cache", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush index cache", &error))?;
    temporary
        .persist(path)
        .map_err(|error| PlatformError::io("replace index cache", &error.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use painit_core::{CachedNote, ContentDigest, FileFingerprint, IndexCacheSnapshot, NotePath};
    use tempfile::TempDir;

    use super::IndexCacheStore;
    use crate::error::PlatformError;

    fn sample_snapshot() -> IndexCacheSnapshot {
        let path = NotePath::parse("notes/alpha.md").expect("path");
        let content = "# Alpha\n\nBody with [[beta]].\n";
        let digest = ContentDigest::of(content.as_bytes());
        IndexCacheSnapshot::new(vec![CachedNote {
            path,
            fingerprint: FileFingerprint {
                len: u64::try_from(content.len()).expect("len"),
                modified_secs: Some(1_700_000_000),
                modified_nanos: Some(123),
            },
            digest,
            content_len: u64::try_from(content.len()).expect("len"),
            title: "Alpha".to_owned(),
            aliases: vec!["A".to_owned()],
            tags: BTreeSet::from(["tag".to_owned()]),
            headings: vec!["Alpha".to_owned()],
            links: Vec::new(),
            file_links: Vec::new(),
        }])
    }

    #[test]
    fn missing_save_load_and_clear_round_trip() {
        let cache_dir = TempDir::new().expect("cache dir");
        let vault_dir = TempDir::new().expect("vault dir");
        let store = IndexCacheStore::new(cache_dir.path().join("index"));

        assert_eq!(store.load(vault_dir.path()).expect("missing load"), None);

        let snapshot = sample_snapshot();
        store.save(vault_dir.path(), &snapshot).expect("save cache");

        let loaded = store
            .load(vault_dir.path())
            .expect("load saved")
            .expect("snapshot present");
        assert_eq!(loaded, snapshot);

        let entries: Vec<_> = fs::read_dir(store.dir())
            .expect("read cache dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1, "no temporary files left behind");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(store.cache_path(vault_dir.path()))
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        store.clear(vault_dir.path()).expect("clear existing");
        assert_eq!(store.load(vault_dir.path()).expect("after clear"), None);
        store.clear(vault_dir.path()).expect("clear missing");
    }

    #[test]
    fn corrupt_and_truncated_cache_return_typed_errors() {
        let cache_dir = TempDir::new().expect("cache dir");
        let vault_dir = TempDir::new().expect("vault dir");
        let store = IndexCacheStore::new(cache_dir.path().join("index"));
        let snapshot = sample_snapshot();
        store.save(vault_dir.path(), &snapshot).expect("save");

        let target = store.cache_path(vault_dir.path());
        fs::write(&target, b"corrupt").expect("write garbage");
        assert!(matches!(
            store.load(vault_dir.path()),
            Err(PlatformError::IndexCache { .. })
        ));

        store.save(vault_dir.path(), &snapshot).expect("resave");
        let bytes = fs::read(&target).expect("read valid");
        fs::write(
            &target,
            bytes
                .get(..bytes.len().saturating_sub(2))
                .expect("truncated bytes"),
        )
        .expect("truncate");
        assert!(matches!(
            store.load(vault_dir.path()),
            Err(PlatformError::IndexCache { .. })
        ));
    }

    #[test]
    fn distinct_vaults_and_symlinks_map_deterministically() {
        let cache_dir = TempDir::new().expect("cache dir");
        let vault_one = TempDir::new().expect("vault one");
        let vault_two = TempDir::new().expect("vault two");
        let store = IndexCacheStore::new(cache_dir.path().join("index"));

        assert_ne!(
            store.cache_path(vault_one.path()),
            store.cache_path(vault_two.path())
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link_dir = TempDir::new().expect("link dir");
            let linked = link_dir.path().join("vault-link");
            symlink(vault_one.path(), &linked).expect("symlink");
            assert_eq!(
                store.cache_path(vault_one.path()),
                store.cache_path(&linked)
            );
        }
    }
}
