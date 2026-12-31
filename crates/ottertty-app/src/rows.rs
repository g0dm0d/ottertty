//! Turns terminal rows into things to paint, and keeps them until the row changes.
use crate::sprites::{self, Canvas, Shape};
use gpui::*;
use ottertty_vt::{Cell, Rgb, Row, Text, Underline};
use std::collections::HashMap;

pub fn color(c: Rgb) -> Hsla {
    rgb(u32::from_be_bytes([0, c.r, c.g, c.b])).into()
}

/// The icons of Nerd Fonts, for fonts that have none. Made by `scripts/make-icon-font.py`.
const ICONS: &[u8] = include_bytes!("../fonts/icons.ttf");
const ICON_FAMILY: &str = "ottertty Icons";

/// Makes the built-in icons known.
pub fn add_icons(cx: &App) {
    if let Err(e) = cx.text_system().add_fonts(vec![ICONS.into()]) {
        tracing::warn!("can't add the icons: {e:#}");
    }
}

/// Characters that mean nothing in Unicode, where fonts for terminals put their icons.
fn is_icon(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{23fb}'..='\u{23fe}' | '\u{2b58}')
}

/// The fonts for each kind of text, and how they draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct Faces {
    pub regular: SharedString,
    /// None is the regular one, made bold or slanted.
    pub bold: Option<SharedString>,
    pub italic: Option<SharedString>,
    pub bold_italic: Option<SharedString>,
    pub features: FontFeatures,
    /// Signs next to each other may become one.
    pub ligatures: bool,
}

/// A font at one size, and the size of a cell in it.
pub struct Fonts {
    faces: Faces,
    pub size: Pixels,
    /// The space between lines, as a factor of the font size.
    line_height: f32,
    pub cell: Size<Pixels>,
    /// Device pixels per pixel, which the cell size is rounded to.
    pub scale: f32,
    /// From the top of a cell.
    baseline: Pixels,
    glyphs: HashMap<(char, bool, bool), Option<(FontId, GlyphId)>>,
}

impl Fonts {
    pub fn new(faces: Faces, size: Pixels, line_height: f32, window: &Window) -> Self {
        let scale = window.scale_factor();
        let (cell, baseline) = Self::measure(window.text_system(), &faces.regular, size, line_height, scale);
        Fonts { faces, size, line_height, cell, scale, baseline, glyphs: HashMap::new() }
    }

    /// The size of a cell, and where its baseline is.
    pub fn measure(
        text: &TextSystem,
        family: &SharedString,
        size: Pixels,
        line_height: f32,
        scale: f32,
    ) -> (Size<Pixels>, Pixels) {
        let id = text.resolve_font(&font(family.clone()));
        // Whole device pixels, so that neighboring backgrounds touch and columns look alike.
        let snap = |v: Pixels, round: fn(f32) -> f32| px(round(f32::from(v) * scale).max(1.) / scale);
        let width = text.advance(id, size, 'm').map_or(size * 0.6, |s| s.width);
        let (ascent, descent) = (snap(text.ascent(id, size), f32::ceil), snap(text.descent(id, size).abs(), f32::ceil));
        // The cell is (ascent + descent) times `line_height` tall, in whole device pixels
        // and at least one; the extra space is split above and below, so the baseline moves
        // by half of it, again in whole device pixels.
        let device = |v: Pixels| f32::from(v) * scale;
        let tall = ((device(ascent) + device(descent)) * line_height).round().max(1.);
        let above = ((tall - device(ascent) - device(descent)) / 2.).round();
        let cell = gpui::size(snap(width, f32::round), px(tall / scale));
        (cell, px((device(ascent) + above) / scale))
    }

    /// Whether these fonts still are the right ones.
    pub fn fit(&self, faces: &Faces, size: Pixels, line_height: f32, scale: f32) -> bool {
        self.faces == *faces && self.size == size && self.line_height == line_height && self.scale == scale
    }

    fn font(&self, bold: bool, italic: bool) -> Font {
        let f = &self.faces;
        let own = match (bold, italic) {
            (false, false) => &None,
            (true, false) => &f.bold,
            (false, true) => &f.italic,
            (true, true) => &f.bold_italic,
        };
        Font {
            weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: if italic { FontStyle::Italic } else { FontStyle::Normal },
            features: f.features.clone(),
            ..font(own.as_ref().unwrap_or(&f.regular).clone())
        }
    }

    fn shape(&self, text: &str, bold: bool, italic: bool, window: &Window) -> ShapedLine {
        self.shape_with(self.font(bold, italic), self.size, text, window)
    }

