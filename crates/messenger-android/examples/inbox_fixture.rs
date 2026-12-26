//! Synthetic, offline fixture builder for the Java/JNI inbox reader regression.

use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, InboxStore};
use std::{error::Error, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(1).ok_or("database path is required")?;
    let message = |id: &str, body: &str, timestamp_ms| InboxMessage {
        id: id.into(),
        thread_id: "messengpui-inbox-v1:account:7:other:7:8".into(),
        sender_id: "8".into(),
        body: body.into(),
        timestamp_ms,
    };
    InboxStore::open(Path::new(&path), "7")?.apply_batch(&InboxBatch {
        account: "7".into(),
        expected_checkpoint: None,
        next_checkpoint: "seq:synthetic-inbox-reader".into(),
        messages: vec![message("mid.0001:opaque", "  hello\n\u{1f642} e\u{301}  ", 1_700_000_000_123), message("mid.peer", "body", 1)],
    })?;
    Ok(())
}
