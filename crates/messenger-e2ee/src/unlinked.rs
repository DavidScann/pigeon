//! Requests the server answers without learning whose they are.
//!
//! A sticker from Messenger's own packs is no file in an encrypted chat: the message only names
//! it, and each reader asks for its picture. Asked for with the session, that would tell the
//! server who was sent what. The same goes for a shared post that only names its content. So it goes the way the web client sends it: the request carries a
//! token bought beforehand, blinded so that the server cannot tell it from any other, and is
//! sealed to the server's key and handed in by a relay that cannot read it.
//!
//! Nothing here may ever carry a cookie, an account or anything else of the session. The two
//! signed-in requests that buy tokens and read the key say nothing of what will be asked.
//!
//! The forms are public ones: oblivious HTTP (a draft of RFC 9458), RFC 9292 (binary HTTP) and RFC 9180
//! (HPKE) with X25519, HKDF-SHA256 and AES-128-GCM. The tokens are an oblivious function over
//! ristretto255 with SHA-512. Names, documents and fields were checked in the web client's own
//! files on 2026-12-25.
use aes_gcm::{Aes128Gcm, KeyInit, Nonce, aead::{Aead, Payload}};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use curve25519_dalek::{MontgomeryPoint, RistrettoPoint, Scalar, ristretto::CompressedRistretto, traits::IsIdentity};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::{CryptoRng, RngCore};
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512};
use std::collections::{HashMap, VecDeque};
use zeroize::Zeroizing;

/// The relay the web client uses for these.
pub(crate) const RELAY: &str = "https://meta-ohttp-relay-prod.fastly-edge.com/";
const KEY_QUERY: (&str, &str) = ("26996952523264441", "OhaiWebPublicKeyConfigQuery");
const TERMS_QUERY: (&str, &str) = ("34400859499527881", "MessagingWebACSGraphQLServerProviderConfigQuery");
const TOKEN_QUERY: (&str, &str) = ("26193605830337898", "MessagingWebACSGraphQLServerProviderTokenIssuanceQuery");

/// One kind of thing asked for this way. Tokens bought for one are refused for another.
struct Errand {
    project: &'static str,
    doc: &'static str,
    name: &'static str,
    variables: fn(&str) -> Value,
}

static STICKERS: Errand = Errand {
    project: "LS_MediaReceiverFetch",
    doc: "27636200009321630",
    name: "MSGRMediaReceiverFetchDeidentifiedQuery",
    variables: |name| json!({ "receiverFetchId": name }),
};
static CARDS: Errand = Errand {
    project: "LS_MsgrXmaReceiverFetch",
    doc: "28682534378114191",
    name: "fetchGraphQLXMAReceiverFetchData_fetchXMADataclassQuery",
    variables: |params| json!({ "input": { "fetch_params": params } }),
};
/// Neither a key nor a token is used this close to its end.
const SPARE_SECS: u64 = 60;
/// Most tokens bought at a time, whatever the server offers.
const MAX_TOKENS: u64 = 64;
/// Most addresses remembered.
const MAX_KNOWN: usize = 500;
pub(crate) const MAX_ANSWER: usize = 1024 * 1024;

/// Why there is no picture. No variant carries an identifier or the server's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// A signed-in request, by what it was for, got no usable answer.
    Asking(&'static str),
    /// The relay answered this, or nothing with 0.
    Relay(u16),
    /// The sealed answer did not open.
    Sealed,
    /// The server answered this inside the sealed answer.
    Answered(u16),
    /// The server has no such thing.
    Nothing,
    /// The post was taken down, or is not for this reader.
    Gone,
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Asking(what) => write!(f, "no {what}"),
            Self::Relay(status) => write!(f, "relay {status}"),
            Self::Sealed => f.write_str("sealed answer"),
            Self::Answered(status) => write!(f, "answered {status}"),
            Self::Nothing => f.write_str("not found"),
            Self::Gone => f.write_str("no longer there"),
        }
    }
}

/// Posts one query with the session, given its document, name and variables, and returns `data`.
pub type Post<'a> = dyn FnMut(&'static str, &'static str, &Value) -> Option<Value> + 'a;

/// The server's key that requests are sealed to.
#[derive(Clone)]
struct Key {
    id: u8,
    public: [u8; 32],
    ends: u64,
}

/// What the server sells tokens for.
#[derive(Clone)]
struct Terms {
    id: String,
    count: u64,
    uses: u64,
    lasts: u64,
    ends: u64,
}

