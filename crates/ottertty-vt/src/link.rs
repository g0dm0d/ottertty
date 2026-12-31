//! Links under the mouse: those a program marked, web addresses in the text, and names of files.
use crate::{Mark, Result, Term};
use libghostty_vt::{
    point::{Coordinate, Point},
    screen::CellWide,
};
use std::ops::Range;

/// A link over more rows than this is not looked at whole.
const ROWS: u32 = 16;

/// Something in the text that can be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub to: LinkTo,
    /// The cells that show it, one part for each row.
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTo {
    Url(String),
    /// What looks like the name of a file. Only the pane's computer knows whether there is one.
    File(FilePlace),
}

/// A file as a program wrote it, such as `src/main.rs:42:7`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePlace {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// A line of text, over all the rows it is wrapped to.
struct Line {
    text: String,
    /// Where the text of each cell starts, in the order of the text.
    cells: Vec<(usize, Coordinate)>,
    /// Where the text of the cell in question starts.
    pointed: usize,
}

impl Line {
    fn marks(&self, part: &Range<usize>) -> Vec<Mark> {
        marks(self.cells.iter().filter(|(at, _)| part.contains(at)).map(|(_, c)| *c))
    }
}

/// Joins cells that follow one another into one mark for each row.
fn marks(cells: impl Iterator<Item = Coordinate>) -> Vec<Mark> {
    let mut marks: Vec<Mark> = vec![];
    for c in cells {
        match marks.last_mut() {
            Some(m) if u32::from(m.row) == c.y => m.to = c.x,
            _ => marks.push(Mark { row: c.y as u16, from: c.x, to: c.x }),
        }
    }
    marks
}

impl Term {
    /// The links that a cell of the view may belong to, the most likely first.
    pub(crate) fn links(&self, at: Coordinate) -> Result<Vec<Link>> {
        if let Some(url) = self.marked_url(at)? {
            let marks = self.marked_cells(at, &url)?;
            let to = file_url(&url).map_or(LinkTo::Url(url), LinkTo::File);
            return Ok(vec![Link { to, marks }]);
        }
        let line = self.line(at)?;
        if let Some(r) = addresses(&line.text).into_iter().find(|r| r.contains(&line.pointed)) {
            return Ok(vec![Link { to: LinkTo::Url(line.text[r.clone()].to_owned()), marks: line.marks(&r) }]);
        }
        let files = files(&line.text, line.pointed).into_iter();
        Ok(files.map(|(r, place)| Link { to: LinkTo::File(place), marks: line.marks(&r) }).collect())
    }

    /// The address that the program gave a cell with OSC 8.
    fn marked_url(&self, at: Coordinate) -> Result<Option<String>> {
        let cell = self.inner.grid_ref(Point::Viewport(at))?;
        let mut buf = vec![0; 2048];
        let len = match cell.hyperlink_uri(&mut buf) {
            Err(libghostty_vt::error::Error::OutOfSpace { required }) => {
                buf.resize(required, 0);
                cell.hyperlink_uri(&mut buf)?
            }
            other => other?,
        };
        buf.truncate(len);
        Ok(String::from_utf8(buf).ok().filter(|u| !u.is_empty()))
    }

