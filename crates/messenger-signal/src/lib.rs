//! Signal one-to-one session layer (phase 1: no networking).
//!
//! This crate implements the pieces of the Signal protocol that Messenger's
//! end-to-end encrypted chats use between two devices:
//!
//! * [`keys`]: X25519 key pairs, DH, and the 33-byte `0x05`-prefixed public key form.
//! * [`xeddsa`]: XEdDSA signatures made with X25519 identity keys.
//! * [`x3dh`]: prekey bundles and the initiator/responder key agreement.
//! * [`ratchet`]: the Double Ratchet (Signal variant) state machine.
//! * [`wire`] and [`protobuf`]: `SignalMessage` / `PreKeySignalMessage` encodings.
//! * [`store`] and [`session`]: storage traits, an in-memory store, and the
//!   high-level encrypt/decrypt entry points.
//!
//! It is written from Signal's public specifications and the RFCs. `CLEAN-ROOM.md` lists every
//! source, with the few facts that came from elsewhere. Sender keys (groups) live in [`sender_key`], [`sender_wire`], and [`group`].

pub mod error;
pub mod group;
pub mod kdf;
pub mod keys;
pub mod secret;
pub mod session;
pub mod protobuf;
pub mod ratchet;
pub mod sender_key;
pub mod sender_wire;
pub mod store;
pub mod wire;
pub mod x3dh;
pub mod xeddsa;

pub use error::{Result, SignalError};
pub use keys::{IdentityKeyPair, KeyPair, PrivateKey, PublicKey};
pub use secret::Secret;
