//! Videos that play while they come: one piece at a time, each good before anything of it is used.
//!
//! An encrypted file is authenticated as a whole only at its end. For videos the sender therefore also
//! states a tag for every [`CHUNK`] of the file, in the descriptor, which came encrypted itself. The tags are
//! over the initialization vector, the cipher text and the file's own tag taken as one run of bytes, and each
//! reaches one cipher block into the next chunk: that block is what the next chunk is decrypted with. Seen in
//! every video of Messenger's own apps (December 2026). A file without them is received whole, as before.

use super::*;
use zeroize::Zeroize;

/// What a stated tag covers, without the block it reaches into the next one.
const CHUNK: usize = 64 * 1024;
const BLOCK: usize = 16;
const TAG: usize = 10;
/// Implementation choice: what is asked for at once, about half a second of a video. Whole chunks.
pub const VIDEO_PIECE: usize = 2 * CHUNK;
/// Implementation choice: the pieces of a longer one would push all pictures out of what is kept.
const KEPT: usize = 16 * 1024 * 1024;

fn tag(key: &[u8], chunk: &[u8]) -> [u8; TAG] {
    let mut out = [0; TAG];
    out.copy_from_slice(&hmac_sha256(key, &[chunk])[..TAG]);
    out
}

/// Makes the tags of a file that is written from start to end.
pub(super) struct Tags {
    key: Zeroizing<Vec<u8>>,
    held: Vec<u8>,
    made: Vec<u8>,
}

impl Tags {
    /// `keys` as [`derived`] gives them.
    pub(super) fn new(keys: &[u8; 112]) -> Self {
        Self { key: Zeroizing::new(keys[48..80].to_vec()), held: keys[..BLOCK].to_vec(), made: Vec::new() }
    }

    pub(super) fn feed(&mut self, sealed: &[u8]) {
        self.held.extend_from_slice(sealed);
        let mut from = 0;
        while self.held.len() - from >= CHUNK + BLOCK {
            self.made.extend_from_slice(&tag(&self.key, &self.held[from..from + CHUNK + BLOCK]));
            from += CHUNK;
        }
        self.held.drain(..from);
    }

    pub(super) fn finish(mut self) -> Vec<u8> {
        for from in (0..self.held.len()).step_by(CHUNK) {
            self.made.extend_from_slice(&tag(&self.key, &self.held[from..]));
        }
        self.made
    }
}

/// The tags a video's descriptor states: `VideoTransport.Ancillary` field 6.
fn stated(payload: &[u8]) -> Option<&[u8]> {
    field(field(payload, 2)?, 6).filter(|tags| !tags.is_empty() && tags.len().is_multiple_of(TAG))
}

/// Whether this video can be played while it comes. Reads the descriptor only.
pub fn streams(payload: &[u8]) -> bool {
    descriptor(payload).is_some() && stated(payload).is_some()
}

/// `run` is what stands from chunk `first` on, up to a block into the chunk after the last. Its plain text,
/// once every chunk of it has the tag that was stated. `last` when the file ends with it.
fn opened(keys: &[u8; 112], tags: &[u8], first: usize, run: &[u8], last: bool) -> Option<Zeroizing<Vec<u8>>> {
    let ends = if last { run.len() } else { run.len().checked_sub(BLOCK)? };
    if ends == 0 || !last && !ends.is_multiple_of(CHUNK) {
        return None;
    }
    let chunks = ends.div_ceil(CHUNK);
    if last && tags.len() != (first + chunks) * TAG {
        return None;
    }
    for n in 0..chunks {
        let chunk = &run[n * CHUNK..run.len().min((n + 1) * CHUNK + BLOCK)];
        let wanted = tags.get((first + n) * TAG..(first + n + 1) * TAG)?;
        if !bool::from(tag(&keys[48..80], chunk).ct_eq(wanted)) {
            return None;
        }
    }
    let sealed = &run[BLOCK..if last { run.len().checked_sub(TAG)? } else { run.len() }];
    let decryptor = cbc::Decryptor::<Aes256>::new_from_slices(&keys[16..48], &run[..BLOCK]).ok()?;
    if last {
        return decryptor.decrypt_padded_vec::<Pkcs7>(sealed).ok().map(Zeroizing::new);
    }
    let mut plain = Zeroizing::new(sealed.to_vec());
    let (blocks, rest) = aes::cipher::Array::slice_as_chunks_mut(&mut plain[..]);
    if !rest.is_empty() {
        return None;
    }
    let mut decryptor = decryptor;
    decryptor.decrypt_blocks(blocks);
    Some(plain)
}

/// [`opened`] with the keys that fit: a video's, or else those of another type. They come with it.
fn fitting(key: &[u8], tags: &[u8], first: usize, mut run: Vec<u8>, last: bool) -> Option<(Zeroizing<[u8; 112]>, Zeroizing<Vec<u8>>)> {
    keys(MediaKind::Video, key).into_iter().chain(other_keys(key_info(MediaKind::Video), key)).find_map(|keys| {
        if first == 0 {
            run.get_mut(..BLOCK)?.copy_from_slice(&keys[..BLOCK]);
        }
        let plain = opened(&keys, tags, first, &run, last)?;
        Some((keys, plain))
    })
}

