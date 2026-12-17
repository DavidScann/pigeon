//! Synthetic, offline fixture builder for the Java/JNI inbox reader regression.

use messenger_android::incoming_message::{IncomingWireText, apply_compact_text_batch};
use messenger_core::sqlite::inbox::InboxStore;
use messenger_protocol::incoming_message::{NativeThreadKeyInput, ResolvedThreadContext};
use std::{error::Error, path::Path};

fn fixture(name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let oracle = include_str!("../../../evidence/authentication/a05-successor-b05/compact-oracle.tsv");
    let hex = oracle
        .lines()
        .find_map(|line| {
            line.split_once('\t')
                .filter(|(key, _)| *key == name)
                .map(|(_, value)| value)
        })
        .ok_or("synthetic compact record is missing")?;
    Ok(hex
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair)?;
            Ok(u8::from_str_radix(pair, 16)?)
        })
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(1).ok_or("database path is required")?;
    let direct = fixture("direct")?;
    let peer = fixture("peer_precedence")?;
    let participants = ["7", "8"];
    let context = ResolvedThreadContext {
        account_id: "7",
        key: NativeThreadKeyInput::OtherUser {
            viewer: 7,
            other_user: 8,
        },
        participant_ids: &participants,
        other_participant_ids: &[],
    };
    let incoming = [
        IncomingWireText {
            record: &direct,
            context,
        },
        IncomingWireText {
            record: &peer,
            context,
        },
    ];
    let mut store = InboxStore::open(Path::new(&path), "7")?;
    apply_compact_text_batch(
        &mut store,
        "7",
        None,
        "seq:synthetic-inbox-reader",
        &incoming,
    )?;
    Ok(())
}
