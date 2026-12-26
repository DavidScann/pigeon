use super::*;
use messenger_protocol::web_session::{WebHost, WebSessionCookies, parse_bootstrap_page};
use serde_json::{Value, json};
use messenger_protocol::lightspeed::GradientColor;
use std::sync::Arc;

const ACCOUNT: &str = "100000000000001";

pub(in crate::web_connector) fn session() -> GraphqlSession {
    let cookies = WebSessionCookies::from_cookie_header(&format!(
        "c_user={ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
    ))
    .unwrap();
    let define = |name: &str, config: Value| json!([name, [], config, 7]);
    let script = json!({"require": [["ScheduledServerJS", "handle", null, [{"__bbox": {"define": [
        define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
        define("LSD", json!({"token": "synthetic-lsd"})),
        define("CurrentUserInitialData", json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": ACCOUNT, "APP_ID": "1000000000000099"})),
        define("DGWWebConfig", json!({"appId": "1000000000000098"})),
        define("MqttWebDeviceID", json!({"clientID": "synthetic-client"})),
        define("LSPlatformMessengerSyncParams", json!({"mailbox": "{}", "contact": "{}", "e2ee": "{}"})),
    ]}}]]]});
    let html = format!("<script type=\"application/json\">{script}</script>");
    let page = parse_bootstrap_page(html.as_bytes(), &cookies).unwrap();
    GraphqlSession::new(WebHost::Facebook, &cookies, &page).unwrap()
}

/// Answers from a queue and keeps the body of each request.
#[derive(Clone, Default)]
pub(in crate::web_connector) struct Server {
    answers: Arc<Mutex<VecDeque<(u16, Value)>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub(in crate::web_connector) fn answer(&self, data: Value) {
        lock(&self.answers).push_back((200, json!({"data": data})));
    }

    pub(in crate::web_connector) fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }
}

impl Server {
    pub(in crate::web_connector) fn post(&self, request: &GraphqlRequest) -> Option<HttpResponse> {
        lock(&self.asked).push(String::from_utf8(request.body().to_vec()).unwrap());
        let (status, body) = lock(&self.answers).pop_front()?;
        Some(HttpResponse {
            status,
            headers: Vec::new(),
            final_url: request.url().into(),
            body: body.to_string().into_bytes(),
        })
    }
}

/// A signed-in session whose queries go to `server`, its inbox in a directory
/// of its own.
pub(in crate::web_connector) fn fixture(test: impl FnOnce(&Shared, &Server, &Path)) {
    let dir = std::env::temp_dir().join(format!(
        "catalog-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir(&dir).unwrap();
    let inbox = dir.join("inbox.sqlite");
    let shared = Shared::new(true);
    let server = Server::default();
    let _ = shared.inbox.set((inbox.clone(), ACCOUNT.into()));
    let asked = server.clone();
    let _ = shared
        .reads
        .set(Reads::new(session(), Box::new(move |request| asked.post(request))));
    test(&shared, &server, &inbox);
    std::fs::remove_dir_all(dir).unwrap();
}

fn themes(ids: &[i64]) -> Value {
    let list: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({"id": id.to_string(), "accessibility_label": "Sample", "app_color_mode": "LIGHT",
                "fallback_color": "FF112233", "gradient_colors": ["FF112233", "FF445566"],
                "background_asset": {"image": {"uri": "https://scontent.xx.fbcdn.net/a.jpg"}},
                "alternative_themes": [{"id": "2", "app_color_mode": "DARK", "fallback_color": "FF000000",
                    "background_asset": {"image": {"uri": "https://example.invalid/b.jpg"}}}]})
        })
        .collect();
    json!({"messenger_thread_themes": list})
}

#[test]
fn the_theme_list_is_asked_once_and_kept_for_later() {
    fixture(|shared, server, inbox| {
        assert_eq!(cached(inbox, ACCOUNT), Vec::<String>::new());
        assert!(server.asked().is_empty());
        server.answer(themes(&[11, 12]));
        let lines = shared.fetch_themes().unwrap();
        assert_eq!(server.asked().len(), 1);
        assert!(server.asked()[0].contains("doc_id=24474714052117636"));
        let fields: Vec<&str> = lines[0].split('\t').collect();
        assert_eq!(fields.len(), 14);
        assert_eq!(fields[7].split(',').count(), 9);
        assert_eq!(&fields[..2], ["11", "Sample"]);
        assert_eq!(fields[6], "https://scontent.xx.fbcdn.net/a.jpg");
        // A picture from anywhere else never leaves the parser.
        assert_eq!(fields[12], "");
        assert_eq!(cached(inbox, ACCOUNT), lines);
        assert_eq!(listed_themes(inbox, ACCOUNT), HashSet::from([11, 12]));
        // Another account has its own list, and an odd one none.
        assert!(cached(inbox, "200").is_empty());
        assert!(cached(inbox, "../x").is_empty());
    });
}

