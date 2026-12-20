//! Typed server-side failures: the `<failure>` node that can answer the
//! client payload, and the `<stream:error>` node (with its `<conflict>`
//! child) that can arrive at any time.
//!
//! Codes follow the reference's connect-failure table (research notes §2.4).
//! What to do about each is a local policy, expressed as [`Action`].

use crate::node::Node;
use std::{fmt, time::Duration};

/// What the owner of the connection should do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Open a fresh connection, same credentials.
    Reconnect,
    /// Refresh the CAT (the `MAWCatQuery`), then reconnect.
    RefreshCatThenReconnect,
    /// The server no longer knows this device: wipe the local E2EE store and
    /// register a new device, at most once.
    RegisterNewDevice,
    /// The account or device was logged out: wipe the session, stop.
    StopLoggedOut,
    /// Do not reconnect automatically.
    Stop,
}

/// A `<failure reason="…">` node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectFailure {
    /// 400
    Generic,
    /// 401
    LoggedOut,
    /// 402, with the ban reason code and how long it lasts when given.
    TemporaryBan {
        code: Option<u32>,
        expires_in: Option<Duration>,
    },
    /// 403: the primary device is gone ("locked").
    Locked,
    /// 405
    ClientOutdated,
    /// 406: logged out for an unknown reason ("banned").
    Banned,
    /// 409
    BadUserAgent,
    /// 413
    CatExpired,
    /// 414
    CatInvalid,
    /// 415
    DeviceNotFound,
    /// 418
    ClientUnknown,
    /// 500
    InternalServerError,
    /// 503
    ServiceUnavailable,
    /// Any other code, or a missing/garbled `reason`.
    Other {
        reason: Option<u32>,
        message: Option<String>,
    },
}

fn number(node: &Node, key: &str) -> Option<u32> {
    node.attr_string(key)?.parse().ok()
}

impl ConnectFailure {
    /// Parses a `<failure>` node.
    pub fn from_node(node: &Node) -> Self {
        match number(node, "reason") {
            Some(400) => Self::Generic,
            Some(401) => Self::LoggedOut,
            Some(402) => Self::TemporaryBan {
                code: number(node, "code"),
                expires_in: number(node, "expire").map(|s| Duration::from_secs(u64::from(s))),
            },
            Some(403) => Self::Locked,
            Some(405) => Self::ClientOutdated,
            Some(406) => Self::Banned,
            Some(409) => Self::BadUserAgent,
            Some(413) => Self::CatExpired,
            Some(414) => Self::CatInvalid,
            Some(415) => Self::DeviceNotFound,
            Some(418) => Self::ClientUnknown,
            Some(500) => Self::InternalServerError,
            Some(503) => Self::ServiceUnavailable,
            reason => Self::Other {
                reason,
                message: node.attr_string("message"),
            },
        }
    }

    pub fn action(&self) -> Action {
        match self {
            Self::LoggedOut | Self::Locked | Self::Banned => Action::StopLoggedOut,
            Self::CatExpired | Self::CatInvalid => Action::RefreshCatThenReconnect,
            Self::DeviceNotFound => Action::RegisterNewDevice,
            Self::InternalServerError | Self::ServiceUnavailable => Action::Reconnect,
            _ => Action::Stop,
        }
    }
}

impl fmt::Display for ConnectFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Generic => f.write_str("400: generic connect failure"),
            Self::LoggedOut => f.write_str("401: logged out"),
            Self::TemporaryBan { code, expires_in } => {
                write!(
                    f,
                    "402: temporarily banned (code {code:?}, expires in {expires_in:?})"
                )
            }
            Self::Locked => f.write_str("403: primary device gone (locked)"),
            Self::ClientOutdated => f.write_str("405: client outdated"),
            Self::Banned => f.write_str("406: logged out for an unknown reason"),
            Self::BadUserAgent => f.write_str("409: user agent rejected"),
            Self::CatExpired => f.write_str("413: auth token expired"),
            Self::CatInvalid => f.write_str("414: auth token invalid"),
            Self::DeviceNotFound => f.write_str("415: device not found"),
            Self::ClientUnknown => f.write_str("418: client unknown"),
            Self::InternalServerError => f.write_str("500: internal server error"),
            Self::ServiceUnavailable => f.write_str("503: service unavailable"),
            Self::Other { reason, message } => {
                write!(f, "unknown connect failure {reason:?} ({message:?})")
            }
        }
    }
}

