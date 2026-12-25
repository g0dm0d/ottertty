//! Characters that have to meet across cells: boxes, blocks, Braille and Powerline.
//! Fonts leave gaps between them, so they are drawn here, in whole device pixels.
//!
//! The geometry is ported from Ghostty's `src/font/sprite/draw`
//! (MIT, Copyright (c) 2024 Mitchell Hashimoto, Ghostty contributors).

/// In device pixels from the top left corner of the cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        alpha: f32,
    },
    Fill(Vec<(f32, f32)>),
    /// A line of the light thickness.
    Stroke(Vec<(f32, f32)>),
}

/// The cell to draw in: its size and how thick a light line is.
#[derive(Clone, Copy, Debug)]
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub light: i32,
}

/// Lines to the top, right, bottom and left, a digit each: 1 light, 2 heavy, 3 double.
/// Zero for the characters of the block that aren't made of such lines.
/// Made from the names in the Unicode Character Database.
#[rustfmt::skip]
const LINES: [u16; 128] = [
    0x0101, 0x0202, 0x1010, 0x2020, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000, 0x0110, 0x0210, 0x0120, 0x0220,
    0x0011, 0x0012, 0x0021, 0x0022, 0x1100, 0x1200, 0x2100, 0x2200,
    0x1001, 0x1002, 0x2001, 0x2002, 0x1110, 0x1210, 0x2110, 0x1120,
    0x2120, 0x2210, 0x1220, 0x2220, 0x1011, 0x1012, 0x2011, 0x1021,
    0x2021, 0x2012, 0x1022, 0x2022, 0x0111, 0x0112, 0x0211, 0x0212,
    0x0121, 0x0122, 0x0221, 0x0222, 0x1101, 0x1102, 0x1201, 0x1202,
    0x2101, 0x2102, 0x2201, 0x2202, 0x1111, 0x1112, 0x1211, 0x1212,
    0x2111, 0x1121, 0x2121, 0x2112, 0x2211, 0x1122, 0x1221, 0x2212,
    0x1222, 0x2122, 0x2221, 0x2222, 0x0000, 0x0000, 0x0000, 0x0000,
    0x0303, 0x3030, 0x0310, 0x0130, 0x0330, 0x0013, 0x0031, 0x0033,
    0x1300, 0x3100, 0x3300, 0x1003, 0x3001, 0x3003, 0x1310, 0x3130,
    0x3330, 0x1013, 0x3031, 0x3033, 0x0313, 0x0131, 0x0333, 0x1303,
    0x3101, 0x3303, 0x1313, 0x3131, 0x3333, 0x0000, 0x0000, 0x0000,
    0x0000, 0x0000, 0x0000, 0x0000, 0x0001, 0x1000, 0x0100, 0x0010,
    0x0002, 0x2000, 0x0200, 0x0020, 0x0201, 0x1020, 0x0102, 0x2010,
];

const LIGHT: u16 = 1;
const HEAVY: u16 = 2;
const DOUBLE: u16 = 3;

/// How to draw a character. None if that is left to the font.
pub fn shapes(c: char, canvas: Canvas) -> Option<Vec<Shape>> {
    let cp = u32::from(c);
    let mut out = vec![];
    match cp {
        0x2500..=0x257f => canvas.boxes(cp, &mut out),
        0x2580..=0x259f => canvas.block(cp, &mut out),
        0x2800..=0x28ff => canvas.braille(cp as u8, &mut out),
        0xe0b0..=0xe0bf => canvas.powerline(cp, &mut out),
        _ => return None,
    }
    Some(out)
}

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> Shape {
    Shape::Rect { x0, y0, x1, y1, alpha: 1. }
}

/// Points along a cubic curve, without its start.
fn curve(from: (f32, f32), a: (f32, f32), b: (f32, f32), to: (f32, f32)) -> impl Iterator<Item = (f32, f32)> {
    const STEPS: usize = 12;
    (1..=STEPS).map(move |i| {
        let t = i as f32 / STEPS as f32;
        let u = 1. - t;
        let at =
            |p: f32, a: f32, b: f32, q: f32| u * u * u * p + 3. * u * u * t * a + 3. * u * t * t * b + t * t * t * q;
        (at(from.0, a.0, b.0, to.0), at(from.1, a.1, b.1, to.1))
    })
}