#[test]
fn a_theme_in_no_list_is_read_by_its_id_and_kept_apart() {
    fixture(|shared, server, inbox| {
        let one = |id: i64| json!({"messenger_thread_theme": themes(&[id])["messenger_thread_themes"][0]});
        server.answer(one(77));
        let made = shared.fetch_theme(77).unwrap();
        assert!(made.starts_with("77\tSample\t"));
        assert!(server.asked()[0].contains("doc_id=9734829906576883"));
        assert_eq!(cached_unlisted(inbox, ACCOUNT), vec![made.clone()]);
        // The picker and what may be chosen for everyone know nothing of it.
        assert!(cached(inbox, ACCOUNT).is_empty());
        assert!(listed_themes(inbox, ACCOUNT).is_empty());
        // Another theme than the one asked for, none, and a number that is no ID.
        server.answer(one(78));
        assert!(shared.fetch_theme(79).is_none());
        server.answer(json!({"messenger_thread_theme": null}));
        assert!(shared.fetch_theme(80).is_none());
        assert!(shared.fetch_theme(0).is_none());
        assert_eq!(server.asked().len(), 3);
        // Read again, it is there once.
        server.answer(one(77));
        shared.fetch_theme(77).unwrap();
        assert_eq!(cached_unlisted(inbox, ACCOUNT), vec![made]);
        for id in 100..170 {
            server.answer(one(id));
            shared.fetch_theme(id).unwrap();
        }
        let kept = cached_unlisted(inbox, ACCOUNT);
        assert_eq!((kept.len(), line_id(&kept[63])), (MAX_UNLISTED, Some(169)));
    });
}

#[test]
fn a_theme_made_for_one_chat_comes_with_the_sync_in_both_looks() {
    fixture(|shared, server, inbox| {
        let look = |id, of, dark, color: i32| Record::Theme(ThemeRow {
            theme_id: id, fallback_color: Some(color.into()), reverse_radial: false, label: "Custom\tTheme".into(),
            background_url: Some(format!("https://scontent.xx.fbcdn.net/{id}.jpg")), normal_theme_id: of, dark, parts: [color; 9],
        });
        let stop = |id, kind, index, color| Record::GradientColor(GradientColor { theme_id: id, index, color, kind });
        shared.learn_themes(&[
            stop(77, 2, 2000, -5), stop(77, 0, 0, -3), stop(78, 2, 2000, -6), stop(77, 1, 1000, -4),
            look(77, None, false, -10), look(78, Some(77), true, -20),
        ]);
        let made = shared.fetch_theme(77).unwrap();
        let fields: Vec<&str> = made.split('\t').collect();
        assert_eq!(&fields[..7], ["77", "Custom Theme", "-10", "-3", "-4", "-5", "https://scontent.xx.fbcdn.net/77.jpg"]);
        assert_eq!((fields[8], fields[11], fields[12]), ("-20", "-6", "https://scontent.xx.fbcdn.net/78.jpg"));
        assert!(server.asked().is_empty(), "nothing is asked for");
        assert_eq!(cached_unlisted(inbox, ACCOUNT), vec![made]);
        // The dark look is no theme of its own, and a changed color is worn at once.
        shared.learn_themes(&[stop(78, 2, 2000, -7)]);
        assert_eq!(cached_unlisted(inbox, ACCOUNT).len(), 1);
        assert!(shared.fetch_theme(77).unwrap().contains("\t-7\t"));
    });
}

#[test]
fn a_failed_or_unknown_answer_keeps_the_list_and_is_not_retried() {
    fixture(|shared, server, inbox| {
        server.answer(themes(&[11]));
        let kept = shared.fetch_themes().unwrap();
        server.answer(json!({"something_else": []}));
        assert!(shared.fetch_themes().is_none());
        lock(&server.answers).push_back((500, json!({"data": themes(&[99])})));
        assert!(shared.fetch_themes().is_none());
        // No answer at all.
        assert!(shared.fetch_themes().is_none());
        assert_eq!(server.asked().len(), 4);
        assert_eq!(cached(inbox, ACCOUNT), kept);
    });
}

#[test]
fn a_stopped_session_asks_nothing() {
    fixture(|shared, server, _| {
        server.answer(themes(&[11]));
        shared.stop.store(true, Ordering::Release);
        assert!(shared.fetch_themes().is_none());
        assert!(shared.search_stickers("cat").is_none());
        assert!(server.asked().is_empty());
    });
}

fn stickers(ids: &[i64]) -> Value {
    json!({"edges": ids.iter().map(|id| json!({"node": {"id": id.to_string(), "label": "Cat",
        "image": {"uri": format!("https://scontent.xx.fbcdn.net/{id}.png")}}})).collect::<Vec<_>>(),
        "page_info": {"has_next_page": false, "end_cursor": null}})
}

#[test]
fn only_a_listed_sticker_can_be_asked_for_or_sent() {
    fixture(|shared, server, _| {
        assert!(!shared.listed_sticker(31));
        assert!(shared.queue_listed_sticker("42", 31, None).is_none());
        server.answer(json!({"sticker_search": {"sticker_results": stickers(&[31])}}));
        assert_eq!(shared.search_stickers(" cat ").unwrap(), ["31\tCat"]);
        assert!(server.asked()[0].contains("search_query%22%3A%22cat%22"));
        assert!(shared.listed_sticker(31) && !shared.listed_sticker(32));
        assert_eq!(
            shared.sticker_address(31).as_deref(),
            Some("https://scontent.xx.fbcdn.net/31.png")
        );
        assert!(shared.queue_listed_sticker("42", 32, None).is_none());
        assert!(shared.queue_listed_sticker("not a chat", 31, None).is_none());
        assert!(shared.queue_listed_sticker("42", 31, None).is_some());
        // Nothing to say is nothing to ask.
        assert!(shared.search_stickers("  ").is_none());
        assert_eq!(server.asked().len(), 1);
    });
}

