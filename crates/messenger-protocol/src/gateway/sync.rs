//! Sync-database queries: the payload of type-1 and type-2 LightSpeed
//! requests, sent as the first data frame of a persistent gateway stream.
//!
//! Facts taken from the protocol reference (see `docs/web-session-connector.md`):
//!
//! - The query is `{"database", "last_applied_cursor", "sync_params",
//!   "epoch_id", "version", "failure_count": null}`. `version` is the
//!   bootstrap LightSpeed version as a bare number (unlike a task batch's
//!   string `version_id`). `data_trace_id` exists but is never sent.
//! - A database is in one of two modes. In params mode the request type is 1,
//!   `sync_params` holds a JSON document serialised as a string, and
//!   `last_applied_cursor` is null. In cursor mode the type is 2,
//!   `last_applied_cursor` holds the stored cursor (or null), and
//!   `sync_params` is null.
//! - `sync_params` is chosen by sync channel: mailbox (1) uses the bootstrap
//!   `LSPlatformMessengerSyncParams.mailbox`, contact (2) uses `.contact`, and
//!   anything else uses `.e2ee`.
//! - Starting state: database 1 is cursor mode on the mailbox channel,
//!   database 2 is params mode on the contact channel, and database 95 is
//!   cursor mode on the contact channel. The reference also syncs 104 on
//!   connect, which is outside this slice.
//! - Each response carries a first-block sync transaction with the next
//!   cursor and the mode to use next. The client keeps querying the same
//!   stream until the next cursor is empty, `dummy_cursor`, or equal to the
//!   current or previous cursor.

use super::{
    json::JsonObject,
    request::{RequestError, RequestType},
};
use std::fmt;

pub const DATABASE_MAILBOX: i64 = 1;
pub const DATABASE_CONTACTS: i64 = 2;
/// Synced at start with the contact channel; its purpose is not named here.
pub const DATABASE_95: i64 = 95;
pub const INITIAL_DATABASES: [i64; 3] = [DATABASE_MAILBOX, DATABASE_CONTACTS, DATABASE_95];
const MAX_TOKEN_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncChannel {
    Mailbox,
    Contact,
}

impl SyncChannel {
    pub fn code(self) -> i64 {
        match self {
            Self::Mailbox => 1,
            Self::Contact => 2,
        }
    }

    /// Other values select the e2ee parameters.
    pub fn from_code(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::Mailbox),
            2 => Some(Self::Contact),
            _ => None,
        }
    }
}

/// `LSPlatformMessengerSyncParams` from the bootstrap page. Each value is an
/// opaque JSON document kept as a string.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncParams {
    pub mailbox: String,
    pub contact: String,
    pub e2ee: String,
}

impl SyncParams {
    fn for_channel(&self, channel: Option<SyncChannel>) -> &str {
        match channel {
            Some(SyncChannel::Mailbox) => &self.mailbox,
            Some(SyncChannel::Contact) => &self.contact,
            None => &self.e2ee,
        }
    }
}

/// Where one database's sync stands. Cursors are opaque server tokens, so
/// `Debug` hides them.
#[derive(Clone, PartialEq, Eq)]
pub struct DatabaseSync {
    pub database: i64,
    pub last_applied_cursor: Option<String>,
    pub send_sync_params: bool,
    pub sync_channel: Option<SyncChannel>,
}

impl fmt::Debug for DatabaseSync {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseSync")
            .field("database", &self.database)
            .field("has_cursor", &self.last_applied_cursor.is_some())
            .field("send_sync_params", &self.send_sync_params)
            .field("sync_channel", &self.sync_channel)
            .finish()
    }
}

/// A built query: the request type and the inner payload for the envelope.
#[derive(Clone, PartialEq, Eq)]
pub struct DatabaseQuery {
    pub kind: RequestType,
    pub payload: String,
}

impl fmt::Debug for DatabaseQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DatabaseQuery")
            .field("kind", &self.kind)
            .field("bytes", &self.payload.len())
            .finish()
    }
}

impl DatabaseSync {
    /// Starting state for databases 1, 2 and 95, before any cursor is known.
    pub fn initial(database: i64) -> Option<Self> {
        let (send_sync_params, channel) = match database {
            DATABASE_MAILBOX => (false, SyncChannel::Mailbox),
            DATABASE_CONTACTS => (true, SyncChannel::Contact),
            DATABASE_95 => (false, SyncChannel::Contact),
            _ => return None,
        };
        Some(Self {
            database,
            last_applied_cursor: None,
            send_sync_params,
            sync_channel: Some(channel),
        })
    }

    /// Build the next query for this database.
    pub fn query(
        &self,
        params: &SyncParams,
        epoch_id: i64,
        version: i64,
    ) -> Result<DatabaseQuery, RequestError> {
        if self.database <= 0 {
            return Err(RequestError::InvalidField("database"));
        }
        if epoch_id <= 0 {
            return Err(RequestError::InvalidField("epoch_id"));
        }
        if version <= 0 {
            return Err(RequestError::InvalidField("version"));
        }
        let (kind, cursor, sync_params) = if self.send_sync_params {
            (
                RequestType::SyncWithParams,
                None,
                Some(params.for_channel(self.sync_channel)),
            )
        } else {
            (
                RequestType::SyncWithCursor,
                self.last_applied_cursor.as_deref(),
                None,
            )
        };
        if cursor
            .or(sync_params)
            .is_some_and(|value| value.len() > MAX_TOKEN_BYTES)
        {
            return Err(RequestError::InvalidField("sync token"));
        }
        let payload = JsonObject::new()
            .int("database", self.database)
            .optional_string("last_applied_cursor", cursor)
            .optional_string("sync_params", sync_params)
            .int("epoch_id", epoch_id)
            .int("version", version)
            .null("failure_count")
            .finish();
        Ok(DatabaseQuery { kind, payload })
    }

