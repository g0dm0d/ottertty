//! Where the panes of a tab are in a window, in whole pixels.
use ottertty_proto::api::{Direction, LayoutInfo, Spot};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    /// Start and length in the direction in which a split places its children.
    fn along(self, d: Direction) -> (i32, i32) {
        match d {
            Direction::Row => (self.x, self.width),
            Direction::Column => (self.y, self.height),
        }
    }

    fn with(self, d: Direction, start: i32, length: i32) -> Rect {
        match d {
            Direction::Row => Rect { x: start, width: length, ..self },
            Direction::Column => Rect { y: start, height: length, ..self },
        }
    }
}

/// What the arrangement depends on besides the layout.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Between two panes. The divider is drawn there.
    pub gap: i32,
    /// No pane is made smaller than this by hand.
    pub min_width: i32,
    pub min_height: i32,
}

impl Limits {
    fn min(&self, d: Direction) -> i32 {
        match d {
            Direction::Row => self.min_width,
            Direction::Column => self.min_height,
        }
    }

    /// The least length a part of the layout needs.
    fn need(&self, layout: &LayoutInfo, d: Direction) -> i32 {
        match layout {
            LayoutInfo::Pane { .. } => self.min(d),
            LayoutInfo::Split { direction, children, .. } => {
                let needs = children.iter().map(|c| self.need(c, d));
                if *direction == d {
                    needs.sum::<i32>() + self.gap * (children.len() as i32 - 1)
                } else {
                    needs.max().unwrap_or(0)
                }
            }
        }
    }

    /// Whether a pane has room for another one next to it.
    pub fn can_split(&self, pane: Rect, d: Direction) -> bool {
        pane.along(d).1 >= self.min(d) * 2 + self.gap
    }
}

/// The space between two children of a split.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divider {
    /// The split, as child numbers from the root.
    pub path: Vec<usize>,
    /// The child before it.
    pub index: usize,
    pub direction: Direction,
    pub area: Rect,
    /// The lengths of all children of the split.
    lengths: Vec<i32>,
    /// What the children on both sides need.
    needs: (i32, i32),
}

impl Divider {
    /// The weights of the split after moving the divider, as far as there is room.
    pub fn moved(&self, by: i32) -> Vec<u32> {
        let (before, after) = (self.lengths[self.index], self.lengths[self.index + 1]);
        // A side that is too small already may only grow.
        let by = by.max((self.needs.0 - before).min(0)).min((after - self.needs.1).max(0));
        let mut lengths = self.lengths.clone();
        lengths[self.index] += by;
        lengths[self.index + 1] -= by;
        lengths.into_iter().map(|l| l.max(1) as u32).collect()
    }