#[test]
fn a_sticker_is_not_queued_while_sending_is_off() {
    fixture(|shared, server, _| {
        server.answer(json!({"sticker_search": {"sticker_results": stickers(&[31])}}));
        shared.search_stickers("cat").unwrap();
        shared.set_sending_allowed(false);
        assert!(shared.queue_listed_sticker("42", 31, None).is_none());
        assert!(lock(&shared.outgoing).is_empty());
    });
}

fn tray(next: Option<&str>, packs: &[i64]) -> Value {
    json!({"id": "900", "tray_packs": {
        "edges": packs.iter().map(|id| json!({"node": {"id": id.to_string(), "name": "Pack",
            "thumbnail_image": {"uri": format!("https://{}/{id}.png", if *id == 22 { "example.invalid" } else { "scontent.xx.fbcdn.net" })}}})).collect::<Vec<_>>(),
        "page_info": {"has_next_page": next.is_some(), "end_cursor": next}}})
}

#[test]
fn the_tray_pages_only_when_asked_and_stops_at_a_repeated_cursor() {
    fixture(|shared, server, _| {
        // Nothing has been listed, so there is nothing more to ask for.
        assert_eq!(shared.sticker_tray(true).unwrap(), ["0"]);
        assert!(server.asked().is_empty());
        server.answer(json!({"picker_plugins": {"sticker_picker": {"sticker_store": tray(Some("c1"), &[21])}}}));
        assert_eq!(shared.sticker_tray(false).unwrap(), ["1", "21\tPack"]);
        server.answer(json!({"fetch__StickerStore": tray(Some("c2"), &[22])}));
        assert_eq!(shared.sticker_tray(true).unwrap(), ["1", "22\tPack"]);
        assert!(server.asked()[1].contains("after_cursor%22%3A%22c1%22"));
        server.answer(json!({"fetch__StickerStore": tray(Some("c2"), &[23])}));
        assert_eq!(shared.sticker_tray(true).unwrap(), ["0", "23\tPack"]);
        // Covers are remembered page after page, and only from Messenger's own hosts.
        assert_eq!(shared.pack_cover_address(21).as_deref(), Some("https://scontent.xx.fbcdn.net/21.png"));
        assert!(shared.pack_cover_address(23).is_some());
        assert!(shared.pack_cover_address(22).is_none() && shared.pack_cover_address(24).is_none());
        assert_eq!(shared.sticker_tray(true).unwrap(), ["0"]);
        assert_eq!(server.asked().len(), 3);
    });
}

#[test]
fn a_pack_pages_by_itself() {
    fixture(|shared, server, _| {
        let mut first = stickers(&[31]);
        first["page_info"] = json!({"has_next_page": true, "end_cursor": "p1"});
        server.answer(json!({"sticker_pack": {"id": "21", "stickers": first}}));
        assert_eq!(shared.sticker_pack(21, false).unwrap(), ["1", "31\tCat"]);
        // Another pack has nothing to continue.
        assert_eq!(shared.sticker_pack(22, true).unwrap(), ["0"]);
        server.answer(json!({"node": {"id": "21", "stickers": stickers(&[32])}}));
        assert_eq!(shared.sticker_pack(21, true).unwrap(), ["0", "32\tCat"]);
        assert_eq!(shared.sticker_pack(21, true).unwrap(), ["0"]);
        assert_eq!(server.asked().len(), 2);
        assert!(shared.listed_sticker(31) && shared.listed_sticker(32));
        assert!(shared.sticker_pack(0, false).is_none());
    });
}

#[test]
fn a_sticker_that_moves_is_found_by_its_moving_picture() {
    fixture(|shared, _, _| {
        let sticker = |id: i64, moving: &str| Sticker {
            id, label: String::new(), picture: format!("https://scontent.xx.fbcdn.net/{id}.png"), moving: moving.into(),
        };
        lock(&shared.catalog).learn(&[
            sticker(1, "https://scontent.xx.fbcdn.net/1.webp"),
            sticker(2, ""),
            sticker(3, "https://example.invalid/3.webp"),
        ]);
        assert_eq!(shared.moving_sticker_address(1).as_deref(), Some("https://scontent.xx.fbcdn.net/1.webp"));
        for still in [2, 3, 4] {
            assert_eq!(shared.moving_sticker_address(still), None);
        }
    });
}

