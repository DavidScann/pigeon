//! Server certificate chain carried (encrypted) in the handshake's server
//! hello.
//!
//! The chain holds two certificates. The intermediate's details are signed
//! by a hardcoded root key. The leaf's details are signed by the
//! intermediate's key, and the leaf's key must equal the server static key
//! just decrypted from the handshake. This module owns the root key and all
//! the chain logic; only the signature primitive (XEdDSA-style Curve25519
//! signatures over the raw details bytes) sits behind [`CertVerifier`], so
//! it can be wired to the `messenger-signal` crate later.

use crate::proto::{self, ProtoError};
use std::fmt;

/// The 32-byte Curve25519 root key that signs the intermediate certificate.
/// This is the public constant the WhatsApp-style noise stack pins.
/// Unverified: that Meta's E2EE servers present chains rooted here.
pub const ROOT_PUBLIC_KEY: [u8; 32] = [
    0x14, 0x23, 0x75, 0x57, 0x4d, 0x0a, 0x58, 0x71, 0x66, 0xaa, 0xe7, 0x1e, 0xbe, 0x51, 0x64, 0x37,
    0xc4, 0xa2, 0x8b, 0x73, 0xe3, 0x69, 0x5c, 0x6c, 0xe1, 0xf7, 0xf9, 0x54, 0x5d, 0xa8, 0xee, 0x6b,
];

/// Serial the intermediate certificate must name as its issuer.
pub const ROOT_ISSUER_SERIAL: u32 = 0;

/// Verifies a 64-byte Curve25519 signature (XEdDSA) made by `public_key`
/// over `message`. Returns `false` for anything that does not verify.
pub trait CertVerifier {
    fn verify(&self, public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Intermediate,
    Leaf,
}

impl fmt::Display for Which {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Intermediate => "intermediate",
            Self::Leaf => "leaf",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CertError {
    Malformed(ProtoError),
    MissingPart(Which),
    BadSignatureLength {
        which: Which,
        len: usize,
    },
    BadSignature(Which),
    BadKeyLength {
        which: Which,
        len: usize,
    },
    IssuerSerial {
        which: Which,
        expected: u32,
        actual: u32,
    },
    /// The leaf key is not the server static key from the handshake.
    KeyMismatch,
    NotYetValid(Which),
    Expired(Which),
}

impl fmt::Display for CertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(error) => write!(f, "malformed certificate chain: {error}"),
            Self::MissingPart(which) => write!(f, "{which} certificate is missing a part"),
            Self::BadSignatureLength { which, len } => {
                write!(
                    f,
                    "{which} certificate signature is {len} bytes, expected 64"
                )
            }
            Self::BadSignature(which) => write!(f, "{which} certificate signature does not verify"),
            Self::BadKeyLength { which, len } => {
                write!(f, "{which} certificate key is {len} bytes, expected 32")
            }
            Self::IssuerSerial {
                which,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "{which} certificate issuer serial {actual}, expected {expected}"
                )
            }
            Self::KeyMismatch => f.write_str("leaf certificate key is not the server static key"),
            Self::NotYetValid(which) => write!(f, "{which} certificate is not valid yet"),
            Self::Expired(which) => write!(f, "{which} certificate has expired"),
        }
    }
}

impl std::error::Error for CertError {}

impl From<ProtoError> for CertError {
    fn from(error: ProtoError) -> Self {
        Self::Malformed(error)
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Details<'a> {
    serial: u32,
    issuer_serial: u32,
    key: &'a [u8],
    not_before: u64,
    not_after: u64,
}

fn parse_details(data: &[u8]) -> Result<Details<'_>, ProtoError> {
    let mut details = Details::default();
    for item in proto::Fields::new(data) {
        let (number, value) = item?;
        match (number, value) {
            (1, proto::WireValue::Varint(v)) => details.serial = v as u32,
            (2, proto::WireValue::Varint(v)) => details.issuer_serial = v as u32,
            (3, proto::WireValue::Bytes(v)) => details.key = v,
            (4, proto::WireValue::Varint(v)) => details.not_before = v,
            (5, proto::WireValue::Varint(v)) => details.not_after = v,
            _ => {}
        }
    }
    Ok(details)
}

struct Certificate<'a> {
    details: &'a [u8],
    signature: &'a [u8],
}

fn parse_certificate(data: &[u8], which: Which) -> Result<Certificate<'_>, CertError> {
    let details = proto::last_bytes(data, 1)?.ok_or(CertError::MissingPart(which))?;
    let signature = proto::last_bytes(data, 2)?.ok_or(CertError::MissingPart(which))?;
    Ok(Certificate { details, signature })
}