struct Token {
    terms: String,
    nonce: [u8; 32],
    tag: Zeroizing<Vec<u8>>,
    uses: u64,
    ends: u64,
}

/// Tokens, the key and the addresses already found. In memory only.
pub struct Stock {
    errand: &'static Errand,
    key: Option<Key>,
    terms: Option<Terms>,
    tokens: VecDeque<Token>,
    known: HashMap<String, (String, u64)>,
}

impl Default for Stock {
    /// For stickers.
    fn default() -> Self {
        Self::of(&STICKERS)
    }
}

/// Where a picture is, and until when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub address: String,
    pub ends: u64,
}

/// A request ready for the relay.
pub struct Sealed {
    pub(crate) bytes: Vec<u8>,
    opener: Opener,
}

/// Opens the one answer to one request.
struct Opener {
    enc: [u8; 32],
    secret: Zeroizing<[u8; 16]>,
}

/// The name a sticker message gives instead of a file: `StickerTransport`, `ancillary (2)`
/// field 8 or `integral (1)` field 3. The caller must first establish that this is a sticker.
pub fn sticker_name(payload: &[u8]) -> Option<&str> {
    use crate::media::field;
    if payload.len() > crate::media::MAX_DESCRIPTOR {
        return None;
    }
    let name = field(payload, 2).and_then(|part| field(part, 8)).or_else(|| field(field(payload, 1)?, 3))?;
    std::str::from_utf8(name).ok().filter(|name| (1..=512).contains(&name.len()))
}

impl Stock {
    /// For the content of shared posts.
    pub fn for_cards() -> Self {
        Self::of(&CARDS)
    }

    fn of(errand: &'static Errand) -> Self {
        Self { errand, key: None, terms: None, tokens: VecDeque::new(), known: HashMap::new() }
    }

    /// The address found earlier, while it still works.
    pub fn known(&self, name: &str, now: u64) -> Option<String> {
        self.known.get(name).filter(|(_, ends)| now + SPARE_SECS < *ends).map(|(address, _)| address.clone())
    }

    pub fn learn(&mut self, name: &str, found: &Found, now: u64) {
        if self.known.len() >= MAX_KNOWN {
            self.known.retain(|_, (_, ends)| now + SPARE_SECS < *ends);
        }
        if self.known.len() < MAX_KNOWN {
            self.known.insert(name.to_owned(), (found.address.clone(), found.ends));
        }
    }

    /// The request for one thing by its name, using one token. `post` is only used when the key
    /// or the tokens have run out.
    pub fn request<R: RngCore + CryptoRng>(&mut self, post: &mut Post<'_>, name: &str, now: u64, rng: &mut R) -> Result<Sealed, Trouble> {
        self.tokens.retain(|token| now + SPARE_SECS < token.ends);
        if self.tokens.is_empty() {
            self.buy(post, now, rng)?;
        }
        if self.key.as_ref().is_none_or(|key| now + SPARE_SECS >= key.ends) {
            self.key = Some(read_key(post, now).ok_or(Trouble::Asking("relay key"))?);
        }
        let (Some(key), Some(mut token)) = (&self.key, self.tokens.pop_front()) else { return Err(Trouble::Asking("token")) };
        let form = form(self.errand, name).ok_or(Trouble::Nothing)?;
        let headers = [
            ("content-type", "application/x-www-form-urlencoded"),
            ("host", "www.facebook.com"),
            ("x-acs-attribute-identifier", ""),
            ("x-acs-config-id", &token.terms),
            ("x-acs-credential", &URL_SAFE_NO_PAD.encode(token.nonce)),
            ("x-acs-project-name", self.errand.project),
            ("x-acs-tag", &URL_SAFE_NO_PAD.encode(&token.tag[..])),
            ("x-fb-friendly-name", self.errand.name),
        ];
        let request = binary_request("www.facebook.com", "/api/graphql", &headers, form.as_bytes());
        let mut secret = Zeroizing::new([0; 32]);
        rng.fill_bytes(&mut secret[..]);
        let sealed = seal(key, &secret, &request).ok_or(Trouble::Asking("relay key"));
        // Taken in turn, so that no token is seen more often than it has to be.
        token.uses -= 1;
        if token.uses > 0 {
            self.tokens.push_back(token);
        }
        sealed
    }

    /// Drop what a refused request was made with.
    pub fn refused(&mut self) {
        (self.key, self.terms) = (None, None);
        self.tokens.clear();
    }

