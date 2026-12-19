//! Protobuf layers wrapped around a Messenger end-to-end encrypted message.
//!
//! Offline only: this module decodes and encodes bytes. It does no networking
//! and no Signal cryptography.
//!
//! Field numbers and message names are interoperability facts taken from the
//! whatsmeow `.proto` files (MPL-2.0, `tulir/whatsmeow`, `proto/` folder):
//! `WAMsgTransport`, `WAMsgApplication`, `WAConsumerApplication` and
//! `WACommon`. Each use below cites the file and message it mirrors. The
//! `.proto` files themselves are not copied and no protobuf code generator is
//! used.

pub mod application;
pub mod common;
pub mod transport;
pub mod wire;

pub use wire::{Limits, WireError};
