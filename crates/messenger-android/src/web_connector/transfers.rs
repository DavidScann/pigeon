//! Attachments the person asked to open or save: any size up to the limit, through a private file when
//! large, with progress and a way to stop. Java holds a transfer's number while the blocking call runs.

use super::*;
use messenger_e2ee::media::{Progress, Received, Refusal, Target, plain_fetch};
use std::{path::Path, sync::{Arc, LazyLock}};

/// Transfers Java has begun and not ended.
static TRANSFERS: LazyLock<Mutex<HashMap<u64, Arc<Progress>>>> = LazyLock::new(Mutex::default);
static NEXT: AtomicU64 = AtomicU64::new(1);
/// Far more than any screen starts; a caller that never ends one cannot grow this for ever.
const MAX_TRANSFERS: usize = 64;

pub(crate) fn begin() -> u64 {
    let mut transfers = lock(&TRANSFERS);
    if transfers.len() >= MAX_TRANSFERS {
        return 0;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    transfers.insert(id, Arc::default());
    id
}

pub(crate) fn progress(id: u64) -> Option<Arc<Progress>> {
    lock(&TRANSFERS).get(&id).cloned()
}

pub(crate) fn end(id: u64) -> u8 {
    lock(&TRANSFERS).remove(&id).map_or(Refusal::Failed as u8, |p| p.refusal())
}

impl Shared {
    /// One attachment of a message, verified. The message is looked at again after the transfer: what
    /// was unsent, removed or replaced meanwhile is not given, and its file goes.
    pub(crate) fn open_attachment(
        &self,
        thread: &str,
        id: &str,
        token: i64,
        directory: &Path,
        room: u64,
        progress: &Progress,
    ) -> Option<Received> {
        let kind = self.attachment_kind(thread, id)?;
        let stop = || self.stop.load(Ordering::Acquire);
        let target = Target { directory, room, progress, stop: &stop };
        let refused = |result: Result<Received, Refusal>| result.map_err(|why| progress.refuse(why)).ok();
        let received = if kind.1 {
            if token != 0 {
                return None;
            }
            self.fetch_sealed(thread.to_owned(), id.to_owned(), |host, media, payload| {
                refused(host.fetch(media, payload, &target))
            })
        } else {
            self.plain_checked(thread, id, kind.0, Some(token), |url| refused(plain_fetch(url, &target)))
        };
        if progress.cancelled() {
            progress.refuse(Refusal::Cancelled);
            return None;
        }
        let received = received?;
        (self.attachment_kind(thread, id) == Some(kind)).then_some(received)
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::*;
    use jni::{
        JNIEnv,
        objects::{JClass, JString},
        sys::{jint, jlong, jlongArray, jobject},
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_beginNative(
        _env: JNIEnv<'_>, _class: JClass<'_>,
    ) -> jlong {
        catch_unwind(|| begin() as jlong).unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_progressNative(
        env: JNIEnv<'_>, _class: JClass<'_>, transfer: jlong,
    ) -> jlongArray {
        catch_unwind(AssertUnwindSafe(|| {
            let (done, total) = progress(transfer as u64)?.read();
            let array = env.new_long_array(2).ok()?;
            env.set_long_array_region(&array, 0, &[done as jlong, total as jlong]).ok()?;
            Some(array.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_cancelNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, transfer: jlong,
    ) {
        let _ = catch_unwind(|| {
            if let Some(progress) = progress(transfer as u64) {
                progress.cancel();
            }
        });
    }

    /// Forgets the transfer and says why it gave nothing, or 0.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_endNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, transfer: jlong,
    ) -> jint {
        catch_unwind(|| end(transfer as u64) as jint).unwrap_or(Refusal::Failed as jint)
    }

    /// A small attachment's bytes as `byte[]`, a large one's private file as its path, or null.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_openNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
        token: jlong, directory: JString<'_>, room: jlong, transfer: jlong,
    ) -> jobject {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = crate::web_connector::session(handle as u64)?;
            let progress = progress(transfer as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let directory = crate::inbox_jni::read_text(&mut env, &directory, 4096).ok()?;
            if !Path::new(&directory).is_absolute() {
                return None;
            }
            let received = shared.open_attachment(
                &thread, &id, token, Path::new(&directory), u64::try_from(room).ok()?, &progress)?;
            crate::web_connector::session(handle as u64)?;
            match received {
                Received::Memory(bytes) => Some(env.byte_array_from_slice(&bytes).ok()?.into_raw()),
                Received::File(staged) => {
                    let path = env.new_string(staged.path().to_str()?).ok()?;
                    staged.keep();
                    Some(path.into_raw())
                }
            }
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }
}
