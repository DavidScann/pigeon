//! Atomic local filesystem storage for the serializable outbox.
//!
//! Loading never seeds or overwrites missing/corrupt data. Callers must
//! explicitly save `Outbox::new()` to create an empty store. A successful
//! rename is the commit point; failure to sync the parent afterward means the
//! new snapshot is visible but crash durability is uncertain.

use crate::outbox::{Outbox, OutboxError};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const TEMP_NAME_ATTEMPTS: usize = 32;
static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageStage {
    Read,
    CreateParent,
    CreateTemporary,
    WriteTemporary,
    SyncTemporary,
    Rename,
}

#[derive(Debug)]
pub enum OutboxStorageError {
    InvalidPath,
    Snapshot(OutboxError),
    /// The destination was not replaced; the caller's previously accepted
    /// in-memory state and the existing file remain the authoritative state.
    BeforeCommit {
        stage: StorageStage,
        source: io::Error,
    },
    /// Rename already committed the new bytes. Directory-entry durability
    /// could not be confirmed, so callers must reload/reconcile before retrying.
    DurabilityUncertain {
        source: io::Error,
    },
}

impl fmt::Display for OutboxStorageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath => formatter.write_str("Outbox storage path must name a file"),
            Self::Snapshot(error) => write!(formatter, "Outbox snapshot: {error}"),
            Self::BeforeCommit { stage, source } => {
                write!(
                    formatter,
                    "Outbox storage failed before commit at {stage:?}: {source}"
                )
            }
            Self::DurabilityUncertain { source } => write!(
                formatter,
                "Outbox snapshot was renamed, but directory sync failed: {source}"
            ),
        }
    }
}

impl std::error::Error for OutboxStorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Snapshot(error) => Some(error),
            Self::BeforeCommit { source, .. } | Self::DurabilityUncertain { source } => {
                Some(source)
            }
            Self::InvalidPath => None,
        }
    }
}

impl From<OutboxError> for OutboxStorageError {
    fn from(error: OutboxError) -> Self {
        Self::Snapshot(error)
    }
}

/// Repository for one versioned outbox snapshot. The serialized snapshot
/// retains CP1's per-entry account scope; credentials are not part of its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxFileStore {
    path: PathBuf,
}

impl OutboxFileStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read and validate the stored snapshot. Missing, malformed, and future
    /// versions are errors; this method never creates or replaces a file.
    pub fn load(&self) -> Result<Outbox, OutboxStorageError> {
        let bytes = fs::read(&self.path).map_err(|source| OutboxStorageError::BeforeCommit {
            stage: StorageStage::Read,
            source,
        })?;
        Outbox::from_snapshot_json(&bytes).map_err(OutboxStorageError::Snapshot)
    }

    /// Validate and atomically replace the snapshot. This borrows the candidate
    /// immutably: a pre-commit error cannot change either it or caller-held prior
    /// state. A successful rename is the commit point.
    pub fn save(&self, candidate: &Outbox) -> Result<(), OutboxStorageError> {
        let bytes = candidate.to_snapshot_json()?;
        self.save_bytes_with(&bytes, &mut RealFileOps)
    }

    fn save_bytes_with(
        &self,
        bytes: &[u8],
        ops: &mut impl FileOps,
    ) -> Result<(), OutboxStorageError> {
        let parent = self
            .path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|source| OutboxStorageError::BeforeCommit {
            stage: StorageStage::CreateParent,
            source,
        })?;
        let file_name = self
            .path
            .file_name()
            .ok_or(OutboxStorageError::InvalidPath)?;
        let (temp_path, mut file) = create_temporary(parent, file_name)?;
        let mut committed = false;

        let result = (|| {
            ops.write_temporary(&mut file, bytes).map_err(|source| {
                OutboxStorageError::BeforeCommit {
                    stage: StorageStage::WriteTemporary,
                    source,
                }
            })?;
            ops.sync_temporary(&file)
                .map_err(|source| OutboxStorageError::BeforeCommit {
                    stage: StorageStage::SyncTemporary,
                    source,
                })?;
            drop(file);
            ops.rename(&temp_path, &self.path).map_err(|source| {
                OutboxStorageError::BeforeCommit {
                    stage: StorageStage::Rename,
                    source,
                }
            })?;
            committed = true;
            ops.sync_parent(parent)
                .map_err(|source| OutboxStorageError::DurabilityUncertain { source })?;
            Ok(())
        })();

        if !committed {
            let _ = fs::remove_file(&temp_path);
        }
        result
    }
}

