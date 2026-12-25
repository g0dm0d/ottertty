//! Lets frames glide to their places. A terminal has its new size from the start, so its text
//! is laid out once, and only what the frame shows of it changes on the way.
use crate::{dress::Colors, view::TerminalView, window::WindowView};
use gpui::*;
use ottertty_client::{
    geometry::Rect,
    look::Paint,
    motion::{Motion, Step, Style},
};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

/// How far something slides in, in logical pixels.
const SLIDE: f32 = 48.;
/// The size from which something pops up.
const SMALL: f32 = 0.88;

/// What it is painted with, and its width.
type Border = Option<(Paint, f32)>;

/// One pane as it was drawn last.
struct Track {
    from: Rect,
    to: Rect,
    /// `None` when it is in its place.
    run: Option<(Instant, Step)>,
    opening: bool,
    now: Rect,
    skin: Skin,
    border: Border,
    /// The border before, and since when there is another one.
    fading: Option<(Border, Instant, Step)>,
}

/// What it takes to draw a pane that is gone.
#[derive(Clone)]
pub(crate) struct Skin {
    pub view: Entity<TerminalView>,
    /// The terminal's place in the frame, and its size.
    pub inside: Bounds<Pixels>,
    pub under: Hsla,
    pub radius: f32,
}

struct Ghost {
    at: Rect,
    skin: Skin,
    start: Instant,
    step: Step,
    floating: bool,
}

/// Which panes are on screen: a session, one of its tabs, and that tab's number.
#[derive(Clone, PartialEq)]
pub(crate) struct Scene {
    pub session: String,
    pub tab: String,
    pub index: usize,
}

/// Where a pane is drawn now.
#[derive(Clone, Copy)]
pub(crate) struct Spot {
    pub rect: Rect,
    pub opacity: f32,
    /// The frame has another size than the terminal in it.
    pub moving: bool,
}

#[derive(Default)]
pub(crate) struct Moves {
    scene: Option<Scene>,
    window: Size<Pixels>,
    now: Option<Instant>,
    motion: Motion,
    scale: f32,
    /// The panes of the scene, with those that a zoomed one covers.
    known: HashSet<String>,
    tracks: HashMap<String, Track>,
    ghosts: Vec<Ghost>,
    /// All of the panes come in from a side.
    entrance: Option<((f32, f32), Instant, Step)>,
    palette: Option<Instant>,
    busy: bool,
    /// When the frames of the present motion were drawn, for --stats.
    frames: Vec<Instant>,
}

fn mix(a: Rect, b: Rect, p: f32) -> Rect {
    let part = |a: i32, b: i32| a + ((b - a) as f32 * p).round() as i32;
    Rect {
        x: part(a.x, b.x),
        y: part(a.y, b.y),
        width: part(a.width, b.width).max(0),
        height: part(a.height, b.height).max(0),
    }
}

/// The rectangle around the same middle.
fn scaled(r: Rect, by: f32) -> Rect {
    let (width, height) = ((r.width as f32 * by).round() as i32, (r.height as f32 * by).round() as i32);
    Rect { x: r.x + (r.width - width) / 2, y: r.y + (r.height - height) / 2, width, height }
}

/// Something that is there by a share of `p`, which may be more than 1.
fn partly(r: Rect, p: f32, style: Style, scale: f32) -> Spot {
    let rect = match style {
        Style::Pop => scaled(r, SMALL + (1. - SMALL) * p),
        Style::Slide => Rect { y: r.y + (SLIDE * scale * (1. - p)).round() as i32, ..r },
        Style::Fade => r,
    };
    Spot { rect, opacity: p.clamp(0., 1.), moving: true }
}

impl Moves {
    fn after(&self, start: Instant) -> f32 {
        self.now.map_or(0., |n| n.saturating_duration_since(start).as_secs_f32())
    }

    /// Before a frame is drawn. `held` means that the mouse moves something, which has to follow
    /// it at once.
    pub(crate) fn begin(
        &mut self,
        scene: Scene,
        known: HashSet<String>,
        motion: &Motion,
        held: bool,
        window: &Window,
        cx: &App,
    ) {
        let now = Instant::now();
        (self.now, self.scale, self.busy) = (Some(now), window.scale_factor(), false);
        self.motion = if cx.reduce_motion() { Motion::default() } else { motion.clone() };
        let size = window.viewport_size();
        let before = self.scene.replace(scene.clone());
        let same = before.as_ref().is_some_and(|b| (&b.session, &b.tab) == (&scene.session, &scene.tab));
        if !same {
            self.tracks.clear();
            self.ghosts.clear();
            self.known.clone_from(&known);
            self.entrance = before.and_then(|b| {
                let (part, side) = if b.session != scene.session {
                    ("sessions", (0., 1.))
                } else {
                    ("tabs", (if b.index < scene.index { 1. } else { -1. }, 0.))
                };
                let step = self.motion.of(part)?;
                Some((if step.style == Style::Slide { side } else { (0., 0.) }, now, step))
            });
        }
        if held || self.window != size {
            // Everything is in its place at once.
            for t in self.tracks.values_mut() {
                (t.run, t.now) = (None, t.to);
            }
            self.window = size;
            self.known.extend(known.iter().cloned());
            self.ghosts.clear();
            // Those that change their place in this frame do so without a way.
            self.motion
                .parts
                .insert("panes".into(), ottertty_client::motion::Part { on: Some(false), ..Default::default() });
            self.motion.parts.retain(|name, _| !name.starts_with("panes."));
        }
        let gone: Vec<_> = self.tracks.keys().filter(|id| !known.contains(*id)).cloned().collect();
        for id in gone {
            let floating = id.starts_with(FLOAT);
            if let Some(t) = self.tracks.remove(&id)
                && !floating
            {
                self.leave(t, false);
            }
        }
        self.known.retain(|id| known.contains(id));
    }

