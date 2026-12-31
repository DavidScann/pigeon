//! One JSON question in, one JSON answer out: what an app without Java uses of the client.
//!
//! The iOS app reaches this through the C functions of `messenger-ios`, the desktop app calls it. Everything here is a thin
//! layer over what the Java entry points call. Answers are `{"ok":true,…}` or
//! `{"ok":false,"error":"code"}`; an error never carries an account, a path or message text.

use crate::web_connector::{self, SEND_ENCRYPTED, SEND_PLAIN, app};
use messenger_core::sqlite::inbox::{InboxReader, PageRequest, ThreadList};
use messenger_protocol::web_session::WebSessionCookies;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

#[cfg(any(test, feature = "demo-inbox"))]
mod demo;

const MAX_PAGE: usize = 100;
const KEY_BYTES: usize = 32;
/// The longest that one question may keep its thread.
const MAX_WAIT_MS: u64 = 30_000;

/// Questions may come from any thread of the app, so the reader and its open file are shared.
static READER: LazyLock<Mutex<InboxReader>> = LazyLock::new(Mutex::default);

/// Text that is wiped when dropped.
#[derive(Deserialize)]
#[serde(from = "String")]
struct Secret(Zeroizing<String>);

impl From<String> for Secret {
    fn from(text: String) -> Self { Self(Zeroizing::new(text)) }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Question {
    /// Whether these cookies are a finished sign-in, and whose.
    Account { cookies: Secret },
    /// `key` is the hexadecimal data key of the encrypted chats; without it they stay off.
    Start { cookies: Secret, inbox: PathBuf, send: bool, key: Option<Secret> },
    Status { session: u64 },
    /// Waits until the status was written since `seen`, or `wait_ms` passes, then answers it with the
    /// count to ask with next. For an app that keeps a thread for it instead of asking over and over.
    News { session: u64, seen: u64, wait_ms: u64 },
    Stop { session: u64 },
    /// Adds this device to the account for encrypted chats. Only after the person asked for it.
    Register { session: u64 },
    /// Blocks up to a few seconds: takes this device off the account's encrypted chats, then stops.
    SignOut { session: u64 },
    Threads { inbox: PathBuf, account: String, #[serde(default)] list: List, query: Option<String>, cursor: Option<String>, limit: usize },
    Messages { inbox: PathBuf, account: String, thread: String, cursor: Option<String>, limit: usize },
    /// The newest message is on screen: what the account has read, locally and for the server.
    Viewed { session: u64, inbox: PathBuf, account: String, thread: String, message: String },
    SendKind { inbox: PathBuf, account: String, thread: String },
    SendText { session: u64, inbox: PathBuf, account: String, thread: String, text: String },
    /// Everything about one chat, the people, files and settings. See [`app::Ask`].
    Chat { #[serde(default)] session: u64, inbox: PathBuf, account: String, #[serde(default)] thread: String, ask: Box<app::Ask> },
    /// The emoji for the emoticon that `before` ends with, or with `closed` for the one before its last sign.
    Emoticon { before: String, closed: bool },
    /// Where each `:3` and `:v` starts that is drawn as a face, in UTF-16 units.
    Drawn { text: String },
    /// A made-up inbox for screenshots. Never in an app for people.
    #[cfg(any(test, feature = "demo-inbox"))]
    Demo { inbox: PathBuf, account: String },
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum List { #[default] Chats, Requests, Spam, Archived, Unread }

type Answer = Result<Value, &'static str>;

/// Waits for `peer`, who calls already, or calls them, with the camera on or not. `key` is the one the session was
/// started with. Nothing when this device cannot. Reads a file, so not on the window's thread.
#[cfg(feature = "calls")]
pub fn open_call(inbox: &Path, account: &str, key: &str, cookies: &str, peer: &str, calls: Option<bool>) -> Option<messenger_call::live::Live> {
    let data_key = unhex(key)?;
    crate::call_open::open(&crate::call_open::Between { directory: inbox.parent()?, account, data_key: &data_key, cookies, peer }, calls)
}

/// Goes into the call of a `group`, or begins one where there is none. Nobody is rung.
#[cfg(feature = "calls")]
pub fn enter_call(account: &str, cookies: &str, group: &str, video: bool) -> Option<messenger_call::live::Live> {
    crate::call_open::enter(account, cookies, group, video)
}

/// Answers one question. Never panics, whatever the input.
pub fn answer(question: &[u8]) -> String {
    let result = match serde_json::from_slice::<Question>(question) {
        Ok(question) => catch_unwind(AssertUnwindSafe(|| run(question))).unwrap_or(Err("internal")),
        Err(_) => Err("question"),
    };
    match result {
        Ok(mut value) => { value["ok"] = true.into(); value }
        Err(code) => json!({ "ok": false, "error": code }),
    }.to_string()
}

fn run(question: Question) -> Answer {
    match question {
        Question::Account { cookies } => {
            let cookies = WebSessionCookies::from_cookie_header(&cookies.0).map_err(|_| "not_signed_in")?;
            Ok(json!({ "account": cookies.c_user() }))
        }
        Question::Start { cookies, inbox, send, key } => {
            let account = WebSessionCookies::from_cookie_header(&cookies.0).map_err(|_| "not_signed_in")?.c_user().to_owned();
            let record = Zeroizing::new(json!({
                "schema": 1, "host": "facebook.com", "account": account, "cookie": cookies.0.as_str(),
            }).to_string());
            let key = key.map(|text| unhex(&text.0).ok_or("key")).transpose()?;
            match web_connector::start(record.as_bytes(), inbox, send, key.as_deref().map(Vec::as_slice)) {
                0 => Err("not_signed_in"),
                session => {
                    #[cfg(feature = "calls")]
                    if let Some(shared) = web_connector::session(session) { shared.hear_groups(&cookies.0, &account); }
                    Ok(json!({ "session": session, "account": account }))
                }
            }
        }
        Question::Status { session } => {
            let status = web_connector::session(session).ok_or("no_session")?.status_json();
            Ok(json!({ "status": serde_json::from_str::<Value>(&status).map_err(|_| "internal")? }))
        }
        Question::News { session, seen, wait_ms } => {
            let shared = web_connector::session(session).ok_or("no_session")?;
            let seen = shared.wait_for_news(seen, Duration::from_millis(wait_ms.min(MAX_WAIT_MS))).ok_or("no_session")?;
            Ok(json!({ "seen": seen, "status": serde_json::from_str::<Value>(&shared.status_json()).map_err(|_| "internal")? }))
        }
        Question::Stop { session } => { web_connector::stop(session); Ok(json!({})) }
        Question::Register { session } => {
            Ok(json!({ "started": web_connector::session(session).ok_or("no_session")?.request_e2ee_registration() }))
        }
        Question::SignOut { session } => {
            let result = web_connector::session(session).map_or(0, |shared|
                shared.sign_out_e2ee(Duration::from_secs(8), crate::e2ee_connector::SIGN_OUT_SLACK));
            web_connector::stop(session);
            Ok(json!({ "result": result }))
        }
        Question::Threads { inbox, account, list, query, cursor, limit } => {
            threads(&inbox, &account, list, query.as_deref(), cursor.as_deref(), limit)
        }
        Question::Messages { inbox, account, thread, cursor, limit } => {
            messages(&inbox, &account, &thread, cursor.as_deref(), limit)
        }
        Question::Viewed { session, inbox, account, thread, message } => {
            let changed = web_connector::view_locally(&inbox, &account, &thread, &message);
            // Tells the others only in a session that may send.
            if let Some(shared) = web_connector::session(session) { shared.viewed(thread, message); }
            Ok(json!({ "changed": changed }))
        }
        Question::SendKind { inbox, account, thread } => {
            Ok(json!({ "kind": web_connector::send_kind(&inbox, &account, &thread) }))
        }
        Question::SendText { session, inbox, account, thread, text } => {
            let shared = web_connector::session(session).ok_or("no_session")?;
            let request = match web_connector::send_kind(&inbox, &account, &thread) {
                SEND_PLAIN => shared.queue_text(thread.parse().map_err(|_| "thread")?, &text),
                SEND_ENCRYPTED => shared.queue_e2ee_text(&thread, &text),
                _ => return Err("read_only"),
            };
            request.map(|request| json!({ "request": request })).ok_or("refused")
        }
        Question::Chat { session, inbox, account, thread, ask } => {
            app::run(&app::Place { session, inbox: &inbox, account: &account, thread: &thread }, *ask)
        }
        Question::Emoticon { before, closed } => {
            let found = if closed { messenger_app::emoticons::closed(&before) } else { messenger_app::emoticons::last(&before) };
            Ok(json!({ "length": found.map_or(0, |found| found.0.len()), "emoji": found.map(|found| found.1) }))
        }
        Question::Drawn { text } => Ok(json!({ "at": messenger_app::emoticons::drawn_in_units(&text) })),
        #[cfg(any(test, feature = "demo-inbox"))]
        Question::Demo { inbox, account } => demo::fill(&inbox, &account).map(|()| json!({})),
    }
}

pub(crate) fn unhex(text: &str) -> Option<Zeroizing<Vec<u8>>> {
    if text.len() != KEY_BYTES * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    (0..KEY_BYTES).map(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).ok()).collect::<Option<Vec<u8>>>().map(Zeroizing::new)
}

fn reader() -> std::sync::MutexGuard<'static, InboxReader> { READER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

fn threads(inbox: &Path, account: &str, list: List, query: Option<&str>, cursor: Option<&str>, limit: usize) -> Answer {
    if !(1..=MAX_PAGE).contains(&limit) { return Err("question"); }
    let list = match list {
        List::Chats => ThreadList::Chats, List::Requests => ThreadList::Requests, List::Spam => ThreadList::Spam,
        List::Archived => ThreadList::Archived, List::Unread => ThreadList::Unread,
    };
    let page = match query.map(str::trim).filter(|query| !query.is_empty()) {
        Some(query) => reader().search_chats(inbox, account, query, cursor, limit),
        None => reader().thread_summaries_in_list(inbox, account, list, cursor, limit),
    }.map_err(|_| "read")?;
    let rows: Vec<Value> = page.rows.iter().map(|row| {
        let latest = row.latest.as_ref();
        json!({
            "id": row.thread.thread_id, "name": row.thread.name, "encrypted": row.thread.encrypted,
            "at": row.thread.last_activity_ms, "unread": row.thread.unread_count.unwrap_or(0), "marked": row.marked,
            "pinned": row.pinned, "muted": row.muted, "sender": latest.map(|p| &p.sender_id),
            "sender_name": latest.and_then(|p| p.sender_name.as_ref()), "excerpt": latest.map(|p| &p.excerpt),
            "kind": latest.map(|p| format!("{:?}", p.kind)), "unsent": latest.is_some_and(|p| p.unsent),
            "edited": latest.is_some_and(|p| p.edited), "shown": latest.is_some_and(|p| p.shown),
            "group": matches!(row.thread.kind, 2 | 16), "first_unread": row.first_unread, "card": latest.is_some_and(|p| p.card),
            "reaction": latest.and_then(|p| p.reaction.as_ref()).map(|r| json!({ "emoji": r.emoji, "name": r.sender_name, "kind": format!("{:?}", r.kind) })),
            "reached": latest.and_then(|p| p.reached.as_ref()).map(|d| json!({ "delivered": d.delivered, "seen": d.seen, "seen_by": d.seen_by,
                "readers": d.readers.iter().map(|r| json!({ "id": r.contact_id, "name": r.name })).collect::<Vec<_>>() })),
        })
    }).collect();
    Ok(json!({ "rows": rows, "cursor": page.next_cursor }))
}

/// Newest first, as stored; the cursor continues toward older ones.
fn messages(inbox: &Path, account: &str, thread: &str, cursor: Option<&str>, limit: usize) -> Answer {
    if !(1..=MAX_PAGE).contains(&limit) { return Err("question"); }
    app::message_page(inbox, account, PageRequest::History(thread), cursor, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(question: Value) -> Value { serde_json::from_str(&answer(question.to_string().as_bytes())).unwrap() }

    /// Asks Facebook with a login nobody has. `cargo test -p messenger-android --features app-bridge --lib stranger -- --ignored --nocapture`
    #[test]
    #[ignore = "asks Facebook"]
    fn a_stranger_is_turned_away() {
        let inbox = std::env::temp_dir().join(format!("pigeon-stranger-{}", std::process::id()));
        let session = ask(json!({"op":"start","cookies":"c_user=1; xs=0; datr=0","inbox":inbox,"send":false}))["session"].clone();
        assert!(session.is_u64(), "not started");
        let since = std::time::Instant::now();
        loop {
            let status = ask(json!({"op":"status","session":session}))["status"].clone();
            if !status["error"].is_null() || since.elapsed().as_secs() > 60 {
                println!("{:?}: {} {} {}", since.elapsed(), status["phase"], status["error"], status["permanent"]);
                assert!(!status["error"].is_null());
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        ask(json!({"op":"stop","session":session}));
        let _ = std::fs::remove_file(inbox);
    }

    #[test]
    fn a_finished_sign_in_names_its_account_and_nothing_else_does() {
        assert_eq!(ask(json!({"op":"account","cookies":"c_user=100000000000001; xs=a%3Ab; datr=c"})),
            json!({"ok":true,"account":"100000000000001"}));
        for cookies in ["", "datr=c", "c_user=1; datr=c", "c_user=x; xs=a; datr=c"] {
            assert_eq!(ask(json!({"op":"account","cookies":cookies})), json!({"ok":false,"error":"not_signed_in"}), "{cookies}");
        }
    }

    #[test]
    fn broken_questions_are_refused_without_repeating_them() {
        for text in ["", "{}", "[]", "{\"op\":\"erase\"}", "{\"op\":\"status\"}", "{\"op\":\"stop\",\"session\":1,\"more\":2}"] {
            assert_eq!(answer(text.as_bytes()), "{\"error\":\"question\",\"ok\":false}", "{text}");
        }
        assert_eq!(ask(json!({"op":"status","session":99_999_999})), json!({"ok":false,"error":"no_session"}));
        assert_eq!(ask(json!({"op":"news","session":99_999_999,"seen":0,"wait_ms":1})), json!({"ok":false,"error":"no_session"}));
        let start = |key: &str| ask(json!({"op":"start","cookies":"c_user=1; xs=a; datr=c","inbox":"/nonexistent/x","send":false,"key":key}));
        assert_eq!(start("abc"), json!({"ok":false,"error":"key"}));
        assert_eq!(start(&"é".repeat(32)), json!({"ok":false,"error":"key"}));
    }

    #[test]
    fn lists_chats_reads_one_and_marks_it_read() {
        let dir = std::env::temp_dir().join(format!("pigeon-bridge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (inbox, me) = (dir.join("inbox.sqlite"), "100000000000001");
        assert_eq!(ask(json!({"op":"threads","inbox":inbox,"account":me,"limit":20}))["error"], "read", "no inbox yet");
        assert_eq!(ask(json!({"op":"demo","inbox":inbox,"account":me})), json!({"ok":true}));
        let page = ask(json!({"op":"threads","inbox":inbox,"account":me,"limit":4}));
        assert_eq!((page["rows"].as_array().unwrap().len(), &page["rows"][0]["name"], &page["rows"][0]["unread"]), (4, &json!("Maya Chen"), &json!(1)));
        let rest = ask(json!({"op":"threads","inbox":inbox,"account":me,"limit":4,"cursor":page["cursor"]}));
        assert_eq!(rest["rows"].as_array().unwrap().len(), 2);
        let found = ask(json!({"op":"threads","inbox":inbox,"account":me,"limit":4,"query":" jordan "}));
        assert_eq!(found["rows"][0]["id"], "104");
        let chat = ask(json!({"op":"messages","inbox":inbox,"account":me,"thread":"101","limit":3}));
        assert_eq!((&chat["rows"][0]["body"], &chat["rows"][1]["sender"]), (&json!("Perfect. See you at 10 ☕"), &json!(me)));
        assert_eq!((&chat["rows"][0]["mine"], &chat["rows"][1]["reply"]["name"]), (&json!("❤️"), &json!("Maya Chen")));
        let older = ask(json!({"op":"messages","inbox":inbox,"account":me,"thread":"101","limit":6,"cursor":chat["cursor"]}));
        assert_eq!((older["rows"].as_array().unwrap().len(), &older["rows"][0]["kind"]), (6, &json!("Image")));
        assert_eq!(ask(json!({"op":"viewed","session":0,"inbox":inbox,"account":me,"thread":"101","message":chat["rows"][0]["id"]}))["changed"], true);
        assert_eq!(ask(json!({"op":"threads","inbox":inbox,"account":me,"limit":1}))["rows"][0]["unread"], 0);
        assert_eq!(ask(json!({"op":"send_text","session":0,"inbox":inbox,"account":me,"thread":"101","text":"x"}))["error"], "no_session");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_chat_answers_about_its_messages_people_and_settings() {
        let dir = std::env::temp_dir().join(format!("pigeon-chat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (inbox, me) = (dir.join("inbox.sqlite"), "100000000000001");
        assert_eq!(ask(json!({"op":"demo","inbox":inbox,"account":me})), json!({"ok":true}));
        let chat = |thread: &str, what: Value| ask(json!({"op":"chat","inbox":inbox,"account":me,"thread":thread,"ask":what}));

        let info = chat("102", json!({"info":{}}));
        assert_eq!((&info["group"], &info["admin"], &info["folder"], info["members"].as_array().unwrap().len()), (&json!(true), &json!(true), &json!("inbox"), 4));
        assert_eq!((&chat("101", json!({"info":{}}))["peer"], &chat("107", json!({"info":{}}))["folder"]), (&json!("7"), &json!("requests")));

        let page = ask(json!({"op":"messages","inbox":inbox,"account":me,"thread":"102","limit":20}));
        let row = |id: &str| page["rows"].as_array().unwrap().iter().find(|row| row["id"] == id).unwrap().clone();
        assert_eq!((&row("g4")["poll"]["question"], &row("g4")["poll"]["options"][0]["mine"]), (&json!("Which trail?"), &json!(true)));
        assert_eq!((&row("g2")["card"]["host"], &row("g1")["pinned"], &row("e1")["event"]), (&json!("example.com"), &json!(true), &json!(true)));
        assert_eq!(chat("101", json!({"from":{"message":"m6","limit":1}}))["rows"][0]["set"], json!({"id":"PAIR","index":1}));
        assert!(row("g6")["seen_by"].is_string() && row("g5")["reactions"].is_string());

        assert_eq!(chat("102", json!({"reaction_people":{"message":"g5"}}))["people"].as_array().unwrap().len(), 3);
        assert_eq!(chat("102", json!({"pins":{}}))["rows"][0]["message"]["body"], "Who's in for Saturday? I can drive.");
        assert_eq!(chat("", json!({"search":{"query":"croissants","limit":10}}))["rows"][0]["id"], "m3");
        assert_eq!(chat("101", json!({"from":{"message":"m3","limit":5}}))["rows"].as_array().unwrap().iter().filter(|m| m["id"] == "m3").count(), 1);
        assert_eq!(chat("101", json!({"gallery":{"tab":0,"limit":10}}))["rows"].as_array().unwrap().len(), 3);
        assert_eq!(chat("", json!({"me":{}}))["name"], "Robin Hale");
        assert_eq!(chat("", json!({"chat_with":{"person":"9"}}))["thread"], "103");
        assert_eq!(chat("101", json!({"pin_chat":{"pin":true}})), json!({"ok":true}));
        assert_eq!(ask(json!({"op":"threads","inbox":inbox,"account":me,"limit":1}))["rows"][0]["pinned"], true);
        assert_eq!(chat("103", json!({"unread":{"unread":true}}))["ok"], true);
        assert_eq!(chat("103", json!({"receipts":{"off":true}}))["off"], true);
        assert_eq!(ask(json!({"op":"threads","inbox":inbox,"account":me,"list":"archived","limit":9}))["rows"][0]["name"], "Priya Nair");

        assert_eq!(chat("", json!({"worn_themes":{}})), json!({"ok":true,"lines":[]}));

        // Whatever sends or changes something for others needs a session, and says so.
        assert_eq!(chat("101", json!({"video_piece":{"message":"m1","token":0,"index":800}}))["error"], "piece");
        assert_eq!(chat("101", json!({"video_piece":{"message":"m1","token":0,"index":-1}}))["error"], "question");
        assert!(chat("101", json!({"sticker_recents":{"catalog_only":false,"favorites":[["103","a5"]]}}))["rows"]
            .as_array().unwrap().iter().any(|r| r["id"] == "a5" && r["thread"] == "103"));
        assert!(chat("101", json!({"sticker_recents":{"catalog_only":false}}))["rows"].is_array());
        for what in [json!({"video_piece":{"message":"m1","token":0,"index":0}}), json!({"text":{"text":"x"}}), json!({"text":{"text":"x","card":{"matched":"x","url":"https://example.org","title":"T"}}}), json!({"react":{"message":"m1","emoji":"👍"}}), json!({"leave":{}}), json!({"restore_pin":{"pin":"000000"}}),
            json!({"file":{"file":{"path":"/x","name":"x","mime":"image/jpeg","set":{"id":"A","size":2,"index":0}}}}), json!({"picture":{"key":"c:7","to":"/x"}}), json!({"now":{}}), json!({"settle_set":{"set":"A","send":true}}),
            json!({"story_tray":{}}), json!({"took_call":{"token":"a1"}}), json!({"story_song":{"story":"1","to":"/x"}}), json!({"new_note":{"text":"x","audience":"FRIENDS"}}), json!({"story_reply":{"story":"1","text":"x"}}), json!({"one_theme":{"theme":7}})] {
            assert_eq!(chat("101", what.clone()), json!({"ok":false,"error":"no_session"}), "{what}");
        }
        for what in [json!({"erase":{}}), json!({"react":{"message":"m1"}}), json!({"took_call":{"token":"x"}}), json!({"leave":{"now":true}}), json!("leave")] {
            assert_eq!(chat("101", what.clone()), json!({"ok":false,"error":"question"}), "{what}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
