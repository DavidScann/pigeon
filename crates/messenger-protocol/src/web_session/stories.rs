//! The row of people above the chats, with their notes and stories.
//!
//! Facebook's own page asks for the same: its contacts column holds Messenger's inbox tray (who
//! has something up, and the number of their "bucket"), and its story viewer loads a few buckets at
//! once. Read live on 2026-12-26: a note is a story card with a notes sticker on it, in the same
//! bucket as the person's stories. At most five buckets were accepted in one request, eight were not.
//!
//! Loading a bucket marks nothing as seen. [`seen`] does, and is a request of its own.
//! The server rotates document IDs. This module builds the requests and reads the answers.
//!
//! What a person posts, answers or deletes themselves is one request each, in the page's own form
//! (read from its scripts the same day). None is ever repeated here.

use serde_json::{Map, Value, json};

use super::catalog::{Query, data};

pub const TRAY_DOC_ID: &str = "28451034771148738";
pub const BUCKETS_DOC_ID: &str = "30162604263427231";
pub const SEEN_DOC_ID: &str = "24835622692771197";
/// Longest note, in UTF-16 units, as the page counts it.
pub const MAX_NOTE_UNITS: usize = 60;
/// How long a note stays, in seconds.
const NOTE_LASTS: u32 = 86_400;
/// Longest answer to a story.
pub const MAX_ANSWER_BYTES: usize = 8 * 1024;
/// People asked for in the tray.
const TRAY_PEOPLE: u32 = 200;
/// Most buckets in one request.
pub const MAX_BUCKETS: usize = 5;
/// Most cards kept of one person.
const MAX_CARDS: usize = 100;
const MAX_TEXT_CHARS: usize = 1_000;
const MAX_SEARCH_CHARS: usize = 100;
const MAX_SONGS: usize = 60;
/// Messenger states three.
const MAX_HIGHLIGHTS: usize = 5;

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
    Note { text: String, song: Option<(String, String)>, sound: Option<Sound>, number: String },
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
    pub answer: Option<Answer>,
}

/// What answering a card takes. `None` on the card when its owner takes no answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The card's number, which is not its ID.
    pub card: String,
    /// Seconds, until when the owner can still see what was answered.
    pub expires: i64,
    /// Where the story opens, empty for none.
    pub link: String,
    /// The note as an encrypted answer quotes it, empty for a story.
    pub quoted: String,
}

/// The recording of a note's song, whole, and where in it the note starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    pub address: String,
    /// The picture of the song, empty when it was not stated, which is so for everybody's (seen live on
    /// 2026-12-26). [`cover`] finds it among the songs of a search.
    pub cover: String,
    /// The number of the song, empty when not stated.
    pub track: String,
    pub from_ms: u32,
}

/// Who gets to see a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience { Contacts, Friends, Public, Custom }

impl Audience {
    pub fn code(self) -> &'static str {
        match self { Self::Contacts => "CONTACTS", Self::Friends => "FRIENDS", Self::Public => "PUBLIC", Self::Custom => "CUSTOM" }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        [Self::Contacts, Self::Friends, Self::Public, Self::Custom].into_iter().find(|one| one.code() == code)
    }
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

/// The account's own bucket, which the tray leaves out. It is there with nothing in it, too.
pub fn own(account: &str) -> Query {
    Query::new("26819715681063277", "useStoriesViewerBucketsPaginationQuery", json!({"bucketsCount": 1, "cursor": null,
        "hideSelfBucket": false, "id": account, "isFbNotesIncluded": true, "pinnedIDs": [], "scale": 3,
        "showNavPane": true, "storiesTrayType": "TOP_OF_FEED_TRAY"}))
}

