//! What the app without Java asks about chats, people, files and settings, behind
//! [`crate::app_bridge`]. Each question is a thin layer over what a Java entry point calls, with
//! the same limits. Pictures and files are written to a path the app gives, never into an answer;
//! only a view-once file is answered with its bytes, so that it never reaches the disk.

use super::*;
use super::manage::Action;
use super::restore::Job;
use messenger_core::sqlite::inbox::{GalleryTab, InboxReader, MessageKind, PageRequest, Poll, ThreadFolder};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use zeroize::Zeroizing;

mod caf;

/// A call of a group that nobody went into for so long is taken for ended, whatever its lines say.
const CALL_LASTS: i64 = 6 * 60 * 60 * 1_000;

pub(crate) type Answer = Result<Value, &'static str>;

/// Whom and what a question is about. `session` is 0 without one, `thread` empty for no chat.
pub(crate) struct Place<'a> {
    pub(crate) session: u64,
    pub(crate) inbox: &'a Path,
    pub(crate) account: &'a str,
    pub(crate) thread: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) struct Mention { person: String, at: i32, length: i32 }

/// The card of a link in a text for an encrypted chat, as [`Ask::LinkCard`] answered it. `matched` is the link as it
/// stands in the text, `picture` a small JPEG.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) struct LinkCard {
    matched: String, url: String, title: String,
    #[serde(default)] description: String,
    picture: Option<PathBuf>,
    #[serde(default)] width: u32,
    #[serde(default)] height: u32,
}

/// The pictures one is sent together with, and its place among them. In an encrypted chat each is a message of its own.
/// In an ordinary one they become one message: each is `held` once it is uploaded, until [`Ask::SettleSet`].
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) struct Together { id: String, size: u32, index: u32 }

/// A file the app prepared. `shape` is a voice message's: its seconds, then its bars from 0 to 100.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) struct Outgoing {
    path: PathBuf, name: String, mime: String,
    #[serde(default)] caption: String,
    #[serde(default)] width: u32,
    #[serde(default)] height: u32,
    thumbnail: Option<PathBuf>,
    #[serde(default)] shape: Vec<u32>,
    #[serde(default)] voice: bool,
    #[serde(default)] gif: bool,
    #[serde(default)] sticker: bool,
    #[serde(default)] once: bool,
    reply: Option<String>,
    set: Option<Together>,
}

