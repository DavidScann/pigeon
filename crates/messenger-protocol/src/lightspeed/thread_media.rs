//! What the answer to a request for a chat's attachments is allowed to give: that chat's
//! attachment rows and their buttons, and nothing else.
//!
//! **Unverified on a live account.** The procedures the server answers with are not known, so
//! the rows are the ones a sync already carries. A message, thread, range or any other row in
//! the answer is left out here, and the caller must not apply the answer in any other way. The
//! procedure names are kept so that a live check can tell what the answer held.

use super::{AttachmentCta, AttachmentRef, ProcedureCall, Record, procedure};
use std::{collections::BTreeSet, fmt};

/// Local caps, not protocol limits.
pub const MAX_MEDIA_ROWS: usize = 500;
const MAX_PROCEDURES: usize = 32;
const MAX_PROCEDURE_BYTES: usize = 80;

#[derive(Clone, PartialEq, Default)]
pub struct ThreadMediaPage {
    /// This chat's attachment rows, in server order.
    pub rows: Vec<AttachmentRef>,
    pub buttons: Vec<AttachmentCta>,
    /// The distinct procedure names of the whole answer. Server code names, never content.
    pub procedures: Vec<String>,
    /// Attachment rows of another chat, or naming none.
    pub other_chat: usize,
    /// Attachment rows that could not be read.
    pub unreadable: usize,
    /// Calls of procedures this code does not know.
    pub strange: usize,
}

impl ThreadMediaPage {
    /// The answer gave nothing of this chat, yet held something that could not be told. Whether
    /// the list has ended is then not known.
    pub fn puzzling(&self) -> bool {
        self.rows.is_empty() && self.unreadable + self.other_chat + self.strange > 0
    }
}

impl fmt::Debug for ThreadMediaPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadMediaPage")
            .field("rows", &self.rows.len())
            .field("buttons", &self.buttons.len())
            .field("procedures", &self.procedures.len())
            .field("other_chat", &self.other_chat)
            .field("unreadable", &self.unreadable)
            .field("strange", &self.strange)
            .finish()
    }
}

fn attaches(name: &str) -> bool {
    [
        procedure::INSERT_ATTACHMENT,
        procedure::INSERT_BLOB_ATTACHMENT,
        procedure::INSERT_STICKER_ATTACHMENT,
        procedure::INSERT_XMA_ATTACHMENT,
    ]
    .contains(&name)
}

/// A procedure name as it may be logged.
fn loggable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PROCEDURE_BYTES
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The rows of chat `thread_key`. Each call is read on its own, so a row of an unexpected shape
/// costs only itself.
pub fn thread_media_page(calls: &[ProcedureCall], thread_key: i64) -> ThreadMediaPage {
    let mut page = ThreadMediaPage::default();
    let mut names = BTreeSet::new();
    for call in calls {
        if names.len() < MAX_PROCEDURES && loggable(&call.name) {
            names.insert(call.name.as_str());
        }
        match Record::from_call(call) {
            Ok(Record::Attachment(row)) if row.thread_key == Some(thread_key) => {
                if page.rows.len() < MAX_MEDIA_ROWS {
                    page.rows.push(row);
                }
            }
            Ok(Record::Attachment(_)) => page.other_chat += 1,
            Ok(Record::AttachmentCta(button)) if button.thread_key == thread_key => {
                if page.buttons.len() < MAX_MEDIA_ROWS {
                    page.buttons.push(button);
                }
            }
            Err(_) if attaches(&call.name) => page.unreadable += 1,
            Ok(Record::Unhandled { .. }) | Err(_) => page.strange += 1,
            _ => {}
        }
    }
    page.procedures = names.into_iter().map(str::to_owned).collect();
    page
}