    fn buy<R: RngCore + CryptoRng>(&mut self, post: &mut Post<'_>, now: u64, rng: &mut R) -> Result<(), Trouble> {
        let current = |terms: &Terms| now + SPARE_SECS < terms.ends;
        let terms = match self.terms.clone().filter(current) {
            Some(terms) => terms,
            None => read_terms(post, self.errand.project).filter(current).ok_or(Trouble::Asking("token terms"))?,
        };
        // Asked for anew next time when this fails: the server may have changed them.
        self.terms = None;
        let blinds: Vec<Blind> = (0..terms.count).map(|_| Blind::new(rng)).collect();
        let elements: Vec<Value> = blinds.iter().map(|blind| json!({ "issue_data": URL_SAFE_NO_PAD.encode(blind.blinded()) })).collect();
        let data = post(TOKEN_QUERY.0, TOKEN_QUERY.1, &json!({
            "projectName": self.errand.project,
            "message": { "issue_element": elements, "request_proof": false },
            "configId": terms.id,
            "useTypedResult": true,
        })).ok_or(Trouble::Asking("token"))?;
        let tokens = data["xfb_messaging_acs_issue_with_result"]["credentials"]["evaluation"].as_array()
            .filter(|found| found.len() == blinds.len())
            .and_then(|found| found.iter().zip(blinds).map(|(one, blind)| {
                let inner: Value = serde_json::from_str(one["data"].as_str()?).ok()?;
                let tag = blind.redeem(&decoded(inner["evaluation_data"].as_str()?)?)?;
                let ends = if terms.lasts == 0 { terms.ends } else { terms.ends.min(now.saturating_add(terms.lasts)) };
                Some(Token { terms: terms.id.clone(), nonce: blind.nonce, tag, uses: terms.uses, ends })
            }).collect::<Option<VecDeque<_>>>())
            .ok_or(Trouble::Asking("token"))?;
        (self.tokens, self.terms) = (tokens, Some(terms));
        Ok(())
    }
}

impl Sealed {
    fn data(self, answer: &[u8]) -> Result<Value, Trouble> {
        let plain = self.opener.open(answer).ok_or(Trouble::Sealed)?;
        let (status, body) = binary_response(&plain).ok_or(Trouble::Sealed)?;
        if status != 200 {
            return Err(Trouble::Answered(status));
        }
        messenger_protocol::web_session::catalog::answer_data(body).ok_or(Trouble::Nothing)
    }

    /// The content of a shared post in the relay's answer.
    pub fn open_card(self, answer: &[u8]) -> Result<String, Trouble> {
        let data = self.data(answer)?;
        let found = &data["msgr_xma_receiver_fetch_deidentified"];
        if let Some(content) = found["xma_dataclass"].as_str().filter(|content| !content.is_empty()) {
            return Ok(content.to_owned());
        }
        Err(match found["error_code"].as_str() {
            Some("ACCESS_DENIED" | "MESSAGE_UNAVAILABLE") => Trouble::Gone,
            _ => Trouble::Nothing,
        })
    }

    /// The address of a sticker's picture in the relay's answer.
    pub fn open(self, answer: &[u8]) -> Result<Found, Trouble> {
        let data = self.data(answer)?;
        let found = &data["media_receiver_fetch_deidentified"];
        let address = found["cdn_url"].as_str().filter(|address| !address.is_empty()).ok_or(Trouble::Nothing)?;
        Ok(Found { address: address.to_owned(), ends: number(&found["expiration_timestamp_ms"]).unwrap_or(0) / 1000 })
    }
}

fn form(errand: &Errand, name: &str) -> Option<String> {
    let variables = (errand.variables)(name).to_string();
    let pairs = [
        ("doc_id", errand.doc),
        ("fb_api_caller_class", "MpsReceiverFetchCache"),
        ("fb_api_req_friendly_name", errand.name),
        ("variables", &variables),
    ];
    let url = reqwest::Url::parse_with_params("https://localhost/", pairs).ok()?;
    url.query().map(str::to_owned)
}

