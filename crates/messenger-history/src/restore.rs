//! The requests of a restore and how their answers are read.
//!
//! No networking here: every request goes through a function the caller gives, which posts
//! it once. The order is [`find_backup`], [`open_vault`], [`code_from_pin`],
//! [`open_backup`], [`crate::Enrolment::prepare`], [`join`], then [`page`].
//!
//! Two of them last: [`code_from_pin`] spends one of the vault's ten tries, whatever comes
//! of it, and [`join`] adds a device to the account. Neither is ever repeated here.
//!
//! Document IDs, names and fields were checked in the web client's own files on 2026-12-25.

use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use messenger_protocol::e2ee_message::Content;
use messenger_protocol::e2ee_message::application::ApplicationMeta;
use rand::{CryptoRng, RngCore};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::copies::{Copy, KeyMaker, MessageKey, SealedKey, open_copy};
use crate::enrol::{Enrolment, Member};
use crate::epoch::{Epochs, NewerEpoch, OlderEpoch, parse_sequence};
use crate::message::{EncryptionVersion, MAX_SUPPLEMENTS, Opened, Stanza, Thread, open_stanza, open_unencrypted};
use crate::pin::{PinKeys, PinLogin};
use crate::{EncryptedSecrets, Error, RecoveryKey, VirtualDevice, answer_is_signed, check_id, recovery_code, vouched_for};

/// A login is not started with this many tries left or fewer: after the last one the
/// history can never be opened again.
pub const TRIES_KEPT: u64 = 3;
/// Most messages read from one page.
const MAX_PAGE: usize = 500;

/// One request, to be posted once.
pub struct Ask {
    pub doc_id: &'static str,
    pub name: &'static str,
    /// JSON. Wiped by whoever posts it: it can hold keys.
    pub variables: Zeroizing<String>,
}

/// Why a restore stopped. No variant carries an identifier, a key or the server's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No readable answer came. Whether the request took effect is not known.
    NoAnswer,
    /// The server answered that it will not.
    Refused,
    /// An answer lacks something it must have; the name says which request.
    Shape(&'static str),
    /// Something did not open or did not check out.
    Crypto(&'static str, Error),
    NoBackup,
    /// The backup has no PIN.
    NoPin,
    /// Too few tries are left to spend one here, or the server did not say how many.
    FewTries(Option<u64>),
    /// With the tries left, when known.
    WrongPin(Option<u64>),
    /// Secure storage was turned off or replaced. What this phone keeps of it is void.
    Gone,
    ThreadUnknown,
}

/// Posts one request and gives the body's `data`, or nothing.
pub type Post<'a> = dyn FnMut(&Ask) -> Option<Value> + 'a;

pub(crate) fn ask(post: &mut Post<'_>, doc_id: &'static str, name: &'static str, field: &str, variables: Value) -> Result<Value, Trouble> {
    let request = Ask { doc_id, name, variables: Zeroizing::new(variables.to_string()) };
    let mut data = post(&request).ok_or(Trouble::NoAnswer)?;
    match data.get_mut(field).map(Value::take) {
        Some(value) if value.is_object() => Ok(value),
        Some(Value::Null) => Err(Trouble::Refused),
        _ => Err(Trouble::Shape(name)),
    }
}

pub(crate) fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value[name].as_str().filter(|text| !text.is_empty())
}

fn std64(value: &Value) -> Option<Vec<u8>> {
    STANDARD.decode(value.as_str()?).ok()
}

fn url64(value: &Value) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(value.as_str()?.trim_end_matches('=')).ok()
}

