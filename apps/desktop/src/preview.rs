//! The card of a link that is written in an encrypted chat. No server can read such a text, so this computer opens the page,
//! as any visitor would and with nothing of the account.

use crate::{engine::Read, files, look::faded, parts::round, room::Room, scale::px};
use gpui::{Context, Div, FontWeight, Hsla, ObjectFit, div, prelude::*};
use messenger_app::data::links;
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::Duration};

/// How long a link must stand still. A pasted one is whole at once; a typed one grows.
const PAUSE: Duration = Duration::from_millis(500);
/// The longest side of the picture sent along.
const EDGE: u32 = 640;

/// What a page says of itself, and what goes along with the message.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// The link as it stands in the text.
    matched: String,
    url: String,
    host: String,
    title: String,
    description: String,
    /// A small copy of its picture, with its size.
    pub picture: Option<(PathBuf, u32, u32)>,
}

impl Preview {
    /// As the core takes it.
    pub fn told(&self) -> Value {
        let (file, width, height) = self.picture.clone().map_or((None, 0, 0), |(file, width, height)| (Some(file), width, height));
        json!({ "matched": self.matched, "url": self.url, "title": self.title, "description": self.description, "picture": file, "width": width, "height": height })
    }
}

/// The link in the message box.
#[derive(Default)]
pub struct Linking {
    link: Option<String>,
    /// The one whose card was taken off.
    left: Option<String>,
    shown: Option<Preview>,
}

/// The first link of a text, as it stands there.
fn first(text: &str) -> Option<&str> { links(text).into_iter().next().map(|at| &text[at]) }

impl Linking {
    /// Takes note of the text in the box. Gives the link to look at, if that is another one now.
    fn text(&mut self, text: &str) -> Option<String> {
        let next = first(text);
        if next.is_none() { self.left = None; }
        if next == self.link.as_deref() { return None; }
        self.link = next.map(str::to_owned);
        self.drop_shown();
        self.link.clone().filter(|link| self.left.as_ref() != Some(link))
    }

    fn wants(&self, link: &str) -> bool { self.link.as_deref() == Some(link) && self.left.as_deref() != Some(link) }

    /// The card that goes with this text. The box is empty after it.
    pub fn take(&mut self, text: &str) -> Option<Preview> {
        if first(text) != self.shown.as_ref().map(|shown| shown.matched.as_str()) { self.drop_shown(); }
        (self.link, self.left) = (None, None);
        self.shown.take()
    }

    /// Its picture is a copy that nobody else needs.
    fn drop_shown(&mut self) {
        if let Some((file, ..)) = self.shown.take().and_then(|shown| shown.picture) { let _ = std::fs::remove_file(file); }
    }
}

impl Drop for Linking {
    fn drop(&mut self) { self.drop_shown(); }
}

/// A small JPEG of a page's picture.
fn small(file: &Path, outbox: &Path) -> Option<(PathBuf, u32, u32)> {
    let made = files::smaller(file, outbox, EDGE)?;
    let still = files::whole(&made)?;
    Some((made, still.width, still.height))
}

