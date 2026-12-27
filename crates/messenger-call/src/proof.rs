//! Who is at the other end. The connection of a call is encrypted between two certificates, and each
//! side signs the fingerprint of its own with the identity key of its device: the key that encrypted
//! chats know that device by. Without this, whoever passes the messages on could sit in between.

use base64::{Engine as _, alphabet, engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig}};
use messenger_signal::{KeyPair, PublicKey, xeddsa};
use rand::{CryptoRng, RngCore};

use crate::thrift::{Struct, Value};

/// The attribute of a call's description that holds the proof.
pub const ATTRIBUTE: &str = "x-dtls-auth";

const CONTEXT: &str = "dtls_authentication_context";
const VERSION: i32 = 1;
/// The identity is the one of encrypted chats, not one made for the call.
const LASTING: i16 = 2;

/// As it was sent: without padding. What others send may have it.
const TEXT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_encode_padding(false).with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// A proof that has been read. It says nothing before [`Proof::holds`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    /// The device it claims to come from, whose key is to be compared with `identity`.
    pub device: u32,
    pub identity: PublicKey,
    signature: [u8; 64],
}

/// What is signed. `fingerprint` is as in the description: "sha-256 AB:CD:…".
fn signed(user: &str, device: u32, fingerprint: &str, identity: &PublicKey) -> Option<Vec<u8>> {
    let (kind, digest) = fingerprint.split_once(' ')?;
    // Everything is joined without a mark between, so each part has to have the one form.
    let whole = kind == "sha-256"
        && digest.len() == 95
        && digest.bytes().enumerate().all(|(at, c)| if at % 3 == 2 { c == b':' } else { matches!(c, b'0'..=b'9' | b'A'..=b'F') });
    if !whole || user.is_empty() || !user.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut text = format!("{CONTEXT}{user}{device}{LASTING}{kind}{digest}").into_bytes();
    text.extend(identity.serialize());
    Some(text)
}

/// Signs our own fingerprint. `None` if it, or the account, is not of the expected form.
pub fn prove<R: RngCore + CryptoRng>(
    identity: &KeyPair,
    user: &str,
    device: u32,
    fingerprint: &str,
    rng: &mut R,
) -> Option<String> {
    let text = signed(user, device, fingerprint, identity.public())?;
    let key = Struct::new()
        .with(1, Value::I16(LASTING))
        .with(2, Value::I32(i32::try_from(device).ok()?))
        .with(3, Value::Binary(identity.public().serialize().to_vec()));
    let proof = Struct::new()
        .with(1, Value::I32(VERSION))
        .with(2, Value::Struct(key))
        .with(3, Value::Binary(identity.sign(&text, rng).to_vec()));
    Some(TEXT.encode(proof.encode()))
}

impl Proof {
    pub fn read(text: &str) -> Option<Self> {
        let bytes = TEXT.decode(text).ok()?;
        let (proof, _) = Struct::decode(&bytes).ok()?;
        let key = proof.inner(2)?;
        if proof.number(1)? != i64::from(VERSION) || key.number(1)? != i64::from(LASTING) {
            return None;
        }
        Some(Self {
            device: key.number(2)?.try_into().ok()?,
            identity: PublicKey::deserialize(key.bytes(3)?).ok()?,
            signature: proof.bytes(3)?.try_into().ok()?,
        })
    }

    /// Whether the holder of `identity` signed this fingerprint for this account. That the identity
    /// is the other person's is for the caller to check.
    pub fn holds(&self, user: &str, fingerprint: &str) -> bool {
        signed(user, self.device, fingerprint, &self.identity)
            .is_some_and(|text| xeddsa::verify(&self.identity, &text, &self.signature).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    fn print(first: u8) -> String {
        let digest: Vec<String> = (first..=first + 31).map(|byte| format!("{byte:02X}")).collect();
        format!("sha-256 {}", digest.join(":"))
    }

    #[test]
    fn a_proof_holds_for_its_account_device_and_connection_only() {
        let identity = KeyPair::generate(&mut OsRng);
        let text = prove(&identity, "100", 154, &print(160), &mut OsRng).unwrap();
        assert!(!text.contains('='));
        let proof = Proof::read(&text).unwrap();
        assert_eq!((proof.device, &proof.identity), (154, identity.public()));
        assert!(proof.holds("100", &print(160)));
        assert!(!proof.holds("101", &print(160)), "another account");
        assert!(!proof.holds("100", &print(161)), "another connection");
        assert!(!Proof { device: 155, ..proof.clone() }.holds("100", &print(160)), "another device");
        let stranger = *KeyPair::generate(&mut OsRng).public();
        assert!(!Proof { identity: stranger, ..proof }.holds("100", &print(160)), "another identity");
    }

    #[test]
    fn only_the_one_form_of_a_fingerprint_is_signed() {
        let identity = KeyPair::generate(&mut OsRng);
        let good = print(160);
        for bad in [good.to_lowercase(), good.replace(' ', ""), good.replace("sha-256", "sha-1"), format!("{good}:00"), good.replace(':', "-"), String::new()] {
            assert_eq!(prove(&identity, "100", 1, &bad, &mut OsRng), None, "{bad}");
        }
        for user in ["", "10a", "10 "] {
            assert_eq!(prove(&identity, user, 1, &good, &mut OsRng), None, "{user}");
        }
    }

    #[test]
    fn digits_cannot_move_between_account_and_device() {
        // "10" on device 154 and "101" on device 54 are signed alike, so the account is never taken
        // from the proof: it is the one the call came from.
        let identity = KeyPair::generate(&mut OsRng);
        let proof = Proof::read(&prove(&identity, "10", 154, &print(1), &mut OsRng).unwrap()).unwrap();
        assert_eq!(proof.device, 154);
        assert!(!proof.holds("101", &print(1)));
    }

    #[test]
    fn what_is_not_a_proof_is_none() {
        let identity = KeyPair::generate(&mut OsRng);
        let text = prove(&identity, "100", 1, &print(0), &mut OsRng).unwrap();
        let whole = Struct::decode(&TEXT.decode(&text).unwrap()).unwrap().0;
        let other = |field, value| TEXT.encode(whole.clone().with(field, value).encode());
        for bad in ["".into(), "!".into(), text[..text.len() / 2].into(), other(1, Value::I32(2)), other(3, Value::Binary(vec![0; 63]))] {
            assert_eq!(Proof::read(&bad), None, "{bad}");
        }
        assert!(Proof::read(&format!("{text}{}", "=".repeat((4 - text.len() % 4) % 4))).is_some(), "padding is allowed");
    }
}