    /// The cells around one that have the same address. A program that wraps its text itself
    /// leaves blanks beside it, so those don't end it at the end of a row.
    fn marked_cells(&self, at: Coordinate, url: &str) -> Result<Vec<Mark>> {
        let cols = self.inner.cols()?;
        let same = |x, y| Ok::<_, crate::Error>(self.marked_url(Coordinate { x, y })?.as_deref() == Some(url));
        let blank = |xs: Range<u16>, y| {
            for x in xs {
                let mut chars = ['\0'; 16];
                let n = self.inner.grid_ref(Point::Viewport(Coordinate { x, y }))?.graphemes(&mut chars).unwrap_or(1);
                if chars[..n].iter().any(|c| !matches!(c, ' ' | '\0')) {
                    return Ok::<_, crate::Error>(false);
                }
            }
            Ok(true)
        };
        // The part of a row around a column that belongs to it.
        let around = |x: u16, y| {
            let (mut from, mut to) = (x, x);
            while from > 0 && same(from - 1, y)? {
                from -= 1;
            }
            while to + 1 < cols && same(to + 1, y)? {
                to += 1;
            }
            Ok::<_, crate::Error>(Mark { row: y as u16, from, to })
        };
        let mut marks = vec![around(at.x, at.y)?];
        while let first = marks[0]
            && first.row > 0
            && marks.len() < ROWS as usize
            && blank(0..first.from, first.row.into())?
        {
            let y = u32::from(first.row) - 1;
            let mut x = cols - 1;
            while x > 0 && blank(x..x + 1, y)? && !same(x, y)? {
                x -= 1;
            }
            if !same(x, y)? {
                break;
            }
            marks.insert(0, around(x, y)?);
        }
        let rows = self.inner.rows()?;
        while let last = marks[marks.len() - 1]
            && last.row + 1 < rows
            && marks.len() < 2 * ROWS as usize
            && blank(last.to + 1..cols, last.row.into())?
        {
            let y = u32::from(last.row) + 1;
            let mut x = 0;
            while x + 1 < cols && blank(x..x + 1, y)? && !same(x, y)? {
                x += 1;
            }
            if !same(x, y)? {
                break;
            }
            marks.push(around(x, y)?);
        }
        Ok(marks)
    }

    /// The line that a cell of the view is in, also when it is wrapped.
    fn line(&self, at: Coordinate) -> Result<Line> {
        let row = |y| Ok::<_, crate::Error>(self.inner.grid_ref(Point::Viewport(Coordinate { x: 0, y }))?.row()?);
        let (mut first, mut last) = (at.y, at.y);
        while first > 0 && at.y - first < ROWS && row(first - 1)?.is_wrapped()? {
            first -= 1;
        }
        let rows = u32::from(self.inner.rows()?);
        while last + 1 < rows && last - at.y < ROWS && row(last)?.is_wrapped()? {
            last += 1;
        }
        let mut line = Line { text: String::new(), cells: vec![], pointed: 0 };
        let mut chars = ['\0'; 16];
        for y in first..=last {
            for x in 0..self.inner.cols()? {
                let here = Coordinate { x, y };
                let cell = self.inner.grid_ref(Point::Viewport(here))?;
                let start = match cell.cell()?.wide()? {
                    // The second half of a wide character belongs to its first.
                    CellWide::SpacerTail => line.cells.last().map_or(0, |(at, _)| *at),
                    _ => line.text.len(),
                };
                match cell.cell()?.wide()? {
                    CellWide::SpacerTail => {}
                    // One that didn't fit went on to the next row.
                    CellWide::SpacerHead => continue,
                    // Longer clusters aren't part of a link, so any other character will do.
                    _ => match cell.graphemes(&mut chars) {
                        Ok(0) | Err(_) => line.text.push(' '),
                        Ok(n) => line.text.extend(&chars[..n]),
                    },
                }
                if here == at {
                    line.pointed = start;
                }
                line.cells.push((start, here));
            }
        }
        Ok(line)
    }
}

