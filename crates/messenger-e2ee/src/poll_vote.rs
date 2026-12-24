//! Opening a vote on a poll of an encrypted chat.
//!
//! The derivation is the web client's (`MAWGroupPollsDualEncryptionUtils`, `WAUseCaseSecret`):
//! HKDF-SHA256 without salt over the poll's `encKey`, with the poll's message ID, its author's
//! JID, the voter's JID and "Poll Vote" as info; AES-256-GCM with the vote's message ID, a zero
//! byte and the voter's JID as additional data. Both JIDs are user JIDs, without a device. An
//! option is named by the SHA-256 of its name. Not confirmed against a live account.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::jid::{Jid, MESSENGER_SERVER};

const USE: &[u8] = b"Poll Vote";

/// What one vote is bound to.
#[derive(Clone, Copy)]
pub struct VoteBinding<'a> {
    /// The message ID of the poll.
    pub poll_id: &'a str,
    /// The account that made the poll.
    pub author: &'a str,
    /// The account that voted.
    pub voter: &'a str,
    /// The message ID of the vote.
    pub vote_id: &'a str,
}

/// The JID an account has in the derivation.
fn user_jid(account: &str) -> String {
    Jid::new(account, MESSENGER_SERVER).to_string()
}

/// The name by which a vote chooses an option.
pub fn option_id(name: &str) -> [u8; 32] {
    Sha256::digest(name.as_bytes()).into()
}

impl VoteBinding<'_> {
    pub fn key(&self, enc_key: &[u8]) -> Zeroizing<[u8; 32]> {
        let mut info = self.poll_id.as_bytes().to_vec();
        info.extend_from_slice(user_jid(self.author).as_bytes());
        info.extend_from_slice(user_jid(self.voter).as_bytes());
        info.extend_from_slice(USE);
        let mut key = Zeroizing::new([0; 32]);
        Hkdf::<Sha256>::new(None, enc_key).expand(&info, &mut key[..]).expect("32 bytes are within HKDF's bound");
        key
    }

    pub fn additional_data(&self) -> Vec<u8> {
        let mut data = self.vote_id.as_bytes().to_vec();
        data.push(0);
        data.extend_from_slice(user_jid(self.voter).as_bytes());
        data
    }

    /// The vote's plaintext, or `None` when it was not sealed to this poll by this voter.
    pub fn open(&self, enc_key: &[u8], iv: &[u8; 12], payload: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let cipher = Aes256Gcm::new_from_slice(&self.key(enc_key)[..]).expect("32-byte key");
        let aad = self.additional_data();
        cipher.decrypt(Nonce::from_slice(iv), Payload { msg: payload, aad: &aad }).ok().map(Zeroizing::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
    }

    /// Computed outside this code, in Python: HKDF written from `hmac` and `hashlib`, AES-GCM from
    /// the `cryptography` package. The `encKey` is bytes 0 to 31 and the IV bytes 100 to 111.
    #[test]
    fn a_vote_sealed_elsewhere_opens() {
        let binding = VoteBinding { poll_id: "7111111111111111111", author: "100000000000001",
            voter: "100000000000002", vote_id: "7222222222222222222" };
        let enc_key: Vec<u8> = (0..32).collect();
        let iv: [u8; 12] = std::array::from_fn(|at| 100 + at as u8);
        assert_eq!(binding.key(&enc_key)[..], hex("aeac292166759be2c43de3a544fd295bc9f4362dddd0596dc6188983ad136308"));
        let sealed = hex("8ad07089314b3573f84aff79b096c7a42d6facb6e3c5c3c09daf9a2bcbb6491a2f3d5ecd1b5c2abc5c62ec40edf0f71aacb5bc6d27329c6c68");
        let plain = hex("0a20e21f3f372a46d4be7b49f6809fc91baefeadae004af06485518e124a142c027110fbd095ffbc31");
        assert_eq!(binding.open(&enc_key, &iv, &sealed).unwrap()[..], plain);
        assert_eq!(option_id("Friday")[..], plain[2..34]);
        let choice = messenger_protocol::e2ee_message::decode_vote_choice(&plain).unwrap();
        assert_eq!((choice.selected, choice.at_ms), (vec![option_id("Friday")], 1_700_000_000_123));

        // Every part is bound: nothing else opens it.
        for other in [VoteBinding { poll_id: "7111111111111111112", ..binding }, VoteBinding { author: "100000000000003", ..binding },
            VoteBinding { voter: "100000000000003", ..binding }, VoteBinding { vote_id: "7222222222222222223", ..binding }]
        {
            assert!(other.open(&enc_key, &iv, &sealed).is_none());
        }
        assert!(binding.open(&enc_key[1..], &iv, &sealed).is_none());
        assert!(binding.open(&enc_key, &[0; 12], &sealed).is_none());
        assert!(binding.open(&enc_key, &iv, &sealed[..sealed.len() - 1]).is_none());
    }
}
