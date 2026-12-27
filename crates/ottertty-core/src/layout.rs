use crate::Id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Side by side.
    Row,
    /// One above another.
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub fn direction(self) -> Direction {
        match self {
            Side::Left | Side::Right => Direction::Row,
            Side::Up | Side::Down => Direction::Column,
        }
    }

    /// Whether this side comes first in reading order.
    fn is_before(self) -> bool {
        matches!(self, Side::Left | Side::Up)
    }
}

/// How a tab is divided. A split always has at least two children, none of
/// which is a split in the same direction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    Pane(Id),
    Split { direction: Direction, children: Vec<Child> },
}

/// A part of a split. Its share is its weight out of the sum of all weights.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub weight: u32,
    pub layout: Layout,
}

/// Where a pane is, as fractions of the tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Larger sums are scaled down, so weights never overflow.
const MAX_WEIGHTS: u64 = 1 << 20;

impl Layout {
    /// Whether it follows the rules above. Repeated panes are not looked for.
    pub fn is_valid(&self) -> bool {
        let Layout::Split { direction, children } = self else { return true };
        let fine = |c: &Child| {
            let same = matches!(&c.layout, Layout::Split { direction: d, .. } if d == direction);
            c.weight > 0 && !same && c.layout.is_valid()
        };
        children.len() > 1
            && children.iter().map(|c| u64::from(c.weight)).sum::<u64>() <= MAX_WEIGHTS
            && children.iter().all(fine)
    }

    pub fn panes(&self) -> Vec<Id> {
        match self {
            Layout::Pane(id) => vec![*id],
            Layout::Split { children, .. } => children.iter().flat_map(|c| c.layout.panes()).collect(),
        }
    }

    pub fn contains(&self, pane: Id) -> bool {
        match self {
            Layout::Pane(id) => *id == pane,
            Layout::Split { children, .. } => children.iter().any(|c| c.layout.contains(pane)),
        }
    }

    /// Puts `new` next to the pane `at`, which gives up half of its space.
    /// Returns false if `at` isn't here.
    pub fn insert(&mut self, at: Id, side: Side, new: Id) -> bool {
        match self {
            Layout::Pane(id) if *id == at => {
                let (first, second) = if side.is_before() { (new, at) } else { (at, new) };
                let child = |id| Child { weight: 1, layout: Layout::Pane(id) };
                *self = Layout::Split { direction: side.direction(), children: vec![child(first), child(second)] };
                true
            }
            Layout::Pane(_) => false,
            Layout::Split { direction, children } => {
                let here = children.iter().position(|c| c.layout == Layout::Pane(at));
                let Some(i) = here.filter(|_| *direction == side.direction()) else {
                    return children.iter_mut().any(|c| c.layout.insert(at, side, new));
                };
                let half = children[i].weight;
                let mut weights: Vec<u64> = children.iter().map(|c| u64::from(c.weight) * 2).collect();
                weights[i] = half.into();
                let i = if side.is_before() { i } else { i + 1 };
                weights.insert(i, half.into());
                children.insert(i, Child { weight: half, layout: Layout::Pane(new) });
                weigh(children, &weights);
                true
            }
        }
    }

    /// The layout without `pane`, or `None` if nothing is left. The others
    /// share its space in proportion.
    pub fn without(self, pane: Id) -> Option<Layout> {
        let Layout::Split { direction, children } = self else {
            return (self != Layout::Pane(pane)).then_some(self);
        };
        let mut left: Vec<Child> = children
            .into_iter()
            .filter_map(|c| Some(Child { weight: c.weight, layout: c.layout.without(pane)? }))
            .collect();
        if left.len() < 2 {
            return left.pop().map(|c| c.layout);
        }
        // A child that lost its own split may now be one in our direction.
        let inner = |c: &Child| matches!(&c.layout, Layout::Split { direction: d, .. } if *d == direction);
        if let Some(i) = left.iter().position(inner) {
            let Child { weight, layout: Layout::Split { children: grand, .. } } = left.remove(i) else {
                unreachable!("just checked")
            };
            let sum: u64 = grand.iter().map(|c| u64::from(c.weight)).sum();
            let mut weights: Vec<u64> = left.iter().map(|c| u64::from(c.weight) * sum).collect();
            weights.splice(i..i, grand.iter().map(|c| u64::from(c.weight) * u64::from(weight)));
            left.splice(i..i, grand);
            weigh(&mut left, &weights);
        }
        Some(Layout::Split { direction, children: left })
    }

