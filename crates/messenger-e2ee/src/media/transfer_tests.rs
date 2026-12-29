use super::super::{Descriptor, MAX_BYTES, MediaKind, open, seal};
use super::*;
use std::cell::Cell;

const KEY: [u8; 32] = [42; 32];

pub(crate) fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("messengpui-{name}-{}", OsRng.next_u64()));
    std::fs::create_dir(&path).unwrap();
    path
}

/// Removed when the test ends.
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn files(directory: &Path) -> usize {
    std::fs::read_dir(directory).map_or(0, |entries| entries.count())
}

pub(crate) fn pattern(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i * 31 % 251) as u8).collect()
}

struct Sent {
    plain: Vec<u8>,
    data: Vec<u8>,
    hash: [u8; 32],
    encrypted_hash: [u8; 32],
}

impl Sent {
    fn new(size: usize) -> Self {
        let plain = pattern(size);
        let data = seal(key_info(MediaKind::Video), &KEY, &plain).unwrap();
        let hash = Sha256::digest(&plain).into();
        let encrypted_hash = Sha256::digest(&data).into();
        Self { plain, data, hash, encrypted_hash }
    }

    fn descriptor(&self) -> Descriptor<'_> {
        Descriptor { key: &KEY, hash: &self.hash, encrypted_hash: &self.encrypted_hash, path: "/x" }
    }

    /// The same bytes, as if the sender had stated this hash of them.
    fn restated(mut self) -> Self {
        self.encrypted_hash = Sha256::digest(&self.data).into();
        self
    }
}

struct Run {
    directory: Scratch,
    progress: Progress,
}

impl Run {
    fn new() -> Self {
        Self { directory: Scratch(scratch("transfer")), progress: Progress::default() }
    }

    fn sealed(&self, sent: &Sent, stated: Option<u64>, room: u64) -> Result<Received, Refusal> {
        self.body(sent, &sent.data[..], stated, room)
    }

    fn body(&self, sent: &Sent, body: impl Read, stated: Option<u64>, room: u64) -> Result<Received, Refusal> {
        let stop = || false;
        let target = Target { directory: &self.directory.0, room, progress: &self.progress, stop: &stop };
        sealed(body, stated, MediaKind::Video, &sent.descriptor(), &target)
    }
}

const ALL: u64 = MAX_LARGE_BYTES as u64;

fn contents(fetched: Received) -> (Vec<u8>, bool) {
    match fetched {
        Received::Memory(bytes) => (bytes.to_vec(), false),
        Received::File(staged) => (std::fs::read(staged.path()).unwrap(), true),
    }
}

