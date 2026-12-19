//! The client payload sent, encrypted, in the final handshake message. It
//! carries the Messenger authorisation: the account's user id, the E2EE
//! device id from registration and the short-lived CAT token.
//!
//! Hand-written protobuf for `ClientPayload`. Field numbers (from the
//! `waWa6` proto, as listed in the research notes §2.3):
//!
//! | field | number | value |
//! |---|---|---|
//! | `username` | 1 | user id, `uint64` |
//! | `passive` | 3 | `false` |
//! | `userAgent` | 5 | nested [`UserAgent`] |
//! | `connectType` | 12 | `WIFI_UNKNOWN` = 1 |
//! | `connectReason` | 13 | see [`ConnectReason`] |
//! | `device` | 18 | device id, `uint32` |
//! | `product` | 20 | `MESSENGER` = 1 |
//! | `fbCat` | 21 | CAT token bytes |
//! | `fbUserAgent` | 22 | browser user-agent string bytes |
//! | `pull` | 33 | `true` |
//!
//! The CAT and user-agent are secrets or fingerprints; `Debug` never prints
//! them and the CAT is wiped on drop.

use crate::proto::Writer;
use std::fmt;
use zeroize::Zeroizing;

const PRODUCT_MESSENGER: u64 = 1;
const CONNECT_TYPE_WIFI_UNKNOWN: u64 = 1;
const PLATFORM_BLUE_WEB: u64 = 32;
const RELEASE_CHANNEL_DEBUG: u64 = 3;

/// Why the client is connecting. Values are the proto enum numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectReason {
    Push = 0,
    UserActivated = 1,
    Scheduled = 2,
    ErrorReconnect = 3,
    NetworkSwitch = 4,
    PingReconnect = 5,
}

/// The nested `UserAgent` message. Defaults mirror the web client that the
/// notes describe: platform `BLUE_WEB`, release channel `DEBUG`, app version
/// 301.0.2, device `Chrome`, manufacturer `Linux`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAgent {
    pub app_version: (u32, u32, u32),
    pub mcc: String,
    pub mnc: String,
    pub os_version: String,
    pub manufacturer: String,
    pub device: String,
    pub os_build_number: String,
    pub locale_language: String,
    pub locale_country: String,
}

impl Default for UserAgent {
    fn default() -> Self {
        Self {
            app_version: (301, 0, 2),
            mcc: "000".to_owned(),
            mnc: "000".to_owned(),
            os_version: String::new(),
            manufacturer: "Linux".to_owned(),
            device: "Chrome".to_owned(),
            os_build_number: String::new(),
            locale_language: "en".to_owned(),
            locale_country: "en".to_owned(),
        }
    }
}

impl UserAgent {
    fn encode(&self) -> Writer {
        let mut version = Writer::new();
        let (primary, secondary, tertiary) = self.app_version;
        version
            .varint(1, u64::from(primary))
            .varint(2, u64::from(secondary))
            .varint(3, u64::from(tertiary));
        let mut agent = Writer::new();
        agent
            .varint(1, PLATFORM_BLUE_WEB)
            .message(2, &version)
            .string(3, &self.mcc)
            .string(4, &self.mnc)
            .string(5, &self.os_version)
            .string(6, &self.manufacturer)
            .string(7, &self.device)
            .string(8, &self.os_build_number)
            .varint(10, RELEASE_CHANNEL_DEBUG)
            .string(11, &self.locale_language)
            .string(12, &self.locale_country);
        agent
    }
}

#[derive(Clone)]
pub struct ClientPayload {
    /// Messenger account id (the fbid).
    pub user_id: u64,
    /// The E2EE device id returned by registration.
    pub device_id: u32,
    /// The opaque CAT token (`encrypted_serialized_cat`), as bytes.
    pub cat: Zeroizing<Vec<u8>>,
    /// The browser user-agent string, sent as `fbUserAgent`.
    pub fb_user_agent: String,
    pub connect_reason: ConnectReason,
    pub user_agent: UserAgent,
}

impl ClientPayload {
    pub fn new(
        user_id: u64,
        device_id: u32,
        cat: impl Into<Vec<u8>>,
        fb_user_agent: impl Into<String>,
    ) -> Self {
        Self {
            user_id,
            device_id,
            cat: Zeroizing::new(cat.into()),
            fb_user_agent: fb_user_agent.into(),
            connect_reason: ConnectReason::UserActivated,
            user_agent: UserAgent::default(),
        }
    }

    pub fn with_connect_reason(mut self, reason: ConnectReason) -> Self {
        self.connect_reason = reason;
        self
    }

