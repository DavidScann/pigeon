//! One JSON question in, one JSON answer out: what an app without Java uses of the client.
//!
//! The iOS app reaches this through the C functions of `messenger-ios`. Everything here is a thin
//! layer over what the Java entry points call. Answers are `{"ok":true,…}` or
//! `{"ok":false,"error":"code"}`; an error never carries an account, a path or message text.

use crate::web_connector::{self, SEND_ENCRYPTED, SEND_PLAIN};
use messenger_core::sqlite::inbox::{InboxReader, MessageDetail, PageRequest, ThreadList};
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

const MAX_PAGE: usize = 100;
const KEY_BYTES: usize = 32;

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
    /// A made-up inbox for screenshots. Never in an app for people.
    #[cfg(any(test, feature = "demo-inbox"))]
    Demo { inbox: PathBuf, account: String },
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum List { #[default] Chats, Requests, Spam, Archived, Unread }

type Answer = Result<Value, &'static str>;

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
                session => Ok(json!({ "session": session, "account": account })),
            }
        }
        Question::Status { session } => {
            let status = web_connector::session(session).ok_or("no_session")?.status_json();
            Ok(json!({ "status": serde_json::from_str::<Value>(&status).map_err(|_| "internal")? }))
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
        #[cfg(any(test, feature = "demo-inbox"))]
        Question::Demo { inbox, account } => demo(&inbox, &account).map(|()| json!({})),
    }
}

fn unhex(text: &str) -> Option<Zeroizing<Vec<u8>>> {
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
        })
    }).collect();
    Ok(json!({ "rows": rows, "cursor": page.next_cursor }))
}

/// Newest first, as stored; the cursor continues toward older ones.
fn messages(inbox: &Path, account: &str, thread: &str, cursor: Option<&str>, limit: usize) -> Answer {
    if !(1..=MAX_PAGE).contains(&limit) { return Err("question"); }
    let page = reader().conversation_page(inbox, account, PageRequest::History(thread), cursor, limit).map_err(|_| "read")?;
    let rows: Vec<Value> = page.page.received.messages.iter().map(|message| {
        let detail = page.details.get(&message.id);
        let reply = detail.and_then(|d| d.reply.as_ref());
        json!({
            "id": message.id, "sender": message.sender_id, "sender_name": page.names.get(&message.id), "body": message.body,
            "at": message.timestamp_ms, "event": detail.is_some_and(|d| d.event),
            "kind": detail.map(|d| format!("{:?}", d.kind)), "edited": detail.is_some_and(|d| d.edited),
            "unsent": detail.is_some_and(|d| d.unsent), "delivered": detail.is_some_and(|d| d.delivered),
            "seen": detail.is_some_and(|d| d.seen), "seen_by": detail.and_then(|d| d.seen_by.as_ref()),
            "reactions": detail.map(MessageDetail::reaction_summary).filter(|summary| !summary.is_empty()),
            "reply": reply.map(|r| json!({ "name": r.sender_name, "sender": r.sender_id, "excerpt": r.excerpt })),
        })
    }).collect();
    Ok(json!({ "rows": rows, "cursor": page.page.received.next_cursor }))
}

#[cfg(any(test, feature = "demo-inbox"))]
fn demo(inbox: &Path, account: &str) -> Result<(), &'static str> {
    use messenger_core::sqlite::inbox::{InboxMessage, InboxStore, ThreadMeta};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "clock")?.as_millis() as u64;
    let me = account;
    let chats: [(&str, &str, u32, &[(&str, &str, u64)]); 6] = [
        ("101", "Maya Chen", 1, &[("7", "Are we still on for coffee tomorrow?", 34), (me, "Yes! The place by the river?", 31),
            ("7", "That one. They finally fixed the oven, so there are croissants again 🥐", 30), (me, "Then I'm coming early.", 12),
            ("7", "Perfect. See you at 10 ☕", 3)]),
        ("102", "Weekend plans", 0, &[("8", "This is going to be fun!", 58)]),
        ("103", "Alex Rivera", 0, &[(me, "You were right about that album", 190), ("9", "Right? I knew you'd like it 🎶", 185)]),
        ("104", "Jordan Lee", 2, &[("10", "Of course! That sunset was incredible.", 400)]),
        ("105", "Sofia Martins", 0, &[(me, "👍", 1500)]),
        ("106", "Oliver Park", 0, &[("11", "Anytime! Let's do it again soon.", 2900)]),
    ];
    let ago = |minutes: u64| now - minutes * 60_000;
    let threads: Vec<ThreadMeta> = chats.iter().map(|(id, name, unread, lines)| ThreadMeta {
        thread_id: (*id).into(), name: Some((*name).into()), kind: 1, encrypted: false,
        last_activity_ms: ago(lines.last().unwrap().2), unread_count: Some(*unread), has_messages: false,
    }).collect();
    let messages: Vec<InboxMessage> = chats.iter().flat_map(|(id, _, _, lines)| lines.iter().enumerate().map(move |(at, (sender, body, minutes))| InboxMessage {
        id: format!("demo.{id}.{at}"), thread_id: (*id).into(), sender_id: (*sender).into(), body: (*body).into(),
        timestamp_ms: now - minutes * 60_000,
    })).collect();
    let mut store = InboxStore::open(inbox, account).map_err(|_| "store")?;
    web_connector::persist(&mut store, account, &threads, &messages, &mut 0).map(|_| ()).map_err(|_| "store")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(question: Value) -> Value { serde_json::from_str(&answer(question.to_string().as_bytes())).unwrap() }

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
        let older = ask(json!({"op":"messages","inbox":inbox,"account":me,"thread":"101","limit":3,"cursor":chat["cursor"]}));
        assert_eq!(older["rows"].as_array().unwrap().len(), 2);
        assert_eq!(ask(json!({"op":"viewed","session":0,"inbox":inbox,"account":me,"thread":"101","message":chat["rows"][0]["id"]}))["changed"], true);
        assert_eq!(ask(json!({"op":"threads","inbox":inbox,"account":me,"limit":1}))["rows"][0]["unread"], 0);
        assert_eq!(ask(json!({"op":"send_text","session":0,"inbox":inbox,"account":me,"thread":"101","text":"x"}))["error"], "no_session");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
