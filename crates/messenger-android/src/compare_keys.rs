//! The public keys a person can compare for an encrypted chat. Read only: it opens the saved
//! device state and nothing else, and only public identity keys leave this module.

use crate::{e2ee_connector::load_state, e2ee_store::EncryptedFileStore};
use messenger_e2ee::device::RegistrationStatus;
use std::{fmt::Write, path::Path};

/// Upper-case hex bytes with a space between them.
fn hex(key: &[u8; 32]) -> String {
    let mut out = String::with_capacity(95);
    for byte in key {
        if !out.is_empty() {
            out.push(' ');
        }
        let _ = write!(out, "{byte:02X}");
    }
    out
}

/// This device's key (empty when it has none), then `member, device, key` for every saved
/// identity of each of `members`. `None` when the store cannot be read.
pub(crate) fn keys(directory: &Path, account: &str, data_key: &[u8], members: &[String]) -> Option<Vec<String>> {
    let store = EncryptedFileStore::new(directory, account, data_key).ok()?;
    let Some(state) = load_state(&store, account.parse().ok()?).ok()? else {
        return Some(vec![String::new()]);
    };
    let registered = state.status() == RegistrationStatus::Registered;
    let mut answer = vec![if registered { hex(state.identity_public().raw()) } else { String::new() }];
    for member in members {
        for (device, key) in state.remote_identities(member) {
            if member == account && state.wa_device_id().map(u32::from) == Some(device) {
                continue;
            }
            answer.extend([member.clone(), device.to_string(), hex(&key)]);
        }
    }
    Some(answer)
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::*;
    use crate::inbox_jni::{identifier, read_path};
    use jni::{
        JNIEnv,
        objects::{JByteArray, JClass, JObject, JObjectArray, JString},
        sys::jobjectArray,
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        ptr,
    };
    use zeroize::Zeroizing;

    /// See [`keys`]; null when it cannot be read. Reads a file; call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCompareKeys_keysNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        directory: JString<'_>,
        account: JString<'_>,
        data_key: JByteArray<'_>,
        members: JObjectArray<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let directory = read_path(&mut env, &directory).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let data_key = Zeroizing::new(env.convert_byte_array(&data_key).ok()?);
            let mut wanted = Vec::new();
            for index in 0..env.get_array_length(&members).ok()? {
                let member = JString::from(env.get_object_array_element(&members, index).ok()?);
                wanted.push(identifier(&mut env, &member).ok()?);
                env.delete_local_ref(member).ok()?;
            }
            let answer = keys(Path::new(&directory), &account, &data_key, &wanted)?;
            let array = env.new_object_array(answer.len() as i32, "java/lang/String", JObject::null()).ok()?;
            for (index, value) in answer.iter().enumerate() {
                let text = env.auto_local(env.new_string(value).ok()?);
                env.set_object_array_element(&array, index as i32, &text).ok()?;
            }
            Some(array.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_e2ee::device::DeviceState;
    use rand::rngs::OsRng;
    use std::path::PathBuf;

    const ACCOUNT: &str = "100000000000001";
    const SAM: &str = "100000000000002";
    const NOBODY: &str = "100000000000003";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("compare-keys-{name}-{}-{}", std::process::id(), rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    fn wanted(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    /// A registered state as device 7, with the given remembered identities, saved in `dir`.
    fn save(dir: &Path, registered: bool, identities: &[(&str, u32, u8)]) -> String {
        let state = DeviceState::generate(ACCOUNT.parse().unwrap(), &mut OsRng);
        let own = hex(state.identity_public().raw());
        let mut json: serde_json::Value = serde_json::from_slice(&state.to_bytes()).unwrap();
        for (user, device, fill) in identities {
            json["identities"][format!("{user}.{device}")] = format!("{fill:02x}").repeat(32).into();
        }
        if registered {
            json["status"] = serde_json::to_value(RegistrationStatus::Registered).unwrap();
            json["wa_device_id"] = 7.into();
        }
        EncryptedFileStore::new(dir, ACCOUNT, &[1; 32]).unwrap().write(&serde_json::to_vec(&json).unwrap()).unwrap();
        own
    }

    #[test]
    fn a_key_is_upper_case_hex_bytes_with_spaces() {
        let mut raw = [0xab; 32];
        raw[0] = 0;
        raw[31] = 0x0f;
        assert_eq!(hex(&raw), format!("00 {}0F", "AB ".repeat(30)));
    }

    #[test]
    fn the_answer_is_public_keys_only_for_each_device_of_each_member() {
        let dir = scratch("devices");
        let own = save(&dir, true, &[(SAM, 12, 0x22), (SAM, 2, 0x11), (ACCOUNT, 7, 0x33), (ACCOUNT, 0, 0x44), ("9", 1, 0x55)]);
        let before = std::fs::read(dir.join(format!("e2ee-device-{ACCOUNT}.bin"))).unwrap();
        let key = |fill: u8| hex(&[fill; 32]);
        // The whole answer, so that nothing else, private or not, can be in it. NOBODY has no saved key.
        assert_eq!(
            keys(&dir, ACCOUNT, &[1; 32], &wanted(&[SAM, NOBODY, ACCOUNT])).unwrap(),
            [own, SAM.into(), "2".into(), key(0x11), SAM.into(), "12".into(), key(0x22), ACCOUNT.into(), "0".into(), key(0x44)]
        );
        assert_eq!(std::fs::read(dir.join(format!("e2ee-device-{ACCOUNT}.bin"))).unwrap(), before);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_phone_that_is_not_set_up_has_no_key_of_its_own() {
        let dir = scratch("none");
        assert_eq!(keys(&dir, ACCOUNT, &[1; 32], &wanted(&[SAM])).unwrap(), [""]);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        save(&dir, false, &[]);
        assert_eq!(keys(&dir, ACCOUNT, &[1; 32], &wanted(&[SAM])).unwrap(), [""]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_store_that_cannot_be_read_gives_no_answer() {
        let dir = scratch("unreadable");
        save(&dir, true, &[]);
        assert_eq!(keys(&dir, ACCOUNT, &[2; 32], &[]), None);
        assert_eq!(keys(&dir, ACCOUNT, &[1; 31], &[]), None);
        std::fs::write(dir.join(format!("e2ee-device-{ACCOUNT}.bin")), b"not a state").unwrap();
        assert_eq!(keys(&dir, ACCOUNT, &[1; 32], &[]), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