/// The server writes some numbers as strings.
fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn decoded(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

fn read_key(post: &mut Post<'_>, now: u64) -> Option<Key> {
    let data = post(KEY_QUERY.0, KEY_QUERY.1, &json!({}))?;
    data["xfb_ohai_configurations"]["ohai_configs"].as_array()?.iter().filter_map(|config| {
        // X25519, HKDF-SHA256 and AES-128-GCM.
        let ours = [("kem_id", 0x20), ("kdf_id", 1), ("aead_id", 1)].iter().all(|(name, id)| number(&config[*name]) == Some(*id));
        let hex = config["public_key"].as_str().filter(|hex| ours && hex.len() == 64 && hex.is_ascii())?;
        let mut public = [0; 32];
        for (at, byte) in public.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).ok()?;
        }
        Some(Key { id: number(&config["key_id"])?.try_into().ok()?, public, ends: number(&config["expiration_date"])? })
    }).filter(|key| now + SPARE_SECS < key.ends).max_by_key(|key| key.ends)
}

fn read_terms(post: &mut Post<'_>, project: &str) -> Option<Terms> {
    let data = post(TERMS_QUERY.0, TERMS_QUERY.1, &json!({ "project_name": project }))?;
    let terms = &data["acs_config"];
    // Suite 1 is ristretto255 with HMAC-SHA512.
    if number(&terms["cipher_suite"]) != Some(1) {
        return None;
    }
    let some = |name: &str| number(&terms[name]).filter(|n| *n > 0);
    Some(Terms {
        id: terms["id"].as_str().filter(|id| (1..=256).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic()))?.to_owned(),
        count: some("max_evals")?.min(MAX_TOKENS),
        uses: some("redemption_limit")?,
        lasts: number(&terms["token_ttl"]).unwrap_or(0),
        ends: some("expire_time")?,
    })
}

/// A token before the server has made it one.
struct Blind {
    nonce: [u8; 32],
    factor: Zeroizing<Scalar>,
}

impl Blind {
    fn new<R: RngCore + CryptoRng>(rng: &mut R) -> Self {
        let (mut nonce, mut wide) = ([0; 32], Zeroizing::new([0; 64]));
        rng.fill_bytes(&mut nonce);
        rng.fill_bytes(&mut wide[..]);
        Self { nonce, factor: Zeroizing::new(Scalar::from_bytes_mod_order_wide(&wide)) }
    }

    fn point(&self) -> RistrettoPoint {
        RistrettoPoint::from_uniform_bytes(&Sha512::digest(self.nonce).into())
    }

    /// What the server sees. It says nothing about the nonce.
    fn blinded(&self) -> [u8; 32] {
        (self.point() * *self.factor).compress().to_bytes()
    }

    /// The token's proof, from the server's work on [`Self::blinded`].
    fn redeem(&self, worked: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let worked = CompressedRistretto::from_slice(worked).ok()?.decompress().filter(|point| !point.is_identity())?;
        let plain = (worked * self.factor.invert()).compress();
        let secret = Zeroizing::new(<[u8; 64]>::from(Sha512::new().chain_update(self.nonce).chain_update(plain.as_bytes()).finalize()));
        // Over nothing: the web client binds these tokens to no request either.
        let tag = <Hmac<Sha512> as hmac::KeyInit>::new_from_slice(&secret[..]).ok()?.finalize().into_bytes();
        Some(Zeroizing::new(tag.to_vec()))
    }
}

fn put_number(out: &mut Vec<u8>, n: usize) {
    let n = n as u64;
    match n {
        0..=0x3f => out.push(n as u8),
        0x40..=0x3fff => out.extend_from_slice(&(n as u16 | 0x4000).to_be_bytes()),
        0x4000..=0x3fff_ffff => out.extend_from_slice(&(n as u32 | 0x8000_0000).to_be_bytes()),
        _ => out.extend_from_slice(&(n | 0xc000_0000_0000_0000).to_be_bytes()),
    }
}

fn put_part(out: &mut Vec<u8>, part: &[u8]) {
    put_number(out, part.len());
    out.extend_from_slice(part);
}

/// A POST in the known-length form, with no trailers.
fn binary_request(host: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = vec![0];
    for part in ["POST", "https", host, path] {
        put_part(&mut out, part.as_bytes());
    }
    let mut fields = Vec::new();
    for (name, value) in headers {
        put_part(&mut fields, name.as_bytes());
        put_part(&mut fields, value.as_bytes());
    }
    put_part(&mut out, &fields);
    put_part(&mut out, body);
    out.push(0);
    out
}

fn take_number(data: &mut &[u8]) -> Option<u64> {
    let first = *data.first()?;
    let length = 1 << (first >> 6);
    let (head, rest) = data.split_at_checked(length)?;
    *data = rest;
    Some(head[1..].iter().fold(u64::from(first & 0x3f), |n, byte| n << 8 | u64::from(*byte)))
}