/// The names of files that may be meant at a place in a text, the most likely first.
fn files(text: &str, pointed: usize) -> Vec<(Range<usize>, FilePlace)> {
    let blank = |c: char| c.is_whitespace() || c.is_control() || "<>\"'`|│┃".contains(c);
    let narrow = |c: char| blank(c) || "()[]{},;=".contains(c);
    let word = |start: &dyn Fn(char) -> bool, end: &dyn Fn(char) -> bool| {
        let from = text[..pointed].char_indices().rfind(|(_, c)| start(*c)).map_or(0, |(i, c)| i + c.len_utf8());
        let to = text[pointed..].find(end).map_or(text.len(), |i| pointed + i);
        from..to.max(from)
    };
    let mut found: Vec<(Range<usize>, FilePlace)> = vec![];
    // `Read(src/main.rs)` is what agents write, and `error:src/main.rs:3` what compilers do.
    for r in [word(&blank, &blank), word(&narrow, &narrow), word(&|c| narrow(c) || c == ':', &narrow)] {
        let inner = text[r.clone()].trim_start_matches(['(', '[', '{', '*']);
        let from = r.end - inner.len();
        let whole = if inner.starts_with("file://") {
            let inner = inner.trim_end_matches(|c| ".,;:!?…*)]}".contains(c));
            file_url(inner).map(|place| (inner.len(), place))
        } else {
            file(inner)
        };
        let Some((len, place)) = whole else { continue };
        let r = from..from + len;
        // The mouse can be on a line's number, which is no name by itself.
        let number = text[..from].ends_with(':') && place.path.chars().all(|c| c.is_ascii_digit());
        if number || !r.contains(&pointed) || found.iter().any(|(_, p)| *p == place) {
            continue;
        }
        // So git calls the two sides of a change.
        let side = place.path.strip_prefix("a/").or_else(|| place.path.strip_prefix("b/"));
        let plain = side.filter(|p| !p.is_empty()).map(|p| FilePlace { path: p.into(), ..place.clone() });
        found.push((r.clone(), place));
        found.extend(plain.map(|p| (r, p)));
    }
    found
}

/// Reads the name of a file at the start of a word, with the line and column after it, and says
/// how much of the word that is.
fn file(word: &str) -> Option<(usize, FilePlace)> {
    let number = |from: usize, before: &str| {
        let rest = word[from..].strip_prefix(before)?;
        let len = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        // `10ms` is not a line.
        let ends = !rest[len..].starts_with(char::is_alphanumeric);
        let n = rest[..len].parse().ok().filter(|n| *n > 0 && ends)?;
        Some((n, from + before.len() + len))
    };
    let cut = word.find([':', '#']).unwrap_or(word.len());
    let (line, column) = match word[cut..].starts_with('#') {
        true => (number(cut, "#L"), None),
        false => {
            let line = number(cut, ":");
            (line, line.and_then(|(_, end)| number(end, ":")))
        }
    };
    // Neither an address nor its end is one.
    if word[cut..].starts_with("://") || word.starts_with("//") {
        return None;
    }
    let path = match line {
        Some(_) => &word[..cut],
        None => word[..cut].trim_end_matches(|c| ".,;!?…*)]}".contains(c)),
    };
    let end = column.or(line).map_or(path.len(), |(_, end)| end);
    let named = path.chars().any(char::is_alphanumeric);
    named.then(|| (end, FilePlace { path: path.into(), line: line.map(|l| l.0), column: column.map(|c| c.0) }))
}

