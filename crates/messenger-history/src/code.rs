//! The 40-character recovery code and what it derives.

use messenger_signal::kdf::hkdf_sha256;
use zeroize::Zeroizing;

use crate::Error;

const ALPHABET: &[u8; 32] = b"ACDEFHJKLMNPQRSTUVWXYZ0123456789";
const CODE_LEN: usize = 40;
/// Version, identifier, then this much entropy; the last four characters repair typos.
const ENTROPY: core::ops::Range<usize> = 2..36;
/// Longest input looked at, separators included.
const MAX_INPUT: usize = 256;

/// What a recovery code and its owner's account ID derive: the name of the virtual device
/// on the server, and the key to its secrets. Wiped on drop.
pub struct RecoveryKey {
    virtual_device_id: [u8; 16],
    blob_key: Zeroizing<[u8; 32]>,
}

impl RecoveryKey {
    /// Derive from the code as typed and the owner's account ID in decimal.
    ///
    /// Spaces and hyphens are ignored, letters may be lower case, and B, G, I and O are read
    /// as 8, C, 1 and 0. Only version 2 codes are read. The four check characters are not
    /// verified, because their matrix is not published: a mistyped code derives an ID that
    /// matches nothing. The caller owns `code` and is responsible for wiping it.
    pub fn derive(code: &str, owner_id: &str) -> Result<Self, Error> {
        if owner_id.is_empty() || owner_id.len() > 20 || !owner_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Malformed);
        }
        let code = normalize(code)?;
        let (version, identifier) = (char::from(code[0]), char::from(code[1]));
        if version != '2' {
            return Err(Error::Unsupported);
        }
        let info = format!("BackupRecoveryCode_v{version}_{identifier}_{owner_id}");
        let mut derived = Zeroizing::new([0u8; 48]);
        hkdf_sha256(None, &code[ENTROPY], info.as_bytes(), &mut *derived).map_err(|_| Error::Malformed)?;
        let mut virtual_device_id = [0; 16];
        let mut blob_key = Zeroizing::new([0; 32]);
        virtual_device_id.copy_from_slice(&derived[..16]);
        blob_key.copy_from_slice(&derived[16..]);
        Ok(Self { virtual_device_id, blob_key })
    }

    /// The identifier the server knows the virtual device by. Not a secret.
    pub fn virtual_device_id(&self) -> &[u8; 16] {
        &self.virtual_device_id
    }

    pub(crate) fn blob_key(&self) -> &[u8; 32] {
        &self.blob_key
    }
}

fn normalize(input: &str) -> Result<Zeroizing<[u8; CODE_LEN]>, Error> {
    if input.len() > MAX_INPUT {
        return Err(Error::Malformed);
    }
    let mut code = Zeroizing::new([0u8; CODE_LEN]);
    let mut length = 0;
    for byte in input.bytes().filter(|b| *b != b' ' && *b != b'-') {
        let byte = match byte.to_ascii_uppercase() {
            b'B' => b'8',
            b'G' => b'C',
            b'I' => b'1',
            b'O' => b'0',
            other => other,
        };
        if length == CODE_LEN || !ALPHABET.contains(&byte) {
            return Err(Error::Malformed);
        }
        code[length] = byte;
        length += 1;
    }
    if length == CODE_LEN { Ok(code) } else { Err(Error::Malformed) }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic: every character of the alphabet, no real code.
    const CODE: &str = "20ACDEFHJKLMNPQRSTUVWXYZ0123456789ACDEFH";

    fn parts(key: &RecoveryKey) -> ([u8; 16], [u8; 32]) {
        (*key.virtual_device_id(), *key.blob_key())
    }

    #[test]
    fn derivation_uses_the_entropy_and_the_stated_info_string() {
        let key = RecoveryKey::derive(CODE, "1234567890").unwrap();
        let mut expected = [0u8; 48];
        hkdf_sha256(None, b"ACDEFHJKLMNPQRSTUVWXYZ0123456789AC", b"BackupRecoveryCode_v2_0_1234567890", &mut expected)
            .unwrap();
        assert_eq!(parts(&key).0, expected[..16]);
        assert_eq!(parts(&key).1, expected[16..]);
        // The check characters do not take part.
        let other = RecoveryKey::derive("20ACDEFHJKLMNPQRSTUVWXYZ0123456789ACZZZZ", "1234567890").unwrap();
        assert_eq!(parts(&other), parts(&key));
        // The owner does.
        assert_ne!(parts(&RecoveryKey::derive(CODE, "1234567891").unwrap()), parts(&key));
    }

    #[test]
    fn typing_differences_are_forgiven() {
        let key = RecoveryKey::derive(CODE, "7").unwrap();
        let spaced = "20ac-defh jklm npqr stuv wxyz 0123 4567 89ac-defh";
        assert_eq!(parts(&RecoveryKey::derive(spaced, "7").unwrap()), parts(&key));
        // B, G, I and O stand for 8, C, 1 and 0.
        let confused = "2OAGDEFHJKLMNPQRSTUVWXYZOI234567B9AGDEFH";
        assert_eq!(parts(&RecoveryKey::derive(confused, "7").unwrap()), parts(&key));
    }

    #[test]
    fn wrong_codes_and_owners_are_refused() {
        let refused = |code: &str, owner: &str| RecoveryKey::derive(code, owner).err();
        assert_eq!(refused(&CODE[..39], "7"), Some(Error::Malformed));
        assert_eq!(refused(&format!("{CODE}A"), "7"), Some(Error::Malformed));
        assert_eq!(refused(&CODE.replace('Z', "!"), "7"), Some(Error::Malformed));
        assert_eq!(refused(&CODE.replace('Z', "é"), "7"), Some(Error::Malformed));
        assert_eq!(refused(&format!("{CODE}{}", " ".repeat(300)), "7"), Some(Error::Malformed));
        assert_eq!(refused(&format!("1{}", &CODE[1..]), "7"), Some(Error::Unsupported));
        for owner in ["", "12a", "-1", "123456789012345678901"] {
            assert_eq!(refused(CODE, owner), Some(Error::Malformed), "{owner}");
        }
    }
}
