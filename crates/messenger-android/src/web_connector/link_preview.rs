//! The card of a link still in the message box of an encrypted chat, and the message sent with it.
//! Reading a page needs no session and is given none.

use crate::e2ee_connector::Linked;
use messenger_e2ee::media::Upload;
use messenger_protocol::{e2ee_message::{MediaKind, Share, share::EXTERNAL_LINK}, link_card::{self, Card}};
use zeroize::Zeroizing;

/// Far more than a small JPEG needs.
pub(super) const MAX_THUMBNAIL: usize = 1024 * 1024;

/// What a page shows, cleaned as a received card is, and where its picture is.
pub(super) fn read(url: &str, page: impl FnOnce(&str) -> Option<messenger_e2ee::link_page::Page>) -> Option<(Card, String)> {
    let url = link_card::address(url)?.url;
    let page = page(&url)?;
    let mut card = link_card::card(false, &[Some(&page.title)], &[Some(&page.description)], &[Some(&url)])?;
    if card.title.is_empty() {
        card.title = card.host.clone();
    }
    Some((card, page.picture))
}

/// The card as it is sent. Everything is checked again: it came back through the screen. The text
/// goes along unless it is only the link.
pub(super) fn card(text: &str, matched: &str, url: &str, title: &str, description: &str) -> Option<Share> {
    let card = link_card::card(false, &[Some(title)], &[Some(description)], &[Some(url)])?;
    let filled = |text: String| (!text.is_empty()).then_some(text);
    Some(Share {
        target_type: EXTERNAL_LINK,
        actions: vec![(Some(filled(card.url)?), None)],
        title: Some(filled(card.title)?),
        subtitle: filled(card.subtitle),
        message_text: (text.trim() != matched).then(|| text.to_owned()),
        ..Share::default()
    })
}

/// The card with its picture, a JPEG of this size. One that is empty or too large is left out.
pub(super) fn linked(card: Share, bytes: Zeroizing<Vec<u8>>, width: u32, height: u32, reply: Option<String>) -> Linked {
    let picture = (!bytes.is_empty() && bytes.len() <= MAX_THUMBNAIL && width > 0 && height > 0).then(|| Upload {
        kind: MediaKind::Image, mime: "image/jpeg".into(), name: String::new(), bytes, width, height, thumbnail: Zeroizing::default(),
        gif: false, voice_note: false, seconds: 0, view_once: false, set: None,
    });
    Linked { card, picture, reply }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use crate::inbox_jni::{identifier, read_text};
    use jni::{JNIEnv, objects::{JByteArray, JClass, JObject, JString}, sys::{jbyteArray, jint, jlong, jobjectArray}};
    use messenger_protocol::link_card::MAX_URL_BYTES;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use zeroize::Zeroizing;

    /// Opens a page as any visitor would and returns address, host, title, description and the
    /// address of its picture, or null. Blocks.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeLinks_pageNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, url: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let url = read_text(&mut env, &url, MAX_URL_BYTES as i32).ok()?;
            let (card, picture) = super::read(&url, messenger_e2ee::link_page::read)?;
            let parts = env.new_object_array(5, "java/lang/String", JObject::null()).ok()?;
            for (at, part) in [&card.url, &card.host, &card.title, &card.subtitle, &picture].into_iter().enumerate() {
                let part = env.new_string(part).ok()?;
                env.set_object_array_element(&parts, at as jint, part).ok()?;
            }
            Some(parts.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// The bytes of a page's picture, or null. Blocks.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeLinks_pictureNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, url: JString<'_>,
    ) -> jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            let url = read_text(&mut env, &url, MAX_URL_BYTES as i32).ok()?;
            let bytes = messenger_e2ee::link_page::picture(&url)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// Queues a text for an encrypted chat with the card of a link in it, on the terms of
    /// `sendE2eeTextNative`. `reply` may be null, and so may `jpeg`, the card's picture.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendE2eeLinkNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, reply: JString<'_>, text: JString<'_>,
        matched: JString<'_>, url: JString<'_>, title: JString<'_>, description: JString<'_>,
        jpeg: JByteArray<'_>, width: jint, height: jint,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = identifier(&mut env, &thread).ok()?;
            let reply = if reply.is_null() { None } else { Some(identifier(&mut env, &reply).ok()?) };
            let text = read_text(&mut env, &text, super::super::MAX_TEXT_BYTES as i32).ok()?;
            let mut part = |value: &JString<'_>| read_text(&mut env, value, MAX_URL_BYTES as i32).ok();
            let card = super::card(&text, &part(&matched)?, &part(&url)?, &part(&title)?, &part(&description)?)?;
            let bytes = Zeroizing::new(if jpeg.is_null() { Vec::new() } else { env.convert_byte_array(&jpeg).ok()? });
            let linked = super::linked(card, bytes, width.max(0) as u32, height.max(0) as u32, reply);
            shared.queue_e2ee_linked(&thread, &text, linked).map(|request| request as jlong)
        })).ok().flatten().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_e2ee::link_page::Page;

    #[test]
    fn a_card_is_clean_both_ways() {
        let page = |title: &str| Page { title: title.into(), description: " a\n b ".into(), picture: "p".into() };
        let (shown, picture) = read("https://example.org/a", |_| Some(page("T\u{202e}itle"))).unwrap();
        assert_eq!((shown.title.as_str(), shown.subtitle.as_str(), shown.host.as_str(), picture.as_str()), ("Title", "a b", "example.org", "p"));
        // A picture by itself is named after where it is from.
        assert_eq!(read("https://example.org/a.png", |_| Some(page(""))).unwrap().0.title, "example.org");
        assert!(read("javascript:1", |_| panic!()).is_none());
        let sent = card(" example.org/a\n", "example.org/a", "https://example.org/a", "Title", "").unwrap();
        assert_eq!((sent.actions[0].0.as_deref(), sent.subtitle, sent.message_text), (Some("https://example.org/a"), None, None));
        let sent = card("see example.org/a", "example.org/a", "https://example.org/a", "Title", "").unwrap();
        assert_eq!(sent.message_text.as_deref(), Some("see example.org/a"));
        assert!(card("x", "x", "file:///x", "Title", "").is_none() && card("x", "x", "https://example.org", "", "").is_none());
    }

    #[test]
    fn a_picture_that_cannot_be_sent_is_left_out() {
        let made = |size: usize, width: u32| linked(card("x", "x", "https://example.org/a", "Title", "").unwrap(), Zeroizing::new(vec![1; size]), width, 4, Some("m".into()));
        let whole = made(8, 4);
        assert_eq!((whole.picture.as_ref().map(|file| (file.mime.as_str(), file.width, file.height)), whole.reply.as_deref()), (Some(("image/jpeg", 4, 4)), Some("m")));
        assert!([made(0, 4), made(MAX_THUMBNAIL + 1, 4), made(8, 0)].iter().all(|linked| linked.picture.is_none()));
    }
}
