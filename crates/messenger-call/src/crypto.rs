//! The cryptography that `str0m` asks for, by the RustCrypto crates and `dimpl`. It follows `str0m-rust-crypto`
//! (copyright Martin Algesten and contributors, MIT or Apache-2.0), but makes the certificate itself: the
//! library that makes it there would bring another one for all of cryptography into the app.

use std::{sync::Arc, time::Instant};

use aes::cipher::{Array, BlockCipherEncrypt};
use aes_gcm::{
    Aes128Gcm, Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use ctr::cipher::{KeyIvInit, StreamCipher};
use hmac::{Hmac, Mac};
use p256::{
    ecdsa::{DerSignature, SigningKey, signature::Signer},
    pkcs8::EncodePrivateKey,
};
use rand::{RngCore, rngs::OsRng};
use sha1::{Digest, Sha1};
use str0m::{
    config::{CryptoProvider, DtlsCert, DtlsVersion},
    crypto::{
        AeadAes128Gcm, AeadAes128GcmCipher, AeadAes256Gcm, AeadAes256GcmCipher, Aes128CmSha1_80Cipher, CryptoError, Sha1HmacProvider, Sha1Provider,
        Sha256Provider, SrtpProvider, SupportedAeadAes128Gcm, SupportedAeadAes256Gcm, SupportedAes128CmSha1_80,
        dtls::{DtlsImplError, DtlsInstance, DtlsOutput, DtlsProvider, ProtocolVersion},
    },
};

pub fn provider() -> CryptoProvider {
    CryptoProvider { srtp_provider: &Rust, sha1_hmac_provider: &Rust, sha1_provider: &Rust, sha256_provider: &Rust, dtls_provider: &Rust }
}

#[derive(Debug)]
struct Rust;

impl Sha1Provider for Rust {
    fn sha1(&self, data: &[u8]) -> [u8; 20] {
        Sha1::digest(data).into()
    }
}

impl Sha256Provider for Rust {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        sha2::Sha256::digest(data).into()
    }
}

impl Sha1HmacProvider for Rust {
    fn sha1_hmac(&self, key: &[u8], payloads: &[&[u8]]) -> [u8; 20] {
        let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("a key of any length");
        payloads.iter().for_each(|payload| mac.update(payload));
        mac.finalize().into_bytes().into()
    }
}

// ---- the sound and the pictures -------------------------------------------------------------------

impl SrtpProvider for Rust {
    fn aes_128_cm_sha1_80(&self) -> &'static dyn SupportedAes128CmSha1_80 {
        &Rust
    }
    fn aead_aes_128_gcm(&self) -> &'static dyn SupportedAeadAes128Gcm {
        &Rust
    }
    fn aead_aes_256_gcm(&self) -> &'static dyn SupportedAeadAes256Gcm {
        &Rust
    }
    fn srtp_aes_128_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        round(&aes::Aes128::new(key.try_into().expect("a key of 16 bytes")), input, output);
    }
    fn srtp_aes_256_ecb_round(&self, key: &[u8], input: &[u8], output: &mut [u8]) {
        round(&aes::Aes256::new(key.try_into().expect("a key of 32 bytes")), input, output);
    }
}

/// One block, and after it the padding, which is a block of its own.
fn round<C: BlockCipherEncrypt<BlockSize = aes::cipher::consts::U16>>(cipher: &C, input: &[u8], output: &mut [u8]) {
    for (at, block) in [input, &[16; 16]].into_iter().enumerate() {
        let mut block = Array::try_from(block).expect("a block of 16 bytes");
        cipher.encrypt_block(&mut block);
        output[16 * at..16 * (at + 1)].copy_from_slice(&block);
    }
}

impl SupportedAes128CmSha1_80 for Rust {
    fn create_cipher(&self, key: [u8; 16], _encrypt: bool) -> Box<dyn Aes128CmSha1_80Cipher> {
        Box::new(Counter { key })
    }
}

struct Counter {
    key: [u8; 16],
}

impl std::fmt::Debug for Counter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Counter")
    }
}

impl Aes128CmSha1_80Cipher for Counter {
    fn encrypt(&mut self, iv: &[u8; 16], input: &[u8], output: &mut [u8]) -> Result<(), CryptoError> {
        let output = &mut output[..input.len()];
        output.copy_from_slice(input);
        ctr::Ctr128BE::<aes::Aes128>::new(&self.key.into(), iv.into()).apply_keystream(output);
        Ok(())
    }
    fn decrypt(&mut self, iv: &[u8; 16], input: &[u8], output: &mut [u8]) -> Result<(), CryptoError> {
        self.encrypt(iv, input, output)
    }
}

struct Sealed<C>(C);

impl<C> std::fmt::Debug for Sealed<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sealed")
    }
}