/// `{"react":{"message":"…","emoji":"…"}}`. One without fields still has its braces.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Ask {
    // Reading a chat
    Search { query: String, cursor: Option<String>, limit: usize },
    From { message: String, limit: usize },
    Newer { cursor: String, limit: usize },
    Heading {},
    Info {},
    /// Those that are not saved here are asked for, once in a session; `coming` while they may still arrive.
    Pins {},
    /// Looks a message up that is not saved here, and what became of it: 0 while it is looked up, 1 once it is saved,
    /// 2 when it cannot be had.
    Find { message: String },
    Found { message: String },
    /// Where the saved stretch around a time starts and ends, zero for the first and the newest message of the
    /// chat. Without a time, the newest stretch.
    Edges { at_ms: Option<i64> },
    /// Asks for what is missing next to the stretch around `at_ms`, or only looks when that is zero.
    Around { top_ms: i64, at_ms: i64, bottom_ms: i64 },
    ReactionPeople { message: String, after: Option<String> },
    Earlier { message: String },
    Gallery { tab: i32, cursor: Option<String>, limit: usize },
    Older { shown_ms: i64 },
    OlderState {},
    OlderChats { shown_ms: i64 },
    Peer {},
    /// The call with this token was answered or declined on this device: it rings no more, and was not missed.
    TookCall { token: String, #[serde(default)] declined: bool },
    Keys { key: String, members: Vec<String> },
    Look {},
    // Sending
    /// Apply this account's saved switch to an existing session, exactly as Android's JNI setter does.
    Sending { allowed: bool },
    /// A local protocol ID, as decimal text so JSON cannot round its 64 bits. Opens no session.
    NewSendId {},
    /// `card` goes along in an encrypted chat. In an ordinary one the server makes it.
    Text { text: String, reply: Option<String>, #[serde(default)] mentions: Vec<Mention>, card: Option<Box<LinkCard>>, send_id: Option<String> },
    /// Opens the page of a link as any visitor would, with nothing of the account, and says what its card shows.
    LinkCard { link: String },
    /// Writes the picture that a page names, as the site has it.
    LinkPicture { url: String, to: PathBuf },
    LargeEmoji { emoji: String, size: u8, send_id: Option<String> },
    React { message: String, emoji: String },
    Edit { message: String, text: String },
    Unsend { message: String },
    Bump { message: String },
    Location { latitude: f64, longitude: f64, reply: Option<String> },
    Timer { seconds: u32 },
    File { file: Outgoing },
    /// Passing on a saved message. Copies use the existing marked encrypted send APIs.
    ForwardSource { source: String, message: String },
    Forward { source: String, message: String },
    ForwardText { source: Option<String>, message: Option<String>, text: String, encrypted: bool },
    ForwardFile { source: Option<String>, message: Option<String>, file: Outgoing, encrypted: bool },
    CopySticker { source: String, message: String, reply: Option<String> },
    ListedSticker { sticker: i64, reply: Option<String> },
    UploadProgress { request: u64 },
    CancelUpload { request: u64 },
    /// In an ordinary chat: no upload of this set is under way any more. What is held of it goes as one message, or
    /// fails so that all of it can be tried again.
    SettleSet { set: String, send: bool },
    SavedAs { requests: Vec<u64> },
    Composing { active: bool },
    // This account's side of a chat
    Remove { message: String },
    DeleteSealed {},
    Unread { unread: bool },
    PinChat { pin: bool },
    Opened {},
    Receipts { off: Option<bool> },
    // Changes everyone or the account sees; each gives a request for `manage_state`
    Rename { name: String },
    Nickname { person: i64, name: String },
    QuickEmoji { emoji: String },
    Theme { theme: i64 },
    Photo { path: PathBuf },
    AddPeople { people: Vec<i64> },
    RemovePerson { person: i64 },
    Admin { person: i64, admin: bool },
    Approval { on: bool },
    ResetInvite {},
    Leave {},
    DeleteChat {},
    Archive { archive: bool },
    MarkUnread {},
    Mute { until_ms: i64 },
    Accept {},
    Block { block: bool },
    Restrict { restrict: bool },
    Pin { message: String, pin: bool },
    ShareContact { person: i64 },
    Unblock { person: i64 },
    BlockPerson { person: i64 },
    Unrestrict { person: i64 },
    NewGroup { people: Vec<i64> },
    ManageState { request: u64 },
    CreatedGroup { request: u64 },
    // Polls and invite links
    Vote { poll: i64, options: Vec<i64> },
    NewPoll { question: String, options: Vec<String> },
    AddOption { poll: i64, option: String },
    PollState { request: u64 },
    Join { hash: String },
    JoinState { request: u64 },
    Joined { hash: String },
    // Files and pictures
    Parts { message: String },
    /// The same received-photo eligibility check as Android's gallery saver.
    PhotoSavable { message: String, since_ms: u64 },
    Preview { message: String, token: i64, to: PathBuf, #[serde(default)] local_only: bool },
    Fetch { message: String, token: i64, transfer: u64, directory: PathBuf, room: u64, to: PathBuf },
    /// Original attachment bytes for forwarding, before the iOS playback wrapping.
    ForwardFetch { message: String, token: i64, transfer: u64, directory: PathBuf, room: u64, to: PathBuf },
    BeginTransfer {},
    TransferProgress { transfer: u64 },
    CancelTransfer { transfer: u64 },
    EndTransfer { transfer: u64 },
    VideoPiece { message: String, token: i64, index: u32 },
    ViewOnce { message: String },
    OpenViewOnce { message: String },
    Picture { key: String, to: PathBuf },
    PictureVersions { keys: Vec<String> },
    CardPicture { message: String, to: PathBuf },
    // People and searches on the server
    Suggested { members: bool, limit: usize },
    Person { person: String },
    SavedPeople {},
    Blocked {},
    BlockedByServer {},
    Restricted {},
    Me {},
    FindPeople { query: String },
    FoundPeople { search: u64 },
    NewChat { search: u64, person: String },
    NewChatState { request: u64 },
    ChatWith { person: String },
    UsernameChat { username: String },
    SearchServer { query: String },
    SearchServerResult { search: u64 },
    SearchServerMore { search: u64 },
    SearchServerClose { search: u64 },
    MediaServer {},
    MediaServerMore { visit: u64, list: usize },
    MediaServerResult { visit: u64, list: usize },
    MediaServerClose { visit: u64 },
    // Stickers, GIFs, themes
    StickerTray { more: bool },
    StickerPack { pack: i64, more: bool },
    StickerSearch { query: String },
    /// Its still, or the picture that `moving` ones have besides.
    StickerPicture { sticker: i64, #[serde(default)] moving: bool, to: PathBuf },
    /// Full original bytes of a saved sticker, as Android's stickerNative reads them. Never a preview.
    StickerFile { message: String, to: PathBuf },
    StickerRecents { catalog_only: bool, #[serde(default)] favorites: Vec<(String, String)> },
    GifSearch { query: String },
    GifPreview { gif: i64, to: PathBuf },
    GifFile { gif: i64, video: bool, to: PathBuf },
    Themes { refresh: bool },
    ThemePicture { address: String, to: PathBuf },
    /// The kept themes that chats wear and the list does not hold, such as ones people made themselves.
    WornThemes {},
    OneTheme { theme: i64 },
    // Notes and stories. The lines are those of `stories.rs`
    StoryTray { #[serde(default)] retry: bool },
    StoryOwn {},
    StoryCards { people: Vec<String> },
    StoryFile { story: String, still: bool, to: PathBuf },
    /// The song of a note.
    StorySong { story: String, to: PathBuf },
    /// Android's music picker: an empty search returns suggestions.
    StorySongs { search: String },
    StoryHighlights { search: String },
    StoryCover { song: String, to: PathBuf },
    /// A 32 KiB audio piece of a catalog song, or of a listed musical note when `song` is false.
    StoryPiece { id: String, song: bool, index: u32 },
    StoryFace { person: String, to: PathBuf },
    /// Tells its owner, unless read receipts are off.
    StorySeen { story: String },
    // Changes the account or others see, each asked for once: `done` is 0 for done, 1 for not done, 2 for not known
    StoryReact { story: String, emoji: String },
    StoryReply { story: String, text: String, picture: Option<PathBuf>, #[serde(default)] width: u32, #[serde(default)] height: u32 },
    NoteAudience {},
    StoryAudience {},
    NewNote { text: String, audience: String, song: Option<String>, from: Option<u32> },
    NewStoryPhoto { path: PathBuf },
    DeleteStory { story: String },
    // Settings, presence and what goes on
    Activity { share: bool },
    ActiveStatus {},
    SetActiveStatus { on: bool },
    Presence { enabled: bool, may_ask: bool, threads: Vec<String> },
    Now {},
    Sweep {},
    Seen { message: String },
    Incoming { after_ms: u64, #[serde(default)] after_id: String, limit: usize,
        after_row: Option<u64>, #[serde(default)] active: Vec<String>, previews: Option<bool> },
    /// Reactions to this account's own messages, and which posted sequence numbers still stand.
    IncomingReactions { after: Option<u64>, since_ms: u64, #[serde(default)] posted: Vec<u64>, previews: Option<bool> },
    // Older messages of encrypted chats
    RestoreState {},
    /// Looks the secure storage up. Changes nothing.
    RestoreLook {},
    /// Spends one of the PIN tries. Only after the person entered it and agreed.
    RestorePin { pin: String },
    /// Sends the request that got no answer once more.
    RestoreSettle {},
}

/// Longest answer to a story, and largest picture sent with one, in bytes.
const MAX_ANSWER: usize = 8 * 1024;
const MAX_PREVIEW: usize = 1024 * 1024;

/// Keep the same framed audio pieces Android consumes; never fall back to a whole-song download.
fn note_song_piece(bytes: &[u8], index: u32) -> Answer {
    let size = messenger_e2ee::media::PIECE;
    let offset = u64::from(index) * size as u64;
    let (length, content) = bytes.split_at_checked(4).ok_or("piece")?;
    let total = u32::from_be_bytes(length.try_into().map_err(|_| "piece")?);
    if total == 0 || total as usize > messenger_e2ee::media::MAX_BYTES || offset >= u64::from(total)
        || content.len() != size.min(total as usize - offset as usize) { return Err("piece"); }
    Ok(json!({ "total": total, "size": size, "bytes": base64(content).as_str() }))
}

static READER: std::sync::LazyLock<Mutex<InboxReader>> = std::sync::LazyLock::new(Mutex::default);

fn reader() -> MutexGuard<'static, InboxReader> { lock(&*READER) }

fn write(to: &Path, bytes: &[u8]) -> Answer {
    if !to.is_absolute() || bytes.is_empty() { return Err("path"); }
    // Replaced whole, so that a reader never sees half of a picture.
    let mut next = to.as_os_str().to_owned();
    next.push(".next");
    let next = PathBuf::from(next);
    std::fs::write(&next, bytes).and_then(|()| std::fs::rename(&next, to)).map_err(|_| { let _ = std::fs::remove_file(&next); "store" })?;
    Ok(json!({ "bytes": bytes.len() }))
}

fn base64(bytes: &[u8]) -> Zeroizing<String> {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(3) * 4));
    for three in bytes.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for at in 0..4 {
            out.push(if at > three.len() { '=' } else { SIGNS[(n >> (18 - 6 * at) & 63) as usize] as char });
        }
    }
    out
}

fn folder(folder: ThreadFolder) -> &'static str {
    match folder {
        ThreadFolder::Inbox => "inbox", ThreadFolder::Requests => "requests", ThreadFolder::Spam => "spam",
        ThreadFolder::Archived => "archived", ThreadFolder::Hidden => "hidden",
    }
}

fn poll_value(poll: &Poll) -> Value {
    json!({ "id": poll.id, "question": poll.question, "options": poll.options.iter().map(|option| json!({
        "id": option.id, "text": option.text, "votes": option.votes, "mine": option.mine, "voters": option.voters, "voter_ids": option.voter_ids,
    })).collect::<Vec<_>>() })
}

/// The rows of one page of messages, in the order the inbox gives them.
pub(crate) fn message_page(inbox: &Path, account: &str, request: PageRequest<'_>, cursor: Option<&str>, limit: usize) -> Answer {
    let page = reader().conversation_page(inbox, account, request, cursor, limit).map_err(|_| "read")?;
    let rows: Vec<Value> = page.page.received.messages.iter().map(|message| {
        let mut row = json!({
            "id": message.id, "thread": message.thread_id, "sender": message.sender_id, "body": message.body, "at": message.timestamp_ms,
        });
        let mut put = |key: &str, value: Value| { row[key] = value; };
        if let Some(name) = page.names.get(&message.id) { put("sender_name", json!(name)); }
        if let Some(poll) = page.polls.get(&message.id) { put("poll", poll_value(poll)); }
        // An untouched text message has no detail.
        let Some(d) = page.details.get(&message.id) else { return row };
        put("kind", json!(format!("{:?}", d.kind)));
        for (key, on) in [("event", d.event), ("edited", d.edited), ("unsent", d.unsent), ("delivered", d.delivered),
            ("seen", d.seen), ("pinned", d.pinned), ("forwarded", d.forwarded)] {
            if on { put(key, true.into()); }
        }
        if let Some(line) = &d.seen_by { put("seen_by", json!(line)); }
        if !d.readers.is_empty() {
            put("readers", json!(d.readers.iter().map(|r| json!({ "id": r.contact_id, "name": r.name })).collect::<Vec<_>>()));
            put("more_readers", d.more_readers.into());
        }
        let reactions = d.reaction_summary();
        if !reactions.is_empty() { put("reactions", json!(reactions)); }
        if let Some((id, index)) = &d.set { put("set", json!({ "id": id, "index": index })); }
        if let Some(emoji) = &d.my_reaction { put("mine", json!(emoji)); }
        if let Some(r) = &d.reply {
            put("reply", json!({ "id": r.message_id, "name": r.sender_name, "sender": r.sender_id, "excerpt": r.excerpt }));
        }
        if !d.mentions.is_empty() {
            put("mentions", json!(d.mentions));
            put("mentioned", json!(d.mentioned));
        }
        if let Some(card) = &d.card {
            put("card", json!({ "shared": card.shared, "title": card.title, "subtitle": card.subtitle, "url": card.url,
                "host": card.host, "count": card.count, "picture": card.sealed || !card.picture.is_empty() }));
        }
        if let Some(p) = &d.place {
            put("place", json!({ "latitude": f64::from(p.latitude_e7) / 1e7, "longitude": f64::from(p.longitude_e7) / 1e7,
                "name": p.name, "address": p.address, "live": p.live }));
        }
        if let Some(contact) = &d.contact {
            put("contact", json!({ "name": contact.name, "details": contact.details.iter()
                .map(|(mail, value)| json!({ "mail": mail, "value": value })).collect::<Vec<_>>() }));
        }
        if let Some(votes) = &d.poll_votes { put("sealed_poll", poll_value(votes)); }
        if let Some(poll) = &d.poll_text { put("poll_text", json!({ "question": poll.question, "options": poll.options })); }
        if d.earlier > 0 { put("earlier", d.earlier.into()); }
        if let Some(size) = d.hot_emoji_size { put("large", size.into()); }
        row
    }).collect();
    Ok(json!({ "rows": rows, "cursor": page.page.received.next_cursor, "newer": page.page.received.newer_cursor }))
}

fn older(progress: super::history::Progress) -> Answer {
    let super::history::Progress(state, floor_ms) = progress;
    Ok(json!({ "state": state as i32, "floor_ms": floor_ms }))
}

/// A list the connector answers as strings, some of them after a head and then in groups.
fn groups(values: &[String], size: usize) -> Vec<&[String]> { values.chunks_exact(size).collect() }

impl Place<'_> {
    fn shared(&self) -> Result<Arc<Shared>, &'static str> { session(self.session).ok_or("no_session") }

    fn kind(&self) -> i32 {
        // A participant list may be cleared and repopulated in separate chunks.
        let _writer = inbox_write_lock();
        send_kind(self.inbox, self.account, self.thread)
    }

    fn key(&self) -> Result<i64, &'static str> { plain::key(self.thread).ok_or("thread") }

    /// One request down the path this chat sends on.
    fn route(&self, plain: impl FnOnce(&Arc<Shared>, i64) -> Option<u64>, sealed: impl FnOnce(&Arc<Shared>) -> Option<u64>) -> Answer {
        let shared = self.shared()?;
        let request = match self.kind() {
            SEND_PLAIN => plain(&shared, self.key()?),
            SEND_ENCRYPTED => sealed(&shared),
            _ => return Err("read_only"),
        };
        requested(request)
    }

    fn manage(&self, action: Action) -> Answer { requested(self.shared()?.queue_manage(self.thread, action)) }

    fn fetch(&self, message: &str, token: i64, transfer: u64, directory: &Path, room: u64, to: &Path) -> Answer {
        self.fetch_for(message, token, transfer, directory, room, to, true)
    }

    fn fetch_for(&self, message: &str, token: i64, transfer: u64, directory: &Path, room: u64, to: &Path, playback: bool) -> Answer {
        use messenger_e2ee::media::Received;
        if !directory.is_absolute() { return Err("path"); }
        let shared = self.shared()?;
        let progress = transfers::progress(transfer).ok_or("transfer")?;
        match shared.open_attachment(self.thread, message, token, directory, room, &progress).ok_or("fetch")? {
            // iOS plays no Ogg, which is what voice messages from Android are.
            Received::Memory(bytes) if playback && cfg!(target_os = "ios") && bytes.starts_with(b"OggS") => write(to, &caf::from_ogg(&bytes).unwrap_or_else(|| bytes.to_vec())),
            Received::Memory(bytes) => write(to, &bytes),
            Received::File(staged) => {
                std::fs::rename(staged.path(), to).map_err(|_| "store")?;
                staged.keep();
                Ok(json!({}))
            }
        }
    }

    /// The still of a photo, video or sticker: what came with it, else what its message points at.
    fn preview(&self, message: &str, token: i64, to: &Path, local_only: bool) -> Answer {
        let shared = self.shared()?;
        let (kind, encrypted) = shared.attachment_kind(self.thread, message).ok_or("gone")?;
        // A poster or a plain preview may fetch from the network. Only the descriptor thumbnail is local.
        let bytes = if local_only {
            if !encrypted || !matches!(kind, MessageKind::Image | MessageKind::Video | MessageKind::Gif | MessageKind::Sticker | MessageKind::Camera) {
                return Err("none");
            }
            shared.thumbnail(message)
        } else if encrypted {
            let video = matches!(kind, MessageKind::Video | MessageKind::Gif);
            video.then(|| shared.poster(self.thread.to_owned(), message.to_owned())).flatten().or_else(|| shared.thumbnail(message))
        } else {
            shared.plain_preview(self.thread, message, token, messenger_e2ee::media::avatar)
        };
        write(to, &bytes.ok_or("none")?)
    }

    fn parts(&self, message: &str) -> Answer {
        let shared = self.shared()?;
        let (kind, encrypted) = shared.attachment_kind(self.thread, message).ok_or("gone")?;
        let parts: Vec<Value> = shared.parts(self.thread, message).unwrap_or_default().iter()
            .map(|part| json!({ "token": part.token, "kind": format!("{:?}", part.kind), "name": part.filename })).collect();
        let mut out = json!({ "kind": format!("{kind:?}"), "encrypted": encrypted, "parts": parts });
        if encrypted {
            out["size"] = shared.media_size(message).unwrap_or(0).into();
            match kind {
                MessageKind::Video | MessageKind::Gif => {
                    out["gif"] = shared.gif_playback(message).into();
                    out["seconds"] = shared.video_seconds(message).unwrap_or(0).into();
                }
                MessageKind::Voice | MessageKind::Audio => {
                    if let Some(shape) = shared.voice_shape(message)
                        && let Some((seconds, bars)) = shape.split_first_chunk::<4>() {
                        out["seconds"] = u32::from_be_bytes(*seconds).into();
                        out["bars"] = json!(bars);
                    }
                }
                _ => {}
            }
        } else if kind == MessageKind::Video {
            out["seconds"] = lock(&shared.pictures).attachments.video_seconds(self.thread, message).unwrap_or(0).into();
        }
        Ok(out)
    }

    /// A person's or a chat's picture. A link the server no longer takes is forgotten.
    fn picture(&self, key: &str, to: &Path) -> Answer {
        use messenger_e2ee::media::{Fetched, avatar_fetch};
        let shared = self.shared()?;
        let url = lock(&shared.pictures).named(key).ok_or("none")?.clone();
        match avatar_fetch(&url) {
            Fetched::Image(bytes) => {
                if lock(&shared.pictures).named(key) != Some(&url) { return Err("changed"); }
                write(to, &bytes)
            }
            Fetched::Expired => {
                lock(&shared.pictures).expire(&url);
                lock(&shared.status).appearance += 1;
                Err("expired")
            }
            Fetched::Failed => Err("fetch"),
        }
    }

    fn info(&self) -> Answer {
        let info = {
            let _writer = inbox_write_lock();
            reader().chat_info(self.inbox, self.account, self.thread).map_err(|_| "read")?.ok_or("gone")?
        };
        let mut out = json!({
            "encrypted": info.encrypted, "group": matches!(info.kind, 2 | 16), "kind": info.kind, "member": info.member, "listed": info.listed, "name": info.name,
            "mute_until_ms": info.mute_until_ms, "folder": folder(info.folder), "peer": info.peer, "blocked": info.blocked,
            "restricted": info.restricted, "admin": info.admin, "invite": info.invite, "approval": info.approval,
            "disappearing": info.disappearing, "timer": super::expiry::chat_setting(self.inbox, self.account, self.thread),
            "sealed_settings": super::manage::sealed_settings(&info),
            "members": info.members.iter().map(|m| json!({ "id": m.contact_id, "name": m.name, "nickname": m.nickname, "admin": m.admin })).collect::<Vec<_>>(),
        });
        let goes_on = info.call.filter(|call| pinned_chats::now_ms() - call.at_ms < CALL_LASTS);
        out["call"] = json!(goes_on.map(|call| if call.video { "video" } else { "audio" }));
        out["send_kind"] = self.kind().into();
        out["receipts_off"] = activity::receipts_off(self.inbox, self.account, self.thread).unwrap_or(false).into();
        out["removal"] = {
            let _writer = inbox_write_lock();
            removals::removal_kind(self.inbox, self.account, self.thread)
        }.into();
        if let Some(look) = self.look() { out["look"] = look; }
        Ok(out)
    }

    /// The quick reaction, colour and theme of the chat, for a session that knows them.
    fn look(&self) -> Option<Value> {
        let shared = session(self.session)?;
        let key = plain::key(self.thread)?;
        let themes = lock(&shared.themes);
        Some(json!({ "emoji": themes.emoji.get(&key), "color": themes.bubble(key), "theme": themes.theme_id(key) }))
    }

    fn send_file(&self, file: Outgoing) -> Answer {
        self.send_file_marked(file, false, None)
    }

    fn send_file_marked(&self, file: Outgoing, forwarded: bool, encrypted: Option<bool>) -> Answer {
        use messenger_e2ee::media::{MAX_BYTES, Upload, kind_for, mp4_seconds};
        use messenger_protocol::e2ee_message::MediaKind;
        let shared = self.shared()?;
        let Outgoing { path, name, mime, caption, width, height, thumbnail, shape, voice, gif, sticker, once, reply, set } = file;
        if encrypted.is_some() && (once || reply.is_some() || set.is_some()) { return Err("file"); }
        // Sticker files are picks for encrypted chats. Plain picks retain their catalog/copy routes.
        // A queued pick must never turn into an unencrypted attachment after a route change.
        if sticker && self.kind() != SEND_ENCRYPTED { return Err("read_only"); }
        let expected = encrypted.map(|encrypted| if encrypted { SEND_ENCRYPTED } else { SEND_PLAIN });
        if expected.is_some_and(|expected| self.kind() != expected) { return Err("read_only"); }
        // A forward keeps the selected route through disk I/O. Its worker checks the destination again.
        let kind = || expected.unwrap_or_else(|| self.kind());
        let pictured = matches!(mime.as_str(), "image/jpeg" | "image/webp" | "image/png" | "image/gif" | "video/mp4");
        if !shared.sending_allowed() || name.is_empty() || name.len() > 512 || name.chars().any(char::is_control)
            || mime.len() > 128 || !mime.is_ascii() || width > 32_768 || height > 32_768 || shape.len() > 257
            || !caption.is_empty() && (caption.len() > MAX_TEXT_BYTES || caption.trim().is_empty() || sticker || voice || !pictured) {
            return Err("file");
        }
        let set = match set {
            Some(set) => Some(messenger_protocol::e2ee_message::PhotoSet::new(&set.id, set.size, set.index).ok_or("file")?),
            None => None,
        };
        let source = std::fs::File::open(&path).map_err(|_| "file")?;
        let length = source.metadata().map_err(|_| "file")?.len();
        let small = length <= MAX_BYTES as u64;
        let bytes = if small { Zeroizing::new(std::fs::read(&path).map_err(|_| "file")?) } else { Zeroizing::default() };
        if kind() == SEND_PLAIN {
            // Never sent as an ordinary attachment in its place.
            if sticker { return Err("read_only"); }
            if once || gif || set.is_some() && !pictured { return Err("file"); }
            let large = (!small).then(|| plain::Large { source: Box::new(source), length, progress: Arc::default() });
            return requested(shared.queue_plain_part(self.thread, plain::File { name, mime, caption, voice_note: voice, bytes, large }, reply, set));
        }
        if kind() != SEND_ENCRYPTED { return Err("read_only"); }
        let kind = kind_for(&mime, sticker, gif, voice).ok_or("file")?;
        let seconds = if kind == MediaKind::Video {
            mp4_seconds(length, |at, buffer| super::transfers::read_exact_at(&source, buffer, at))
        } else { 0 };
        // For audio: what it sounds like, in the place of a small picture.
        let thumbnail = match (&shape[..], thumbnail) {
            ([length, bars @ ..], _) if voice => {
                let mut out = length.to_be_bytes().to_vec();
                out.extend(bars.iter().map(|bar| (*bar).min(100) as u8));
                out
            }
            (_, Some(path)) => std::fs::read(path).ok().filter(|small| small.len() <= 32_768).unwrap_or_default(),
            _ => Vec::new(),
        };
        let meta = Upload { kind, name, mime, width, height, thumbnail: Zeroizing::new(thumbnail), bytes, seconds, gif, voice_note: voice, view_once: once, set };
        if sticker && self.kind() != SEND_ENCRYPTED { return Err("read_only"); }
        if small {
            return requested(match reply {
                Some(target) => shared.enqueue_reply(self.thread, &caption, meta, target),
                None => shared.enqueue(self.thread, &caption, Some(meta), forwarded),
            });
        }
        if gif || sticker { return Err("too_large"); }
        let directory = path.parent().ok_or("path")?.to_owned();
        requested(shared.queue_e2ee_large(self.thread, &caption, crate::e2ee_connector::LargeFile { meta, source: Box::new(source), length, directory, reply, forwarded }))
    }

    /// Check the saved original again, including before a fallback or a raw fetch. Never export once-only media.
    fn forward_source(&self, source: &str, message: &str) -> Answer {
        let _writer = inbox_write_lock();
        let mut reader = reader();
        let page = reader.conversation_page(self.inbox, self.account, PageRequest::FromMessage { thread: source, id: message }, None, 1).map_err(|_| "read")?;
        let original = page.page.received.messages.iter().find(|row| row.id == message && row.thread_id == source).ok_or("gone")?;
        let details = reader.message_details(self.inbox, self.account, &[message.to_owned()]).map_err(|_| "read")?;
        let detail = details.get(message);
        let kind = detail.map_or(MessageKind::Text, |detail| detail.kind);
        if detail.is_some_and(|detail| detail.unsent || detail.event) || matches!(kind,
            MessageKind::ViewOnce | MessageKind::OncePhoto | MessageKind::OnceVideo | MessageKind::ReplayPhoto | MessageKind::ReplayVideo
            | MessageKind::ViewedPhoto | MessageKind::ViewedVideo) { return Err("forward"); }
        let info = reader.chat_info(self.inbox, self.account, source).map_err(|_| "read")?.ok_or("gone")?;
        Ok(json!({ "encrypted": info.encrypted, "kind": format!("{kind:?}"), "body": original.body }))
    }

    /// Sharing from another app has no original and must not acquire forwarded attribution.
    fn forward_original(&self, source: Option<&str>, message: Option<&str>) -> Result<bool, &'static str> {
        match (source, message) {
            (Some(source), Some(message)) => { self.forward_source(source, message)?; Ok(true) }
            (None, None) => Ok(false),
            _ => Err("forward"),
        }
    }

    fn text(&self, text: &str, reply: Option<&str>, mentions: &[Mention]) -> Answer {
        if mentions.is_empty() {
            return self.route(|shared, key| match reply {
                Some(target) => shared.queue_message(key, text, Some(target)),
                None => shared.queue_text(key, text),
            }, |shared| match reply {
                Some(target) => shared.queue_e2ee_reply(self.thread, target, text),
                None => shared.queue_e2ee_text(self.thread, text),
            });
        }
        if mentions.len() > MAX_MENTIONS { return Err("mentions"); }
        let people: Vec<String> = mentions.iter().map(|m| m.person.clone()).collect();
        let spans: Vec<i32> = mentions.iter().flat_map(|m| [m.at, m.length]).collect();
        let found = || plain::java_mentions(self.key().ok()?, &people, &spans);
        self.route(|shared, key| shared.queue_mention(key, text, reply, found()?),
            |shared| shared.queue_e2ee_mention(self.thread, reply, text, found()?))
    }

    /// A text with the card of its link, or without what of it cannot be sent.
    fn linked(&self, text: &str, reply: Option<String>, card: &LinkCard) -> Answer {
        let Some(made) = link_preview::card(text, &card.matched, &card.url, &card.title, &card.description) else { return self.text(text, reply.as_deref(), &[]) };
        let picture = card.picture.as_ref().and_then(|path| std::fs::read(path).ok()).unwrap_or_default();
        requested(self.shared()?.queue_e2ee_linked(self.thread, text, link_preview::linked(made, Zeroizing::new(picture), card.width, card.height, reply)))
    }

    fn remove(&self, message: &str) -> Answer {
        let session = session(self.session);
        let kind = {
            let _writer = inbox_write_lock();
            removals::removal_kind(self.inbox, self.account, self.thread)
        };
        match kind {
            removals::REMOVAL_ACCOUNT => requested(session.ok_or("no_session")?.queue_remove(self.thread, message)),
            removals::REMOVAL_DEVICE => match removals::remove_sealed(session.as_deref(), self.inbox, self.account, self.thread, message, true) {
                removals::SEALED_NOTHING => Err("refused"),
                told => Ok(json!({ "told": told > 0 })),
            },
            _ => Err("refused"),
        }
    }

    /// What someone types, who is active and how the chats look, for one look at the session.
    fn now(&self) -> Answer {
        let shared = self.shared()?;
        let typing: Vec<Value> = shared.typing_threads().into_iter()
            .map(|thread| { let names = shared.typing_now(&thread).unwrap_or_default(); json!({ "thread": thread, "names": names }) }).collect();
        let active: Vec<Value> = groups(&shared.presence_snapshot(), 3).into_iter()
            .map(|three| json!({ "id": three[0], "until_ms": three[1].parse::<i64>().unwrap_or(0), "last_ms": three[2].parse::<i64>().unwrap_or(0) })).collect();
        Ok(json!({ "typing": typing, "active": active, "pin_refused": shared.take_chat_pin_refusal() }))
    }
}

fn requested(request: Option<u64>) -> Answer { request.map(|request| json!({ "request": request })).ok_or("refused") }

/// Naming is thread-local and lasts for exactly this text, including an early refusal or unwind.
/// An unused ID must never be inherited by an edit, attachment, or another app question on this worker.
fn named_text(id: Option<&str>, send: impl FnOnce() -> Answer) -> Answer {
    struct Clear;
    impl Drop for Clear { fn drop(&mut self) { name_next_send(None); } }
    let _clear = Clear;
    name_next_send(None);
    let id = id.map(|text| text.parse::<i64>().ok()
        .filter(|id| *id > 0 && id.to_string() == text).ok_or("send_id")).transpose()?;
    name_next_send(id);
    send()
}

fn done(outcome: i32) -> Answer { Ok(json!({ "done": outcome })) }

fn lines(found: Option<Vec<String>>) -> Answer { Ok(json!({ "lines": found.ok_or("fetch")? })) }

fn pairs(found: Vec<(String, String)>) -> Answer {
    Ok(json!({ "people": found.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>() }))
}

pub(crate) fn run(place: &Place<'_>, ask: Ask) -> Answer {
    let (inbox, account, thread) = (place.inbox, place.account, place.thread);
    let session_now = || session(place.session);
    match ask {
        Ask::Search { query, cursor, limit } => {
            let request = if thread.is_empty() { PageRequest::Search(&query) } else { PageRequest::ThreadSearch { thread, query: &query } };
            message_page(inbox, account, request, cursor.as_deref(), limit)
        }
        Ask::From { message, limit } => message_page(inbox, account, PageRequest::FromMessage { thread, id: &message }, None, limit),
        Ask::Newer { cursor, limit } => message_page(inbox, account, PageRequest::Newer(thread), Some(&cursor), limit),
        Ask::Heading {} => Ok(json!({ "title": reader().chat_heading(inbox, account, thread).map_err(|_| "read")? })),
        Ask::Info {} => place.info(),
        Ask::Look {} => Ok(json!({ "look": place.look() })),
        Ask::Pins {} => {
            let pins = reader().pins(inbox, account, thread).map_err(|_| "read")?;
            let shared = place.shared().ok();
            if let Some(shared) = shared.as_ref().filter(|_| pins.iter().any(|pin| pin.message.is_none())) { shared.ask_new_pins(thread); }
            Ok(json!({ "coming": shared.is_some_and(|shared| shared.pins_loading(thread)), "rows": pins.iter().map(|pin| json!({ "id": pin.message_id, "message": pin.message.as_ref().map(|m| json!({
                "sender": m.sender_id, "sender_name": m.sender_name, "body": m.body, "kind": format!("{:?}", m.kind), "at": m.timestamp_ms,
            })) })).collect::<Vec<_>>() }))
        }
        Ask::Find { message } => Ok(json!({ "state": if place.shared()?.ask_message(thread, &message) { 0 } else { 2 } })),
        Ask::Found { message } => Ok(json!({ "state": match place.shared()?.message_found(&message) { None => 0, Some(true) => 1, Some(false) => 2 } })),
        Ask::Edges { at_ms } => {
            let (from_ms, to_ms) = reader().history_edges(inbox, account, thread, at_ms).map_err(|_| "read")?;
            Ok(json!({ "from_ms": from_ms, "to_ms": to_ms }))
        }
        Ask::Around { top_ms, at_ms, bottom_ms } => {
            let shared = place.shared()?;
            if at_ms > 0 { shared.ask_around(thread, top_ms, at_ms, bottom_ms, Instant::now()); }
            let (state, from_ms, to_ms) = shared.around_state(thread);
            Ok(json!({ "state": state as i32, "from_ms": from_ms, "to_ms": to_ms }))
        }
        Ask::ReactionPeople { message, after } => {
            let people = reader().reaction_people(inbox, account, thread, &message, after.as_deref(), None).map_err(|_| "read")?;
            Ok(json!({ "people": people.iter().map(|p| json!({ "id": p.id, "name": p.name, "emoji": p.emoji })).collect::<Vec<_>>() }))
        }
        Ask::Earlier { message } => {
            let texts = reader().earlier_texts(inbox, account, thread, &message).map_err(|_| "read")?;
            Ok(json!({ "texts": texts.iter().map(|t| json!({ "text": t.body, "replaced_ms": t.replaced_ms })).collect::<Vec<_>>() }))
        }
        Ask::Gallery { tab, cursor, limit } => {
            let page = reader().gallery(inbox, account, thread, GalleryTab::from_code(tab).ok_or("question")?, cursor.as_deref(), limit).map_err(|_| "read")?;
            Ok(json!({ "encrypted": page.encrypted, "cursor": page.next_cursor, "rows": page.items.iter().map(|item| json!({
                "id": item.id, "thread": thread, "sender": item.sender_id, "body": item.body, "at": item.timestamp_ms, "kind": format!("{:?}", item.kind),
            })).collect::<Vec<_>>() }))
        }
        Ask::Older { shown_ms } => {
            let shared = place.shared()?;
            older(if place.kind() == SEND_PLAIN { shared.ask_older(thread, shown_ms, Instant::now()) } else { shared.ask_sealed(thread, shown_ms, Instant::now()) })
        }
        Ask::OlderState {} => {
            let shared = place.shared()?;
            older(if place.kind() == SEND_PLAIN { shared.older_state(thread) } else { shared.sealed_state(thread) })
        }
        Ask::OlderChats { shown_ms } => Ok(json!({ "state": place.shared()?.ask_older_chats(shown_ms, Instant::now()) as i32 })),
        Ask::Peer {} => serde_json::from_str(&crate::call_target::target_json(inbox, account, thread)).map_err(|_| "read"),
        Ask::TookCall { token, declined } => {
            let token = u64::from_str_radix(&token, 16).map_err(|_| "question")?;
            let shared = place.shared()?;
            if declined { shared.declined_call(token); } else { shared.took_call(token); }
            Ok(json!({}))
        }
        Ask::Keys { key, members } => {
            let key = crate::app_bridge::unhex(&key).ok_or("key")?;
            let values = crate::compare_keys::keys(inbox.parent().ok_or("path")?, account, &key, &members).ok_or("read")?;
            let (own, others) = values.split_first().ok_or("read")?;
            Ok(json!({ "own": own, "others": groups(others, 3).into_iter().map(|k| json!({ "person": k[0], "device": k[1], "key": k[2] })).collect::<Vec<_>>() }))
        }

        Ask::Sending { allowed } => {
            let shared = place.shared()?;
            shared.set_sending_allowed(allowed);
            Ok(json!({ "allowed": shared.sending_allowed() }))
        }
        Ask::NewSendId {} => Ok(json!({ "id": new_send_id().ok_or("send_id")?.to_string() })),
        Ask::Text { text, reply, mentions, card, send_id } => named_text(send_id.as_deref(), || {
            if let Some(card) = card.filter(|_| mentions.is_empty() && place.kind() == SEND_ENCRYPTED) {
                place.linked(&text, reply, &card)
            } else { place.text(&text, reply.as_deref(), &mentions) }
        }),
        Ask::LinkCard { link } => {
            let (card, picture) = link_preview::read(&link, messenger_e2ee::link_page::read).ok_or("none")?;
            Ok(json!({ "url": card.url, "host": card.host, "title": card.title, "description": card.subtitle, "picture": picture }))
        }
        Ask::LinkPicture { url, to } => write(&to, &messenger_e2ee::link_page::picture(&url).ok_or("none")?),
        Ask::LargeEmoji { emoji, size, send_id } => named_text(send_id.as_deref(), || place.route(
            |shared, key| shared.queue_large(key, &emoji, size), |shared| shared.queue_e2ee_text(thread, &emoji))),
        Ask::React { message, emoji } => place.route(|shared, _| shared.queue_plain_reaction(thread, &message, &emoji),
            |shared| shared.queue_e2ee_reaction(thread, &message, &emoji)),
        Ask::Edit { message, text } => place.route(|shared, _| shared.queue_modify(thread, &message, Some(&text)),
            |shared| shared.queue_e2ee_edit(thread, &message, &text)),
        Ask::Unsend { message } => place.route(|shared, _| shared.queue_modify(thread, &message, None),
            |shared| shared.queue_e2ee_unsend(thread, &message)),
        Ask::Bump { message } => place.route(|_, _| None, |shared| shared.queue_e2ee_bump(thread, &message)),
        Ask::Location { latitude, longitude, reply } => place.route(|_, _| None, |shared| shared.queue_e2ee_location(thread, latitude, longitude, reply)),
        Ask::Timer { seconds } => place.route(|_, _| None, |shared| shared.queue_e2ee_timer(thread, seconds)),
        Ask::File { file } => place.send_file(file),
        Ask::ForwardSource { source, message } => place.forward_source(&source, &message),
        Ask::Forward { source, message } => {
            let shared = place.shared()?;
            if place.kind() != SEND_PLAIN { return Err("read_only"); }
            if place.forward_source(&source, &message)?["encrypted"] != false { return Err("forward"); }
            requested(shared.queue_forward(thread, &message))
        }
        Ask::ForwardText { source, message, text, encrypted } => {
            let shared = place.shared()?;
            let forwarded = place.forward_original(source.as_deref(), message.as_deref())?;
            if place.kind() != if encrypted { SEND_ENCRYPTED } else { SEND_PLAIN } { return Err("read_only"); }
            requested(if encrypted { shared.enqueue(thread, &text, None, forwarded) } else { shared.queue_text(place.key()?, &text) })
        }
        Ask::ForwardFile { source, message, file, encrypted } => {
            place.shared()?;
            let forwarded = place.forward_original(source.as_deref(), message.as_deref())?;
            place.send_file_marked(file, forwarded, Some(encrypted))
        }
        Ask::CopySticker { source, message, reply } => {
            let shared = place.shared()?;
            let sticker = shared.sticker(&source, &message).ok_or("none")?;
            requested(shared.queue_sticker(thread, &source, &message, sticker, reply))
        }
        Ask::ListedSticker { sticker, reply } => requested(place.shared()?.queue_listed_sticker(thread, sticker, reply)),
        Ask::UploadProgress { request } => {
            let progress = place.shared()?.upload_progress(request);
            Ok(json!({ "done": progress.map(|p| p.0), "total": progress.map(|p| p.1) }))
        }
        Ask::CancelUpload { request } => Ok(json!({ "cancelled": place.shared()?.cancel_upload(request) })),
        Ask::SettleSet { set, send } => { place.shared()?.settle_set(set, send); Ok(json!({})) }
        Ask::SavedAs { requests } => {
            let shared = place.shared()?;
            let saved: serde_json::Map<String, Value> = requests.into_iter()
                .filter_map(|request| Some((request.to_string(), shared.saved_as(request)?.into()))).collect();
            Ok(json!({ "saved": saved }))
        }
        Ask::Composing { active } => { place.shared()?.composing(thread.to_owned(), place.kind(), active, Instant::now()); Ok(json!({})) }

        Ask::Remove { message } => place.remove(&message),
        Ask::DeleteSealed {} => match removals::delete_sealed(session_now().as_deref(), inbox, account, thread, true) {
            removals::SEALED_NOTHING => Err("refused"),
            told => Ok(json!({ "told": told > 0 })),
        },
        Ask::Unread { unread } => Ok(json!({ "newest": activity::mark_unread(inbox, account, thread, unread).ok_or("store")? })),
        Ask::PinChat { pin } => {
            pinned_chats::choose(session_now().as_deref(), inbox, account, thread, pin, pinned_chats::now_ms()).then(|| json!({})).ok_or("store")
        }
        Ask::Opened {} => Ok(json!({ "changed": activity::clear_mark_on_open(inbox, account, thread) })),
        Ask::Receipts { off } => {
            if let Some(off) = off && !activity::set_receipts_off(inbox, account, thread, off) { return Err("store"); }
            Ok(json!({ "off": activity::receipts_off(inbox, account, thread).ok_or("read")? }))
        }

        Ask::Rename { name } => place.manage(Action::Rename(Zeroizing::new(name))),
        Ask::Nickname { person, name } => place.manage(Action::Nickname { contact: person, name: Zeroizing::new(name) }),
        Ask::QuickEmoji { emoji } => place.manage(Action::QuickEmoji(emoji)),
        Ask::Theme { theme } => place.manage(Action::Theme(theme)),
        Ask::Photo { path } => {
            let limit = messenger_protocol::web_session::upload::MAX_UPLOAD_BYTES as u64;
            if !std::fs::metadata(&path).is_ok_and(|data| (1..=limit).contains(&data.len())) { return Err("file"); }
            requested(place.shared()?.queue_photo(thread, Zeroizing::new(std::fs::read(path).map_err(|_| "file")?)))
        }
        Ask::AddPeople { people } => place.manage(Action::Add(people)),
        Ask::RemovePerson { person } => place.manage(Action::Remove(person)),
        Ask::Admin { person, admin } => place.manage(Action::Admin { contact: person, admin }),
        Ask::Approval { on } => place.manage(Action::Approval { on }),
        Ask::ResetInvite {} => place.manage(Action::ResetInvite),
        Ask::Leave {} => place.manage(Action::Leave),
        Ask::DeleteChat {} => place.manage(Action::Delete),
        Ask::Archive { archive } => place.manage(if archive { Action::Archive } else { Action::Unarchive }),
        Ask::MarkUnread {} => place.manage(Action::MarkUnread),
        Ask::Mute { until_ms } => place.manage(Action::Mute(until_ms)),
        Ask::Accept {} => place.manage(Action::Accept),
        // The person is filled in when queued.
        Ask::Block { block } => place.manage(Action::Block { block, contact: 0 }),
        Ask::Restrict { restrict } => place.manage(Action::Restrict { restrict, contact: 0 }),
        Ask::Pin { message, pin } => place.manage(Action::Pin { message, pinned: pin }),
        Ask::ShareContact { person } => place.manage(Action::ShareContact { contact: person }),
        Ask::Unblock { person } => requested(place.shared()?.queue_unblock(person)),
        Ask::BlockPerson { person } => requested(place.shared()?.queue_block(person)),
        Ask::Unrestrict { person } => requested(place.shared()?.queue_unrestrict(person)),
        Ask::NewGroup { people } => requested(place.shared()?.queue_group(people)),
        Ask::ManageState { request } => Ok(json!({ "state": place.shared()?.manage_state(request) })),
        Ask::CreatedGroup { request } => Ok(json!({ "thread": place.shared()?.created_group(request) })),

        Ask::Vote { poll, options } => requested(place.shared()?.queue_vote(thread, poll, options)),
        Ask::NewPoll { question, options } => requested(place.shared()?.queue_poll(thread, &question, &options)),
        Ask::AddOption { poll, option } => requested(place.shared()?.queue_poll_option(thread, poll, &option)),
        Ask::PollState { request } => Ok(json!({ "state": place.shared()?.poll_state(request) })),
        Ask::Join { hash } => requested(place.shared()?.queue_join(&hash)),
        Ask::JoinState { request } => Ok(json!({ "state": place.shared()?.join_state(request) })),
        Ask::Joined { hash } => Ok(json!({ "thread": join::saved_join(inbox, account, &hash) })),

        Ask::Parts { message } => place.parts(&message),
        Ask::PhotoSavable { message, since_ms } => Ok(json!({
            "savable": reader().photo_savable(inbox, account, thread, &message, since_ms).map_err(|_| "read")?,
        })),
        Ask::Preview { message, token, to, local_only } => place.preview(&message, token, &to, local_only),
        Ask::Fetch { message, token, transfer, directory, room, to } => place.fetch(&message, token, transfer, &directory, room, &to),
        Ask::ForwardFetch { message, token, transfer, directory, room, to } => {
            place.shared()?;
            place.forward_source(thread, &message)?;
            let answer = place.fetch_for(&message, token, transfer, &directory, room, &to, false)?;
            if let Err(error) = place.forward_source(thread, &message) { let _ = std::fs::remove_file(&to); return Err(error); }
            Ok(answer)
        }
        Ask::BeginTransfer {} => match transfers::begin() { 0 => Err("busy"), transfer => Ok(json!({ "transfer": transfer })) },
        Ask::TransferProgress { transfer } => {
            let (done, total) = transfers::progress(transfer).ok_or("transfer")?.read();
            Ok(json!({ "done": done, "total": total }))
        }
        Ask::CancelTransfer { transfer } => { if let Some(progress) = transfers::progress(transfer) { progress.cancel(); } Ok(json!({})) }
        Ask::EndTransfer { transfer } => Ok(json!({ "why": transfers::end(transfer) })),
        Ask::VideoPiece { message, token, index } => {
            let size = messenger_e2ee::media::VIDEO_PIECE;
            if u64::from(index) * size as u64 >= messenger_e2ee::media::MAX_LARGE_BYTES as u64 { return Err("piece"); }
            let shared = place.shared()?;
            if !matches!(shared.attachment_kind(thread, &message), Some((MessageKind::Video, _))) { return Err("piece"); }
            let bytes = shared.video_piece(thread, &message, token, index).ok_or("piece")?;
            place.shared()?;
            let (length, content) = bytes.split_at_checked(4).ok_or("piece")?;
            let total = u32::from_be_bytes(length.try_into().map_err(|_| "piece")?);
            if content.is_empty() || content.len() > size { return Err("piece"); }
            Ok(json!({ "total": total, "size": size, "bytes": base64(content).as_str() }))
        }
        Ask::ViewOnce { message } => {
            let bytes = place.shared()?.fetch_view_once(thread.to_owned(), message, |host, kind, payload| {
                host.download_up_to(kind, payload, messenger_e2ee::media::MAX_ONCE_BYTES).map(Zeroizing::new)
            }).ok_or("fetch")?;
            Ok(json!({ "bytes": base64(&bytes).as_str() }))
        }
        Ask::OpenViewOnce { message } => {
            let shared = place.shared()?;
            let mut store = {
                let _writer = inbox_write_lock();
                InboxStore::open_existing(inbox, account).map_err(|_| "store")?
            };
            Ok(json!({ "open": shared.open_view_once(&mut store, account, thread, &message) }))
        }
        Ask::Picture { key, to } => place.picture(&key, &to),
        Ask::PictureVersions { keys } => {
            let shared = place.shared()?;
            let pictures = lock(&shared.pictures);
            // As text: a JSON number would lose its low digits in some readers.
            let versions: serde_json::Map<String, Value> = keys.into_iter()
                .filter_map(|key| match pictures.version(&key) { 0 => None, version => Some((key, version.to_string().into())) }).collect();
            Ok(json!({ "versions": versions }))
        }
        Ask::CardPicture { message, to } => {
            let shared = place.shared()?;
            let bytes = shared.card_picture(thread, &message, messenger_e2ee::media::avatar,
                || shared.download(thread.to_owned(), message.clone()).or_else(|| shared.thumbnail(&message))).ok_or("fetch")?;
            write(&to, &bytes)
        }

        Ask::Suggested { members, limit } => {
            let people = reader().suggested_people(inbox, account, members, limit).map_err(|_| "read")?;
            Ok(json!({ "people": people.iter().map(|p| json!({ "id": p.user_id, "name": p.name, "thread": p.thread })).collect::<Vec<_>>() }))
        }
        Ask::Person { person } => {
            let found = reader().person(inbox, account, &person).map_err(|_| "read")?;
            Ok(json!({ "name": found.name, "blocked": found.blocked,
                "groups": found.groups.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>() }))
        }
        Ask::SavedPeople {} => { let _writer = inbox_write_lock(); pairs(reader().saved_people(inbox, account).map_err(|_| "read")?) }
        Ask::Blocked {} => { let _writer = inbox_write_lock(); pairs(reader().blocked_people(inbox, account).map_err(|_| "read")?) }
        Ask::BlockedByServer {} => {
            let found = place.shared()?.fetch_blocked().ok_or("fetch")?;
            pairs(groups(&found, 2).into_iter().map(|two| (two[0].clone(), two[1].clone())).collect())
        }
        Ask::Restricted {} => {
            let _writer = inbox_write_lock();
            let found = reader().restricted_people(inbox, account).map_err(|_| "read")?;
            Ok(json!({ "people": found.iter().map(|p| json!({ "id": p.contact_id, "name": p.name, "thread": p.thread_id })).collect::<Vec<_>>() }))
        }
        Ask::Me {} => {
            let mut reader = self::reader();
            Ok(json!({ "name": reader.account_name(inbox, account).map_err(|_| "read")?,
                "username": reader.username_of(inbox, account, account).map_err(|_| "read")? }))
        }
        Ask::FindPeople { query } => Ok(json!({ "search": place.shared()?.queue_search(&query).ok_or("refused")? })),
        Ask::FoundPeople { search } => {
            let Some(found) = place.shared()?.search_result(search) else { return Ok(json!({ "state": "pending" })) };
            let (state, rows) = found.split_first().ok_or("internal")?;
            Ok(json!({ "state": state, "people": groups(rows, 4).into_iter().map(|p| json!({
                "id": p[0], "name": p[1], "context": p[2], "thread": Some(&p[3]).filter(|chat| !chat.is_empty()),
            })).collect::<Vec<_>>() }))
        }
        Ask::NewChat { search, person } => requested(place.shared()?.queue_create(search, plain::key(&person).ok_or("person")?)),
        Ask::NewChatState { request } => Ok(json!({ "state": place.shared()?.create_state(request) })),
        Ask::ChatWith { person } => {
            let _writer = inbox_write_lock();
            let store = InboxStore::open_existing(inbox, account).map_err(|_| "read")?;
            Ok(json!({ "thread": people::existing_chat(&store, account, &person) }))
        }
        Ask::UsernameChat { username } => Ok(json!({ "thread": reader().chat_for_username(inbox, account, &username).map_err(|_| "read")? })),
        Ask::SearchServer { query } => Ok(json!({ "search": place.shared()?.queue_message_search(thread, &query).ok_or("refused")? })),
        Ask::SearchServerResult { search } => {
            let Some(found) = place.shared()?.message_search_result(search) else { return Ok(json!({ "state": "pending" })) };
            let rows = groups(found.get(2..).unwrap_or_default(), 5);
            // One chat was searched: its messages. All were: the chats, each with a number of matches.
            let rows: Vec<Value> = rows.into_iter().map(|r| if thread.is_empty() {
                json!({ "thread": r[0], "at": r[1].parse::<i64>().unwrap_or(0), "name": r[2], "text": r[3], "count": r[4].parse::<i64>().unwrap_or(0) })
            } else {
                json!({ "id": r[0], "at": r[1].parse::<i64>().unwrap_or(0), "name": r[2], "text": r[3], "saved": r[4] == "1" })
            }).collect();
            Ok(json!({ "state": found.first(), "more": found.get(1).is_some_and(|more| more == "1"), "rows": rows }))
        }
        Ask::SearchServerMore { search } => Ok(json!({ "started": place.shared()?.queue_message_search_more(search) })),
        Ask::SearchServerClose { search } => { if let Some(shared) = session_now() { shared.close_message_search(search); } Ok(json!({})) }
        Ask::MediaServer {} => Ok(json!({ "visit": place.shared()?.open_shared_media(thread).ok_or("refused")? })),
        Ask::MediaServerMore { visit, list } => Ok(json!({ "started": place.shared()?.queue_shared_media(visit, list) })),
        Ask::MediaServerResult { visit, list } => {
            let found = place.shared()?.shared_media_result(visit, list);
            Ok(json!({ "state": found.first(), "more": found.get(1).is_some_and(|more| more == "1"),
                "rows": groups(found.get(4..).unwrap_or_default(), 6).into_iter().map(|r| json!({
                    "id": r[0], "thread": thread, "at": r[1].parse::<i64>().unwrap_or(0),
                    "kind": r[2].parse().ok().and_then(MessageKind::from_code).map(|kind| format!("{kind:?}")), "saved": r[3] == "1", "name": r[4], "url": r[5],
                })).collect::<Vec<_>>() }))
        }
        Ask::MediaServerClose { visit } => { if let Some(shared) = session_now() { shared.close_shared_media(visit); } Ok(json!({})) }

        Ask::StickerTray { more } => lines(place.shared()?.sticker_tray(more)),
        Ask::StickerPack { pack, more } => lines(place.shared()?.sticker_pack(pack, more)),
        Ask::StickerSearch { query } => lines(place.shared()?.search_stickers(&query)),
        Ask::StickerPicture { sticker, moving, to } => {
            let shared = place.shared()?;
            let address = if moving { shared.moving_sticker_address(sticker) } else { shared.sticker_address(sticker) }.ok_or("none")?;
            write(&to, &messenger_e2ee::media::avatar(&address).ok_or("fetch")?)
        }
        Ask::StickerFile { message, to } => {
            if !to.is_absolute() { return Err("path"); }
            let shared = place.shared()?;
            let (kind, encrypted) = shared.attachment_kind(thread, &message).ok_or("gone")?;
            if kind != MessageKind::Sticker { return Err("sticker"); }
            let bytes = if encrypted { shared.download(thread.to_owned(), message.clone()) } else {
                shared.plain_bytes(thread, &message, kind, None, messenger_e2ee::media::plain_attachment)
            }.ok_or("fetch")?;
            if bytes.is_empty() || bytes.len() > messenger_e2ee::media::MAX_BYTES { return Err("file"); }
            // The message and live handle may have disappeared during the download.
            place.shared()?;
            if shared.attachment_kind(thread, &message) != Some((kind, encrypted)) { return Err("gone"); }
            write(&to, &bytes)
        }
        Ask::StickerRecents { catalog_only, favorites } => {
            let found = reader().sticker_refs(inbox, account, catalog_only, &favorites).map_err(|_| "read")?;
            Ok(json!({ "rows": found.iter().map(|s| json!({ "thread": s.thread, "id": s.id, "encrypted": s.encrypted, "at": s.time })).collect::<Vec<_>>() }))
        }
        Ask::GifSearch { query } => lines(place.shared()?.search_gifs(&query)),
        Ask::GifPreview { gif, to } => write(&to, &place.shared()?.gif_preview(gif).ok_or("fetch")?),
        Ask::GifFile { gif, video, to } => write(&to, &place.shared()?.gif_file(gif, video).ok_or("fetch")?),
        Ask::Themes { refresh } => {
            let found = if refresh { place.shared()?.fetch_themes() } else { Some(catalog::cached(inbox, account)) };
            lines(found)
        }
        Ask::ThemePicture { address, to } => write(&to, &messenger_e2ee::media::plain_attachment(&address).ok_or("fetch")?),

        Ask::WornThemes {} => lines(Some(catalog::cached_unlisted(inbox, account))),
        Ask::OneTheme { theme } => lines(place.shared()?.fetch_theme(theme).map(|line| vec![line])),

        Ask::StoryTray { retry } => lines(place.shared()?.story_tray_read(Instant::now(), retry)),
        Ask::StoryOwn {} => {
            let (line, notes_loaded, stories_loaded) = place.shared()?.story_own().ok_or("fetch")?;
            Ok(json!({ "lines": [line], "notes_loaded": notes_loaded, "stories_loaded": stories_loaded }))
        }
        Ask::StoryCards { people } => {
            let (lines, missing) = place.shared()?.story_card_read(&people.iter().map(String::as_str).collect::<Vec<_>>()).ok_or("fetch")?;
            Ok(json!({ "lines": lines, "missing_buckets": missing }))
        }
        Ask::StoryFile { story, still, to } => write(&to, &place.shared()?.story_file(&story, still).ok_or("fetch")?),
        Ask::StorySong { story, to } => write(&to, &place.shared()?.story_song(&story).ok_or("fetch")?),
        Ask::StorySongs { search } => {
            if search.len() > 2_048 { return Err("search"); }
            lines(place.shared()?.story_songs(&search))
        }
        Ask::StoryHighlights { search } => {
            if search.len() > 2_048 { return Err("search"); }
            lines(place.shared()?.story_highlights(&search))
        }
        Ask::StoryCover { song, to } => write(&to, &place.shared()?.story_cover(&song).ok_or("fetch")?),
        Ask::StoryPiece { id, song, index } => {
            let size = messenger_e2ee::media::PIECE;
            if u64::from(index) * size as u64 >= messenger_e2ee::media::MAX_BYTES as u64 { return Err("piece"); }
            let bytes = place.shared()?.story_piece(&id, song, index).ok_or("piece")?;
            place.shared()?;
            note_song_piece(&bytes, index)
        }
        Ask::StoryFace { person, to } => write(&to, &place.shared()?.story_face(&person).ok_or("fetch")?),
        Ask::StorySeen { story } => Ok(json!({ "told": place.shared()?.story_seen(&story) })),
        Ask::StoryReact { story, emoji } => done(place.shared()?.story_react(&story, &emoji)),
        Ask::StoryReply { story, text, picture, width, height } => {
            if text.len() > MAX_ANSWER { return Err("text"); }
            let picture = picture.filter(|_| width > 0 && height > 0).and_then(|path| std::fs::read(path).ok())
                .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_PREVIEW).map(|bytes| messenger_e2ee::media::Upload {
                    kind: messenger_protocol::e2ee_message::MediaKind::Image, mime: "image/jpeg".into(), name: String::new(), bytes: Zeroizing::new(bytes),
                    width, height, thumbnail: Zeroizing::default(), gif: false, voice_note: false, seconds: 0, view_once: false, set: None,
                });
            done(place.shared()?.story_reply(&story, thread, &text, picture))
        }
        Ask::NoteAudience {} => Ok(json!({ "audience": place.shared()?.story_note_audience().ok_or("fetch")? })),
        Ask::StoryAudience {} => {
            let (name, about) = place.shared()?.story_audience().ok_or("fetch")?;
            Ok(json!({ "name": name, "about": about }))
        }
        Ask::NewNote { text, audience, song, from } => {
            let song = match (song.as_deref(), from) {
                (None, None) => None,
                (Some(id), Some(from)) if !id.is_empty() => Some((id, from)),
                _ => return Err("song"),
            };
            done(place.shared()?.story_new_note(&text, &audience, song))
        }
        Ask::NewStoryPhoto { path } => {
            let limit = messenger_protocol::web_session::upload::MAX_UPLOAD_BYTES as u64;
            if !std::fs::metadata(&path).is_ok_and(|data| (1..=limit).contains(&data.len())) { return Err("file"); }
            done(place.shared()?.story_new_photo(Zeroizing::new(std::fs::read(path).map_err(|_| "file")?)))
        }
        Ask::DeleteStory { story } => done(place.shared()?.story_delete(&story)),

        Ask::Activity { share } => { place.shared()?.set_share_activity(share); Ok(json!({})) }
        Ask::ActiveStatus {} => Ok(json!({ "on": place.shared()?.fetch_active_status().ok_or("fetch")? })),
        Ask::SetActiveStatus { on } => lines(Some(place.shared()?.set_active_status(on))),
        Ask::Presence { enabled, may_ask, mut threads } => {
            threads.truncate(200);
            Ok(json!({ "version": place.shared()?.tell_presence(enabled, may_ask, threads, Instant::now()) }))
        }
        Ask::Now {} => place.now(),
        Ask::Sweep {} => {
            let sweep = expiry::sweep(session_now().as_deref(), inbox, account).ok_or("store")?;
            Ok(json!({ "removed": sweep.removed, "next_ms": sweep.next_ms }))
        }
        Ask::Seen { message } => Ok(json!({ "started": expiry::seen(inbox, account, thread, &message) })),
        Ask::Incoming { after_ms, after_id, limit, after_row, active, previews } => {
            use messenger_core::sqlite::inbox::{AfterMessage, AfterRow, IncomingNotice};
            let mut reader = reader();
            let previews = previews.unwrap_or(true);
            // The row cursor also sees a message delivered late. Existing timestamp callers keep their contract.
            let (found, active, head) = if let Some(row) = after_row {
                let snapshot = reader.notice_snapshot(inbox, account, &active, AfterRow { row, since_ms: after_ms },
                    limit, previews).map_err(|_| "read")?;
                (snapshot.incoming, snapshot.active, Some(snapshot.head))
            } else {
                (reader.incoming_after(inbox, account, AfterMessage { timestamp_ms: after_ms, id: &after_id },
                    account, limit).map_err(|_| "read")?, Vec::new(), None)
            };
            let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())).unwrap_or(i64::MAX);
            let mut mutes = std::collections::HashMap::new();
            for row in found.iter().chain(&active) {
                if !mutes.contains_key(&row.thread_id) {
                    mutes.insert(row.thread_id.clone(), reader.account_muted(inbox, account, &row.thread_id, now).map_err(|_| "read")?);
                }
            }
            let encode = |n: &IncomingNotice| json!({
                "id": n.id, "thread": n.thread_id, "sender": n.sender_id, "body": if previews { n.body.as_str() } else { "" },
                "at": n.timestamp_ms, "title": if previews { n.title.as_deref() } else { None },
                "sender_name": if previews { n.sender_name.as_deref() } else { None },
                "kind": if previews { format!("{:?}", n.kind) } else { "Text".into() }, "for_viewer": n.for_viewer,
                "expires_ms": n.expires_ms, "muted": mutes.get(&n.thread_id).copied().unwrap_or(true),
            });
            Ok(json!({ "rows": found.iter().map(&encode).collect::<Vec<_>>(),
                "active": active.iter().map(&encode).collect::<Vec<_>>(), "head": head }))
        }
        Ask::IncomingReactions { after, since_ms, posted, previews } => {
            let mut reader = reader();
            // Hidden previews still advance the baseline and withdraw invalid alerts, without returning names or emoji.
            let previews = previews.unwrap_or(true);
            let snapshot = reader.reaction_snapshot(inbox, account, if previews { after } else { None }, since_ms, &posted).map_err(|_| "read")?;
            let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())).unwrap_or(i64::MAX);
            let mut rows = Vec::with_capacity(snapshot.fresh.len());
            for n in snapshot.fresh {
                let muted = reader.account_muted(inbox, account, &n.thread_id, now).map_err(|_| "read")?;
                rows.push(json!({ "seq": n.seq, "message": n.message_id, "thread": n.thread_id, "sender": n.sender_id,
                    "at": n.timestamp_ms, "emoji": n.emoji, "kind": format!("{:?}", n.kind), "title": n.title,
                    "sender_name": n.sender_name, "muted": muted,
                    "body": messenger_app::words::reacted(&n.emoji, messenger_app::data::Kind::coded(n.kind.code())),
                }));
            }
            Ok(json!({ "head": snapshot.head, "standing": snapshot.standing, "rows": rows }))
        }

        Ask::RestoreState {} => {
            let [stage, tries, why] = place.shared()?.restore_state();
            Ok(json!({ "stage": stage.parse::<i32>().unwrap_or(0), "tries": tries.parse::<u64>().ok(), "why": why }))
        }
        Ask::RestoreLook {} => Ok(json!({ "started": place.shared()?.start_restore(Job::Look) })),
        Ask::RestorePin { pin } => Ok(json!({ "started": place.shared()?.start_restore(Job::Pin(Zeroizing::new(pin.into_bytes()))) })),
        Ask::RestoreSettle {} => Ok(json!({ "started": place.shared()?.start_restore(Job::Settle) })),
    }
}

