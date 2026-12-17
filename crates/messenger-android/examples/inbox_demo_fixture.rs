//! Deterministic, synthetic local inbox for the isolated Android test launcher.
//! The reader shows raw thread and sender IDs, so use legible opaque labels.

use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, InboxPage, InboxStore};
use std::{error::Error, path::PathBuf};

const OWNER: &str = "demo";
const GROUP: &str = "Riverside Night Market";
const EPOCH_MS: u64 = 1_760_000_000_000;
const PAGE: usize = 50;

// Each pair of neighboring conversations ties on time, including the two
// conversations spanning the first page boundary in both lists.
const FRIENDS: [&str; 55] = [
    "Minh Nguyễn",
    "Nora Brooks",
    "Diego Lunares",
    "Mei Chen",
    "Amara Shah",
    "Jonas Weber",
    "Mai Phạm",
    "Dara Kim",
    "Leila Haddad",
    "Kai Silva",
    "Hana Mori",
    "Ana Costa",
    "Ravi Patel",
    "Elena Cruz",
    "Owen Park",
    "Inès Dubois",
    "Tomás Vega",
    "Mina Seo",
    "Maya James",
    "Eli Walker",
    "Aisha Khan",
    "Duy Trần",
    "Grace Lin",
    "Jules Martin",
    "Quỳnh Lê",
    "Sam Rivera",
    "Zoe Chen",
    "Ari Lane",
    "Anika Rao",
    "Ben Hayes",
    "Châu Đỗ",
    "Noah Bell",
    "Priya Roy",
    "Iris Ng",
    "Liam Reid",
    "Ánh Võ",
    "Mia Hart",
    "Finn West",
    "Kira Tan",
    "Dan Jones",
    "Nina Rossi",
    "Theo Blake",
    "Lily Wu",
    "Kim Hoàng",
    "Luca Moretti",
    "Tara Scott",
    "Bảo Trần",
    "Yuki Sato",
    "Rose Nguyen",
    "Linh Vũ",
    "Milo Finch",
    "Ava Reed",
    "Sofia Ortiz",
    "Omar Ali",
    "Thảo Bùi",
];

fn market_message(n: u64) -> String {
    let stall = [
        "bread",
        "ceramics",
        "flower",
        "tea",
        "noodle",
        "fruit",
        "book",
        "ice cream",
        "print",
        "dumpling",
        "lemonade",
        "pastry",
        "music",
    ][(n / 10) as usize];
    match n {
        120 => "Coffee by the river before we pack up? ☕".into(),
        90 => "I’ll bring iced coffee for the afternoon shift.".into(),
        60 => "Look for the blue lantern by the bridge. 🏮".into(),
        30 => "Anyone want a COFFEE before we open?".into(),
        _ => match n % 10 {
            0 => format!("Can we make room for the {stall} stall?"),
            1 => format!("The {stall} team just got here."),
            2 => format!("I saved two tables for the {stall} stall."),
            3 => format!("Which side is the {stall} stall on?"),
            4 => format!("The {stall} stall is on the garden side."),
            5 => format!("I’ve got the {stall} sign."),
            6 => format!("The {stall} team needs one more chair."),
            7 => format!("I left a folding chair by the {stall} table."),
            8 => format!("Great, the {stall} stall is ready!"),
            _ => format!("Thanks for helping the {stall} team."),
        },
    }
}

fn messages() -> Vec<InboxMessage> {
    let mut rows = Vec::new();
    for n in 0..=120 {
        rows.push(InboxMessage {
            id: format!("market/{n:03}"),
            thread_id: GROUP.into(),
            sender_id: ["Mai Trần", "Sam Lee", "Jo Baker", "An Phan"][n as usize % 4].into(),
            body: market_message(n),
            timestamp_ms: EPOCH_MS + (n / 2) * 60_000,
        });
    }
    for (index, friend) in FRIENDS.iter().enumerate() {
        let (older, head) = [
            (
                "Coffee on the terrace?",
                "Meet me at the café on Nguyễn Huệ.",
            ),
            (
                "I found the little coffee shop.",
                "They have fresh bread today!",
            ),
            (
                "Do you want coffee after the ride?",
                "Let’s take the riverside path.",
            ),
            ("I’ll bring a pot of coffee.", "The picnic starts at noon."),
            ("Two iced coffees?", "I’m outside the library."),
            (
                "Coffee and a walk tomorrow?",
                "The forecast looks good for a hike.",
            ),
            (
                "We can get coffee before the train.",
                "See you at the station.",
            ),
            (
                "Save me a seat at the coffee table.",
                "I’m bringing the card games.",
            ),
            (
                "Could we try the new coffee place?",
                "There’s a quiet courtyard out back.",
            ),
            ("Thanks for the coffee!", "I’ll get lunch next time."),
            (
                "Want to grab coffee this weekend?",
                "Saturday works for me. 🌿",
            ),
        ][index % 11];
        let time = EPOCH_MS - (index as u64 / 2 + 1) * 60_000;
        for (suffix, body, timestamp_ms) in [("a", older, time - 3_600_000), ("b", head, time)] {
            rows.push(InboxMessage {
                id: format!("chat/{:02}/{suffix}", FRIENDS.len() - index),
                thread_id: (*friend).into(),
                sender_id: (*friend).into(),
                body: body.into(),
                timestamp_ms,
            });
        }
    }
    rows
}

fn check_page(label: &str, page: InboxPage, count: usize, more: bool) -> Option<String> {
    assert_eq!(page.messages.len(), count, "{label}");
    assert_eq!(page.next_cursor.is_some(), more, "{label}");
    let first = page.messages.first().unwrap();
    let last = page.messages.last().unwrap();
    println!("{label} ({count})  {first:?}  …  {last:?}");
    page.next_cursor
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = PathBuf::from(std::env::args_os().nth(1).ok_or("database path required")?);
    if path.try_exists()? {
        return Err("refusing to modify an existing database".into());
    }
    let batch = InboxBatch {
        account: OWNER.into(),
        expected_checkpoint: None,
        next_checkpoint: "local-market-sample".into(),
        messages: messages(),
    };
    let commit = InboxStore::open(&path, OWNER)?.apply_batch(&batch)?;
    assert_eq!(commit.inserted, 231);
    let db = InboxStore::open_read_only(&path, OWNER)?;
    let next = check_page("threads 1", db.threads_page(OWNER, None, PAGE)?, PAGE, true);
    check_page(
        "threads 2",
        db.threads_page(OWNER, next.as_deref(), PAGE)?,
        6,
        false,
    );
    let next = check_page(
        "coffee 1",
        db.search_page(OWNER, "coffee", None, PAGE)?,
        PAGE,
        true,
    );
    check_page(
        "coffee 2",
        db.search_page(OWNER, "coffee", next.as_deref(), PAGE)?,
        8,
        false,
    );
    let mut cursor = None;
    for (i, count) in [PAGE, PAGE, 21].into_iter().enumerate() {
        let page = db.history_page(OWNER, GROUP, cursor.as_deref(), PAGE)?;
        cursor = check_page(&format!("market {}", i + 1), page, count, i < 2);
    }
    let matches = db.search_page(OWNER, "lantern", None, PAGE)?;
    assert_eq!(matches.messages[0].id, "market/060");
    check_page("lantern", matches, 1, false);
    let anchor = db.history_from_message(OWNER, GROUP, "market/060", PAGE)?;
    let next = check_page("anchor 1", anchor, PAGE, true);
    check_page(
        "anchor 2",
        db.history_page(OWNER, GROUP, next.as_deref(), PAGE)?,
        11,
        false,
    );
    Ok(())
}
