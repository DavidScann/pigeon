//! The initiator side of the WhatsApp-style Noise XX handshake, as a
//! sans-I/O state machine over protobuf `HandshakeMessage` bytes. The frame
//! layer (see `frame`) wraps each message; this module never touches a frame.
//!
//! Flow, with the usual XX token names:
//!
//! 1. `client_hello`:  `-> e`
//! 2. `handle_server_hello`: `<- e, ee, s, es` with the certificate chain as
//!    the payload, then answers with `-> s, se` carrying the client payload.
//! 3. `finish`: split into the transport cipher.
//!
//! Wire facts, from the research notes: `HandshakeMessage` has
//! `clientHello = 2`, `serverHello = 3`, `clientFinish = 4`; `ClientHello`
//! holds `ephemeral = 1`; `ServerHello` holds `ephemeral = 1`, `static = 2`,
//! `payload = 3`; `ClientFinish` holds `static = 1`, `payload = 2`. The
//! first message mixes no payload into the hash (the empty `ClientHello`
//! carries none), unlike the textbook pattern.

use crate::{
    cert::{self, CertError, CertVerifier},
    noise::{KEY_LEN, KeyPair, NoiseError, SymmetricState, TAG_LEN, TransportCipher},
    proto::{self, ProtoError, Writer},
};
use std::fmt;

/// Longest encrypted payload accepted in a server hello.
const MAX_SERVER_PAYLOAD: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeError {
    /// A method was called out of order, or after a failure.
    WrongState,
    Malformed(ProtoError),
    /// The server hello lacks a part, or a part has the wrong size.
    BadServerHello(&'static str),
    Noise(NoiseError),
    Cert(CertError),
}

impl fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongState => f.write_str("handshake step called in the wrong state"),
            Self::Malformed(error) => write!(f, "malformed handshake message: {error}"),
            Self::BadServerHello(why) => write!(f, "bad server hello: {why}"),
            Self::Noise(error) => write!(f, "handshake crypto failure: {error}"),
            Self::Cert(error) => write!(f, "server certificate rejected: {error}"),
        }
    }
}

impl std::error::Error for HandshakeError {}

impl From<ProtoError> for HandshakeError {
    fn from(error: ProtoError) -> Self {
        Self::Malformed(error)
    }
}

impl From<NoiseError> for HandshakeError {
    fn from(error: NoiseError) -> Self {
        Self::Noise(error)
    }
}

