//! Sends pieces of pictures again that got lost. The engine does so only over a stream of its own that both sides
//! agreed on, which Messenger's phones don't offer: they ask for the lost piece, and expect the same one once more.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// What is older would come too late to be shown.
const KEPT: Duration = Duration::from_millis(1_000);
/// The answer to an earlier question may still be on its way.
const PAUSE: Duration = Duration::from_millis(60);
/// How much of what goes out may be pieces that went before. More of them only fill a connection that is full already.
const SHARE: usize = 4;

struct Piece {
    number: u16,
    sent: Instant,
    again: Option<Instant>,
    bytes: Vec<u8>,
}

/// The last pieces that were sent, encrypted as they were.
pub struct Again {
    form: u8,
    pieces: VecDeque<Piece>,
}

impl Again {
    /// `form` is the number by which the descriptions name that of the pictures.
    pub fn new(form: u8) -> Self {
        Self { form, pieces: VecDeque::new() }
    }

    /// Keeps `bytes` if they are a piece of a picture. Says whether they are.
    pub fn sent(&mut self, bytes: &[u8], now: Instant) -> bool {
        while self.pieces.front().is_some_and(|piece| now.saturating_duration_since(piece.sent) > KEPT) {
            self.pieces.pop_front();
        }
        // Version 2 of RTP, then the form, whose first bit marks the last piece of a picture, and the number.
        if let [first, form, high, low, ..] = *bytes
            && first >> 6 == 2
            && form & 0x7f == self.form
        {
            self.pieces.push_back(Piece { number: u16::from_be_bytes([high, low]), sent: now, again: None, bytes: bytes.to_vec() });
            return true;
        }
        false
    }

    /// The other side misses a piece. `None` if it is gone, or comes already.
    pub fn missed(&mut self, number: u16, now: Instant) -> Option<Vec<u8>> {
        let recent = |at: Instant| now.saturating_duration_since(at) <= KEPT;
        let twice = self.pieces.iter().filter(|piece| piece.again.is_some_and(recent)).count();
        if twice * SHARE > self.pieces.len() {
            return None;
        }
        let piece = self.pieces.iter_mut().rev().find(|piece| piece.number == number && recent(piece.sent))?;
        if piece.again.is_some_and(|again| now.saturating_duration_since(again) < PAUSE) {
            return None;
        }
        piece.again = Some(now);
        Some(piece.bytes.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_piece_is_sent_again_for_as_long_as_it_helps() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut again = Again::new(108);
        let piece = |number: u8, form: u8| [0x80, form, 0, number, 5, 5];
        for number in 0..20 {
            assert!(again.sent(&piece(number, if number == 19 { 0x80 | 108 } else { 108 }), at(number.into())));
        }
        assert!(!again.sent(&piece(30, 111), at(20)) && !again.sent(&[0x80, 206, 0, 31], at(20)));
        assert_eq!(again.missed(3, at(30)), Some(piece(3, 108).to_vec()));
        assert_eq!(again.missed(19, at(30)), Some(piece(19, 0x80 | 108).to_vec()));
        assert_eq!((again.missed(30, at(30)), again.missed(31, at(30)), again.missed(99, at(30))), (None, None, None));
        assert_eq!(again.missed(3, at(60)), None, "it is on its way");
        assert!(again.missed(3, at(100)).is_some(), "lost again");
        assert!((4..8).all(|number| again.missed(number, at(100)).is_some()));
        assert_eq!(again.missed(9, at(100)), None, "the connection is full");
        assert_eq!(again.missed(18, at(1_500)), None, "too late");
    }
}