#[test]
fn remembered_stickers_are_bounded_and_need_an_allowed_address() {
    let mut memory = Memory::default();
    let sticker = |id: i64, host: &str| Sticker {
        id,
        label: String::new(),
        picture: format!("https://{host}/{id}.png"),
        moving: String::new(),
    };
    assert!(memory.learn(&[sticker(1, "example.invalid")]).is_empty());
    let many: Vec<_> = (1..=MAX_STICKERS_KNOWN as i64 + 5)
        .map(|id| sticker(id, "scontent.xx.fbcdn.net"))
        .collect();
    memory.learn(&many);
    // Seen again, it takes no second place.
    memory.learn(&many[10..20]);
    assert_eq!(memory.pictures.len(), MAX_STICKERS_KNOWN);
    assert_eq!(memory.order.len(), MAX_STICKERS_KNOWN);
    assert!(!memory.pictures.contains_key(&1));
    assert!(memory.pictures.contains_key(&(MAX_STICKERS_KNOWN as i64 + 5)));
}

#[test]
fn a_listed_theme_may_be_chosen_for_everyone() {
    fixture(|shared, server, inbox| {
        let known = |theme| super::super::manage::known_theme(inbox, ACCOUNT, theme);
        assert!(!known(11));
        server.answer(themes(&[11]));
        shared.fetch_themes().unwrap();
        assert!(known(11));
        assert!(!known(12));
    });
}

#[test]
fn a_chats_theme_is_the_one_its_latest_row_named() {
    use messenger_protocol::lightspeed::ThreadSource;
    let row = |theme: Option<i64>, source: ThreadSource| {
        let Record::Thread(mut thread) = super::super::tests::thread(42, 1, "Sample") else {
            unreachable!()
        };
        thread.theme_id = theme;
        thread.source = source;
        Record::Thread(thread)
    };
    let mut known = super::super::Themes::default();
    assert_eq!(known.theme_id(42), 0);
    known.update(&[row(Some(11), ThreadSource::DeleteThenInsert)]);
    assert_eq!(known.theme_id(42), 11);
    assert!(std::mem::take(&mut known.ids_changed));
    // A short update row that names none says nothing.
    let update = ThreadSource::UpdateOrInsert;
    known.update(&[row(None, update)]);
    assert_eq!(known.theme_id(42), 11);
    assert!(!known.ids_changed);
    known.update(&[row(None, ThreadSource::DeleteThenInsert)]);
    assert_eq!(known.theme_id(42), -1);
    assert!(known.ids_changed);
}

fn blocked_page(ids: &[i64], next: Option<&str>) -> Value {
    json!({"blocked_messenger_contacts": {
        "edges": ids.iter().map(|id| json!({"node": {"id": id.to_string(), "name": format!("Person {id}")}})).collect::<Vec<_>>(),
        "page_info": {"has_next_page": next.is_some(), "end_cursor": next}}})
}

#[test]
fn the_blocked_list_is_read_in_pages_with_one_read_each() {
    fixture(|shared, server, _| {
        server.answer(blocked_page(&[11, 12], Some("c1")));
        server.answer(blocked_page(&[13], None));
        let found = shared.fetch_blocked().unwrap();
        assert_eq!(found, ["11", "Person 11", "12", "Person 12", "13", "Person 13"]);
        let asked = server.asked();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].contains("doc_id=2539302297"));
        assert!(asked[0].contains("fb_api_req_friendly_name=FetchBlockedMessengerContactsQuery"));
        assert!(asked[0].contains("variables=%7B%22after%22%3Anull%2C%22first%22%3A100%7D"), "{}", asked[0]);
        assert!(asked[1].contains("%22after%22%3A%22c1%22"), "{}", asked[1]);
        // Nothing the server was asked is a change: no mutation document is named.
        assert!(asked.iter().all(|body| !body.contains("mutation")));
    });
}

#[test]
fn the_blocked_list_is_asked_at_most_once_a_minute() {
    fixture(|shared, server, _| {
        let start = Instant::now();
        server.answer(blocked_page(&[11], None));
        let first = shared.fetch_blocked_at(start).unwrap();
        // Sooner than a minute: the same answer, no request.
        assert_eq!(shared.fetch_blocked_at(start + Duration::from_secs(59)), Some(first.clone()));
        assert_eq!(server.asked().len(), 1);
        server.answer(blocked_page(&[11, 12], None));
        let later = shared.fetch_blocked_at(start + Duration::from_secs(60)).unwrap();
        assert_eq!(later.len(), 4);
        assert_eq!(server.asked().len(), 2);
    });
}

#[test]
fn a_failed_blocked_list_is_not_retried_within_the_minute() {
    fixture(|shared, server, _| {
        let start = Instant::now();
        server.answer(blocked_page(&[11], Some("c1")));
        server.answer(json!({"something_else": []}));
        // The second page is not a page: no half list.
        assert!(shared.fetch_blocked_at(start).is_none());
        assert!(shared.fetch_blocked_at(start + Duration::from_secs(30)).is_none());
        assert_eq!(server.asked().len(), 2);
        server.answer(blocked_page(&[11], None));
        assert_eq!(shared.fetch_blocked_at(start + Duration::from_secs(61)).unwrap().len(), 2);
        // An error status.
        lock(&server.answers).push_back((500, json!({"data": blocked_page(&[99], None)})));
        assert!(shared.fetch_blocked_at(start + Duration::from_secs(200)).is_none());
    });
}

