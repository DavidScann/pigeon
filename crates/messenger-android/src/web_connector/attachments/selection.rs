//! A choice is local to one live account and one saved message. The UI
//! receives only type, display name and a transient selection token.

use super::*;

pub(in crate::web_connector) struct Part {
    pub token: i64,
    pub kind: MessageKind,
    pub filename: Option<String>,
}

impl Shared {
    pub(in crate::web_connector) fn parts(&self, thread: &str, id: &str) -> Option<Vec<Part>> {
        let (kind, encrypted) = self.attachment_kind(thread, id)?;
        if encrypted {
            return Some(vec![Part {
                token: 0,
                kind,
                filename: None,
            }]);
        }
        let pictures = lock(&self.pictures);
        let items = pictures.attachments.shown(thread, id);
        if items.first()?.display_kind(kind) != kind {
            return None;
        }
        Some(
            items
                .iter()
                .map(|p| Part {
                    token: p.token,
                    kind: p.display_kind(kind),
                    filename: p.filename.clone(),
                })
                .collect(),
        )
    }

    /// Plain still images are separate, small, validated CDN resources. A
    /// missing preview must never turn into an automatic video download.
    pub(in crate::web_connector) fn plain_preview(
        &self,
        thread: &str,
        id: &str,
        token: i64,
        fetch: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Option<Zeroizing<Vec<u8>>> {
        let (kind, encrypted) = self.attachment_kind(thread, id)?;
        if encrypted
            || !matches!(
                kind,
                MessageKind::Image | MessageKind::Video | MessageKind::Sticker
            )
        {
            return None;
        }
        let resolve = || {
            let pictures = lock(&self.pictures);
            if pictures.attachments.shown(thread, id).first()?.display_kind(kind) != kind {
                return None;
            }
            Some(pictures.attachments.selected(thread, id, token)?.clone())
        };
        let link = resolve()?;
        // One of several can be of another kind than the first, which the message goes by.
        let kind = link.display_kind(kind);
        if !matches!(kind, MessageKind::Image | MessageKind::Video | MessageKind::Sticker) {
            return None;
        }
        // Some photos come without a small version. One that is small enough stands in for it.
        let still = link.preview.is_some() || kind != MessageKind::Image;
        let bytes = Zeroizing::new(self.while_good(thread, id, kind, &link, still, fetch)?);
        // Replaced, unsent or removed meanwhile.
        (!self.attachment_kind(thread, id)?.1 && resolve().is_some()).then_some(bytes)
    }

    pub(in crate::web_connector) fn plain_bytes(
        &self,
        thread: &str,
        id: &str,
        primary: MessageKind,
        token: Option<i64>,
        fetch: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Option<Zeroizing<Vec<u8>>> {
        self.plain_checked(thread, id, primary, token, |url| fetch(url).map(Zeroizing::new))
    }

    /// Fetches a part of a message, or its still, and once more from a new address when the one it has was
    /// refused. One that says it is over is not tried first.
    fn while_good<T>(&self, thread: &str, id: &str, kind: MessageKind, link: &Link, still: bool,
        fetch: impl Fn(&str) -> Option<T>) -> Option<T> {
        let address = if still { link.preview.as_deref()? } else { &link.url };
        let renew = || self.renew_plain(thread, id, link, kind, still);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_secs());
        if renewal::over(address, now) && let Some(fresh) = renew() {
            return fetch(&fresh);
        }
        messenger_e2ee::media::clear_status();
        fetch(address).or_else(|| if renewal::refused() { fetch(&renew()?) } else { None })
    }

    /// [`plain_bytes`](Self::plain_bytes) for whatever form the fetch gives the part in.
    pub(in crate::web_connector) fn plain_checked<T>(
        &self,
        thread: &str,
        id: &str,
        primary: MessageKind,
        token: Option<i64>,
        fetch: impl Fn(&str) -> Option<T>,
    ) -> Option<T> {
        let resolve = || {
            let pictures = lock(&self.pictures);
            let links = &pictures.attachments;
            let first = links.shown(thread, id).first()?;
            if first.display_kind(primary) != primary {
                return None;
            }
            Some(
                match token {
                    Some(selected) => links.selected(thread, id, selected)?,
                    None => first,
                }
                .clone(),
            )
        };
        let choice = resolve()?;
        let data = self.while_good(thread, id, choice.display_kind(primary), &choice, false, fetch)?;
        // A concurrent replacement can keep the exact same type and position.
        // Never deliver a stale part, or silently switch to the new one.
        (resolve()?.token == choice.token && !self.stop.load(Ordering::Acquire)).then_some(data)
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::*;
    use jni::{
        JNIEnv,
        objects::{JClass, JObject, JString, JValue},
        sys::{jlong, jobjectArray},
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_plainPreviewNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        id: JString<'_>,
        token: jlong,
    ) -> jni::sys::jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let bytes = shared.plain_preview(&thread, &id, token, messenger_e2ee::media::avatar)?;
            session(handle as u64)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    /// Only an in-memory lookup. The low six bits count items. The other
    /// bits version the first preview, including after a URL refresh. A
    /// message without a link is noted, so that one is asked for.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_mediaStampNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        id: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let pictures = lock(&shared.pictures);
            let parts = pictures.attachments.shown(&thread, &id);
            let stamp = parts.first().map(|first| (first.token << 6) | parts.len() as i64);
            drop(pictures);
            if stamp.is_none() {
                shared.lost_link(&thread, &id, std::time::Instant::now());
            }
            stamp
        }))
        .ok()
        .flatten()
        .unwrap_or(0)
    }

    /// The token and the kind of each attachment, one after the other; kind 0 is the message's own. Only an
    /// in-memory lookup, as for the stamp.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_mediaPiecesNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        id: JString<'_>,
    ) -> jni::sys::jlongArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let pieces: Vec<jlong> = lock(&shared.pictures).attachments.shown(&thread, &id).iter()
                .flat_map(|part| [part.token, part.kind.map_or(0, jlong::from)]).collect();
            let array = env.new_long_array(pieces.len() as i32).ok()?;
            env.set_long_array_region(&array, 0, &pieces).ok()?;
            Some(array.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_mediaPartsNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        id: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            shared.await_link(&thread, &id);
            let choices = shared.parts(&thread, &id)?;
            let class = env
                .find_class("org/messengpui/nativeapp/NativeWebSession$Part")
                .ok()?;
            let array = env
                .new_object_array(choices.len() as i32, &class, JObject::null())
                .ok()?;
            for (i, item) in choices.iter().enumerate() {
                let name: JObject = match &item.filename {
                    Some(s) => env.new_string(s).ok()?.into(),
                    None => JObject::null(),
                };
                let name = env.auto_local(name);
                let part = env
                    .new_object(
                        &class,
                        "(JILjava/lang/String;)V",
                        &[
                            JValue::Long(item.token),
                            JValue::Int(item.kind.code() as i32),
                            JValue::Object(&name),
                        ],
                    )
                    .ok()?;
                env.set_object_array_element(&array, i as i32, &part).ok()?;
                env.delete_local_ref(part).ok()?;
            }
            session(handle as u64)?;
            Some(array.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_choice_never_follows_another_file_or_falls_back_to_the_first() {
        let shared = Shared::new(false);
        let key = ("42".to_owned(), "a".to_owned());
        let remember = |name: &str, index: u32| {
            lock(&shared.pictures).attachments.remember(
                key.clone(),
                Link {
                    url: format!("https://example.fbcdn.net/{name}"),
                    kind: Some(if index == 0 { 1 } else { 5 }),
                    attachment_id: Some(index.to_string()),
                    index: Some(index),
                    ..Link::default()
                },
            );
        };
        remember("primary", 0);
        remember("second", 1);
        let token = lock(&shared.pictures).attachments.parts("42", "a")[1].token;
        let fetch = |thread: &str, token| {
            shared.plain_bytes(thread, "a", MessageKind::Image, token, |url| {
                Some(if url.ends_with("second") {
                    vec![2]
                } else {
                    vec![1]
                })
            })
        };
        assert_eq!(fetch("42", None).unwrap().as_slice(), [1]);
        assert_eq!(fetch("42", Some(token)).unwrap().as_slice(), [2]);
        assert!(fetch("43", Some(token)).is_none());
        assert!(fetch("42", Some(0)).is_none());
        // A new address of the same attachment leaves the choice standing.
        let newer = shared.plain_bytes("42", "a", MessageKind::Image, Some(token), |_| {
            remember("second-newer", 1);
            Some(vec![2])
        });
        assert_eq!(newer.unwrap().as_slice(), [2]);
        assert!(
            shared
                .plain_bytes("42", "a", MessageKind::Image, Some(token), |_| {
                    let mut other = lock(&shared.pictures).attachments.parts("42", "a")[1].clone();
                    other.kind = Some(MessageKind::Video.code());
                    lock(&shared.pictures).attachments.remember(key.clone(), other);
                    Some(vec![2])
                })
                .is_none()
        );
        assert!(
            shared
                .plain_bytes("42", "a", MessageKind::Image, Some(token), |_| panic!(
                    "obsolete token"
                ))
                .is_none()
        );
        assert!(
            shared
                .plain_bytes("42", "a", MessageKind::Image, None, |_| {
                    lock(&shared.pictures).attachments.forget("42", Some("a"));
                    Some(vec![1])
                })
                .is_none()
        );
    }

    #[test]
    fn a_refused_address_is_renewed_once_and_kept() {
        const PAGE: &str = "/messaging/lightspeed/media_fallback/?entity_id=7&entity_type=7";
        let shared = Shared::new(false);
        lock(&shared.status).phase = Phase::Live;
        let asked = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&asked);
        shared.renewals.open(Box::new(move |page| {
            count.fetch_add(1, Ordering::Relaxed);
            (page == PAGE).then(|| "https://example.fbcdn.net/today?oe=ffffffff".to_owned())
        }));
        let remember = |id: &str, part: &str, kind: MessageKind| lock(&shared.pictures).attachments.remember(
            ("42".to_owned(), id.to_owned()),
            Link { url: "https://example.fbcdn.net/old?oe=1".into(), kind: Some(kind.code()), attachment_id: Some(part.into()), ..Link::default() },
        );
        remember("a", "7", MessageKind::Video);
        let token = lock(&shared.pictures).attachments.parts("42", "a")[0].token;
        let fetch = |id: &str, kind| shared.plain_bytes("42", id, kind, None, |url| url.contains("today").then(|| vec![1]));
        assert_eq!(fetch("a", MessageKind::Video).unwrap().as_slice(), [1]);
        assert_eq!(fetch("a", MessageKind::Video).unwrap().as_slice(), [1]);
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        assert_eq!(lock(&shared.pictures).attachments.parts("42", "a")[0].token, token);
        // One the site has nothing for: asked for as a video and as a GIF, and then left alone for a while.
        remember("b", "8", MessageKind::Video);
        assert!(fetch("b", MessageKind::Video).is_none() && fetch("b", MessageKind::Video).is_none());
        assert_eq!(asked.load(Ordering::Relaxed), 3);
    }
}
