//! Link cards and shared posts: what a gateway card shows, and fetching its picture.
//!
//! Showing a card never contacts the linked site. A plain chat's preview picture is fetched only
//! when its address passes the same check as every other picture, on Meta's CDN; an encrypted
//! chat's comes through the encrypted media channel. Which columns and buttons carry what is
//! taken from public definitions and is unverified against a live account.

use super::*;
use messenger_core::sqlite::inbox::{InboxReader, MAX_CARDS_PER_MESSAGE, MessageCard};
use messenger_protocol::e2ee_message::Content;
use messenger_protocol::link_card::{self, Card};
use messenger_protocol::lightspeed::{AttachmentCta, XmaCard};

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

/// The card an encrypted message shows, and the descriptor of its preview picture when it has a
/// usable one. The picture is only ever read through the encrypted media channel.
pub(crate) fn sealed(content: &Content) -> Option<(MessageCard, Option<&[u8]>)> {
    let (card, preview) = match content {
        Content::ExtendedText(extended) => (extended.card()?, extended.thumbnail.as_deref()),
        Content::Share(share) => (share.card()?, share.preview.as_deref()),
        _ => return None,
    };
    let preview = preview.filter(|data| !data.is_empty() && data.len() <= messenger_e2ee::media::MAX_DESCRIPTOR);
    let mut card = stored(card);
    card.sealed = preview.is_some();
    Some((card, preview))
}

/// The card of one received encrypted message.
#[derive(Debug)]
pub(crate) struct Received {
    pub thread: String,
    pub id: String,
    pub card: MessageCard,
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

    /// The preview picture of one card. `fetch` is only ever given an address on Meta's CDN, and
    /// only for a plain chat; `sealed` reads an encrypted chat's preview.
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
