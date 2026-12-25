//! Web addresses that stand in the text without being marked as links.
use crate::{Result, Term};
use libghostty_vt::point::{Coordinate, Point};
use std::ops::Range;

/// An address over more rows than this is not looked at whole.
const ROWS: u32 = 16;

impl Term {
    /// The address whose text covers a cell of the view, also when it is wrapped.
    pub(crate) fn written_link(&self, at: Coordinate) -> Result<Option<String>> {
        let row = |y| Ok::<_, crate::Error>(self.inner.grid_ref(Point::Viewport(Coordinate { x: 0, y }))?.row()?);
        let (mut first, mut last) = (at.y, at.y);
        while first > 0 && at.y - first < ROWS && row(first - 1)?.is_wrapped()? {
            first -= 1;
        }
        let rows = u32::from(self.inner.rows()?);
        while last + 1 < rows && last - at.y < ROWS && row(last)?.is_wrapped()? {
            last += 1;
        }
        let (mut text, mut pointed) = (String::new(), 0);
        let mut chars = ['\0'; 16];
        for y in first..=last {
            for x in 0..self.inner.cols()? {
                if (x, y) == (at.x, at.y) {
                    pointed = text.len();
                }
                // Longer clusters aren't part of an address, so any other character will do.
                match self.inner.grid_ref(Point::Viewport(Coordinate { x, y }))?.graphemes(&mut chars) {
                    Ok(0) => text.push(' '),
                    Ok(n) => text.extend(&chars[..n]),
                    Err(_) => text.push(' '),
                }
            }
        }
        Ok(addresses(&text).into_iter().find(|r| r.contains(&pointed)).map(|r| text[r].to_owned()))
    }
}

/// Where addresses stand in a text, without the punctuation around them.
fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut found = vec![];
    let mut from = 0;
    while let Some(start) = text[from..].find("http").map(|i| from + i) {
        let rest = &text[start..];
        let Some(scheme) = ["https://", "http://"].into_iter().find(|s| rest.starts_with(s)) else {
            from = start + 4;
            continue;
        };
        let ends = |c: char| c.is_whitespace() || c.is_control() || "<>\"'`|\\^{}│┃".contains(c);
        let mut url = &rest[..rest.find(ends).unwrap_or(rest.len())];
        while let Some(c) = url.chars().last() {
            let open = match c {
                ')' => '(',
                ']' => '[',
                _ => c,
            };
            // A bracket belongs to the address if it was opened in it.
            let alone = open != c && url.matches(c).count() > url.matches(open).count();
            if !alone && !".,;:!?…*".contains(c) {
                break;
            }
            url = &url[..url.len() - c.len_utf8()];
        }
        if url.len() > scheme.len() {
            found.push(start..start + url.len());
        }
        from = start + url.len().max(4);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_end_where_people_end_them() {
        for (text, urls) in [
            ("see http://localhost:3000/.", vec!["http://localhost:3000/"]),
            ("(https://a.b/c_(d)), 'http://x'", vec!["https://a.b/c_(d)", "http://x"]),
            ("http://[::1]:80/ or [http://y]", vec!["http://[::1]:80/", "http://y"]),
            ("https://ya.ru/поиск?q=1&b=2#x, дальше", vec!["https://ya.ru/поиск?q=1&b=2#x"]),
            ("http:// https httphttp://z", vec!["http://z"]),
            ("│https://a.b│", vec!["https://a.b"]),
        ] {
            let found: Vec<_> = addresses(text).into_iter().map(|r| &text[r]).collect();
            assert_eq!(found, urls, "{text}");
        }
    }

    #[test]
    fn an_address_is_found_under_the_mouse() {
        let mut t = Term::new(12, 5).unwrap();
        t.feed("你 https://example.com/long ok\r\nhttp://".as_bytes()).unwrap();
        let at = |x, y| t.written_link(Coordinate { x, y }).unwrap();
        let whole = Some("https://example.com/long".to_owned());
        assert_eq!((at(0, 0), at(2, 0), at(3, 0)), (None, None, whole.clone()));
        assert_eq!((at(0, 1), at(2, 2), at(3, 2)), (whole.clone(), whole, None));
        assert_eq!((at(0, 3), at(0, 4)), (None, None));
    }
}
