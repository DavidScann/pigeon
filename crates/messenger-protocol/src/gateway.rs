//! Sans-I/O client for the Meta gateway LightSpeed socket.
//!
//! Layers, from the wire upward: [`frame`] (binary codec), [`connect`]
//! (URL, headers, close codes), [`machine`] (stream state machine with no
//! sockets or threads), [`request`], [`task`] and [`sync`] (LightSpeed
//! payloads) and [`response`] (published-response parser).

pub mod admin;
pub mod archive;
pub mod connect;
pub mod frame;
pub mod ids;
pub mod join;
mod json;
pub mod machine;
pub mod manage;
pub mod media;
pub mod people;
pub mod pin_chat;
pub mod polls;
pub mod contact;
pub mod presence;
pub mod request;
pub mod response;
pub mod search;
pub mod share_contact;
pub mod sync;
pub mod task;
pub mod unread;