/// `None` when the answer does not hold the bucket of `account`.
pub fn parse_own(body: &[u8], account: &str) -> Option<Person> {
    let data = data(body)?;
    let edges = data.0.pointer("/node/unified_stories_buckets/edges")?.as_array()?;
    let bucket = edges.iter().filter_map(|edge| edge.get("node"))
        .find(|node| node.pointer("/story_bucket_owner/id").and_then(Value::as_str) == Some(account))?;
    Some(Person {
        id: account.to_owned(),
        name: line(bucket.pointer("/story_bucket_owner/name")?.as_str()?)?,
        picture: bucket.pointer("/owner/profile_picture/uri").and_then(Value::as_str).unwrap_or_default().to_owned(),
        bucket: id_of(bucket)?,
        up: bucket.pointer("/unified_stories_with_notes/edges").and_then(Value::as_array).is_some_and(|cards| !cards.is_empty()),
        seen: true,
    })
}

/// Whom a new note goes to unless something else is chosen.
pub fn note_audience() -> Query {
    Query::new("29962165820144122", "MWInboxTrayNoteCreationDialogQuery",
        json!({"scale": 2, "__relay_internal__pv__CometStatusEnabledrelayprovider": false}))
}

pub fn parse_note_audience(body: &[u8]) -> Option<Audience> {
    let data = data(body)?;
    // Only an answer about somebody signed in counts.
    data.0.pointer("/viewer/actor/id")?.as_str()?;
    Audience::from_code(data.0.get("xfb_fetch_default_note_audience_setting")?.as_str()?)
}

/// The account's own note, which stands in the answer to [`note_audience`] and not among its cards. The outer
/// `None` is no answer, the inner one no note.
pub fn parse_own_note(body: &[u8]) -> Option<Option<Story>> {
    let data = data(body)?;
    let actor = data.0.pointer("/viewer/actor")?;
    actor.get("id")?.as_str()?;
    Some(actor.get("msgr_user_rich_status").filter(|note| note.is_object()).and_then(|note| {
        let number = Some(note_number(note)).filter(|number| !number.is_empty())?;
        let ends = note.get("expiration_time").and_then(Value::as_i64).unwrap_or(0);
        Some(Story { id: format!("note-{number}"), at: (ends - i64::from(NOTE_LASTS)).max(0), seen: true, card: words(note)?, answer: None })
    }))
}

/// Whom the account's stories go to.
pub fn story_audience() -> Query {
    Query::new("29417498471184768", "StoriesCometPrivacySelectorDialogQuery", json!({"storyCardID": ""}))
}

/// Its name and what it means, in the server's words.
pub fn parse_story_audience(body: &[u8]) -> Option<(String, String)> {
    let data = data(body)?;
    let mode = data.0.pointer("/viewer/unified_stories_setting/audience_mode")?.as_str()?;
    let one = data.0.pointer("/viewer/stories_data/audience_mode_list")?.as_array()?.iter()
        .find(|one| one.get("unified_stories_audience_mode").and_then(Value::as_str) == Some(mode))?;
    let part = |name: &str| one.get(name)?.as_str().and_then(line);
    Some((part("header")?, part("description").unwrap_or_default()))
}

/// Every change names who makes it, as the page's own do.
fn change(doc_id: &'static str, name: &'static str, account: &str, mut input: Value) -> Query {
    if let Some(fields) = input.as_object_mut() {
        fields.insert("actor_id".into(), account.into());
        fields.insert("client_mutation_id".into(), "1".into());
    }
    Query::new(doc_id, name, json!({"input": input}))
}

/// A song a note can have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    pub id: String,
    /// The number of its recording, which is how [`highlights`] names it. Empty when not stated.
    pub recording: String,
    pub title: String,
    pub artist: String,
    pub cover: String,
    /// The whole recording.
    pub address: String,
    pub lasts_ms: u32,
    /// What it is listed under, empty for a search.
    pub section: String,
}

/// Songs by title or artist, or without a search the ones Messenger suggests.
pub fn songs(search: &str) -> Query { music("24439058322365411", "useMWInboxTrayMusicNoteTypeaheadDataSourceQuery", search) }

/// The cover of the song with this number, or else of one that is called the same and by the same artist.
pub fn cover<'a>(songs: &'a [Song], track: &str, title: &str, artist: &str) -> Option<&'a str> {
    let covered = || songs.iter().filter(|song| !song.cover.is_empty());
    covered().find(|song| !track.is_empty() && (song.id == track || song.recording == track))
        .or_else(|| covered().find(|song| song.title == title && song.artist == artist))
        .map(|song| song.cover.as_str())
}