fn signature_of<'a>(certificate: &Certificate<'a>, which: Which) -> Result<[u8; 64], CertError> {
    certificate
        .signature
        .try_into()
        .map_err(|_| CertError::BadSignatureLength {
            which,
            len: certificate.signature.len(),
        })
}

fn key_of(details: &Details<'_>, which: Which) -> Result<[u8; 32], CertError> {
    details.key.try_into().map_err(|_| CertError::BadKeyLength {
        which,
        len: details.key.len(),
    })
}

fn check_validity(details: &Details<'_>, now_unix: u64, which: Which) -> Result<(), CertError> {
    if now_unix < details.not_before {
        Err(CertError::NotYetValid(which))
    } else if now_unix > details.not_after {
        Err(CertError::Expired(which))
    } else {
        Ok(())
    }
}

/// Checks a decrypted certificate chain against the server static key from
/// the handshake. `now_unix` is the current time in seconds since the epoch.
///
/// The root key is [`ROOT_PUBLIC_KEY`] unless `root` overrides it (tests).
pub fn verify_chain(
    chain: &[u8],
    server_static: &[u8; 32],
    now_unix: u64,
    verifier: &dyn CertVerifier,
    root: &[u8; 32],
) -> Result<(), CertError> {
    // Field 1 is the leaf, field 2 the intermediate.
    let leaf = proto::last_bytes(chain, 1)?.ok_or(CertError::MissingPart(Which::Leaf))?;
    let intermediate =
        proto::last_bytes(chain, 2)?.ok_or(CertError::MissingPart(Which::Intermediate))?;
    let leaf = parse_certificate(leaf, Which::Leaf)?;
    let intermediate = parse_certificate(intermediate, Which::Intermediate)?;
    let leaf_signature = signature_of(&leaf, Which::Leaf)?;
    let intermediate_signature = signature_of(&intermediate, Which::Intermediate)?;

    if !verifier.verify(root, intermediate.details, &intermediate_signature) {
        return Err(CertError::BadSignature(Which::Intermediate));
    }
    let intermediate_details = parse_details(intermediate.details)?;
    if intermediate_details.issuer_serial != ROOT_ISSUER_SERIAL {
        return Err(CertError::IssuerSerial {
            which: Which::Intermediate,
            expected: ROOT_ISSUER_SERIAL,
            actual: intermediate_details.issuer_serial,
        });
    }
    let intermediate_key = key_of(&intermediate_details, Which::Intermediate)?;
    if !verifier.verify(&intermediate_key, leaf.details, &leaf_signature) {
        return Err(CertError::BadSignature(Which::Leaf));
    }
    check_validity(&intermediate_details, now_unix, Which::Intermediate)?;

    let leaf_details = parse_details(leaf.details)?;
    if leaf_details.issuer_serial != intermediate_details.serial {
        return Err(CertError::IssuerSerial {
            which: Which::Leaf,
            expected: intermediate_details.serial,
            actual: leaf_details.issuer_serial,
        });
    }
    if leaf_details.key != server_static {
        return Err(CertError::KeyMismatch);
    }
    check_validity(&leaf_details, now_unix, Which::Leaf)
}