#[test]
fn a_stopped_session_does_not_ask_for_the_blocked_list() {
    fixture(|shared, server, _| {
        server.answer(blocked_page(&[11], None));
        shared.stop.store(true, Ordering::Release);
        assert!(shared.fetch_blocked().is_none());
        assert!(server.asked().is_empty());
    });
}

#[test]
fn only_ids_of_the_last_answered_blocked_list_count() {
    fixture(|shared, server, _| {
        assert!(!shared.messenger_blocked(11));
        server.answer(blocked_page(&[11, 12], None));
        shared.fetch_blocked().unwrap();
        assert!(shared.messenger_blocked(11) && shared.messenger_blocked(12));
        assert!(!shared.messenger_blocked(13));
        // A name is never taken for an id.
        assert!(!shared.messenger_blocked(0));
    });
}

#[test]
fn a_failed_blocked_list_says_only_what_kind_of_failure() {
    fixture(|shared, server, _| {
        lock(&server.answers).push_back((200, json!({"errors": [{"message": "secret words", "code": 1675030}]})));
        assert!(shared.fetch_blocked().is_none());
        assert_eq!(shared.blocked_why(), "errors");
        server.answer(json!({"someone_else": {}}));
        assert!(shared.fetch_blocked_at(Instant::now() + Duration::from_secs(61)).is_none());
        assert_eq!(shared.blocked_why(), "no list in the answer");
        lock(&server.answers).push_back((500, json!({})));
        assert!(shared.fetch_blocked_at(Instant::now() + Duration::from_secs(122)).is_none());
        assert_eq!(shared.blocked_why(), "status 5xx");
    });
}

/// One field of a form body as the server got it.
fn form_field(body: &str, name: &str) -> String {
    let raw = body
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no {name} in {body}"));
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'%' => {
                out.push(u8::from_str_radix(&raw[at + 1..at + 3], 16).unwrap());
                at += 3;
            }
            b'+' => {
                out.push(b' ');
                at += 1;
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap()
}

fn visible(on: bool) -> Value {
    json!({"viewer": {"chat_visibility": on, "chat_visibility_on_facebook": on,
        "chat_visibility_on_messenger": on}})
}

fn presence_page(on: bool, policy: &str) -> Value {
    json!({"viewer": {"chat_online_policy": policy, "chat_visibility_on_messenger": on,
        "chat_allowlist": [], "chat_blocklist": []}})
}

fn changed(on: bool) -> Value {
    json!({"update_presence_settings": {"viewer": {"chat_visibility": on}}})
}

fn live(shared: &Shared) {
    shared.set_phase(Phase::Live);
}

fn says(outcome: &str, state: &str) -> Vec<String> {
    vec![outcome.to_owned(), state.to_owned()]
}

#[test]
fn active_status_is_read_from_the_visibility_and_the_policy_once() {
    fixture(|shared, server, _| {
        server.answer(visible(true));
        server.answer(presence_page(true, "BLOCKLIST"));
        assert_eq!(shared.fetch_active_status(), Some(true));
        let asked = server.asked();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].contains("doc_id=29103741732595267"), "{}", asked[0]);
        assert_eq!(form_field(&asked[0], "variables"), "{}");
        assert!(asked[1].contains("doc_id=26468865619408173"), "{}", asked[1]);
        // Nothing here is a change.
        assert!(asked.iter().all(|body| !body.contains("9444355898946246")));
        assert_eq!(lock(&shared.catalog).own_policy.as_deref(), Some("BLOCKLIST"));
    });
}

#[test]
fn active_status_is_asked_at_most_once_a_minute() {
    fixture(|shared, server, _| {
        let start = Instant::now();
        server.answer(visible(false));
        server.answer(presence_page(false, "ALLOWLIST"));
        assert_eq!(shared.fetch_active_status_at(start, false), Some(false));
        // Sooner than a minute: the same answer, no request.
        assert_eq!(shared.fetch_active_status_at(start + Duration::from_secs(59), false), Some(false));
        assert_eq!(server.asked().len(), 2);
        server.answer(visible(true));
        server.answer(presence_page(true, "ALLOWLIST"));
        assert_eq!(shared.fetch_active_status_at(start + Duration::from_secs(60), false), Some(true));
        assert_eq!(server.asked().len(), 4);
    });
}

#[test]
fn a_failed_active_status_read_is_not_retried_within_the_minute() {
    fixture(|shared, server, _| {
        let start = Instant::now();
        lock(&server.answers).push_back((200, json!({"errors": [{"message": "secret words"}]})));
        assert_eq!(shared.fetch_active_status_at(start, false), None);
        assert_eq!(shared.fetch_active_status_at(start + Duration::from_secs(30), false), None);
        // The failed visibility read does not go on to the settings page.
        assert_eq!(server.asked().len(), 1);
        lock(&server.answers).push_back((500, json!({})));
        assert_eq!(shared.fetch_active_status_at(start + Duration::from_secs(61), false), None);
        assert_eq!(server.asked().len(), 2);
        // A transport failure too.
        assert_eq!(shared.fetch_active_status_at(start + Duration::from_secs(122), false), None);
        assert_eq!(server.asked().len(), 3);
    });
}