impl Canvas {
    fn heavy(&self) -> i32 {
        self.light * 2
    }

    fn boxes(&self, cp: u32, out: &mut Vec<Shape>) {
        let (light, heavy) = (self.light, self.heavy());
        match cp {
            0x2504 => self.dashes(3, light, true, out),
            0x2505 => self.dashes(3, heavy, true, out),
            0x2506 => self.dashes(3, light, false, out),
            0x2507 => self.dashes(3, heavy, false, out),
            0x2508 => self.dashes(4, light, true, out),
            0x2509 => self.dashes(4, heavy, true, out),
            0x250a => self.dashes(4, light, false, out),
            0x250b => self.dashes(4, heavy, false, out),
            0x254c => self.dashes(2, light, true, out),
            0x254d => self.dashes(2, heavy, true, out),
            0x254e => self.dashes(2, light, false, out),
            0x254f => self.dashes(2, heavy, false, out),
            0x256d => self.arc(1., 1., out),
            0x256e => self.arc(-1., 1., out),
            0x256f => self.arc(-1., -1., out),
            0x2570 => self.arc(1., -1., out),
            0x2571 => out.push(self.rising()),
            0x2572 => out.push(self.falling()),
            0x2573 => out.extend([self.rising(), self.falling()]),
            _ => {
                let lines = LINES[(cp - 0x2500) as usize];
                self.lines([lines >> 12, lines >> 8 & 15, lines >> 4 & 15, lines & 15], out);
            }
        }
    }

    /// Lines from the edges that join in the middle.
    fn lines(&self, [up, right, down, left]: [u16; 4], out: &mut Vec<Shape>) {
        let (width, height, light, heavy) = (self.width, self.height, self.light, self.heavy());
        // Across the middle of each axis: light, heavy, and the outer sides of double.
        let (y0, x0) = ((height - light).max(0) / 2, (width - light).max(0) / 2);
        let (y1, x1) = (y0 + light, x0 + light);
        let (heavy_y0, heavy_x0) = ((height - heavy).max(0) / 2, (width - heavy).max(0) / 2);
        let (heavy_y1, heavy_x1) = (heavy_y0 + heavy, heavy_x0 + heavy);
        let (double_y0, double_x0) = ((y0 - light).max(0), (x0 - light).max(0));
        let (double_y1, double_x1) = (y1 + light, x1 + light);

        // How far a line goes past the middle, by what it meets there. `a` and `b` are the
        // lines across, `same` is whether the line goes on beyond the middle unchanged.
        let reach = |a: u16, b: u16, same: bool, [heavy, double, light, short]: [i32; 4]| {
            if a == HEAVY || b == HEAVY {
                heavy
            } else if a != b || same {
                if a == DOUBLE || b == DOUBLE { double } else { light }
            } else if a == 0 {
                light
            } else {
                short
            }
        };
        let up_end = reach(left, right, down == up, [heavy_y1, double_y1, y1, y0]);
        let down_start = reach(left, right, up == down, [heavy_y0, double_y0, y0, y1]);
        let left_end = reach(up, down, left == right, [heavy_x1, double_x1, x1, x0]);
        let right_start = reach(up, down, right == left, [heavy_x0, double_x0, x0, x1]);

        match up {
            LIGHT => out.push(rect(x0, 0, x1, up_end)),
            HEAVY => out.push(rect(heavy_x0, 0, heavy_x1, up_end)),
            DOUBLE => {
                out.push(rect(double_x0, 0, x0, if left == DOUBLE { y0 } else { up_end }));
                out.push(rect(x1, 0, double_x1, if right == DOUBLE { y0 } else { up_end }));
            }
            _ => {}
        }
        match right {
            LIGHT => out.push(rect(right_start, y0, width, y1)),
            HEAVY => out.push(rect(right_start, heavy_y0, width, heavy_y1)),
            DOUBLE => {
                out.push(rect(if up == DOUBLE { x1 } else { right_start }, double_y0, width, y0));
                out.push(rect(if down == DOUBLE { x1 } else { right_start }, y1, width, double_y1));
            }
            _ => {}
        }
        match down {
            LIGHT => out.push(rect(x0, down_start, x1, height)),
            HEAVY => out.push(rect(heavy_x0, down_start, heavy_x1, height)),
            DOUBLE => {
                out.push(rect(double_x0, if left == DOUBLE { y1 } else { down_start }, x0, height));
                out.push(rect(x1, if right == DOUBLE { y1 } else { down_start }, double_x1, height));
            }
            _ => {}
        }
        match left {
            LIGHT => out.push(rect(0, y0, left_end, y1)),
            HEAVY => out.push(rect(0, heavy_y0, left_end, heavy_y1)),
            DOUBLE => {
                out.push(rect(0, double_y0, if up == DOUBLE { x0 } else { left_end }, y0));
                out.push(rect(0, y1, if down == DOUBLE { x0 } else { left_end }, double_y1));
            }
            _ => {}
        }
    }

