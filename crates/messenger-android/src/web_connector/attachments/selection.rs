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
        fetch: impl FnOnce(&str) -> Option<Vec<u8>>,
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
        let url = {
            let pictures = lock(&self.pictures);
            let first = pictures.attachments.shown(thread, id).first()?;
            if token <= 0 || first.token != token || first.display_kind(kind) != kind {
                return None;
            }
            first.preview.clone()?
        };
        let bytes = Zeroizing::new(fetch(&url)?);
        if self.attachment_kind(thread, id)? != (kind, false) {
            return None;
        }
        (lock(&self.pictures).attachments.shown(thread, id).first()?.token == token).then_some(bytes)
    }

    pub(in crate::web_connector) fn plain_bytes(
        &self,
        thread: &str,
        id: &str,
        primary: MessageKind,
        token: Option<i64>,
        fetch: impl FnOnce(&str) -> Option<Vec<u8>>,
    ) -> Option<Zeroizing<Vec<u8>>> {
        self.plain_checked(thread, id, primary, token, |url| fetch(url).map(Zeroizing::new))
    }

    /// [`plain_bytes`](Self::plain_bytes) for whatever form the fetch gives the part in.
    pub(in crate::web_connector) fn plain_checked<T>(
        &self,
        thread: &str,
        id: &str,
        primary: MessageKind,
        token: Option<i64>,
        fetch: impl FnOnce(&str) -> Option<T>,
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
        let data = fetch(&choice.url)?;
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
    /// bits version the first preview, including after a URL refresh.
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
            Some((parts.first()?.token << 6) | parts.len() as i64)
        }))
        .ok()
        .flatten()
        .unwrap_or(0)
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
    fn item_choice_never_follows_a_new_address_or_falls_back_to_the_first() {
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
        assert!(
            shared
                .plain_bytes("42", "a", MessageKind::Image, Some(token), |_| {
                    remember("new", 1);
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
}