/// A part, or an empty one where the message was cut short, which the form allows.
fn take_part<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    if data.is_empty() {
        return Some(&[]);
    }
    let length = take_number(data)?;
    let (part, rest) = data.split_at_checked(usize::try_from(length).ok()?)?;
    *data = rest;
    Some(part)
}

/// The status and body of a known-length answer.
fn binary_response(mut data: &[u8]) -> Option<(u16, &[u8])> {
    if take_number(&mut data)? != 1 {
        return None;
    }
    loop {
        let status = take_number(&mut data).filter(|status| (100..600).contains(status))? as u16;
        take_part(&mut data)?;
        // Anything before 200 only announces the answer.
        if status >= 200 {
            return Some((status, take_part(&mut data)?));
        }
    }
}

const KEM_SUITE: &[u8] = b"KEM\x00\x20";
const HPKE_SUITE: &[u8] = b"HPKE\x00\x20\x00\x01\x00\x01";

fn extract(suite: &[u8], salt: &[u8], label: &[u8], input: &[u8]) -> Hkdf<Sha256> {
    let input = Zeroizing::new([b"HPKE-v1", suite, label, input].concat());
    Hkdf::new(Some(salt), &input)
}

fn hashed(suite: &[u8], label: &[u8], input: &[u8]) -> [u8; 32] {
    let input = Zeroizing::new([b"HPKE-v1", suite, label, input].concat());
    Hkdf::<Sha256>::extract(None, &input).0.into()
}

fn expand<const N: usize>(from: &Hkdf<Sha256>, suite: &[u8], label: &[u8], info: &[u8]) -> Option<Zeroizing<[u8; N]>> {
    let mut out = Zeroizing::new([0; N]);
    from.expand(&[&(N as u16).to_be_bytes(), &b"HPKE-v1"[..], suite, label, info].concat(), &mut out[..]).ok()?;
    Some(out)
}

/// One message to a public key, for which the caller gives 32 fresh random bytes: what was sent
/// along, the ciphertext and the secret an answer is sealed with.
fn seal_to(public: &[u8; 32], secret: &[u8; 32], info: &[u8], header: &[u8], export: &[u8], plain: &[u8]) -> Option<([u8; 32], Vec<u8>, Zeroizing<[u8; 16]>)> {
    let enc = MontgomeryPoint::mul_base_clamped(*secret).to_bytes();
    let shared = Zeroizing::new(MontgomeryPoint(*public).mul_clamped(*secret).to_bytes());
    if shared.iter().all(|byte| *byte == 0) {
        return None;
    }
    let agreed = expand::<32>(&extract(KEM_SUITE, b"", b"eae_prk", &shared[..]), KEM_SUITE, b"shared_secret", &[&enc[..], public].concat())?;
    let context = [&[0][..], &hashed(HPKE_SUITE, b"psk_id_hash", b""), &hashed(HPKE_SUITE, b"info_hash", info)].concat();
    let schedule = extract(HPKE_SUITE, &agreed[..], b"secret", b"");
    let key = expand::<16>(&schedule, HPKE_SUITE, b"key", &context)?;
    let nonce = expand::<12>(&schedule, HPKE_SUITE, b"base_nonce", &context)?;
    let exporter = expand::<32>(&schedule, HPKE_SUITE, b"exp", &context)?;
    let sealed = Aes128Gcm::new_from_slice(&key[..]).ok()?.encrypt(Nonce::from_slice(&nonce[..]), Payload { msg: plain, aad: header }).ok()?;
    let exported = expand::<16>(&Hkdf::from_prk(&exporter[..]).ok()?, HPKE_SUITE, b"sec", export)?;
    Some((enc, sealed, exported))
}

fn seal(key: &Key, secret: &[u8; 32], request: &[u8]) -> Option<Sealed> {
    let header = [key.id, 0, 0x20, 0, 1, 0, 1];
    // The web client binds the header the way drafts before RFC 9458 did: beside the message
    // and not in the label. The RFC's own form would not open.
    let (enc, sealed, secret) = seal_to(&key.public, secret, b"message/bhttp request", &header, b"message/bhttp response", request)?;
    Some(Sealed { bytes: [&header[..], &enc, &sealed].concat(), opener: Opener { enc, secret } })
}

