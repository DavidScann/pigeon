//! Writes the recorder's table to the app's private files, for one read-only check. Built only
//! with `shape-recorder`.
//!
//! A thread of its own does the writing, so that no answer waits for the disk. It writes at most
//! once every five seconds, and once more when its connection closes. A failed write is left for
//! the next turn and nothing else hears of it.

use messenger_protocol::lightspeed::shape::{self, Table};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const FILE: &str = "shape.tsv";
const TEMPORARY: &str = "shape.tsv.tmp";
const EVERY: Duration = Duration::from_secs(5);

/// What was last written, and when. Shared by all connections; holding it also keeps two
/// writers off the temporary file.
struct Written {
    changes: u64,
    at: Option<Instant>,
}

static WRITTEN: Mutex<Written> = Mutex::new(Written { changes: 0, at: None });

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lives as long as one connection. Dropping it asks for the last write and does not wait.
pub(super) struct Recording {
    open: Option<mpsc::Sender<()>>,
    writer: Option<JoinHandle<()>>,
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.open.take();
    }
}

/// Start writing `shape.tsv` beside `inbox`.
pub(super) fn start(inbox: &Path) -> Recording {
    let (open, closed) = mpsc::channel::<()>();
    let directory: Option<PathBuf> = inbox.parent().map(Path::to_path_buf);
    let writer = directory.and_then(|directory| {
        std::thread::Builder::new()
            .name("shape-file".into())
            .spawn(move || {
                loop {
                    let closing = !matches!(closed.recv_timeout(EVERY), Err(mpsc::RecvTimeoutError::Timeout));
                    write_news(&directory, &shape::table, &WRITTEN, Instant::now(), closing);
                    if closing {
                        break;
                    }
                }
            })
            .ok()
    });
    Recording { open: Some(open), writer }
}

/// Write the table if it has news. Unless `closing`, not within five seconds of the last write.
fn write_news<'a>(
    directory: &Path,
    table: &dyn Fn() -> MutexGuard<'a, Table>,
    written: &Mutex<Written>,
    now: Instant,
    closing: bool,
) {
    let mut written = lock(written);
    if !closing && written.at.is_some_and(|at| now.saturating_duration_since(at) < EVERY) {
        return;
    }
    // The table is let go before the disk is touched: the connector must not wait for it.
    let (changes, text) = {
        let table = table();
        if table.changes() == written.changes {
            return;
        }
        (table.changes(), table.render())
    };
    written.at = Some(now);
    let _ = write_named(directory, "scripts.txt", &shape::scripts());
    if write_whole(directory, &text).is_ok() {
        written.changes = changes;
    }
}

/// Replace the file whole, through a temporary one that only the app can read.
fn write_whole(directory: &Path, text: &str) -> io::Result<()> {
    let temporary = directory.join(TEMPORARY);
    // One left by an earlier process may have other rights.
    let _ = fs::remove_file(&temporary);
    let result = (|| {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(text.as_bytes())?;
        drop(file);
        fs::rename(&temporary, directory.join(FILE))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests;

/// Replace a second file whole, as [`write_whole`] does.
fn write_named(directory: &Path, name: &str, text: &str) -> io::Result<()> {
    let temporary = directory.join(format!("{name}.tmp"));
    let _ = fs::remove_file(&temporary);
    let result = (|| {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(text.as_bytes())?;
        drop(file);
        fs::rename(&temporary, directory.join(name))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