/// An insecure verifier and chain builder for tests. The "signature" is a
/// hash of the public key and message, so anyone can forge it. Never use
/// outside tests.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use crate::proto::Writer;
    use sha2::{Digest, Sha256};

    #[derive(Debug, Default, Clone, Copy)]
    pub struct InsecureHashVerifier;

    pub fn fake_signature(public_key: &[u8; 32], message: &[u8]) -> [u8; 64] {
        let first: [u8; 32] = Sha256::new_with_prefix(public_key)
            .chain_update(message)
            .finalize()
            .into();
        let second: [u8; 32] = Sha256::new_with_prefix(first)
            .chain_update(message)
            .finalize()
            .into();
        let mut out = [0u8; 64];
        out[..32].copy_from_slice(&first);
        out[32..].copy_from_slice(&second);
        out
    }

    impl CertVerifier for InsecureHashVerifier {
        fn verify(&self, public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
            &fake_signature(public_key, message) == signature
        }
    }

    pub fn details(
        serial: u32,
        issuer_serial: u32,
        key: &[u8],
        not_before: u64,
        not_after: u64,
    ) -> Vec<u8> {
        let mut w = Writer::new();
        w.varint(1, u64::from(serial))
            .varint(2, u64::from(issuer_serial))
            .bytes(3, key)
            .varint(4, not_before)
            .varint(5, not_after);
        w.finish()
    }

    /// Builds a `CertChain` whose intermediate is "signed" by `root` and whose
    /// leaf carries `leaf_key`.
    pub fn chain(
        root: &[u8; 32],
        intermediate_key: &[u8; 32],
        leaf_key: &[u8],
        now: u64,
    ) -> Vec<u8> {
        let inter_details = details(
            1,
            ROOT_ISSUER_SERIAL,
            intermediate_key,
            now - 100,
            now + 100,
        );
        let leaf_details = details(2, 1, leaf_key, now - 100, now + 100);
        let mut inter = Writer::new();
        inter
            .bytes(1, &inter_details)
            .bytes(2, &fake_signature(root, &inter_details));
        let mut leaf = Writer::new();
        leaf.bytes(1, &leaf_details)
            .bytes(2, &fake_signature(intermediate_key, &leaf_details));
        let mut chain = Writer::new();
        chain.message(1, &leaf).message(2, &inter);
        chain.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use crate::proto::Writer;

    const NOW: u64 = 1_800_000_000;
    const INTER: [u8; 32] = [3; 32];
    const STATIC: [u8; 32] = [4; 32];

    fn check(chain: &[u8]) -> Result<(), CertError> {
        verify_chain(chain, &STATIC, NOW, &InsecureHashVerifier, &ROOT_PUBLIC_KEY)
    }

    #[test]
    fn a_well_formed_chain_verifies() {
        check(&chain(&ROOT_PUBLIC_KEY, &INTER, &STATIC, NOW)).unwrap();
    }

    #[test]
    fn rejects_wrong_root_wrong_static_and_expiry() {
        assert_eq!(
            check(&chain(&[9; 32], &INTER, &STATIC, NOW)),
            Err(CertError::BadSignature(Which::Intermediate))
        );
        assert_eq!(
            check(&chain(&ROOT_PUBLIC_KEY, &INTER, &[5; 32], NOW)),
            Err(CertError::KeyMismatch)
        );
        assert_eq!(
            check(&chain(&ROOT_PUBLIC_KEY, &INTER, &STATIC, NOW + 1000)),
            Err(CertError::NotYetValid(Which::Intermediate))
        );
        assert_eq!(
            check(&chain(&ROOT_PUBLIC_KEY, &INTER, &STATIC, NOW - 1000)),
            Err(CertError::Expired(Which::Intermediate))
        );
    }

    #[test]
    fn rejects_issuer_serial_mismatches() {
        // Intermediate claiming a non-root issuer.
        let inter_details = details(1, 7, &INTER, NOW - 1, NOW + 1);
        let leaf_details = details(2, 1, &STATIC, NOW - 1, NOW + 1);
        let build = |inter_details: &[u8], leaf_details: &[u8]| {
            let mut inter = Writer::new();
            inter
                .bytes(1, inter_details)
                .bytes(2, &fake_signature(&ROOT_PUBLIC_KEY, inter_details));
            let mut leaf = Writer::new();
            leaf.bytes(1, leaf_details)
                .bytes(2, &fake_signature(&INTER, leaf_details));
            let mut c = Writer::new();
            c.message(1, &leaf).message(2, &inter);
            c.finish()
        };
        assert_eq!(
            check(&build(&inter_details, &leaf_details)),
            Err(CertError::IssuerSerial {
                which: Which::Intermediate,
                expected: 0,
                actual: 7
            })
        );
        let inter_details = details(1, 0, &INTER, NOW - 1, NOW + 1);
        let leaf_details = details(2, 99, &STATIC, NOW - 1, NOW + 1);
        assert_eq!(
            check(&build(&inter_details, &leaf_details)),
            Err(CertError::IssuerSerial {
                which: Which::Leaf,
                expected: 1,
                actual: 99
            })
        );
    }

    #[test]
    fn rejects_structural_damage() {
        assert_eq!(check(&[]), Err(CertError::MissingPart(Which::Leaf)));
        let good = chain(&ROOT_PUBLIC_KEY, &INTER, &STATIC, NOW);
        for cut in 0..good.len() {
            assert!(check(&good[..cut]).is_err(), "cut {cut}");
        }
        // A 63-byte signature.
        let mut leaf = Writer::new();
        leaf.bytes(1, b"d").bytes(2, &[0; 63]);
        let mut inter = Writer::new();
        inter.bytes(1, b"d").bytes(2, &[0; 64]);
        let mut c = Writer::new();
        c.message(1, &leaf).message(2, &inter);
        assert_eq!(
            check(&c.finish()),
            Err(CertError::BadSignatureLength {
                which: Which::Leaf,
                len: 63
            })
        );
    }
}
