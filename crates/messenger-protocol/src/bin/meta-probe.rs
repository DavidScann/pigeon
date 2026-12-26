//! Manual live check for the Messenger web-session connector.
//!
//! Never run by tests. It does nothing until invoked by hand with a session
//! file, and it prints no cookies, tokens or message bodies.
//!
//! ```text
//! meta-probe --session <path> [--connect] [--list-threads]
//!            [--send <thread_key> <text> --i-have-approval]
//! ```
//!
//! The session file is the Android stored record:
//! `{"schema":1,"host":"facebook.com","account":"<c_user>","cookie":"<header>"}`.

use std::{
    collections::BTreeMap,
    process::ExitCode,
    time::{Duration, Instant},
};

use messenger_protocol::{
    connector::{
        Bootstrap, Connector, ConnectorEvent, ReqwestHttp, TungsteniteTransport, fetch_bootstrap,
    },
    lightspeed::{Record, ThreadEncryption},
    web_session::{WebHost, WebSessionCookies},
};

const SYNC_WINDOW: Duration = Duration::from_secs(30);
const SEND_WINDOW: Duration = Duration::from_secs(15);
const POLL_STEP: Duration = Duration::from_millis(500);
const NAME_LIMIT: usize = 24;
const USAGE: &str = "usage: meta-probe --session <path> [--connect] [--list-threads] \
                     [--send <thread_key> <text> --i-have-approval]";