#[test]
fn a_settings_page_that_fails_keeps_the_visibility_and_the_policy_known_before() {
    fixture(|shared, server, _| {
        let start = Instant::now();
        server.answer(visible(false));
        server.answer(presence_page(false, "BLOCKLIST"));
        assert_eq!(shared.fetch_active_status_at(start, false), Some(false));
        server.answer(visible(true));
        server.answer(json!({"viewer": {}}));
        assert_eq!(shared.fetch_active_status_at(start + Duration::from_secs(61), false), Some(true));
        assert_eq!(lock(&shared.catalog).own_policy.as_deref(), Some("BLOCKLIST"));
    });
}

#[test]
fn a_stopped_session_does_not_ask_for_active_status() {
    fixture(|shared, server, _| {
        live(shared);
        server.answer(visible(true));
        shared.stop.store(true, Ordering::Release);
        assert_eq!(shared.fetch_active_status(), None);
        assert_eq!(shared.set_active_status(false), says("refused", ""));
        assert!(server.asked().is_empty());
    });
}

#[test]
fn turning_active_status_off_is_one_change_and_a_read_back() {
    fixture(|shared, server, _| {
        live(shared);
        server.answer(changed(false));
        server.answer(visible(false));
        assert_eq!(shared.set_active_status(false), says("done", "off"));
        let asked = server.asked();
        assert_eq!(asked.len(), 2, "one change, one read back");
        assert!(asked[0].contains("doc_id=9444355898946246"), "{}", asked[0]);
        assert!(asked[0].contains("fb_api_req_friendly_name=UpdatePresenceSettingsMutation"));
        let input: Value = serde_json::from_str(&form_field(&asked[0], "variables")).unwrap();
        assert_eq!(
            input,
            json!({"input": {"online_policy": "ALLOWLIST", "web_allowlist": [],
                "web_visibility": false, "actor_id": ACCOUNT, "client_mutation_id": "1"}}),
            "no read has said that Messenger has a status of its own"
        );
        assert!(asked[1].contains("doc_id=29103741732595267"), "{}", asked[1]);
        // The read back is what the screen is told next, with no further request.
        assert_eq!(shared.fetch_active_status(), Some(false));
        assert_eq!(server.asked().len(), 2);
        assert!(!lock(&shared.catalog).changing);
    });
}

#[test]
fn turning_active_status_on_sends_the_policy_the_page_named() {
    fixture(|shared, server, _| {
        live(shared);
        let start = Instant::now();
        server.answer(visible(false));
        server.answer(presence_page(false, "BLOCKLIST"));
        assert_eq!(shared.fetch_active_status_at(start, false), Some(false));
        server.answer(changed(true));
        server.answer(visible(true));
        assert_eq!(shared.set_active_status_at(true, start + Duration::from_secs(5)), says("done", "on"));
        let asked = server.asked();
        assert_eq!(asked.len(), 4);
        let input: Value = serde_json::from_str(&form_field(&asked[2], "variables")).unwrap();
        assert_eq!(
            input,
            json!({"input": {"online_policy": "BLOCKLIST", "web_allowlist": null,
                "web_blocklist": null, "web_visibility": true, "platform": "MESSENGER",
                "actor_id": ACCOUNT, "client_mutation_id": "1"}})
        );
    });
}

#[test]
fn turning_on_without_a_known_policy_asks_nothing() {
    fixture(|shared, server, _| {
        live(shared);
        server.answer(changed(true));
        assert_eq!(shared.set_active_status(true), says("unavailable", ""));
        assert!(server.asked().is_empty());
        assert!(!lock(&shared.catalog).changing);
    });
}

#[test]
fn nothing_changes_while_sending_is_off_or_the_session_is_not_live() {
    fixture(|shared, server, _| {
        // Not live yet.
        assert_eq!(shared.set_active_status(false), says("refused", ""));
        live(shared);
        shared.set_sending_allowed(false);
        assert_eq!(shared.set_active_status(false), says("refused", ""));
        assert_eq!(shared.set_active_status(true), says("refused", ""));
        shared.set_sending_allowed(true);
        shared.set_phase(Phase::Disconnected);
        assert_eq!(shared.set_active_status(false), says("refused", ""));
        assert!(server.asked().is_empty());
        // Reading is open to a session that may not send.
        shared.set_sending_allowed(false);
        server.answer(visible(true));
        server.answer(presence_page(true, "ALLOWLIST"));
        assert_eq!(shared.fetch_active_status(), Some(true));
        assert_eq!(server.asked().len(), 2);
    });
}

#[test]
fn a_change_that_is_on_its_way_is_not_joined_by_another() {
    fixture(|shared, server, _| {
        live(shared);
        lock(&shared.catalog).changing = true;
        assert_eq!(shared.set_active_status(false), says("refused", ""));
        assert!(server.asked().is_empty());
    });
}

