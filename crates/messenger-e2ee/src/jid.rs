//! Addresses used in stanzas.
//!
//! A [`Jid`] is `user[.agent][:device]@server`, or just a bare server. On
//! the wire it takes one of four shapes (see `node`): a user/server pair, an
//! agent+device form for WhatsApp-domain device addresses, the Messenger form
//! (`user`, `device`, server `msgr`), and the interop form.

use std::fmt;

pub const DEFAULT_USER_SERVER: &str = "s.whatsapp.net";
pub const GROUP_SERVER: &str = "g.us";
pub const HIDDEN_USER_SERVER: &str = "lid";
/// Server of Messenger end-to-end encrypted user addresses.
pub const MESSENGER_SERVER: &str = "msgr";
pub const INTEROP_SERVER: &str = "interop";
pub const HOSTED_SERVER: &str = "hosted";
pub const HOSTED_LID_SERVER: &str = "hosted.lid";

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Jid {
    pub user: String,
    /// Raw agent. Only meaningful for servers that do not imply one.
    pub agent: u8,
    pub device: u16,
    pub integrator: u16,
    pub server: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JidParseError(pub &'static str);

impl fmt::Display for JidParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid JID: {}", self.0)
    }
}

impl std::error::Error for JidParseError {}

impl Jid {
    pub fn new(user: impl Into<String>, server: impl Into<String>) -> Self {
        Self {
            user: user.into(),
            server: server.into(),
            ..Self::default()
        }
    }

    /// A Messenger device address `<fbid>:<device>@msgr`.
    pub fn messenger(user: impl Into<String>, device: u16) -> Self {
        Self {
            device,
            ..Self::new(user, MESSENGER_SERVER)
        }
    }

    pub fn server_only(server: impl Into<String>) -> Self {
        Self::new("", server)
    }

    /// The agent the wire's agent+device form uses for this server.
    pub(crate) fn actual_agent(&self) -> u8 {
        match self.server.as_str() {
            DEFAULT_USER_SERVER => 0,
            HIDDEN_USER_SERVER => 1,
            HOSTED_SERVER => 128,
            HOSTED_LID_SERVER => 129,
            _ => self.agent,
        }
    }

    pub(crate) fn from_agent_device(user: String, agent: u8, device: u8) -> Self {
        let (server, agent) = match agent {
            1 => (HIDDEN_USER_SERVER, 0),
            128 => (HOSTED_SERVER, 0),
            129 => (HOSTED_LID_SERVER, 0),
            other => (DEFAULT_USER_SERVER, other),
        };
        Self {
            user,
            agent,
            device: u16::from(device),
            integrator: 0,
            server: server.to_owned(),
        }
    }

    /// The same address without agent and device.
    pub fn to_non_device(&self) -> Self {
        Self {
            user: self.user.clone(),
            agent: 0,
            device: 0,
            integrator: self.integrator,
            server: self.server.clone(),
        }
    }

    pub fn parse(text: &str) -> Result<Self, JidParseError> {
        let Some((user, server)) = text.split_once('@') else {
            return Ok(Self::server_only(text));
        };
        if server.contains('@') {
            return Err(JidParseError("more than one '@'"));
        }
        let mut jid = Self::new(user, server);
        let number = |s: &str, what| s.parse::<u16>().map_err(|_| JidParseError(what));
        if let Some((name, rest)) = user.split_once('.') {
            let (agent, device) = match rest.split_once(':') {
                Some((agent, device)) => (agent, Some(device)),
                None => (rest, None),
            };
            if name.contains(['.', ':'])
                || agent.contains('.')
                || device.is_some_and(|d| d.contains(':'))
            {
                return Err(JidParseError("too many separators"));
            }
            jid.user = name.to_owned();
            jid.agent = u8::try_from(number(agent, "agent is not a number")?)
                .map_err(|_| JidParseError("agent is out of range"))?;
            if let Some(device) = device {
                jid.device = number(device, "device is not a number")?;
            }
        } else if let Some((name, device)) = user.split_once(':') {
            if device.contains(':') {
                return Err(JidParseError("too many colons"));
            }
            jid.user = name.to_owned();
            jid.device = number(device, "device is not a number")?;
        }
        Ok(jid)
    }
}

impl fmt::Display for Jid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.server.is_empty() {
            Ok(())
        } else if self.agent > 0 {
            write!(
                f,
                "{}.{}:{}@{}",
                self.user, self.agent, self.device, self.server
            )
        } else if self.device > 0 {
            write!(f, "{}:{}@{}", self.user, self.device, self.server)
        } else if !self.user.is_empty() {
            write!(f, "{}@{}", self.user, self.server)
        } else {
            f.write_str(&self.server)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_display_round_trip() {
        for text in [
            "s.whatsapp.net",
            "100012345@msgr",
            "100012345:7@msgr",
            "123.2:5@s.whatsapp.net",
            "1234-5678@g.us",
        ] {
            assert_eq!(Jid::parse(text).unwrap().to_string(), text);
        }
        let jid = Jid::parse("100:3@msgr").unwrap();
        assert_eq!(
            (jid.user.as_str(), jid.device, jid.server.as_str()),
            ("100", 3, "msgr")
        );
        assert_eq!(Jid::messenger("100", 3), jid);
        assert_eq!(jid.to_non_device().to_string(), "100@msgr");
    }

    #[test]
    fn rejects_garbage() {
        for text in [
            "a@b@c",
            "a:b@msgr",
            "a:1:2@msgr",
            "a.b@msgr",
            "a.1.2@msgr",
            "a.300@msgr",
            "a:70000@msgr",
        ] {
            assert!(Jid::parse(text).is_err(), "{text}");
        }
    }
}
