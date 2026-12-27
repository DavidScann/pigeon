//! The rows of an open chat: who wrote in one go, and which photos are one picture.

use crate::{data::{Kind, Message}, read::Read, when};
use serde_json::{Value, json};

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
    matches!(message.kind, Kind::Image | Kind::Video) && message.body.is_empty() && message.reply.is_none() && !message.unsent && !message.event && message.reactions.is_none()
}

/// Photos saved before their set was kept say nothing of it. Messenger stamps those of one set all but alike.
const ALIKE_MS: i64 = 100;

/// Whether both were sent together, so that Messenger shows them together too.
fn together(one: &Message, next: &Message) -> bool {
    tiled(one) && tiled(next) && one.sender == next.sender && match (&one.set, &next.set) { (None, None) => (next.at - one.at).abs() < ALIKE_MS, (Some(one), Some(next)) => one.0 == next.0, _ => false }
}

/// Makes the photos and videos among these files, as they are handed to the core, one set of this name. Where that
/// is `alone`, the first stays out: in an encrypted chat it carries the answer.
pub fn join(files: &mut [Value], id: &str, alone: bool) {
    let seen: Vec<usize> = (usize::from(alone)..files.len()).filter(|at| { let mime = files[*at].text("mime"); mime == "video/mp4" || matches!(mime, "image/jpeg" | "image/png" | "image/webp") }).collect();
    if seen.len() < 2 { return; }
    for (index, at) in seen.iter().enumerate() { files[*at]["set"] = json!({ "id": id, "size": seen.len(), "index": index }); }
}

/// The rows of a chat, oldest first, from its messages, newest first.
pub fn lines(rows: &[Message], group: bool, now: i64) -> Vec<Line> {
    let old: Vec<&Message> = rows.iter().rev().collect();
    let mut out: Vec<Line> = Vec::new();
    let mut at = 0;
    while at < old.len() {
        let mut end = at + 1;
        while end < old.len() && together(old[end - 1], old[end]) { end += 1; }
        let run = &old[at..end];
        let message = run[run.len() - 1].clone();
        let time = out.last().is_none_or(|before| run[0].at - before.message.at > HOUR || !when::same_day(run[0].at, before.message.at)).then(|| when::divider(run[0].at, now));
        let mut photos: Vec<Message> = if run.len() > 1 { run.iter().map(|one| (*one).clone()).collect() } else { Vec::new() };
        photos.sort_by_key(|photo| photo.set.as_ref().map(|set| set.1));
        let mut line = Line { photos, message, time, first: true, last: true, status: None, seen: false };
        if let Some(before) = out.last_mut() && line.time.is_none() && before.message.sender == line.message.sender && !before.message.event && !line.message.event
            && run[0].at - before.message.at < 600_000 {
            (line.first, before.last) = (false, false);
        }
        out.push(line);
        at = end;
    }
    if !group && let Some(line) = out.iter_mut().rev().find(|line| line.message.own && !line.message.event && line.message.seen) { line.seen = true; }
    if let Some(line) = out.last_mut() && line.message.own && !line.message.event && !line.seen && line.message.readers.is_empty() {
        line.status = Some(if line.message.delivered { "Delivered" } else { "Sent" });
    }
    out
}

/// How far one photo is that goes with others as one message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part { Moving, Held, Failed }

/// The sets, by name, that have ended their uploads and wait to be settled, and whether all of them can go.
pub fn settled<'a>(parts: impl IntoIterator<Item = (&'a str, Part)>) -> Vec<(&'a str, bool)> {
    let mut sets: Vec<(&str, Vec<Part>)> = Vec::new();
    for (set, part) in parts {
        match sets.iter_mut().find(|one| one.0 == set) { Some(one) => one.1.push(part), None => sets.push((set, vec![part])) }
    }
    sets.into_iter().filter(|(_, parts)| parts.contains(&Part::Held) && !parts.contains(&Part::Moving)).map(|(set, parts)| (set, !parts.contains(&Part::Failed))).collect()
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

    #[test]
    fn photos_picked_together_say_so() {
        let file = |mime: &str| json!({ "mime": mime });
        let sets = |answers, mimes: &[&str]| { let mut files: Vec<_> = mimes.iter().map(|mime| file(mime)).collect(); join(&mut files, "S", answers); files.iter().map(|file| file["set"]["index"].as_i64()).collect::<Vec<_>>() };
        assert_eq!(sets(false, &["image/jpeg", "application/pdf", "video/mp4"]), [Some(0), None, Some(1)]);
        assert_eq!(sets(true, &["image/jpeg", "image/png"]), [None, None]);
        assert_eq!(sets(true, &["image/jpeg", "image/png", "image/webp"]), [None, Some(0), Some(1)]);
        assert_eq!(sets(false, &["image/png"]), [None]);
    }

    #[test]
    fn a_set_goes_once_all_of_it_is_uploaded() {
        use Part::{Failed, Held, Moving};
        assert_eq!(settled([("a", Held), ("b", Held), ("a", Held), ("b", Moving), ("c", Failed), ("c", Held), ("d", Failed)]), [("a", true), ("c", false)]);
        assert!(settled([]).is_empty());
    }
}