/// Bytes `from` to `to`, the last not included, of a file and how long the whole is. Fewer where it ends sooner.
fn part(response: Response, from: u64, to: u64, most: u64) -> Option<(u64, Vec<u8>)> {
    if response.status().as_u16() != 206 {
        return trouble("not in parts", 0);
    }
    let (whole, here) = ranged(response.headers().get("Content-Range")?.to_str().ok()?, from, to, most)?;
    let mut out = Vec::with_capacity(here);
    response.take(here as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() == here).then_some((whole, out))
}

/// The length of the whole file and of the part from `from` to `to`, when that is what was answered.
fn ranged(said: &str, from: u64, to: u64, most: u64) -> Option<(u64, usize)> {
    let (range, whole) = said.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let (start, end, whole): (u64, u64, u64) = (start.parse().ok()?, end.parse().ok()?, whole.parse().ok()?);
    let last = to.min(whole);
    (start == from && from < last && end.checked_add(1) == Some(last) && whole <= most).then(|| (whole, (last - from) as usize))
}

fn span(from: u64, to: u64) -> String { format!("bytes={from}-{}", to - 1) }

/// The length of the whole, in four bytes with the high one first, then the piece.
fn framed(whole: usize, piece: &[u8]) -> Option<Vec<u8>> {
    let mut out = u32::try_from(whole).ok()?.to_be_bytes().to_vec();
    out.extend_from_slice(piece);
    Some(out)
}

/// Piece `index` of a file that lies open, `size` bytes each: the length of the whole, in four bytes with the
/// high one first, then the bytes. One download, kept when the whole is short enough.
fn plain(raw: &str, index: u32, size: usize, most: usize) -> Option<Vec<u8>> {
    let url = avatar_url(raw)?;
    if let Some(data) = kept::piece(&url, index, size) {
        return Some(data);
    }
    let from = u64::from(index) * size as u64;
    let to = from + size as u64;
    let response = download(&url, |get| get.header("Range", span(from, to)))?;
    let (whole, piece) = part(response, from, to, most as u64)?;
    let out = framed(whole as usize, &piece)?;
    if whole as usize <= KEPT {
        kept::keep_piece(&url, index, size, &out);
    }
    Some(out)
}

/// How much of a song is asked for at once: about five seconds of one as Messenger keeps them.
pub const PIECE: usize = 32 * 1024;

/// A piece of a recording.
pub fn piece(raw: &str, index: u32) -> Option<Vec<u8>> { plain(raw, index, PIECE, MAX_BYTES) }

/// A piece of a video.
pub fn video_piece(raw: &str, index: u32) -> Option<Vec<u8>> { plain(raw, index, VIDEO_PIECE, MAX_LARGE_BYTES) }

