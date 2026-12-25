//! What the mouse does: reports to programs, selection and links.
//!
//! Positions are in device pixels from the top left corner of the grid, and may
//! lie outside of it while a button is held.
use crate::{Modifiers, Result, Term};
use libghostty_vt::{
    Terminal, fmt,
    grid_ref::GridRef,
    mode::Mode,
    mouse, paste,
    point::{Coordinate, Point},
    selection::gesture::{self, Autoscroll, AutoscrollTickEvent, DragEvent, Gesture, PressEvent, ReleaseEvent},
};
use std::time::Duration;

/// Clicks further apart than this don't make a double click.
const REPEAT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Move,
}

/// Something the mouse did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mouse {
    pub action: MouseAction,
    /// The button pressed or released, or held during a move.
    pub button: Option<MouseButton>,
    pub mods: Modifiers,
    pub x: f64,
    pub y: f64,
}

/// A step of selecting with the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Select {
    /// `time` is from any fixed moment. It tells double and triple clicks.
    Press {
        time: Duration,
    },
    Drag {
        rectangle: bool,
    },
    /// The mouse is held past the edge: scroll and select on.
    Tick {
        rectangle: bool,
    },
    Release,
}

pub(crate) struct Pointer {
    pub(crate) gesture: Gesture<'static>,
    press: PressEvent<'static>,
    drag: DragEvent<'static>,
    tick: AutoscrollTickEvent<'static>,
    release: ReleaseEvent<'static>,
    encoder: mouse::Encoder<'static>,
    event: mouse::Event<'static>,
}

impl Pointer {
    pub(crate) fn new() -> Result<Self> {
        let mut encoder = mouse::Encoder::new()?;
        encoder.set_track_last_cell(true);
        Ok(Pointer {
            gesture: Gesture::new()?,
            press: PressEvent::new()?,
            drag: DragEvent::new()?,
            tick: AutoscrollTickEvent::new()?,
            release: ReleaseEvent::new()?,
            encoder,
            event: mouse::Event::new()?,
        })
    }
}

/// The visible cell nearest to a position.
fn cell_at(t: &Terminal<'_>, cell: (u16, u16), x: f64, y: f64) -> Result<Coordinate> {
    let nearest = |v: f64, cell: u16, count: u16| {
        (v / f64::from(cell.max(1))).floor().clamp(0., f64::from(count.max(1) - 1)) as u16
    };
    Ok(Coordinate { x: nearest(x, cell.0, t.cols()?), y: u32::from(nearest(y, cell.1, t.rows()?)) })
}

impl Term {
    /// Whether the program wants to hear about the mouse.
    pub fn is_mouse_tracking(&self) -> Result<bool> {
        Ok(self.inner.is_mouse_tracking()?)
    }