    /// Serializes the payload, fields in ascending number order.
    pub fn encode(&self) -> Vec<u8> {
        let mut payload = Writer::new();
        payload
            .varint(1, self.user_id)
            .boolean(3, false)
            .message(5, &self.user_agent.encode())
            .varint(12, CONNECT_TYPE_WIFI_UNKNOWN)
            .varint(13, self.connect_reason as u64)
            .varint(18, u64::from(self.device_id))
            .varint(20, PRODUCT_MESSENGER)
            .bytes(21, &self.cat)
            .bytes(22, self.fb_user_agent.as_bytes())
            .boolean(33, true);
        payload.finish()
    }
}

impl fmt::Debug for ClientPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientPayload")
            .field("user_id", &self.user_id)
            .field("device_id", &self.device_id)
            .field("cat", &format_args!("<redacted {} bytes>", self.cat.len()))
            .field(
                "fb_user_agent",
                &format_args!("<{} bytes>", self.fb_user_agent.len()),
            )
            .field("connect_reason", &self.connect_reason)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Fields, WireValue};

    #[test]
    fn encodes_the_expected_bytes() {
        let payload = ClientPayload {
            user_agent: UserAgent {
                mcc: "0".into(),
                mnc: "1".into(),
                locale_language: "e".into(),
                locale_country: "f".into(),
                ..UserAgent::default()
            },
            ..ClientPayload::new(100, 7, b"cat".to_vec(), "UA")
        };
        let mut expected = vec![0x08, 100, 0x18, 0x00];
        // userAgent: platform 32, version 301.0.2, mcc, mnc, osVersion "",
        // manufacturer, device, osBuildNumber "", releaseChannel 3, locales.
        let mut ua = vec![0x08, 32, 0x12, 7, 0x08, 0xAD, 0x02, 0x10, 0, 0x18, 2];
        ua.extend([0x1A, 1, b'0', 0x22, 1, b'1', 0x2A, 0]);
        ua.extend([0x32, 5]);
        ua.extend(b"Linux");
        ua.extend([0x3A, 6]);
        ua.extend(b"Chrome");
        ua.extend([0x42, 0, 0x50, 3, 0x5A, 1, b'e', 0x62, 1, b'f']);
        expected.extend([0x2A, ua.len() as u8]);
        expected.extend(ua);
        // connectType 1, connectReason 1, device 7, product 1.
        expected.extend([0x60, 1, 0x68, 1, 0x90, 0x01, 7, 0xA0, 0x01, 1]);
        // fbCat (21 -> tag 0xAA 0x01), fbUserAgent (22 -> 0xB2 0x01), pull (33 -> 0x88 0x02).
        expected.extend([
            0xAA, 0x01, 3, b'c', b'a', b't', 0xB2, 0x01, 2, b'U', b'A', 0x88, 0x02, 1,
        ]);
        assert_eq!(payload.encode(), expected);
    }

    #[test]
    fn decodes_back_to_the_inputs_and_fields_ascend() {
        let payload = ClientPayload::new(
            100_012_345_678_901,
            4_000_000_000,
            vec![0xEE; 300],
            "Mozilla/5.0",
        )
        .with_connect_reason(ConnectReason::ErrorReconnect);
        let bytes = payload.encode();
        let fields: Vec<_> = Fields::new(&bytes).collect::<Result<_, _>>().unwrap();
        let numbers: Vec<u32> = fields.iter().map(|(n, _)| *n).collect();
        assert!(numbers.windows(2).all(|w| w[0] < w[1]), "{numbers:?}");
        let get = |n: u32| {
            fields
                .iter()
                .find(|(f, _)| *f == n)
                .map(|(_, v)| *v)
                .unwrap()
        };
        assert_eq!(get(1), WireValue::Varint(100_012_345_678_901));
        assert_eq!(get(3), WireValue::Varint(0));
        assert_eq!(get(13), WireValue::Varint(3));
        assert_eq!(get(18), WireValue::Varint(4_000_000_000));
        assert_eq!(get(20), WireValue::Varint(1));
        assert_eq!(get(21).bytes().unwrap(), &[0xEE; 300][..]);
        assert_eq!(get(22).bytes().unwrap(), b"Mozilla/5.0");
        assert_eq!(get(33), WireValue::Varint(1));
    }

    #[test]
    fn debug_redacts_the_token() {
        let payload = ClientPayload::new(
            1,
            2,
            b"super-secret-cat-token".to_vec(),
            "Mozilla/5.0 (X11)",
        );
        let text = format!("{payload:?}");
        assert!(!text.contains("super-secret"));
        assert!(!text.contains("Mozilla"));
        assert!(text.contains("redacted 22 bytes"));
        let text = format!("{:?}", payload.clone());
        assert!(!text.contains("secret"));
    }
}