    /// Dashes that go on evenly in the next cell. Left-over pixels make some dashes longer,
    /// which shows less than uneven gaps.
    fn dashes(&self, count: i32, thickness: i32, horizontal: bool, out: &mut Vec<Shape>) {
        let (length, across) = if horizontal { (self.width, self.height) } else { (self.height, self.width) };
        let side = (across - thickness).max(0) / 2;
        let mut push = |from: i32, to: i32| {
            out.push(if horizontal {
                rect(from, side, to, side + thickness)
            } else {
                rect(side, from, side + thickness, to)
            });
        };
        if length < count * 2 {
            return push(0, length);
        }
        let gap = self.light.max(4).min(length / (2 * count));
        let dashes = length - gap * count;
        // Sideways the gaps are centered. Downwards the dash starts at the top, to meet solid lines.
        let mut at = if horizontal { gap / 2 } else { 0 };
        for i in 0..count {
            let end = at + dashes / count + i32::from(i < dashes % count);
            push(at, end);
            at = end + gap;
        }
    }

    /// A rounded corner between a side (`x` is 1 for the right) and the bottom (`y` is 1) or top.
    fn arc(&self, x: f32, y: f32, out: &mut Vec<Shape>) {
        let middle = |length: i32| ((length - self.light).max(0) / 2) as f32 + self.light as f32 / 2.;
        let (cx, cy) = (middle(self.width), middle(self.height));
        let r = self.width.min(self.height) as f32 / 2.;
        let start = (cx, cy + y * r);
        let end = (cx + x * r, cy);
        let mut points = vec![(cx, if y > 0. { self.height as f32 } else { 0. }), start];
        points.extend(curve(start, (cx, cy + y * r / 4.), (cx + x * r / 4., cy), end));
        points.push((if x > 0. { self.width as f32 } else { 0. }, cy));
        points.dedup();
        out.push(Shape::Stroke(points));
    }

    fn size(&self) -> (f32, f32) {
        (self.width as f32, self.height as f32)
    }

    fn rising(&self) -> Shape {
        let (w, h) = self.size();
        Shape::Stroke(vec![(0., h), (w, 0.)])
    }

    fn falling(&self) -> Shape {
        let (w, h) = self.size();
        Shape::Stroke(vec![(0., 0.), (w, h)])
    }

    fn block(&self, cp: u32, out: &mut Vec<Shape>) {
        let (w, h) = (self.width, self.height);
        let part = |length: i32, eighths: u32| (length as f32 * eighths as f32 / 8.).round() as i32;
        let (half_w, half_h) = (part(w, 4), part(h, 4));
        let mut quadrants = |top_left: bool, top_right: bool, bottom_left: bool, bottom_right: bool| {
            let all = [
                (top_left, rect(0, 0, half_w, half_h)),
                (top_right, rect(half_w, 0, w, half_h)),
                (bottom_left, rect(0, half_h, half_w, h)),
                (bottom_right, rect(half_w, half_h, w, h)),
            ];
            out.extend(all.into_iter().filter(|(on, _)| *on).map(|(_, r)| r));
        };
        let shade = |alpha: f32| Shape::Rect { x0: 0, y0: 0, x1: w, y1: h, alpha };
        let shape = match cp {
            0x2580 => rect(0, 0, w, half_h),
            0x2581..=0x2588 => rect(0, h - part(h, cp - 0x2580), w, h),
            0x2589..=0x258f => rect(0, 0, part(w, 0x2590 - cp), h),
            0x2590 => rect(half_w, 0, w, h),
            0x2591 => shade(0.25),
            0x2592 => shade(0.5),
            0x2593 => shade(0.75),
            0x2594 => rect(0, 0, w, part(h, 1)),
            0x2595 => rect(w - part(w, 1), 0, w, h),
            0x2596 => return quadrants(false, false, true, false),
            0x2597 => return quadrants(false, false, false, true),
            0x2598 => return quadrants(true, false, false, false),
            0x2599 => return quadrants(true, false, true, true),
            0x259a => return quadrants(true, false, false, true),
            0x259b => return quadrants(true, true, true, false),
            0x259c => return quadrants(true, true, false, true),
            0x259d => return quadrants(false, true, false, false),
            0x259e => return quadrants(false, true, true, false),
            _ => return quadrants(false, true, true, true),
        };
        out.push(shape);
    }

