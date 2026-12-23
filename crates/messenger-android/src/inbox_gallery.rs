//! Read-only JNI bridge for one chat's shared media, files and links. It opens only an existing inbox.
//! Java calls it on a worker.

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod android {
    use crate::inbox_jni::{READER, identifier, read_path, read_text};
    use jni::{
        JNIEnv,
        objects::{JClass, JObject, JObjectArray, JString, JValue},
        sys::{jint, jobject},
    };
    use messenger_core::sqlite::inbox::{GALLERY_CHECK_MAX, GalleryItem, GalleryTab};
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        path::Path,
        ptr,
    };

    const CURSOR_BYTES_MAX: i32 = 4_096;

    /// A `NativeGallery.Page` of rows, each a `NativeInbox.Message` that the viewer can open.
    fn page(
        env: &mut JNIEnv<'_>,
        thread: &str,
        items: &[GalleryItem],
        next: Option<&str>,
        encrypted: bool,
    ) -> jni::errors::Result<jobject> {
        let message = env.find_class("org/messengpui/nativeapp/NativeInbox$Message")?;
        let rows = env.new_object_array(items.len() as i32, &message, JObject::null())?;
        let thread = env.new_string(thread)?;
        for (i, item) in items.iter().enumerate() {
            env.with_local_frame(8, |env| -> jni::errors::Result<()> {
                let id = env.new_string(&item.id)?;
                let sender = env.new_string(&item.sender_id)?;
                let body = env.new_string(&item.body)?;
                let row = env.new_object(
                    &message,
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JI)V",
                    &[
                        JValue::Object(&id),
                        JValue::Object(&thread),
                        JValue::Object(&sender),
                        JValue::Object(&body),
                        JValue::Long(item.timestamp_ms as i64),
                        JValue::Int(item.kind.code() as i32),
                    ],
                )?;
                env.set_object_array_element(&rows, i as i32, row)
            })?;
        }
        let next: JObject = match next {
            Some(token) => env.new_string(token)?.into(),
            None => JObject::null(),
        };
        let class = env.find_class("org/messengpui/nativeapp/NativeGallery$Page")?;
        Ok(env
            .new_object(
                &class,
                "([Lorg/messengpui/nativeapp/NativeInbox$Message;Ljava/lang/String;Z)V",
                &[JValue::Object(&rows), JValue::Object(&next), JValue::Bool(encrypted.into())],
            )?
            .into_raw())
    }

    /// Null when the inbox can't be read. The caller keeps what it shows.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeGallery_pageNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
        tab: jint,
        cursor: JString<'_>,
        limit: jint,
    ) -> jobject {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let tab = GalleryTab::from_code(tab)?;
            let cursor = if cursor.is_null() {
                None
            } else {
                Some(read_text(&mut env, &cursor, CURSOR_BYTES_MAX).ok()?)
            };
            let found = READER
                .with_borrow_mut(|reader| {
                    reader.gallery(Path::new(&path), &account, &thread, tab, cursor.as_deref(), usize::try_from(limit).unwrap_or(0))
                })
                .ok()?;
            page(&mut env, &thread, &found.items, found.next_cursor.as_deref(), found.encrypted).ok()
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    /// Whether a received photo may be saved to the phone's gallery without a tap. False whenever
    /// the inbox cannot say so for certain. Reads only what is saved on this device.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeGallery_savableNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
        id: JString<'_>,
        since_ms: jni::sys::jlong,
    ) -> jni::sys::jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let id = identifier(&mut env, &id).ok()?;
            let since = u64::try_from(since_ms).ok()?;
            READER.with_borrow_mut(|reader| {
                reader.photo_savable(Path::new(&path), &account, &thread, &id, since).ok()
            })
        }))
        .ok()
        .flatten()
        .is_some_and(|yes| yes)
        .into()
    }

    /// A page of the rows among `ids` that still belong on the tab, or null when the inbox can't be read.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeGallery_currentNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
        tab: jint,
        ids: JObjectArray<'_>,
    ) -> jobject {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let tab = GalleryTab::from_code(tab)?;
            if ids.is_null() {
                return None;
            }
            let count = usize::try_from(env.get_array_length(&ids).ok()?).ok()?;
            if count > GALLERY_CHECK_MAX {
                return None;
            }
            let mut wanted = Vec::with_capacity(count);
            for i in 0..count {
                let value = JString::from(env.get_object_array_element(&ids, i as i32).ok()?);
                wanted.push(identifier(&mut env, &value).ok()?);
                env.delete_local_ref(value).ok()?;
            }
            let found = READER
                .with_borrow_mut(|reader| reader.gallery_current(Path::new(&path), &account, &thread, tab, &wanted))
                .ok()?;
            page(&mut env, &thread, &found.items, None, found.encrypted).ok()
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }
}
