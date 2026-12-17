//! Shared file lifecycle for app-private SQLite companions. Only an explicitly
//! requested first mutation reserves a file. Never seed a preexisting file.

use super::{StorageError, error, existing_path, reader};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{fs, io::ErrorKind, path::Path, sync::Mutex, time::Duration};

pub(super) struct Companion {
    pub suffix: &'static str,
    pub app_id: i64,
    pub schema: &'static [&'static str],
    pub schema_v2: Option<&'static [&'static str]>,
    pub set_owner: &'static str,
    pub read_owner: &'static str,
}

fn present(path: &Path) -> Result<bool, StorageError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if metadata.nlink() != 1 {
                    return Err(error(
                        "input_invalid",
                        "Expected a private local inbox file",
                    ));
                }
            }
            if !metadata.is_file() {
                return Err(error(
                    "input_invalid",
                    "Expected a regular local inbox file",
                ));
            }
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn corrupt() -> StorageError {
    error("storage_corrupt", "Invalid local inbox metadata")
}

impl Companion {
    /// A read of a missing companion returns the supplied default. For writes,
    /// validate the request against empty state before reserving the filename.
    /// A declined change can return a value without creating anything.
    pub fn read<T>(
        &self,
        path: &Path,
        account: &str,
        empty: impl FnOnce() -> T,
        read: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.run(path, account, false, || Ok(Some(empty())), read)
    }

    pub fn write<T>(
        &self,
        path: &Path,
        account: &str,
        before_create: impl FnOnce() -> Result<Option<T>, StorageError>,
        update: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.run(path, account, true, before_create, update)
    }

    fn run<T>(
        &self,
        inbox: &Path,
        account: &str,
        write: bool,
        before_create: impl FnOnce() -> Result<Option<T>, StorageError>,
        operation: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        // Keep sidecar checks, first-use reservation and commit together across
        // readers. This relies on stable files in one app process.
        static ACCESS: Mutex<()> = Mutex::new(());
        let _guard = ACCESS
            .lock()
            .map_err(|_| error("storage_error", "Local inbox data unavailable"))?;
        let mut name = inbox.as_os_str().to_owned();
        name.push(self.suffix);
        let resolved = existing_path(Path::new(&name))?;
        let path = resolved.as_path();
        let new = !present(path)?;
        if new {
            if let Some(value) = before_create()? {
                return Ok(value);
            }
            // Persist the reserved name before the first transaction. A
            // directory error after COMMIT would misreport a saved change.
            let parent = fs::File::open(path.parent().expect("canonical parent"))?;
            let mut file = fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                file.mode(0o600);
            }
            file.create_new(true).write(true).open(path)?.sync_all()?;
            parent.sync_all()?;
        }
        // The read-only preflight rejects WAL headers before even the first
        // SQLite query can create sidecars. Never seed an existing empty file.
        let mut db = if !write {
            reader::open_read_only(path)?
        } else {
            if !new {
                drop(reader::open_read_only(path)?);
            }
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW;
            let db = Connection::open_with_flags(path, flags)?;
            if db.is_readonly(rusqlite::MAIN_DB)? {
                return Err(error("storage_error", "Local inbox data is read-only"));
            }
            db.busy_timeout(Duration::from_secs(2))?;
            db.pragma_update(None, "synchronous", "FULL")?;
            db
        };
        let tx = db.transaction_with_behavior(if write {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        })?;
        if new {
            for &sql in self.schema {
                tx.execute(sql, [])?;
            }
            tx.execute(self.set_owner, [account])?;
            tx.pragma_update(None, "application_id", self.app_id)?;
            tx.pragma_update(None, "user_version", 1)?;
        }
        self.validate(&tx, account)?;
        let value = operation(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    fn validate(&self, db: &Connection, account: &str) -> Result<(), StorageError> {
        let unsupported = || error("schema_unsupported", "Unsupported local inbox data");
        let app: i64 = db.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let journal: String = db.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        if app != self.app_id || journal != "delete" {
            return Err(unsupported());
        }
        let schema = match version {
            1 => self.schema,
            2 => self.schema_v2.ok_or_else(unsupported)?,
            _ => return Err(unsupported()),
        };
        let mut statement = db.prepare("SELECT sql FROM sqlite_schema ORDER BY name")?;
        let mut rows = statement.query([])?;
        for &sql in schema {
            if rows
                .next()?
                .ok_or_else(unsupported)?
                .get_ref(0)?
                .as_str()
                .ok()
                != Some(sql)
            {
                return Err(unsupported());
            }
        }
        if rows.next()?.is_some() {
            return Err(unsupported());
        }
        let mut owners = db.prepare(self.read_owner)?;
        let mut rows = owners.query([])?;
        let owner = rows.next()?.ok_or_else(corrupt)?;
        if owner.get::<_, i64>(0)? != 1 {
            return Err(corrupt());
        }
        if owner.get_ref(1)?.as_str().map_err(|_| corrupt())? != account {
            return Err(error(
                "owner_mismatch",
                "Local inbox data belongs to another account",
            ));
        }
        if rows.next()?.is_some() {
            return Err(corrupt());
        }
        Ok(())
    }
}