/// The file that a `file://` address names. Its computer is taken to be the pane's.
fn file_url(url: &str) -> Option<FilePlace> {
    let rest = url.strip_prefix("file://")?;
    let (_, mut place) = file(&rest[rest.find('/')?..])?;
    let bytes = place.path.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while let Some(&b) = bytes.get(i) {
        let code = bytes.get(i + 1..i + 3).filter(|h| b == b'%' && h.iter().all(u8::is_ascii_hexdigit));
        let code = code.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(code.unwrap_or(b));
        i += if code.is_some() { 3 } else { 1 };
    }
    place.path = String::from_utf8(out).ok()?;
    Some(place)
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
    fn a_link_is_found_under_the_mouse() {
        let mut t = Term::new(12, 5).unwrap();
        t.feed("你 https://example.com/long ok\r\nhttp://".as_bytes()).unwrap();
        let at = |x, y| {
            let links = t.links(Coordinate { x, y }).unwrap();
            links.into_iter().find(|l| matches!(l.to, LinkTo::Url(_)))
        };
        let mark = |row, from, to| Mark { row, from, to };
        let marks = vec![mark(0, 3, 11), mark(1, 0, 11), mark(2, 0, 2)];
        let whole = Some(Link { to: LinkTo::Url("https://example.com/long".into()), marks });
        assert_eq!((at(0, 0), at(2, 0), at(3, 0)), (None, None, whole.clone()));
        assert_eq!((at(0, 1), at(2, 2), at(3, 2)), (whole.clone(), whole, None));
        assert_eq!((at(0, 3), at(0, 4)), (None, None));
    }

    #[test]
    fn a_marked_link_goes_on_where_the_program_wrapped_it() {
        let mut t = Term::new(10, 4).unwrap();
        let (on, off) = ("\x1b]8;;https://a.b\x1b\\", "\x1b]8;;\x1b\\");
        t.feed(format!("see {on}one{off}\r\n  {on}two{off} x\r\n{on}other{off}").as_bytes()).unwrap();
        let marks = |x, y| t.links(Coordinate { x, y }).unwrap().remove(0).marks;
        let mark = |row, from, to| Mark { row, from, to };
        assert_eq!(marks(5, 0), [mark(0, 4, 6), mark(1, 2, 4)]);
        assert_eq!(marks(2, 1), [mark(0, 4, 6), mark(1, 2, 4)]);
        // Other text stands between.
        assert_eq!(marks(0, 2), [mark(2, 0, 4)]);
    }

    #[test]
    fn a_file_over_wide_characters_is_marked_whole() {
        let mut t = Term::new(9, 2).unwrap();
        t.feed("a 你好/x.c:7".as_bytes()).unwrap();
        for (x, y) in [(2, 0), (3, 0), (1, 1)] {
            let link = t.links(Coordinate { x, y }).unwrap().remove(0);
            assert_eq!(link.to, LinkTo::File(FilePlace { path: "你好/x.c".into(), line: Some(7), column: None }));
            assert_eq!(link.marks, [Mark { row: 0, from: 2, to: 8 }, Mark { row: 1, from: 0, to: 2 }]);
        }
    }

    #[test]
    fn files_are_found_with_their_lines() {
        // The text, where the mouse is, then what is underlined and what it means.
        for (text, at, want) in [
            ("at src/main.rs:42:7.", "main", vec![("src/main.rs:42:7", "src/main.rs", Some(42), Some(7))]),
            ("at src/main.rs:42:7.", "42", vec![("src/main.rs:42:7", "src/main.rs", Some(42), Some(7))]),
            ("see ~/a.txt, ok", "a.txt", vec![("~/a.txt", "~/a.txt", None, None)]),
            ("'/a/b.c'", "b", vec![("/a/b.c", "/a/b.c", None, None)]),
            ("**src/поиск.rs**", "поиск", vec![("src/поиск.rs", "src/поиск.rs", None, None)]),
            ("x.rs:12:fn main", "x.rs", vec![("x.rs:12", "x.rs", Some(12), None)]),
            ("x.rs#L12-L20", "x", vec![("x.rs#L12", "x.rs", Some(12), None)]),
            ("t:10ms", "t", vec![("t", "t", None, None)]),
            ("file:///a%20b/c.rs#L3", "c", vec![("file:///a%20b/c.rs#L3", "/a b/c.rs", Some(3), None)]),
            ("+++ b/x.rs", "x", vec![("b/x.rs", "b/x.rs", None, None), ("b/x.rs", "x.rs", None, None)]),
            ("ftp://x.y/z", "ftp", vec![]),
            ("a -- b", "--", vec![]),
        ] {
            let found = files(text, text.find(at).unwrap());
            let found: Vec<_> =
                found.iter().map(|(r, p)| (&text[r.clone()], p.path.as_str(), p.line, p.column)).collect();
            assert_eq!(found, want, "{text}");
        }
        // Several may be meant, and the one inside the brackets is among them.
        for (text, path) in
            [("Read(src/a.rs)", "src/a.rs"), ("--file=src/a.rs", "src/a.rs"), ("error:src/a.rs:3", "src/a.rs")]
        {
            let found = files(text, text.find("a.rs").unwrap());
            assert!(found.iter().any(|(_, p)| p.path == path), "{text}: {found:?}");
        }
    }
}
