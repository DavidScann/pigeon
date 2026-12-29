//! Opens a call that goes on in this process, for the apps with Java and those without.

use crate::{e2ee_connector::load_state, e2ee_store::EncryptedFileStore};
use messenger_call::{live::Live, session::Myself};
use std::path::Path;

/// Who calls or is called, and with what.
pub(crate) struct Between<'a> {
    /// Where the inbox is, and beside it what this device knows of encrypted chats.
    pub(crate) directory: &'a Path,
    pub(crate) account: &'a str,
    pub(crate) data_key: &'a [u8],
    pub(crate) cookies: &'a str,
    pub(crate) peer: &'a str,
}

/// This device as encrypted chats know it, with what they know of the other person's.
fn myself(of: &Between<'_>) -> Option<Myself> {
    let store = EncryptedFileStore::new(of.directory, of.account, of.data_key).ok()?;
    let state = load_state(&store, of.account.parse().ok()?).ok()??;
    Some(Myself {
        account: of.account.to_owned(),
        device: state.wa_device_id()?.into(),
        identity: state.identity().clone(),
        known: state.remote_identities(of.peer),
    })
}

/// Goes into the call of a group, which is the peer here, or begins one. Nothing when this device cannot. Reads a file.
#[cfg_attr(not(feature = "calls"), expect(dead_code, reason = "Android asks for it once it shows such a call"))]
pub(crate) fn enter(between: &Between<'_>, video: bool) -> Option<Live> {
    Live::enter(between.cookies, myself(between)?, between.peer.to_owned(), video).ok()
}

/// Waits for the person, who calls already, or calls them, with the camera on or not. Nothing when this device cannot.
/// Reads a file.
pub(crate) fn open(between: &Between<'_>, calls: Option<bool>) -> Option<Live> {
    let (me, peer) = (myself(between)?, between.peer.to_owned());
    match calls {
        Some(video) => Live::call(between.cookies, me, peer, video),
        None => Live::listen(between.cookies, me, peer),
    }.ok()
}
