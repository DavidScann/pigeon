//! Times as Messenger's web page writes them.

use chrono::{DateTime, Datelike, Local, TimeZone};

pub fn now_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64) }

fn local(at_ms: i64) -> DateTime<Local> { Local.timestamp_millis_opt(at_ms).single().unwrap_or_default() }

/// How long ago, in the chat list: "now", "5m", "4h", "2d", "3w", "1y".
pub fn ago(at_ms: i64, now_ms: i64) -> String {
    let minutes = (now_ms - at_ms).max(0) / 60_000;
    match minutes {
        0 => "now".into(),
        ..60 => format!("{minutes}m"),
        ..1_440 => format!("{}h", minutes / 60),
        ..10_080 => format!("{}d", minutes / 1_440),
        ..525_600 => format!("{}w", minutes / 10_080),
        _ => format!("{}y", minutes / 525_600),
    }
}

/// Over messages after a pause: the time today, the weekday this week, else the date.
pub fn divider(at_ms: i64, now_ms: i64) -> String {
    let (at, now) = (local(at_ms), local(now_ms));
    let days = (now.date_naive() - at.date_naive()).num_days();
    let form = match days {
        0 => "%H:%M",
        1..=6 => "%a %H:%M",
        _ if at.year() == now.year() => "%-d %b, %H:%M",
        _ => "%-d %b %Y, %H:%M",
    };
    at.format(form).to_string()
}

pub fn same_day(one: i64, other: i64) -> bool { local(one).date_naive() == local(other).date_naive() }

pub fn full(at_ms: i64) -> String { local(at_ms).format("%A, %-d %B %Y, %H:%M").to_string() }

pub fn active(until_ms: i64, last_ms: i64, now_ms: i64) -> Option<String> {
    if until_ms > now_ms { return Some("Active now".into()); }
    if last_ms <= 0 { return None; }
    let minutes = ((now_ms - last_ms) / 60_000).max(1);
    match minutes {
        ..60 => Some(format!("Active {minutes}m ago")),
        ..1_440 => Some(format!("Active {}h ago", minutes / 60)),
        _ => None,
    }
}

pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.).round() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short_in_the_list_and_whole_in_the_chat() {
        const MINUTE: i64 = 60_000;
        let now = 1_800_000_000_000;
        for (minutes, words) in [(0, "now"), (5, "5m"), (59, "59m"), (60, "1h"), (1_439, "23h"), (1_440, "1d"), (10_080, "1w"), (600_000, "1y")] {
            assert_eq!(ago(now - minutes * MINUTE, now), words);
        }
        assert_eq!(ago(now + 9, now), "now");
        let noon = Local.with_ymd_and_hms(2026, 12, 23, 12, 0, 0).unwrap().timestamp_millis();
        let day = 1_440 * MINUTE;
        assert_eq!([0, 1, 10, 400].map(|days| divider(noon - days * day, noon)), ["12:00", "Tue 12:00", "13 Dec, 12:00", "18 Nov 2025, 12:00"]);
        assert_eq!(active(now + 1, 0, now).as_deref(), Some("Active now"));
        assert_eq!((active(0, now - 5 * MINUTE, now).as_deref(), active(0, 0, now), active(0, now - 3 * day, now)), (Some("Active 5m ago"), None, None));
        assert_eq!((clock(65.4), clock(-1.)), ("1:05".into(), "0:00".into()));
    }
}
