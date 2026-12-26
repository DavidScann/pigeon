//! Link cards and shared posts: what a gateway card shows, and fetching its picture.
//!
//! Showing a card never contacts the linked site. A plain chat's preview picture is fetched only
//! when its address passes the same check as every other picture, on Meta's CDN; an encrypted
//! chat's comes through the encrypted media channel. Which columns and buttons carry what is
//! taken from public definitions and is unverified against a live account.

use super::*;
use messenger_core::sqlite::inbox::{InboxReader, MAX_CARDS_PER_MESSAGE, MessageCard, ReplyExtra};
use messenger_protocol::e2ee_message::Content;
use messenger_protocol::link_card::{self, Card};
use messenger_protocol::lightspeed::{AttachmentCta, XmaCard};
use std::borrow::Cow;

/// Addresses on these hosts and their subdomains are posts on Meta's own services, so their card
/// is called a shared post rather than a link (implementation choice).
const POST_HOSTS: [&str; 6] = ["facebook.com", "instagram.com", "threads.net", "threads.com", "fb.watch", "fb.com"];
/// The button type of an ordinary pasted link.
const WEB_URL: &str = "xma_web_url";

/// The stored form of a card whose text and address were cleaned by the protocol rules.
pub(crate) fn stored(card: Card) -> MessageCard {
    MessageCard {
        shared: card.shared,
        title: card.title,
        subtitle: card.subtitle,
        url: card.url,
        host: card.host,
        count: 1,
        ..MessageCard::default()
    }
}

/// One `insertXmaAttachment` row of a message.
pub(super) struct Row {
    pub attachment_id: Option<String>,
    pub index: Option<u32>,
    pub card: Box<XmaCard>,
}

impl Row {
    /// What this row and its buttons show, or nothing.
    fn show(&self, buttons: &[AttachmentCta]) -> Option<MessageCard> {
        let card = &self.card;
        let own = || buttons.iter().filter(|b| {
            b.attachment_id.is_none() || self.attachment_id.is_none() || b.attachment_id == self.attachment_id
        });
        let web = |b: &&AttachmentCta| b.kind.as_deref() == Some(WEB_URL);
        let urls: Vec<Option<&str>> = std::iter::once(card.action_url.as_deref())
            .chain(own().filter(web).map(|b| b.action_url.as_deref()))
            .chain(own().filter(|b| !web(b)).map(|b| b.action_url.as_deref()))
            .chain(own().map(|b| b.native_url.as_deref()))
            .collect();
        let mut shown = link_card::card(
            false,
            &[card.title.as_deref(), card.header_title.as_deref()],
            &[card.subtitle.as_deref(), card.description.as_deref(), card.header_subtitle.as_deref()],
            &urls,
        )?;
        shown.shared = shown.host.is_empty() || POST_HOSTS.iter().any(|domain| {
            shown.host.strip_suffix(domain).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        });
        let mut shown = stored(shown);
        // Only an address the picture downloader accepts is kept at all.
        shown.picture = card.pictures.iter()
            .find(|url| messenger_e2ee::media::avatar_url(url).is_some())
            .cloned()
            .unwrap_or_default();
        Some(shown)
    }
}

/// The card shown for a message's rows: the first usable one, counting all of them.
pub(super) fn plain(rows: &[Row], buttons: &[AttachmentCta]) -> Option<MessageCard> {
    let mut shown = rows.iter().filter_map(|row| row.show(buttons));
    let mut first = shown.next()?;
    first.count = (1 + shown.count()).min(MAX_CARDS_PER_MESSAGE as usize) as u32;
    Some(first)
}

/// Before a kept reference. No descriptor can begin with it, so nothing reads one as a file.
const REFERENCE_MARK: u8 = 1;
/// Messenger's words for a post that is no longer there.
const GONE: &str = "This content isn't available";

/// The card an encrypted message shows, and what to keep for its picture: a descriptor, which is
/// only ever read through the encrypted media channel, or a marked reference to ask the server
/// with. A share with nothing to show is still a message, so it has an empty card.
pub(crate) fn sealed(content: &Content) -> Option<(MessageCard, Option<Cow<'_, [u8]>>)> {
    let (card, preview) = match content {
        Content::ExtendedText(extended) => (extended.card()?, extended.thumbnail.as_deref()),
        Content::Share(share) => {
            let (card, preview) = (share.card(), share.preview.as_deref().filter(|data| !data.is_empty()));
            if let Some(reference) = &share.reference && (card.is_none() || preview.is_none()) {
                let mut card = stored(card.unwrap_or_default());
                (card.shared, card.sealed) = (true, true);
                return Some((card, Some(Cow::Owned([&[REFERENCE_MARK], reference.as_bytes()].concat()))));
            }
            (card.unwrap_or(Card { shared: true, ..Card::default() }), preview)
        }
        _ => return None,
    };
    let preview = preview.filter(|data| !data.is_empty() && data.len() <= messenger_e2ee::media::MAX_DESCRIPTOR);
    let mut card = stored(card);
    card.sealed = preview.is_some();
    Some((card, preview.map(Cow::Borrowed)))
}