impl Opener {
    fn open(&self, answer: &[u8]) -> Option<Vec<u8>> {
        let (nonce, sealed) = answer.split_at_checked(16)?;
        let keys = Hkdf::<Sha256>::new(Some(&[&self.enc[..], nonce].concat()), &self.secret[..]);
        let (mut key, mut iv) = (Zeroizing::new([0; 16]), [0; 12]);
        keys.expand(b"key", &mut key[..]).ok()?;
        keys.expand(b"nonce", &mut iv).ok()?;
        Aes128Gcm::new_from_slice(&key[..]).ok()?.decrypt(Nonce::from_slice(&iv), sealed).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
    }

    fn bytes(text: &str) -> [u8; 32] {
        hex(text).try_into().unwrap()
    }

    /// RFC 9458, appendix A. Only the binding of the header differs from what is sent.
    #[test]
    fn a_request_is_sealed_as_the_published_example() {
        let public = MontgomeryPoint::mul_base_clamped(bytes("3c168975674b2fa8e465970b79c8dcf09f1c741626480bd4c6162fc5b6a98e1a")).to_bytes();
        let header = hex("01002000010001");
        let info = [&b"message/bhttp request\0"[..], &header].concat();
        let (enc, sealed, secret) = seal_to(&public, &bytes("bc51d5e930bda26589890ac7032f70ad12e4ecb37abb1b65b1256c9c48999c73"),
            &info, b"", b"message/bhttp response", &hex("00034745540568747470730b6578616d706c652e636f6d012f")).unwrap();
        assert_eq!([header, enc.to_vec(), sealed].concat(), hex("010020000100014b28f881333e7c164ffc499ad9796f877f4e1051ee6d31bad19dec96c208b4726374e469135906992e1268c594d2a10c695d858c40a026e7965e7d86b83dd440b2c0185204b4d63525"));
        let opener = Opener { enc, secret };
        let answer = hex("c789e7151fcba46158ca84b04464910d86f9013e404feea014e7be4a441f234f857fbd");
        assert_eq!(opener.open(&answer).unwrap(), hex("0140c8"));
        assert_eq!(binary_response(&hex("0140c8")), Some((200, &[][..])));
        for at in [0, 20, answer.len() - 1] {
            let mut changed = answer.clone();
            changed[at] ^= 1;
            assert!(opener.open(&changed).is_none());
        }
        assert!(opener.open(&answer[..15]).is_none());
    }

    /// RFC 9180, appendix A.1.1.
    #[test]
    fn a_header_beside_the_message_is_bound_as_the_published_example() {
        let (enc, sealed, _) = seal_to(&bytes("3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d"),
            &bytes("52c4a758a802cd8b936eceea314432798d5baf2d7e9235dc084ab1b9cfa2f736"), &hex("4f6465206f6e2061204772656369616e2055726e"),
            b"Count-0", b"", b"Beauty is truth, truth beauty").unwrap();
        assert_eq!(enc, bytes("37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431"));
        assert_eq!(sealed, hex("f938558b5d72f1a23810b4be2ab4f84331acc02fc97babc53a52ae8218a355a96d8770ac83d07bea87e13c512a"));
        assert!(seal_to(&[0; 32], &[7; 32], b"", b"", b"", b"x").is_none(), "a key that agrees on nothing");
    }

    #[test]
    fn numbers_and_parts_take_the_published_lengths() {
        for (n, written) in [(37, "25"), (15293, "7bbd"), (494_878_333, "9d7f3e7d")] {
            let mut out = Vec::new();
            put_number(&mut out, n);
            assert_eq!(out, hex(written));
            assert_eq!(take_number(&mut &out[..]), Some(n as u64));
        }
        assert_eq!(binary_request("example.com", "/", &[], b""), hex("0004504f53540568747470730b6578616d706c652e636f6d012f000000"));
        // An announcement first, then headers and a body, then trailers.
        assert_eq!(binary_response(&hex("0140670040c80401610162026f6b00")), Some((200, &b"ok"[..])));
        for broken in ["", "00", "01", "0140c805", "0140c800056f6b", "010500"] {
            assert_eq!(binary_response(&hex(broken)), None, "{broken}");
        }
    }

