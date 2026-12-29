//! Attachments the person asked to open or save: any size up to the limit, through a private file when
//! large, with progress and a way to stop. Java holds a transfer's number while the blocking call runs.

//!
//! And the uploads of large files that are not settled yet, by request: whoever takes an entry out
//! settles that request, so a cancel, a disconnect and a finished upload cannot each do so.

use super::*;
use crate::e2ee_connector::{CANCELLED, E2eeSend};
use messenger_core::sqlite::inbox::MessageKind;
use messenger_e2ee::media::{Progress, Received, Refusal, Target, plain_fetch};
use std::{path::Path, sync::{Arc, LazyLock}};

/// One upload that is not settled yet.
pub(crate) struct Active {
    pub(crate) progress: Arc<Progress>,
    pub(crate) encrypted: bool,
}

pub(crate) type Uploads = Mutex<HashMap<u64, Active>>;

/// Transfers Java has begun and not ended.
static TRANSFERS: LazyLock<Mutex<HashMap<u64, Arc<Progress>>>> = LazyLock::new(Mutex::default);
static NEXT: AtomicU64 = AtomicU64::new(1);
/// Far more than any screen starts; a caller that never ends one cannot grow this for ever.
const MAX_TRANSFERS: usize = 64;

pub(crate) fn begin() -> u64 {
    let mut transfers = lock(&*TRANSFERS);
    if transfers.len() >= MAX_TRANSFERS {
        return 0;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    transfers.insert(id, Arc::default());
    id
}

pub(crate) fn progress(id: u64) -> Option<Arc<Progress>> {
    lock(&*TRANSFERS).get(&id).cloned()
}

pub(crate) fn end(id: u64) -> u8 {
    lock(&*TRANSFERS).remove(&id).map_or(Refusal::Failed as u8, |p| p.refusal())
}

impl Shared {
    /// Bytes sent and in all of an upload that is not settled, 0 in all while it is being prepared.
    pub(crate) fn upload_progress(&self, request: u64) -> Option<(u64, u64)> {
        lock(&self.uploads).get(&request).map(|active| active.progress.read())
    }

    /// The person gives an upload up. Nothing of it is sent. False when it is past giving up.
    pub(crate) fn cancel_upload(&self, request: u64) -> bool {
        let mut status = lock(&self.status);
        let Some(active) = lock(&self.uploads).remove(&request) else {
            return false;
        };
        active.progress.cancel();
        if active.encrypted {
            status.e2ee.track_send(request, E2eeSend::not_sent(CANCELLED));
        } else {
            status.track_send(request, SendState::Failed("cancelled"));
        }
        true
    }

    /// Ends the uploads of one route, or of both, and records that nothing of them was sent.
    pub(crate) fn stop_uploads(&self, status: &mut Status, encrypted: Option<bool>, why: (&'static str, u32)) {
        lock(&self.uploads).retain(|request, active| {
            if encrypted.is_some_and(|wanted| wanted != active.encrypted) {
                return true;
            }
            active.progress.cancel();
            if active.encrypted {
                status.e2ee.track_send(*request, E2eeSend::not_sent(why));
            } else {
                status.track_send(*request, SendState::Failed(why.0));
            }
            false
        });
    }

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
            self.fetch_sealed(thread.to_owned(), id.to_owned(), false, |host, media, payload| {
                refused(host.fetch(media, payload, &target))
            }, |address| refused(plain_fetch(address, &target)))
        } else {
            self.plain_checked(thread, id, kind.0, Some(token), |url| refused(plain_fetch(url, &target)))
        };
        if progress.cancelled() {
            progress.refuse(Refusal::Cancelled);
            return None;
        }
        let received = received?;
        if self.attachment_kind(thread, id) != Some(kind) { return None; }
        if matches!(kind, (MessageKind::Video | MessageKind::Gif, true)) { self.note_photo(id, &received); }
        Some(received)
    }

    /// What was sent as a video or GIF and turns out to be a picture is saved as one from now on.
    fn note_photo(&self, id: &str, received: &Received) {
        let picture = match received {
            Received::Memory(bytes) => messenger_e2ee::media::is_picture(bytes),
            Received::File(staged) => {
                let mut head = [0; 12];
                std::fs::File::open(staged.path()).and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head)).is_ok()
                    && messenger_e2ee::media::is_picture(&head)
            }
        };
        let Some((path, owner)) = self.inbox.get().filter(|_| picture) else { return };
        let changed = {
            let _writer = inbox_write_lock();
            InboxStore::open(path, owner).and_then(|mut store| store.films_are_photos(owner, &[id.to_owned()]))
        };
        if changed.is_ok_and(|changed| changed > 0) { lock(&self.status).redraw(); }
    }
}

