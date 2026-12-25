//! A fresh address for a file whose old one has run out.
//!
//! The server finds the file by values it cannot read: names hashed to a point and multiplied
//! with a secret of the storage, and the message's time under an order-preserving cipher.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use curve25519_dalek::{ristretto::RistrettoPoint, scalar::Scalar};
use messenger_signal::kdf::{hkdf_sha256, hmac_sha256};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use crate::device::key_bytes;
use crate::restore::{Post, Trouble, ask, text};
use crate::{Error, Member};

/// What asking for an address takes, apart from the keys that open messages.
pub struct FileKeys {
    device_id: String,
    backup_id: String,
    mailbox_root_key: Zeroizing<Vec<u8>>,
    ocmf_client_state: Zeroizing<Vec<u8>>,
}

impl Member {
    pub fn file_keys(&self) -> FileKeys {
        FileKeys {
            device_id: self.device_id.clone(),
            backup_id: self.backup_id.clone(),
            mailbox_root_key: self.mailbox_root_key.clone(),
            ocmf_client_state: self.ocmf_client_state.clone(),
        }
    }
}

pub struct File<'a> {
    pub thread_id: &'a str,
    pub message_id: &'a str,
    pub object_id: &'a str,
    /// `image`, `video`, `gif`, `audio`, `file`, `sticker`, `preview` for the still of a video, or
    /// `xma` for a card's picture.
    pub media_type: &'a str,
    pub sent_ms: u64,
}

fn hidden(state: &Scalar, scope: &str, name: &str) -> String {
    let hash: [u8; 64] = Sha512::digest(hmac_sha256(scope.as_bytes(), &[name.as_bytes()])).into();
    STANDARD.encode((RistrettoPoint::from_uniform_bytes(&hash) * state).compress().as_bytes())
}

/// Where the storage sorts a message: its whole seconds, and a part taken from its ID.
fn sort_order(sent_ms: u64, message_id: &str) -> u64 {
    let made_ms = message_id.parse::<i64>().map_or(0, |id| (id as u64 >> 22) & ((1 << 41) - 1));
    sent_ms / 1_000 * 1_000 + made_ms % 100_000 / 100
}

fn sort_key(mailbox_root: &[u8], thread_id: &str, order: u64) -> Result<String, Error> {
    let bytes = order.to_be_bytes();
    let [0, 0, plain @ ..] = &bytes else { return Err(Error::Malformed) };
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf_sha256(Some(&[0; 10]), mailbox_root, format!("thread_ope_key_{thread_id}").as_bytes(), &mut *key).map_err(|_| Error::Malformed)?;
    let mut out = String::from("01");
    for (at, byte) in plain.iter().enumerate() {
        let mut block = [0u8; 16];
        // Which byte it is, then the bytes before it, always at full length.
        let mut before = [0u8; 7];
        before[0] = at as u8;
        before[1..=at].copy_from_slice(&plain[..at]);
        hkdf_sha256(None, &*key, &before, &mut block).map_err(|_| Error::Malformed)?;
        let sum = u128::from_be_bytes(block).wrapping_add(u128::from(*byte));
        out.push_str(&format!("{sum:032X}"));
    }
    Ok(out)
}

fn payload(keys: &FileKeys, file: &File<'_>) -> Result<Zeroizing<String>, Error> {
    let state = Zeroizing::new(Option::<Scalar>::from(Scalar::from_canonical_bytes(*key_bytes(&keys.ocmf_client_state)?)).ok_or(Error::Malformed)?);
    let device: u64 = keys.device_id.parse().map_err(|_| Error::Malformed)?;
    let hide = |scope: &str, name: &str| hidden(&state, scope, name);
    let index = json!([keys.backup_id, file.object_id]).to_string();
    let order = sort_order(file.sent_ms, file.message_id);
    Ok(Zeroizing::new(json!({
        "access_token_secret": null,
        "attachment_index_key": hide("attachment_key_scope", &index),
        "backup_ent_fbid": -8,
        "backup_id": keys.backup_id,
        "delivery_object_id": file.object_id,
        "device_id": device,
        "isOpenEB": 0,
        "mailbox_partial_id": hide("mailbox_id_scope", &keys.backup_id),
        "media_type": file.media_type,
        "message_partial_id": hide("message_id_scope", file.message_id),
        "primary_key_secret": null,
        "product_type": "msgr",
        "raw_identifiers": { "otid": file.message_id, "server_thread_key": null, "timestamp": order.to_string() },
        "raw_tokens": {
            "mailbox_root_key": STANDARD.encode(&keys.mailbox_root_key),
            "ocmf_client_state_blob": STANDARD.encode(&keys.ocmf_client_state),
        },
        "salt_partial_access_token": hide("attachment_token_salt_scope", &json!([file.message_id, file.object_id]).to_string()),
        "salt_partial_attachment_index_key": hide("attachment_key_salt_scope", &index),
        "salt_partial_id": hide("attachment_token_salt_scope", file.message_id),
        "sort_key": sort_key(&keys.mailbox_root_key, file.thread_id, order)?,
        "thread_id": file.thread_id,
        "thread_partial_id": hide("thread_id_scope", file.thread_id),
    }).to_string()))
}