impl std::error::Error for ConnectFailure {}

/// A `<stream:error code="…">` node, optionally holding `<conflict type="…"/>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamError {
    /// 515: the server wants us to reconnect.
    Reconnect,
    /// 401 with `<conflict type="device_removed"/>`.
    DeviceRemoved,
    /// `<conflict type="replaced"/>`: another connection took over.
    Replaced,
    /// 503
    ServiceUnavailable,
    /// 413
    CatExpired,
    /// 414
    CatInvalid,
    Other {
        code: Option<String>,
        conflict: Option<String>,
        /// The first child's tag, a protocol token, so an unmodelled error can be told apart.
        child: Option<String>,
    },
}

impl StreamError {
    /// Parses a `<stream:error>` node.
    pub fn from_node(node: &Node) -> Self {
        let code = node.attr_string("code");
        let conflict = node.child("conflict").and_then(|c| c.attr_string("type"));
        match (code.as_deref(), conflict.as_deref()) {
            (Some("515"), _) => Self::Reconnect,
            (Some("401"), Some("device_removed")) => Self::DeviceRemoved,
            (_, Some("replaced")) => Self::Replaced,
            (Some("503"), _) => Self::ServiceUnavailable,
            (Some("413"), _) => Self::CatExpired,
            (Some("414"), _) => Self::CatInvalid,
            _ => Self::Other {
                code,
                conflict,
                child: node.children().first().map(|child| child.tag.clone()),
            },
        }
    }

    pub fn action(&self) -> Action {
        match self {
            Self::Reconnect | Self::ServiceUnavailable => Action::Reconnect,
            Self::CatExpired | Self::CatInvalid => Action::RefreshCatThenReconnect,
            Self::DeviceRemoved => Action::RegisterNewDevice,
            // Never fight another connection for the same device.
            Self::Replaced | Self::Other { .. } => Action::Stop,
        }
    }
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reconnect => f.write_str("stream error 515: reconnect requested"),
            Self::DeviceRemoved => f.write_str("stream error 401: device removed"),
            Self::Replaced => f.write_str("stream error: connection replaced by another client"),
            Self::ServiceUnavailable => f.write_str("stream error 503: service unavailable"),
            Self::CatExpired => f.write_str("stream error 413: auth token expired"),
            Self::CatInvalid => f.write_str("stream error 414: auth token invalid"),
            Self::Other {
                code,
                conflict,
                child,
            } => {
                write!(
                    f,
                    "unknown stream error (code {code:?}, conflict {conflict:?}, child {child:?})"
                )
            }
        }
    }
}