#[test]
fn a_change_the_server_refuses_is_not_repeated_and_shows_what_is_true() {
    fixture(|shared, server, _| {
        live(shared);
        lock(&server.answers).push_back((200, json!({"errors": [{"message": "secret words", "code": 1}],
            "data": null})));
        server.answer(visible(true));
        assert_eq!(shared.set_active_status(false), says("failed", "on"));
        // One change and one read back, and no more.
        let asked = server.asked();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].contains("doc_id=9444355898946246"));
        assert!(asked[1].contains("doc_id=29103741732595267"));
        assert!(!lock(&shared.catalog).changing);
    });
}

#[test]
fn a_change_whose_read_back_disagrees_is_not_done() {
    fixture(|shared, server, _| {
        live(shared);
        server.answer(changed(false));
        server.answer(visible(true));
        assert_eq!(shared.set_active_status(false), says("failed", "on"));
        assert_eq!(server.asked().len(), 2);
    });
}

#[test]
fn a_change_whose_read_back_fails_says_no_state_and_the_next_read_asks_again() {
    fixture(|shared, server, _| {
        live(shared);
        server.answer(changed(false));
        lock(&server.answers).push_back((500, json!({})));
        // The server's own answer is all there is to go on; it is not kept as a read.
        assert_eq!(shared.set_active_status(false), says("done", "off"));
        assert!(lock(&shared.catalog).own_active.is_none());
        server.answer(visible(false));
        server.answer(presence_page(false, "ALLOWLIST"));
        assert_eq!(shared.fetch_active_status(), Some(false));
        assert_eq!(server.asked().len(), 4);
    });
}

#[test]
fn a_change_that_gets_no_answer_at_all_is_not_retried() {
    fixture(|shared, server, _| {
        live(shared);
        // The server answers nothing: neither the change nor the read back.
        assert_eq!(shared.set_active_status(false), says("failed", ""));
        assert_eq!(server.asked().len(), 2);
    });
}

#[test]
fn the_read_back_is_not_held_back_by_the_minute() {
    fixture(|shared, server, _| {
        live(shared);
        let start = Instant::now();
        server.answer(visible(true));
        server.answer(presence_page(true, "ALLOWLIST"));
        assert_eq!(shared.fetch_active_status_at(start, false), Some(true));
        server.answer(changed(false));
        server.answer(visible(false));
        assert_eq!(shared.set_active_status_at(false, start + Duration::from_secs(1)), says("done", "off"));
        assert_eq!(server.asked().len(), 4);
        assert_eq!(shared.fetch_active_status_at(start + Duration::from_secs(2), false), Some(false));
        assert_eq!(server.asked().len(), 4);
    });
}

fn gif_result(id: &str, title: &str, links: &[(&str, &str)]) -> Value {
    json!({"app_fbid": "1", "result_id": id, "result_type": "ANIMATION",
        "source": {"title": title}, "result_next_cursor": "c",
        "media": links.iter().map(|(format, url)| json!({"format": format, "width": 200, "height": 100,
            "size_bytes": 5000, "url": url})).collect::<Vec<_>>()})
}

fn gifs(results: Vec<Value>) -> Value {
    json!({"comet_external_media": {"result_group": [{"results": results}]}})
}

fn cats() -> Value {
    gifs(vec![
        gif_result("a", "Cat loaf", &[
            ("GIF", "https://media2.giphy.com/a/200.gif"),
            ("MP4", "https://media2.giphy.com/a/200.mp4"),
        ]),
        gif_result("b", "", &[("GIF", "https://scontent.xx.fbcdn.net/b.gif")]),
        // Nowhere this app downloads from.
        gif_result("c", "Elsewhere", &[("GIF", "https://example.invalid/c.gif")]),
        gif_result("d", "Plain link", &[("GIF", "http://media2.giphy.com/d.gif")]),
    ])
}

#[test]
fn a_gif_search_lists_numbers_and_titles_and_no_link_crosses() {
    fixture(|shared, server, _| {
        server.answer(cats());
        let lines = shared.search_gifs(" cat ").unwrap();
        assert_eq!(lines, ["1\t200x100\tCat loaf", "2\t200x100\t"]);
        let asked = &server.asked()[0];
        assert!(asked.contains("doc_id=23910503388569859"));
        assert!(asked.contains("search_query%22%3A%22cat%22"));
        assert!(asked.contains("query_type%22%3A%22SEARCH"));
        assert_eq!(shared.gif_why(), "");
        // What the person sees is the smallest moving file; what is sent depends on the route.
        assert_eq!(shared.gif_preview_file(1).unwrap().url, "https://media2.giphy.com/a/200.gif");
        assert_eq!(shared.gif_send_file(1, true).unwrap().kind, GifKind::Mp4);
        assert_eq!(shared.gif_send_file(1, false).unwrap().kind, GifKind::Gif);
        assert_eq!(shared.gif_send_file(2, true).unwrap().url, "https://scontent.xx.fbcdn.net/b.gif");
        // Only a number this session was given names a GIF.
        for unknown in [0, 3, 4, -1, 99] {
            assert!(shared.gif_preview_file(unknown).is_none() && shared.gif_send_file(unknown, false).is_none());
            assert!(shared.gif_preview(unknown).is_none() && shared.gif_file(unknown, false).is_none());
        }
        // A new search gives new numbers.
        server.answer(cats());
        assert_eq!(shared.search_gifs("cat").unwrap(), ["3\t200x100\tCat loaf", "4\t200x100\t"]);
    });
}