    /// Changes the shares of the split at `path`, a list of child numbers from
    /// the root. Returns false, changing nothing, if it doesn't fit.
    pub fn set_weights(&mut self, path: &[usize], weights: &[u32]) -> bool {
        let Layout::Split { children, .. } = self else { return false };
        match path {
            [first, rest @ ..] => children.get_mut(*first).is_some_and(|c| c.layout.set_weights(rest, weights)),
            [] if weights.len() != children.len() || weights.contains(&0) => false,
            [] => {
                weigh(children, &weights.iter().map(|w| u64::from(*w)).collect::<Vec<_>>());
                true
            }
        }
    }

    /// Trades the places of two panes. One that isn't here is only replaced by the other.
    pub fn swap(&mut self, a: Id, b: Id) {
        match self {
            Layout::Pane(id) if *id == a => *id = b,
            Layout::Pane(id) if *id == b => *id = a,
            Layout::Pane(_) => {}
            Layout::Split { children, .. } => children.iter_mut().for_each(|c| c.layout.swap(a, b)),
        }
    }

    /// Turns every split, so what stood side by side is one above another and the other way round.
    /// The order and the shares stay, so doing it twice changes nothing.
    pub fn turn(&mut self) {
        let Layout::Split { direction, children } = self else { return };
        *direction = match direction {
            Direction::Row => Direction::Column,
            Direction::Column => Direction::Row,
        };
        children.iter_mut().for_each(|c| c.layout.turn());
    }

    /// Moves the edge of a pane outwards by a share of the tab, or inwards if it is negative.
    /// Both sides of the edge keep some room. False if nothing is on that side.
    pub fn grow(&mut self, pane: Id, side: Side, by: f64) -> bool {
        self.grow_in(pane, side, by, 1.)
    }

    /// `length` is how much of the tab this part covers in the direction of `side`.
    fn grow_in(&mut self, pane: Id, side: Side, by: f64, length: f64) -> bool {
        const LEAST: f64 = 0.05;
        let Layout::Split { direction, children } = self else { return false };
        let Some(i) = children.iter().position(|c| c.layout.contains(pane)) else { return false };
        let along = *direction == side.direction();
        let sum: f64 = children.iter().map(|c| f64::from(c.weight)).sum();
        let share = |c: &Child| f64::from(c.weight) / sum * length;
        // The innermost split with an edge there has the edge of the pane itself.
        let inner = if along { share(&children[i]) } else { length };
        if children[i].layout.grow_in(pane, side, by, inner) {
            return true;
        }
        let other = if side.is_before() { i.checked_sub(1) } else { Some(i + 1).filter(|o| *o < children.len()) };
        let Some(other) = other.filter(|_| along) else { return false };
        let (mine, theirs) = (share(&children[i]), share(&children[other]));
        // A side that is too small already may only grow.
        let by = by.max((LEAST - mine).min(0.)).min((theirs - LEAST).max(0.));
        let mut shares: Vec<f64> = children.iter().map(share).collect();
        shares[i] += by;
        shares[other] -= by;
        let weights: Vec<u64> = shares.iter().map(|s| (s / length * 10_000.).round().max(1.) as u64).collect();
        weigh(children, &weights);
        true
    }

