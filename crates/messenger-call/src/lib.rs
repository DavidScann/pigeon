//! Messenger calls without a browser: what is said to set one up. No I/O.
//!
//! The form of the messages was read off calls between two accounts of ours on 2026-12-28. Nothing
//! here is Meta's code.
//!
//! - `thrift`: Thrift's compact protocol, in which the messages are written.
//! - `proof`: the signature by which each side knows who the other is.

pub mod proof;
pub mod thrift;