impl Shared {
    /// A piece of a video that plays while it comes, as [`messenger_e2ee::media::video_piece`] has it. `None`
    /// also for one that can only be had whole. The message is looked at again each time, like one opened whole.
    pub(crate) fn video_piece(&self, thread: &str, id: &str, token: i64, index: u32) -> Option<Zeroizing<Vec<u8>>> {
        let kind = self.attachment_kind(thread, id)?;
        if !kind.1 {
            return self.plain_checked(thread, id, kind.0, Some(token), |url| messenger_e2ee::media::video_piece(url, index)).map(Zeroizing::new);
        }
        if token != 0 || !self.descriptor(id)?.read().ok()?.is_some_and(|file| messenger_e2ee::media::streams(&file)) {
            return None;
        }
        self.fetch_sealed(thread.to_owned(), id.to_owned(), false, |host, _, payload| host.video_piece(payload, index).map(Zeroizing::new), |_| None)
    }
}

/// A file read from its start without moving its offset, which Java's copy of the descriptor shares.
#[cfg(unix)]
struct FromStart {
    file: std::fs::File,
    at: u64,
}

#[cfg(unix)]
impl std::io::Read for FromStart {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = read_at(&self.file, buffer, self.at)?;
        self.at += read as u64;
        Ok(read)
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::*;
    use jni::{
        JNIEnv,
        objects::{JByteArray, JClass, JString},
        sys::{JNI_FALSE, jboolean, jbyteArray, jint, jlong, jlongArray, jobject},
    };
    use std::{os::fd::FromRawFd, panic::{AssertUnwindSafe, catch_unwind}};

    fn pair(env: &mut JNIEnv<'_>, first: u64, second: u64) -> Option<jlongArray> {
        let array = env.new_long_array(2).ok()?;
        env.set_long_array_region(&array, 0, &[first as jlong, second as jlong]).ok()?;
        Some(array.into_raw())
    }