#[test]
fn no_words_ask_for_the_trending_gifs_and_bad_words_ask_nothing() {
    fixture(|shared, server, _| {
        server.answer(cats());
        assert_eq!(shared.search_gifs("   ").unwrap().len(), 2);
        let asked = &server.asked()[0];
        assert!(asked.contains("query_type%22%3A%22TRENDING"));
        assert!(asked.contains("search_query%22%3A%22%22"));
        assert!(shared.search_gifs("two\nlines").is_none());
        assert_eq!(shared.gif_why(), "words refused");
        assert!(shared.search_gifs(&"x".repeat(101)).is_none());
        assert_eq!(server.asked().len(), 1);
    });
}

#[test]
fn a_search_may_be_made_with_sending_off_and_a_gif_may_not_be_sent() {
    fixture(|shared, server, _| {
        shared.set_sending_allowed(false);
        server.answer(cats());
        assert_eq!(shared.search_gifs("cat").unwrap().len(), 2);
        assert!(shared.gif_preview_file(1).is_some());
        // Nothing is chosen for sending, and so nothing is downloaded for it.
        assert!(shared.gif_send_file(1, true).is_none() && shared.gif_send_file(1, false).is_none());
        assert!(shared.gif_file(1, true).is_none());
        shared.set_sending_allowed(true);
        assert!(shared.gif_send_file(1, true).is_some());
        shared.set_sending_allowed(false);
        assert!(shared.gif_send_file(1, true).is_none());
        assert!(lock(&shared.outgoing).is_empty());
    });
}

#[test]
fn a_failed_gif_search_says_why_in_a_kind_and_keeps_the_list() {
    fixture(|shared, server, _| {
        server.answer(cats());
        shared.search_gifs("cat").unwrap();
        server.answer(json!({"something_else": []}));
        assert!(shared.search_gifs("dog").is_none());
        assert_eq!(shared.gif_why(), "no list in the answer");
        lock(&server.answers).push_back((500, json!({"data": cats()})));
        assert!(shared.search_gifs("dog").is_none());
        assert_eq!(shared.gif_why(), "status 5xx");
        lock(&server.answers).push_back((200, json!({"errors": [{"message": "secret words"}]})));
        assert!(shared.search_gifs("dog").is_none());
        assert_eq!(shared.gif_why(), "errors");
        // No answer at all.
        assert!(shared.search_gifs("dog").is_none());
        assert_eq!(shared.gif_why(), "transport");
        // The earlier list still names its GIFs, and a good answer clears the kind.
        assert!(shared.gif_preview_file(1).is_some());
        server.answer(gifs(Vec::new()));
        assert_eq!(shared.search_gifs("dog").unwrap(), Vec::<String>::new());
        assert_eq!(shared.gif_why(), "");
        assert_eq!(server.asked().len(), 6);
    });
}

#[test]
fn a_stopped_session_asks_for_no_gifs() {
    fixture(|shared, server, _| {
        server.answer(cats());
        shared.stop.store(true, Ordering::Release);
        assert!(shared.search_gifs("cat").is_none());
        assert!(server.asked().is_empty());
    });
}

#[test]
fn gifs_remembered_are_bounded_and_only_from_hosts_the_downloader_takes() {
    let mut memory = Memory::default();
    let many: Vec<Gif> = (0..MAX_GIFS_KNOWN + 50)
        .map(|n| Gif {
            id: n.to_string(),
            title: String::new(),
            files: vec![GifFile { kind: GifKind::Gif, url: format!("https://i.giphy.com/{n}.gif"), width: 1, height: 1, bytes: 1 }],
        })
        .collect();
    assert_eq!(memory.learn_gifs(many).len(), MAX_GIFS_KNOWN + 50);
    assert_eq!(memory.gifs.len(), MAX_GIFS_KNOWN);
    assert!(!memory.gifs.contains_key(&1) && memory.gifs.contains_key(&(MAX_GIFS_KNOWN as i64 + 50)));
    let elsewhere = Gif {
        id: "x".into(),
        title: "x".into(),
        files: vec![GifFile { kind: GifKind::Gif, url: "https://i.giphy.com.evil.test/x.gif".into(), width: 1, height: 1, bytes: 1 }],
    };
    assert!(memory.learn_gifs(vec![elsewhere]).is_empty());
}

#[test]
fn a_file_is_what_its_own_header_says() {
    assert_eq!(sniff(b"GIF89a\x01\x00\x01\x00"), Some(GifKind::Gif));
    assert_eq!(sniff(b"GIF87a\x01\x00\x01\x00"), Some(GifKind::Gif));
    assert_eq!(sniff(b"RIFF\x10\x00\x00\x00WEBPVP8 "), Some(GifKind::Webp));
    assert_eq!(sniff(b"\x00\x00\x00\x18ftypmp42\x00\x00"), Some(GifKind::Mp4));
    for other in [&b"<html>not a gif</html>"[..], b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0d", b"GIF", b"", b"\xff\xd8\xff\xe0JFIF\x00\x01"] {
        assert_eq!(sniff(other), None, "{other:?}");
    }
}
