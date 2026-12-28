//! Messenger calls without a browser: what is said to set one up. No I/O.
//!
//! The form of the messages was read off calls between two accounts of ours on 2026-12-28. Nothing
//! here is Meta's code.
//!
//! - `session`: one call, from the ring to the end.
//! - `sound`: what is said and heard, encoded and played in time.
//! - `talk`: the encrypted connection that carries the call.
//! - `thrift`: Thrift's compact protocol, in which the messages are written.
//! - `bundle`: the keys that go with a join.
//! - `message`: what is said, from the ring to the end.
//! - `path`: how this device looks from outside.
//! - `proof`: the signature by which each side knows who the other is.

pub mod bundle;
pub mod message;
pub mod path;
pub mod proof;
pub mod session;
pub mod sound;
pub mod talk;
pub mod thrift;