macro_rules! sealed {
    ($cipher:ty, $key:literal, $supported:ident, $sealed:ident, $of:ident) => {
        impl $supported for Rust {
            fn create_cipher(&self, key: [u8; $key], _encrypt: bool) -> Box<dyn $sealed> {
                Box::new(Sealed(<$cipher>::new(&key.into())))
            }
        }

        impl $sealed for Sealed<$cipher> {
            fn encrypt(&mut self, iv: &[u8; $of::IV_LEN], aad: &[u8], input: &[u8], output: &mut [u8]) -> Result<(), CryptoError> {
                let sealed = self.0.encrypt(&Nonce::from(*iv), Payload { msg: input, aad }).map_err(|_| failed("not sealed"))?;
                output[..sealed.len()].copy_from_slice(&sealed);
                Ok(())
            }
            fn decrypt(&mut self, iv: &[u8; $of::IV_LEN], aads: &[&[u8]], input: &[u8], output: &mut [u8]) -> Result<usize, CryptoError> {
                let opened = self.0.decrypt(&Nonce::from(*iv), Payload { msg: input, aad: &aads.concat() }).map_err(|_| failed("not opened"))?;
                output[..opened.len()].copy_from_slice(&opened);
                Ok(opened.len())
            }
        }
    };
}

sealed!(Aes128Gcm, 16, SupportedAeadAes128Gcm, AeadAes128GcmCipher, AeadAes128Gcm);
sealed!(Aes256Gcm, 32, SupportedAeadAes256Gcm, AeadAes256GcmCipher, AeadAes256Gcm);

fn failed(why: &str) -> CryptoError {
    CryptoError::Other(why.into())
}

// ---- the connection -------------------------------------------------------------------------------

impl DtlsProvider for Rust {
    fn generate_certificate(&self) -> Option<DtlsCert> {
        certificate()
    }

    fn new_dtls(&self, cert: &DtlsCert, now: Instant, version: DtlsVersion, mtu: Option<usize>) -> Result<Box<dyn DtlsInstance>, CryptoError> {
        // That the other side is where it says was found out before this begins.
        let mut config = dimpl::Config::builder().use_server_cookie(false);
        if let Some(mtu) = mtu {
            config = config.mtu(mtu);
        }
        let config = Arc::new(config.build().map_err(|_| failed("no connection"))?);
        let cert = dimpl::DtlsCertificate { certificate: cert.certificate.clone(), private_key: cert.private_key.clone() };
        Ok(Box::new(Connection(match version {
            DtlsVersion::Dtls12 => dimpl::Dtls::new_12(config, cert, now),
            DtlsVersion::Dtls13 => dimpl::Dtls::new_13(config, cert, now),
            _ => dimpl::Dtls::new_auto(config, cert, now),
        })))
    }
}

struct Connection(dimpl::Dtls);

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Connection")
    }
}

impl DtlsInstance for Connection {
    fn set_active(&mut self, active: bool) {
        self.0.set_active(active);
    }
    fn handle_packet(&mut self, packet: &[u8]) -> Result<(), DtlsImplError> {
        self.0.handle_packet(packet)
    }
    fn poll_output<'a>(&mut self, buf: &'a mut [u8]) -> DtlsOutput<'a> {
        self.0.poll_output(buf)
    }
    fn handle_timeout(&mut self, now: Instant) -> Result<(), DtlsImplError> {
        self.0.handle_timeout(now)
    }
    fn send_application_data(&mut self, data: &[u8]) -> Result<usize, DtlsImplError> {
        self.0.send_application_data(data)
    }
    fn is_active(&self) -> bool {
        self.0.is_active()
    }
    fn protocol_version(&self) -> Option<ProtocolVersion> {
        self.0.protocol_version()
    }
    fn is_closing(&self) -> bool {
        self.0.is_closing()
    }
    fn is_closed(&self) -> bool {
        self.0.is_closed()
    }
    fn close(&mut self) -> Result<(), DtlsImplError> {
        self.0.close()
    }
}

// ---- the certificate ------------------------------------------------------------------------------