    /// Every pane and its place.
    pub fn areas(&self) -> Vec<(Id, Area)> {
        let mut out = Vec::new();
        self.place(Area { x: 0., y: 0., width: 1., height: 1. }, &mut out);
        out
    }

    fn place(&self, area: Area, out: &mut Vec<(Id, Area)>) {
        match self {
            Layout::Pane(id) => out.push((*id, area)),
            Layout::Split { direction, children } => {
                let sum: f64 = children.iter().map(|c| f64::from(c.weight)).sum();
                let mut before = 0.;
                for c in children {
                    let (from, share) = (before / sum, f64::from(c.weight) / sum);
                    before += f64::from(c.weight);
                    c.layout.place(
                        match direction {
                            Direction::Row => Area { x: area.x + area.width * from, width: area.width * share, ..area },
                            Direction::Column => {
                                Area { y: area.y + area.height * from, height: area.height * share, ..area }
                            }
                        },
                        out,
                    );
                }
            }
        }
    }

    /// The pane across the given edge of `pane`. Of several, the one that shares
    /// most of the edge, and of equals the first.
    pub fn neighbor(&self, pane: Id, side: Side) -> Option<Id> {
        const NEAR: f64 = 1e-6;
        // Start and end across the edge, then along it.
        let spans = |a: Area| match side.direction() {
            Direction::Row => ((a.x, a.x + a.width), (a.y, a.y + a.height)),
            Direction::Column => ((a.y, a.y + a.height), (a.x, a.x + a.width)),
        };
        let areas = self.areas();
        let (across, along) = spans(areas.iter().find(|(id, _)| *id == pane)?.1);
        let mut best = None;
        for (id, area) in areas {
            let (a, l) = spans(area);
            let gap = if side.is_before() { a.1 - across.0 } else { a.0 - across.1 };
            let shared = l.1.min(along.1) - l.0.max(along.0);
            if gap.abs() < NEAR && shared > NEAR && best.is_none_or(|(_, most)| shared > most + NEAR) {
                best = Some((id, shared));
            }
        }
        best.map(|(id, _)| id)
    }
}

