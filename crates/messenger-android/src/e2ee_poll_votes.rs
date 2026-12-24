//! Votes on polls of encrypted group chats as they arrive. Nothing here logs.
//!
//! A poll's key, with the hash of each option's name, is a sealed file named like the message's
//! other secret, so every path that erases that one erases it too. A vote is opened here and only
//! who chose which positions is stored. One that came before its poll waits, sealed, in the inbox.

use messenger_core::sqlite::inbox::{ChangeOutcome, HeldVote, InboxChange, InboxStore, SealedPoll};
use messenger_e2ee::{
    events::IncomingMessage,
    jid::{GROUP_SERVER, Jid, MESSENGER_SERVER},
    poll_vote::{VoteBinding, option_id},
};
use messenger_protocol::e2ee_message::{Content, PollSeal, decode_vote_choice};
use zeroize::Zeroizing;

use crate::web_connector::{self, Shared};

const VERSION: u8 = 1;
const HASH: usize = 32;

/// A poll of this batch whose votes can be opened once its row is stored.
pub(crate) struct NewPoll {
    thread: String,
    id: String,
    sealed: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for NewPoll {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NewPoll(..)")
    }
}

/// The version, the key's length and the key, then each option's hash in order.
fn encode(seal: &PollSeal) -> Option<Zeroizing<Vec<u8>>> {
    let length = u8::try_from(seal.key.len()).ok()?;
    let mut out = Zeroizing::new(Vec::with_capacity(2 + seal.key.len() + seal.names.len() * HASH));
    out.extend_from_slice(&[VERSION, length]);
    out.extend_from_slice(&seal.key);
    for name in &seal.names {
        out.extend_from_slice(&option_id(name));
    }
    Some(out)
}

/// The key and the hashes.
fn decode(sealed: &[u8]) -> Option<(&[u8], Vec<&[u8]>)> {
    let [VERSION, length, rest @ ..] = sealed else { return None };
    let (key, hashes) = rest.split_at_checked(usize::from(*length))?;
    (hashes.len() % HASH == 0).then(|| (key, hashes.chunks(HASH).collect()))
}

/// A poll of a group whose key came with it.
pub(crate) fn new_poll(message: &IncomingMessage) -> Option<NewPoll> {
    let Content::Poll(poll) = &message.content else { return None };
    let thread = message.thread_key.clone().filter(|_| message.is_group)?;
    Some(NewPoll { thread, id: message.message_id.clone(), sealed: encode(poll.seal.as_ref()?)? })
}

/// A vote of a group member. The voter is the sender the message was authenticated as; a key that
/// names another person, or another group, is refused.
pub(crate) fn vote(message: &IncomingMessage) -> Option<HeldVote> {
    let Content::PollVote(vote) = &message.content else { return None };
    let thread = message.thread_key.clone().filter(|_| message.is_group)?;
    let voter = message.sender.user.clone();
    if let Some(named) = &vote.poll.remote_jid {
        let named = Jid::parse(named).ok()?;
        let theirs = match named.server.as_str() {
            MESSENGER_SERVER => named.user == voter,
            GROUP_SERVER => named.user == thread,
            _ => false,
        };
        if !theirs {
            return None;
        }
    }
    Some(HeldVote { thread_id: thread, poll_id: vote.poll.id.clone()?, vote_id: message.message_id.clone(),
        voter_id: voter, payload: vote.payload.clone(), iv: vote.iv })
}

/// Opens one vote against its poll and keeps the choice, or has it wait for the poll. A vote that
/// does not open or names an option the poll does not have is dropped whole. True when the counted
/// votes changed. An inbox that refuses the identifiers or the write loses only the vote.
fn count_one(shared: &Shared, store: &mut InboxStore, account: &str, vote: &HeldVote) -> bool {
    let author = match store.sealed_poll(account, &vote.thread_id, &vote.poll_id) {
        Ok(SealedPoll::Open { author }) => author,
        Ok(SealedPoll::Absent) => {
            let _ = store.hold_vote(account, vote);
            return false;
        }
        Ok(SealedPoll::Refused) | Err(_) => return false,
    };
    let Some(sealed) = shared.descriptor(&vote.poll_id).and_then(|file| file.read().ok().flatten()) else { return false };
    let Some((key, hashes)) = decode(&sealed) else { return false };
    let binding = VoteBinding { poll_id: &vote.poll_id, author: &author, voter: &vote.voter_id, vote_id: &vote.vote_id };
    let Some(choice) = binding.open(key, &vote.iv, &vote.payload).and_then(|plain| decode_vote_choice(&plain)) else {
        return false;
    };
    let positions: Option<Vec<u8>> = choice.selected.iter()
        .map(|chosen| hashes.iter().position(|hash| *hash == chosen).and_then(|at| u8::try_from(at).ok()))
        .collect();
    let Some(positions) = positions else { return false };
    store.store_sealed_vote(account, &vote.thread_id, &vote.poll_id, &vote.voter_id, choice.at_ms, &positions)
        .unwrap_or(false)
}

/// Keeps the keys of the polls a batch stored, then counts the batch's votes and those that waited
/// for these polls. Call after the batch's rows and words are saved, without the write lock. True
/// when what a chat shows changed.
pub(crate) fn count(shared: &Shared, store: &mut InboxStore, account: &str, polls: &[NewPoll], votes: &[HeldVote],
    changes: &[InboxChange], outcomes: &[ChangeOutcome]) -> bool {
    if polls.is_empty() && votes.is_empty() {
        return false;
    }
    let _writer = web_connector::inbox_write_lock();
    let mut changed = false;
    for poll in polls {
        // Only a row this batch stored: an ID is the sender's to choose, and must not replace the
        // key of a poll that is already here.
        let stored = changes.iter().zip(outcomes).any(|(change, outcome)| *outcome == ChangeOutcome::Applied
            && matches!(change, InboxChange::Attachment { message, .. } if message.id == poll.id));
        if !stored || !store.message_detail(&poll.id).is_ok_and(|detail| detail.poll_text.is_some())
            || shared.save_descriptor(store, &poll.id, &poll.sealed).is_err()
            || !store.keep_sealed_poll(account, &poll.thread, &poll.id).unwrap_or(false)
        {
            continue;
        }
        // It now shows its counts.
        changed = true;
        for held in store.take_held_votes(account, &poll.thread, &poll.id).unwrap_or_default() {
            count_one(shared, store, account, &held);
        }
    }
    for vote in votes {
        changed |= count_one(shared, store, account, vote);
    }
    changed
}