    /// An icon that the font itself doesn't have, and its size. It gets no wider than `room`.
    fn icon(&self, c: char, room: Pixels, window: &Window) -> Option<(ShapedLine, Pixels)> {
        let text = window.text_system();
        if !is_icon(c) || text.advance(text.resolve_font(&self.font(false, false)), self.size, c).is_ok() {
            return None;
        }
        let shape = |size| self.shape_with(font(ICON_FAMILY), size, c.encode_utf8(&mut [0; 4]), window);
        let line = shape(self.size);
        if line.width <= room {
            return Some((line, self.size));
        }
        let size = self.size * (room / line.width);
        Some((shape(size), size))
    }

    fn shape_with(&self, font: Font, size: Pixels, text: &str, window: &Window) -> ShapedLine {
        let run = TextRun {
            len: text.len(),
            font,
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(text.to_owned().into(), size, &[run], None)
    }

    /// Text that an input method is still composing.
    pub fn composing(&self, text: &str, color: Hsla, window: &Window) -> ShapedLine {
        let run = TextRun {
            len: text.len(),
            font: self.font(false, false),
            color,
            background_color: None,
            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
            strikethrough: None,
        };
        window.text_system().shape_line(text.to_owned().into(), self.size, &[run], None)
    }

    /// The one glyph of an ordinary character. None if it takes more than that to draw it.
    fn glyph(&mut self, c: char, bold: bool, italic: bool, window: &Window) -> Option<(FontId, GlyphId)> {
        if let Some(hit) = self.glyphs.get(&(c, bold, italic)) {
            return *hit;
        }
        let line = self.shape(c.encode_utf8(&mut [0; 4]), bold, italic, window);
        let found = match line.runs.as_slice() {
            [run] => match run.glyphs.iter().as_slice() {
                [g] if !g.is_emoji && line.width <= self.cell.width * 1.2 => Some((run.font_id, g.id)),
                _ => None,
            },
            _ => None,
        };
        self.glyphs.insert((c, bold, italic), found);
        found
    }

    fn canvas(&self) -> Canvas {
        let device = |v: Pixels| (f32::from(v) * self.scale).round() as i32;
        Canvas {
            width: device(self.cell.width),
            height: device(self.cell.height),
            light: device(self.size / 13.).max(1),
        }
    }

    /// The text of one cell, placed relative to its row's left end. `free` is whether the next
    /// cell is empty, so that an icon can be as large as the text.
    fn cell_text(&mut self, x: usize, cell: &Cell, free: bool, window: &Window, out: &mut Painted) {
        if let Text::Char(c) = cell.text
            && cell.width == 1
            && let Some(shapes) = sprites::shapes(c, self.canvas())
        {
            let left = self.cell.width * x as f32;
            return shapes.into_iter().for_each(|s| out.add_shape(s, left, self, color(cell.fg)));
        }
        if let Text::Char(c) = cell.text {
            let cells = if free { cell.width + 1 } else { cell.width };
            if let Some((line, size)) = self.icon(c, self.cell.width * f32::from(cells), window) {
                return self.place(&line, size, x, self.cell.width * x as f32, color(cell.fg), &mut out.glyphs);
            }
        }
        self.cell_glyphs(x, cell, window, &mut out.glyphs);
    }

    fn place(&self, line: &ShapedLine, size: Pixels, x: usize, left: Pixels, color: Hsla, out: &mut Vec<Glyph>) {
        for run in &line.runs {
            for g in run.glyphs.iter() {
                let at = point(left + g.position.x, self.baseline + g.position.y);
                out.push(Glyph { x, at, font: run.font_id, id: g.id, size, emoji: g.is_emoji, color });
            }
        }
    }

    /// Glyphs of one cell, placed relative to its row's left end.
    fn cell_glyphs(&mut self, x: usize, cell: &Cell, window: &Window, out: &mut Vec<Glyph>) {
        let left = self.cell.width * x as f32;
        let color = color(cell.fg);
        let mut buffer = [0; 4];
        let text: &str = match &cell.text {
            Text::Blank => return,
            Text::Char(c) => {
                if cell.width == 1
                    && let Some((font, id)) = self.glyph(*c, cell.bold, cell.italic, window)
                {
                    return out.push(Glyph {
                        x,
                        at: point(left, self.baseline),
                        font,
                        id,
                        size: self.size,
                        emoji: false,
                        color,
                    });
                }
                c.encode_utf8(&mut buffer)
            }
            Text::Cluster(s) => s,
        };
        let line = self.shape(text, cell.bold, cell.italic, window);
        let room = self.cell.width * f32::from(cell.width) - line.width;
        let left = left + (room / 2.).max(px(0.));
        self.place(&line, self.size, x, left, color, out);
    }

    /// Draws cells with signs as one text, so that the font can join them. Returns false if that
    /// doesn't fit the cells.
    fn joined(&self, x: usize, cells: &[Cell], window: &Window, out: &mut Vec<Glyph>) -> bool {
        let text: String = cells.iter().filter_map(sign).collect();
        let line = self.shape(&text, cells[0].bold, cells[0].italic, window);
        // The cells are whole device pixels wide, and the font's characters aren't.
        let stretch = self.cell.width * cells.len() as f32 / line.width.max(px(0.1));
        if !(0.8..1.25).contains(&stretch) || line.runs.iter().any(|r| r.glyphs.iter().any(|g| g.is_emoji)) {
            return false;
        }
        for run in &line.runs {
            for g in run.glyphs.iter() {
                let left = g.position.x * stretch;
                out.push(Glyph {
                    x: x + ((left / self.cell.width + 0.1).max(0.) as usize).min(cells.len() - 1),
                    at: point(self.cell.width * x as f32 + left, self.baseline + g.position.y),
                    font: run.font_id,
                    id: g.id,
                    size: self.size,
                    emoji: false,
                    color: color(cells[0].fg),
                });
            }
        }
        true
    }
}

/// The sign in a cell, if it is one that fonts join with others, as in -> or !=.
fn sign(cell: &Cell) -> Option<char> {
    match cell.text {
        Text::Char(c) if c.is_ascii_punctuation() && cell.width == 1 => Some(c),
        _ => None,
    }
}

/// How many cells from the first one on have signs that look alike.
fn signs(cells: &[Cell]) -> usize {
    let Some(first) = cells.first() else { return 0 };
    let alike = |c: &&Cell| sign(c).is_some() && (c.fg, c.bold, c.italic) == (first.fg, first.bold, first.italic);
    cells.iter().take_while(alike).count()
}

#[derive(Clone)]
struct Glyph {
    /// The column it belongs to.
    x: usize,
    at: Point<Pixels>,
    font: FontId,
    id: GlyphId,
    size: Pixels,
    emoji: bool,
    color: Hsla,
}

/// Cells `from..to` with the same line under, through or over them.
struct Line {
    from: usize,
    to: usize,
    kind: LineKind,
    color: Rgb,
}

#[derive(Clone, Copy, PartialEq)]
enum LineKind {
    Under(Underline),
    Through,
    Over,
}

/// A row that is ready to paint.
#[derive(Default)]
pub struct Painted {
    version: u64,
    backgrounds: Vec<(usize, usize, Rgb)>,
    selection: Option<(u16, u16)>,
    glyphs: Vec<Glyph>,
    /// Parts of drawn characters, from the row's top left corner.
    rects: Vec<(Bounds<Pixels>, Hsla)>,
    outlines: Vec<Outline>,
    lines: Vec<Line>,
}

/// A filled polygon, or a line of the given thickness.
struct Outline {
    points: Vec<Point<Pixels>>,
    thickness: Option<Pixels>,
    color: Hsla,
}

impl Painted {
    fn new(row: &Row, fonts: &mut Fonts, window: &Window) -> Self {
        let mut out = Painted { version: row.version, selection: row.selection, ..Painted::default() };
        let mut done = 0;
        for (x, cell) in row.cells.iter().enumerate() {
            if x < done {
                continue;
            }
            let count = if fonts.faces.ligatures { signs(&row.cells[x..]) } else { 0 };
            if count > 1 && fonts.joined(x, &row.cells[x..x + count], window, &mut out.glyphs) {
                done = x + count;
                continue;
            }
            let free = row.cells.get(x + 1).is_some_and(|c| matches!(c.text, Text::Blank | Text::Char(' ')));
            fonts.cell_text(x, cell, free, window, &mut out);
        }
        out.backgrounds = runs(&row.cells, |c| c.bg);
        let lines = &mut out.lines;
        let mut add = |kind: LineKind, found: Vec<(usize, usize, Rgb)>| {
            lines.extend(found.into_iter().map(|(from, to, color)| Line { from, to, kind, color }));
        };
        use Underline::*;
        for u in [Single, Double, Curly, Dotted, Dashed] {
            if row.cells.iter().any(|c| c.underline == u) {
                add(LineKind::Under(u), runs(&row.cells, |c| (c.underline == u).then_some(c.underline_color)));
            }
        }
        add(LineKind::Through, runs(&row.cells, |c| c.strikethrough.then_some(c.fg)));
        add(LineKind::Over, runs(&row.cells, |c| c.overline.then_some(c.fg)));
        out
    }

