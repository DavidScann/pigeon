//! Local drafts of the signed-in composer. No outbox or delivery state lives here.
//! All calls run on the serial draft worker. Clearing must finish before a send.
use crate::{
    e2ee_store::EncryptedFileStore,
    web_connector::{SEND_ENCRYPTED, SEND_PLAIN},
};
use std::path::Path;
use zeroize::Zeroizing;

const MAX_BODY: usize = 64 * 1024;
const MAX_ID: usize = 512;
const MAX_MENTIONS: usize = 4 * 1024;
/// Marks a record that carries mentions. No reply ID is this long, so v1 cannot start with it.
const WITH_MENTIONS: u16 = u16::MAX;

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && !id.chars().any(char::is_control)
}

fn slot(
    directory: &Path,
    account: &str,
    key: &[u8],
    route: i32,
    thread: &str,
) -> Option<EncryptedFileStore> {
    if !matches!(route, SEND_PLAIN | SEND_ENCRYPTED) || !valid_id(thread) {
        return None;
    }
    Some(
        EncryptedFileStore::new(directory, account, key)
            .ok()?
            .draft(route as u8, thread),
    )
}

// The v1 record is a two-byte reply ID length, that many UTF-8 bytes, then the
// UTF-8 body. Never keep a copy of an original that could later be unsent.
// A draft with mentions puts `WITH_MENTIONS` in front, then the same reply ID,
// then the composer's mention spans with their own length, then the body. A
// draft without mentions stays a v1 record.
fn write(file: &EncryptedFileStore, text: &str, reply: Option<&str>, mentions: &str) -> Option<()> {
    if text.len() > MAX_BODY || reply.is_some_and(|id| !valid_id(id)) || mentions.len() > MAX_MENTIONS {
        return None;
    }
    if text.is_empty() && reply.is_none() {
        return file.erase().ok();
    }
    let reply = reply.unwrap_or_default();
    let mut bytes = Zeroizing::new(Vec::with_capacity(6 + text.len() + reply.len() + mentions.len()));
    if !mentions.is_empty() {
        bytes.extend_from_slice(&WITH_MENTIONS.to_be_bytes());
    }
    bytes.extend_from_slice(&(reply.len() as u16).to_be_bytes());
    bytes.extend_from_slice(reply.as_bytes());
    if !mentions.is_empty() {
        bytes.extend_from_slice(&(mentions.len() as u16).to_be_bytes());
        bytes.extend_from_slice(mentions.as_bytes());
    }
    bytes.extend_from_slice(text.as_bytes());
    file.write(&bytes).ok()
}

struct Draft {
    body: Zeroizing<String>,
    reply: Option<Zeroizing<String>>,
    mentions: Zeroizing<String>,
}

/// One length-prefixed string and what follows it.
fn part(bytes: &[u8]) -> Option<(&str, &[u8])> {
    let n = u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?) as usize;
    Some((std::str::from_utf8(bytes.get(2..2 + n)?).ok()?, bytes.get(2 + n..)?))
}