/// A count or a time, written as a number or as text.
fn int(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

/// The account's secure storage.
pub struct Backup {
    pub id: String,
    /// Whose ID the recovery code belongs with, when that is not the account.
    delegator: Option<String>,
    pin: Option<String>,
}

impl Backup {
    pub fn has_pin(&self) -> bool {
        self.pin.is_some()
    }
}

/// Look the storage up. Changes nothing.
pub fn find_backup(post: &mut Post<'_>) -> Result<Backup, Trouble> {
    let name = "useMWEncryptedBackupsFetchBackupIdsV2Query";
    let found = match ask(post, "25220416984279164", name, "xfb_backup", json!({})) {
        Err(Trouble::Refused) => return Err(Trouble::NoBackup),
        other => other?,
    };
    let id = text(&found, "id").filter(|id| check_id(id).is_ok()).ok_or(Trouble::NoBackup)?;
    let pin = found["virtual_devices"].as_array().into_iter().flatten().rev()
        .find(|device| device["device_type"] == "HSM")
        .and_then(|device| text(device, "client_generated_id"));
    Ok(Backup {
        id: id.to_owned(),
        delegator: text(&found, "encryption_management_delegator_id").map(str::to_owned),
        pin: pin.map(str::to_owned),
    })
}

/// The vault that keeps the recovery code for the PIN.
pub struct Vault {
    pub(crate) id: String,
    pub(crate) signing_key: Vec<u8>,
    /// Tries left, of ten.
    pub tries: Option<u64>,
}

fn vault_request(id: &str) -> Value {
    json!({ "fbid": id, "product_use_case": "MSGR_ENC_BACKUP", "vesta_client_api_version": 6 })
}

/// Reach the vault and see how many tries are left. Spends none.
pub fn open_vault(post: &mut Post<'_>, backup: &Backup) -> Result<Vault, Trouble> {
    let name = "VestaServerGraphQLLoginProviderInitQuery";
    let id = backup.pin.as_deref().ok_or(Trouble::NoPin)?;
    let answer = ask(post, "28587565877599806", name, "fbid_based_auth_layer_vesta_login_init",
        json!({ "request": vault_request(id) }))?;
    if answer["is_registered"] != true {
        return Err(Trouble::NoPin);
    }
    let bytes = |field: &str| url64(&answer[field]).ok_or(Trouble::Shape(name));
    let signing_key = bytes("base64url_encoded_island_ed25519_pub")?;
    let genuine = vouched_for(&bytes("base64url_encoded_island_rsa_pub")?, &bytes("base64url_encoded_island_rsa_pub_signature")?)
        && vouched_for(&signing_key, &bytes("base64url_encoded_island_ed25519_pub_signature")?);
    if !genuine || signing_key.len() != 32 {
        return Err(Trouble::Crypto(name, Error::Decrypt));
    }
    Ok(Vault { id: id.to_owned(), signing_key, tries: int(&answer["attempts_remaining"]) })
}

/// Exchange the PIN for the recovery code. **Spends a try**, unless it returns
/// [`Trouble::FewTries`].
pub fn code_from_pin<R: RngCore + CryptoRng>(
    post: &mut Post<'_>,
    vault: Vault,
    pin: &[u8],
    rng: &mut R,
) -> Result<Zeroizing<Vec<u8>>, Trouble> {
    let login = PinLogin::begin(pin, rng).map_err(|error| Trouble::Crypto("pin", error))?;
    code_with(post, vault, login)
}

pub(crate) fn code_with(post: &mut Post<'_>, vault: Vault, login: PinLogin) -> Result<Zeroizing<Vec<u8>>, Trouble> {
    if vault.tries.is_none_or(|tries| tries <= TRIES_KEPT) {
        return Err(Trouble::FewTries(vault.tries));
    }
    let after = vault.tries.map(|tries| tries - 1);
    let mut input = vault_request(&vault.id);
    input["vesta_client_protocol_version"] = json!(1);
    input["base64url_encoded_opaque_l1"] = json!(URL_SAFE_NO_PAD.encode(login.first_message()));
    let name = "VestaServerGraphQLLoginProviderBeginLoginMutation";
    let answer = ask(post, "28781838094734033", name, "fbid_based_auth_layer_vesta_begin_login", json!({ "input": input }))?;
    let bytes = |field: &str| url64(&answer[field]).ok_or(Trouble::Shape(name));
    let (second, signature) = (bytes("base64url_encoded_opaque_l2")?, bytes("base64url_encoded_opaque_l2_sig")?);
    if !answer_is_signed(&vault.signing_key, &second, &signature) {
        return Err(Trouble::Crypto(name, Error::Decrypt));
    }
    let keys: PinKeys = login.finish(&second).map_err(|error| match error {
        Error::WrongPin => Trouble::WrongPin(after),
        other => Trouble::Crypto(name, other),
    })?;

    let name = "VestaServerGraphQLLoginProviderFinishLoginMutation";
    if let Some(input) = input.as_object_mut() {
        input.remove("base64url_encoded_opaque_l1");
    }
    input["base64url_encoded_opaque_l3"] = json!(URL_SAFE_NO_PAD.encode(keys.message));
    let answer = ask(post, "28557176640587196", name, "fbid_based_auth_layer_vesta_finish_login_v2", json!({ "input": input }))?;
    if answer["__typename"] == "XFBVestaError" || answer["login_success"] != true {
        return Err(Trouble::Refused);
    }
    let payload = url64(&answer["base64url_encoded_login_payload"]).ok_or(Trouble::Shape(name))?;
    recovery_code(&payload, &keys).map_err(|error| Trouble::Crypto(name, error))
}

/// Open the storage with the recovery code: the keys that joining needs, and every epoch.
/// Changes nothing.
pub fn open_backup(
    post: &mut Post<'_>,
    backup: &Backup,
    account: &str,
    code: &[u8],
) -> Result<(RecoveryKey, VirtualDevice, Epochs), Trouble> {
    let name = "EBAddDeviceGraphQLEBFetchVirtualDeviceInfoQuery";
    let wrong = |error| Trouble::Crypto(name, error);
    let owner = backup.delegator.as_deref().unwrap_or(account);
    let code = core::str::from_utf8(code).map_err(|_| wrong(Error::Malformed))?;
    let key = RecoveryKey::derive(code, owner).map_err(wrong)?;
    let answer = ask(post, "27078903168382564", name, "fetch_virtual_device_info_for_device_addition_v2",
        json!({ "request_uuid": owner, "virtual_device_id": STANDARD.encode(key.virtual_device_id()) }))?;
    if answer["ok"] != true {
        return Err(Trouble::Refused);
    }
    let data = &answer["data"];
    let sealed = &data["encrypted_secret_values"];
    let secret = |field: &str| std64(&sealed[field]).ok_or(Trouble::Shape(name));
    let device = VirtualDevice::open(&key, &EncryptedSecrets {
        epoch_anon_id: &secret("encrypted_epoch_anon_id")?,
        epoch_root_key: &secret("encrypted_epoch_root_key")?,
        epoch_storage_private_key: &secret("encrypted_epoch_storage_private_key")?,
        mailbox_root_key: &secret("encrypted_mailbox_root_key_blob")?,
        ocmf_client_state: &secret("encrypted_ocmf_client_state")?,
    }).map_err(wrong)?;
    let epochs = walk(&device, data).map_err(wrong)?;
    Ok((key, device, epochs))
}

/// Every epoch, from the one the virtual device was made in to the newest and to the oldest.
fn walk(device: &VirtualDevice, data: &Value) -> Result<Epochs, Error> {
    let base = text(data, "epoch_id").ok_or(Error::Malformed)?;
    let last = text(data, "last_epoch_id").ok_or(Error::Malformed)?;
    let listed: HashMap<&str, &Value> = data["sync_epochs"].as_array().into_iter().flatten()
        .filter_map(|epoch| Some((text(epoch, "epoch_id")?, epoch)))
        .collect();
    let mut epochs = device.epochs(base, None)?;
    // Each step names an epoch not yet in the chain, so both loops end.
    let mut at = base;
    while at != last {
        let next = listed.get(at).and_then(|epoch| text(epoch, "next_epoch_id")).ok_or(Error::UnknownEpoch)?;
        let epoch = listed.get(next).ok_or(Error::UnknownEpoch)?;
        let sender = std64(&epoch["epoch_auth_public_key"]).and_then(|key| key.try_into().ok()).ok_or(Error::Malformed)?;
        epochs.add_newer(device, &NewerEpoch {
            from_epoch_id: at,
            epoch_id: next,
            sequence: parse_sequence(text(epoch, "epoch_anon_id").ok_or(Error::Malformed)?.as_bytes())?,
            sender_auth_public: &sender,
            encrypted_entropy: &std64(&epoch["encrypted_epoch_key"]).ok_or(Error::Malformed)?,
            psk_fingerprint: None,
            from_root_fingerprint: None,
            root_fingerprint: None,
        })?;
        at = next;
    }
    at = base;
    while let Some(epoch) = listed.get(at)
        && let Some(previous) = text(epoch, "prev_epoch_id")
        && listed.contains_key(previous)
    {
        let older = &epoch["epoch_data_v2"];
        let (Some(anon_id), Some(root)) = (std64(&older["epoch_anon_id"]), std64(&older["epoch_root_key"])) else {
            // Older messages stay closed; the newer ones are worth having.
            break;
        };
        epochs.add_older(&OlderEpoch {
            from_epoch_id: at,
            epoch_id: previous,
            encrypted_anon_id: &anon_id,
            encrypted_root_key: &root,
            from_root_fingerprint: None,
            root_fingerprint: None,
        })?;
        at = previous;
    }
    Ok(epochs)
}

/// Add the prepared device to the account. **Lasting.** The caller has already kept the
/// enrolment: after [`Trouble::NoAnswer`] the same one is sent again to learn the outcome.
pub fn join(post: &mut Post<'_>, enrolment: Enrolment) -> Result<Member, Trouble> {
    let name = "EBAddDeviceMutation";
    let input = json!({
        "device_info": enrolment.device_info,
        "family_device_id": "",
        "ls_device_id": "",
        "request_uuid": enrolment.device_info["trace_id"],
    });
    let answer = ask(post, "26934669346130743", name, "xfb_eb_add_device", json!({ "input": input }))
        // An empty answer does not say that nothing was added.
        .map_err(|trouble| if trouble == Trouble::Refused { Trouble::NoAnswer } else { trouble })?;
    if text(&answer, "code").is_some() {
        return Err(Trouble::Refused);
    }
    let id = text(&answer, "device_id").filter(|id| id.len() <= 256).ok_or(Trouble::Shape(name))?;
    let mut member = enrolment.member;
    member.device_id = id.to_owned();
    Ok(member)
}

/// One opened part of a restored message: the message itself, or a later reaction, edit or
/// unsend. `Debug` is left out on purpose.
pub struct Part {
    pub sender_id: String,
    pub message_id: String,
    pub timestamp_ms: u64,
    pub application: ApplicationMeta,
    pub content: Content,
}

/// A restored message with what was later done to it, in the order it was done.
pub struct Restored {
    pub message: Part,
    pub changes: Vec<Part>,
    /// Object ID and a fresh address of each attachment the server still has.
    pub attachments: Vec<(String, String)>,
}

/// Records of a page that could not be shown, by reason.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unread {
    /// The older text form of before 2024.
    pub echo: usize,
    /// In an epoch whose key is not known.
    pub epoch: usize,
    /// A kind or version this crate does not read.
    pub unsupported: usize,
    pub failed: usize,
    /// Records with no content of any form. Messenger leaves these out too.
    pub empty: usize,
    /// Which form failed first and how.
    pub why: Option<(&'static str, Error)>,
    /// Reactions, edits and unsends that did not open.
    pub changes: usize,
}

pub struct Page {
    pub messages: Vec<Restored>,
    /// What to ask the page before this one with, or `None` at the beginning of the chat.
    pub before_ms: Option<u64>,
    pub unread: Unread,
    /// The member learned an epoch and is to be kept again.
    pub learned: bool,
}

/// Up to `count` messages of a chat from before `before_ms`. Changes nothing on the server.
pub fn page(
    post: &mut Post<'_>,
    member: &mut Member,
    app_id: &str,
    thread: &Thread<'_>,
    before_ms: u64,
    count: u32,
) -> Result<Page, Trouble> {
    let name = "EBMessageRangeQueryForThreadsQuery";
    let shape = Trouble::Shape(name);
    let key: u64 = thread.id.parse().map_err(|_| shape)?;
    let payload = Zeroizing::new(json!({
        "restore_context": { "act_thread_id": thread.id, "site": "www", "source": -1, "tam_thread_subtype": 0 },
        "success": {
            "device_context": {
                "device_id": member.device_id,
                "locally_available_epochs": member.epochs.ids().collect::<Vec<_>>(),
                "raw_tokens": {
                    "mailbox_root_key": STANDARD.encode(&member.mailbox_root_key),
                    "ocmf_client_state_blob": STANDARD.encode(&member.ocmf_client_state),
                },
            },
            "direction": 1,
            "query_num_messages": count,
            "reference_timestamp": before_ms.to_string(),
            "server_thread_key": key,
            "source": -1,
        },
    }).to_string());
    let viewer = ask(post, "29068454356151597", name, "viewer", json!({
        "app_id": app_id,
        "includeAttachmentData": true,
        "restore_payload_strings": [&**payload],
        "restore_type": "RANGE_QUERY_RESTORE",
    }))?;
    let range = &viewer["encrypted_backup"]["mailbox"]["messages_from_selected_threads"][0];
    if !range.is_object() {
        return Err(shape);
    }
    if range["should_delete_mailbox"] == true || text(range, "backup_id").is_some_and(|id| id != member.backup_id) {
        return Err(Trouble::Gone);
    }
    if range["thread_not_found"] == true {
        return Err(Trouble::ThreadUnknown);
    }
    if text(range, "exception_string").is_some() {
        return Err(Trouble::Refused);
    }
    let info = &range["message_range_info"];
    let before_ms = match info["has_more_before"].as_bool().ok_or(shape)? {
        false => None,
        // This is the time of the newest message not on this page, and a page holds only what is older than the
        // time asked for: from there, that message would never come. The server can claim more without moving.
        true => Some(int(&info["next_message_timestamp_ms_before"]).and_then(|next| next.checked_add(1))
            .filter(|next| *next < before_ms).ok_or(shape)?),
    };

    let learned = learn(member, &range["epoch_derivation_set"]["epoch_edges"]);
    let mut reader = Reader::new(&member.epochs, thread, &range["minos_decryption_keys"]);
    let messages = range["encrypted_messages"].as_array().into_iter().flatten().take(MAX_PAGE)
        .filter_map(|record| reader.record(record))
        .collect();
    Ok(Page { messages, before_ms, unread: reader.unread, learned })
}

/// Add the epochs an answer brings. Its edges can come in any order; one that leads nowhere
/// or does not check out is left, and the messages of its epoch then count as unread.
fn learn(member: &mut Member, edges: &Value) -> bool {
    let mut left: Vec<&Value> = edges.as_array().into_iter().flatten().take(crate::MAX_EPOCHS).collect();
    let mut learned = false;
    loop {
        let before = left.len();
        left.retain(|edge| add_edge(member, edge).is_none());
        if left.len() == before {
            return learned;
        }
        learned = true;
    }
}

fn add_edge(member: &mut Member, edge: &Value) -> Option<()> {
    let (from, to) = (text(&edge["from_epoch"], "epoch_id")?, text(&edge["to_epoch"], "epoch_id")?);
    let sequence = parse_sequence(&std64(&edge["to_epoch"]["epoch_anon_id"])?).ok()?;
    let print = text(edge, "to_epoch_fingerprint")?;
    let forward = &edge["forward_edge"];
    if forward.is_object() {
        if std64(&forward["epoch_storage_public_key"])? != member.storage_public() {
            return None;
        }
        member.add_newer(&NewerEpoch {
            from_epoch_id: from,
            epoch_id: to,
            sequence,
            sender_auth_public: &std64(&forward["auth_public_key"])?.try_into().ok()?,
            encrypted_entropy: &std64(&forward["encrypted_entropy"])?,
            psk_fingerprint: Some(text(forward, "psk_fingerprint")?),
            from_root_fingerprint: text(edge, "from_epoch_fingerprint"),
            root_fingerprint: Some(print),
        }).ok()
    } else {
        member.epochs.add_older_edge(from, to, sequence, &std64(&edge["backward_edge"])?, print).ok()
    }
}

pub(crate) struct Reader<'a> {
    epochs: &'a Epochs,
    thread: &'a Thread<'a>,
    keys: HashMap<&'a str, &'a Value>,
    opened: HashMap<&'a str, MessageKey>,
    unread: Unread,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(epochs: &'a Epochs, thread: &'a Thread<'a>, keys: &'a Value) -> Self {
        let keys = keys.as_array().into_iter().flatten()
            .filter_map(|entry| Some((text(entry, "id")?, &entry["keys"])))
            .collect();
        Self { epochs, thread, keys, opened: HashMap::new(), unread: Unread::default() }
    }

    fn record(&mut self, record: &'a Value) -> Option<Restored> {
        let stanzas = &record["protobuf_stanzas"];
        // A note about a message's visibility, not a message.
        if stanzas["message_tags"].as_array().is_some_and(|tags| tags.iter().any(|tag| tag == "EB_VISIBILITY_METADATA")) {
            return None;
        }
        let (plain, own, copy) = (&stanzas["top_level_protobuf_unencrypted"], &stanzas["top_level_protobuf"], &stanzas["top_level_protobuf_v2"]);
        // A record can hold the same message in more than one form: the first that opens counts.
        let mut opened = Err(("none", Error::Malformed));
        for (form, sealed) in [("copy", copy), ("plain", plain), ("own", own)] {
            if opened.is_ok() || !sealed.is_object() {
                continue;
            }
            let read = match form {
                "copy" => text(record, "otid").ok_or(Error::Malformed).and_then(|id| self.copy(copy, id)),
                "plain" => self.plain(plain),
                _ => self.stanza(own),
            };
            opened = match (read.and_then(part), opened) {
                (Ok(message), _) => Ok(message),
                (Err(error), Err(("none", _))) => Err((form, error)),
                (Err(_), first) => first,
            };
        }
        let message = match opened {
            Ok(Some(message)) => message,
            // An event or an admin note has no words of its own.
            Ok(None) => return None,
            Err(("none", _)) => {
                self.unread.echo += usize::from(record["echo_document"].is_object());
                self.unread.empty += usize::from(!record["echo_document"].is_object());
                return None;
            }
            Err((form, error)) => {
                self.unread.why.get_or_insert((form, error));
                match error {
                    Error::UnknownEpoch => self.unread.epoch += 1,
                    Error::Unsupported => self.unread.unsupported += 1,
                    _ => self.unread.failed += 1,
                }
                return None;
            }
        };
        let list = |name: &str| stanzas[name].as_array().into_iter().flatten().take(MAX_SUPPLEMENTS);
        let mut changes = Vec::new();
        for (sealed, is_copy) in list("supplemental_protobufs").map(|s| (s, false)).chain(list("supplemental_protobufs_v2").map(|s| (s, true))) {
            if sealed.is_null() {
                continue;
            }
            let opened = if is_copy {
                text(sealed, "supplemental_otid").ok_or(Error::Malformed).and_then(|id| self.copy(sealed, id))
            } else {
                self.stanza(sealed)
            };
            match opened.and_then(part) {
                Ok(change) => changes.extend(change),
                Err(_) => self.unread.changes += 1,
            }
        }
        // Stable, so of two with the same time the one listed last counts.
        changes.sort_by_key(|change| change.timestamp_ms);
        let attachments = record["attachment_data"].as_array().into_iter().flatten()
            .filter_map(|file| Some((text(file, "attachment_object_id")?.to_owned(), text(file, "attachment_cdn_url")?.to_owned())))
            .collect();
        Some(Restored { message, changes, attachments })
    }

    fn plain(&self, plain: &Value) -> Result<Opened, Error> {
        let bytes = std64(&plain["unencrypted_protobuf"]).ok_or(Error::Malformed)?;
        open_unencrypted(self.thread, int(&plain["protobuf_timestamp_ms"]).ok_or(Error::Malformed)?, &bytes)
    }

    fn stanza(&self, sealed: &Value) -> Result<Opened, Error> {
        open_stanza(self.epochs, self.thread, &Stanza {
            epoch_id: text(sealed, "epoch_id").ok_or(Error::Malformed)?,
            sequence: parse_sequence(text(sealed, "epoch_anon_id").ok_or(Error::Malformed)?.as_bytes())?,
            version: EncryptionVersion::from_name(sealed["encryption_version"].as_str().unwrap_or(""))?,
            timestamp_ms: int(&sealed["protobuf_timestamp_ms"]).ok_or(Error::Malformed)?,
            ciphertext: &std64(&sealed["encrypted_protobuf_stanza"]).ok_or(Error::Malformed)?,
        })
    }

    pub(crate) fn copy(&mut self, sealed: &'a Value, message_id: &str) -> Result<Opened, Error> {
        if !sealed["server_origin_content_type"].is_null() {
            return Err(Error::Unsupported);
        }
        let bytes = |field: &str| std64(&sealed[field]).ok_or(Error::Malformed);
        let (key_id, signer) = (bytes("mek_id")?, bytes("transport_sender_signing_pk")?);
        let name = text(sealed, "mek_fbid").ok_or(Error::Malformed)?;
        let entry = *self.keys.get(name).ok_or(Error::Malformed)?;
        if std64(&entry["mek_info"]["mek_id"]).as_ref() != Some(&key_id) {
            return Err(Error::Mismatch);
        }
        if !self.opened.contains_key(name) {
            let key = open_key(self.epochs, entry, &signer)?;
            self.opened.insert(name, key);
        }
        open_copy(self.thread, &self.opened[name], &Copy {
            sender_id: text(sealed, "actor_token").ok_or(Error::Malformed)?,
            message_id,
            key_id: &key_id,
            sealed: &bytes("encrypted_protobuf")?,
            timestamp_ms: int(&sealed["protobuf_timestamp"]).ok_or(Error::Malformed)?,
            signing_public: &signer,
            signature: &bytes("transport_sender_message_signature")?,
            version: int(&sealed["message_encryption_version"]).ok_or(Error::Malformed)?,
            metadata_version: int(&sealed["message_metadata_version"]).ok_or(Error::Malformed)?,
        })
    }
}