    fn braille(&self, dots: u8, out: &mut Vec<Shape>) {
        let (width, height) = (self.width, self.height);
        let mut dot = (width / 4).min(height / 8);
        let (mut gap_x, mut gap_y) = (width / 4, height / 8);
        let (mut margin_x, mut margin_y) = (gap_x / 2, gap_y / 2);
        let mut left_x = width - 2 * margin_x - gap_x - 2 * dot;
        let mut left_y = height - 2 * margin_y - 3 * gap_y - 4 * dot;
        // Spare pixels go to what matters most: a dot at all, margins, gaps, margins, bigger dots.
        if left_x >= 2 && left_y >= 4 && dot == 0 {
            (dot, left_x, left_y) = (1, left_x - 2, left_y - 4);
        }
        if left_x >= 2 && margin_x == 0 {
            (margin_x, left_x) = (1, left_x - 2);
        }
        if left_y >= 2 && margin_y == 0 {
            (margin_y, left_y) = (1, left_y - 2);
        }
        if left_x >= 1 {
            (gap_x, left_x) = (gap_x + 1, left_x - 1);
        }
        if left_y >= 3 {
            (gap_y, left_y) = (gap_y + 1, left_y - 3);
        }
        if left_x >= 2 {
            (margin_x, left_x) = (margin_x + 1, left_x - 2);
        }
        if left_y >= 2 {
            (margin_y, left_y) = (margin_y + 1, left_y - 2);
        }
        if left_x >= 2 && left_y >= 4 {
            dot += 1;
        }
        // Bits 0 to 2 are the left column from the top, 3 to 5 the right one, 6 and 7 the bottom row.
        for (bit, (column, row)) in
            [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)].into_iter().enumerate()
        {
            if dots >> bit & 1 == 1 {
                let (x, y) = (margin_x + column * (dot + gap_x), margin_y + row * (dot + gap_y));
                out.push(rect(x, y, x + dot, y + dot));
            }
        }
    }

    /// Separators of status lines: triangles, half circles and their outlines.
    fn powerline(&self, cp: u32, out: &mut Vec<Shape>) {
        let (w, h) = self.size();
        let mirror = |points: Vec<(f32, f32)>| points.into_iter().map(|(x, y)| (w - x, y)).collect();
        let arrow = || vec![(0., 0.), (w, h / 2.), (0., h)];
        let round = |inset: f32| {
            // The control points that make a cubic curve a quarter of a circle.
            const C: f32 = 0.552_284_8;
            let r = w.min(h / 2.) - inset;
            let (top, bottom) = (inset, h - inset);
            let mut points = vec![(0., top)];
            points.extend(curve((0., top), (r * C, top), (r, top + r - r * C), (r, top + r)));
            points.push((r, bottom - r));
            points.extend(curve((r, bottom - r), (r, bottom - r + r * C), (r * C, bottom), (0., bottom)));
            points.dedup();
            points
        };
        let inset = self.light as f32 / 2.;
        out.push(match cp {
            0xe0b0 => Shape::Fill(arrow()),
            0xe0b1 => Shape::Stroke(arrow()),
            0xe0b2 => Shape::Fill(mirror(arrow())),
            0xe0b3 => Shape::Stroke(mirror(arrow())),
            0xe0b4 => Shape::Fill(round(0.)),
            0xe0b5 => Shape::Stroke(round(inset)),
            0xe0b6 => Shape::Fill(mirror(round(0.))),
            0xe0b7 => Shape::Stroke(mirror(round(inset))),
            0xe0b8 => Shape::Fill(vec![(0., 0.), (w, h), (0., h)]),
            0xe0ba => Shape::Fill(vec![(w, 0.), (w, h), (0., h)]),
            0xe0bc => Shape::Fill(vec![(0., 0.), (w, 0.), (0., h)]),
            0xe0be => Shape::Fill(vec![(0., 0.), (w, 0.), (w, h)]),
            0xe0b9 | 0xe0bf => self.falling(),
            _ => self.rising(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: Canvas = Canvas { width: 16, height: 32, light: 2 };

    fn all() -> impl Iterator<Item = char> {
        (0x2500..=0x259f).chain(0x2800..=0x28ff).chain(0xe0b0..=0xe0bf).filter_map(char::from_u32)
    }

    /// The pixels that rectangles cover.
    fn pixels(c: char, canvas: Canvas) -> Vec<Vec<bool>> {
        let mut grid = vec![vec![false; canvas.width as usize]; canvas.height as usize];
        for shape in shapes(c, canvas).unwrap() {
            if let Shape::Rect { x0, y0, x1, y1, .. } = shape {
                for y in y0..y1 {
                    for x in x0..x1 {
                        grid[y as usize][x as usize] = true;
                    }
                }
            }
        }
        grid
    }

    #[test]
    fn everything_stays_in_its_cell_at_any_size() {
        for (width, height, light) in [(1, 1, 1), (3, 5, 1), (7, 15, 1), (8, 16, 1), (16, 32, 2), (43, 90, 6)] {
            let canvas = Canvas { width, height, light };
            for c in all() {
                for shape in shapes(c, canvas).unwrap() {
                    match shape {
                        Shape::Rect { x0, y0, x1, y1, .. } if width >= 8 => {
                            assert!(0 <= x0 && x0 <= x1 && x1 <= width, "{c} {canvas:?} {shape:?}");
                            assert!(0 <= y0 && y0 <= y1 && y1 <= height, "{c} {canvas:?} {shape:?}");
                        }
                        Shape::Rect { .. } => {}
                        Shape::Fill(p) | Shape::Stroke(p) => {
                            assert!(p.len() >= 2 && p.iter().all(|(x, y)| x.is_finite() && y.is_finite()));
                        }
                    }
                }
            }
        }
        assert_eq!(shapes('a', CELL), None);
    }

    #[test]
    fn lines_reach_exactly_the_edges_they_point_at() {
        for (i, lines) in LINES.iter().enumerate().filter(|(_, l)| **l != 0) {
            let c = char::from_u32(0x2500 + i as u32).unwrap();
            let p = pixels(c, CELL);
            let thick = |w: u16| [0, 2, 4, 4][usize::from(w)];
            let count = |it: &mut dyn Iterator<Item = bool>| it.filter(|on| *on).count();
            assert_eq!(count(&mut p[0].iter().copied()), thick(lines >> 12), "{c} up");
            assert_eq!(count(&mut p.iter().map(|r| r[15])), thick(lines >> 8 & 15), "{c} right");
            assert_eq!(count(&mut p[31].iter().copied()), thick(lines >> 4 & 15), "{c} down");
            assert_eq!(count(&mut p.iter().map(|r| r[0])), thick(lines & 15), "{c} left");
        }
    }

    #[test]
    fn double_corners_are_open_inside() {
        // ╔: the inner corner joins the inner lines, and nothing fills the space between.
        let p = pixels('╔', CELL);
        assert!(p[13][5] && p[17][9], "both corners");
        assert!(!p[15][7], "the gap");
        assert!(!p[12][4]);
        // ╬ leaves its middle empty.
        assert!(!pixels('╬', CELL)[15][7]);
    }

    #[test]
    fn blocks_fill_what_they_say() {
        let filled = |c| pixels(c, CELL).iter().flatten().filter(|on| **on).count();
        let whole = 16 * 32;
        assert_eq!(filled('█'), whole);
        assert_eq!(filled('▀') + filled('▄'), whole);
        assert_eq!(filled('▌') + filled('▐'), whole);
        assert_eq!(filled('▁'), whole / 8);
        assert_eq!(filled('▏'), whole / 8);
        assert_eq!(filled('▚') + filled('▞'), whole);
        assert_eq!(filled('▟'), whole * 3 / 4);
        assert_eq!(shapes('⠀', CELL).unwrap(), []);
        assert_eq!(shapes('⣿', CELL).unwrap().len(), 8);
        assert_eq!(shapes('⠁', CELL).unwrap()[0], shapes('⣿', CELL).unwrap()[0]);
    }
}