#[test]
fn large_attachments_are_verified_into_one_private_file() {
    // Around the piece size and the block size, past the memory limit.
    for size in [MAX_BYTES, MAX_BYTES + 1, MAX_BYTES + 15, MAX_BYTES + 16, MAX_BYTES + PIECE, MAX_BYTES + PIECE + 1] {
        let sent = Sent::new(size);
        let run = Run::new();
        let length = sent.data.len() as u64;
        let fetched = run.sealed(&sent, Some(length), ALL).unwrap();
        let Received::File(staged) = fetched else { panic!("{size}: held in memory") };
        assert_eq!(std::fs::read(staged.path()).unwrap(), sent.plain, "{size}");
        assert_eq!(files(&run.directory.0), 1, "the cipher text is gone");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(staged.path()).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(run.progress.read(), (length, length));
        let path = staged.keep();
        assert!(path.exists(), "kept for the caller");
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn what_states_a_small_length_stays_in_memory_as_before() {
    for size in [1, 15, 16, 99, MAX_BYTES - 1] {
        let sent = Sent::new(size);
        let run = Run::new();
        let (bytes, on_disk) = contents(run.sealed(&sent, Some(sent.data.len() as u64), ALL).unwrap());
        assert!(!on_disk, "{size}");
        assert_eq!(bytes, sent.plain);
        assert_eq!(files(&run.directory.0), 0);
    }
    // Without a stated length the file takes it, and the answer is the same.
    let sent = Sent::new(99);
    let run = Run::new();
    let (bytes, on_disk) = contents(run.sealed(&sent, None, ALL).unwrap());
    assert!(on_disk);
    assert_eq!(bytes, sent.plain);
}

/// Every check, for both paths. Nothing may stay on disk.
#[test]
fn a_file_that_fails_any_check_is_removed_and_never_given() {
    let size = MAX_BYTES + 100;
    let flip = |at: usize, restate: bool| {
        let mut sent = Sent::new(size);
        sent.data[at] ^= 1;
        if restate { sent.restated() } else { sent }
    };
    let mut wrong_plain = Sent::new(size);
    wrong_plain.hash[0] ^= 1;
    // The bytes and their MAC are good; only what the sender stated of them differs.
    let mut wrong_cipher = Sent::new(size);
    wrong_cipher.encrypted_hash[0] ^= 1;
    let mut short = Sent::new(size);
    short.data.truncate(short.data.len() - 16);
    let mut long = Sent::new(size);
    long.data.extend_from_slice(&[0; 16]);
    let mut odd = Sent::new(size);
    odd.data.push(0);
    let cases = [
        ("cipher hash", "not the file that was sent", flip(3, false)),
        ("MAC over the first block", "key", flip(3, true)),
        ("MAC over the last block", "key", flip(Sent::new(size).data.len() - TAG - 1, true)),
        ("the tag itself", "key", flip(Sent::new(size).data.len() - 1, true)),
        ("plain hash", "content", wrong_plain),
        ("the stated cipher hash", "not the file that was sent", wrong_cipher),
        ("short", "key", short.restated()),
        ("long", "key", long.restated()),
        ("not whole blocks", "length", odd.restated()),
    ];
    for (name, check, sent) in cases {
        for stated in [Some(sent.data.len() as u64), None] {
            let run = Run::new();
            assert_eq!(run.sealed(&sent, stated, ALL).unwrap_err(), Refusal::Failed, "{name}");
            assert_eq!(crate::media::last_trouble(), Some((check, sent.data.len() as u64)), "{name}");
            assert_eq!(files(&run.directory.0), 0, "{name}");
        }
    }
    let mut tampered = Sent::new(99);
    tampered.data[3] ^= 1;
    let run = Run::new();
    assert_eq!(run.sealed(&tampered, Some(tampered.data.len() as u64), ALL).unwrap_err(), Refusal::Failed);
    assert_eq!(crate::media::last_trouble().unwrap().0, "not the file that was sent");
    crate::media::clear_status();
    assert_eq!(crate::media::last_trouble(), None);
}

/// A sender's file sealed with the keys of another type than the message states opens all the same, held in memory
/// or in a file. Under another key it does not.
#[test]
fn a_file_sealed_with_the_keys_of_another_type_opens() {
    for size in [99, MAX_BYTES + 3 * PIECE + 5] {
        for info in [key_info(MediaKind::Image), key_info(MediaKind::Document), key_info(MediaKind::Audio), crate::media::POSTER_KEYS] {
            let mut sent = Sent::new(size);
            sent.data = seal(info, &KEY, &sent.plain).unwrap();
            let sent = sent.restated();
            let run = Run::new();
            let got = run.sealed(&sent, Some(sent.data.len() as u64), ALL).unwrap();
            assert!(contents(got).0 == sent.plain, "{info} {size}");
        }
        let mut other = Sent::new(size);
        other.data = seal(key_info(MediaKind::Image), &[1; 32], &other.plain).unwrap();
        let other = other.restated();
        let run = Run::new();
        assert_eq!(run.sealed(&other, Some(other.data.len() as u64), ALL).unwrap_err(), Refusal::Failed);
        assert_eq!(crate::media::last_trouble().unwrap().0, "key");
        assert_eq!(files(&run.directory.0), 0);
    }
}

/// The order: nothing is written in plain until the whole cipher text passed its hash and its MAC.
/// The cipher file has no name, so any name seen in the directory is a plain file.
#[test]
fn nothing_is_decrypted_before_the_cipher_text_is_verified() {
    let size = MAX_BYTES + 3 * PIECE;
    let watch = |sent: &Sent| {
        let run = Run::new();
        let named = Cell::new(0);
        let stop = || {
            named.set(named.get().max(files(&run.directory.0)));
            false
        };
        let target = Target { directory: &run.directory.0, room: ALL, progress: &run.progress, stop: &stop };
        // The cipher file's own name is gone before the first piece is read.
        let result = sealed(&sent.data[..], Some(sent.data.len() as u64), MediaKind::Video, &sent.descriptor(), &target);
        (result.is_ok(), named.get())
    };
    assert_eq!(watch(&Sent::new(size)), (true, 1));
    let mut bad = Sent::new(size);
    bad.data[size / 2] ^= 1;
    assert_eq!(watch(&bad.restated()), (false, 0), "a wrong MAC leaves no plain file at any moment");
    let mut bad = Sent::new(size);
    bad.data[size / 2] ^= 1;
    assert_eq!(watch(&bad), (false, 0), "nor does a wrong cipher hash");
}

#[test]
fn a_length_is_refused_before_and_while_it_grows() {
    struct Untouched;
    impl Read for Untouched {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("the body was read")
        }
    }
    let sent = Sent::new(99);
    let run = Run::new();
    let over = ALL + OVERHEAD + 1;
    assert_eq!(run.body(&sent, Untouched, Some(over), ALL).unwrap_err(), Refusal::TooLarge);
    assert_eq!(run.body(&sent, Untouched, Some(over), u64::MAX).unwrap_err(), Refusal::TooLarge);
    let room = MAX_BYTES as u64 + 1000;
    assert_eq!(run.body(&sent, Untouched, Some(room + OVERHEAD + 1), room).unwrap_err(), Refusal::NoRoom);
    // With no length stated, or a false one, the growing file is stopped.
    for (stated, room, why) in [
        (None, 3 * PIECE as u64, Refusal::NoRoom),
        (Some(MAX_BYTES as u64 + 100), MAX_BYTES as u64 + 100, Refusal::NoRoom),
        (None, ALL, Refusal::TooLarge),
    ] {
        let run = Run::new();
        assert_eq!(run.body(&sent, io::repeat(1), stated, room).unwrap_err(), why);
        assert_eq!(files(&run.directory.0), 0);
        assert!(run.progress.read().0 <= room.min(ALL) + OVERHEAD);
    }
    // A short body with a small stated length is held to the memory limit, not beyond.
    let run = Run::new();
    assert_eq!(run.body(&sent, io::repeat(1), Some(99), ALL).unwrap_err(), Refusal::Failed);
}

#[test]
fn cancelling_stops_the_transfer_and_leaves_nothing() {
    struct CancelAfter<'a>(usize, &'a Progress, &'a [u8]);
    impl Read for CancelAfter<'_> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                self.1.cancel();
            }
            self.0 = self.0.saturating_sub(1);
            self.2.read(into)
        }
    }
    let sent = Sent::new(MAX_BYTES + PIECE);
    let run = Run::new();
    let body = CancelAfter(3, &run.progress, &sent.data);
    assert_eq!(run.body(&sent, body, Some(sent.data.len() as u64), ALL).unwrap_err(), Refusal::Cancelled);
    assert!(run.progress.read().0 < sent.data.len() as u64);
    assert_eq!(files(&run.directory.0), 0);

    // While decrypting: the plain file goes too.
    let run = Run::new();
    let stop = || files(&run.directory.0) == 1;
    let target = Target { directory: &run.directory.0, room: ALL, progress: &run.progress, stop: &stop };
    let result = sealed(&sent.data[..], Some(sent.data.len() as u64), MediaKind::Video, &sent.descriptor(), &target);
    assert_eq!(result.unwrap_err(), Refusal::Cancelled);
    assert_eq!(files(&run.directory.0), 0);
}