    /// What the server does with its own key gives the token both sides can work out.
    #[test]
    fn a_token_is_the_servers_work_on_the_hidden_nonce() {
        let key = Scalar::from_bytes_mod_order([9; 32]);
        let blind = Blind::new(&mut OsRng);
        let seen = CompressedRistretto(blind.blinded()).decompress().unwrap();
        assert_ne!(seen, blind.point());
        let tag = blind.redeem((seen * key).compress().as_bytes()).unwrap();
        // The server, given only the nonce later.
        let secret = Sha512::new().chain_update(blind.nonce).chain_update((blind.point() * key).compress().as_bytes()).finalize();
        let own = <Hmac<Sha512> as hmac::KeyInit>::new_from_slice(&secret).unwrap().finalize().into_bytes();
        assert_eq!(tag[..], own[..]);
        assert!(blind.redeem(&[0; 32]).is_none(), "a point that gives every token the same proof");
        assert!(blind.redeem(&[0xff; 32]).is_none());
        assert!(blind.redeem(&[1; 5]).is_none());
    }

    struct Server {
        asked: Vec<&'static str>,
        issues: bool,
        uses: u64,
    }

    impl Server {
        fn answer(&mut self, name: &'static str, variables: &Value) -> Option<Value> {
            self.asked.push(name);
            assert!(!variables.to_string().contains("STICKER"), "a signed-in request names the sticker");
            Some(match name {
                "OhaiWebPublicKeyConfigQuery" => {
                    let public = MontgomeryPoint::mul_base_clamped([5; 32]).to_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
                    json!({"xfb_ohai_configurations": {"ohai_configs": [
                        {"key_id": 1, "public_key": public, "kem_id": 32, "kdf_id": 1, "aead_id": 3, "expiration_date": 9000},
                        {"key_id": 2, "public_key": public, "kem_id": 32, "kdf_id": 1, "aead_id": 1, "expiration_date": "5000"},
                        {"key_id": 3, "public_key": public, "kem_id": 32, "kdf_id": 1, "aead_id": 1, "expiration_date": 1010},
                    ]}})
                }
                "MessagingWebACSGraphQLServerProviderConfigQuery" => json!({"acs_config": {"id": "terms-1", "cipher_suite": 1,
                    "max_evals": 2, "redemption_limit": self.uses, "expire_time": "8000", "token_ttl": 600}}),
                _ if !self.issues => json!({"xfb_messaging_acs_issue_with_result": {"success": false, "error_code": "CONFIG_NOT_FOUND"}}),
                _ => {
                    let work: Vec<Value> = variables["message"]["issue_element"].as_array().unwrap().iter().map(|one| {
                        let point = CompressedRistretto::from_slice(&decoded(one["issue_data"].as_str().unwrap()).unwrap()).unwrap().decompress().unwrap();
                        let done = URL_SAFE_NO_PAD.encode((point * Scalar::from(3u8)).compress().as_bytes());
                        json!({"data": json!({"evaluation_data": done}).to_string()})
                    }).collect();
                    json!({"xfb_messaging_acs_issue_with_result": {"success": true, "credentials": {"evaluation": work}}})
                }
            })
        }
    }

    #[test]
    fn tokens_and_the_key_are_asked_for_only_when_they_have_run_out() {
        let mut server = Server { asked: Vec::new(), issues: true, uses: 2 };
        let mut stock = Stock::default();
        let ask = |stock: &mut Stock, server: &mut Server, now| {
            stock.request(&mut |_, name, variables| server.answer(name, variables), "STICKER", now, &mut OsRng).map(|sealed| sealed.bytes)
        };
        let first = ask(&mut stock, &mut server, 1000).unwrap();
        assert_eq!(first[..7], [2, 0, 32, 0, 1, 0, 1], "the usable key that lasts longest");
        assert!(!first.windows(7).any(|part| part == b"STICKER"));
        assert_eq!(server.asked.len(), 3);
        // Two tokens of two uses each.
        for _ in 0..3 { ask(&mut stock, &mut server, 1000).unwrap(); }
        assert_eq!(server.asked.len(), 3);
        ask(&mut stock, &mut server, 1000).unwrap();
        assert_eq!(server.asked.len(), 4, "only tokens");
        ask(&mut stock, &mut server, 1560).unwrap();
        assert_eq!(server.asked.len(), 5, "the tokens were about to end");
        stock.refused();
        ask(&mut stock, &mut server, 1560).unwrap();
        assert_eq!(server.asked.len(), 8);
        server.issues = false;
        stock.tokens.clear();
        assert_eq!(ask(&mut stock, &mut server, 1560), Err(Trouble::Asking("token")));
        assert!(stock.terms.is_none(), "the next one asks for the terms again");
    }

