//! Photos and videos that were sent together: one row of the chat, as in Messenger, and one thing to send.

use crate::read::Read;
use serde_json::{Value, json};

/// What a message says of being one of several photos.
#[derive(Clone, Copy, Debug)]
pub struct Photo<'a> {
    pub sender: &'a str,
    /// The name of its set and its place in it.
    pub set: Option<(&'a str, i64)>,
    pub at: i64,
    /// It is a photo or a video with nothing else to say.
    pub may: bool,
    /// It starts a row of its own, so that what stands over it is never inside one.
    pub starts: bool,
}

/// Messages saved before their set was kept say nothing of it. Their sender stamped them all but at once, which two
/// sent one after the other never are.
const ALIKE_MS: i64 = 100;

fn joins(one: &Photo, next: &Photo) -> bool {
    one.sender == next.sender && match (one.set, next.set) {
        (None, None) => (next.at - one.at).abs() < ALIKE_MS,
        (Some(one), Some(next)) => one.0 == next.0,
        _ => false,
    }
}

/// The rows of these messages, the oldest first: where each starts, and its messages in the order they were picked.
pub fn together(messages: &[Photo]) -> Vec<(usize, Vec<usize>)> {
    let mut rows = Vec::new();
    let mut from = 0;
    while from < messages.len() {
        let mut end = from + 1;
        while end < messages.len() && messages[end - 1].may && messages[end].may && !messages[end].starts && joins(&messages[end - 1], &messages[end]) { end += 1; }
        let mut row: Vec<usize> = (from..end).collect();
        // They are stamped alike, so the time does not order them.
        row.sort_by_key(|at| messages[*at].set.map(|set| set.1));
        rows.push((from, row));
        from = end;
    }
    rows
}

/// Makes the photos and videos among these files, as they are handed to the core, one set of this name. Where that
/// is `alone`, the first stays out: in an encrypted chat it carries the answer. So does a GIF, also one that is a film.
pub fn join(files: &mut [Value], id: &str, alone: bool) {
    let seen: Vec<usize> = (usize::from(alone)..files.len()).filter(|at| { let mime = files[*at].text("mime"); mime == "video/mp4" && !files[*at].flag("gif") || matches!(mime, "image/jpeg" | "image/png" | "image/webp") }).collect();
    if seen.len() < 2 { return; }
    for (index, at) in seen.iter().enumerate() { files[*at]["set"] = json!({ "id": id, "size": seen.len(), "index": index }); }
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

    #[test]
    fn a_row_is_what_was_sent_together() {
        let photo = |sender, set, at| Photo { sender, set, at, may: true, starts: false };
        let rows = |messages: &[Photo]| together(messages);
        let set = [photo("1", Some(("S", 2)), 9), photo("1", Some(("S", 0)), 9), photo("1", Some(("S", 1)), 9)];
        assert_eq!(rows(&set), [(0, vec![1, 2, 0])]);
        let mut parted = set;
        parted[1].starts = true;
        assert_eq!(rows(&parted), [(0, vec![0]), (1, vec![1, 2])], "what is new starts a row");
        parted[1] = Photo { may: false, starts: false, ..set[1] };
        assert_eq!(rows(&parted).len(), 3, "words part them");
        assert_eq!(rows(&[photo("1", None, 0), photo("1", None, 99), photo("1", None, 199), photo("2", None, 199)]), [(0, vec![0, 1]), (2, vec![2]), (3, vec![3])]);
        assert_eq!(rows(&[photo("1", Some(("S", 0)), 9), photo("1", None, 9)]).len(), 2);
        assert!(rows(&[]).is_empty());
    }

    #[test]
    fn photos_picked_together_say_so() {
        let file = |mime: &str| json!({ "mime": mime });
        let sets = |answers, mimes: &[&str]| { let mut files: Vec<_> = mimes.iter().map(|mime| file(mime)).collect(); join(&mut files, "S", answers); files.iter().map(|file| file["set"]["index"].as_i64()).collect::<Vec<_>>() };
        assert_eq!(sets(false, &["image/jpeg", "application/pdf", "video/mp4"]), [Some(0), None, Some(1)]);
        assert_eq!(sets(true, &["image/jpeg", "image/png"]), [None, None]);
        assert_eq!(sets(true, &["image/jpeg", "image/png", "image/webp"]), [None, Some(0), Some(1)]);
        assert_eq!(sets(false, &["image/png"]), [None]);
        let mut files = [file("image/png"), json!({ "mime": "video/mp4", "gif": true }), file("image/png")];
        join(&mut files, "S", false);
        assert_eq!(files.map(|file| file["set"]["index"].as_i64()), [Some(0), None, Some(1)]);
    }

    #[test]
    fn a_set_goes_once_all_of_it_is_uploaded() {
        use Part::{Failed, Held, Moving};
        assert_eq!(settled([("a", Held), ("b", Held), ("a", Held), ("b", Moving), ("c", Failed), ("c", Held), ("d", Failed)]), [("a", true), ("c", false)]);
        assert!(settled([]).is_empty());
    }
}