impl From<CertError> for HandshakeError {
    fn from(error: CertError) -> Self {
        Self::Cert(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Start,
    HelloSent,
    FinishSent,
    Failed,
    Done,
}

pub struct ClientHandshake {
    symmetric: Option<SymmetricState>,
    ephemeral: KeyPair,
    static_key: KeyPair,
    root: [u8; 32],
    stage: Stage,
}

impl ClientHandshake {
    /// `header` is the 4-byte connection header, used as the Noise prologue.
    /// `static_key` is the device's persistent noise key.
    pub fn new(header: &[u8; 4], ephemeral: KeyPair, static_key: KeyPair) -> Self {
        Self {
            symmetric: Some(SymmetricState::new(header)),
            ephemeral,
            static_key,
            root: cert::ROOT_PUBLIC_KEY,
            stage: Stage::Start,
        }
    }

    /// Overrides the pinned root key. For tests with a fake verifier.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_root(mut self, root: [u8; 32]) -> Self {
        self.root = root;
        self
    }

    /// The first message: our ephemeral public key.
    pub fn client_hello(&mut self) -> Result<Vec<u8>, HandshakeError> {
        if self.stage != Stage::Start {
            return Err(HandshakeError::WrongState);
        }
        let symmetric = self.symmetric.as_mut().ok_or(HandshakeError::WrongState)?;
        symmetric.mix_hash(self.ephemeral.public());
        self.stage = Stage::HelloSent;
        let mut hello = Writer::new();
        hello.bytes(1, self.ephemeral.public());
        let mut message = Writer::new();
        message.message(2, &hello);
        Ok(message.finish())
    }

    /// Consumes the server's reply and returns the `ClientFinish` message.
    /// `client_payload` is the serialized client payload; `now_unix` is the
    /// current time for certificate validity checks.
    pub fn handle_server_hello(
        &mut self,
        message: &[u8],
        client_payload: &[u8],
        now_unix: u64,
        verifier: &dyn CertVerifier,
    ) -> Result<Vec<u8>, HandshakeError> {
        if self.stage != Stage::HelloSent {
            return Err(HandshakeError::WrongState);
        }
        self.stage = Stage::Failed;
        let result = self.server_hello_inner(message, client_payload, now_unix, verifier);
        if result.is_ok() {
            self.stage = Stage::FinishSent;
        }
        result
    }

    fn server_hello_inner(
        &mut self,
        message: &[u8],
        client_payload: &[u8],
        now_unix: u64,
        verifier: &dyn CertVerifier,
    ) -> Result<Vec<u8>, HandshakeError> {
        let hello = proto::last_bytes(message, 3)?
            .ok_or(HandshakeError::BadServerHello("no serverHello"))?;
        let server_ephemeral: [u8; KEY_LEN] = proto::last_bytes(hello, 1)?
            .ok_or(HandshakeError::BadServerHello("no ephemeral"))?
            .try_into()
            .map_err(|_| HandshakeError::BadServerHello("ephemeral is not 32 bytes"))?;
        let static_ct =
            proto::last_bytes(hello, 2)?.ok_or(HandshakeError::BadServerHello("no static"))?;
        let payload_ct =
            proto::last_bytes(hello, 3)?.ok_or(HandshakeError::BadServerHello("no payload"))?;
        if static_ct.len() != KEY_LEN + TAG_LEN {
            return Err(HandshakeError::BadServerHello("static is not 48 bytes"));
        }
        if payload_ct.len() > MAX_SERVER_PAYLOAD {
            return Err(HandshakeError::BadServerHello("payload is too large"));
        }

        let symmetric = self.symmetric.as_mut().ok_or(HandshakeError::WrongState)?;
        // e, ee
        symmetric.mix_hash(&server_ephemeral);
        symmetric.mix_key(&*self.ephemeral.diffie_hellman(&server_ephemeral)?);
        // s, es
        let server_static: [u8; KEY_LEN] = symmetric
            .decrypt_and_hash(static_ct)?
            .try_into()
            .map_err(|_| HandshakeError::BadServerHello("static plaintext is not 32 bytes"))?;
        symmetric.mix_key(&*self.ephemeral.diffie_hellman(&server_static)?);
        // Certificate chain, bound to the static key just decrypted.
        let chain = symmetric.decrypt_and_hash(payload_ct)?;
        cert::verify_chain(&chain, &server_static, now_unix, verifier, &self.root)?;
        // -> s, se
        let encrypted_static = symmetric.encrypt_and_hash(self.static_key.public())?;
        symmetric.mix_key(&*self.static_key.diffie_hellman(&server_ephemeral)?);
        let encrypted_payload = symmetric.encrypt_and_hash(client_payload)?;

        let mut finish = Writer::new();
        finish
            .bytes(1, &encrypted_static)
            .bytes(2, &encrypted_payload);
        let mut message = Writer::new();
        message.message(4, &finish);
        Ok(message.finish())
    }

    /// Ends the handshake after the finish message went out.
    pub fn finish(mut self) -> Result<TransportCipher, HandshakeError> {
        if self.stage != Stage::FinishSent {
            return Err(HandshakeError::WrongState);
        }
        self.stage = Stage::Done;
        let symmetric = self.symmetric.take().ok_or(HandshakeError::WrongState)?;
        Ok(symmetric.split(true))
    }
}

impl fmt::Debug for ClientHandshake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientHandshake")
            .field("stage", &self.stage)
            .finish_non_exhaustive()
    }
}

