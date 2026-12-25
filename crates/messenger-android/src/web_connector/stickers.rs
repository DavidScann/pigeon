//! Stickers from Messenger's own packs and some shared posts in encrypted chats. The message only
//! names one, and its picture or content is asked for in a way that does not tell the server who asks. See
//! `messenger_e2ee::unlinked`. Once found, a picture itself is an ordinary public file.

use super::*;
use messenger_e2ee::media::through_relay;
use messenger_e2ee::unlinked::{Found, Sealed, Stock, Trouble, sticker_name};
use messenger_protocol::link_card;
use messenger_protocol::web_session::catalog::{Query, answer_data};
use rand::rngs::OsRng;

/// How long the address of a shared post's picture is used before the post is asked for again.
const CARD_SECS: u64 = 30 * 60;

impl Shared {
    /// Where the picture of the sticker in a saved descriptor is, for one that has no file of
    /// its own.
    pub(crate) fn named_sticker(&self, payload: &[u8]) -> Option<String> {
        self.unlinked_address(&self.unlinked, "sticker", sticker_name(payload)?, |sealed, answer, _| sealed.open(answer))
    }

    /// Asks for what a shared post shows, gives that to `learn` and returns the address of its
    /// picture, which is empty when it has none. A post asked for a moment ago is not asked for
    /// again. `learn` gets nothing when the post is no longer there.
    pub(super) fn named_card(&self, reference: &str, mut learn: impl FnMut(Option<link_card::Card>)) -> Option<String> {
        let asked = link_card::asked_with(reference)?;
        self.unlinked_address(&self.unlinked_cards, "shared post", &asked, |sealed, answer, now| {
            let content = sealed.open_card(answer).inspect_err(|trouble| if *trouble == Trouble::Gone { learn(None) })?;
            let (card, address) = link_card::content(&content).ok_or(Trouble::Nothing)?;
            learn(Some(card));
            Ok(Found { address, ends: now + CARD_SECS })
        })
    }

    fn unlinked_address(&self, stock_of: &Mutex<Stock>, what: &str, name: &str,
        open: impl FnOnce(Sealed, &[u8], u64) -> Result<Found, Trouble>) -> Option<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let sealed = {
            // Held while tokens are bought, so that a chat full of stickers buys them once.
            let mut stock = lock(stock_of);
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
        match sealed.and_then(|sealed| { let answer = through_relay(&sealed)?; open(sealed, &answer, now) }) {
            Ok(found) => {
                lock(stock_of).learn(name, &found, now);
                Some(found.address)
            }
            Err(trouble) => {
                if !matches!(trouble, Trouble::Nothing | Trouble::Gone | Trouble::Relay(0)) {
                    lock(stock_of).refused();
                }
                lock(&self.status).e2ee.note_detail(&format!("{what}: {trouble}"));
                None
            }
        }
    }
}

/// Asks for one card with a session that gets no answer. Returns what it posted and the note left.
#[cfg(test)]
pub(crate) fn named_card_requests(shared: &Shared, thread: &str, id: &str) -> (Vec<String>, Option<String>) {
    use super::catalog;
    let server = catalog::tests::Server::default();
    let asked = server.clone();
    let _ = shared.reads.set(catalog::Reads::new(catalog::tests::session(), Box::new(move |request| asked.post(request))));
    let picture = shared.card_picture(thread, id, |_| panic!("nothing was found"), || panic!("it is no file"));
    assert!(picture.is_none());
    (server.asked().to_vec(), lock(&shared.status).e2ee.error_details.last().cloned())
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