#[test]
fn a_plain_body_is_bounded_and_whole() {
    let run = Run::new();
    let stop = || false;
    let target = Target { directory: &run.directory.0, room: ALL, progress: &run.progress, stop: &stop };
    let data = pattern(MAX_BYTES + 5);
    let small = &data[..100];
    let (bytes, on_disk) = contents(plain(small, Some(100), &target).unwrap());
    assert!(!on_disk && bytes == small);
    let fetched = plain(&data[..], Some(data.len() as u64), &target).unwrap();
    let (bytes, on_disk) = contents(fetched);
    assert!(on_disk && bytes == data);
    assert_eq!(files(&run.directory.0), 0, "dropped with what held it");
    // Cut short, and empty.
    assert_eq!(plain(&data[..10], Some(MAX_BYTES as u64 + 5), &target).unwrap_err(), Refusal::Failed);
    assert_eq!(plain(&data[..0], None, &target).unwrap_err(), Refusal::Failed);
    assert_eq!(plain(io::repeat(0), None, &target).unwrap_err(), Refusal::TooLarge);
    assert_eq!(files(&run.directory.0), 0);
}

/// The measurement in the report: what a receive holds at once, by the thread's own allocations.
#[test]
fn receiving_holds_the_same_memory_for_any_size() {
    let mut peaks = Vec::new();
    for mib in [5, 25, 100] {
        let sent = Sent::new(mib * 1024 * 1024);
        let run = Run::new();
        let stored = run.directory.0.join("body");
        std::fs::write(&stored, &sent.data).unwrap();
        // No stated length, so that 5 MiB takes the file path as well.
        let body = File::open(&stored).unwrap();
        let (fetched, peak) = crate::peak::measure(|| run.body(&sent, body, None, ALL));
        assert!(matches!(fetched, Ok(Received::File(_))));
        println!("PEAK receive {mib} MiB: {peak} bytes");
        peaks.push(peak);
    }
    assert!(peaks.iter().all(|peak| *peak < 512 * 1024), "{peaks:?}");
    assert!(peaks[2] < peaks[0] + 64 * 1024, "{peaks:?}");
}