    fn add_shape(&mut self, shape: Shape, left: Pixels, fonts: &Fonts, color: Hsla) {
        let scale = fonts.scale;
        let at = |x: f32, y: f32| point(left + px(x / scale), px(y / scale));
        let (points, thickness) = match shape {
            Shape::Rect { x0, y0, x1, y1, alpha } => {
                let next = Bounds::from_corners(at(x0 as f32, y0 as f32), at(x1 as f32, y1 as f32));
                let color = color.opacity(alpha);
                // Long lines and bars become one rectangle.
                if let Some((last, c)) = self.rects.last_mut()
                    && *c == color
                    && (last.top(), last.bottom(), last.right()) == (next.top(), next.bottom(), next.left())
                {
                    last.size.width = next.right() - last.left();
                } else {
                    self.rects.push((next, color));
                }
                return;
            }
            Shape::Fill(points) => (points, None),
            Shape::Stroke(points) => (points, Some(px(fonts.canvas().light as f32 / scale))),
        };
        let points = points.into_iter().map(|(x, y)| at(x, y)).collect();
        self.outlines.push(Outline { points, thickness, color });
    }

    pub fn paint_backgrounds(&self, origin: Point<Pixels>, fonts: &Fonts, window: &mut Window) {
        for &(from, to, c) in &self.backgrounds {
            let at = origin + point(fonts.cell.width * from as f32, px(0.));
            let size = size(fonts.cell.width * (to - from) as f32, fonts.cell.height);
            window.paint_quad(fill(Bounds::new(at, size), color(c)));
        }
    }

