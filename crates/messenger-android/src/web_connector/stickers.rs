//! Stickers from Messenger's own packs in encrypted chats. The message only names one, and its
//! picture is asked for in a way that does not tell the server who asks. See
//! `messenger_e2ee::unlinked`. Once it is found, the picture itself is an ordinary public file.

use super::*;
use messenger_e2ee::media::through_relay;
use messenger_e2ee::unlinked::{Trouble, sticker_name};
use messenger_protocol::web_session::catalog::{Query, answer_data};
use rand::rngs::OsRng;

impl Shared {
    /// Where the picture of the sticker in a saved descriptor is, for one that has no file of
    /// its own.
    pub(crate) fn named_sticker(&self, payload: &[u8]) -> Option<String> {
        let name = sticker_name(payload)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let sealed = {
            // Held while tokens are bought, so that a chat full of stickers buys them once.
            let mut stock = lock(&self.unlinked);
            if let Some(address) = stock.known(name, now) {
                return Some(address);
            }
            stock.request(&mut |doc_id, friendly_name, variables| {
                answer_data(&self.ask(&Query { doc_id, friendly_name, variables: variables.to_string() })?)
            }, name, now, &mut OsRng)
        };
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        match sealed.and_then(|sealed| { let answer = through_relay(&sealed)?; sealed.open(&answer) }) {
            Ok(found) => {
                lock(&self.unlinked).learn(name, &found, now);
                Some(found.address)
            }
            Err(trouble) => {
                if !matches!(trouble, Trouble::Nothing | Trouble::Relay(0)) {
                    lock(&self.unlinked).refused();
                }
                lock(&self.status).e2ee.note_detail(&format!("sticker: {trouble}"));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::catalog::{self, tests::Server};
    use super::*;
    use messenger_protocol::e2ee_message::wire::Writer;

    /// Up to the relay, which no test reaches: the signed-in requests never say what for.
    #[test]
    fn a_sticker_is_never_named_in_a_request_of_the_session() {
        let shared = Shared::new(true);
        let server = Server::default();
        let asked = server.clone();
        let _ = shared.reads.set(catalog::Reads::new(catalog::tests::session(), Box::new(move |request| asked.post(request))));
        let (mut extra, mut sticker) = (Writer::new(), Writer::new());
        extra.string(9, "a label");
        sticker.message(2, &extra);
        assert_eq!(shared.named_sticker(&sticker.finish()), None);
        assert!(server.asked().is_empty(), "one that names nothing asks for nothing");
        let (mut extra, mut sticker) = (Writer::new(), Writer::new());
        extra.string(8, "SECRETSTICKER");
        sticker.message(2, &extra);
        assert_eq!(shared.named_sticker(&sticker.finish()), None);
        let asked = server.asked();
        assert_eq!(asked.len(), 1);
        assert!(!asked[0].contains("SECRETSTICKER"));
        assert!(lock(&shared.status).e2ee.error_details.iter().any(|line| line == "sticker: no token terms"));
    }
}
