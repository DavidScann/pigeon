//! Shared Messenger protocol bytes. Transport and authenticated-session authority stay separate.

pub mod auth_codec;
pub mod auth_failure;
pub mod incoming_message;
pub mod incoming_wire;
pub mod incoming_packet;
pub mod session_validation;
pub mod auth_form;
pub mod auth_request;
pub mod password_crypto;
pub mod auth_transport;
pub mod lightspeed;
pub mod mention;
pub mod link_card;
pub mod web_session;
pub mod gateway;
pub mod connector;
pub mod e2ee_message;