/// The same songs as the page's picker for stories asks for them: without the number a note needs, but
/// with where the best parts of each start.
pub fn highlights(search: &str) -> Query { music("23943555345255534", "StoriesCreateMusicSelectorMainPageQuery", search) }

fn music(doc_id: &'static str, name: &'static str, search: &str) -> Query {
    let search: String = search.trim().chars().take(MAX_SEARCH_CHARS).collect();
    Query::new(doc_id, name, json!({"params": {"first": 20, "search_text": search}, "product": "FB_NOTES"}))
}

/// The recordings with the milliseconds their best parts start at, the best first.
pub fn parse_highlights(body: &[u8]) -> Option<Vec<(String, Vec<u32>)>> {
    let data = data(body)?;
    let edges = data.0.pointer("/xfb_music_picker_connection_container/items/edges")?.as_array()?;
    let of = |one: &Value| {
        let at: Vec<u32> = one.get("tags")?.as_array()?.iter()
            .filter(|tag| tag.get("type").and_then(Value::as_str).is_some_and(|kind| kind.eq_ignore_ascii_case("highlight_time_in_ms")))
            .filter_map(|tag| tag.get("name")?.as_str()?.parse().ok()).take(MAX_HIGHLIGHTS).collect();
        (!at.is_empty()).then_some((one.get("id")?.as_str().filter(|id| number(id))?.to_owned(), at))
    };
    Some(edges.iter().filter_map(|edge| edge.get("node")).flat_map(|node| {
        node.get("item").into_iter().chain(node.get("sub_items").and_then(Value::as_array).into_iter().flatten())
    }).filter_map(of).take(MAX_SONGS).collect())
}

/// `None` when the answer is not a list. A song that cannot be played is left out.
pub fn parse_songs(body: &[u8]) -> Option<Vec<Song>> {
    let data = data(body)?;
    let edges = data.0.pointer("/xfb_music_picker_connection_container/items/edges")?.as_array()?;
    let song = |one: &Value, section: &str| {
        let part = |name: &str| one.pointer(name).and_then(Value::as_str);
        Some(Song {
            id: part("/song_id").filter(|id| number(id))?.to_owned(),
            recording: part("/display_id").filter(|id| number(id)).unwrap_or_default().to_owned(),
            title: line(part("/display_title/text")?)?,
            artist: part("/display_subtitle/text").and_then(line).unwrap_or_default(),
            cover: part("/display_image/uri").unwrap_or_default().to_owned(),
            address: part("/progressive_download/0/url").filter(|address| address.starts_with("https://"))?.to_owned(),
            lasts_ms: u32::try_from(one.get("duration_in_ms")?.as_u64()?).ok()?,
            section: section.to_owned(),
        })
    };
    let mut found = Vec::new();
    for node in edges.iter().filter_map(|edge| edge.get("node")) {
        let Some(item) = node.get("item") else { continue };
        if item.get("display_item_type").and_then(Value::as_str) == Some("TAG") {
            let section = item.pointer("/display_title/text").and_then(Value::as_str).and_then(line).unwrap_or_default();
            found.extend(node.get("sub_items").and_then(Value::as_array).into_iter().flatten().filter_map(|one| song(one, &section)));
        } else {
            found.extend(song(item, ""));
        }
    }
    found.truncate(MAX_SONGS);
    Some(found)
}

/// A new note, which takes the place of an earlier one. `session` is a random UUID. `song` is its
/// number and where in it the note starts, in milliseconds; a note with one can go without words.
pub fn new_note(account: &str, text: &str, audience: Audience, session: &str, song: Option<(&str, u32)>) -> Option<Query> {
    let text = text.trim();
    if song.is_some_and(|(id, _)| !number(id)) { return None; }
    if text.is_empty() && song.is_none() || text.encode_utf16().count() > MAX_NOTE_UNITS || text.chars().any(|c| c.is_control() && c != '\n') { return None; }
    let list = matches!(audience, Audience::Contacts | Audience::Friends).then_some("BLOCKLIST");
    let kind = match (song, text.is_empty()) {
        (None, _) => "TEXT_NOTE",
        (Some(_), false) => "MUSIC_NOTE_WITH_TEXT",
        (Some(_), true) => "MUSIC_NOTE_MUSIC_ONLY",
    };
    let mut input = json!({
        "audience_list_type": list, "description": Some(text).filter(|text| !text.is_empty()), "duration": NOTE_LASTS, "note_type": kind,
        "privacy": audience.code(), "session_id": session});
    if let Some((id, from_ms)) = song {
        input["audio_cluster_id"] = id.into();
        input["song_start_time_ms"] = from_ms.into();
    }
    Some(change("25742693715382390", "useMWInboxTrayCreateNoteMutation", account, input))
}