    /// Nothing more of a set of a plain chat is on its way: what is uploaded goes as one message, or not at all.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_settleSetNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, set: JString<'_>, send: jboolean,
    ) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let shared = crate::web_connector::session(handle as u64)?;
            let set = crate::inbox_jni::photo_set(&mut env, &set)??;
            shared.settle_set(set.id, send != JNI_FALSE);
            Some(())
        }));
    }

    /// One large file from an open descriptor, which is taken over and closed here whatever happens.
    /// The request number, or 0 when refused.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_sendNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, route: jint, thread: JString<'_>,
        name: JString<'_>, mime: JString<'_>, voice_note: jboolean, descriptor: jint, length: jlong,
        directory: JString<'_>, width: jint, height: jint, thumbnail: JByteArray<'_>, caption: JString<'_>,
        view_once: jboolean, forwarded: jboolean, reply: JString<'_>, set: JString<'_>,
    ) -> jlong {
        use messenger_e2ee::media::{Upload, kind_for, mp4_seconds};
        use messenger_protocol::e2ee_message::MediaKind;
        if descriptor < 0 {
            return 0;
        }
        // Safety: Java detached this descriptor for this call, so nothing else closes it.
        let file = unsafe { std::fs::File::from_raw_fd(descriptor) };
        catch_unwind(AssertUnwindSafe(|| {
            let shared = crate::web_connector::session(handle as u64)?;
            if !shared.sending_allowed() {
                return None;
            }
            let length = u64::try_from(length).ok()?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let name = crate::inbox_jni::identifier(&mut env, &name).ok()?;
            let mime = crate::inbox_jni::read_text(&mut env, &mime, 128).ok()?;
            let caption = crate::inbox_jni::read_text(&mut env, &caption, super::super::MAX_TEXT_BYTES as i32).ok()?;
            let directory = crate::inbox_jni::read_text(&mut env, &directory, 4096).ok()?;
            let reply = if reply.is_null() { None } else { Some(crate::inbox_jni::identifier(&mut env, &reply).ok()?) };
            let set = crate::inbox_jni::photo_set(&mut env, &set)?;
            let voice_note = voice_note != JNI_FALSE;
            let view_once = view_once != JNI_FALSE;
            if name.len() > 512 || name.chars().any(char::is_control) || !mime.is_ascii()
                || !Path::new(&directory).is_absolute()
                || !caption.is_empty() && (caption.len() > super::super::MAX_TEXT_BYTES
                    || caption.trim().is_empty() || voice_note
                    || !matches!(mime.as_str(), "video/mp4" | "image/jpeg" | "image/png" | "image/webp"))
            {
                return None;
            }
            if route == super::super::SEND_PLAIN {
                // Never sent as an ordinary attachment in its place.
                if view_once {
                    return None;
                }
                let source = Box::new(FromStart { file, at: 0 });
                let large = plain::Large { source, length, progress: Arc::default() };
                let file = plain::File {
                    name, mime, caption, voice_note, bytes: Zeroizing::new(Vec::new()), large: Some(large),
                };
                return shared.queue_plain_part(&thread, file, reply, set);
            }
            if route != super::super::SEND_ENCRYPTED {
                return None;
            }
            let kind = kind_for(&mime, false, false, voice_note)?;
            if !(0..=32768).contains(&width) || !(0..=32768).contains(&height)
                || env.get_array_length(&thumbnail).ok()? > 32768
            {
                return None;
            }
            let seconds = if kind == MediaKind::Video {
                mp4_seconds(length, |at, buffer| read_exact_at(&file, buffer, at))
            } else { 0 };
            let source = Box::new(FromStart { file, at: 0 });
            let meta = Upload {
                kind, name, mime, width: width as u32, height: height as u32,
                thumbnail: Zeroizing::new(env.convert_byte_array(&thumbnail).ok()?),
                bytes: Zeroizing::new(Vec::new()), gif: false, voice_note, seconds, view_once, set,
            };
            let file = crate::e2ee_connector::LargeFile { meta, source, length, directory: directory.into(),
                forwarded: forwarded != JNI_FALSE, reply };
            shared.queue_e2ee_large(&thread, &caption, file)
        }))
        .ok()
        .flatten()
        .unwrap_or(0) as jlong
    }

    /// Bytes sent and in all, or null once the upload is settled.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_uploadProgressNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, request: jlong,
    ) -> jlongArray {
        catch_unwind(AssertUnwindSafe(|| {
            let (done, total) = crate::web_connector::session(handle as u64)?.upload_progress(request as u64)?;
            pair(&mut env, done, total)
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_cancelUploadNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, request: jlong,
    ) -> jboolean {
        catch_unwind(|| {
            crate::web_connector::session(handle as u64)
                .is_some_and(|shared| shared.cancel_upload(request as u64))
        })
        .unwrap_or(false)
        .into()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_beginNative(
        _env: JNIEnv<'_>, _class: JClass<'_>,
    ) -> jlong {
        catch_unwind(|| begin() as jlong).unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_progressNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, transfer: jlong,
    ) -> jlongArray {
        catch_unwind(AssertUnwindSafe(|| {
            let (done, total) = progress(transfer as u64)?.read();
            pair(&mut env, done, total)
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

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_videoPieceNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>, token: jlong,
        index: jint,
    ) -> jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = crate::web_connector::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let piece = shared.video_piece(&thread, &id, token, u32::try_from(index).ok()?)?;
            crate::web_connector::session(handle as u64)?;
            Some(env.byte_array_from_slice(&piece).ok()?.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    /// The bytes of a view-once picture or video, held in memory only. It uses nothing up.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_viewOnceNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = crate::web_connector::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let bytes = shared.fetch_view_once(thread, id, |host, kind, payload| {
                host.download_up_to(kind, payload, messenger_e2ee::media::MAX_ONCE_BYTES).map(Zeroizing::new)
            })?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    /// Whether what was fetched may be shown now. Uses up one opening and tells the sender.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeMedia_openViewOnceNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = crate::web_connector::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            let (inbox, account) = shared.inbox.get()?;
            let mut store = {
                let _writer = crate::web_connector::inbox_write_lock();
                messenger_core::sqlite::inbox::InboxStore::open_existing(inbox, account).ok()?
            };
            Some(shared.open_view_once(&mut store, account, &thread, &id))
        }))
        .ok()
        .flatten()
        .unwrap_or(false)
        .into()
    }
}

/// Reads from a place in a file, whatever was read before.
fn read_at(file: &std::fs::File, buffer: &mut [u8], at: u64) -> std::io::Result<usize> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_at(file, buffer, at);
    #[cfg(windows)]
    return std::os::windows::fs::FileExt::seek_read(file, buffer, at);
}

/// Fills the buffer from a place in a file. False when the file has not that much.
pub(super) fn read_exact_at(file: &std::fs::File, mut buffer: &mut [u8], mut at: u64) -> bool {
    while !buffer.is_empty() {
        match read_at(file, buffer, at) {
            Ok(0) => return false,
            Ok(read) => { buffer = &mut buffer[read..]; at += read as u64; }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}