    fn leave(&mut self, t: Track, floating: bool) {
        let part = if floating { "floating.close" } else { "panes.close" };
        if let (Some(step), Some(start)) = (self.motion.of(part), self.now) {
            self.ghosts.push(Ghost { at: t.now, skin: t.skin, start, step, floating });
        }
    }

    /// Where a pane is on its way to `to`.
    pub(crate) fn spot(&mut self, id: &str, to: Rect, skin: Skin) -> Spot {
        let now = self.now.unwrap_or_else(Instant::now);
        let fresh = self.known.insert(id.to_owned());
        let step = |m: &Motion, part: &str| m.of(part).map(|s| (now, s));
        let t = match self.tracks.remove(id) {
            Some(t) if t.to == to => Track { skin, ..t },
            Some(t) => Track { from: t.now, to, run: step(&self.motion, "panes.move"), opening: false, skin, ..t },
            None => Track {
                from: to,
                to,
                run: if fresh { step(&self.motion, "panes.open") } else { None },
                opening: true,
                now: to,
                skin,
                border: None,
                fading: None,
            },
        };
        self.put(id, t)
    }

    /// The same for a floating pane, which goes nowhere but in and out.
    pub(crate) fn floating_spot(&mut self, id: &str, to: Rect, skin: Skin) -> Spot {
        let id = format!("{FLOAT}{id}");
        self.no_floating_but(Some(&id));
        let t = match self.tracks.remove(&id) {
            Some(t) => Track { from: to, to, skin, ..t },
            None => {
                // With the tab that it is in, it comes as a part of it.
                let run = self.entrance.is_none().then(|| self.motion.of("floating.open")).flatten();
                let run = run.zip(self.now).map(|(s, n)| (n, s));
                Track { from: to, to, run, opening: true, now: to, skin, border: None, fading: None }
            }
        };
        self.put(&id, t)
    }

    /// The floating pane that was on screen goes, unless it is still the same.
    pub(crate) fn no_floating_but(&mut self, id: Option<&str>) {
        let gone = self.tracks.keys().find(|k| k.starts_with(FLOAT) && Some(k.as_str()) != id).cloned();
        if let Some(t) = gone.and_then(|k| self.tracks.remove(&k)) {
            self.leave(t, true);
        }
    }

    fn put(&mut self, id: &str, mut t: Track) -> Spot {
        let share = t.run.and_then(|(start, step)| Some((step.at(self.after(start))?, step.style)));
        let mut spot = match share {
            None => {
                t.run = None;
                Spot { rect: t.to, opacity: 1., moving: false }
            }
            Some((p, style)) if t.opening => partly(t.to, p, style, self.scale),
            Some((p, _)) => Spot { rect: mix(t.from, t.to, p), opacity: 1., moving: true },
        };
        self.busy |= spot.moving;
        t.now = spot.rect;
        self.tracks.insert(id.to_owned(), t);
        if let Some(((x, y), start, step)) = self.entrance {
            match step.at(self.after(start)) {
                Some(p) => {
                    let away = |side: f32| (side * SLIDE * self.scale * (1. - p)).round() as i32;
                    (spot.rect.x, spot.rect.y) = (spot.rect.x + away(x), spot.rect.y + away(y));
                    spot.opacity *= p.clamp(0., 1.);
                    self.busy = true;
                }
                None => self.entrance = None,
            }
        }
        spot
    }

    /// The border before, while another one comes, and how much of that one is there.
    pub(crate) fn border(&mut self, id: &str, border: Option<&(Paint, f32)>) -> (Border, f32) {
        let now = self.now;
        let step = self.motion.of("border");
        let Some(t) = self.tracks.get_mut(id) else { return (None, 1.) };
        if t.border.as_ref() != border {
            let before = std::mem::replace(&mut t.border, border.cloned());
            // The first one is just there.
            t.fading = step.zip(now).filter(|_| !t.opening || t.run.is_none()).map(|(s, n)| (before, n, s));
        }
        let Some((before, start, step)) = t.fading.clone() else { return (None, 1.) };
        match step.at(self.after(start)) {
            Some(p) => {
                self.busy = true;
                (before, p.clamp(0., 1.))
            }
            None => {
                if let Some(t) = self.tracks.get_mut(id) {
                    t.fading = None;
                }
                (None, 1.)
            }
        }
    }