    /// Weights that give every child the same space.
    pub fn even(&self) -> Vec<u32> {
        vec![1; self.lengths.len()]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrangement {
    pub panes: Vec<(String, Rect)>,
    pub dividers: Vec<Divider>,
}

impl Arrangement {
    pub fn new(layout: &LayoutInfo, area: Rect, limits: &Limits) -> Self {
        let mut a = Arrangement::default();
        a.place(layout, area, limits, &mut vec![]);
        a
    }

    pub fn pane(&self, id: &str) -> Option<Rect> {
        self.panes.iter().find(|(p, _)| p == id).map(|(_, r)| *r)
    }

    fn place(&mut self, layout: &LayoutInfo, area: Rect, limits: &Limits, path: &mut Vec<usize>) {
        let (direction, children, weights) = match layout {
            LayoutInfo::Pane { pane } => return self.panes.push((pane.clone(), area)),
            LayoutInfo::Split { direction, children, weights } => (*direction, children, weights),
        };
        let (start, length) = area.along(direction);
        let room = (length - limits.gap * (children.len() as i32 - 1)).max(0);
        // A server that sent no weights would mean equal ones.
        let weight = |i: usize| u64::from(weights.get(i).copied().unwrap_or(1));
        let sum = (0..children.len()).map(weight).sum::<u64>().max(1);
        let mut before = 0;
        // Edges are rounded, not lengths, so nothing is lost at the end.
        let mut edge = 0;
        let lengths: Vec<i32> = (0..children.len())
            .map(|i| {
                before += weight(i);
                let next = ((room as u64 * before + sum / 2) / sum) as i32;
                next - std::mem::replace(&mut edge, next)
            })
            .collect();
        let mut at = start;
        for (i, child) in children.iter().enumerate() {
            path.push(i);
            self.place(child, area.with(direction, at, lengths[i]), limits, path);
            path.pop();
            at += lengths[i];
            if let Some(next) = children.get(i + 1) {
                self.dividers.push(Divider {
                    path: path.clone(),
                    index: i,
                    direction,
                    area: area.with(direction, at, limits.gap),
                    lengths: lengths.clone(),
                    needs: (limits.need(child, direction), limits.need(next, direction)),
                });
                at += limits.gap;
            }
        }
    }

    /// The divider that the keyboard moves for a pane: of the innermost split in this
    /// direction, the one after the pane, or before it if the pane comes last.
    pub fn divider_of(&self, layout: &LayoutInfo, pane: &str, direction: Direction) -> Option<&Divider> {
        let (mut at, mut path, mut found) = (layout, vec![], None);
        while let LayoutInfo::Split { direction: d, children, .. } = at {
            let i = children.iter().position(|c| contains(c, pane))?;
            if *d == direction {
                found = Some((path.clone(), i.min(children.len() - 2)));
            }
            path.push(i);
            at = &children[i];
        }
        let (path, index) = found?;
        self.dividers.iter().find(|d| d.path == path && d.index == index)
    }
}

const WHOLE: i64 = 10_000;

/// Where a floating pane is in the area of its tab.
pub fn float_rect(spot: Spot, area: Rect) -> Rect {
    let part = |share: u16, length: i32| ((i64::from(share) * i64::from(length) + WHOLE / 2) / WHOLE) as i32;
    Rect {
        x: area.x + part(spot.x, area.width),
        y: area.y + part(spot.y, area.height),
        width: part(spot.width, area.width),
        height: part(spot.height, area.height),
    }
}

/// The opposite of [`float_rect`].
pub fn float_spot(r: Rect, area: Rect) -> Spot {
    let share = |part: i32, length: i32| {
        let length = i64::from(length.max(1));
        ((i64::from(part) * WHOLE + length / 2) / length).clamp(0, WHOLE) as u16
    };
    Spot {
        x: share(r.x - area.x, area.width),
        y: share(r.y - area.y, area.height),
        width: share(r.width, area.width),
        height: share(r.height, area.height),
    }
}

/// What the mouse holds a floating pane by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Whole,
    /// -1 is the left or upper edge, 1 the right or lower one, 0 neither.
    Edge {
        x: i8,
        y: i8,
    },
}

impl Grip {
    /// The place after a move of the mouse. It stays inside the area and keeps the least size.
    pub fn moved(self, r: Rect, by: (i32, i32), area: Rect, limits: &Limits) -> Rect {
        let (gx, gy) = match self {
            Grip::Whole => (None, None),
            Grip::Edge { x, y } => (Some(x), Some(y)),
        };
        let (x, width) = slide(gx, (r.x, r.width), by.0, (area.x, area.width), limits.min_width);
        let (y, height) = slide(gy, (r.y, r.height), by.1, (area.y, area.height), limits.min_height);
        Rect { x, y, width, height }
    }
}

/// One direction of [`Grip::moved`], as start and length.
fn slide(edge: Option<i8>, r: (i32, i32), by: i32, area: (i32, i32), min: i32) -> (i32, i32) {
    let (start, end) = (r.0, r.0 + r.1);
    // One that is too small already may only grow.
    let min = min.min(r.1);
    match edge {
        None => ((start + by).min(area.0 + area.1 - r.1).max(area.0), r.1),
        Some(-1) => {
            let start = (start + by).max(area.0).min(end - min);
            (start, end - start)
        }
        Some(1) => (start, (end + by).min(area.0 + area.1).max(start + min) - start),
        Some(_) => r,
    }
}

/// Changes the shares in the split at `path`. Does nothing if it doesn't fit.
pub fn set_weights(layout: &mut LayoutInfo, path: &[usize], new: &[u32]) {
    let LayoutInfo::Split { children, weights, .. } = layout else { return };
    match path {
        [first, rest @ ..] => {
            if let Some(c) = children.get_mut(*first) {
                set_weights(c, rest, new);
            }
        }
        [] if new.len() == children.len() => *weights = new.into(),
        [] => {}
    }
}

fn contains(layout: &LayoutInfo, pane: &str) -> bool {
    match layout {
        LayoutInfo::Pane { pane: p } => p == pane,
        LayoutInfo::Split { children, .. } => children.iter().any(|c| contains(c, pane)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits { gap: 2, min_width: 20, min_height: 10 };

    fn leaf(p: &str) -> LayoutInfo {
        LayoutInfo::Pane { pane: p.into() }
    }

    fn split(direction: Direction, parts: Vec<(u32, LayoutInfo)>) -> LayoutInfo {
        let (weights, children) = parts.into_iter().unzip();
        LayoutInfo::Split { direction, children, weights }
    }

    /// a | (b above (c | d)) | e
    fn sample() -> LayoutInfo {
        let low = split(Direction::Row, vec![(1, leaf("c")), (2, leaf("d"))]);
        let middle = split(Direction::Column, vec![(5, leaf("b")), (3, low)]);
        split(Direction::Row, vec![(1, leaf("a")), (1, middle), (1, leaf("e"))])
    }

    #[test]
    fn any_area_is_covered_exactly_once() {
        for (width, height) in [(1000, 700), (997, 613), (101, 53), (31, 17)] {
            let area = Rect { x: 3, y: 5, width, height };
            let a = Arrangement::new(&sample(), area, &LIMITS);
            let mut hits = vec![0; (width * height) as usize];
            for r in a.panes.iter().map(|(_, r)| *r).chain(a.dividers.iter().map(|d| d.area)) {
                assert!(r.width >= 0 && r.height >= 0, "{r:?}");
                for y in r.y..r.y + r.height {
                    for x in r.x..r.x + r.width {
                        hits[((y - area.y) * width + x - area.x) as usize] += 1;
                    }
                }
            }
            assert!(hits.iter().all(|h| *h == 1), "{width}x{height}");
            assert_eq!((a.panes.len(), a.dividers.len()), (5, 4));
        }
        // Too small for anything: no panic, no negative sizes.
        let a = Arrangement::new(&sample(), Rect { width: 3, height: 1, ..Rect::default() }, &LIMITS);
        assert!(a.panes.iter().all(|(_, r)| r.width >= 0 && r.height >= 0));
    }

    #[test]
    fn dividers_follow_the_mouse_until_there_is_no_room() {
        let area = Rect { width: 304, height: 100, ..Rect::default() };
        let a = Arrangement::new(&sample(), area, &LIMITS);
        let first = a.dividers.iter().find(|d| d.path.is_empty() && d.index == 0).unwrap();
        assert_eq!(first.moved(0), [100, 100, 100]);
        assert_eq!(first.moved(30), [130, 70, 100]);
        // The middle holds two panes side by side, so it needs 42 pixels.
        assert_eq!(first.moved(500), [158, 42, 100]);
        assert_eq!(first.moved(-500), [20, 180, 100]);
        assert_eq!(first.even(), [1, 1, 1]);
        // Already too small: it may grow but not shrink.
        let tiny = Arrangement::new(&sample(), Rect { width: 34, height: 100, ..Rect::default() }, &LIMITS);
        let first = &tiny.dividers.iter().find(|d| d.path.is_empty() && d.index == 0).unwrap();
        assert_eq!(first.moved(-5), first.moved(0));
        assert_eq!(first.moved(5), first.moved(0));
    }

    #[test]
    fn a_floating_pane_stays_in_its_tab() {
        let area = Rect { x: 100, y: 50, width: 1000, height: 500 };
        let spot = Spot { x: 1000, y: 1000, width: 8000, height: 8000 };
        let r = float_rect(spot, area);
        assert_eq!(r, Rect { x: 200, y: 100, width: 800, height: 400 });
        assert_eq!(float_spot(r, area), spot);
        let moved = |grip: Grip, by| grip.moved(r, by, area, &LIMITS);
        assert_eq!(moved(Grip::Whole, (-10, 20)), Rect { x: 190, y: 120, ..r });
        assert_eq!(moved(Grip::Whole, (900, -900)), Rect { x: 300, y: 50, ..r });
        assert_eq!(moved(Grip::Edge { x: 1, y: 0 }, (50, 50)), Rect { width: 850, ..r });
        assert_eq!(moved(Grip::Edge { x: 1, y: 1 }, (900, -900)), Rect { width: 900, height: 10, ..r });
        assert_eq!(moved(Grip::Edge { x: -1, y: -1 }, (900, -900)), Rect { x: 980, y: 50, width: 20, height: 450 });
        // Without any room it must not panic.
        assert_eq!(float_rect(spot, Rect::default()), Rect::default());
        assert_eq!(float_spot(Rect::default(), Rect::default()), Spot { x: 0, y: 0, width: 0, height: 0 });
    }

    #[test]
    fn the_keyboard_moves_the_nearest_divider() {
        let (layout, area) = (sample(), Rect { width: 400, height: 300, ..Rect::default() });
        let a = Arrangement::new(&layout, area, &LIMITS);
        let of = |pane, d| a.divider_of(&layout, pane, d).map(|d| (d.path.clone(), d.index));
        assert_eq!(of("a", Direction::Row), Some((vec![], 0)));
        assert_eq!(of("e", Direction::Row), Some((vec![], 1)));
        assert_eq!(of("d", Direction::Row), Some((vec![1, 1], 0)));
        assert_eq!(of("d", Direction::Column), Some((vec![1], 0)));
        assert_eq!(of("a", Direction::Column), None);
        assert!(LIMITS.can_split(a.pane("a").unwrap(), Direction::Row));
        assert!(!LIMITS.can_split(Rect { width: 41, height: 300, ..area }, Direction::Row));
    }
}
