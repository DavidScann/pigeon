//! "@Name" spans in a message. Offsets and lengths are UTF-16 code units.
//!
//! A plain (LightSpeed) message carries them as four comma-separated lists of equal length: ids,
//! offsets, lengths and types, with type `p` for a person and `t` for everyone in the chat. These
//! facts come from public unofficial clients and have not been checked against a live account.

use std::fmt;

/// Local cap, not a protocol limit. A longer list is ignored whole.
pub const MAX_MENTIONS: usize = 50;
const MAX_LIST_BYTES: usize = 2 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Mention {
    pub offset: u32,
    pub length: u32,
    /// Everyone in the chat rather than one person.
    pub everyone: bool,
    /// The person's account id. For everyone, the chat's id.
    pub id: i64,
}

impl fmt::Debug for Mention {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mention")
            .field("offset", &self.offset)
            .field("length", &self.length)
            .field("everyone", &self.everyone)
            .finish_non_exhaustive()
    }
}

/// Reads the four lists of a received row. Lists that do not line up give nothing; an entry of an
/// unknown type or with an unusable number is left out. Spans are not checked against the text.
pub fn parse_lists(ids: &str, offsets: &str, lengths: &str, types: &str) -> Vec<Mention> {
    if [ids, offsets, lengths, types].iter().any(|list| list.is_empty() || list.len() > MAX_LIST_BYTES) {
        return Vec::new();
    }
    let split = |list: &'_ str| list.split(',').map(str::to_owned).collect::<Vec<_>>();
    let (ids, offsets, lengths, types) = (split(ids), split(offsets), split(lengths), split(types));
    if ids.len() > MAX_MENTIONS || [offsets.len(), lengths.len(), types.len()].iter().any(|n| *n != ids.len()) {
        return Vec::new();
    }
    (0..ids.len())
        .filter_map(|i| {
            let everyone = match types[i].as_str() {
                "p" => false,
                "t" => true,
                _ => return None,
            };
            let id = ids[i].parse::<i64>().ok().filter(|id| everyone || *id > 0)?;
            let offset = offsets[i].parse::<u32>().ok()?;
            let length = lengths[i].parse::<u32>().ok().filter(|n| *n > 0)?;
            Some(Mention { offset, length, everyone, id })
        })
        .collect()
}

/// Whether these spans may be sent with exactly this text: in order, apart, inside it, on whole
/// characters, each starting with "@" and naming someone. An empty list fits any text.
pub fn fits(text: &str, mentions: &[Mention]) -> bool {
    if mentions.len() > MAX_MENTIONS {
        return false;
    }
    let units: Vec<u16> = if mentions.is_empty() { Vec::new() } else { text.encode_utf16().collect() };
    // A position between the two halves of a surrogate pair is not one between characters.
    let boundary = |at: usize| units.get(at).is_none_or(|unit| !(0xDC00..=0xDFFF).contains(unit));
    let mut end = 0u64;
    mentions.iter().all(|m| {
        let from = u64::from(m.offset);
        let to = from + u64::from(m.length);
        let ok = m.length > 0
            && m.id > 0
            && from >= end
            && to <= units.len() as u64
            && units[from as usize] == u16::from(b'@')
            && boundary(to as usize);
        end = to;
        ok
    })
}

/// The four lists in the order `(ids, offsets, lengths, types)`.
pub fn to_lists(mentions: &[Mention]) -> [String; 4] {
    let join = |value: &dyn Fn(&Mention) -> String| {
        mentions.iter().map(value).collect::<Vec<_>>().join(",")
    };
    [
        join(&|m| m.id.to_string()),
        join(&|m| m.offset.to_string()),
        join(&|m| m.length.to_string()),
        join(&|m| if m.everyone { "t".into() } else { "p".into() }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(offset: u32, length: u32) -> Mention {
        Mention { offset, length, everyone: false, id: 100000000000002 }
    }

    #[test]
    fn spans_are_utf16_and_must_fall_on_whole_characters() {
        // The bicycle is two code units, so "@Ann" starts at 3.
        let text = "🚲 @Ann ok";
        assert!(fits(text, &[m(3, 4)]));
        assert!(!fits(text, &[m(2, 4)]), "starts at the space");
        assert!(!fits(text, &[m(1, 3)]), "splits the pair at the start");
        assert!(!fits("@a🚲b", &[m(0, 3)]), "splits the pair at the end");
        assert!(fits("@a🚲b", &[m(0, 4)]));
        assert!(fits("@Ann", &[m(0, 4)]));
        assert!(!fits("@Ann", &[m(0, 5)]));
        assert!(!fits("@Ann", &[m(0, 0)]));
        assert!(!fits("@Ann", &[m(u32::MAX, u32::MAX)]));
        // Right-to-left text is counted in the order it is stored.
        let rtl = "مرحبا @سارة";
        assert!(fits(rtl, &[m(6, 5)]));
        assert!(!fits(rtl, &[m(0, 5)]));
    }

    #[test]
    fn spans_must_be_ordered_apart_and_name_someone() {
        let text = "@Ann @Bo";
        assert!(fits(text, &[m(0, 4), m(5, 3)]));
        assert!(!fits(text, &[m(5, 3), m(0, 4)]));
        assert!(!fits(text, &[m(0, 6), m(5, 3)]));
        assert!(!fits(text, &[Mention { id: 0, ..m(0, 4) }]));
        assert!(!fits(text, &vec![m(0, 1); MAX_MENTIONS + 1]));
        assert!(fits("", &[]));
    }

    #[test]
    fn received_lists_are_read_and_hostile_ones_dropped() {
        let parsed = parse_lists("100000000000002,7", "0,5", "4,9", "p,t");
        assert_eq!(parsed, [m(0, 4), Mention { offset: 5, length: 9, everyone: true, id: 7 }]);
        assert_eq!(to_lists(&parsed), ["100000000000002,7", "0,5", "4,9", "p,t"].map(String::from));
        for (ids, offsets, lengths, types) in [
            ("", "", "", ""),
            ("1,2", "0", "1,1", "p,p"),
            ("1", "0", "1", "p,p"),
            ("x", "0", "1", "p"),
            ("-1", "0", "1", "p"),
            ("1", "-1", "1", "p"),
            ("1", "0", "0", "p"),
            ("1", "0", "99999999999999999999", "p"),
            ("1", "0", "1", "s"),
        ] {
            assert!(parse_lists(ids, offsets, lengths, types).is_empty(), "{ids} {offsets} {lengths} {types}");
        }
        let many = vec!["1"; MAX_MENTIONS + 1].join(",");
        let types = vec!["p"; MAX_MENTIONS + 1].join(",");
        assert!(parse_lists(&many, &many, &many, &types).is_empty());
        let long = "1".repeat(MAX_LIST_BYTES + 1);
        assert!(parse_lists(&long, "0", "1", "p").is_empty());
        // One bad entry does not take the good one with it.
        assert_eq!(parse_lists("x,100000000000002", "0,0", "4,4", "p,p"), [m(0, 4)]);
        assert!(!format!("{parsed:?}").contains("100000000000002"));
    }
}
