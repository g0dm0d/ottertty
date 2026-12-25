//! How things in the window move: curves, and which of them each kind of change uses.
use std::collections::BTreeMap;

/// Everything that can move. What isn't set comes from the name before the dot, then from `all`.
pub const PARTS: [&str; 12] = [
    "all",
    "panes",
    "panes.open",
    "panes.close",
    "panes.move",
    "floating",
    "floating.open",
    "floating.close",
    "tabs",
    "sessions",
    "palette",
    "border",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// The two inner points, as in CSS.
    Bezier([f32; 4]),
    /// It takes as long as it takes, and may go too far first.
    Spring { stiffness: f32, damping: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Slide,
    Pop,
    Fade,
}

/// What the settings say about one part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub on: Option<bool>,
    pub curve: Option<String>,
    /// In seconds.
    pub time: Option<f32>,
    pub style: Option<Style>,
}

/// Without anything set, nothing moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Motion {
    pub curves: BTreeMap<String, Curve>,
    pub parts: BTreeMap<String, Part>,
}

/// How one thing moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub curve: Curve,
    pub time: f32,
    pub style: Style,
}

/// How near the end counts as there.
const NEAR: f32 = 0.002;
/// Nothing moves for longer, whatever the spring.
const LONGEST: f32 = 3.;

pub fn built_in(name: &str) -> Option<Curve> {
    Some(match name {
        "linear" => Curve::Bezier([0., 0., 1., 1.]),
        "ease" => Curve::Bezier([0.2, 0.8, 0.2, 1.]),
        "snappy" => Curve::Spring { stiffness: 500., damping: 42. },
        "bouncy" => Curve::Spring { stiffness: 350., damping: 22. },
        _ => return None,
    })
}

impl Motion {
    /// A look in which everything moves in the same way.
    pub(crate) fn all(curve: &str, style: Option<Style>) -> Self {
        let part = Part { on: Some(true), curve: Some(curve.into()), time: Some(0.15), style };
        Self { parts: [("all".to_owned(), part)].into(), ..Self::default() }
    }

    pub fn curve(&self, name: &str) -> Option<Curve> {
        self.curves.get(name).copied().or_else(|| built_in(name))
    }

    /// How a part moves, or `None` if it doesn't.
    pub fn of(&self, name: &str) -> Option<Step> {
        let parent = name.split('.').next().unwrap_or(name);
        let chain: Vec<_> = [name, parent, "all"].iter().filter_map(|n| self.parts.get(*n)).collect();
        if !chain.iter().find_map(|p| p.on)? {
            return None;
        }
        let curve = chain.iter().find_map(|p| p.curve.as_deref()).unwrap_or("ease");
        let usual = match parent {
            "tabs" | "sessions" | "palette" => Style::Slide,
            "border" => Style::Fade,
            _ => Style::Pop,
        };
        Some(Step {
            curve: self.curve(curve)?,
            time: chain.iter().find_map(|p| p.time).unwrap_or(0.2),
            style: chain.iter().find_map(|p| p.style).unwrap_or(usual),
        })
    }
}

impl Step {
    /// How much of the way is done after so many seconds; a spring may go past 1.
    /// `None` once it is over.
    pub fn at(&self, elapsed: f32) -> Option<f32> {
        match self.curve {
            Curve::Bezier(points) => (elapsed < self.time).then(|| bezier(points, elapsed / self.time)),
            Curve::Spring { stiffness, damping } => {
                let w = stiffness.sqrt();
                let ratio = damping / (2. * w);
                // How fast the slowest part of it dies away.
                let slowest = if ratio > 1. { w * (ratio - (ratio * ratio - 1.).sqrt()) } else { w * ratio };
                let end = (-NEAR.ln() / slowest).min(LONGEST);
                (elapsed < end).then(|| spring(w, ratio, elapsed))
            }
        }
    }
}

fn bezier([x1, y1, x2, y2]: [f32; 4], x: f32) -> f32 {
    let at = |a: f32, b: f32, t: f32| {
        let u = 1. - t;
        3. * u * u * t * a + 3. * u * t * t * b + t * t * t
    };
    // x only grows with t, so halving finds it.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) / 2.;
        if at(x1, x2, middle) < x { low = middle } else { high = middle }
    }
    at(y1, y2, (low + high) / 2.)
}

/// A weight of 1 on a spring, let go at 0 and pulled to 1.
fn spring(w: f32, ratio: f32, t: f32) -> f32 {
    if (ratio - 1.).abs() < 0.001 {
        1. - (-w * t).exp() * (1. + w * t)
    } else if ratio < 1. {
        let turn = w * (1. - ratio * ratio).sqrt();
        1. - (-ratio * w * t).exp() * ((turn * t).cos() + ratio * w / turn * (turn * t).sin())
    } else {
        let root = (ratio * ratio - 1.).sqrt();
        let (slow, fast) = (w * (ratio - root), w * (ratio + root));
        1. - (fast * (-slow * t).exp() - slow * (-fast * t).exp()) / (fast - slow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_go_from_start_to_end() {
        for curve in ["linear", "ease", "snappy", "bouncy"] {
            let step = Step { curve: built_in(curve).unwrap(), time: 0.2, style: Style::Pop };
            assert!(step.at(0.).unwrap().abs() < 0.001, "{curve}");
            let mut t = 0.;
            let (mut last, mut most) = (0., 0f32);
            while let Some(p) = step.at(t) {
                (last, t) = (p, t + 0.001);
                most = most.max(p);
            }
            assert!((last - 1.).abs() < 0.02, "{curve} ends at {last}");
            assert!(t < 0.7, "{curve} takes {t} s");
            assert_eq!(most > 1.01, curve == "bouncy", "{curve} goes to {most}");
        }
        let linear = Step { curve: built_in("linear").unwrap(), time: 2., style: Style::Pop };
        assert!((linear.at(0.5).unwrap() - 0.25).abs() < 0.001);
        // Stiff ones without a swing, and ones that would never end.
        for (stiffness, damping) in [(100., 20.), (100., 60.), (10., 1.)] {
            let step = Step { curve: Curve::Spring { stiffness, damping }, time: 0., style: Style::Pop };
            assert!(step.at(0.).unwrap().abs() < 0.001 && step.at(LONGEST).is_none());
        }
    }

    #[test]
    fn what_is_not_set_comes_from_the_parent() {
        let mut m = Motion::default();
        assert_eq!(m.of("panes.open"), None);
        let part = |on, curve: Option<&str>, time| Part { on, curve: curve.map(Into::into), time, style: None };
        m.parts.insert("all".into(), part(Some(true), Some("linear"), Some(1.)));
        m.parts.insert("panes".into(), part(Some(true), None, Some(2.)));
        m.parts.insert("panes.close".into(), part(Some(false), None, None));
        let open = m.of("panes.open").unwrap();
        assert_eq!((open.curve, open.time, open.style), (built_in("linear").unwrap(), 2., Style::Pop));
        assert_eq!(m.of("panes.close"), None);
        assert_eq!(m.of("tabs").map(|s| (s.time, s.style)), Some((1., Style::Slide)));
        m.parts.insert("all".into(), part(Some(false), None, None));
        assert!(m.of("panes.move").is_some() && m.of("tabs").is_none());
    }
}