    pub fn paint_selection(&self, origin: Point<Pixels>, fonts: &Fonts, color: Hsla, window: &mut Window) {
        let Some((from, to)) = self.selection else { return };
        let at = origin + point(fonts.cell.width * f32::from(from), px(0.));
        let size = size(fonts.cell.width * f32::from(to.saturating_sub(from) + 1), fonts.cell.height);
        window.paint_quad(fill(Bounds::new(at, size), color));
    }

    /// `selected` is the color of selected text, if it has one of its own.
    pub fn paint_text(&self, origin: Point<Pixels>, fonts: &Fonts, selected: Option<Hsla>, window: &mut Window) {
        let selected = selected.zip(self.selection);
        for g in &self.glyphs {
            let color = match selected {
                Some((color, (from, to))) if (usize::from(from)..=usize::from(to)).contains(&g.x) => color,
                _ => g.color,
            };
            // A glyph that can't be drawn leaves a gap. The rest of the screen matters more.
            let _ = if g.emoji {
                window.paint_emoji(origin + g.at, g.font, g.id, g.size)
            } else {
                window.paint_glyph(origin + g.at, g.font, g.id, g.size, color)
            };
        }
        for (bounds, color) in &self.rects {
            window.paint_quad(fill(Bounds::new(origin + bounds.origin, bounds.size), *color));
        }
        for o in &self.outlines {
            let mut path = o.thickness.map_or_else(PathBuilder::fill, PathBuilder::stroke);
            let points: Vec<_> = o.points.iter().map(|p| origin + *p).collect();
            path.add_polygon(&points, o.thickness.is_none());
            if let Ok(path) = path.build() {
                window.paint_path(path, o.color);
            }
        }
        for l in &self.lines {
            l.paint(origin, fonts, window);
        }
    }
}

/// Underlines a part of a row, as a link under the mouse is.
pub fn underline(origin: Point<Pixels>, from: u16, to: u16, color: Rgb, fonts: &Fonts, window: &mut Window) {
    let line = Line { from: from.into(), to: usize::from(to) + 1, color, kind: LineKind::Under(Underline::Single) };
    line.paint(origin, fonts, window);
}

impl Line {
    fn paint(&self, origin: Point<Pixels>, fonts: &Fonts, window: &mut Window) {
        let thickness = window.pixel_snap((fonts.size / 13.).max(px(1.)));
        let left = origin.x + fonts.cell.width * self.from as f32;
        let width = fonts.cell.width * (self.to - self.from) as f32;
        let color = color(self.color);
        let bottom = fonts.cell.height - thickness;
        let under = (fonts.baseline + thickness * 1.5).min(bottom);
        let mut bar = |x: Pixels, y: Pixels, width: Pixels| {
            window.paint_quad(fill(Bounds::new(point(x, origin.y + y), size(width, thickness)), color));
        };
        // Pieces repeat within a cell, so they line up from one run to the next.
        let mut pieces = |per_cell: usize, part: f32| {
            let step = fonts.cell.width / per_cell as f32;
            for i in 0..(self.to - self.from) * per_cell {
                bar(left + step * i as f32, under, step * part);
            }
        };
        match self.kind {
            LineKind::Under(Underline::None) => {}
            LineKind::Under(Underline::Single) => bar(left, under, width),
            LineKind::Under(Underline::Double) => {
                bar(left, bottom - thickness * 2., width);
                bar(left, bottom, width);
            }
            LineKind::Under(Underline::Dotted) => pieces(4, 0.5),
            LineKind::Under(Underline::Dashed) => pieces(2, 0.6),
            LineKind::Under(Underline::Curly) => {
                let style = UnderlineStyle { thickness, color: Some(color), wavy: true };
                window.paint_underline(point(left, origin.y + under - thickness), width, &style);
            }
            LineKind::Through => bar(left, fonts.baseline * 0.68, width),
            LineKind::Over => bar(left, px(0.), width),
        }
    }
}

/// Neighboring cells with the same value, as `(from, to, value)`.
fn runs(cells: &[Cell], value: impl Fn(&Cell) -> Option<Rgb>) -> Vec<(usize, usize, Rgb)> {
    let mut out: Vec<(usize, usize, Rgb)> = vec![];
    for (x, cell) in cells.iter().enumerate() {
        let Some(v) = value(cell) else { continue };
        match out.last_mut() {
            Some((_, to, last)) if *to == x && *last == v => *to = x + 1,
            _ => out.push((x, x + 1, v)),
        }
    }
    out
}

#[derive(Default)]
pub struct RowCache {
    pub rows: Vec<Painted>,
}

impl RowCache {
    /// Rebuilds the rows that changed.
    pub fn update(&mut self, rows: &[Row], fonts: &mut Fonts, window: &Window) {
        self.rows.resize_with(rows.len(), Painted::default);
        for (row, painted) in rows.iter().zip(&mut self.rows) {
            if painted.version != row.version {
                *painted = Painted::new(row, fonts, window);
            }
        }
    }