struct Args {
    session: String,
    connect: bool,
    list_threads: bool,
    send: Option<(i64, String)>,
    approved: bool,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut session = None;
    let mut parsed = Args {
        session: String::new(),
        connect: false,
        list_threads: false,
        send: None,
        approved: false,
    };
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--session" => session = Some(args.next().ok_or("--session needs a path")?),
            "--connect" => parsed.connect = true,
            "--list-threads" => parsed.list_threads = true,
            "--i-have-approval" => parsed.approved = true,
            "--send" => {
                let key = args.next().ok_or("--send needs a thread key and text")?;
                let text = args.next().ok_or("--send needs a thread key and text")?;
                let key = key.parse().map_err(|_| "thread key must be an integer")?;
                parsed.send = Some((key, text));
            }
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    parsed.session = session.ok_or("--session is required")?;
    if parsed.send.is_some() && !parsed.approved {
        return Err("--send works only together with --i-have-approval".into());
    }
    if parsed.approved && parsed.send.is_none() {
        return Err("--i-have-approval is only meaningful with --send".into());
    }
    Ok(parsed)
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<(), String> {
    let record = std::fs::read(&args.session).map_err(|_| "cannot read the session file")?;
    let cookies = WebSessionCookies::from_android_record(&record)
        .map_err(|error| format!("session file rejected: {error:?}"))?;
    let host = match session_host(&record).as_deref() {
        Some("messenger.com") => WebHost::Messenger,
        _ => WebHost::Facebook,
    };
    let http = ReqwestHttp::new().map_err(|error| format!("{error}"))?;
    let bootstrap = match fetch_bootstrap(&http, &cookies, host) {
        Ok(bootstrap) => bootstrap,
        Err(error) => {
            println!("account matches: no ({error:?})");
            return Err("bootstrap failed".into());
        }
    };
    report_bootstrap(&bootstrap);
    if !(args.connect || args.list_threads || args.send.is_some()) {
        return Ok(());
    }
    let mut connector = Connector::new(&cookies, &bootstrap);
    let request = connector
        .connect_request()
        .map_err(|error| format!("{error}"))?;
    let transport = TungsteniteTransport::connect(&request)
        .map_err(|error| format!("gateway connect failed: {error}"))?;
    connector.connect(transport);
    connector
        .request_initial_sync()
        .map_err(|error| format!("{error}"))?;
    let threads = sync_for_a_while(&mut connector);
    report_sync(&threads, args.list_threads);
    if let Some((thread_key, text)) = &args.send {
        let otid = connector
            .send_text(*thread_key, text)
            .map_err(|error| format!("{error}"))?;
        println!("sent otid: {otid}");
        println!(
            "confirmed within 15s: {}",
            wait_for_confirmation(&mut connector, otid)
        );
    }
    connector.disconnect();
    Ok(())
}

/// The host field of the stored record, which the cookie parser validates.
fn session_host(record: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(record).ok()?;
    Some(value.get("host")?.as_str()?.to_owned())
}

fn report_bootstrap(bootstrap: &Bootstrap) {
    let page = &bootstrap.page;
    println!("account matches: yes");
    let fields = [
        ("fb_dtsg", !page.fb_dtsg().is_empty()),
        ("lsd", !page.lsd().is_empty()),
        ("current_user", true),
        ("gateway.app_id", !page.gateway().app_id().is_empty()),
        ("gateway.endpoint", page.gateway().endpoint().is_some()),
        (
            "gateway.dgw_version",
            page.gateway().dgw_version().is_some(),
        ),
        (
            "gateway.app_version",
            page.gateway().app_version().is_some(),
        ),
        ("gateway.auth_type", page.gateway().auth_type().is_some()),
        ("mqtt_client_id", !page.mqtt_client_id().is_empty()),
        ("sync_params", true),
        ("sprinkle", page.sprinkle().is_some()),
        ("jazoest", page.jazoest().is_some()),
        ("comet_req", page.comet_req().is_some()),
        ("lightspeed_version", page.lightspeed_version().is_some()),
        ("initial_lightspeed", !page.initial_lightspeed().is_empty()),
    ];
    for (name, found) in fields {
        println!("field {name}: {}", if found { "found" } else { "missing" });
    }
    println!("initial payload bytes: {}", bootstrap.page_bytes);
}

#[derive(Default)]
struct SyncSummary {
    by_type: BTreeMap<&'static str, usize>,
    threads: Vec<(i64, ThreadEncryption, Option<String>)>,
    synced: usize,
    errors: usize,
    disconnected: bool,
}

fn sync_for_a_while(connector: &mut Connector) -> SyncSummary {
    let mut summary = SyncSummary::default();
    let deadline = Instant::now() + SYNC_WINDOW;
    while Instant::now() < deadline && summary.synced < 3 && !summary.disconnected {
        for event in connector.poll(Instant::now(), POLL_STEP) {
            match event {
                ConnectorEvent::Records { records, .. } => {
                    for record in records {
                        *summary.by_type.entry(kind_name(&record)).or_default() += 1;
                        if let Record::Thread(thread) = record {
                            summary.threads.push((
                                thread.thread_key,
                                thread.encryption(),
                                thread.name,
                            ));
                        }
                    }
                }
                ConnectorEvent::Synced { .. } => summary.synced += 1,
                ConnectorEvent::Error { .. } => summary.errors += 1,
                ConnectorEvent::Disconnected { .. } => summary.disconnected = true,
                _ => {}
            }
        }
    }
    summary
}

fn report_sync(summary: &SyncSummary, list_threads: bool) {
    println!("databases synced: {} of 3", summary.synced);
    println!("error events: {}", summary.errors);
    println!(
        "disconnected: {}",
        if summary.disconnected { "yes" } else { "no" }
    );
    for (kind, count) in &summary.by_type {
        println!("records {kind}: {count}");
    }
    let encrypted = summary
        .threads
        .iter()
        .filter(|(_, e, _)| *e == ThreadEncryption::EndToEnd)
        .count();
    let plain = summary
        .threads
        .iter()
        .filter(|(_, e, _)| *e == ThreadEncryption::NotEncrypted)
        .count();
    println!("threads encrypted: {encrypted}");
    println!("threads plain: {plain}");
    println!(
        "threads unrecognized: {}",
        summary.threads.len() - encrypted - plain
    );
    if list_threads {
        for (key, encryption, name) in &summary.threads {
            let name: String = name
                .as_deref()
                .unwrap_or("")
                .chars()
                .take(NAME_LIMIT)
                .collect();
            let flag = matches!(encryption, ThreadEncryption::EndToEnd);
            println!("thread {key} encrypted={flag} name={name}");
        }
    }
}

fn wait_for_confirmation(connector: &mut Connector, otid: i64) -> &'static str {
    let deadline = Instant::now() + SEND_WINDOW;
    while Instant::now() < deadline {
        for event in connector.poll(Instant::now(), POLL_STEP) {
            match event {
                ConnectorEvent::SendConfirmed { otid: got, .. } if got == otid => return "yes",
                ConnectorEvent::SendFailed { otid: got, .. } if got == otid => return "no (failed)",
                ConnectorEvent::Disconnected { .. } => return "no (disconnected)",
                _ => {}
            }
        }
    }
    "no (timed out)"
}

