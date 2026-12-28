//! The icons, inside the program. The plain lines are Lucide's (ISC licence, see
//! THIRD-PARTY-NOTICES.txt); the filled ones are drawn here, some on Lucide's outlines.

use gpui::{AssetSource, Pixels, SharedString, Styled, Svg, svg};
use std::borrow::Cow;

pub struct Icons;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ALL: &[(&str, &[u8])] = &[$((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*];
    };
}

icons![
    "archive", "archived", "arrow-down", "ban", "bell", "bell-off", "chart-column", "chats",
    "check", "chevron-down", "chevron-left", "chevron-right", "chevron-up", "circle-user-round", "copy", "download", "ellipsis", "external-link",
    "file", "gif", "hang-up", "image", "info", "link", "lock", "log-out", "mail",
    "map-pin", "message-circle", "mic", "mic-off", "palette", "panel-left", "pause", "pencil", "phone", "phone-line", "phone-missed", "pin",
    "minus", "music", "play", "plus", "plus-circle", "refresh", "reply", "requests", "search", "send", "settings", "smile",
    "square-pen", "sticker", "trash", "triangle-alert", "user-plus", "user-round-x", "users", "video", "video-line", "volume", "volume-off", "x",
];

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ALL.iter().find(|icon| icon.0 == path).map(|icon| Cow::Borrowed(icon.1)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ALL.iter().filter(|icon| icon.0.starts_with(path)).map(|icon| icon.0.into()).collect())
    }
}

pub fn icon(name: &'static str, size: Pixels, color: impl Into<gpui::Hsla>) -> Svg {
    debug_assert!(ALL.iter().any(|icon| icon.0[6..].strip_suffix(".svg") == Some(name)), "no icon {name}");
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(size).flex_none().text_color(color)
}