    /// One cell by itself, for the character under a block cursor.
    pub fn single(cell: &Cell, fonts: &mut Fonts, window: &Window) -> Painted {
        let mut p = Painted::default();
        fonts.cell_text(0, cell, false, window, &mut p);
        p
    }
}

/// How many cells fit, within what a program can be told.
pub fn grid(room: Size<Pixels>, cell: Size<Pixels>) -> (u16, u16) {
    let fit = |room: Pixels, cell: Pixels| (room / cell).floor().clamp(1., 1000.) as u16;
    (fit(room.width, cell.width), fit(room.height, cell.height))
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI has a `test` attribute of its own.
    use super::{Cell, Rgb, Text, grid, px, runs, signs, size};

    #[test]
    fn neighbors_of_one_color_are_merged() {
        let (a, b) = (Rgb { r: 1, g: 0, b: 0 }, Rgb { r: 2, g: 0, b: 0 });
        let cells: Vec<_> =
            [None, Some(a), Some(a), Some(b), None, Some(b)].map(|bg| Cell { bg, ..Cell::default() }).into();
        assert_eq!(runs(&cells, |c| c.bg), [(1, 3, a), (3, 4, b), (5, 6, b)]);
        assert_eq!(runs(&[], |c| c.bg), []);
    }

    #[test]
    fn signs_of_one_color_are_joined() {
        let text = |s: &str| s.chars().map(|c| Cell { text: Text::Char(c), width: 1, ..Cell::default() }).collect();
        let mut cells: Vec<Cell> = text("->a");
        assert_eq!((signs(&cells), signs(&cells[1..]), signs(&cells[2..]), signs(&[])), (2, 1, 0, 0));
        cells[1].bold = true;
        assert_eq!(signs(&cells), 1);
    }

    #[test]
    fn the_grid_is_never_empty_or_absurd() {
        let cell = size(px(8.), px(16.));
        assert_eq!(grid(size(px(640.), px(384.)), cell), (80, 24));
        assert_eq!(grid(size(px(647.), px(399.)), cell), (80, 24));
        assert_eq!(grid(size(px(0.), px(-5.)), cell), (1, 1));
        assert_eq!(grid(size(px(1e6), px(1e6)), cell), (1000, 1000));
    }
}