    /// Panes that are gone, while they leave.
    pub(crate) fn ghosts(&mut self, floating: bool, colors: &Colors) -> Vec<AnyElement> {
        let (now, scale) = (self.now, self.scale);
        let share = |g: &Ghost| g.step.at(now?.saturating_duration_since(g.start).as_secs_f32());
        self.ghosts.retain(|g| share(g).is_some());
        self.busy |= !self.ghosts.is_empty();
        let logical = |v: i32| px(v as f32 / scale);
        let those = self.ghosts.iter().filter(|g| g.floating == floating);
        let draw = |g: &Ghost| {
            // A spring doesn't swing something out of being gone.
            let p = 1. - share(g).unwrap_or(1.).clamp(0., 1.);
            let Spot { rect, opacity, .. } = partly(g.at, p, g.step.style, scale);
            let inside = g.skin.inside;
            div()
                .absolute()
                .left(logical(rect.x))
                .top(logical(rect.y))
                .w(logical(rect.width))
                .h(logical(rect.height))
                .overflow_hidden()
                .rounded(px(g.skin.radius))
                .opacity(opacity)
                .bg(g.skin.under)
                .border_1()
                .border_color(colors.border)
                .child(
                    div()
                        .absolute()
                        .left(inside.origin.x)
                        .top(inside.origin.y)
                        .w(inside.size.width)
                        .h(inside.size.height)
                        .child(g.skin.view.clone()),
                )
                .into_any_element()
        };
        those.map(draw).collect()
    }

    /// How far down the palette still is, and how much of it is there.
    pub(crate) fn palette(&mut self, open: bool) -> (Pixels, f32) {
        if !open {
            self.palette = None;
            return (px(0.), 1.);
        }
        let start = *self.palette.get_or_insert_with(|| self.now.unwrap_or_else(Instant::now));
        let Some(step) = self.motion.of("palette") else { return (px(0.), 1.) };
        let Some(p) = step.at(self.after(start)) else { return (px(0.), 1.) };
        self.busy = true;
        let down = if step.style == Style::Fade { 0. } else { -SLIDE / 3. * (1. - p) };
        (px(down), p.clamp(0., 1.))
    }

    /// Whether another frame has to follow.
    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }

    /// Prints how evenly something moved, once it is there.
    pub(crate) fn count(&mut self) {
        if self.busy {
            return self.frames.push(Instant::now());
        }
        let frames = std::mem::take(&mut self.frames);
        let mut gaps: Vec<_> = frames.windows(2).map(|w| w[1] - w[0]).collect();
        gaps.sort();
        if let (Some(longest), Some(middle)) = (gaps.last(), gaps.get(gaps.len() / 2)) {
            eprintln!("moved in {} frames, {middle:.1?} apart, at most {longest:.1?}", frames.len());
        }
    }
}

/// Starts the names of the tracks of floating panes. Those of others are IDs.
const FLOAT: &str = "floating ";

impl WindowView {
    /// Which panes are there, for `Moves::begin`.
    pub(crate) fn scene(&self) -> Option<(Scene, HashSet<String>)> {
        let w = self.workspace.as_ref()?;
        let tab = w.tab();
        let index = w.session.tabs.iter().position(|t| t.id == tab.id)?;
        let tiled = tab.panes.iter().filter(|p| !tab.floats.contains(&p.id)).map(|p| p.id.clone());
        let floating = tab.floats.iter().map(|id| format!("{FLOAT}{id}"));
        let scene = Scene { session: w.session.id.clone(), tab: tab.id.clone(), index };
        Some((scene, tiled.chain(floating).collect()))
    }
}

/// Follows "Reduce motion" of the system.
#[cfg(target_os = "macos")]
pub(crate) fn follow_system(cx: &mut App) {
    use objc2::{class, msg_send, runtime::AnyObject};
    // SAFETY: both are plain getters of AppKit, called on the main thread. The shared workspace
    // lives as long as the app.
    let less = unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        !workspace.is_null() && msg_send![workspace, accessibilityDisplayShouldReduceMotion]
    };
    cx.set_reduce_motion(less);
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn follow_system(_: &mut App) {}

#[cfg(test)]
mod tests {
    use super::{Rect, mix, scaled};

    #[test]
    fn rectangles_meet_in_the_middle() {
        let (a, b) = (Rect { x: 0, y: 0, width: 100, height: 50 }, Rect { x: 100, y: 0, width: 200, height: 50 });
        assert_eq!(mix(a, b, 0.5), Rect { x: 50, y: 0, width: 150, height: 50 });
        assert_eq!((mix(a, b, 0.), mix(a, b, 1.)), (a, b));
        // A spring may go too far, but not below nothing.
        assert_eq!(mix(b, Rect { width: 0, ..b }, 1.2).width, 0);
        assert_eq!(scaled(a, 0.5), Rect { x: 25, y: 12, width: 50, height: 25 });
    }
}