/// Sets weights in their smallest form.
fn weigh(children: &mut [Child], weights: &[u64]) {
    let gcd = weights.iter().fold(0, |mut a, &b| {
        let mut b = b;
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    });
    let sum = weights.iter().fold(0u64, |s, w| s.saturating_add(w / gcd.max(1)));
    let scale = sum.div_ceil(MAX_WEIGHTS).max(1);
    for (c, w) in children.iter_mut().zip(weights) {
        c.weight = (w / gcd.max(1) / scale).max(1) as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn ids<const N: usize>() -> [Id; N] {
        [(); N].map(|_| Id::new(Kind::Pane))
    }

    #[test]
    fn panes_trade_places_and_grow() {
        // a | (b over c)
        let [a, b, c, x] = ids();
        let mut l = Layout::Pane(a);
        l.insert(a, Side::Right, b);
        l.insert(b, Side::Down, c);
        let width = |l: &Layout, p| l.areas().iter().find(|(id, _)| *id == p).unwrap().1.width;
        let height = |l: &Layout, p| l.areas().iter().find(|(id, _)| *id == p).unwrap().1.height;
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} {b}");
        assert!(l.grow(b, Side::Left, 0.1));
        near(width(&l, a), 0.4);
        near(width(&l, c), 0.6);
        assert!(l.grow(b, Side::Down, -0.2));
        near(height(&l, b), 0.3);
        assert!(l.grow(a, Side::Right, 5.));
        near(width(&l, a), 0.95);
        assert!(l.grow(a, Side::Right, -5.));
        near(width(&l, a), 0.05);
        assert!(!l.grow(a, Side::Left, 0.1) && !l.grow(b, Side::Up, 0.1) && !l.grow(x, Side::Left, 0.1));
        assert!(l.is_valid());
        l.swap(a, c);
        assert_eq!(l.panes(), [c, b, a]);
        l.swap(a, x);
        assert_eq!(l.panes(), [c, b, x]);
    }

    #[test]
    fn turning_trades_width_for_height_and_back() {
        // a | (b over c), with a at a quarter.
        let [a, b, c] = ids();
        let mut l = Layout::Pane(a);
        l.turn();
        assert_eq!(l, Layout::Pane(a));
        assert!(l.insert(a, Side::Right, b) && l.insert(b, Side::Down, c) && l.set_weights(&[], &[1, 3]));
        let before = l.clone();
        l.turn();
        assert!(l.is_valid());
        for ((p, was), (q, is)) in before.areas().into_iter().zip(l.areas()) {
            assert_eq!((p, was.x, was.y, was.width, was.height), (q, is.y, is.x, is.height, is.width));
        }
        l.turn();
        assert_eq!(l, before);
    }

    fn weights(l: &Layout) -> Vec<u32> {
        let Layout::Split { children, .. } = l else { panic!("{l:?}") };
        children.iter().map(|c| c.weight).collect()
    }

    #[test]
    fn a_split_in_the_same_direction_adds_a_sibling() {
        let [a, b, c, d] = ids();
        let mut l = Layout::Pane(a);
        assert!(l.insert(a, Side::Right, b) && l.insert(b, Side::Left, c));
        assert_eq!((l.panes(), weights(&l)), (vec![a, c, b], vec![2, 1, 1]));
        assert!(l.insert(b, Side::Up, d));
        assert_eq!((l.panes(), weights(&l)), (vec![a, c, d, b], vec![2, 1, 1]));
        assert!(!l.insert(Id::new(Kind::Pane), Side::Up, d));
    }

    #[test]
    fn removing_a_pane_merges_splits_without_moving_the_others() {
        // a | (b above (c | d)): without b, all three stand side by side.
        let [a, b, c, d] = ids();
        let mut l = Layout::Pane(a);
        assert!(l.insert(a, Side::Right, b) && l.insert(b, Side::Down, c) && l.insert(c, Side::Right, d));
        assert!(l.set_weights(&[], &[1, 2]) && l.set_weights(&[1, 1], &[1, 3]));
        let l = l.without(b).unwrap();
        assert_eq!((l.panes(), weights(&l)), (vec![a, c, d], vec![2, 1, 3]));
        assert_eq!(l.without(a).unwrap().without(c).unwrap().without(d), None);
    }

    #[test]
    fn weights_that_do_not_fit_change_nothing() {
        let [a, b] = ids();
        let mut l = Layout::Pane(a);
        assert!(!l.set_weights(&[], &[1]));
        l.insert(a, Side::Right, b);
        let before = l.clone();
        for (path, w) in [(&[][..], &[1, 2, 3][..]), (&[], &[0, 1]), (&[0], &[1, 1]), (&[7], &[1, 1])] {
            assert!(!l.set_weights(path, w), "{path:?} {w:?}");
        }
        assert_eq!(l, before);
        assert!(l.set_weights(&[], &[u32::MAX, 1]));
        assert!(weights(&l)[1] == 1);
    }

    #[test]
    fn neighbors_share_the_longest_edge() {
        // a | (b above c), with b taller; then d below a.
        let [a, b, c, d] = ids();
        let mut l = Layout::Pane(a);
        assert!(l.insert(a, Side::Right, b) && l.insert(b, Side::Down, c));
        assert!(l.set_weights(&[1], &[2, 1]));
        assert_eq!(l.neighbor(a, Side::Right), Some(b));
        assert_eq!(l.neighbor(c, Side::Left), Some(a));
        assert_eq!(l.neighbor(c, Side::Up), Some(b));
        assert_eq!(l.neighbor(a, Side::Left), None);
        assert_eq!(l.neighbor(b, Side::Up), None);
        l.insert(a, Side::Down, d);
        assert_eq!(l.neighbor(c, Side::Left), Some(d));
    }
}