pub fn delete_note(account: &str, note: &str) -> Option<Query> {
    number(note).then(|| change("9532619970198958", "useMWInboxTrayDeleteNoteMutation", account, json!({"rich_status_id": note})))
}

/// Answers a story or note in the owner's plain chat. The server writes the message. `story` is
/// [`Story::id`]: the number of its card is refused.
pub fn answer(account: &str, story: &str, text: &str) -> Option<Query> {
    let text = text.trim();
    (story_id(story) && !text.is_empty() && text.len() <= MAX_ANSWER_BYTES).then(|| {
        change("27836479672650087", "useStoriesSendReplyMutation", account,
            json!({"message": text, "story_id": story, "story_reply_type": "TEXT"}))
    })
}

/// The emoji the page offers for a story.
pub const REACTIONS: [&str; 7] = ["\u{1f44d}", "\u{2764}\u{fe0f}", "\u{1f606}", "\u{1f62e}", "\u{1f622}", "\u{1f621}", "\u{1f917}"];

/// Reacts to a story, whichever kind of chat its owner is in. `story` as in [`answer`].
pub fn react(account: &str, story: &str, emoji: &str) -> Option<Query> {
    (story_id(story) && REACTIONS.contains(&emoji)).then(|| {
        change("27836479672650087", "useStoriesSendReplyMutation", account, json!({
            "lightweight_reaction_actions": {"offsets": [0], "reaction": emoji},
            "message": emoji, "story_id": story, "story_reply_type": "LIGHT_WEIGHT"}))
    })
}

/// Puts an uploaded photo in the account's story, for whomever its story setting names.
pub fn new_story(account: &str, photo: &str, session: &str) -> Option<Query> {
    (number(account) && number(photo)).then(|| {
        change("26770527039211553", "StoriesCreateMutation", account, json!({
            "audiences": [{"stories": {"self": {"target_id": account}}}], "audiences_is_complete": true,
            "logging": {"composer_session_id": session}, "navigation_data": null, "source": "WWW",
            "attachments": [{"photo": {"id": photo, "overlays": []}}], "tracking": [null]}))
    })
}

pub fn delete_story(account: &str, story: &str) -> Option<Query> {
    story_id(story).then(|| {
        change("31814972964816511", "StoriesDeleteMenuItemRelay3D_StoriesDeleteMutation", account, json!({"story_ids": [story]}))
    })
}

/// Whether a change went through. `None` when the answer is not one.
pub fn parse_changed(body: &[u8]) -> Option<bool> {
    let data = data(body)?;
    let done = |field: &str, inner: &str| data.0.get(field).map(|value| inner.is_empty() && value.is_object()
        || value.get(inner).is_some_and(|value| !value.is_null()));
    [("xfb_rich_status_create", "status"), ("xfb_rich_status_delete", ""), ("direct_message_reply", ""), ("story_create", "story_id"),
        ("stories_delete", "")].into_iter().find_map(|(field, inner)| done(field, inner))
        // One whose field goes by another name says so by holding anything at all.
        .or_else(|| data.0.as_object().map(|fields| fields.values().any(Value::is_object)))
}

/// The ID of the note a card is, for deleting it: only an own note has a use for it.
fn note_number(note: &Value) -> String { id_of(note).unwrap_or_default() }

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
    let answer = node.get("story_card_info").and_then(|info| answered(info, note, &card));
    Some(Story { id, at: node.get("creation_time").and_then(Value::as_i64).unwrap_or(0), seen, card, answer })
}