fn kind_name(record: &Record) -> &'static str {
    match record {
        Record::Thread(_) => "thread",
        Record::ThreadVerified(_) => "thread_verified",
        Record::ThreadSnippet(_) => "thread_snippet",
        Record::ThreadUpdate(_) => "thread_update",
        Record::ThreadDeleted { .. } => "thread_deleted",
        Record::ThreadMovedToEncrypted { .. } => "thread_moved_to_encrypted",
        Record::ThreadArchived { .. } => "thread_archived",
        Record::ThreadMovedToInbox { .. } => "thread_moved_to_inbox",
        Record::UserBlockStatus(_) => "user_block_status",
        Record::Message(_) => "message",
        Record::MessageEdited(_) => "message_edited",
        Record::EarlierVersion(_) => "earlier_version",
        Record::MessageUnsent(_) => "message_unsent",
        Record::MessageDeleted(_) => "message_deleted",
        Record::MessagePinned(_) => "message_pinned",
        Record::PinsCleared { .. } => "pins_cleared",
        Record::SealedPin(_) => "sealed_pin",
        Record::Attachment(_) => "attachment",
        Record::AttachmentCta(_) => "attachment_cta",
        Record::SendConfirmed(_) => "send_confirmed",
        Record::SendFailed(_) => "send_failed",
        Record::Contact(_) => "contact",
        Record::Theme(_) => "theme",
        Record::GradientColor(_) => "gradient_color",
        Record::ParticipantAdded(_) => "participant_added",
        Record::ParticipantRemoved { .. } => "participant_removed",
        Record::ParticipantsCleared { .. } => "participants_cleared",
        Record::Reaction(_) => "reaction",
        Record::Typing(_) => "typing",
        Record::ReadReceipt(_) => "read_receipt",
        Record::DeliveryReceipt(_) => "delivery_receipt",
        Record::ThreadRead(_) => "thread_read",
        Record::SyncStart(_) => "sync_start",
        Record::SyncEnd(_) => "sync_end",
        Record::SyncFailed(_) => "sync_failed",
        Record::ThreadsRange(_) => "threads_range",
        Record::ThreadsRangeQuery(_) => "threads_range_query",
        Record::MessageRange(_) => "message_range",
        Record::MessageRangeLimit(_) => "message_range_limit",
        Record::AttachmentRange(_) => "attachment_range",
        Record::SequenceId { .. } => "sequence_id",
        Record::Task(_) => "task",
        Record::ThreadMute(_) => "thread mute",
        Record::Poll(_) => "poll",
        Record::Unhandled { .. } => "unhandled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        parse_args(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn send_requires_approval_and_a_session() {
        assert!(parse(&["--session", "s"]).is_ok());
        assert!(parse(&["--session", "s", "--send", "1", "hi"]).is_err());
        assert!(parse(&["--session", "s", "--send", "1", "hi", "--i-have-approval"]).is_ok());
        assert!(parse(&["--session", "s", "--i-have-approval"]).is_err());
        assert!(parse(&["--send", "1", "hi", "--i-have-approval"]).is_err());
        assert!(parse(&["--session", "s", "--send", "x", "hi", "--i-have-approval"]).is_err());
    }
}