/// The new path of a file on the download hosts. Changes nothing on the server.
/// [`Trouble::Refused`] when the storage does not have the file.
pub fn fresh_path(post: &mut Post<'_>, keys: &FileKeys, file: &File<'_>) -> Result<String, Trouble> {
    let name = "EBBatchRequestResignCdnUrlQuery";
    let payload = payload(keys, file).map_err(|error| Trouble::Crypto(name, error))?;
    let viewer = ask(post, "24784488421147370", name, "viewer",
        json!({ "request": [{ "instance_key": file.object_id, "payload": &**payload }] }))?;
    let answers = &viewer["messenger_default_encrypted_backup"]["mailbox"]["batch_resigned_attachment_cdn_url"];
    let answer: &Value = answers.as_array().ok_or(Trouble::Shape(name))?.iter()
        .find(|answer| answer["instance_key"] == file.object_id).ok_or(Trouble::Shape(name))?;
    // A path without a file is how some refusals look.
    text(answer, "path").filter(|path| path.starts_with('/') && !path.contains("0_0_0_.enc"))
        .map(str::to_owned).ok_or(Trouble::Refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> FileKeys {
        FileKeys { device_id: "77".into(), backup_id: "9".into(), mailbox_root_key: vec![5; 32].into(), ocmf_client_state: vec![5; 32].into() }
    }

    const FILE: File<'_> = File {
        thread_id: "100000000000002", message_id: "7400000000000000001", object_id: "object", media_type: "sticker", sent_ms: 1_766_480_000_000,
    };

    /// The expected values were worked out apart from this code, with another implementation of the group.
    #[test]
    fn the_hidden_names_and_the_sort_key_are_as_another_implementation_makes_them() {
        let made: Value = serde_json::from_str(&payload(&keys(), &FILE).unwrap()).unwrap();
        assert_eq!(made["mailbox_partial_id"], "aoOYKVEQqMtU06k/MvTMPwSfMDH/bkECy2wWKtxkH1k=");
        assert_eq!(made["attachment_index_key"], "eGSjc1hhhXlJ6P90TUxadcdZtWur7XJtJ0qpmrEItgU=");
        assert_eq!(made["raw_identifiers"]["timestamp"], "1766480000853");
        assert_eq!(made["sort_key"], "0116AA7187B46330D1DA931C3AC2A2F9C8728D2D6B4A3863883ED13D030CFF7490DB2640C3BA31549DAF7D7176AA58AF3D3D921FE26BADB21AEBB30893FAAA4A0C8191C9D9DCB93E738358AF733A24AB6820656BAB18B11391BFAD90D3D89A3CDE");
        assert_eq!((&made["device_id"], &made["media_type"]), (&json!(77), &json!("sticker")));
    }

    #[test]
    fn a_path_is_taken_only_for_the_file_asked_for() {
        let answer = |key: &str, path: Value| json!({ "viewer": { "messenger_default_encrypted_backup": { "mailbox": {
            "batch_resigned_attachment_cdn_url": [{ "instance_key": key, "path": path }] } } } });
        let ask = |answer: Option<Value>| fresh_path(&mut |_| answer.clone(), &keys(), &FILE);
        assert_eq!(ask(Some(answer("object", json!("/v/a.enc?oh=1")))), Ok("/v/a.enc?oh=1".into()));
        assert_eq!(ask(Some(answer("object", Value::Null))), Err(Trouble::Refused));
        assert_eq!(ask(Some(answer("object", json!("/v/0_0_0_.enc")))), Err(Trouble::Refused));
        assert_eq!(ask(Some(answer("object", json!("https://evil.test/a")))), Err(Trouble::Refused));
        assert!(matches!(ask(Some(answer("another", json!("/v/a.enc")))), Err(Trouble::Shape(_))));
        assert_eq!(ask(None), Err(Trouble::NoAnswer));
    }
}
