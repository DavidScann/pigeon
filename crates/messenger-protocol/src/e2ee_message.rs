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
pub mod content;
pub mod decode;
pub mod encode;
pub mod readable;
pub mod share;
pub mod sync;
pub mod transport;
pub mod wire;

pub use application::{EphemeralSetting, PhotoSet};
pub use content::{Content, Edit, ExtendedText, MediaKind, MediaStub, Reaction, Revoke, Unshown};
pub use share::Share;
pub use sync::SyncAction;
pub use readable::{Contact, ContactDetail, Place, Point, PollSeal, PollText, PollVote, VoteChoice, decode_vote_choice};
pub use decode::{DecodeError, DecodedMessage, decode_application_content, decode_message, decode_message_with_limits};
pub use encode::{
    EncodeError, EncodedText, encode_edit_application, encode_location_application, encode_mention_application, encode_reaction_application, encode_reply_application, encode_revoke_application, encode_sync_application,
    encode_forwarded_media, encode_forwarded_text, encode_link_application, encode_media_reply, encode_text_application, encode_text_message, encode_timer_application, encode_transport,
};
pub use wire::{Limits, WireError};