const SEQUENCE: u8 = 0x30;
/// ecdsa-with-SHA256.
const SIGNED_WITH: &[u8] = &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
/// id-ecPublicKey on prime256v1.
const KEY_KIND: &[u8] =
    &[0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const COMMON_NAME: &[u8] = &[0x06, 0x03, 0x55, 0x04, 0x03];

/// One value in DER, of what is inside it one after the other.
fn der(tag: u8, inside: &[&[u8]]) -> Vec<u8> {
    let inside = inside.concat();
    let mut out = vec![tag];
    match u16::try_from(inside.len()).expect("a certificate is short") {
        short @ ..128 => out.push(short as u8),
        middle @ 128..256 => out.extend([0x81, middle as u8]),
        long => out.extend([&[0x82][..], &long.to_be_bytes()].concat()),
    }
    out.extend(inside);
    out
}

/// A certificate for one call, signed by itself. Nobody reads what it says: that it is the right one is known by
/// its fingerprint, which is told and proven beside it.
fn certificate() -> Option<DtlsCert> {
    let mut secret = [0; 32];
    let key = loop {
        OsRng.fill_bytes(&mut secret);
        // One in 2^32 is no key.
        if let Ok(key) = SigningKey::from_slice(&secret) {
            break key;
        }
    };
    let mut serial = [0; 16];
    OsRng.fill_bytes(&mut serial);
    serial[0] = serial[0] & 0x7f | 0x40; // Positive, and never shorter.
    let algorithm = der(SEQUENCE, &[SIGNED_WITH]);
    let name = der(SEQUENCE, &[&der(0x31, &[&der(SEQUENCE, &[COMMON_NAME, &der(0x0c, &[b"WebRTC"])])])]);
    let time = |text: &[u8]| der(0x17, &[text]);
    let point = key.verifying_key().to_sec1_point(false);
    let told = der(
        SEQUENCE,
        &[
            &der(0xa0, &[&der(0x02, &[&[2]])]),
            &der(0x02, &[&serial]),
            &algorithm,
            &name,
            // Of no use here, and a clock that is wrong would only do harm.
            &der(SEQUENCE, &[&time(b"200101000000Z"), &time(b"491231235959Z")]),
            &name,
            &der(SEQUENCE, &[&der(SEQUENCE, &[KEY_KIND]), &der(0x03, &[&[0], point.as_bytes()])]),
        ],
    );
    let signature: DerSignature = key.sign(&told);
    let certificate = der(SEQUENCE, &[&told, &algorithm, &der(0x03, &[&[0], signature.as_bytes()])]);
    Some(DtlsCert { certificate, private_key: key.to_pkcs8_der().ok()?.as_bytes().to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_is_whole_and_of_its_own() {
        let (one, other) = (certificate().unwrap(), certificate().unwrap());
        assert_ne!(one.certificate, other.certificate);
        let length = u16::from_be_bytes([one.certificate[2], one.certificate[3]]);
        assert_eq!((one.certificate[..2].to_vec(), usize::from(length) + 4), (vec![0x30, 0x82], one.certificate.len()));
        assert!(!format!("{:?}", Rust.new_dtls(&one, Instant::now(), DtlsVersion::Auto, None).unwrap()).is_empty());
    }

    #[test]
    fn hashes_and_ciphers_are_the_standard_ones() {
        let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        assert_eq!(hex(&Rust.sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&Rust.sha256(b"abc"))[..16], *"ba7816bf8f01cfea");
        // RFC 2202, 2.
        assert_eq!(hex(&Rust.sha1_hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"])), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
        // FIPS 197, C.1 and C.3.
        let key: Vec<u8> = (0..32).collect();
        let block: Vec<u8> = (0..16).map(|at| at * 0x11).collect();
        let mut out = [0; 32];
        Rust.srtp_aes_128_ecb_round(&key[..16], &block, &mut out);
        assert_eq!(hex(&out[..16]), "69c4e0d86a7b0430d8cdb78070b4c55a");
        Rust.srtp_aes_256_ecb_round(&key, &block, &mut out);
        assert_eq!(hex(&out[..16]), "8ea2b7ca516745bfeafc49904b496089");
        // RFC 3711, B.2.
        let mut key = [0; 16];
        key.copy_from_slice(&[0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c]);
        let mut iv: Vec<u8> = (0xf0..=0xff).collect();
        iv[14..].fill(0);
        let mut stream = [0; 16];
        SupportedAes128CmSha1_80::create_cipher(&Rust, key, true).encrypt(&iv.try_into().unwrap(), &[0; 16], &mut stream).unwrap();
        assert_eq!(hex(&stream), "e03ead0935c95e80e166b16dd92b4eb4");
    }

    #[test]
    fn what_was_changed_is_not_opened() {
        let mut cipher = SupportedAeadAes128Gcm::create_cipher(&Rust, [7; 16], true);
        let (mut sealed, mut opened) = ([0; 21], [0; 5]);
        cipher.encrypt(&[1; 12], &[2; 12], b"sound", &mut sealed).unwrap();
        assert_eq!(cipher.decrypt(&[1; 12], &[&[2; 6], &[2; 6]], &sealed, &mut opened).unwrap(), 5);
        assert_eq!(&opened, b"sound");
        sealed[0] ^= 1;
        assert!(cipher.decrypt(&[1; 12], &[&[2; 12]], &sealed, &mut opened).is_err());
    }
}
