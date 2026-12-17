//! Serializable local outbox state, separate from the demonstration ChatStore.
//!
//! This module performs no storage, authentication, or network operations.
//! `Accepted` records a caller-supplied adapter result, never delivery/read status.
//! Restore the latest accepted snapshot: rollback/fork safety and persisting an
//! attempt before an external side effect require a storage coordinator.

use crate::{ThreadId, MAX_MESSAGE_CHARS};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fmt};

const VERSION: u32 = 1;
const MAX_KEY_CHARS: usize = 256;
const MAX_NOTE_CHARS: usize = 1024;

/// Unique within one outbox history; retain its counter across serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AttemptToken(u64);

impl AttemptToken {
    pub fn value(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutboxState {
    Queued {
        not_before_ms: u64,
    },
    InFlight {},
    /// An opaque adapter result; it does not establish Messenger delivery.
    Accepted {
        receipt: String,
    },
    Failed {
        reason: String,
    },
}

/// Entries are exposed by immutable reference; mutations go through Outbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboxEntry {
    pub account: String,
    pub operation_id: String,
    pub thread_id: ThreadId,
    pub body: String,
    pub state: OutboxState,
    pub last_attempt: Option<AttemptToken>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueResult {
    Enqueued,
    AlreadyPresent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptanceResult {
    Applied,
    AlreadyApplied,
}

#[derive(Debug)]
pub enum OutboxError {
    InvalidField(&'static str),
    ConflictingOperation,
    UnknownOperation,
    NotEligible,
    StaleAttempt,
    InvalidTransition,
    CounterExhausted,
    UnsupportedVersion(u32),
    Json(serde_json::Error),
}

impl fmt::Display for OutboxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidField(field) => write!(formatter, "Invalid outbox {field}"),
            Self::ConflictingOperation => formatter.write_str("Operation ID has another payload"),
            Self::UnknownOperation => formatter.write_str("Outbox operation does not exist"),
            Self::NotEligible => formatter.write_str("Outbox operation is not eligible"),
            Self::StaleAttempt => formatter.write_str("Outbox attempt is stale"),
            Self::InvalidTransition => formatter.write_str("Invalid outbox state transition"),
            Self::CounterExhausted => formatter.write_str("Outbox attempt counter exhausted"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "Unsupported outbox version {version}")
            }
            Self::Json(error) => write!(formatter, "Outbox snapshot: {error}"),
        }
    }
}

impl std::error::Error for OutboxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for OutboxError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

/// Insertion order is retained, including across snapshot recovery.
/// Keys, receipts, and failure reasons must be non-secret opaque metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outbox {
    entries: Vec<OutboxEntry>,
    next_attempt: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    next_attempt: u64,
    entries: Vec<OutboxEntry>,
}

