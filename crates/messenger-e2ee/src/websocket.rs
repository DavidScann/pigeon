//! The real websocket: `tungstenite` over rustls, implementing the
//! `messenger-protocol` [`Transport`] trait the connector already uses.
//!
//! Endpoint and headers come from the research notes §2.1: the upgrade
//! carries `Origin` and a browser `User-Agent` and no cookies; authorisation
//! travels in the Noise payload.

use messenger_protocol::connector::{
    Transport, TransportError,
    wake::{GLANCE, Wait, Waker, wait},
};
use std::{
    net::TcpStream,
    time::{Duration, Instant},
};
use tungstenite::{
    Message, WebSocket,
    client::IntoClientRequest,
    http::{HeaderName, HeaderValue, Request},
    stream::MaybeTlsStream,
};

pub const E2EE_WEBSOCKET_URL: &str = "wss://web-chat-e2ee.facebook.com/ws/chat";
pub const E2EE_ORIGIN: &str = "https://www.facebook.com";

/// Longest run of non-binary websocket messages skipped in one `recv`.
const MAX_SKIPPED_MESSAGES: usize = 16;

/// The HTTP upgrade request. Nothing in it is secret.
pub fn build_request(url: &str, user_agent: &str) -> Result<Request<()>, TransportError> {
    let mut request = url
        .into_client_request()
        .map_err(|_| TransportError::Handshake)?;
    for (name, value) in [("origin", E2EE_ORIGIN), ("user-agent", user_agent)] {
        request.headers_mut().insert(
            HeaderName::from_static(name),
            HeaderValue::from_str(value).map_err(|_| TransportError::Handshake)?,
        );
    }
    Ok(request)
}

/// [`Transport`] over a blocking `tungstenite` socket.
pub struct E2eeWebSocket {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    closed: bool,
    waker: Waker,
}

impl E2eeWebSocket {
    /// Opens the socket. This is the only place the E2EE client dials out.
    pub fn connect(url: &str, user_agent: &str) -> Result<Self, TransportError> {
        let request = build_request(url, user_agent)?;
        let (socket, _response) =
            tungstenite::connect(request).map_err(|_| TransportError::Handshake)?;
        Ok(Self {
            socket,
            closed: false,
            waker: Waker::default(),
        })
    }

    /// Lets `waker` end a wait in `recv` early, with nothing received.
    pub fn wake_with(&mut self, waker: Waker) {
        self.waker = waker;
    }

    fn tcp(&self) -> Option<&TcpStream> {
        match self.socket.get_ref() {
            MaybeTlsStream::Plain(stream) => Some(stream),
            MaybeTlsStream::Rustls(stream) => Some(stream.get_ref()),
            _ => None,
        }
    }
}

fn map_error(error: tungstenite::Error) -> TransportError {
    match error {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => {
            TransportError::Closed { code: None }
        }
        tungstenite::Error::Io(_) => TransportError::Io,
        _ => TransportError::Protocol,
    }
}

impl Transport for E2eeWebSocket {
    fn send(&mut self, message: Vec<u8>) -> Result<(), TransportError> {
        if self.closed {
            return Err(TransportError::Closed { code: None });
        }
        self.socket
            .send(Message::binary(message))
            .map_err(map_error)
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, TransportError> {
        if self.closed {
            return Err(TransportError::Closed { code: None });
        }
        let until = Instant::now() + timeout;
        self.tcp()
            .ok_or(TransportError::Io)?
            .set_read_timeout(Some(GLANCE))
            .map_err(|_| TransportError::Io)?;
        let mut skipped = 0;
        while skipped < MAX_SKIPPED_MESSAGES {
            match self.socket.read() {
                Ok(Message::Binary(bytes)) => return Ok(Some(bytes.to_vec())),
                Ok(Message::Close(frame)) => {
                    self.closed = true;
                    return Err(TransportError::Closed {
                        code: frame.map(|frame| u16::from(frame.code)),
                    });
                }
                Ok(_) => skipped += 1,
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    // Nothing is held back in the TLS and websocket layers now.
                    let tcp = self.tcp().ok_or(TransportError::Io)?;
                    match wait(tcp, &self.waker, until).map_err(|_| TransportError::Io)? {
                        Wait::Readable => {}
                        Wait::Woken | Wait::TimedOut => return Ok(None),
                    }
                }
                Err(error) => {
                    self.closed = true;
                    return Err(map_error(error));
                }
            }
        }
        Ok(None)
    }

    fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.socket.close(None);
            let _ = self.socket.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_upgrade_request_has_origin_and_agent_and_no_cookies() {
        let request = build_request(E2EE_WEBSOCKET_URL, "Agent/1").unwrap();
        assert_eq!(request.uri().host(), Some("web-chat-e2ee.facebook.com"));
        assert_eq!(request.uri().path(), "/ws/chat");
        assert_eq!(request.headers()["origin"], E2EE_ORIGIN);
        assert_eq!(request.headers()["user-agent"], "Agent/1");
        assert!(request.headers().get("cookie").is_none());
        assert!(request.headers().contains_key("sec-websocket-key"));
    }

    #[test]
    fn a_non_websocket_url_or_bad_agent_is_a_handshake_error() {
        assert_eq!(
            build_request("not a url", "ua").unwrap_err(),
            TransportError::Handshake
        );
        assert_eq!(
            build_request(E2EE_WEBSOCKET_URL, "bad\nagent").unwrap_err(),
            TransportError::Handshake
        );
    }
}
