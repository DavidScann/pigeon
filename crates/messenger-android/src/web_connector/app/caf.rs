//! Puts the Opus sound of an Ogg file into a Core Audio file, which iOS can play. The sound itself
//! is copied as it is, never decoded.

/// The parts of one page: whether it continues a packet, its lacing values and its bytes.
struct Page<'a> { continued: bool, serial: u32, lacing: &'a [u8], body: &'a [u8] }

fn page(bytes: &[u8]) -> Option<(Page<'_>, &[u8])> {
    let head = bytes.get(..27).filter(|head| head.starts_with(b"OggS\0"))?;
    let lacing = bytes.get(27..27 + usize::from(head[26]))?;
    let start = 27 + lacing.len();
    let end = start + lacing.iter().map(|n| usize::from(*n)).sum::<usize>();
    let page = Page { continued: head[5] & 1 != 0, serial: u32::from_le_bytes(head[14..18].try_into().ok()?), lacing, body: bytes.get(start..end)? };
    Some((page, &bytes[end..]))
}

/// Every packet of the first stream. A cut-off end keeps what came before it.
fn packets(mut bytes: &[u8]) -> Vec<Vec<u8>> {
    let (mut out, mut open, mut serial) = (Vec::new(), Vec::new(), None);
    while let Some((page, rest)) = page(bytes) {
        bytes = rest;
        if *serial.get_or_insert(page.serial) != page.serial { continue; }
        if !page.continued { open.clear(); }
        let mut at = 0;
        for lace in page.lacing {
            open.extend_from_slice(&page.body[at..at + usize::from(*lace)]);
            at += usize::from(*lace);
            if *lace < 255 { out.push(std::mem::take(&mut open)); }
        }
    }
    out
}

/// How many samples at 48 kHz a packet holds, by its first bytes (RFC 6716, section 3.1).
fn samples(packet: &[u8]) -> Option<u32> {
    let head = *packet.first()?;
    let config = head >> 3;
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config & 3)],
        12..=15 => [480, 960][usize::from(config & 1)],
        _ => [120, 240, 480, 960][usize::from(config & 3)],
    };
    let count = match head & 3 { 0 => 1, 1 | 2 => 2, _ => u32::from(*packet.get(1)? & 63) };
    (1..=48).contains(&count).then_some(frame * count).filter(|samples| *samples <= 5_760)
}

/// Seven bits a byte, the high ones first.
fn number(out: &mut Vec<u8>, value: u32) {
    for shift in [28, 21, 14, 7] {
        if value >> shift != 0 { out.push((value >> shift & 0x7f) as u8 | 0x80); }
    }
    out.push((value & 0x7f) as u8);
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], bytes: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(&(bytes.len() as i64).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// The same sound in the other wrapping, or None for anything but an Opus stream in Ogg.
pub(super) fn from_ogg(bytes: &[u8]) -> Option<Vec<u8>> {
    let packets = packets(bytes);
    let head = packets.first().filter(|head| head.len() >= 19 && head.starts_with(b"OpusHead"))?;
    let channels = u32::from(head[9]);
    if !(1..=2).contains(&channels) { return None; }
    let skipped = u32::from(u16::from_le_bytes([head[10], head[11]]));
    // The second packet is the tags.
    let sound: Vec<_> = packets.iter().skip(2).filter_map(|packet| Some((packet, samples(packet)?))).collect();
    let each = sound.first()?.1;
    let even = sound.iter().all(|(_, samples)| *samples == each);
    let all: i64 = sound.iter().map(|(_, samples)| i64::from(*samples)).sum();

    let mut out = b"caff\0\x01\0\0".to_vec();
    let mut desc = 48_000f64.to_be_bytes().to_vec();
    desc.extend_from_slice(b"opus");
    for value in [0, 0, if even { each } else { 0 }, channels, 0] { desc.extend_from_slice(&value.to_be_bytes()); }
    chunk(&mut out, b"desc", &desc);
    let mut table = (sound.len() as i64).to_be_bytes().to_vec();
    table.extend_from_slice(&(all - i64::from(skipped)).max(0).to_be_bytes());
    table.extend_from_slice(&skipped.to_be_bytes());
    table.extend_from_slice(&0u32.to_be_bytes());
    let mut data = vec![0; 4];
    for (packet, samples) in &sound {
        number(&mut table, packet.len() as u32);
        if !even { number(&mut table, *samples); }
        data.extend_from_slice(packet);
    }
    chunk(&mut out, b"pakt", &table);
    chunk(&mut out, b"data", &data);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ogg(packets: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for packet in packets {
            let mut lacing = vec![255; packet.len() / 255];
            lacing.push((packet.len() % 255) as u8);
            out.extend_from_slice(b"OggS\0\0");
            out.extend_from_slice(&[0; 20]);
            out.push(lacing.len() as u8);
            out.extend_from_slice(&lacing);
            out.extend_from_slice(packet);
        }
        out
    }

    const HEAD: &[u8] = b"OpusHead\x01\x01\x38\x01\x80\xbb\0\0\0\0\0";

    #[test]
    fn packets_are_copied_with_their_sizes_and_times() {
        // 20 ms each, the second longer than one lacing value and than one size byte.
        let long = [&[0x78][..], &[7; 299]].concat();
        let caf = from_ogg(&ogg(&[HEAD, b"OpusTags", &[0x78, 1, 2], &long])).unwrap();
        assert_eq!((&caf[..12], &caf[28..32], &caf[40..44]), (&b"caff\0\x01\0\0desc"[..], &b"opus"[..], &960u32.to_be_bytes()[..]));
        let table = caf.windows(4).position(|w| w == b"pakt").unwrap() + 12;
        assert_eq!(caf[table..table + 8], 2i64.to_be_bytes());
        assert_eq!(caf[table + 8..table + 16], (1920i64 - 312).to_be_bytes());
        assert_eq!(caf[table + 24..table + 27], [3, 0x82, 0x2c]);
        assert!(caf.ends_with(&[&[0, 0, 0, 0, 0x78, 1, 2][..], &long].concat()));
    }

    #[test]
    fn anything_else_is_left_alone() {
        for bytes in [&b""[..], b"OggS", b"RIFF....", &ogg(&[b"vorbis, not opus....", b"tags", b"x"]), &ogg(&[HEAD, b"OpusTags"])] {
            assert!(from_ogg(bytes).is_none());
        }
        let whole = ogg(&[HEAD, b"OpusTags", &[0x78, 1, 2], &[0x78, 3]]);
        for end in 0..whole.len() { let _ = from_ogg(&whole[..end]); }
    }

    /// `PIGEON_OGG=in.ogg PIGEON_CAF=out.caf cargo test … -- --ignored caf` for a look with other tools.
    #[test]
    #[ignore = "needs a sound file"]
    fn caf_of_a_file() {
        let bytes = std::fs::read(std::env::var("PIGEON_OGG").unwrap()).unwrap();
        std::fs::write(std::env::var("PIGEON_CAF").unwrap(), from_ogg(&bytes).unwrap()).unwrap();
    }
}