fn create_temporary(
    parent: &Path,
    file_name: &std::ffi::OsStr,
) -> Result<(PathBuf, File), OutboxStorageError> {
    for _ in 0..TEMP_NAME_ATTEMPTS {
        let sequence = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = file_name.to_os_string();
        temp_name.push(format!(".{}.{}.tmp", std::process::id(), sequence));
        let path = parent.join(temp_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(OutboxStorageError::BeforeCommit {
                    stage: StorageStage::CreateTemporary,
                    source,
                });
            }
        }
    }
    Err(OutboxStorageError::BeforeCommit {
        stage: StorageStage::CreateTemporary,
        source: io::Error::new(
            io::ErrorKind::AlreadyExists,
            "unable to allocate a unique sibling temporary file",
        ),
    })
}

trait FileOps {
    fn write_temporary(&mut self, file: &mut File, bytes: &[u8]) -> io::Result<()>;
    fn sync_temporary(&mut self, file: &File) -> io::Result<()>;
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
    fn sync_parent(&mut self, parent: &Path) -> io::Result<()>;
}

struct RealFileOps;

impl FileOps for RealFileOps {
    fn write_temporary(&mut self, file: &mut File, bytes: &[u8]) -> io::Result<()> {
        file.write_all(bytes)
    }

    fn sync_temporary(&mut self, file: &File) -> io::Result<()> {
        file.sync_all()
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn sync_parent(&mut self, parent: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            File::open(parent)?.sync_all()
        }
        #[cfg(not(unix))]
        {
            let _ = parent;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox::Outbox;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "messenger-outbox-storage-unit-{}-{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Clone, Copy)]
    enum FailurePoint {
        Write,
        SyncFile,
        Rename,
        SyncParent,
    }

    struct FaultyFileOps {
        failure: FailurePoint,
    }

    impl FaultyFileOps {
        fn fail_at(&self, point: FailurePoint) -> io::Result<()> {
            let same = matches!(
                (self.failure, point),
                (FailurePoint::Write, FailurePoint::Write)
                    | (FailurePoint::SyncFile, FailurePoint::SyncFile)
                    | (FailurePoint::Rename, FailurePoint::Rename)
                    | (FailurePoint::SyncParent, FailurePoint::SyncParent)
            );
            if same {
                Err(io::Error::other("injected storage fault"))
            } else {
                Ok(())
            }
        }
    }

    impl FileOps for FaultyFileOps {
        fn write_temporary(&mut self, file: &mut File, bytes: &[u8]) -> io::Result<()> {
            self.fail_at(FailurePoint::Write)?;
            file.write_all(bytes)
        }

        fn sync_temporary(&mut self, file: &File) -> io::Result<()> {
            self.fail_at(FailurePoint::SyncFile)?;
            file.sync_all()
        }

        fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            self.fail_at(FailurePoint::Rename)?;
            fs::rename(from, to)
        }

        fn sync_parent(&mut self, parent: &Path) -> io::Result<()> {
            self.fail_at(FailurePoint::SyncParent)?;
            RealFileOps.sync_parent(parent)
        }
    }

    fn populated() -> Outbox {
        let mut outbox = Outbox::new();
        outbox.enqueue("account-a", "op-1", 1, "candidate").unwrap();
        outbox
    }

    #[test]
    fn injected_precommit_write_and_rename_failures_preserve_previous_file_and_value() {
        let dir = TempDir::new();
        let path = dir.0.join("outbox.json");
        let store = OutboxFileStore::new(&path);
        let accepted = Outbox::new();
        store.save(&accepted).unwrap();
        let accepted_bytes = fs::read(&path).unwrap();
        let candidate = populated();

        for (failure, expected_stage) in [
            (FailurePoint::Write, StorageStage::WriteTemporary),
            (FailurePoint::Rename, StorageStage::Rename),
        ] {
            let mut ops = FaultyFileOps { failure };
            let bytes = candidate.to_snapshot_json().unwrap();
            let result = store.save_bytes_with(&bytes, &mut ops);
            assert!(matches!(
                result,
                Err(OutboxStorageError::BeforeCommit { stage, .. }) if stage == expected_stage
            ));
            assert_eq!(fs::read(&path).unwrap(), accepted_bytes);
            assert_eq!(candidate, populated());
            assert_no_temporary_files(&dir.0);
        }
    }

    #[test]
    fn postrename_parent_sync_failure_reports_committed_but_uncertain_durability() {
        let dir = TempDir::new();
        let path = dir.0.join("outbox.json");
        let store = OutboxFileStore::new(&path);
        let candidate = populated();
        let bytes = candidate.to_snapshot_json().unwrap();
        let mut ops = FaultyFileOps {
            failure: FailurePoint::SyncParent,
        };
        assert!(matches!(
            store.save_bytes_with(&bytes, &mut ops),
            Err(OutboxStorageError::DurabilityUncertain { .. })
        ));
        assert_eq!(store.load().unwrap(), candidate);
        assert_no_temporary_files(&dir.0);
    }

    fn assert_no_temporary_files(path: &Path) {
        assert!(fs::read_dir(path).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        }));
    }
}