impl std::error::Error for StreamError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(reason: &str) -> Node {
        Node::new("failure").with_attr("reason", reason)
    }

    #[test]
    fn failure_codes_map_to_variants_and_actions() {
        let cases = [
            ("400", ConnectFailure::Generic, Action::Stop),
            ("401", ConnectFailure::LoggedOut, Action::StopLoggedOut),
            ("403", ConnectFailure::Locked, Action::StopLoggedOut),
            ("405", ConnectFailure::ClientOutdated, Action::Stop),
            ("406", ConnectFailure::Banned, Action::StopLoggedOut),
            ("409", ConnectFailure::BadUserAgent, Action::Stop),
            (
                "413",
                ConnectFailure::CatExpired,
                Action::RefreshCatThenReconnect,
            ),
            (
                "414",
                ConnectFailure::CatInvalid,
                Action::RefreshCatThenReconnect,
            ),
            (
                "415",
                ConnectFailure::DeviceNotFound,
                Action::RegisterNewDevice,
            ),
            ("418", ConnectFailure::ClientUnknown, Action::Stop),
            (
                "500",
                ConnectFailure::InternalServerError,
                Action::Reconnect,
            ),
            ("503", ConnectFailure::ServiceUnavailable, Action::Reconnect),
        ];
        for (code, expected, action) in cases {
            let parsed = ConnectFailure::from_node(&failure(code));
            assert_eq!(parsed, expected, "{code}");
            assert_eq!(parsed.action(), action, "{code}");
            assert!(!parsed.to_string().is_empty());
        }
    }

    #[test]
    fn temporary_ban_carries_code_and_expiry() {
        let node = failure("402")
            .with_attr("code", "104")
            .with_attr("expire", "3600");
        assert_eq!(
            ConnectFailure::from_node(&node),
            ConnectFailure::TemporaryBan {
                code: Some(104),
                expires_in: Some(Duration::from_secs(3600))
            }
        );
        assert_eq!(
            ConnectFailure::from_node(&failure("402")),
            ConnectFailure::TemporaryBan {
                code: None,
                expires_in: None
            }
        );
    }

    #[test]
    fn unknown_or_garbled_reasons_are_other() {
        assert_eq!(
            ConnectFailure::from_node(&failure("999").with_attr("message", "x")),
            ConnectFailure::Other {
                reason: Some(999),
                message: Some("x".into())
            }
        );
        assert_eq!(
            ConnectFailure::from_node(&Node::new("failure")),
            ConnectFailure::Other {
                reason: None,
                message: None
            }
        );
        assert_eq!(
            ConnectFailure::from_node(&failure("4x1")).action(),
            Action::Stop
        );
    }

    #[test]
    fn stream_errors_and_conflicts() {
        let stream = |code: &str| Node::new("stream:error").with_attr("code", code);
        let conflict = |code: &str, kind: &str| {
            stream(code).with_children(vec![Node::new("conflict").with_attr("type", kind)])
        };
        assert_eq!(
            StreamError::from_node(&stream("515")),
            StreamError::Reconnect
        );
        assert_eq!(
            StreamError::from_node(&conflict("401", "device_removed")),
            StreamError::DeviceRemoved
        );
        assert_eq!(
            StreamError::from_node(&conflict("409", "replaced")),
            StreamError::Replaced
        );
        assert_eq!(
            StreamError::from_node(&stream("503")),
            StreamError::ServiceUnavailable
        );
        assert_eq!(
            StreamError::from_node(&stream("413")),
            StreamError::CatExpired
        );
        assert_eq!(
            StreamError::from_node(&stream("414")),
            StreamError::CatInvalid
        );
        // 401 without a device_removed conflict is not "device removed".
        assert!(matches!(
            StreamError::from_node(&stream("401")),
            StreamError::Other { .. }
        ));
        assert_eq!(StreamError::Replaced.action(), Action::Stop);
        assert_eq!(
            StreamError::DeviceRemoved.action(),
            Action::RegisterNewDevice
        );
        assert_eq!(StreamError::Reconnect.action(), Action::Reconnect);
        assert_eq!(
            StreamError::CatInvalid.action(),
            Action::RefreshCatThenReconnect
        );
        assert_eq!(
            StreamError::from_node(&Node::new("stream:error")),
            StreamError::Other {
                code: None,
                conflict: None,
                child: None
            }
        );
        let mut with_child = Node::new("stream:error");
        with_child.content = crate::node::Content::Children(vec![Node::new("xml-not-well-formed")]);
        assert!(matches!(
            StreamError::from_node(&with_child),
            StreamError::Other { child: Some(tag), .. } if tag == "xml-not-well-formed"
        ));
    }
}