    /// Record a sync transaction from a response and say whether to query
    /// again on the same stream. `current` and `next` are the block's cursors;
    /// `sync_channel` is its raw channel code. A real next cursor is stored
    /// even when paging stops, so the next connection resumes from it.
    pub fn advance(
        &mut self,
        current: &str,
        next: &str,
        send_sync_params: bool,
        sync_channel: i64,
    ) -> bool {
        if next.is_empty() || next == "dummy_cursor" {
            return false;
        }
        let previous = self.last_applied_cursor.as_deref().unwrap_or("");
        let more = next != current && next != previous;
        self.last_applied_cursor = Some(next.to_owned());
        self.send_sync_params = send_sync_params;
        self.sync_channel = SyncChannel::from_code(sync_channel);
        more
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> SyncParams {
        SyncParams {
            mailbox: r#"{"m":1}"#.into(),
            contact: r#"{"locale":"en_US"}"#.into(),
            e2ee: r#"{"e":1}"#.into(),
        }
    }

    #[test]
    fn gateway_initial_database_queries() {
        let queries: Vec<_> = INITIAL_DATABASES
            .iter()
            .map(|db| {
                DatabaseSync::initial(*db)
                    .unwrap()
                    .query(&params(), 42, 9001)
                    .unwrap()
            })
            .collect();
        assert_eq!(queries[0].kind, RequestType::SyncWithCursor);
        assert_eq!(
            queries[0].payload,
            r#"{"database":1,"last_applied_cursor":null,"sync_params":null,"epoch_id":42,"version":9001,"failure_count":null}"#
        );
        assert_eq!(queries[1].kind, RequestType::SyncWithParams);
        assert_eq!(
            queries[1].payload,
            concat!(
                r#"{"database":2,"last_applied_cursor":null,"sync_params":"{\"locale\":\"en_US\"}","#,
                r#""epoch_id":42,"version":9001,"failure_count":null}"#
            )
        );
        assert_eq!(queries[2].kind, RequestType::SyncWithCursor);
        assert!(
            queries[2]
                .payload
                .starts_with(r#"{"database":95,"last_applied_cursor":null,"sync_params":null,"#)
        );
        assert!(DatabaseSync::initial(104).is_none());
    }

    #[test]
    fn gateway_cursor_and_channel_selection() {
        let mut db = DatabaseSync::initial(DATABASE_MAILBOX).unwrap();
        db.last_applied_cursor = Some("CURSOR_SENTINEL".into());
        let query = db.query(&params(), 1, 2).unwrap();
        assert!(
            query
                .payload
                .contains(r#""last_applied_cursor":"CURSOR_SENTINEL","sync_params":null"#)
        );
        assert!(!format!("{db:?} {query:?}").contains("CURSOR_SENTINEL"));
        // Params mode ignores the cursor and picks parameters by channel.
        db.send_sync_params = true;
        assert!(
            db.query(&params(), 1, 2)
                .unwrap()
                .payload
                .contains(r#""last_applied_cursor":null,"sync_params":"{\"m\":1}""#)
        );
        db.sync_channel = None;
        assert!(
            db.query(&params(), 1, 2)
                .unwrap()
                .payload
                .contains(r#""sync_params":"{\"e\":1}""#)
        );
        assert_eq!(
            db.query(&params(), 0, 2),
            Err(RequestError::InvalidField("epoch_id"))
        );
        assert_eq!(
            db.query(&params(), 1, 0),
            Err(RequestError::InvalidField("version"))
        );
    }

    #[test]
    fn gateway_sync_advance_stops_on_terminal_cursors() {
        let mut db = DatabaseSync::initial(DATABASE_MAILBOX).unwrap();
        assert!(!db.advance("a", "", true, 2));
        assert!(!db.advance("a", "dummy_cursor", true, 2));
        assert_eq!(
            (db.last_applied_cursor.as_deref(), db.send_sync_params),
            (None, false)
        );
        // Caught up: nothing more to fetch, but the cursor is kept.
        assert!(!db.advance("a", "a", false, 1));
        assert_eq!(db.last_applied_cursor.as_deref(), Some("a"));
        assert!(db.advance("a", "b", true, 2));
        assert_eq!(db.last_applied_cursor.as_deref(), Some("b"));
        assert_eq!(
            (db.send_sync_params, db.sync_channel),
            (true, Some(SyncChannel::Contact))
        );
        // The server handed back the cursor we sent: stop.
        assert!(!db.advance("c", "b", true, 2));
        assert!(db.advance("c", "d", false, 7));
        assert_eq!(db.sync_channel, None);
    }
}