    fn at(&self, x: f64, y: f64) -> Result<GridRef<'_>> {
        let at = cell_at(&self.inner, (self.cell_width, self.cell_height), x, y)?;
        Ok(self.inner.grid_ref(Point::Viewport(at))?)
    }

    /// The bytes that report the mouse in the terminal's current mode. Empty when
    /// the program didn't ask for this kind of event.
    pub fn encode_mouse(&mut self, m: &Mouse) -> Result<Vec<u8>> {
        let action = match m.action {
            MouseAction::Press => mouse::Action::Press,
            MouseAction::Release => mouse::Action::Release,
            MouseAction::Move => mouse::Action::Motion,
        };
        let button = m.button.map(|b| match b {
            MouseButton::Left => mouse::Button::Left,
            MouseButton::Middle => mouse::Button::Middle,
            MouseButton::Right => mouse::Button::Right,
        });
        self.report(action, button, m.mods, m.x, m.y)
    }

    fn report(
        &mut self,
        action: mouse::Action,
        button: Option<mouse::Button>,
        mods: Modifiers,
        x: f64,
        y: f64,
    ) -> Result<Vec<u8>> {
        let (cell_width, cell_height) = (u32::from(self.cell_width.max(1)), u32::from(self.cell_height.max(1)));
        let size = mouse::EncoderSize {
            screen_width: cell_width * u32::from(self.inner.cols()?),
            screen_height: cell_height * u32::from(self.inner.rows()?),
            cell_width,
            cell_height,
            ..mouse::EncoderSize::default()
        };
        let p = &mut self.pointer;
        p.encoder.set_options_from_terminal(&self.inner).set_size(size)?;
        p.encoder.set_any_button_pressed(button.is_some() && action != mouse::Action::Release);
        p.event.set_action(action).set_button(button).set_mods(mods.into());
        p.event.set_position(mouse::Position { x: x as f32, y: y as f32 });
        let mut out = vec![];
        p.encoder.encode_to_vec(&p.event, &mut out)?;
        Ok(out)
    }

    /// What turning the wheel sends to the program: a report if it tracks the mouse,
    /// or arrow keys on the alternate screen. None if the wheel is for the history.
    /// Positive `lines` go up.
    pub fn encode_wheel(&mut self, lines: i32, mods: Modifiers, x: f64, y: f64) -> Result<Option<Vec<u8>>> {
        let up = lines > 0;
        let once = if self.is_mouse_tracking()? && !mods.shift {
            let button = if up { mouse::Button::Four } else { mouse::Button::Five };
            self.report(mouse::Action::Press, Some(button), mods, x, y)?
        } else if self.is_alternate_screen()? && self.inner.mode(Mode::ALT_SCROLL)? {
            match (self.inner.mode(Mode::DECCKM)?, up) {
                (false, true) => b"\x1b[A".to_vec(),
                (false, false) => b"\x1b[B".to_vec(),
                (true, true) => b"\x1bOA".to_vec(),
                (true, false) => b"\x1bOB".to_vec(),
            }
        } else {
            return Ok(None);
        };
        Ok(Some(once.repeat(lines.unsigned_abs() as usize)))
    }

    /// Selects with the mouse. Returns true while the mouse is held past the edge,
    /// which asks for a [`Select::Tick`] every now and then.
    pub fn select(&mut self, step: Select, x: f64, y: f64) -> Result<bool> {
        if matches!(step, Select::Tick { .. })
            && self.pointer.gesture.query(&self.inner).autoscroll()? == Autoscroll::None
        {
            return Ok(false);
        }
        let cell = (self.cell_width.max(1), self.cell_height.max(1));
        let t = &self.inner;
        let geometry = gesture::Geometry {
            columns: u32::from(t.cols()?),
            cell_width: u32::from(cell.0),
            padding_left: 0,
            screen_height: u32::from(cell.1) * u32::from(t.rows()?),
        };
        let at = cell_at(t, cell, x, y)?;
        let p = &mut self.pointer;
        let selection = match step {
            Select::Press { time } => {
                p.press.set_position(x, y)?;
                p.press.set_time(time)?.set_repeat_interval(REPEAT)?.set_repeat_distance(f64::from(cell.0))?;
                p.press.apply(&mut p.gesture, t, t.grid_ref(Point::Viewport(at))?)?
            }
            Select::Drag { rectangle } => {
                p.drag.set_position(x, y)?.set_rectangle(rectangle)?;
                p.drag.apply(&mut p.gesture, t, t.grid_ref(Point::Viewport(at))?, geometry)?
            }
            Select::Tick { rectangle } => {
                p.tick.set_position(x, y)?.set_rectangle(rectangle)?;
                p.tick.apply(&mut p.gesture, t, at, geometry)?
            }
            Select::Release => {
                p.release.apply(&mut p.gesture, t, Some(t.grid_ref(Point::Viewport(at))?))?;
                return Ok(false);
            }
        };
        t.set_selection(selection)?;
        Ok(p.gesture.query(t).autoscroll()? != Autoscroll::None)
    }

    pub fn clear_selection(&mut self) -> Result<()> {
        self.pointer.gesture.reset(&self.inner);
        self.inner.set_selection(None)?;
        Ok(())
    }

    /// The selected text, with wrapped lines joined and trailing blanks dropped.
    pub fn selected_text(&self) -> Result<Option<String>> {
        let Some(selection) = self.inner.selection()? else { return Ok(None) };
        let mut f = fmt::Formatter::new(&self.inner)?;
        f.set_format(fmt::Format::Plain)?;
        f.set_trim(true)?;
        f.set_unwrap(true)?;
        f.set_selection(Some(selection))?;
        let text = String::from_utf8_lossy(&f.format_alloc(None)?).into_owned();
        Ok(Some(text).filter(|t| !t.is_empty()))
    }

    /// The address of the link at a position, if the program marked one there with OSC 8.
    pub fn link_at(&self, x: f64, y: f64) -> Result<Option<String>> {
        let cell = self.at(x, y)?;
        let mut buf = vec![0; 2048];
        let len = match cell.hyperlink_uri(&mut buf) {
            Err(libghostty_vt::error::Error::OutOfSpace { required }) => {
                buf.resize(required, 0);
                cell.hyperlink_uri(&mut buf)?
            }
            other => other?,
        };
        if let Some(url) = String::from_utf8(buf[..len].to_vec()).ok().filter(|u| !u.is_empty()) {
            return Ok(Some(url));
        }
        self.written_link(cell_at(&self.inner, (self.cell_width, self.cell_height), x, y)?)
    }

    /// What tells the program that the window gained or lost focus. Empty if it didn't ask.
    pub fn encode_focus(&self, focused: bool) -> Result<Vec<u8>> {
        if !self.inner.mode(Mode::FOCUS_EVENT)? {
            return Ok(vec![]);
        }
        Ok(if focused { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() })
    }

    /// Whether pasting `text` could run commands: it has several lines, or ends one,
    /// and the program can't tell a paste from typing.
    pub fn is_risky_paste(&self, text: &str) -> Result<bool> {
        Ok(!self.inner.mode(Mode::BRACKETED_PASTE)? && !paste::is_safe(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Scroll};

    /// Cells are 10 by 20.
    fn term(cols: u16, rows: u16, text: &str) -> Term {
        let mut t = Term::new(cols, rows).unwrap();
        t.set_cell_size(10, 20);
        t.feed(text.as_bytes()).unwrap();
        t
    }

    fn mouse(action: MouseAction, button: Option<MouseButton>, x: f64, y: f64) -> Mouse {
        Mouse { action, button, mods: Modifiers::default(), x, y }
    }

    fn click(t: &mut Term, ms: u64, x: f64, y: f64) {
        t.select(Select::Press { time: Duration::from_millis(ms) }, x, y).unwrap();
        t.select(Select::Release, x, y).unwrap();
    }

    fn selected(t: &Term) -> String {
        t.selected_text().unwrap().unwrap_or_default()
    }

    #[test]
    fn reports_follow_the_mode() {
        use MouseAction::*;
        let left = Some(MouseButton::Left);
        let mut t = term(20, 5, "");
        assert!(!t.is_mouse_tracking().unwrap());
        assert_eq!(t.encode_mouse(&mouse(Press, left, 25., 25.)).unwrap(), b"");
        t.feed(b"\x1b[?1000;1006h").unwrap();
        assert!(t.is_mouse_tracking().unwrap());
        assert_eq!(t.encode_mouse(&mouse(Press, left, 25., 25.)).unwrap(), b"\x1b[<0;3;2M");
        assert_eq!(t.encode_mouse(&mouse(Move, left, 45., 25.)).unwrap(), b"");
        assert_eq!(t.encode_mouse(&mouse(Release, left, 45., 25.)).unwrap(), b"\x1b[<0;5;2m");
        t.feed(b"\x1b[?1002h").unwrap();
        assert_eq!(t.encode_mouse(&mouse(Move, left, 55., 25.)).unwrap(), b"\x1b[<32;6;2M");
        assert_eq!(t.encode_mouse(&mouse(Move, left, 56., 25.)).unwrap(), b"", "the same cell");
        assert_eq!(t.encode_mouse(&mouse(Move, None, 75., 25.)).unwrap(), b"", "no button");
        t.feed(b"\x1b[?1003h").unwrap();
        assert_eq!(t.encode_mouse(&mouse(Move, None, 85., 25.)).unwrap(), b"\x1b[<35;9;2M");
    }

    #[test]
    fn the_wheel_scrolls_reports_or_presses_arrows() {
        let mods = Modifiers::default();
        let mut t = term(20, 5, "");
        assert_eq!(t.encode_wheel(1, mods, 5., 5.).unwrap(), None);
        t.feed(b"\x1b[?1049h").unwrap();
        assert_eq!(t.encode_wheel(2, mods, 5., 5.).unwrap().unwrap(), b"\x1b[A\x1b[A");
        t.feed(b"\x1b[?1h").unwrap();
        assert_eq!(t.encode_wheel(-1, mods, 5., 5.).unwrap().unwrap(), b"\x1bOB");
        t.feed(b"\x1b[?1000;1006h").unwrap();
        assert_eq!(t.encode_wheel(-2, mods, 5., 5.).unwrap().unwrap(), b"\x1b[<65;1;1M\x1b[<65;1;1M");
    }

    #[test]
    fn dragging_selects_and_shows_in_the_frame() {
        let mut t = term(12, 4, "hello world\r\nпривет 漢字 x");
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        t.select(Select::Press { time: Duration::ZERO }, 1., 5.).unwrap();
        assert_eq!(t.selected_text().unwrap(), None);
        t.select(Select::Drag { rectangle: false }, 49., 5.).unwrap();
        assert_eq!(selected(&t), "hello");
        assert!(t.frame(&mut f).unwrap());
        assert_eq!(f.rows[0].selection, Some((0, 4)));
        assert_eq!(f.rows[1].selection, None);
        t.select(Select::Drag { rectangle: false }, 109., 25.).unwrap();
        assert_eq!(selected(&t), "hello world\nпривет 漢字");
        t.select(Select::Drag { rectangle: true }, 29., 25.).unwrap();
        assert_eq!(selected(&t), "hel\nпри");
        t.select(Select::Release, 29., 25.).unwrap();
        assert!(t.frame(&mut f).unwrap());
        t.clear_selection().unwrap();
        assert!(t.frame(&mut f).unwrap());
        assert_eq!(f.rows[0].selection, None);
        assert_eq!(t.selected_text().unwrap(), None);
    }

    #[test]
    fn clicks_take_words_and_lines() {
        let mut t = term(40, 4, "one two-three four\r\nnext");
        click(&mut t, 0, 55., 5.);
        assert_eq!(selected(&t), "");
        click(&mut t, 100, 55., 5.);
        assert_eq!(selected(&t), "two-three");
        click(&mut t, 200, 55., 5.);
        assert_eq!(selected(&t), "one two-three four");
        click(&mut t, 5000, 55., 5.);
        assert_eq!(selected(&t), "", "a late click starts over");
    }

    #[test]
    fn wrapped_lines_are_joined_and_the_selection_follows_its_text() {
        let mut t = term(5, 3, "abcdefgh  \r\nend");
        t.select(Select::Press { time: Duration::ZERO }, 1., 5.).unwrap();
        t.select(Select::Drag { rectangle: false }, 49., 45.).unwrap();
        assert_eq!(selected(&t), "abcdefgh\nend");
        t.select(Select::Release, 49., 45.).unwrap();
        t.feed(b"\r\n1\r\n2\r\n3\r\n4").unwrap();
        assert_eq!(selected(&t), "abcdefgh\nend");
    }

    #[test]
    fn holding_the_mouse_past_the_edge_scrolls() {
        let mut t = term(5, 2, "1\r\n2\r\n3\r\n4\r\n5");
        t.select(Select::Press { time: Duration::ZERO }, 9., 25.).unwrap();
        assert!(!t.select(Select::Drag { rectangle: false }, 1., 15.).unwrap());
        assert!(t.select(Select::Drag { rectangle: false }, 1., -30.).unwrap());
        for _ in 0..2 {
            assert!(t.select(Select::Tick { rectangle: false }, 1., -30.).unwrap());
        }
        assert_eq!(t.view_text().unwrap(), ["2", "3"]);
        assert!(selected(&t).starts_with("2\n3\n4"), "{:?}", selected(&t));
        t.select(Select::Release, 1., -30.).unwrap();
        assert!(!t.select(Select::Tick { rectangle: false }, 1., -30.).unwrap());
        t.scroll(Scroll::Bottom).unwrap();
    }

    #[test]
    fn links_focus_and_paste() {
        let mut t = term(20, 2, "\x1b]8;;https://example.com/a\x1b\\link\x1b]8;;\x1b\\ no");
        assert_eq!(t.link_at(35., 5.).unwrap().as_deref(), Some("https://example.com/a"));
        assert_eq!(t.link_at(55., 5.).unwrap(), None);
        assert_eq!(t.link_at(-9., 999.).unwrap(), None);
        assert_eq!(t.encode_focus(true).unwrap(), b"");
        t.feed(b"\x1b[?1004h").unwrap();
        assert_eq!(t.encode_focus(true).unwrap(), b"\x1b[I");
        assert_eq!(t.encode_focus(false).unwrap(), b"\x1b[O");
        assert!(!t.is_risky_paste("one line").unwrap());
        assert!(t.is_risky_paste("rm x\n").unwrap());
        t.feed(b"\x1b[?2004h").unwrap();
        assert!(!t.is_risky_paste("a\nb").unwrap());
    }

    #[test]
    fn a_copy_hears_the_bell_and_clipboard_writes_but_a_snapshot_repeats_neither() {
        let mut t = term(20, 2, "");
        t.feed(b"\x07\x1b]52;c;b2xk\x07").unwrap();
        let mut copy = Term::restore(&t.snapshot().unwrap()).unwrap();
        assert_eq!((copy.take_clipboard(), copy.take_bell()), (None, false));
        assert_eq!(copy.feed(b"\x07\x1b]52;c;0L/RgNC40LLQtdGC\x07\x1b]52;c;?\x07").unwrap(), b"");
        assert_eq!((copy.take_clipboard().as_deref(), copy.take_bell()), (Some("привет"), true));
        assert_eq!((copy.take_clipboard(), copy.take_bell()), (None, false));
    }
}