/// A scripted server for tests: runs the responder half with the same
/// primitives and a fake certificate chain.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use crate::cert::testing as cert_testing;

    pub struct TestResponder {
        symmetric: SymmetricState,
        ephemeral: KeyPair,
        static_key: KeyPair,
        chain: Vec<u8>,
    }

    pub struct Finished {
        pub transport: TransportCipher,
        pub client_static: [u8; 32],
        pub client_payload: Vec<u8>,
    }

    impl TestResponder {
        /// The chain is valid at `now_unix` and rooted at `root` under
        /// [`cert_testing::InsecureHashVerifier`].
        pub fn new(
            header: &[u8; 4],
            ephemeral: KeyPair,
            static_key: KeyPair,
            root: &[u8; 32],
            now_unix: u64,
        ) -> Self {
            let chain = cert_testing::chain(root, &[0x33; 32], static_key.public(), now_unix);
            Self::with_chain(header, ephemeral, static_key, chain)
        }

        pub fn with_chain(
            header: &[u8; 4],
            ephemeral: KeyPair,
            static_key: KeyPair,
            chain: Vec<u8>,
        ) -> Self {
            Self {
                symmetric: SymmetricState::new(header),
                ephemeral,
                static_key,
                chain,
            }
        }

        /// Takes the client hello, returns the server hello message.
        pub fn handle_client_hello(&mut self, message: &[u8]) -> Result<Vec<u8>, HandshakeError> {
            let hello = proto::last_bytes(message, 2)?
                .ok_or(HandshakeError::BadServerHello("no clientHello"))?;
            let client_ephemeral: [u8; 32] = proto::last_bytes(hello, 1)?
                .ok_or(HandshakeError::BadServerHello("no ephemeral"))?
                .try_into()
                .map_err(|_| HandshakeError::BadServerHello("ephemeral length"))?;
            let s = &mut self.symmetric;
            s.mix_hash(&client_ephemeral);
            s.mix_hash(self.ephemeral.public());
            s.mix_key(&*self.ephemeral.diffie_hellman(&client_ephemeral)?);
            let static_ct = s.encrypt_and_hash(self.static_key.public())?;
            s.mix_key(&*self.static_key.diffie_hellman(&client_ephemeral)?);
            let payload_ct = s.encrypt_and_hash(&self.chain)?;
            let mut server = Writer::new();
            server
                .bytes(1, self.ephemeral.public())
                .bytes(2, &static_ct)
                .bytes(3, &payload_ct);
            let mut out = Writer::new();
            out.message(3, &server);
            Ok(out.finish())
        }

        pub fn handle_client_finish(mut self, message: &[u8]) -> Result<Finished, HandshakeError> {
            let finish = proto::last_bytes(message, 4)?
                .ok_or(HandshakeError::BadServerHello("no clientFinish"))?;
            let static_ct =
                proto::last_bytes(finish, 1)?.ok_or(HandshakeError::BadServerHello("no static"))?;
            let payload_ct = proto::last_bytes(finish, 2)?
                .ok_or(HandshakeError::BadServerHello("no payload"))?;
            let s = &mut self.symmetric;
            let client_static: [u8; 32] = s
                .decrypt_and_hash(static_ct)?
                .try_into()
                .map_err(|_| HandshakeError::BadServerHello("static length"))?;
            s.mix_key(&*self.ephemeral.diffie_hellman(&client_static)?);
            let client_payload = s.decrypt_and_hash(payload_ct)?;
            Ok(Finished {
                transport: self.symmetric.split(false),
                client_static,
                client_payload,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use crate::cert::testing::{InsecureHashVerifier, chain};

    const HEADER: [u8; 4] = [b'W', b'A', 6, 3];
    const NOW: u64 = 1_800_000_000;
    const ROOT: [u8; 32] = [0xAA; 32];

    fn pairs() -> (ClientHandshake, TestResponder) {
        let client = ClientHandshake::new(
            &HEADER,
            KeyPair::from_secret([1; 32]),
            KeyPair::from_secret([2; 32]),
        )
        .with_root(ROOT);
        let server = TestResponder::new(
            &HEADER,
            KeyPair::from_secret([3; 32]),
            KeyPair::from_secret([4; 32]),
            &ROOT,
            NOW,
        );
        (client, server)
    }

    #[test]
    fn full_handshake_against_a_test_responder() {
        let (mut client, mut server) = pairs();
        let hello = client.client_hello().unwrap();
        let reply = server.handle_client_hello(&hello).unwrap();
        let finish = client
            .handle_server_hello(&reply, b"client payload", NOW, &InsecureHashVerifier)
            .unwrap();
        let mut client_t = client.finish().unwrap();
        let done = server.handle_client_finish(&finish).unwrap();
        assert_eq!(done.client_payload, b"client payload");
        assert_eq!(&done.client_static, KeyPair::from_secret([2; 32]).public());
        let mut server_t = done.transport;
        let ct = client_t.encrypt(b"ping").unwrap();
        assert_eq!(server_t.decrypt(&ct).unwrap(), b"ping");
        let ct = server_t.encrypt(b"pong").unwrap();
        assert_eq!(client_t.decrypt(&ct).unwrap(), b"pong");
    }

    #[test]
    fn a_different_header_breaks_the_handshake() {
        let (mut client, _) = pairs();
        let mut server = TestResponder::new(
            &[b'W', b'A', 6, 4],
            KeyPair::from_secret([3; 32]),
            KeyPair::from_secret([4; 32]),
            &ROOT,
            NOW,
        );
        let hello = client.client_hello().unwrap();
        let reply = server.handle_client_hello(&hello).unwrap();
        assert!(matches!(
            client.handle_server_hello(&reply, b"p", NOW, &InsecureHashVerifier),
            Err(HandshakeError::Noise(NoiseError::Decrypt))
        ));
    }

    #[test]
    fn rejects_chain_for_a_different_static_key() {
        let (mut client, _) = pairs();
        let bad_chain = chain(&ROOT, &[9; 32], &[0x55; 32], NOW);
        let mut server = TestResponder::with_chain(
            &HEADER,
            KeyPair::from_secret([3; 32]),
            KeyPair::from_secret([4; 32]),
            bad_chain,
        );
        let hello = client.client_hello().unwrap();
        let reply = server.handle_client_hello(&hello).unwrap();
        assert_eq!(
            client
                .handle_server_hello(&reply, b"p", NOW, &InsecureHashVerifier)
                .unwrap_err(),
            HandshakeError::Cert(CertError::KeyMismatch)
        );
        // After a failure the handshake cannot be resumed.
        assert_eq!(
            client
                .handle_server_hello(&reply, b"p", NOW, &InsecureHashVerifier)
                .unwrap_err(),
            HandshakeError::WrongState
        );
        assert_eq!(client.finish().unwrap_err(), HandshakeError::WrongState);
    }

    #[test]
    fn rejects_expired_chain_and_wrong_root() {
        let (mut client, mut server) = pairs();
        let hello = client.client_hello().unwrap();
        let reply = server.handle_client_hello(&hello).unwrap();
        assert!(matches!(
            client.handle_server_hello(&reply, b"p", NOW + 10_000, &InsecureHashVerifier),
            Err(HandshakeError::Cert(CertError::Expired(_)))
        ));
        let mut client = ClientHandshake::new(
            &HEADER,
            KeyPair::from_secret([1; 32]),
            KeyPair::from_secret([2; 32]),
        );
        let mut server = TestResponder::new(
            &HEADER,
            KeyPair::from_secret([3; 32]),
            KeyPair::from_secret([4; 32]),
            &ROOT,
            NOW,
        );
        let hello = client.client_hello().unwrap();
        let reply = server.handle_client_hello(&hello).unwrap();
        assert_eq!(
            client
                .handle_server_hello(&reply, b"p", NOW, &InsecureHashVerifier)
                .unwrap_err(),
            HandshakeError::Cert(CertError::BadSignature(cert::Which::Intermediate))
        );
    }

    #[test]
    fn rejects_malformed_server_hellos() {
        let (mut client, mut server) = pairs();
        let hello = client.client_hello().unwrap();
        let reply = server.handle_client_hello(&hello).unwrap();
        // Every truncation fails cleanly (never panics, never succeeds).
        for cut in 0..reply.len() {
            let (mut c, _) = pairs();
            c.client_hello().unwrap();
            assert!(
                c.handle_server_hello(&reply[..cut], b"p", NOW, &InsecureHashVerifier)
                    .is_err(),
                "cut {cut}"
            );
        }
        // Flipping any byte also fails.
        for index in 0..reply.len() {
            let (mut c, _) = pairs();
            c.client_hello().unwrap();
            let mut copy = reply.clone();
            copy[index] ^= 0x01;
            assert!(
                c.handle_server_hello(&copy, b"p", NOW, &InsecureHashVerifier)
                    .is_err(),
                "flip {index}"
            );
        }
    }

    #[test]
    fn steps_are_ordered() {
        let (mut client, _) = pairs();
        assert_eq!(
            client
                .handle_server_hello(&[], b"p", NOW, &InsecureHashVerifier)
                .unwrap_err(),
            HandshakeError::WrongState
        );
        client.client_hello().unwrap();
        assert_eq!(
            client.client_hello().unwrap_err(),
            HandshakeError::WrongState
        );
    }

    #[test]
    fn zero_server_ephemeral_is_rejected() {
        let (mut client, _) = pairs();
        client.client_hello().unwrap();
        let mut server = Writer::new();
        server
            .bytes(1, &[0; 32])
            .bytes(2, &[0; 48])
            .bytes(3, &[0; 20]);
        let mut message = Writer::new();
        message.message(3, &server);
        assert_eq!(
            client
                .handle_server_hello(&message.finish(), b"p", NOW, &InsecureHashVerifier)
                .unwrap_err(),
            HandshakeError::Noise(NoiseError::WeakPublicKey)
        );
    }
}
