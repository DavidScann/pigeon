//! The row of people above the chats, with their notes and stories.
//!
//! Facebook's own page asks for the same: its contacts column holds Messenger's inbox tray (who
//! has something up, and the number of their "bucket"), and its story viewer loads a few buckets at
//! once. Read live on 2026-12-26: a note is a story card with a notes sticker on it, in the same
//! bucket as the person's stories. At most five buckets were accepted in one request, eight were not.
//!
//! Loading a bucket marks nothing as seen. [`seen`] does, and is a request of its own.
//! The server rotates document IDs. This module builds the requests and reads the answers.

use serde_json::{Map, Value, json};

use super::catalog::{Query, data};

pub const TRAY_DOC_ID: &str = "28451034771148738";
pub const BUCKETS_DOC_ID: &str = "30162604263427231";
pub const SEEN_DOC_ID: &str = "24835622692771197";
/// People asked for in the tray.
const TRAY_PEOPLE: u32 = 200;
/// Most buckets in one request.
pub const MAX_BUCKETS: usize = 5;
/// Most cards kept of one person.
const MAX_CARDS: usize = 100;
const MAX_TEXT_CHARS: usize = 1_000;

/// Someone in the tray, in the server's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub picture: String,
    pub bucket: String,
    /// Whether they have a note or a story up.
    pub up: bool,
    /// Whether the next one to show has been seen.
    pub seen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Card {
    /// `song` is a title and an artist.
    Note { text: String, song: Option<(String, String)> },
    Photo { address: String },
    Video { address: String, still: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Story {
    pub id: String,
    /// Seconds.
    pub at: i64,
    pub seen: bool,
    pub card: Card,
}

pub fn tray() -> Query {
    Query::new(TRAY_DOC_ID, "CometHomeContactsContainerQuery", json!({"numContactsToFetch": TRAY_PEOPLE, "scale": 2}))
}

/// `None` for no buckets, more than [`MAX_BUCKETS`], or one that is not a number.
pub fn buckets(ids: &[String]) -> Option<Query> {
    if ids.is_empty() || ids.len() > MAX_BUCKETS || !ids.iter().all(|id| number(id)) {
        return None;
    }
    let mut variables = json!({
        "blur": 10, "bucketIDs": ids, "feedbackSource": 65, "feedLocation": "COMET_MEDIA_VIEWER",
        "focusCommentID": null, "isFbNotesIncluded": true, "isStoriesArchive": false, "scale": 1,
        "shouldDeferLoad": false, "shouldEnableArmadilloStoryReply": true, "shouldEnableLiveInStories": true,
    });
    // The page's own switches, with the values it gave them.
    let switches: &[(&str, Value)] = &[
        ("StoriesShareAsPostEnabled", true.into()),
        ("StoriesCometLWRShouldSkipViewerReactionData", false.into()),
        ("StoriesShouldIncludeFbNotes", true.into()),
        ("StoriesProfessionalCard3DEnabled", true.into()),
        ("StoriesThreeDotsMenuEntryPoint_enable_entrypoint_qe", true.into()),
        ("CometStatusEnabled", false.into()),
        ("StoriesShouldEnablePhotosensitiveContentWarning", true.into()),
        ("ShouldEnableBakedInTextStories", false.into()),
        ("StoriesUAFStoryPrivacyRuleConsumption", false.into()),
        ("StoriesEnableLinkStickers", true.into()),
        ("StoriesMultiOptionPollSticker_enable_multi_option_poll_qe", true.into()),
        ("StoriesCountdownSticker_enable_countdown_interactivity_qe", true.into()),
        ("StoriesSliderPollSticker_enable_slider_poll_qe", true.into()),
        ("StoriesThreeDotsMenuRelay3D_enable_relay3d_qe", true.into()),
        ("CometAudioLanguageUtils_comet_translations_revamp_preferred_languages_gk", true.into()),
        ("StoriesViewerSheetIncludeInstagramViewers", true.into()),
        ("CometUFICommentAutoTranslationType", "AUTO_TRANSLATE".into()),
        ("IsWorkUser", false.into()),
        ("CometUFICommentAvatarStickerAnimatedImage", false.into()),
        ("CometUFICommentActionLinksRewriteEnabled", true.into()),
        ("CometUFICommentActionLinkStableIDs", false.into()),
        ("ShowWorkplaceAgentAttribution", false.into()),
    ];
    let fields: &mut Map<String, Value> = variables.as_object_mut()?;
    for (name, value) in switches {
        fields.insert(format!("__relay_internal__pv__{name}relayprovider"), value.clone());
    }
    Some(Query::new(BUCKETS_DOC_ID, "StoriesViewerBucketPrefetcherMultiBucketsQuery", variables))
}

/// Tells the server, and so the person, that this one was opened.
pub fn seen(bucket: &str, story: &str) -> Option<Query> {
    (number(bucket) && story_id(story)).then(|| {
        Query::new(SEEN_DOC_ID, "storiesUpdateSeenStateMutation",
            json!({"input": {"bucket_id": bucket, "story_id": story}, "scale": 1}))
    })
}

/// `None` when the answer is not a tray; one without people is an empty list.
pub fn parse_tray(body: &[u8]) -> Option<Vec<Person>> {
    let data = data(body)?;
    let people = data.0.pointer("/viewer/actor/contacts_home_renderer/viewer/messenger_inbox_tray_contacts")?.as_array()?;
    Some(people.iter().filter_map(|one| person(one.get("contact")?)).collect())
}

fn person(contact: &Value) -> Option<Person> {
    let bucket = contact.pointer("/story_bucket/nodes/0")?;
    let first = bucket.get("first_story_to_show").filter(|first| first.is_object());
    Some(Person {
        id: id_of(contact)?,
        name: line(contact.get("name")?.as_str()?)?,
        picture: contact.pointer("/profile_picture/uri").and_then(Value::as_str).unwrap_or_default().to_owned(),
        bucket: id_of(bucket)?,
        up: first.is_some(),
        seen: first.is_some_and(|first| seen_state(first)),
    })
}

/// Each bucket in the answer with its cards, oldest first as the server lists them. `None` when the
/// answer holds no list of buckets. A card of an unknown kind is left out.
pub fn parse_buckets(body: &[u8]) -> Option<Vec<(String, Vec<Story>)>> {
    let data = data(body)?;
    let nodes = data.0.get("nodes")?.as_array()?;
    Some(nodes.iter().filter_map(|bucket| {
        let edges = bucket.pointer("/unified_stories_with_notes/edges")?.as_array()?;
        Some((id_of(bucket)?, edges.iter().filter_map(|edge| story(edge.get("node")?, bucket)).take(MAX_CARDS).collect()))
    }).collect())
}

fn story(node: &Value, bucket: &Value) -> Option<Story> {
    let id = node.get("id")?.as_str().filter(|id| story_id(id))?.to_owned();
    // The seen state stands in a second list of the same bucket.
    let seen = bucket.pointer("/logger_stories_with_notes/edges").and_then(Value::as_array).is_some_and(|edges| {
        edges.iter().filter_map(|edge| edge.get("node"))
            .any(|other| other.get("id").and_then(Value::as_str) == Some(&id) && seen_state(other))
    });
    let note = node.get("story_overlays").and_then(Value::as_array)
        .and_then(|overlays| overlays.iter().find_map(|overlay| overlay.get("msgr_user_rich_status").filter(|n| n.is_object())));
    let card = match note {
        Some(note) => words(note)?,
        None => node.get("attachments")?.as_array()?.iter().find_map(|one| picture(one.get("media")?))?,
    };
    Some(Story { id, at: node.get("creation_time").and_then(Value::as_i64).unwrap_or(0), seen, card })
}

fn words(note: &Value) -> Option<Card> {
    let song = note.pointer("/music_metadata/license_music/0").and_then(|song| {
        let part = |name: &str| song.get(name)?.get("text")?.as_str().and_then(line);
        Some((part("title")?, part("display_artist").unwrap_or_default()))
    });
    // A note of music alone repeats the song in its text.
    let alone = note.get("note_type").and_then(Value::as_str) == Some("MUSIC_NOTE_MUSIC_ONLY") && song.is_some();
    let text = note.get("description").and_then(Value::as_str).filter(|_| !alone).and_then(line).unwrap_or_default();
    (!text.is_empty() || song.is_some()).then_some(Card::Note { text, song })
}

fn picture(media: &Value) -> Option<Card> {
    let uri = |at: &str| media.pointer(at).and_then(Value::as_str).map(str::to_owned);
    match media.get("__typename")?.as_str()? {
        "Photo" => Some(Card::Photo { address: uri("/image/uri")? }),
        "Video" => {
            let files = media.pointer("/videoDeliveryResponseFragment/videoDeliveryResponseResult/progressive_urls")?.as_array()?;
            let of = |quality: &str| files.iter()
                .find(|file| file.pointer("/metadata/quality").and_then(Value::as_str) == Some(quality))
                .and_then(|file| file.get("progressive_url")?.as_str());
            let any = || files.iter().find_map(|file| file.get("progressive_url")?.as_str());
            Some(Card::Video {
                address: of("HD").or_else(|| of("SD")).or_else(any)?.to_owned(),
                still: uri("/preferred_thumbnail/image/uri").or_else(|| uri("/blurred_image/uri")).unwrap_or_default(),
            })
        }
        _ => None,
    }
}

/// Whether the change answered with the story it was asked about.
pub fn parse_seen(body: &[u8]) -> bool {
    data(body).is_some_and(|data| data.0.as_object().is_some_and(|fields| fields.values().any(Value::is_object)))
}

fn seen_state(story: &Value) -> bool {
    story.pointer("/story_card_seen_state/is_seen_by_viewer").and_then(Value::as_bool) == Some(true)
}

fn id_of(value: &Value) -> Option<String> {
    value.get("id")?.as_str().filter(|id| number(id)).map(str::to_owned)
}

fn number(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
}

/// Base64 of some length.
fn story_id(id: &str) -> bool {
    (1..=256).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+/=_-:".contains(&byte))
}

/// One line of bounded length, without control characters.
fn line(text: &str) -> Option<String> {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_TEXT_CHARS).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(data: Value) -> Vec<u8> {
        // The server streams further parts after the first line.
        format!("{}\n{}", json!({"data": data}), json!({"label": "x", "data": {}})).into_bytes()
    }

    fn contact(id: &str, bucket: &str, first: Value) -> Value {
        json!({"ranking_data": {}, "contact": {"id": id, "name": "Sample\tPerson", "profile_picture": {"uri": "https://a.fbcdn.net/p"},
            "story_bucket": {"nodes": [{"id": bucket, "first_story_to_show": first}]}}})
    }

    #[test]
    fn the_tray_says_who_has_something_up() {
        let seen = |seen: bool| json!({"id": "UzE=", "story_card_seen_state": {"is_seen_by_viewer": seen}});
        let people = parse_tray(&body(json!({"viewer": {"actor": {"contacts_home_renderer": {"viewer": {
            "messenger_inbox_tray_contacts": [contact("1", "11", seen(false)), contact("2", "12", seen(true)),
                contact("3", "13", Value::Null), contact("x", "14", Value::Null), {"contact": {"id": "5", "name": "No bucket"}}]}}}}}))).unwrap();
        assert_eq!(people.iter().map(|p| (p.id.as_str(), p.bucket.as_str(), p.up, p.seen)).collect::<Vec<_>>(),
            [("1", "11", true, false), ("2", "12", true, true), ("3", "13", false, false)]);
        assert_eq!(people[0].name, "Sample Person");
        assert!(parse_tray(&body(json!({"viewer": {}}))).is_none());
        assert!(parse_tray(br#"{"errors":[{"message":"no"}]}"#).is_none());
    }

    #[test]
    fn a_bucket_holds_notes_songs_photos_and_videos() {
        let node = |id: &str, overlay: Value, media: Value| json!({"node": {"id": id, "creation_time": 100,
            "story_overlays": [{"__typename": "StoryOverlayText"}, overlay], "attachments": [{"media": media}]}});
        let song = json!({"license_music": [{"title": {"text": "Song"}, "display_artist": {"text": "Singer"}}]});
        let photo = json!({"__typename": "Photo", "image": {"uri": "https://a.fbcdn.net/i"}});
        let video = json!({"__typename": "Video", "preferred_thumbnail": {"image": {"uri": "https://a.fbcdn.net/s"}},
            "videoDeliveryResponseFragment": {"videoDeliveryResponseResult": {"progressive_urls": [
                {"progressive_url": "https://a.fbcdn.net/sd", "metadata": {"quality": "SD"}},
                {"progressive_url": "https://a.fbcdn.net/hd", "metadata": {"quality": "HD"}}]}}});
        let note = |text: &str, kind: &str, music: Value| json!({"msgr_user_rich_status":
            {"description": text, "note_type": kind, "music_metadata": music}});
        let found = parse_buckets(&body(json!({"nodes": [{"id": "11",
            "logger_stories_with_notes": {"edges": [{"node": {"id": "Yg==", "story_card_seen_state": {"is_seen_by_viewer": true}}}]},
            "unified_stories_with_notes": {"edges": [
                node("YQ==", note("hello", "TEXT_NOTE", Value::Null), photo.clone()),
                node("Yg==", note("🎵 Song · Singer", "MUSIC_NOTE_MUSIC_ONLY", song.clone()), photo.clone()),
                node("Yw==", note("my words", "MUSIC_NOTE_WITH_TEXT", song), photo.clone()),
                node("ZA==", json!({}), photo), node("ZQ==", json!({}), video),
                node("Zg==", json!({}), json!({"__typename": "Unknown"}))]}},
            {"__typename": "User", "id": "9"}, null]}))).unwrap();
        assert_eq!(found.len(), 1);
        let cards = &found[0].1;
        assert_eq!(cards.iter().map(|c| c.seen).collect::<Vec<_>>(), [false, true, false, false, false]);
        let song = Some(("Song".to_owned(), "Singer".to_owned()));
        assert_eq!(cards[0].card, Card::Note { text: "hello".into(), song: None });
        assert_eq!(cards[1].card, Card::Note { text: String::new(), song: song.clone() });
        assert_eq!(cards[2].card, Card::Note { text: "my words".into(), song });
        assert_eq!(cards[3].card, Card::Photo { address: "https://a.fbcdn.net/i".into() });
        assert_eq!(cards[4].card, Card::Video { address: "https://a.fbcdn.net/hd".into(), still: "https://a.fbcdn.net/s".into() });
    }

    #[test]
    fn requests_name_only_what_an_answer_could_have() {
        let ids = |n: usize| (0..n).map(|i| (10 + i).to_string()).collect::<Vec<_>>();
        assert!(buckets(&ids(0)).is_none() && buckets(&ids(6)).is_none() && buckets(&["1\"".into()]).is_none());
        let asked: Value = serde_json::from_str(&buckets(&ids(5)).unwrap().variables).unwrap();
        assert_eq!(asked["bucketIDs"], json!(["10", "11", "12", "13", "14"]));
        assert_eq!(asked["isFbNotesIncluded"], json!(true));
        assert_eq!(asked["__relay_internal__pv__StoriesShouldIncludeFbNotesrelayprovider"], json!(true));
        let told: Value = serde_json::from_str(&seen("11", "YQ==").unwrap().variables).unwrap();
        assert_eq!(told["input"], json!({"bucket_id": "11", "story_id": "YQ=="}));
        assert!(seen("a", "YQ==").is_none() && seen("11", "").is_none() && seen("11", "a b").is_none());
        assert!(parse_seen(&body(json!({"story_update_seen": {"story": {"id": "YQ=="}}}))));
        assert!(!parse_seen(&body(json!({"story_update_seen": null}))));
    }

    /// `STORIES_TRAY` and `STORIES_BUCKETS` name answers kept on this machine.
    #[test]
    #[ignore = "needs real answers"]
    fn real_answers_are_read() {
        let read = |name: &str| std::fs::read(std::env::var(name).unwrap()).unwrap();
        let people = parse_tray(&read("STORIES_TRAY")).unwrap();
        let found = parse_buckets(&read("STORIES_BUCKETS")).unwrap();
        println!("{} people, {} up", people.len(), people.iter().filter(|p| p.up).count());
        for (_, cards) in &found {
            println!("{:?}", cards.iter().map(|c| match &c.card { Card::Note { song, .. } => if song.is_some() { "song" } else { "note" },
                Card::Photo { .. } => "photo", Card::Video { .. } => "video" }).collect::<Vec<_>>());
        }
        assert!(!people.is_empty() && found.iter().all(|(_, cards)| !cards.is_empty()));
    }
}
