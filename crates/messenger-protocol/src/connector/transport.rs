//! The websocket seam: a binary-message transport.

use std::{
    fmt,
    net::TcpStream,
    time::{Duration, Instant},
};

use tungstenite::{
    Message, WebSocket,
    client::IntoClientRequest,
    http::{HeaderName, HeaderValue, Request},
    stream::MaybeTlsStream,
};

use super::wake::{GLANCE, Wait, Waker, wait};
use crate::gateway::connect::ConnectRequest;

/// Longest run of non-binary websocket messages skipped in one `recv`.
const MAX_SKIPPED_MESSAGES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// The peer closed the socket, with its close code when it sent one.
    Closed {
        code: Option<u16>,
    },
    /// The request could not be built or the handshake failed.
    Handshake,
    Io,
    /// The peer broke the websocket protocol.
    Protocol,
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "websocket transport failed: {self:?}")
    }
}
impl std::error::Error for TransportError {}

/// A connected websocket carrying binary messages.
pub trait Transport {
    fn send(&mut self, message: Vec<u8>) -> Result<(), TransportError>;
    /// Wait up to `timeout` for one binary message. `Ok(None)` means the
    /// wait timed out.
    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, TransportError>;
    fn close(&mut self);
}

/// Build the HTTP upgrade request for the gateway. The result holds cookies;
/// do not log it.
pub fn build_websocket_request(connect: &ConnectRequest) -> Result<Request<()>, TransportError> {
    let mut request = connect
        .url()
        .into_client_request()
        .map_err(|_| TransportError::Handshake)?;
    for (name, value) in connect.headers() {
        let name =
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| TransportError::Handshake)?;
        let mut value = HeaderValue::from_str(value).map_err(|_| TransportError::Handshake)?;
        value.set_sensitive(true);
        request.headers_mut().insert(name, value);
    }
    Ok(request)
}

/// How long one address may take to answer, and any one read or write after that.
const DIAL_WAIT: Duration = Duration::from_secs(10);

/// Opens a websocket. Unlike `tungstenite::connect` no step of it can wait for ever: over a network that
/// loses what is sent, an attempt has to end so that the next can begin.
pub fn dial(request: tungstenite::handshake::client::Request) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, TransportError> {
    dial_within(request, DIAL_WAIT)
}

fn dial_within(request: tungstenite::handshake::client::Request, wait: Duration)
    -> Result<WebSocket<MaybeTlsStream<TcpStream>>, TransportError> {
    use std::net::ToSocketAddrs;
    let host = request.uri().host().ok_or(TransportError::Handshake)?.to_owned();
    let port = request.uri().port_u16().unwrap_or(if request.uri().scheme_str() == Some("ws") { 80 } else { 443 });
    let stream = (host.trim_matches(['[', ']']), port).to_socket_addrs().map_err(|_| TransportError::Handshake)?
        .take(4).find_map(|address| TcpStream::connect_timeout(&address, wait).ok())
        .ok_or(TransportError::Handshake)?;
    stream.set_nodelay(true)
        .and_then(|()| stream.set_read_timeout(Some(wait)))
        .and_then(|()| stream.set_write_timeout(Some(wait)))
        .map_err(|_| TransportError::Io)?;
    tungstenite::client_tls(request, stream).map(|(socket, _)| socket).map_err(|_| TransportError::Handshake)
}

/// [`Transport`] over `tungstenite` with rustls and the webpki roots.
pub struct TungsteniteTransport {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    closed: bool,
    waker: Waker,
}

impl TungsteniteTransport {
    /// Open the socket. This is the only place the connector dials out.
    pub fn connect(request: &ConnectRequest) -> Result<Self, TransportError> {
        let request = build_websocket_request(request)?;
        let socket = dial(request)?;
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

impl Transport for TungsteniteTransport {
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
                    let code = frame.map(|frame| u16::from(frame.code));
                    return Err(TransportError::Closed { code });
                }
                // Text, ping, pong and raw frames carry nothing for us.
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
                    let error = map_error(error);
                    self.closed = true;
                    return Err(error);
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

fn map_error(error: tungstenite::Error) -> TransportError {
    match error {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => {
            TransportError::Closed { code: None }
        }
        tungstenite::Error::Io(_) => TransportError::Io,
        _ => TransportError::Protocol,
    }
}

#[cfg(test)]
mod dial_tests {
    use super::*;

    #[test]
    fn a_server_that_never_answers_does_not_hold_the_dial() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        for scheme in ["ws", "wss"] {
            let request = format!("{scheme}://{}/", silent.local_addr().unwrap()).into_client_request().unwrap();
            let started = Instant::now();
            assert_eq!(dial_within(request, Duration::from_millis(80)).err(), Some(TransportError::Handshake));
            assert!(started.elapsed() < Duration::from_secs(5));
        }
    }
}
