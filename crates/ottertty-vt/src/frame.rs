//! What a window draws: rows of cells with final colors.
use crate::{Picture, Result, Term, contrast, pictures};
use libghostty_vt::{
    color::Rgb as Color,
    render::{CellIteration, CellIterator, Colors, Dirty, ImageIterator, RenderState, RowIterator},
    screen::CellWide,
    style::{StyleColor, Underline as StyleUnderline},
    terminal::CursorStyle,
};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Text {
    /// Nothing to draw: an empty cell, a space or invisible text.
    #[default]
    Blank,
    Char(char),
    /// Several code points that make one character.
    Cluster(Box<str>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Colors are final: the palette, inverse and faint are already applied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub text: Text,
    /// In columns: 2 for a wide character, 0 for the cell it covers.
    pub width: u8,
    pub fg: Rgb,
    /// None is the window's background.
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub underline: Underline,
    pub underline_color: Rgb,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Changes whenever anything else in the row does, so that drawing can be cached.
    /// Never repeats within a [`Frame`].
    pub version: u64,
    pub cells: Vec<Cell>,
    /// First and last selected column.
    pub selection: Option<(u16, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    HollowBlock,
    Bar,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
    pub shape: CursorShape,
    pub blinking: bool,
    /// None is the text color.
    pub color: Option<Rgb>,
}

/// The visible part of a terminal. [`Term::frame`] updates it in place.
#[derive(Default)]
pub struct Frame {
    pub rows: Vec<Row>,
    /// None when the cursor is hidden or scrolled out of view.
    pub cursor: Option<Cursor>,
    pub foreground: Rgb,
    pub background: Rgb,
    /// The pictures on the screen, in the order they are drawn.
    pub pictures: Vec<Picture>,
    /// The last version handed out to a row.
    version: u64,
    /// Tells frames apart. 0 until the first drawing.
    id: u64,
}

/// What [`Term::frame`] keeps between calls: the render state libghostty marks
/// dirty rows in, its iterators, and the buffers the walk reuses. There is one
/// per terminal: an update consumes the terminal's dirty state, so a second one
/// would only ever see what the first already took.
pub(crate) struct Render {
    state: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
    images: ImageIterator<'static>,
    /// The image placements generation the pictures were last read at.
    images_gen: u64,
    /// One buffer for every cell of a frame, so only a cluster of several code
    /// points has to allocate.
    graphemes: String,
    /// The row being rebuilt, so a row moves into the frame only when it
    /// actually changed.
    built: Vec<Cell>,
    /// The frame drawn last. Any other one has missed changes.
    frame: u64,
    /// Something else has read the terminal and consumed its dirty flags.
    pub(crate) stale: std::cell::Cell<bool>,
    /// The least contrast of text.
    pub(crate) contrast: f32,
}

static NEXT_FRAME: AtomicU64 = AtomicU64::new(1);

impl Render {
    pub(crate) fn new() -> Result<Self> {
        Ok(Render {
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            images: ImageIterator::new()?,
            images_gen: 0,
            graphemes: String::new(),
            built: Vec::new(),
            frame: 0,
            stale: false.into(),
            contrast: 1.,
        })
    }
}

impl Term {
    /// Fills `frame` with what the terminal shows and says whether anything
    /// visible changed. Only the rows libghostty marks dirty are rebuilt, unless
    /// `frame` may have missed some.
    pub fn frame(&mut self, frame: &mut Frame) -> Result<bool> {
        let cell = self.inner_cell()?;
        let render = &mut self.render;
        let stale = render.stale.take();
        if stale {
            render.state = RenderState::new()?; // Reports everything as dirty.
        }
        let snap = render.state.update(&self.inner)?;
        let colors = snap.colors()?;
        let (foreground, background) = (rgb(colors.foreground), rgb(colors.background));
        let height = usize::from(snap.rows()?);
        // libghostty marks no row dirty when only the default colors change or
        // the grid is resized, and both reach into every cell.
        let reshaped = frame.rows.len() != height;
        let recolored = foreground != frame.foreground || background != frame.background;
        if frame.id == 0 {
            frame.id = NEXT_FRAME.fetch_add(1, Relaxed);
        }
        let missed = render.frame != frame.id;
        render.frame = frame.id;
        let full = reshaped || recolored || missed || matches!(snap.dirty()?, Dirty::Full);
        let mut changed = reshaped || recolored;
        frame.foreground = foreground;
        frame.background = background;
        frame.rows.resize_with(height, Row::default);

        // A new render state counts its generations from the start, so there they say nothing.
        let generation = snap.image_placements_generation()?;
        if stale || missed || render.images_gen != generation {
            render.images_gen = generation;
            let before = std::mem::take(&mut frame.pictures);
            let mut images = render.images.update(&snap)?;
            pictures::read(&mut images, cell, &mut frame.pictures)?;
            changed |= before != frame.pictures;
        }

        let mut rows = render.rows.update(&snap)?;
        let mut y = 0;
        while let Some(row) = rows.next() {
            // No overscan is requested, so the captured rows are the viewport.
            if full || row.dirty()? {
                let selection = row.selection()?.map(|s| (s.start_x, s.end_x));
                build_row(&mut render.cells.update(row)?, &mut render.graphemes, &mut render.built, &colors)?;
                if render.contrast > 1. {
                    contrast::raise(&mut render.built, background, render.contrast);
                }
                let out = &mut frame.rows[y];
                if render.built != out.cells || selection != out.selection {
                    std::mem::swap(&mut out.cells, &mut render.built);
                    out.selection = selection;
                    frame.version += 1;
                    out.version = frame.version;
                    changed = true;
                }
            }
            y += 1;
        }

        let cursor = snap.cursor()?;
        let next = if cursor.visible {
            cursor.viewport.map(|v| Cursor {
                // On the tail of a wide character the cursor draws its first half.
                x: v.x.saturating_sub(u16::from(v.at_wide_tail)),
                y: v.y,
                shape: shape(cursor.visual_style),
                blinking: cursor.blinking,
                color: colors.cursor.map(rgb),
            })
        } else {
            None
        };
        changed |= next != frame.cursor;
        frame.cursor = next;

        // Both layers of dirty state are consumed here, so the next frame only
        // rebuilds what changed since.
        snap.clean()?;
        Ok(changed)
    }
}

/// Fills `out` with the cells of one row. The colors are final here: palette,
/// inverse, faint and invisible are all applied.
fn build_row(
    cells: &mut CellIteration<'_, '_>,
    graphemes: &mut String,
    out: &mut Vec<Cell>,
    colors: &Colors,
) -> Result<()> {
    let (foreground, background) = (rgb(colors.foreground), rgb(colors.background));
    out.clear();
    while let Some(cell) = cells.next() {
        let raw = cell.raw_cell()?;
        let style = cell.style()?;
        let mut fg = cell.fg_color()?.map_or(foreground, rgb);
        let mut bg = cell.bg_color()?.map(rgb);
        if style.inverse {
            // A color the cell never set stands in as the frame's default.
            let swapped = bg.take().unwrap_or(background);
            bg = Some(fg);
            fg = swapped;
        }
        if style.faint {
            fg = mix(fg, bg.unwrap_or(background));
        }
        let mut text = Text::Blank;
        if !style.invisible {
            graphemes.clear();
            cell.graphemes_utf8(graphemes)?;
            let mut chars = graphemes.chars();
            text = match (chars.next(), chars.next()) {
                (None, _) | (Some(' '), None) => Text::Blank,
                // Stands for a piece of a picture.
                (Some('\u{10eeee}'), _) => Text::Blank,
                (Some(c), None) => Text::Char(c),
                _ => Text::Cluster(graphemes.as_str().into()),
            };
        }
        out.push(Cell {
            text,
            width: match raw.wide()? {
                CellWide::Wide => 2,
                CellWide::SpacerTail => 0,
                // The blank left at the end of a row where a wide character didn't fit.
                CellWide::SpacerHead | CellWide::Narrow => 1,
            },
            fg,
            bg,
            bold: style.bold,
            italic: style.italic,
            // Invisible text draws nothing at all, decorations included.
            strikethrough: style.strikethrough && !style.invisible,
            overline: style.overline && !style.invisible,
            underline: if style.invisible { Underline::None } else { underline(style.underline) },
            underline_color: match style.underline_color {
                StyleColor::None => fg,
                StyleColor::Palette(i) => rgb(colors.palette[usize::from(i.0)]),
                StyleColor::Rgb(c) => rgb(c),
            },
        });
    }
    Ok(())
}

fn rgb(c: Color) -> Rgb {
    Rgb { r: c.r, g: c.g, b: c.b }
}

/// Faint text moves halfway to the background, rounded down.
fn mix(fg: Rgb, bg: Rgb) -> Rgb {
    let halfway = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    Rgb { r: halfway(fg.r, bg.r), g: halfway(fg.g, bg.g), b: halfway(fg.b, bg.b) }
}

fn shape(style: CursorStyle) -> CursorShape {
    match style {
        CursorStyle::Bar => CursorShape::Bar,
        CursorStyle::Block => CursorShape::Block,
        CursorStyle::BlockHollow => CursorShape::HollowBlock,
        CursorStyle::Underline => CursorShape::Underline,
        // The libghostty enum is non-exhaustive, so anything new reads as a block.
        _ => CursorShape::Block,
    }
}

fn underline(u: StyleUnderline) -> Underline {
    match u {
        StyleUnderline::Single => Underline::Single,
        StyleUnderline::Double => Underline::Double,
        StyleUnderline::Curly => Underline::Curly,
        StyleUnderline::Dotted => Underline::Dotted,
        StyleUnderline::Dashed => Underline::Dashed,
        // The libghostty enum is non-exhaustive, so anything new reads as none.
        _ => Underline::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scroll;

    fn rgb(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }

    fn versions(f: &Frame) -> Vec<u64> {
        f.rows.iter().map(|r| r.version).collect()
    }

    #[test]
    fn colors_and_attributes_are_final() {
        let mut t = Term::new(20, 2).unwrap();
        t.feed(b"a\x1b[1;3;38;2;1;2;3;48;2;4;5;6mb\x1b[7mc\x1b[0;2;38;2;100;50;0;48;2;0;0;0md").unwrap();
        t.feed(b"\x1b[0;8;4me\x1b[0;9;53mf\x1b[0;4:3;58;2;7;8;9mg\x1b[0;4;38;2;1;2;3mh\x1b[0;7mi\x1b[0;31mj").unwrap();
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        let c = &f.rows[0].cells;
        assert_eq!(c.len(), 20);
        assert_eq!((c[0].text.clone(), c[0].fg, c[0].bg, c[0].width), (Text::Char('a'), f.foreground, None, 1));
        assert_eq!((c[1].fg, c[1].bg), (rgb(1, 2, 3), Some(rgb(4, 5, 6))));
        assert!(c[1].bold && c[1].italic && !c[0].bold && !c[0].italic);
        assert_eq!((c[2].fg, c[2].bg), (rgb(4, 5, 6), Some(rgb(1, 2, 3))), "inverse");
        assert_eq!((c[3].fg, c[3].bg), (rgb(50, 25, 0), Some(rgb(0, 0, 0))), "faint is halfway to the background");
        assert_eq!((c[4].text.clone(), c[4].underline), (Text::Blank, Underline::None), "invisible");
        assert!(c[5].strikethrough && c[5].overline);
        assert_eq!((c[6].underline, c[6].underline_color), (Underline::Curly, rgb(7, 8, 9)));
        assert_eq!(
            (c[7].underline, c[7].underline_color),
            (Underline::Single, rgb(1, 2, 3)),
            "defaults to the text color"
        );
        assert_eq!((c[8].fg, c[8].bg), (f.background, Some(f.foreground)), "inverse of the defaults");
        assert!(c[9].fg != f.foreground && c[9].fg.r > c[9].fg.g, "palette red");
        assert_eq!((c[10].text.clone(), c[10].bg), (Text::Blank, None));
        // A cell that was only erased with a background color has no text but keeps the color.
        t.feed(b"\x1b[2;1H\x1b[48;2;9;9;9m\x1b[K").unwrap();
        t.frame(&mut f).unwrap();
        assert_eq!((f.rows[1].cells[19].text.clone(), f.rows[1].cells[19].bg), (Text::Blank, Some(rgb(9, 9, 9))));
    }

    #[test]
    fn wide_characters_and_clusters() {
        let mut t = Term::new(6, 2).unwrap();
        t.feed("你e\u{301} я".as_bytes()).unwrap();
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        let got: Vec<_> = f.rows[0].cells.iter().map(|c| (c.text.clone(), c.width)).collect();
        let cluster = Text::Cluster("e\u{301}".into());
        let blank = || (Text::Blank, 1);
        let want = [(Text::Char('你'), 2), (Text::Blank, 0), (cluster, 1), blank(), (Text::Char('я'), 1), blank()];
        assert_eq!(got, want);
    }

    #[test]
    fn only_changed_rows_get_a_new_version() {
        let mut t = Term::new(20, 5).unwrap();
        t.feed(b"one\r\ntwo\r\nthree").unwrap();
        let mut f = Frame::default();
        assert!(t.frame(&mut f).unwrap(), "the first frame is new");
        let before = versions(&f);
        assert!(!t.frame(&mut f).unwrap(), "nothing changed");
        assert_eq!(versions(&f), before);
        t.feed(b"\x1b[2;1HTWO").unwrap();
        assert!(t.frame(&mut f).unwrap());
        let after = versions(&f);
        assert!(after[1] != before[1]);
        assert_eq!((after[0], after[4]), (before[0], before[4]));
        assert_eq!(f.rows[1].cells[0].text, Text::Char('T'));
        // A cursor that only moves is a change, too.
        t.feed(b"\x1b[5;7H").unwrap();
        assert!(t.frame(&mut f).unwrap());
        assert_eq!(f.cursor.map(|c| (c.x, c.y)), Some((6, 4)));
        // A new frame object starts from nothing.
        let mut other = Frame::default();
        assert!(t.frame(&mut other).unwrap());
        assert_eq!(other.rows.len(), 5);
        assert_eq!(other.rows[1].cells, f.rows[1].cells);
    }

    #[test]
    fn a_frame_follows_resizes_and_color_changes() {
        let mut t = Term::new(20, 5).unwrap();
        t.feed(b"hello").unwrap();
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        for (cols, rows) in [(10, 3), (40, 12), (1, 1), (20, 5)] {
            t.resize(cols, rows).unwrap();
            t.frame(&mut f).unwrap();
            assert_eq!(f.rows.len(), rows as usize);
            assert!(f.rows.iter().all(|r| r.cells.len() == cols as usize), "{cols}x{rows}");
        }
        let before = versions(&f);
        t.feed(b"\x1b]10;#010203\x07\x1b]11;#040506\x07").unwrap();
        assert!(t.frame(&mut f).unwrap());
        assert_eq!((f.foreground, f.background), (rgb(1, 2, 3), rgb(4, 5, 6)));
        assert!(versions(&f).iter().zip(&before).all(|(a, b)| a != b), "every row has new colors");
    }

    #[test]
    fn the_cursor_has_a_shape_and_hides() {
        let mut t = Term::new(10, 3).unwrap();
        let mut f = Frame::default();
        t.feed(b"\x1b[5 q\x1b]12;#0a0b0c\x07").unwrap();
        t.frame(&mut f).unwrap();
        let want = Cursor { x: 0, y: 0, shape: CursorShape::Bar, blinking: true, color: Some(rgb(10, 11, 12)) };
        assert_eq!(f.cursor, Some(want));
        t.feed(b"\x1b[?25l").unwrap();
        t.frame(&mut f).unwrap();
        assert_eq!(f.cursor, None);
        t.feed(b"\x1b[?25h1\r\n2\r\n3\r\n4\r\n5").unwrap();
        t.scroll(Scroll::Top).unwrap();
        t.frame(&mut f).unwrap();
        assert_eq!((f.cursor, f.rows[0].cells[0].text.clone()), (None, Text::Char('1')));
    }

    #[test]
    fn frames_stay_right_whoever_else_looks() {
        let mut t = Term::new(10, 3).unwrap();
        let (mut a, mut b) = (Frame::default(), Frame::default());
        t.feed(b"one").unwrap();
        t.frame(&mut a).unwrap();
        t.feed(b"\r\ntwo").unwrap();
        t.view_text().unwrap();
        assert!(t.frame(&mut a).unwrap());
        assert_eq!(a.rows[1].cells[0].text, Text::Char('t'));
        t.feed(b"\r\nthree").unwrap();
        t.digest().unwrap();
        t.frame(&mut b).unwrap();
        assert!(t.frame(&mut a).unwrap());
        assert_eq!(a.rows[2].cells, b.rows[2].cells);
        assert_eq!(a.rows[2].cells[0].text, Text::Char('t'));
        assert!(!t.frame(&mut a).unwrap(), "looking alone is no change");
    }

    #[test]
    fn a_single_color_change_shows_at_once() {
        let mut t = Term::new(10, 3).unwrap();
        let mut f = Frame::default();
        // libghostty ignores one of these until it knows both. A window always sets both.
        t.feed(b"\x1b]10;#ffffff\x07\x1b]11;#000000\x07a\x1b[31mb").unwrap();
        t.frame(&mut f).unwrap();
        t.feed(b"\x1b]10;#010203\x07").unwrap();
        assert!(t.frame(&mut f).unwrap());
        assert_eq!((f.foreground, f.rows[0].cells[0].fg), (rgb(1, 2, 3), rgb(1, 2, 3)));
        t.feed(b"\x1b]4;1;#040506\x07").unwrap();
        assert!(t.frame(&mut f).unwrap());
        assert_eq!(f.rows[0].cells[1].fg, rgb(4, 5, 6));
        t.feed(b"\x1b]12;#070809\x07").unwrap();
        assert!(t.frame(&mut f).unwrap());
        assert_eq!(f.cursor.unwrap().color, Some(rgb(7, 8, 9)));
    }

    #[test]
    fn a_wide_character_that_did_not_fit_leaves_a_blank() {
        let mut t = Term::new(3, 2).unwrap();
        t.feed("ab你".as_bytes()).unwrap();
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        assert_eq!((f.rows[0].cells[2].text.clone(), f.rows[0].cells[2].width), (Text::Blank, 1));
        assert_eq!(f.rows[1].cells[0].width, 2);
    }

    #[test]
    fn a_frame_that_moves_to_another_terminal_never_repeats_a_version() {
        let mut f = Frame::default();
        let mut seen = std::collections::HashMap::new();
        for text in ["one", "two", "three"] {
            // A window gets a new copy whenever it had fallen behind.
            let mut t = Term::new(10, 2).unwrap();
            t.feed(text.as_bytes()).unwrap();
            assert!(t.frame(&mut f).unwrap());
            for row in &f.rows {
                assert_eq!(*seen.entry(row.version).or_insert_with(|| row.cells.clone()), row.cells);
            }
        }
    }
}