    #[test]
    fn an_answer_gives_the_address_or_why_there_is_none() {
        let answered = |answer: &str, status: &str| {
            let (enc, secret) = ([3; 32], Zeroizing::new([4; 16]));
            let mut plain = hex(status);
            plain.push(0);
            put_part(&mut plain, answer.as_bytes());
            let nonce = [6; 16];
            let keys = Hkdf::<Sha256>::new(Some(&[&enc[..], &nonce].concat()), &secret[..]);
            let (mut key, mut iv) = ([0; 16], [0; 12]);
            keys.expand(b"key", &mut key).unwrap();
            keys.expand(b"nonce", &mut iv).unwrap();
            let body = Aes128Gcm::new_from_slice(&key).unwrap().encrypt(Nonce::from_slice(&iv), &plain[..]).unwrap();
            (Sealed { bytes: Vec::new(), opener: Opener { enc, secret } }, [&nonce[..], &body].concat())
        };
        let sealed = |answer: &str, status: &str| { let (sealed, answer) = answered(answer, status); sealed.open(&answer) };
        let card = |answer: &str| {
            let (sealed, answer) = answered(&format!(r#"{{"data":{{"msgr_xma_receiver_fetch_deidentified":{answer}}}}}"#), "0140c8");
            sealed.open_card(&answer)
        };
        assert_eq!(card(r#"{"xma_dataclass":"{}","error_code":null}"#).as_deref(), Ok("{}"));
        assert_eq!(card(r#"{"xma_dataclass":"","error_code":"ACCESS_DENIED"}"#), Err(Trouble::Gone));
        assert_eq!(card(r#"{"xma_dataclass":null,"error_code":"FALLBACK"}"#), Err(Trouble::Nothing));
        assert_eq!(card("null"), Err(Trouble::Nothing));
        let found = sealed(r#"for (;;);{"data":{"media_receiver_fetch_deidentified":{"cdn_url":"https://scontent.xx.fbcdn.net/s.png","expiration_timestamp_ms":"2000000"}}}"#, "0140c8").unwrap();
        assert_eq!(found, Found { address: "https://scontent.xx.fbcdn.net/s.png".into(), ends: 2000 });
        assert_eq!(sealed(r#"{"data":{"media_receiver_fetch_deidentified":null}}"#, "0140c8"), Err(Trouble::Nothing));
        assert_eq!(sealed("no", "014193"), Err(Trouble::Answered(403)));
        assert_eq!(Sealed { bytes: Vec::new(), opener: Opener { enc: [3; 32], secret: Zeroizing::new([4; 16]) } }.open(b"<html>an error page</html>"), Err(Trouble::Sealed));
        let mut stock = Stock::default();
        stock.learn("STICKER", &found, 1000);
        assert_eq!(stock.known("STICKER", 1900).as_deref(), Some("https://scontent.xx.fbcdn.net/s.png"));
        assert_eq!(stock.known("STICKER", 1950), None);
    }

    #[test]
    fn each_kind_is_asked_for_with_its_own_tokens_and_words() {
        let form = |errand, name| form(errand, name).unwrap();
        assert!(form(&STICKERS, "one").ends_with("variables=%7B%22receiverFetchId%22%3A%22one%22%7D"));
        let card = form(&CARDS, "{\"a\":1}");
        assert!(card.starts_with("doc_id=28682534378114191&"));
        assert!(card.ends_with("variables=%7B%22input%22%3A%7B%22fetch_params%22%3A%22%7B%5C%22a%5C%22%3A1%7D%22%7D%7D"), "{card}");
        let mut projects = Vec::new();
        let _ = Stock::for_cards().request(&mut |_, _, variables| { projects.push(variables["project_name"].clone()); None }, "x", 0, &mut OsRng);
        assert_eq!(projects, ["LS_MsgrXmaReceiverFetch"]);
    }

    #[test]
    fn a_sticker_without_a_file_is_named_in_either_place() {
        use messenger_protocol::e2ee_message::wire::Writer;
        let part = |number: u32, inner: &Writer| { let mut out = Writer::new(); out.message(number, inner); out };
        let text = |number: u32, text: &str| { let mut out = Writer::new(); out.string(number, text); out };
        assert_eq!(sticker_name(&part(2, &text(8, "one")).finish()), Some("one"));
        assert_eq!(sticker_name(&part(1, &text(3, "two")).finish()), Some("two"));
        for none in [part(2, &text(9, "a label")), part(2, &text(8, "")), part(3, &text(8, "x")), Writer::new()] {
            assert_eq!(sticker_name(&none.finish()), None);
        }
    }
}