impl Room {
    /// Looks at the link in the box, once it stands still. Only for an encrypted chat: in an ordinary one Facebook makes the card.
    pub fn look_at_link(&mut self, cx: &mut Context<Self>) {
        if !self.sealed() || !self.can_send() || self.is_editing() { return; }
        let text = self.field.read(cx).text().to_owned();
        let Some(link) = self.linking.text(&text) else { return };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let asked = this.update(cx, |room, cx| room.linking.wants(&link).then(|| { let link = link.clone(); room.core.read(cx).ask(cx, move |place| place.chat("", json!({ "link_card": { "link": link } })).ok()) }));
            let Ok(Some(asked)) = asked else { return };
            let Some(page) = asked.await else { return };
            let words = |name: &str| page.text(name).to_owned();
            let card = Preview { matched: link.clone(), url: words("url"), host: words("host"), title: words("title"), description: words("description"), picture: None };
            let picture = words("picture");
            let asked = this.update(cx, |room, cx| {
                if !room.linking.wants(&link) { return None; }
                room.linking.shown = Some(card);
                cx.notify();
                if picture.is_empty() { return None; }
                let outbox = room.core.read(cx).outbox();
                Some(room.core.read(cx).ask(cx, move |place| {
                    let whole = outbox.join(format!("{:016x}.page", rand::random::<u64>()));
                    let made = place.chat("", json!({ "link_picture": { "url": picture, "to": whole } })).ok().and_then(|_| small(&whole, &outbox));
                    let _ = std::fs::remove_file(&whole);
                    made
                }))
            });
            let Ok(Some(asked)) = asked else { return };
            let Some(made) = asked.await else { return };
            let file = made.0.clone();
            let taken = this.update(cx, |room, cx| {
                let Some(shown) = room.linking.shown.as_mut().filter(|shown| shown.matched == link) else { return false };
                shown.picture = Some(made);
                cx.notify();
                true
            });
            if !taken.unwrap_or(false) { let _ = std::fs::remove_file(file); }
        }).detach();
    }

    /// The card above the message box, with a key that leaves it off the message.
    pub fn preview(&self, ink: Hsla, cx: &mut Context<Self>) -> Option<Div> {
        let shown = self.linking.shown.as_ref().filter(|_| !self.is_editing())?;
        let quiet = faded(ink, 0.75);
        let line = |words: &str| div().truncate().text_color(quiet).child(words.to_owned());
        Some(div().px(px(16.)).pt(px(10.)).flex().items_center().gap(px(12.))
            .children(shown.picture.as_ref().map(|(file, ..)| crate::sharp::filling(file.clone(), px(56.), px(56.)).size(px(56.)).flex_none().rounded(px(8.)).object_fit(ObjectFit::Cover)))
            .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(18.))
                .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(shown.title.clone()))
                .when(!shown.description.is_empty(), |this| this.child(line(&shown.description)))
                .when(shown.host != shown.title, |this| this.child(line(&shown.host))))
            .child(round("no-preview", "x", 28., ink, None, "Remove preview").on_click(cx.listener(|room, _, _, cx| {
                room.linking.left = room.linking.link.clone();
                room.linking.drop_shown();
                cx.notify();
            }))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(link: &str) -> Preview {
        Preview { matched: link.into(), url: link.into(), host: "example.org".into(), title: "A page".into(), description: String::new(), picture: None }
    }

    #[test]
    fn a_link_is_looked_at_once() {
        let mut linking = Linking::default();
        assert_eq!(linking.text("no link"), None);
        assert_eq!(linking.text("see https://example.org/a."), Some("https://example.org/a".into()));
        assert_eq!(linking.text("see https://example.org/a, and more"), None);
        linking.shown = Some(card("https://example.org/a"));
        assert_eq!(linking.text("see https://example.org/ab"), Some("https://example.org/ab".into()));
        assert!(linking.shown.is_none() && !linking.wants("https://example.org/a") && linking.wants("https://example.org/ab"));
        assert_eq!(linking.text(""), None);
        assert!(!linking.wants("https://example.org/ab"));
    }

    #[test]
    fn a_card_taken_off_stays_off_until_the_link_is_gone() {
        let mut linking = Linking::default();
        linking.text("https://example.org/a");
        linking.left = linking.link.clone();
        assert!(!linking.wants("https://example.org/a"));
        linking.text("https://example.org/ab");
        assert_eq!(linking.text("https://example.org/a"), None);
        linking.text("");
        assert!(linking.text("https://example.org/a").is_some());
    }

    #[test]
    fn a_card_goes_only_with_its_own_link() {
        let mut linking = Linking::default();
        linking.text("https://example.org/a");
        linking.shown = Some(card("https://example.org/a"));
        assert!(linking.take("look: https://example.org/a").is_some() && linking.link.is_none());
        linking.shown = Some(card("https://example.org/a"));
        assert!(linking.take("https://example.org/b").is_none());
        assert_eq!(card("https://example.org/a").told()["picture"], Value::Null);
    }
}