#[test]
fn the_small_path_is_the_old_decryption() {
    let sent = Sent::new(4096);
    assert_eq!(open(key_info(MediaKind::Video), &sent.descriptor(), sent.data.clone(), MAX_BYTES).unwrap(), sent.plain);
}

/// `length` bytes of [`pattern`] without holding them.
struct Patterned {
    at: u64,
    length: u64,
}

impl Read for Patterned {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = (buffer.len() as u64).min(self.length - self.at) as usize;
        for (i, byte) in buffer[..count].iter_mut().enumerate() {
            *byte = ((self.at + i as u64) * 31 % 251) as u8;
        }
        self.at += count as u64;
        Ok(count)
    }
}

#[test]
fn a_file_seals_to_the_same_bytes_as_memory_does() {
    for size in [1, 15, 16, 17, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE, MAX_BYTES] {
        let mut out = Vec::new();
        let source = Patterned { at: 0, length: size as u64 };
        let sealed = seal_to(MediaKind::Video, &KEY, source, size as u64, &mut out, &Progress::default()).unwrap();
        let expected = Sent::new(size);
        assert!(out == expected.data, "{size}");
        assert_eq!(sealed.length, expected.data.len() as u64);
        assert_eq!(sealed.hash, expected.encrypted_hash);
        assert_eq!(sealed.plain_hash, expected.hash);
    }
}

#[test]
fn sealing_stops_on_cancel_and_refuses_a_short_source() {
    let cancelled = Progress::default();
    cancelled.cancel();
    let source = Patterned { at: 0, length: 100 };
    assert!(seal_to(MediaKind::Video, &KEY, source, 100, io::sink(), &cancelled).is_none());
    let short = Patterned { at: 0, length: 99 };
    assert!(seal_to(MediaKind::Video, &KEY, short, 100, io::sink(), &Progress::default()).is_none());
    let empty = Patterned { at: 0, length: 0 };
    assert!(seal_to(MediaKind::Video, &KEY, empty, 0, io::sink(), &Progress::default()).is_none());
}

#[test]
fn an_upload_body_is_counted_and_fails_once_cancelled() {
    let progress = std::sync::Arc::new(Progress::default());
    progress.begin(10);
    let mut body = Counted::new(&[7u8; 10][..], std::sync::Arc::clone(&progress));
    let mut some = [0; 4];
    assert_eq!(body.read(&mut some).unwrap(), 4);
    assert_eq!(progress.read(), (4, 10));
    progress.cancel();
    assert!(body.read(&mut some).is_err());
}

#[test]
fn sending_holds_the_same_memory_for_any_size() {
    for mib in [5u64, 25, 100] {
        let size = mib << 20;
        let (sealed, peak) = crate::peak::measure(|| {
            let source = Patterned { at: 0, length: size };
            seal_to(MediaKind::Video, &KEY, source, size, io::sink(), &Progress::default()).unwrap().length
        });
        println!("PEAK send seal {mib} MiB: {peak} bytes");
        assert!(sealed > size);
        assert!(peak < 512 * 1024, "{mib} MiB: {peak}");
    }
}
