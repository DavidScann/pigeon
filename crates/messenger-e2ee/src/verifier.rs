//! The production certificate-signature check.
//!
//! The handshake's certificate chain is signed with XEdDSA, the same scheme
//! that signs prekeys. [`XeddsaCertVerifier`] plugs `messenger-signal`'s
//! implementation into [`CertVerifier`]. It is the only verifier a client
//! should ever hand to a [`Connection`](crate::connection::Connection): the
//! hash-based double in [`crate::cert::testing`] accepts forgeries and exists
//! for tests only.

use crate::cert::CertVerifier;
use messenger_signal::{PublicKey, xeddsa};

/// Verifies chain signatures with XEdDSA.
#[derive(Debug, Default, Clone, Copy)]
pub struct XeddsaCertVerifier;

impl CertVerifier for XeddsaCertVerifier {
    fn verify(&self, public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
        xeddsa::verify(&PublicKey::from_raw(*public_key), message, signature).is_ok()
    }
}

/// Real-signature chain builders for tests. Only compiled for tests and the
/// `test-support` feature.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use crate::{
        cert::{ROOT_ISSUER_SERIAL, testing::details},
        proto::Writer,
    };
    use messenger_signal::KeyPair;
    use rand::rngs::OsRng;

    /// Builds a `CertChain` whose intermediate is signed by `root` and whose
    /// leaf (carrying `leaf_key`) is signed by `intermediate`, both with real
    /// XEdDSA. Valid for 100 s either side of `now`.
    pub fn signed_chain(
        root: &KeyPair,
        intermediate: &KeyPair,
        leaf_key: &[u8; 32],
        now: u64,
    ) -> Vec<u8> {
        let inter_details = details(
            1,
            ROOT_ISSUER_SERIAL,
            intermediate.public().raw(),
            now - 100,
            now + 100,
        );
        let leaf_details = details(2, 1, leaf_key, now - 100, now + 100);
        let mut inter = Writer::new();
        inter
            .bytes(1, &inter_details)
            .bytes(2, &root.sign(&inter_details, &mut OsRng));
        let mut leaf = Writer::new();
        leaf.bytes(1, &leaf_details)
            .bytes(2, &intermediate.sign(&leaf_details, &mut OsRng));
        let mut chain = Writer::new();
        chain.message(1, &leaf).message(2, &inter);
        chain.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::signed_chain;
    use super::*;
    use crate::cert::{CertError, ROOT_PUBLIC_KEY, Which, verify_chain};
    use rand::rngs::OsRng;

    const NOW: u64 = 1_800_000_000;

    fn pair() -> messenger_signal::KeyPair {
        messenger_signal::KeyPair::generate(&mut OsRng)
    }

    #[test]
    fn verifies_real_signatures_and_rejects_tampering() {
        let key = pair();
        let mut signature = key.sign(b"details", &mut OsRng);
        let public = *key.public().raw();
        assert!(XeddsaCertVerifier.verify(&public, b"details", &signature));
        assert!(!XeddsaCertVerifier.verify(&public, b"other", &signature));
        assert!(!XeddsaCertVerifier.verify(pair().public().raw(), b"details", &signature));
        signature[10] ^= 1;
        assert!(!XeddsaCertVerifier.verify(&public, b"details", &signature));
        // Degenerate keys never verify.
        assert!(!XeddsaCertVerifier.verify(&[0; 32], b"details", &[0; 64]));
    }

    #[test]
    fn a_chain_under_a_test_root_verifies_and_the_pinned_root_rejects_it() {
        let (root, inter, server) = (pair(), pair(), pair());
        let chain = signed_chain(&root, &inter, server.public().raw(), NOW);
        let check = |root: &[u8; 32], statik: &[u8; 32]| {
            verify_chain(&chain, statik, NOW, &XeddsaCertVerifier, root)
        };
        assert_eq!(check(root.public().raw(), server.public().raw()), Ok(()));
        assert_eq!(
            check(&ROOT_PUBLIC_KEY, server.public().raw()),
            Err(CertError::BadSignature(Which::Intermediate))
        );
        assert_eq!(
            check(root.public().raw(), pair().public().raw()),
            Err(CertError::KeyMismatch)
        );
    }

    #[test]
    fn any_flipped_bit_in_the_chain_is_rejected() {
        let (root, inter, server) = (pair(), pair(), pair());
        let chain = signed_chain(&root, &inter, server.public().raw(), NOW);
        let check = |chain: &[u8]| {
            verify_chain(
                chain,
                server.public().raw(),
                NOW,
                &XeddsaCertVerifier,
                root.public().raw(),
            )
        };
        assert_eq!(check(&chain), Ok(()));
        for at in 0..chain.len() {
            let mut damaged = chain.clone();
            damaged[at] ^= 0x01;
            assert!(check(&damaged).is_err(), "flip at byte {at}");
        }
    }
}