impl DownloadHost {
    /// A piece of an encrypted video, as [`video_piece`] gives them. Only with the first is the length of the
    /// whole stated, and 0 with the others: it is only known once the end has been opened. What stands after
    /// that length in the last piece is filling.
    pub fn video_piece(&self, payload: &[u8], index: u32) -> Option<Vec<u8>> {
        let (d, tags) = (descriptor(payload)?, stated(payload)?);
        if let Some(data) = kept::own_piece(d.key, index) {
            return Some(data);
        }
        // The initialization vector is not in the file, so there everything stands a block earlier. It is part of
        // the keys: a run from the start begins with room for it, which [`fitting`] fills.
        let run = |first: usize, chunks: usize| -> Option<(usize, Vec<u8>)> {
            let from = (first * CHUNK).saturating_sub(BLOCK) as u64;
            let to = ((first + chunks) * CHUNK) as u64;
            let response = self.ask_part(label(MediaKind::Video), &d, Some(&span(from, to)))?;
            let (whole, bytes) = part(response, from, to, (MAX_LARGE_BYTES + BLOCK + TAG) as u64)?;
            let run = if first == 0 { [&[0; BLOCK][..], &bytes].concat() } else { bytes };
            Some((whole as usize + BLOCK, run))
        };
        let first = index as usize * (VIDEO_PIECE / CHUNK);
        if first >= tags.len() / TAG {
            return None;
        }
        let (all, bytes) = run(first, VIDEO_PIECE / CHUNK)?;
        if tags.len() / TAG != all.div_ceil(CHUNK) {
            return None;
        }
        let last = first * CHUNK + bytes.len() == all;
        // Past the last cipher text there can be nothing but the end of the file's own tag.
        if last && bytes.len() <= BLOCK + TAG {
            return None;
        }
        let (keys, mut plain) = fitting(d.key, tags, first, bytes, last)?;
        let whole = match index {
            0 if last => plain.len(),
            0 => {
                // What the sender states of the length is not always so. The end is opened instead: its last
                // chunk, and the one before when it holds less than the last block and the one that opens it.
                let from = (all - (2 * BLOCK + TAG)) / CHUNK;
                let (again, mut end) = run(from, 2)?;
                if again != all || from * CHUNK + end.len() != all {
                    return None;
                }
                if from == 0 {
                    end[..BLOCK].copy_from_slice(&keys[..BLOCK]);
                }
                from * CHUNK + opened(&keys, tags, from, &end, true)?.len()
            }
            _ => 0,
        };
        if index == 0 {
            plain.truncate(whole);
        }
        let out = framed(whole, &plain)?;
        plain.zeroize();
        if all <= KEPT {
            kept::keep_own_piece(d.key, index, &out);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_what_was_asked_for() {
        let size = PIECE as u64;
        let ask = |said, from| ranged(said, from, from + size, 8 * 1024 * 1024);
        assert_eq!(ask("bytes 0-32767/1183162", 0), Some((1_183_162, PIECE)));
        assert_eq!(ask("bytes 32768-32777/32778", size), Some((32_778, 10)), "the last one is short");
        for wrong in ["bytes 0-32767/1183162", "bytes 32768-40000/1183162", "bytes 32768-65535/*", "bytes 32768-65535/999999999", "32768-65535/70000", ""] {
            assert_eq!(ask(wrong, size), None, "{wrong}");
        }
        assert_eq!(ask("bytes 32768-32767/32768", size), None, "past the end");
        assert_eq!(ask("bytes 32768-18446744073709551615/70000", size), None);
        assert!(piece("https://example.invalid/song.mp4", 0).is_none(), "no strange host");
    }

    /// The run of a whole file with its tags.
    fn file(size: usize) -> (Vec<u8>, Zeroizing<[u8; 112]>, Vec<u8>, Vec<u8>) {
        let plain: Vec<u8> = (0..size).map(|n| (n * 7 / 5) as u8).collect();
        let sealed = seal(key_info(MediaKind::Video), &[9; 32], &plain).unwrap();
        let keys = keys(MediaKind::Video, &[9; 32]).unwrap();
        let mut tags = Tags::new(&keys);
        for bytes in sealed.chunks(50_001) {
            tags.feed(bytes);
        }
        let run = [&keys[..BLOCK], &sealed].concat();
        (plain, keys, run, tags.finish())
    }

    #[test]
    fn every_chunk_opens_by_itself_and_only_as_it_was_sent() {
        for size in [1, 15, 16, CHUNK - 27, CHUNK - 26, CHUNK - 16, CHUNK, 2 * CHUNK - 30, 2 * CHUNK - 1, 3 * CHUNK + 5] {
            let (plain, keys, run, tags) = file(size);
            assert_eq!(tags.len(), run.len().div_ceil(CHUNK) * TAG, "{size}");
            let mut got = Vec::new();
            for n in 0..size.div_ceil(CHUNK) {
                let end = run.len().min((n + 1) * CHUNK + BLOCK);
                let last = end == run.len();
                got.extend_from_slice(&opened(&keys, &tags, n, &run[n * CHUNK..end], last).unwrap_or_else(|| panic!("{size} at {n}")));
                if last {
                    break;
                }
            }
            // Only the filling after the last byte can stand in the way: it goes with the length.
            assert!(got.len() - size <= BLOCK, "{size}");
            got.truncate(size);
            assert!(got == plain, "{size}");
            let from = (run.len() - 42) / CHUNK;
            let end = opened(&keys, &tags, from, &run[from * CHUNK..], true).unwrap();
            assert_eq!(from * CHUNK + end.len(), size, "the length");
        }
        // Sealed with the keys of a picture, though the message says it is a video.
        let sealed = seal(key_info(MediaKind::Image), &[9; 32], &[7; CHUNK]).unwrap();
        let image = keys(MediaKind::Image, &[9; 32]).unwrap();
        let mut tags = Tags::new(&image);
        tags.feed(&sealed);
        let tags = tags.finish();
        let (found, plain) = fitting(&[9; 32], &tags, 0, [&[0; BLOCK][..], &sealed].concat(), true).unwrap();
        assert!(found == image && plain[..] == [7; CHUNK]);
        assert!(fitting(&[8; 32], &tags, 0, [&[0; BLOCK][..], &sealed].concat(), true).is_none(), "another key");

        let (_, keys, mut run, tags) = file(3 * CHUNK);
        assert!(opened(&keys, &tags, 0, &run[CHUNK..2 * CHUNK + BLOCK], false).is_none(), "another place");
        assert!(opened(&keys, &tags, 0, &run[..2 * CHUNK], true).is_none(), "cut short");
        assert!(opened(&keys, &tags[..TAG], 1, &run[CHUNK..2 * CHUNK + BLOCK], false).is_none(), "no tag for it");
        run[CHUNK + 100] ^= 1;
        assert!(opened(&keys, &tags, 0, &run[..CHUNK + BLOCK], false).is_some());
        assert!(opened(&keys, &tags, 1, &run[CHUNK..2 * CHUNK + BLOCK], false).is_none(), "changed on the way");
    }
}
