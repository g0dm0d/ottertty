//! Keeps text readable when a program picks colors that are too close to each other.
use crate::{Cell, Rgb, Text};
use std::sync::LazyLock;

/// How much light each value of a color channel gives, from 0 to 1.
static LIGHT: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let v = i as f32 / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    })
});

fn light(c: Rgb) -> f32 {
    let of = |v: u8| LIGHT[usize::from(v)];
    0.2126 * of(c.r) + 0.7152 * of(c.g) + 0.0722 * of(c.b)
}

/// From 1 for equal colors to 21 for black on white.
fn ratio(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The color nearest to `fg` on its way to white or black that is far enough from `bg`.
fn readable(fg: Rgb, bg: Rgb, least: f32) -> Rgb {
    if ratio(fg, bg) >= least {
        return fg;
    }
    let (white, black) = (Rgb { r: 255, g: 255, b: 255 }, Rgb::default());
    let end = if ratio(white, bg) >= ratio(black, bg) { white } else { black };
    let at = |step: u16| {
        let part = |from: u8, to: u8| {
            ((u32::from(from) * u32::from(255 - step) + u32::from(to) * u32::from(step)) / 255) as u8
        };
        Rgb { r: part(fg.r, end.r), g: part(fg.g, end.g), b: part(fg.b, end.b) }
    };
    // The end itself is the best there is, even if it isn't enough.
    let (mut low, mut high) = (0, 255);
    while high - low > 1 {
        let middle = (low + high) / 2;
        if ratio(at(middle), bg) >= least && (light(at(middle)) >= light(bg)) == (end == white) {
            high = middle;
        } else {
            low = middle;
        }
    }
    at(high)
}

/// Lines and blocks are drawn with these, and they have to join what is next to them.
fn is_drawing(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259f}' | '\u{e0b0}'..='\u{e0d7}' | '\u{1fb00}'..='\u{1fbff}')
}

pub(crate) fn raise(cells: &mut [Cell], background: Rgb, least: f32) {
    // Neighbors mostly have the same colors.
    let mut last = None;
    for cell in cells {
        if matches!(cell.text, Text::Blank) || matches!(cell.text, Text::Char(c) if is_drawing(c)) {
            continue;
        }
        let pair = (cell.fg, cell.bg.unwrap_or(background));
        let fg = match last {
            Some((same, fg)) if same == pair => fg,
            _ => readable(pair.0, pair.1, least),
        };
        last = Some((pair, fg));
        if cell.underline_color == cell.fg {
            cell.underline_color = fg;
        }
        cell.fg = fg;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn grey(v: u8) -> Rgb {
        Rgb { r: v, g: v, b: v }
    }

    #[test]
    fn black_on_white_is_the_most() {
        assert!((ratio(grey(0), grey(255)) - 21.).abs() < 0.01);
        assert_eq!(ratio(grey(7), grey(7)), 1.);
    }

    #[test]
    fn close_colors_move_apart_and_others_stay() {
        assert_eq!(readable(grey(255), grey(0), 4.5), grey(255));
        for bg in [grey(0), grey(24), grey(128), grey(200), grey(255), Rgb { r: 0, g: 0, b: 200 }] {
            for fg in [bg, grey(40), grey(190), Rgb { r: 200, g: 0, b: 0 }] {
                let got = readable(fg, bg, 4.5);
                assert!(ratio(got, bg) >= 4.5, "{fg:?} on {bg:?} became {got:?}");
            }
        }
    }

    #[test]
    fn lines_keep_their_color() {
        let cell = |c| Cell { text: Text::Char(c), fg: grey(30), underline_color: grey(30), ..Cell::default() };
        let mut cells = [cell('a'), cell('│')];
        raise(&mut cells, grey(24), 4.5);
        assert!(cells[0].fg != grey(30) && cells[0].underline_color == cells[0].fg);
        assert_eq!(cells[1].fg, grey(30));
    }
}
