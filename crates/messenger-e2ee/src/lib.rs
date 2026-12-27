//! Sans-I/O transport for Messenger's end-to-end encrypted chat socket.
//!
//! Nothing in this crate opens a socket, spawns a thread or reads a clock.
//! A websocket driver hands in whole binary messages and clock readings,
//! sends whatever the machine queues, and reacts to its events, in the same
//! way as the gateway machine in `messenger-protocol`.
//!
//! The pieces, bottom up:
//!
//! - `noise`: the `Noise_XX_25519_AESGCM_SHA256` handshake and the
//!   post-handshake transport cipher.
//! - `frame`: the 3-byte length-prefixed frame layer and the connection
//!   header sent in front of the first frame.
//! - `node` and `tokens`: the binary-node codec.
//! - `payload`: the client payload sent during the handshake.
//! - `connection`: the state machine that ties them together.
//! - `verifier`: the real (XEdDSA) certificate-signature check.
//!
//! On top of that sit the pieces of the chat client: `device` (keys and
//! sessions, with a caller-supplied `StateStore`), `registration` (at most
//! once), `client` (the blocking driver), `receive` (stanza to typed events)
//! and the I/O seams `http` and `websocket`. See `docs/e2ee-client.md`.
//!
//! Licence: the crate is AGPL-3.0-or-later, except `tokens.rs`, which holds string tables
//! taken from whatsmeow and stays MPL-2.0.

pub mod activity;
pub mod call_notice;
pub mod cert;
pub mod client;
pub mod connection;
pub mod device;
pub mod diagnostics;
pub mod events;
pub mod failure;
pub mod frame;
pub mod group;
pub mod group_notice;
pub mod handshake;
pub mod http;
pub mod jid;
pub mod node;
pub mod link_page;
pub mod media;
pub mod noise;
pub mod prekeys;
pub mod payload;
pub mod proto;
pub mod receive;
pub mod registration;
mod resend;
pub mod outgoing;
pub mod poll_vote;
pub mod send;
pub mod tokens;
pub mod unlinked;
pub mod verifier;
pub mod websocket;

#[cfg(test)]
mod fake_server;
#[cfg(test)]
mod peak;
#[cfg(test)]
mod group_change_tests;
#[cfg(test)]
mod group_send_tests;
#[cfg(test)]
mod resend_tests;
#[cfg(test)]
mod send_tests;
#[cfg(test)]
mod session_tests;
