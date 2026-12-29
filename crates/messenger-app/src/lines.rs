//! The rows of an open chat: who wrote in one go, and which photos are one picture.

use crate::{data::{Kind, Message}, photos::{Photo, together}, when};

/// A message, or photos sent together.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub message: Message,
    /// In the order they were picked; empty for a single message.
    pub photos: Vec<Message>,
    pub time: Option<String>,
    /// Whether it starts or ends what one person wrote in one go.
    pub first: bool,
    pub last: bool,
    /// Under the newest of the account's own.
    pub status: Option<&'static str>,
    /// The other person of the chat read up to here.
    pub seen: bool,
}

impl Line {
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        let single = self.photos.is_empty().then_some(self.message.id.as_str());
        single.into_iter().chain(self.photos.iter().map(|photo| photo.id.as_str()))
    }
}

const HOUR: i64 = 3_600_000;
fn tiled(message: &Message) -> bool {
    matches!(message.kind, Kind::Image | Kind::Video) && message.body.is_empty() && message.reply.is_none() && !message.unsent && !message.event && message.card.is_none() && message.reactions.is_none()
}

/// The rows of a chat, oldest first, from its messages, newest first.
pub fn lines(rows: &[Message], group: bool, now: i64) -> Vec<Line> {
    let old: Vec<&Message> = rows.iter().rev().collect();
    let mut out: Vec<Line> = Vec::new();
    let shots: Vec<Photo> = old.iter().map(|message| Photo {
        sender: &message.sender, set: message.set.as_ref().map(|set| (set.0.as_str(), set.1)), at: message.at, may: tiled(message), starts: false,
    }).collect();
    for (from, order) in together(&shots) {
        let run = &old[from..from + order.len()];
        let message = run[run.len() - 1].clone();
        let time = out.last().is_none_or(|before| run[0].at - before.message.at > HOUR || !when::same_day(run[0].at, before.message.at)).then(|| when::divider(run[0].at, now));
        let photos: Vec<Message> = if run.len() > 1 { order.iter().map(|at| old[*at].clone()).collect() } else { Vec::new() };
        let mut line = Line { photos, message, time, first: true, last: true, status: None, seen: false };
        if let Some(before) = out.last_mut() && line.time.is_none() && before.message.sender == line.message.sender && !before.message.event && !line.message.event
            && run[0].at - before.message.at < 600_000 {
            (line.first, before.last) = (false, false);
        }
        out.push(line);
    }
    if !group && let Some(line) = out.iter_mut().rev().find(|line| !line.message.event && (line.message.own && line.message.seen || !line.message.readers.is_empty())) { line.seen = true; }
    if let Some(line) = out.last_mut() && line.message.own && !line.message.event && !line.seen && line.message.readers.is_empty() {
        line.status = Some(if line.message.delivered { "Delivered" } else { "Sent" });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, sender: &str, at: i64) -> Message {
        Message { id: id.into(), sender: sender.into(), own: sender == "1", at: 1_800_000_000_000 + at * 1_000, body: "x".into(), ..Message::default() }
    }

    #[test]
    fn what_one_person_wrote_in_one_go_stands_together() {
        let rows = [message("d", "2", 8_000), message("c", "2", 60), message("b", "2", 30), message("a", "1", 0)];
        let lines = lines(&rows, false, 1_800_000_000_000);
        assert_eq!(lines.iter().map(|line| (line.first, line.last, line.time.is_some())).collect::<Vec<_>>(), [(true, true, true), (true, false, false), (false, true, false), (true, true, true)]);
    }

    #[test]
    fn the_other_person_is_shown_at_the_newest_message_they_read_or_wrote() {
        let mut rows = [message("answer", "2", 60), message("mine", "1", 0)];
        (rows[1].seen, rows[1].delivered) = (true, true);
        rows[0].readers = vec![("2".into(), "Bo".into())];
        assert_eq!(lines(&rows, false, 1_800_000_000_000).iter().map(|line| line.seen).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn photos_sent_together_are_one_row() {
        let photo = |id, sender, at| Message { kind: Kind::Image, body: String::new(), ..message(id, sender, at) };
        let of = |set: &str, index, photo| Message { set: Some((set.to_owned(), index)), ..photo };
        let lines = |rows: &[Message]| lines(rows, false, 0);
        // One soon after the other is a photo of its own, as in Messenger.
        assert_eq!(lines(&[photo("b", "1", 10), photo("a", "1", 9)]).len(), 2);
        assert_eq!(lines(&[of("T", 0, photo("b", "1", 9)), of("S", 0, photo("a", "1", 9))]).len(), 2);
        assert_eq!(lines(&[photo("b", "1", 9), photo("a", "1", 9)]).len(), 1, "from before sets were kept");
        let lines = lines(&[of("S", 0, photo("b", "1", 10)), of("S", 1, photo("c", "1", 10)), photo("a", "2", 0)]);
        assert_eq!(lines.iter().map(|line| line.ids().map(str::to_owned).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec!["a"], vec!["b", "c"]]);
        assert_eq!(lines[1].status, Some("Sent"));
    }
}
