//! A blocking Messenger web-session client loop.
//!
//! Composes [`crate::web_session`] (cookies and bootstrap page),
//! [`crate::gateway`] (frames, stream machine, requests) and
//! [`crate::lightspeed`] (response decoding) behind two small seams:
//! [`Http`] for the bootstrap GET and [`Transport`] for the websocket. Both
//! have real implementations here and scripted fakes in the tests, so the
//! loop is exercised offline.
//!
//! Flow order, as described in `docs/web-session-connector.md`: load the
//! messages page, open the gateway socket, open one persistent stream per
//! sync database, then exchange one-off task requests for sends and reads.

mod chat_state;
mod core;
mod history;
pub use self::history::sent_about;
mod mailbox;
mod http;
mod join;
mod manage;
mod media;
mod people;
mod pinned_chats;
mod polls;
mod presence;
mod search;
mod transport;
pub mod wake;

/// The variant of an envelope error, for the shape recorder.
#[cfg(feature = "shape-recorder")]
fn envelope_error_name(error: &crate::gateway::response::ResponseError) -> &'static str {
    use crate::gateway::response::ResponseError as E;
    match error {
        E::TooLarge => "TooLarge",
        E::InvalidJson => "InvalidJson",
        E::NotAnObject => "NotAnObject",
        E::DuplicateField(_) => "DuplicateField",
        E::InvalidField(_) => "InvalidField",
        E::TooManyDependencies => "TooManyDependencies",
    }
}

#[cfg(test)]
mod tests;

pub use self::core::{Connector, ConnectorError, ConnectorEvent, ReactionOutcome};
pub use self::people::ChatOutcome;
pub use self::manage::replaced_thread;
pub use self::http::{
    Bootstrap, Http, HttpError, HttpResponse, MAX_BODY_BYTES, ReqwestHttp, fetch_bootstrap,
};
pub use self::transport::{dial, 
    Transport, TransportError, TungsteniteTransport, build_websocket_request,
};
