//! Text that an input method is still composing. The system counts in UTF-16.
use std::ops::Range;

pub fn len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The part of `text` in a UTF-16 range, widened to whole characters, and its true range.
pub fn slice(text: &str, range: Range<usize>) -> (&str, Range<usize>) {
    let (mut from, mut to) = ((text.len(), len(text)), (text.len(), len(text)));
    let mut at = 0;
    for (byte, c) in text.char_indices() {
        let end = at + c.len_utf16();
        if range.start < end {
            from = from.min((byte, at));
        }
        if range.end <= at {
            to = to.min((byte, at));
        }
        at = end;
    }
    let to = to.max(from);
    (&text[from.0..to.0], from.1..to.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_count_utf16() {
        let text = "aя👍б";
        assert_eq!(len(text), 5);
        assert_eq!(slice(text, 0..2), ("aя", 0..2));
        assert_eq!(slice(text, 2..4), ("👍", 2..4));
        assert_eq!(slice(text, 3..5), ("👍б", 2..5));
        assert_eq!(slice(text, 4..99), ("б", 4..5));
        assert_eq!(slice(text, 1..1), ("", 1..1));
        assert_eq!(slice(text, 9..9), ("", 5..5));
        assert_eq!(slice("", 0..1), ("", 0..0));
    }
}