fn answered(info: &Value, note: Option<&Value>, card: &Card) -> Option<Answer> {
    if info.get("can_viewer_text_reply").and_then(Value::as_bool) != Some(true) { return None; }
    let seconds = |value: Option<&Value>| value.and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok())).filter(|at| *at > 0);
    let quoted = match card {
        Card::Note { text, song, .. } => {
            let song = song.as_ref().map(|(title, artist)| [format!("\u{1f3b5} {title}"), artist.clone()]);
            let parts = song.into_iter().flatten().chain([text.clone()]).filter(|part| !part.is_empty());
            parts.collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    };
    Some(Answer {
        card: info.get("story_card_id")?.as_str().filter(|id| number(id))?.to_owned(),
        expires: seconds(info.get("reply_thread_expiration_time")).or_else(|| seconds(note?.get("expiration_time")))?,
        link: info.pointer("/permalink_info/uri").and_then(Value::as_str)
            .filter(|uri| uri.starts_with("https://") && uri.len() <= 4_096 && !uri.chars().any(char::is_control)).unwrap_or_default().to_owned(),
        quoted,
    })
}

fn words(note: &Value) -> Option<Card> {
    let song = note.pointer("/music_metadata/license_music/0").and_then(|song| {
        let part = |name: &str| song.get(name)?.get("text")?.as_str().and_then(line);
        Some((part("title")?, part("display_artist").unwrap_or_default()))
    });
    let sound = song.as_ref().and_then(|_| {
        let address = note.pointer("/music_metadata/license_music/0/audio_asset/progressive_download/0/url")?.as_str()?;
        let from_ms = note.pointer("/music_metadata/start_time_ms").and_then(Value::as_u64).and_then(|ms| u32::try_from(ms).ok()).unwrap_or(0);
        let cover = note.pointer("/music_metadata/license_music/0/cover_artwork/uri").and_then(Value::as_str).unwrap_or_default().to_owned();
        let track = note.pointer("/music_metadata/license_music/0/id").and_then(Value::as_str).filter(|id| number(id)).unwrap_or_default().to_owned();
        (address.starts_with("https://") && address.len() <= 8_192).then(|| Sound { address: address.to_owned(), cover, track, from_ms })
    });
    // A note of music alone repeats the song in its text.
    let alone = note.get("note_type").and_then(Value::as_str) == Some("MUSIC_NOTE_MUSIC_ONLY") && song.is_some();
    let mut text = note.get("description").and_then(Value::as_str).filter(|_| !alone).and_then(line).unwrap_or_default();
    // The page is told that a note is a GIF, but not which (seen live on 2026-12-26).
    if text.is_empty() && note.get("note_type").and_then(Value::as_str) == Some("GIF_NOTE") { text = "GIF".to_owned(); }
    (!text.is_empty() || song.is_some()).then(|| Card::Note { text, song, sound, number: note_number(note) })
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
            "story_card_info": {"can_viewer_text_reply": true, "story_card_id": "55", "reply_thread_expiration_time": "900",
                "permalink_info": {"uri": "https://www.facebook.com/s"}},
            "story_overlays": [{"__typename": "StoryOverlayText"}, overlay], "attachments": [{"media": media}]}});
        let song = json!({"license_music": [{"title": {"text": "Song"}, "display_artist": {"text": "Singer"}}]});
        let heard = json!({"start_time_ms": 40_000, "license_music": [{"title": {"text": "Song"}, "display_artist": {"text": "Singer"}, "cover_artwork": {"uri": "https://a.fbcdn.net/cover"},
            "audio_asset": {"progressive_download": [{"url": "https://a.fbcdn.net/song.mp4"}]}}]});
        let photo = json!({"__typename": "Photo", "image": {"uri": "https://a.fbcdn.net/i"}});
        let video = json!({"__typename": "Video", "preferred_thumbnail": {"image": {"uri": "https://a.fbcdn.net/s"}},
            "videoDeliveryResponseFragment": {"videoDeliveryResponseResult": {"progressive_urls": [
                {"progressive_url": "https://a.fbcdn.net/sd", "metadata": {"quality": "SD"}},
                {"progressive_url": "https://a.fbcdn.net/hd", "metadata": {"quality": "HD"}}]}}});
        let note = |text: &str, kind: &str, music: Value| json!({"msgr_user_rich_status":
            {"id": "77", "description": text, "note_type": kind, "music_metadata": music}});
        let found = parse_buckets(&body(json!({"nodes": [{"id": "11",
            "logger_stories_with_notes": {"edges": [{"node": {"id": "Yg==", "story_card_seen_state": {"is_seen_by_viewer": true}}}]},
            "unified_stories_with_notes": {"edges": [
                node("YQ==", note("hello", "TEXT_NOTE", Value::Null), photo.clone()),
                node("Yg==", note("🎵 Song · Singer", "MUSIC_NOTE_MUSIC_ONLY", song.clone()), photo.clone()),
                node("Yw==", note("my words", "MUSIC_NOTE_WITH_TEXT", heard), photo.clone()),
                node("ZA==", json!({}), photo), node("ZQ==", json!({}), video),
                node("Zg==", json!({}), json!({"__typename": "Unknown"}))]}},
            {"__typename": "User", "id": "9"}, null]}))).unwrap();
        assert_eq!(found.len(), 1);
        let cards = &found[0].1;
        assert_eq!(cards.iter().map(|c| c.seen).collect::<Vec<_>>(), [false, true, false, false, false]);
        let song = Some(("Song".to_owned(), "Singer".to_owned()));
        assert_eq!(cards[0].card, Card::Note { text: "hello".into(), song: None, sound: None, number: "77".into() });
        assert_eq!(cards[1].card, Card::Note { text: String::new(), song: song.clone(), sound: None, number: "77".into() });
        assert_eq!(cards[2].card, Card::Note { text: "my words".into(), song,
            sound: Some(Sound { address: "https://a.fbcdn.net/song.mp4".into(), cover: "https://a.fbcdn.net/cover".into(), track: String::new(), from_ms: 40_000 }), number: "77".into() });
        assert_eq!(cards.iter().map(|c| c.answer.as_ref().map(|a| a.quoted.as_str())).collect::<Vec<_>>(),
            [Some("hello"), Some("\u{1f3b5} Song\nSinger"), Some("\u{1f3b5} Song\nSinger\nmy words"), Some(""), Some("")]);
        let answer = cards[3].answer.as_ref().unwrap();
        assert_eq!((answer.card.as_str(), answer.expires, answer.link.as_str()), ("55", 900, "https://www.facebook.com/s"));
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

    #[test]
    fn a_change_is_asked_for_only_in_full_and_read_as_done_or_not() {
        let input = |query: Query| serde_json::from_str::<Value>(&query.variables).unwrap()["input"].clone();
        let note = input(new_note("1", " hello ", Audience::Friends, "s", None).unwrap());
        assert_eq!(note, json!({"audience_list_type": "BLOCKLIST", "description": "hello", "duration": 86400, "note_type": "TEXT_NOTE",
            "privacy": "FRIENDS", "session_id": "s", "actor_id": "1", "client_mutation_id": "1"}));
        assert_eq!(input(new_note("1", "x", Audience::Public, "s", None).unwrap())["audience_list_type"], Value::Null);
        assert!(new_note("1", &"\u{1f600}".repeat(30), Audience::Friends, "s", None).is_some());
        assert!(new_note("1", &"\u{1f600}".repeat(31), Audience::Friends, "s", None).is_none() && new_note("1", " ", Audience::Friends, "s", None).is_none());
        let sung = |text: &str| input(new_note("1", text, Audience::Friends, "s", Some(("9", 19_000))).unwrap());
        assert_eq!((&sung("la")["note_type"], &sung("la")["audio_cluster_id"], &sung("la")["song_start_time_ms"]),
            (&json!("MUSIC_NOTE_WITH_TEXT"), &json!("9"), &json!(19_000)));
        assert_eq!((&sung(" ")["note_type"], &sung(" ")["description"]), (&json!("MUSIC_NOTE_MUSIC_ONLY"), &Value::Null));
        assert!(new_note("1", "x", Audience::Friends, "s", Some(("x", 0))).is_none());
        assert_eq!(input(delete_note("1", "77").unwrap())["rich_status_id"], "77");
        assert_eq!(input(answer("1", "VTpfSVNDOjU=", "hi").unwrap())["story_reply_type"], "TEXT");
        let heart = input(react("1", "VTpfSVNDOjU=", REACTIONS[1]).unwrap());
        assert_eq!((&heart["story_reply_type"], &heart["lightweight_reaction_actions"]), (&json!("LIGHT_WEIGHT"), &json!({"offsets": [0], "reaction": REACTIONS[1]})));
        assert_eq!(heart["story_id"], "VTpfSVNDOjU=");
        assert!(answer("1", "", "hi").is_none() && answer("1", "55", " ").is_none() && react("1", "55", "x").is_none());
        let story = input(new_story("1", "9", "s").unwrap());
        assert_eq!(story["attachments"], json!([{"photo": {"id": "9", "overlays": []}}]));
        assert_eq!(story["audiences"], json!([{"stories": {"self": {"target_id": "1"}}}]));
        assert!(new_story("1", "x", "s").is_none() && delete_note("1", "").is_none() && delete_story("1", "").is_none());
        assert_eq!(input(delete_story("1", "YQ==").unwrap())["story_ids"], json!(["YQ=="]));

        let changed = |answer: Value| parse_changed(&body(answer));
        assert_eq!(changed(json!({"story_create": {"story_id": "a"}})), Some(true));
        assert_eq!(changed(json!({"story_create": {"story_id": null}})), Some(false));
        assert_eq!(changed(json!({"xfb_rich_status_create": {"status": null}})), Some(false));
        assert_eq!(changed(json!({"xfb_rich_status_create": {"status": {"id": "1"}}})), Some(true));
        assert_eq!(changed(json!({"direct_message_reply": null})), Some(false));
        assert_eq!(changed(json!({"direct_message_reply": {"story": null}})), Some(true));
        assert_eq!(changed(json!({"stories_delete": {"deleted_story_thread_ids": []}})), Some(true));
        assert_eq!(parse_changed(br#"{"errors":[{"message":"no"}]}"#), None);
    }

    #[test]
    fn songs_are_found_and_suggested() {
        let one = |id: &str, title: &str| json!({"display_item_type": "TRACK", "song_id": id, "display_title": {"text": title}, "display_subtitle": {"text": "Singer"},
            "display_image": {"uri": "https://a.fbcdn.net/c"}, "progressive_download": [{"url": "https://a.fbcdn.net/s"}], "duration_in_ms": 200_000});
        let list = |nodes: Value| parse_songs(&body(json!({"xfb_music_picker_connection_container": {"items": {"edges": nodes}}})));
        let found = list(json!([{"node": {"item": one("1", "A")}}, {"node": {"item": one("x", "no number")}}, {"node": {"item": {"display_item_type": "TRACK"}}},
            {"node": {"item": {"display_item_type": "TAG", "display_title": {"text": "For you"}}, "sub_items": [one("2", "B")]}}])).unwrap();
        assert_eq!(found.iter().map(|s| (s.id.as_str(), s.title.as_str(), s.section.as_str(), s.lasts_ms)).collect::<Vec<_>>(),
            [("1", "A", "", 200_000), ("2", "B", "For you", 200_000)]);
        assert!(parse_songs(&body(json!({}))).is_none() && list(json!([])).unwrap().is_empty());
        let asked: Value = serde_json::from_str(&songs(" a\"b ").variables).unwrap();
        assert_eq!((&asked["params"]["search_text"], &asked["product"]), (&json!("a\"b"), &json!("FB_NOTES")));
    }

    #[test]
    fn the_best_parts_of_songs_are_read() {
        let one = |id: &str, tags: Value| json!({"id": id, "tags": tags});
        let tag = |kind: &str, name: &str| json!({"type": kind, "name": name, "id": "1"});
        let found = parse_highlights(&body(json!({"xfb_music_picker_connection_container": {"items": {"edges": [
            {"node": {"item": one("5", json!([tag("LANGUAGE_OF_PERFORMANCE", "ja"), tag("HIGHLIGHT_TIME_IN_MS", "48000"), tag("HIGHLIGHT_TIME_IN_MS", "x"), tag("HIGHLIGHT_TIME_IN_MS", "1500")]))}},
            {"node": {"item": one("6", json!([]))}},
            {"node": {"item": {"id": "MOOD"}, "sub_items": [one("7", json!([tag("highlight_time_in_ms", "9000")])), one("x", json!([tag("HIGHLIGHT_TIME_IN_MS", "1")]))]}}]}}}))).unwrap();
        assert_eq!(found, [("5".to_owned(), vec![48_000, 1_500]), ("7".to_owned(), vec![9_000])]);
        assert!(parse_highlights(&body(json!({}))).is_none());
    }

    #[test]
    fn the_own_bucket_and_the_audiences_are_read() {
        let mine = |cards: Value| body(json!({"node": {"id": "1", "unified_stories_buckets": {"edges": [{"node": {"id": "11",
            "story_bucket_owner": {"id": "1", "name": "Me"}, "owner": {"profile_picture": {"uri": "https://a.fbcdn.net/me"}},
            "unified_stories_with_notes": {"edges": cards}}}]}}}));
        let person = parse_own(&mine(json!([])), "1").unwrap();
        assert_eq!((person.bucket.as_str(), person.name.as_str(), person.up, person.seen), ("11", "Me", false, true));
        assert!(parse_own(&mine(json!([{}])), "1").unwrap().up && parse_own(&mine(json!([])), "2").is_none());
        let note = |code: &str| parse_note_audience(&body(json!({"viewer": {"actor": {"id": "1"}}, "xfb_fetch_default_note_audience_setting": code})));
        assert_eq!((note("FRIENDS"), note("NEW")), (Some(Audience::Friends), None));
        let own = |note: Value| parse_own_note(&body(json!({"viewer": {"actor": {"id": "1", "msgr_user_rich_status": note}}})));
        assert_eq!(own(Value::Null), Some(None));
        assert_eq!(own(json!({"id": "77", "description": "hi", "note_type": "TEXT_NOTE", "expiration_time": 86_500})), Some(Some(Story {
            id: "note-77".into(), at: 100, seen: true, answer: None,
            card: Card::Note { text: "hi".into(), song: None, sound: None, number: "77".into() } })));
        let gif = own(json!({"id": "77", "description": "", "note_type": "GIF_NOTE", "expiration_time": 86_500})).unwrap().unwrap();
        assert!(matches!(gif.card, Card::Note { text, song: None, .. } if text == "GIF"));
        assert_eq!(parse_own_note(&body(json!({"viewer": {}}))), None);
        let story = |mode: &str| parse_story_audience(&body(json!({"viewer": {"unified_stories_setting": {"audience_mode": mode},
            "stories_data": {"audience_mode_list": [{"unified_stories_audience_mode": "FRIENDS", "header": "Friends", "description": "Only them"}]}}})));
        assert_eq!((story("FRIENDS"), story("CUSTOM")), (Some(("Friends".into(), "Only them".into())), None));
    }

    /// `STORIES_TRAY` and `STORIES_BUCKETS` name answers kept on this machine.
    #[test]
    fn a_cover_is_that_of_the_same_song() {
        let song = |id: &str, recording: &str, title: &str, cover: &str| Song { id: id.into(), recording: recording.into(), title: title.into(),
            artist: "Singer".into(), cover: cover.into(), address: String::new(), lasts_ms: 1, section: String::new() };
        let songs = [song("1", "11", "Song", "a"), song("2", "22", "Song", "b"), song("3", "33", "Other", "")];
        assert_eq!(cover(&songs, "2", "Song", "Singer"), Some("b"));
        assert_eq!(cover(&songs, "22", "Song", "Singer"), Some("b"));
        assert_eq!(cover(&songs, "9", "Song", "Singer"), Some("a"));
        assert_eq!(cover(&songs, "", "Song", "Somebody"), None);
        assert_eq!(cover(&songs, "3", "Other", "Singer"), None);
    }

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