impl Default for Outbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Outbox {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_attempt: 1,
        }
    }

    pub fn entries(&self) -> &[OutboxEntry] {
        &self.entries
    }

    pub fn entry(&self, account: &str, operation_id: &str) -> Option<&OutboxEntry> {
        self.entries
            .iter()
            .find(|entry| entry.account == account && entry.operation_id == operation_id)
    }

    /// Idempotency is scoped to account + operation ID and normalized payload.
    /// Terminal entries are retained, so the same key cannot enqueue new work.
    pub fn enqueue(
        &mut self,
        account: &str,
        operation_id: &str,
        thread_id: ThreadId,
        body: &str,
    ) -> Result<EnqueueResult, OutboxError> {
        validate_key(account, "account")?;
        validate_key(operation_id, "operation ID")?;
        let body = body.trim();
        validate_payload(thread_id, body)?;
        if let Some(entry) = self.entry(account, operation_id) {
            return if entry.thread_id == thread_id && entry.body == body {
                Ok(EnqueueResult::AlreadyPresent)
            } else {
                Err(OutboxError::ConflictingOperation)
            };
        }
        self.entries.push(OutboxEntry {
            account: account.to_owned(),
            operation_id: operation_id.to_owned(),
            thread_id,
            body: body.to_owned(),
            state: OutboxState::Queued { not_before_ms: 0 },
            last_attempt: None,
        });
        Ok(EnqueueResult::Enqueued)
    }

    /// Eligible entries for this account in insertion order, without mutation.
    pub fn eligible(&self, account: &str, now_ms: u64) -> Vec<&OutboxEntry> {
        self.entries
            .iter()
            .filter(|entry| {
                entry.account == account
                    && matches!(entry.state, OutboxState::Queued { not_before_ms } if not_before_ms <= now_ms)
            })
            .collect()
    }

    /// Allocate a token before invoking an adapter. A future storage coordinator
    /// must persist this state before allowing the external side effect.
    pub fn begin_attempt(
        &mut self,
        account: &str,
        operation_id: &str,
        now_ms: u64,
    ) -> Result<AttemptToken, OutboxError> {
        let index = self.index(account, operation_id)?;
        if !matches!(self.entries[index].state, OutboxState::Queued { not_before_ms } if not_before_ms <= now_ms)
        {
            return Err(OutboxError::NotEligible);
        }
        let following = self
            .next_attempt
            .checked_add(1)
            .ok_or(OutboxError::CounterExhausted)?;
        let token = AttemptToken(self.next_attempt);
        self.entries[index].last_attempt = Some(token);
        self.entries[index].state = OutboxState::InFlight {};
        self.next_attempt = following;
        Ok(token)
    }

    pub fn retry(
        &mut self,
        account: &str,
        operation_id: &str,
        token: AttemptToken,
        not_before_ms: u64,
    ) -> Result<(), OutboxError> {
        let entry = self.in_flight(account, operation_id, token)?;
        entry.state = OutboxState::Queued { not_before_ms };
        Ok(())
    }

    pub fn fail(
        &mut self,
        account: &str,
        operation_id: &str,
        token: AttemptToken,
        reason: &str,
    ) -> Result<(), OutboxError> {
        validate_note(reason, "failure reason")?;
        let entry = self.in_flight(account, operation_id, token)?;
        entry.state = OutboxState::Failed {
            reason: reason.to_owned(),
        };
        Ok(())
    }

    /// Equal repeated acceptance is harmless. A conflicting receipt, stale
    /// token, or completion of queued/failed work leaves the outbox untouched.
    pub fn accept(
        &mut self,
        account: &str,
        operation_id: &str,
        token: AttemptToken,
        receipt: &str,
    ) -> Result<AcceptanceResult, OutboxError> {
        validate_note(receipt, "receipt")?;
        let index = self.index(account, operation_id)?;
        let entry = &mut self.entries[index];
        if entry.last_attempt != Some(token) {
            return Err(OutboxError::StaleAttempt);
        }
        match &entry.state {
            OutboxState::Accepted { receipt: previous } if previous == receipt => {
                Ok(AcceptanceResult::AlreadyApplied)
            }
            OutboxState::InFlight {} => {
                entry.state = OutboxState::Accepted {
                    receipt: receipt.to_owned(),
                };
                Ok(AcceptanceResult::Applied)
            }
            _ => Err(OutboxError::InvalidTransition),
        }
    }

    pub fn to_snapshot_json(&self) -> Result<Vec<u8>, OutboxError> {
        self.validate()?;
        Ok(serde_json::to_vec(&Snapshot {
            version: VERSION,
            next_attempt: self.next_attempt,
            entries: self.entries.clone(),
        })?)
    }

    /// Validate the complete snapshot, then recover interrupted attempts as
    /// immediately eligible work. Operation order and token high-water mark
    /// survive; a late completion from the interrupted attempt is rejected.
    /// This does not provide crash durability or protection against rollback.
    pub fn from_snapshot_json(bytes: &[u8]) -> Result<Self, OutboxError> {
        let snapshot: Snapshot = serde_json::from_slice(bytes)?;
        if snapshot.version != VERSION {
            return Err(OutboxError::UnsupportedVersion(snapshot.version));
        }
        let mut outbox = Self {
            entries: snapshot.entries,
            next_attempt: snapshot.next_attempt,
        };
        outbox.validate()?;
        for entry in &mut outbox.entries {
            if matches!(entry.state, OutboxState::InFlight {}) {
                entry.state = OutboxState::Queued { not_before_ms: 0 };
            }
        }
        Ok(outbox)
    }

    fn index(&self, account: &str, operation_id: &str) -> Result<usize, OutboxError> {
        self.entries
            .iter()
            .position(|entry| entry.account == account && entry.operation_id == operation_id)
            .ok_or(OutboxError::UnknownOperation)
    }

    fn in_flight(
        &mut self,
        account: &str,
        operation_id: &str,
        token: AttemptToken,
    ) -> Result<&mut OutboxEntry, OutboxError> {
        let index = self.index(account, operation_id)?;
        let entry = &mut self.entries[index];
        if entry.last_attempt != Some(token) {
            return Err(OutboxError::StaleAttempt);
        }
        if !matches!(entry.state, OutboxState::InFlight {}) {
            return Err(OutboxError::InvalidTransition);
        }
        Ok(entry)
    }

    fn validate(&self) -> Result<(), OutboxError> {
        if self.next_attempt == 0 {
            return Err(OutboxError::InvalidField("next attempt"));
        }
        let mut keys = HashSet::new();
        let mut tokens = HashSet::new();
        for entry in &self.entries {
            validate_key(&entry.account, "account")?;
            validate_key(&entry.operation_id, "operation ID")?;
            validate_payload(entry.thread_id, &entry.body)?;
            if !keys.insert((&entry.account, &entry.operation_id)) {
                return Err(OutboxError::InvalidField("duplicate operation"));
            }
            if let Some(token) = entry.last_attempt {
                if token.0 == 0 || token.0 >= self.next_attempt || !tokens.insert(token) {
                    return Err(OutboxError::InvalidField("attempt token"));
                }
            } else if !matches!(entry.state, OutboxState::Queued { .. }) {
                return Err(OutboxError::InvalidField("missing attempt token"));
            }
            match &entry.state {
                OutboxState::Accepted { receipt } => validate_note(receipt, "receipt")?,
                OutboxState::Failed { reason } => validate_note(reason, "failure reason")?,
                _ => {}
            }
        }
        Ok(())
    }
}

fn validate_key(value: &str, field: &'static str) -> Result<(), OutboxError> {
    if value.is_empty()
        || value.chars().count() > MAX_KEY_CHARS
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(OutboxError::InvalidField(field));
    }
    Ok(())
}

fn validate_payload(thread_id: ThreadId, body: &str) -> Result<(), OutboxError> {
    if thread_id == 0 {
        return Err(OutboxError::InvalidField("thread ID"));
    }
    if body.is_empty() || body.trim() != body || body.chars().count() > MAX_MESSAGE_CHARS {
        return Err(OutboxError::InvalidField("message body"));
    }
    Ok(())
}

fn validate_note(value: &str, field: &'static str) -> Result<(), OutboxError> {
    if value.trim().is_empty()
        || value.chars().count() > MAX_NOTE_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(OutboxError::InvalidField(field));
    }
    Ok(())
}