/// The card of one received encrypted message.
#[derive(Debug)]
pub(crate) struct Received {
    pub thread: String,
    pub id: String,
    pub card: MessageCard,
    /// The number of the story it answers, and who answers.
    pub story: Option<(String, String)>,
}

/// The story a message answers, when its number is one to keep.
pub(crate) fn story(content: &Content) -> Option<&str> {
    let Content::Share(share) = content else { return None };
    share.story.as_ref().map(|story| story.card.as_str())
        .filter(|id| id.len() <= 20 && !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Saves cards beside messages already stored. A card only decorates its message, so a failure is
/// not reported. Returns the messages whose preview descriptor should be kept.
pub(crate) fn save(store: &mut InboxStore, account: &str, received: &[Received]) -> Vec<String> {
    let mut pictured = Vec::new();
    for item in received {
        let _writer = inbox_write_lock();
        if matches!(store.store_card(account, &item.thread, &item.id, &item.card), Ok(true)) && item.card.sealed {
            pictured.push(item.id.clone());
        }
        if let Some((target, sender)) = &item.story {
            let _ = store.store_quotes(account, &[ReplyExtra { thread_id: item.thread.clone(), message_id: item.id.clone(),
                target_id: target.clone(), sender_id: String::new(), excerpt: "Story".into(),
                line: if sender == account { "You replied to their story" } else { "Replied to your story" }.into() }]);
        }
    }
    pictured
}

impl Shared {
    /// The saved card of a live message, and whether its chat is encrypted.
    fn card(&self, thread: &str, id: &str) -> Option<(MessageCard, bool)> {
        // The store checks both identifiers.
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let (path, owner) = self.inbox.get()?;
        InboxReader::default().message_card(path, owner, thread, id).ok().flatten()
    }

    /// What to ask the server with, when that is how this message's card is filled in.
    fn card_reference(&self, id: &str) -> Option<String> {
        let kept = self.descriptor(id)?.read().ok()??;
        String::from_utf8(kept.strip_prefix(&[REFERENCE_MARK])?.to_vec()).ok()
    }

    /// Saves what the server said a shared post shows, and has the screen read it again.
    fn learn_card(&self, thread: &str, id: &str, card: Option<Card>) {
        let Some((path, owner)) = self.inbox.get() else { return };
        let mut card = stored(card.unwrap_or(Card { title: GONE.into(), ..Card::default() }));
        (card.shared, card.sealed) = (true, true);
        let _writer = inbox_write_lock();
        let saved = InboxStore::open(path, owner).and_then(|mut store| {
            let old = store.message_card(owner, thread, id)?;
            store.store_card(owner, thread, id, &card)?;
            Ok(old != store.message_card(owner, thread, id)?)
        });
        match saved {
            Ok(false) => {}
            Ok(true) => lock(&self.status).redraw(),
            Err(_) => lock(&self.status).e2ee.note_detail("shared post: not saved"),
        }
    }

    /// The preview picture of one card. `fetch` is only ever given an address on Meta's CDN, for
    /// a plain chat or a post the server was asked about; `sealed` reads an encrypted preview.
    pub(crate) fn card_picture(
        &self,
        thread: &str,
        id: &str,
        fetch: impl FnOnce(&str) -> Option<Vec<u8>>,
        sealed: impl FnOnce() -> Option<Zeroizing<Vec<u8>>>,
    ) -> Option<Zeroizing<Vec<u8>>> {
        let (card, encrypted) = self.card(thread, id)?;
        let bytes = if encrypted {
            if !card.sealed {
                return None;
            }
            if let Some(reference) = self.card_reference(id) {
                let picture = self.named_card(&reference, |card| self.learn_card(thread, id, card))?;
                messenger_e2ee::media::avatar_url(&picture)?;
                let bytes = Zeroizing::new(fetch(&picture)?);
                // Its words may just have been filled in.
                return self.card(thread, id).map(|_| bytes);
            }
            sealed()?
        } else {
            messenger_e2ee::media::avatar_url(&card.picture)?;
            Zeroizing::new(fetch(&card.picture)?)
        };
        // Unsent, removed or replaced while it was fetched.
        (self.card(thread, id)? == (card, encrypted)).then_some(bytes)
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use jni::{JNIEnv, objects::{JClass, JString}, sys::jlong};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_cardPictureNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        id: JString<'_>,
    ) -> jni::sys::jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let bytes = shared.card_picture(&thread, &id, messenger_e2ee::media::avatar, || {
                // The full preview, else the small one kept inside its descriptor.
                shared.download(thread.clone(), id.clone()).or_else(|| shared.thumbnail(&id))
            })?;
            super::super::session(handle as u64)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }
}