fn load(file: &EncryptedFileStore) -> Option<Draft> {
    let Some(bytes) = file.read().ok()? else {
        return Some(Draft { body: Zeroizing::default(), reply: None, mentions: Zeroizing::default() });
    };
    let marked = bytes.get(..2)? == WITH_MENTIONS.to_be_bytes();
    let (reply, mut rest) = part(if marked { &bytes[2..] } else { &bytes[..] })?;
    let mut mentions = "";
    if marked {
        (mentions, rest) = part(rest)?;
        if mentions.is_empty() || mentions.len() > MAX_MENTIONS {
            return None;
        }
    }
    let body = std::str::from_utf8(rest).ok()?;
    if body.len() > MAX_BODY
        || (reply.is_empty() && body.is_empty())
        || (!reply.is_empty() && !valid_id(reply))
    {
        return None;
    }
    Some(Draft {
        body: Zeroizing::new(body.to_owned()),
        reply: (!reply.is_empty()).then(|| Zeroizing::new(reply.to_owned())),
        mentions: Zeroizing::new(mentions.to_owned()),
    })
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
fn excerpt(directory: &Path, account: &str, thread: &str, id: &str) -> Option<String> {
    let db = directory.join(format!("web-inbox-{account}.sqlite"));
    crate::inbox_jni::READER.with(|reader| {
        reader.borrow_mut().reply_excerpt(&db, account, thread, id).ok().flatten()
    })
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_draftPreviewNative(
    mut env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    directory: jni::objects::JString<'_>,
    account: jni::objects::JString<'_>,
    key: jni::objects::JByteArray<'_>,
    route: i32,
    thread: jni::objects::JString<'_>,
) -> jni::sys::jstring {
    use crate::inbox_jni::{identifier, read_path};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    catch_unwind(AssertUnwindSafe(|| {
        let directory = read_path(&mut env, &directory).ok()?;
        let directory = Path::new(&directory);
        let account = identifier(&mut env, &account).ok()?;
        let thread = identifier(&mut env, &thread).ok()?;
        if key.is_null() || env.get_array_length(&key).ok()? != crate::e2ee_store::KEY_BYTES as i32
        {
            return None;
        }
        let key = Zeroizing::new(env.convert_byte_array(&key).ok()?);
        let file = slot(directory, &account, &key, route, &thread)?;
        let Draft { body, reply: quote, .. } = load(&file)?;
        if body.is_empty() && quote.is_none() {
            return None;
        }
        // Reuse the same eligibility check as the editor only for actual drafts.
        // A cached list row may now be a group or have changed encryption.
        let db = directory.join(format!("web-inbox-{account}.sqlite"));
        if crate::web_connector::send_kind(&db, &account, &thread) != route {
            return None;
        }
        let mut chars = body.chars();
        let mut excerpt = Zeroizing::new(chars.by_ref().take(160).collect::<String>());
        if chars.next().is_some() {
            excerpt.push('…');
        }
        Some(env.new_string(excerpt.as_str()).ok()?.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_draftNative(
    mut env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    directory: jni::objects::JString<'_>,
    account: jni::objects::JString<'_>,
    key: jni::objects::JByteArray<'_>,
    route: i32,
    thread: jni::objects::JString<'_>,
    text: jni::objects::JString<'_>,
    reply: jni::objects::JString<'_>,
    mentions: jni::objects::JString<'_>,
) -> jni::sys::jobjectArray {
    use crate::inbox_jni::{identifier, read_path, read_text};
    use jni::objects::JObject;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    catch_unwind(AssertUnwindSafe(|| {
        let directory = read_path(&mut env, &directory).ok()?;
        let directory = Path::new(&directory);
        let account = identifier(&mut env, &account).ok()?;
        let thread = identifier(&mut env, &thread).ok()?;
        if key.is_null() || env.get_array_length(&key).ok()? != crate::e2ee_store::KEY_BYTES as i32
        {
            return None;
        }
        let key = Zeroizing::new(env.convert_byte_array(&key).ok()?);
        let file = slot(directory, &account, &key, route, &thread)?;
        let array = env
            .new_object_array(
                if text.is_null() { 4 } else { 0 },
                "java/lang/String",
                JObject::null(),
            )
            .ok()?;
        if text.is_null() {
            if !reply.is_null() || !mentions.is_null() {
                return None;
            }
            let Draft { body, reply: quote, mentions } = load(&file)?;
            let spans = env.new_string(mentions.as_str()).ok()?;
            env.set_object_array_element(&array, 3, spans).ok()?;
            let value = env.new_string(body.as_str()).ok()?;
            env.set_object_array_element(&array, 0, value).ok()?;
            if let Some(quote) = quote {
                let id = env.new_string(quote.as_str()).ok()?;
                env.set_object_array_element(&array, 1, id).ok()?;
                if let Some(label) = excerpt(directory, &account, &thread, &quote) {
                    let value = env.new_string(label).ok()?;
                    env.set_object_array_element(&array, 2, value).ok()?;
                }
            }
        } else {
            let text = Zeroizing::new(read_text(&mut env, &text, MAX_BODY as i32).ok()?);
            let reply = if reply.is_null() {
                None
            } else {
                Some(identifier(&mut env, &reply).ok()?)
            };
            let mentions = Zeroizing::new(if mentions.is_null() {
                String::new()
            } else {
                read_text(&mut env, &mentions, MAX_MENTIONS as i32).ok()?
            });
            write(&file, &text, reply.as_deref(), &mentions)?;
        }
        Some(array.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn encrypted_drafts_are_local_to_one_account_route_and_thread() {
        let dir = std::env::temp_dir().join(format!("messengpui-drafts-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let draft = |account, route, thread| slot(&dir, account, &[7; 32], route, thread).unwrap();
        let a = draft("71", SEND_PLAIN, "../thread");
        let b = draft("71", SEND_ENCRYPTED, "../thread");
        let c = draft("72", SEND_PLAIN, "../thread");
        let d = draft("71", SEND_PLAIN, "thread");
        assert_eq!(a.path().parent(), Some(dir.as_path()));
        assert!(
            !a.path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .contains("thread")
        );
        assert!(load(&a).unwrap().body.is_empty());
        write(&a, "synthetic 🍎\nsecond line", Some("quoted"), "").unwrap();
        let bytes = fs::read(a.path()).unwrap();
        for value in ["synthetic", "quoted"] {
            assert!(!bytes.windows(value.len()).any(|p| p == value.as_bytes()));
        }
        for other in [&b, &c, &d] {
            assert!(load(other).unwrap().body.is_empty());
            fs::write(other.path(), &bytes).unwrap();
            assert!(load(other).is_none());
            other.erase().unwrap();
        }
        let Draft { body: text, reply: id, .. } = load(&draft("71", SEND_PLAIN, "../thread")).unwrap();
        assert_eq!(text.as_str(), "synthetic 🍎\nsecond line");
        assert_eq!(id.unwrap().as_str(), "quoted");
        assert!(load(&slot(&dir, "71", &[8; 32], SEND_PLAIN, "../thread").unwrap()).is_none());
        assert!(write(&a, &"🚲".repeat(MAX_BODY / 4 + 1), None, "").is_none());
        assert!(write(&a, "", Some("bad\nid"), "").is_none());
        assert!(write(&a, "", Some(""), "").is_none());
        assert_eq!(load(&a).unwrap().body.as_str(), text.as_str());
        write(&a, "", Some("quoted"), "").unwrap();
        assert_eq!(load(&a).unwrap().reply.unwrap().as_str(), "quoted");
        write(&b, "kept", None, "").unwrap();
        write(&a, "", None, "").unwrap();
        assert!(!a.path().exists());
        assert!(load(&a).unwrap().body.is_empty());
        assert_eq!(load(&b).unwrap().body.as_str(), "kept");
        for invalid in [
            vec![],
            vec![0, 5],
            vec![0, 0, 0xff],
            vec![0, 0],
            vec![0, 1, 10],
        ] {
            a.write(&invalid).unwrap();
            assert!(load(&a).is_none());
        }
        assert!(slot(&dir, "71", &[7; 32], 0, "T").is_none());
        assert!(slot(&dir, "71", &[7; 32], SEND_PLAIN, "").is_none());
        assert!(slot(&dir, "7/1", &[7; 32], SEND_PLAIN, "T").is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mentions_are_saved_with_a_draft_and_a_draft_without_them_keeps_its_old_bytes() {
        let dir = std::env::temp_dir().join(format!("messengpui-draft-mentions-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = slot(&dir, "71", &[7; 32], SEND_PLAIN, "thread").unwrap();
        write(&file, "hi", Some("q"), "").unwrap();
        assert_eq!(file.read().unwrap().unwrap().as_slice(), b"\0\x01qhi");
        for reply in [None, Some("q")] {
            write(&file, "@Ana 🍎", reply, "0,4,8").unwrap();
            let draft = load(&file).unwrap();
            assert_eq!((draft.body.as_str(), draft.mentions.as_str()), ("@Ana 🍎", "0,4,8"));
            assert_eq!(draft.reply.as_ref().map(|id| id.as_str()), reply);
        }
        assert!(write(&file, "@Ana", None, &"1".repeat(MAX_MENTIONS + 1)).is_none());
        for invalid in [vec![255, 255], vec![255, 255, 0, 0], vec![255, 255, 0, 0, 0, 0, b'x'], vec![255, 255, 0, 0, 0, 9, b'1']] {
            file.write(&invalid).unwrap();
            assert!(load(&file).is_none(), "{invalid:?}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
