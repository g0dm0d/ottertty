//! A terminal goes on the same in another one, as a snapshot and as text.
use crate::{Appearance, Rgb, Term};

const CASES: &[(&str, &str)] = &[
    ("shell", "one\r\n\x1b[31mred\x1b[0m two\r\n$ ls"),
    ("cleared", "a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh\x1b[H\x1b[2J$ "),
    ("wrapped", "0123456789012345678901234567890123456789012345\r\n你好你好你好你好你好你好你好x\r\n$ "),
    ("modes", "\x1b[2;4r\x1b[?2004h\x1b[>1u\x1b[?1006h\x1b[?1000h\x1b[3;2H\x1b[1;32m"),
    (
        "links",
        "\x1b]8;;https://a.b\x1b\\link\x1b]8;;\x1b\\ \x1b[4:3m\x1b[58;5;1mcurly\x1b[0m \u{1f468}\u{200d}\u{1f469}",
    ),
    ("titles", "\x1b]0;title\x07\x1b]7;file://h/tmp\x07x"),
    ("colors", "\x1b]4;1;rgb:12/34/56\x07\x1b]4;200;#abcdef\x07\x1b]11;#102030\x07\x1b]12;#ff0000\x07\x1b[31mred"),
    ("bar", "\x1b[6 qx"),
    ("full", "one\r\n\x1b[31mtwo\x1b[?1049h\x1b[2J\x1b[Hfull\x1b[>5u\x1b[?25l\x1b[4;7H\x1b[?1002h"),
    ("full below history", "a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh\x1b[?1049h\x1b[2J\x1b[H\x1b[44mblue\x1b[K"),
];

#[test]
fn a_new_theme_still_reaches_a_terminal_from_text() {
    let theme = |n: u8| Appearance {
        foreground: Rgb { r: n, g: 1, b: 1 },
        background: Rgb { r: n, g: 2, b: 2 },
        cursor: Rgb { r: n, g: 3, b: 3 },
        palette: [Rgb { r: n, g: 4, b: 4 }; 16],
        dark: true,
    };
    let mut t = Term::new(20, 6).unwrap();
    t.set_appearance(&theme(1)).unwrap();
    t.feed(b"\x1b]4;2;#aabbcc\x07\x1b[31mred\x1b[32mown").unwrap();
    let mut b = Term::from_text(&t.to_text().unwrap(), (20, 6), t.cell_size(), Some(&theme(1))).unwrap();
    for t in [&mut t, &mut b] {
        t.set_appearance(&theme(9)).unwrap();
    }
    assert_eq!(b.digest().unwrap(), t.digest().unwrap());
}

#[test]
fn a_terminal_goes_on_the_same() {
    for (name, start) in CASES {
        // What programs do next must do the same, too.
        for next in ["", " and\r\nmore\x1b7\x1b[A\tx\x1b8", "\x1b[?1049l$ x\r\n\r\n\r\n\r\ny"] {
            let mut t = Term::new(20, 6).unwrap();
            t.feed(start.as_bytes()).unwrap();
            let mut a = Term::take_over(&t.snapshot().unwrap(), t.cell_size(), None).unwrap();
            let text = t.to_text().unwrap();
            let mut b = Term::from_text(&text, t.size().unwrap(), t.cell_size(), None).unwrap();
            for t in [&mut t, &mut a, &mut b] {
                t.feed(next.as_bytes()).unwrap();
            }
            let same = |other: &Term, how| {
                let shown = String::from_utf8_lossy(&text).split("\x1b]4;").last().unwrap().to_owned();
                assert_eq!(other.digest().unwrap(), t.digest().unwrap(), "{name}, {how}, then {next:?}: {shown:?}");
                assert_eq!((other.title(), other.pwd()), (t.title(), t.pwd()), "{name}, {how}");
            };
            same(&a, "snapshot");
            same(&b, "text");
        }
    }
}
