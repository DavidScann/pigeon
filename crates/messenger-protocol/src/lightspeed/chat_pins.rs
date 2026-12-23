//! Where a thread row would say that a chat is pinned. **Not known for the web client, so
//! nothing is read.**

use super::value::Value;

/// The column of a thread row that holds the chat's tags, or `None` while it is not known. The
/// phone app reads it at 121 (counting from 0), but the web row is ordered differently and its
/// position has not been captured; a guessed index would pin and unpin chats at random. **Fill it
/// in here, and nowhere else, once a capture names it.**
const THREAD_TAGS_AT: Option<usize> = None;

/// The tag bit that says pinned.
const PINNED_TAG: i64 = 16_384;

/// Whether the row says the chat is pinned; `None` when it does not say.
pub(super) fn server_pinned(row: &[Value]) -> Option<bool> {
    pinned_at(row, THREAD_TAGS_AT)
}

fn pinned_at(row: &[Value], at: Option<usize>) -> Option<bool> {
    match row.get(at?)? {
        Value::I64(tags) => Some(tags & PINNED_TAG != 0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_read_while_the_position_is_unknown() {
        // Every column says "pinned", the app's own position among them.
        let row = vec![Value::I64(PINNED_TAG); 200];
        assert_eq!(THREAD_TAGS_AT, None);
        assert_eq!(server_pinned(&row), None);
    }

    #[test]
    fn a_filled_in_position_reads_the_pinned_bit_alone() {
        let row = [Value::I64(PINNED_TAG | 1), Value::I64(!PINNED_TAG), Value::Null];
        assert_eq!(pinned_at(&row, Some(0)), Some(true));
        assert_eq!(pinned_at(&row, Some(1)), Some(false));
        assert_eq!(pinned_at(&row, Some(2)), None);
        assert_eq!(pinned_at(&row, Some(3)), None);
    }
}