fn open_key(epochs: &Epochs, entry: &Value, signer: &[u8]) -> Result<MessageKey, Error> {
    let bytes = |value: &Value| std64(value).ok_or(Error::Malformed);
    let (info, recipient, made) = (&entry["mek_info"], &entry["recipient_info"], &entry["mek_creator_info"]);
    let (storage, chat) = (&made["minos_keys"], &made["transport_keys"]);
    let (first, second) = match (storage.is_object(), chat.is_object()) {
        (true, false) => (bytes(&storage["sender_auth_pk"])?, bytes(&storage["sender_epoch_head"])?),
        (false, true) => (bytes(&chat["ephm_hpke_pk"])?, bytes(&chat["ephm_signature"])?),
        _ => return Err(Error::Unsupported),
    };
    epochs.open_message_key(&SealedKey {
        id: &bytes(&info["mek_id"])?,
        roster_hash: &bytes(&info["roster_hash"])?,
        sealed: &bytes(&info["encrypted_mek"])?,
        version: int(&info["mek_encryption_version"]).ok_or(Error::Malformed)?,
        epoch_id: text(recipient, "epoch_fbid").ok_or(Error::Malformed)?,
        sequence: parse_sequence(&bytes(&recipient["epoch_anon_id"])?)?,
        epoch_head: &std64(&recipient["epoch_head"]).unwrap_or_default(),
        maker: if storage.is_object() {
            KeyMaker::Storage { auth_public: &first, epoch_head: &second }
        } else {
            KeyMaker::Chat { ephemeral_public: &first, signature: &second }
        },
    }, signer)
}

fn part(opened: Opened) -> Result<Option<Part>, Error> {
    let Some(bytes) = &opened.application else { return Ok(None) };
    let (application, content) = crate::message::decode(bytes)?;
    Ok(Some(Part {
        sender_id: opened.sender_id,
        message_id: opened.message_id,
        timestamp_ms: opened.timestamp_ms,
        application,
        content,
    }))
}