#[cfg(test)]
#[path = "app/ios_forward_checks.rs"]
mod ios_forward_checks;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticker_file_questions_require_a_message_and_an_absolute_destination() {
        let request = |fields| serde_json::from_value::<Ask>(json!({ "sticker_file": fields }));
        assert!(matches!(request(json!({ "message": "m", "to": "/tmp/sticker.webp" })), Ok(Ask::StickerFile { .. })));
        for invalid in [json!({ "to": "/tmp/sticker.webp" }), json!({ "message": "m" }),
            json!({ "message": 1, "to": "/tmp/sticker.webp" }),
            json!({ "message": "m", "to": "/tmp/sticker.webp", "preview": true })] {
            assert!(request(invalid).is_err());
        }
        let place = Place { session: 0, inbox: Path::new(""), account: "100", thread: "11" };
        assert_eq!(run(&place, request(json!({ "message": "m", "to": "relative" })).unwrap()), Err("path"));
        assert_eq!(run(&place, request(json!({ "message": "m", "to": "/not-written-sticker.webp" })).unwrap()), Err("no_session"));
    }

    #[test]
    fn sticker_files_keep_replies_and_never_fall_back_to_plain_attachments() {
        use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, InboxStore, ParticipantChange, ThreadMeta};
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ios-sticker-{}-{handle}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "100").unwrap();
        let thread = |id: &str, encrypted| ThreadMeta { thread_id: id.into(), name: None, kind: if encrypted { 15 } else { 2 }, encrypted,
            last_activity_ms: 1, unread_count: None, has_messages: true };
        store.upsert_threads("100", &[thread("11", true), thread("12", false)]).unwrap();
        store.apply_participants("100", &[ParticipantChange::Add { thread_id: "11".into(), contact_id: "100".into() },
            ParticipantChange::Add { thread_id: "11".into(), contact_id: "200".into() }]).unwrap();
        store.apply_batch(&InboxBatch { account: "100".into(), expected_checkpoint: None, next_checkpoint: "synthetic".into(), messages: Vec::new() }).unwrap();
        let shared = Arc::new(Shared::new(true));
        shared.inbox.set((path.clone(), "100".into())).unwrap();
        lock(&shared.status).e2ee.phase = crate::e2ee_connector::E2eePhase::Online;
        sessions().insert(handle, shared.clone());
        let place = Place { session: handle, inbox: &path, account: "100", thread: "11" };
        let source = dir.join("source.webp");
        std::fs::write(&source, b"RIFFxxxxWEBPVP8Lsynthetic").unwrap();
        let file = |sticker, reply| serde_json::from_value::<Outgoing>(json!({ "path": source, "name": "Sticker.webp",
            "mime": "image/webp", "sticker": sticker, "reply": reply, "width": 64, "height": 48 })).unwrap();
        assert_eq!(place.kind(), SEND_ENCRYPTED);
        let accepted = place.send_file(file(true, Some("target"))).unwrap();
        let request = accepted["request"].as_u64().unwrap();
        assert_eq!(lock(&shared.status).e2ee.send_state(request), Some(crate::e2ee_connector::E2eeSend::Queued));
        assert!(lock(&shared.outgoing).is_empty(), "a sticker pick queues no plain operation");
        // Reads reject other attachment kinds before any download is attempted.
        for (id, kind, error) in [("photo", MessageKind::Image, "sticker"), ("once", MessageKind::OncePhoto, "gone")] {
            store.insert_attachment("100", &InboxMessage { id: id.into(), thread_id: "11".into(), sender_id: "200".into(), body: String::new(), timestamp_ms: 1 }, kind).unwrap();
            assert_eq!(run(&place, Ask::StickerFile { message: id.into(), to: dir.join("not-written.webp") }), Err(error), "{id}");
        }
        assert_eq!(run(&place, Ask::StickerFile { message: "missing".into(), to: dir.join("not-written.webp") }), Err("gone"));
        store.apply_participants("100", &[ParticipantChange::Remove { thread_id: "11".into(), contact_id: "100".into() }]).unwrap();
        assert_eq!(place.kind(), SEND_READ_ONLY);
        assert_eq!(place.send_file(file(true, Some("target"))), Err("read_only"));
        let plain = Place { thread: "12", ..place };
        assert_eq!(plain.kind(), SEND_PLAIN);
        assert_eq!(plain.send_file(file(true, Some("target"))), Err("read_only"));
        assert!(lock(&shared.outgoing).is_empty(), "a changed route cannot expose an encrypted sticker pick");
        assert!(plain.send_file(file(false, Some("target"))).is_ok(), "ordinary plain WebP attachments stay compatible");
        assert_eq!(lock(&shared.outgoing).len(), 1);
        assert!(!dir.join("not-written.webp").exists());
        sessions().remove(&handle);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn note_music_preserves_legacy_text_and_requires_a_complete_clip() {
        let request = |fields| serde_json::from_value::<Ask>(json!({ "new_note": fields }));
        assert!(matches!(request(json!({"text":"x","audience":"FRIENDS"})),
            Ok(Ask::NewNote { song: None, from: None, .. })));
        assert!(matches!(request(json!({"text":"","audience":"CUSTOM","song":"77","from":45_100})),
            Ok(Ask::NewNote { song: Some(id), from: Some(45_100), .. }) if id == "77"));
        for from in [json!(-1), json!(1.2), json!(true), json!("1"), json!(4_294_967_296u64)] {
            assert!(request(json!({"text":"","audience":"FRIENDS","song":"77","from":from})).is_err());
        }
        let place = Place { session: 0, inbox: Path::new(""), account: "100", thread: "" };
        for (song, from) in [(Some("77".to_owned()), None), (None, Some(0)), (Some(String::new()), Some(0))] {
            assert_eq!(run(&place, Ask::NewNote { text: String::new(), audience: "FRIENDS".into(), song, from }), Err("song"));
        }
        assert_eq!(run(&place, Ask::NewNote { text: "x".into(), audience: "FRIENDS".into(), song: None, from: None }), Err("no_session"));
    }

    #[test]
    fn note_music_piece_rejects_wrong_sizes_and_out_of_range_reads() {
        let size = messenger_e2ee::media::PIECE;
        let frame = |total: u32, count: usize| [total.to_be_bytes().as_slice(), vec![7; count].as_slice()].concat();
        let first = note_song_piece(&frame(size as u32 + 3, size), 0).unwrap();
        assert_eq!(first["total"], size + 3);
        assert_eq!(first["size"], size);
        assert_eq!(note_song_piece(&frame(size as u32 + 3, 3), 1).unwrap()["bytes"], "BwcH");
        for (bytes, index) in [(vec![], 0), (vec![1, 2, 3], 0), (frame(0, 1), 0),
            (frame(size as u32, size - 1), 0), (frame(size as u32, size + 1), 0),
            (frame(size as u32, size), 1), (frame(8_388_609, size), 0),
            (frame(size as u32, size), u32::MAX)] {
            assert_eq!(note_song_piece(&bytes, index), Err("piece"));
        }
        let place = Place { session: 0, inbox: Path::new(""), account: "100", thread: "" };
        assert_eq!(run(&place, Ask::StoryPiece { id: "77".into(), song: true, index: 256 }), Err("piece"));
        assert_eq!(run(&place, Ask::StorySongs { search: "x".repeat(2_049) }), Err("search"));
        assert_eq!(run(&place, Ask::StoryHighlights { search: "x".repeat(2_049) }), Err("search"));
        for fields in [json!({"id":"77","song":true,"index":-1}), json!({"id":"77","index":0})] {
            assert!(serde_json::from_value::<Ask>(json!({"story_piece":fields})).is_err());
        }
    }

    #[test]
    fn ios_sending_switch_updates_only_the_selected_live_handle_without_a_connection() {
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let shared = Arc::new(Shared::new(true));
        sessions().insert(handle, shared.clone());
        let place = Place { session: handle, inbox: Path::new(""), account: "100", thread: "" };
        let sending = |allowed| serde_json::from_value::<Ask>(json!({ "sending": { "allowed": allowed } })).unwrap();
        assert!(shared.sending_allowed());
        assert_eq!(run(&place, sending(false)), Ok(json!({ "allowed": false })));
        assert!(!shared.sending_allowed());
        assert_eq!(shared.queue_text(11, "Synthetic disabled text"), None);
        assert!(lock(&shared.outgoing).is_empty(), "disabled text cannot quietly enter Rust's queue");
        assert_eq!(run(&place, Ask::Activity { share: true }), Ok(json!({})));
        assert!(!shared.activity_allowed(), "staging the saved activity choice cannot send while disabled");
        assert_eq!(run(&place, sending(true)), Ok(json!({ "allowed": true })));
        assert!(shared.activity_allowed(), "enabling restores the separately saved typing and receipt flag");
        assert!(shared.queue_text(11, "Synthetic allowed text").is_some());
        assert_eq!(lock(&shared.outgoing).len(), 1);
        assert_eq!(run(&place, sending(false)), Ok(json!({ "allowed": false })));
        assert!(!shared.sending_allowed(), "turning off a nonempty queue closes the existing dispatch gate");
        assert_eq!(shared.queue_text(12, "Synthetic later text"), None);
        assert_eq!(lock(&shared.outgoing).len(), 1, "a toggle neither creates nor repeats any send");
        assert_eq!(run(&place, Ask::Activity { share: false }), Ok(json!({})));
        assert_eq!(run(&place, sending(true)), Ok(json!({ "allowed": true })));
        assert!(!shared.activity_allowed(), "a changed activity choice cannot revive an old flag on enable");
        sessions().remove(&handle);
        assert_eq!(run(&place, sending(true)), Err("no_session"));
    }

    #[test]
    fn ios_sending_switch_requires_an_explicit_boolean_and_never_starts_a_missing_session() {
        for fields in [json!({}), json!({ "allowed": null }), json!({ "allowed": 1 }),
                       json!({ "allowed": "false" }), json!({ "allowed": false, "extra": true })] {
            assert!(serde_json::from_value::<Ask>(json!({ "sending": fields })).is_err());
        }
        let place = Place { session: 0, inbox: Path::new(""), account: "100", thread: "" };
        assert_eq!(run(&place, Ask::Sending { allowed: false }), Err("no_session"));
        assert_eq!(run(&place, Ask::Sending { allowed: true }), Err("no_session"));
        let start_off = Shared::new(false);
        assert!(!start_off.sending_allowed());
        assert_eq!(start_off.queue_text(11, "Synthetic disabled startup"), None);
    }

    #[test]
    fn previews_can_request_only_an_embedded_thumbnail() {
        let mut request = json!({"preview":{"message":"m","token":0,"to":"/tmp/preview"}});
        assert!(matches!(serde_json::from_value::<Ask>(request.clone()), Ok(Ask::Preview { local_only: false, .. })));
        request["preview"]["local_only"] = json!(true);
        assert!(matches!(serde_json::from_value::<Ask>(request.clone()), Ok(Ask::Preview { local_only: true, .. })));
        request["preview"]["local_only"] = json!("yes");
        assert!(serde_json::from_value::<Ask>(request).is_err());
    }

    #[test]
    fn offline_text_id_is_scoped_to_one_handover_even_when_unused() {
        let id = new_send_id().unwrap();
        let exact = id.to_string();
        let sent = named_text(Some(&exact), || {
            assert_eq!(take_send_id(), Some(id));
            assert_eq!(take_send_id(), None);
            Ok(json!({}))
        });
        assert!(sent.is_ok());
        assert_eq!(take_send_id(), None);
        assert_eq!(named_text(Some(&exact), || Err("refused")), Err("refused"));
        assert_eq!(take_send_id(), None, "an edit or attachment after a refusal inherits no ID");
        name_next_send(Some(id));
        assert!(named_text(None, || { assert_eq!(take_send_id(), None); Ok(json!({})) }).is_ok());
        assert_eq!(take_send_id(), None);
    }

    #[test]
    fn offline_text_id_is_cleared_on_invalid_input_and_unwind() {
        for invalid in ["", "0", "-1", "+1", "01", " 1", "1 ", "1.0", "9223372036854775808"] {
            name_next_send(Some(42));
            assert_eq!(named_text(Some(invalid), || panic!("invalid ID reached handover")), Err("send_id"));
            assert_eq!(take_send_id(), None);
        }
        let unwind = std::panic::catch_unwind(|| named_text(Some("9007199254740993"), || panic!("synthetic unwind")));
        assert!(unwind.is_err());
        assert_eq!(take_send_id(), None);
    }

    #[test]
    fn bytes_of_any_length_become_base64() {
        for (bytes, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(bytes.as_bytes()).as_str(), text);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xfe]).as_str(), "+//+");
    }

    #[test]
    fn a_picture_is_replaced_whole_and_only_at_an_absolute_path() {
        let to = std::env::temp_dir().join(format!("pigeon-picture-{}", std::process::id()));
        assert!(write(Path::new("picture"), b"x").is_err() && write(&to, b"").is_err() && !to.exists());
        write(&to, b"first").unwrap();
        write(&to, b"second").unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"second");
        std::fs::remove_file(to).unwrap();
    }
}
