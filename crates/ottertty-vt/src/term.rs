use crate::{Appearance, CursorShape, KeyPress, Result, Rgb, find::Find, frame::Render, pictures, pointer::Pointer};
use libghostty_vt::{
    Terminal,
    color::{Palette, PaletteIndex, Rgb as Color},
    effect, fmt,
    grid_ref::TrackedGridRef,
    key,
    mode::Mode,
    paste,
    point::{Coordinate, Point, Space},
    render,
    report::{ColorScheme, SizeReportSize},
    screen::{CellWide, Screen},
    snapshot::Decoder,
    terminal::{CursorStyle, ScrollViewport},
};
use ottertty_core::{
    resume::MAX_BYTES,
    status::{Need, Record, Report, State},
};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFormat {
    Text,
    Vt,
    Html,
}

/// Where the view goes. [`Scroll::Lines`] with a negative count moves up into history, and
/// [`Scroll::Prompt`] jumps between the shell's prompts, a negative count to older ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    Top,
    Bottom,
    Lines(isize),
    /// The previous (`-`) or next (`+`) prompt, as the shell marks them.
    Prompt(isize),
}

/// The rows there are, those above the view, and those in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub total: u64,
    pub above: u64,
    pub shown: u64,
}

impl Place {
    /// Whether the view shows the newest rows.
    pub fn is_at_end(&self) -> bool {
        self.above + self.shown >= self.total
    }
}

/// The cell size in pixels assumed until the window reports its own.
const DEFAULT_CELL_WIDTH: u16 = 8;
const DEFAULT_CELL_HEIGHT: u16 = 16;

/// At most this many bytes of pictures per screen. The server and every window
/// keep them, so the limit bounds what one program can make them hold.
const PICTURES: u64 = 64 << 20;

/// Collects what programs ask the terminal. Only the server registers it: copies stay silent.
/// The size and color scheme answers live here too, because those queries reach the handler,
/// not the [`Term`].
struct Replies {
    out: Vec<u8>,
    /// Cell size in pixels for the size reports.
    cell_width: u32,
    cell_height: u32,
    /// None until an appearance is set, so `CSI ? 996 n` goes unanswered until then.
    color_scheme: Option<ColorScheme>,
    /// What programs said about themselves since the last [`Term::take_statuses`].
    statuses: Vec<StatusEvent>,
}

/// Something in the output that is about the status of the pane's programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusEvent {
    Report(Report),
    /// The shell shows its prompt.
    Prompt,
    /// The shell starts a command: what it says about it, which can be any bytes.
    CommandStart(Vec<u8>),
    /// The command has ended, with its exit code and what else the shell said.
    CommandEnd(Option<i32>, Vec<u8>),
    /// An OSC 7577 report, without its number and unchecked: how to start a program again.
    Resume(Vec<u8>),
}

impl effect::OnProgramStatus for Replies {
    fn on_program_status<'t>(&mut self, _: &'t Terminal<'_>, r: effect::ProgramStatus<'t>) {
        use effect::{ProgramStatusKind as K, ProgramStatusState as S};
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        // A state from a newer libghostty than these bindings.
        let Ok(state) = r.state() else { return };
        let state = match state {
            S::Clear => return self.statuses.push(StatusEvent::Report(Report::Clear(text(r.id())))),
            S::Idle => State::Idle,
            S::Working => State::Working,
            S::Done => State::Done,
            S::Error => State::Error,
            S::Blocked => State::Blocked,
            _ => return,
        };
        let need = match r.kind() {
            Ok(K::Permission) => Some(Need::Permission),
            Ok(K::Question) => Some(Need::Question),
            Ok(K::Auth) => Some(Need::Auth),
            _ => None,
        };
        let (id, app, title, message) = (text(r.id()), text(r.app()), text(r.title()), text(r.message()));
        let record = Record { id, state, need, progress: r.progress(), app, title, message };
        self.statuses.push(StatusEvent::Report(Report::Set(record)));
    }
}

impl effect::OnSemanticPrompt for Replies {
    fn on_semantic_prompt<'t>(&mut self, _: &'t Terminal<'_>, p: effect::SemanticPrompt<'t>) {
        use effect::SemanticPromptKind as K;
        self.statuses.push(match p.kind() {
            Ok(K::PromptStart) => StatusEvent::Prompt,
            Ok(K::OutputStart) if !p.command().is_empty() => StatusEvent::CommandStart(p.command().to_vec()),
            Ok(K::CommandEnd) if !p.error().is_empty() => StatusEvent::CommandEnd(p.exit_code(), p.error().to_vec()),
            _ => return,
        });
    }
}

impl effect::OnUnknownSequence for Replies {
    fn on_unknown_sequence<'t>(&mut self, _: &'t Terminal<'_>, s: effect::UnknownSequence<'t>) {
        if let effect::UnknownSequence::Osc { content, truncated: false, .. } = s
            && let Some(body) = content.strip_prefix(b"7577;")
        {
            self.statuses.push(StatusEvent::Resume(body.to_vec()));
        }
    }
}

impl Default for Replies {
    fn default() -> Self {
        Replies {
            out: vec![],
            cell_width: u32::from(DEFAULT_CELL_WIDTH),
            cell_height: u32::from(DEFAULT_CELL_HEIGHT),
            color_scheme: None,
            statuses: vec![],
        }
    }
}

impl effect::OnPtyWrite for Replies {
    fn on_pty_write(&mut self, _: &Terminal<'_>, data: &[u8]) {
        self.out.extend_from_slice(data);
    }
}

impl effect::OnSize for Replies {
    fn on_size(&mut self, terminal: &Terminal<'_>) -> Option<SizeReportSize> {
        Some(SizeReportSize {
            rows: terminal.rows().ok()?,
            columns: terminal.cols().ok()?,
            cell_width: self.cell_width,
            cell_height: self.cell_height,
        })
    }
}

impl effect::OnColorScheme for Replies {
    fn on_color_scheme(&mut self, _: &Terminal<'_>) -> Option<ColorScheme> {
        self.color_scheme
    }
}

/// What a program asks of the window. Only a copy collects it.
#[derive(Default)]
struct Signals {
    clipboard: Option<String>,
    bell: bool,
}

impl effect::OnBell for Signals {
    fn on_bell(&mut self, _: &Terminal<'_>) {
        self.bell = true;
    }
}

impl effect::OnClipboardWrite for Signals {
    fn on_clipboard_write<'t>(&mut self, _: &'t Terminal<'_>, write: effect::ClipboardWrite<'t>) -> effect::Replied {
        let text = write.contents().find(|c| c.mime.starts_with(b"text/plain"));
        if let Some(text) = text.and_then(|c| std::str::from_utf8(c.data).ok()) {
            self.clipboard = Some(text.to_owned());
        }
        write.reply(Ok(())).finish()
    }
}

/// A terminal: the server's reference, or a client's copy. It must stay on one thread.
/// Fewer than fit in a full history, however wide they are.
const FEW_ROWS: usize = 8000;

/// See [`Term::mark`]. None is a line that is gone.
pub struct LineMark(Option<TrackedGridRef<'static>>);

pub struct Term {
    /// Dropped before the terminal it points into.
    pub(crate) pointer: Pointer,
    /// Reached from `find.rs`.
    pub(crate) find: Option<Find>,
    /// Reached from [`Term::frame`] in `frame.rs`.
    pub(crate) inner: Terminal<'static>,
    encoder: key::Encoder<'static>,
    reference: bool,
    /// Kept between frames, so that [`Term::frame`] only rebuilds dirty rows.
    pub(crate) render: Render,
    /// The window's last appearance.
    appearance: Option<Appearance>,
    /// The window's cell size in pixels, for the next resize and the reports.
    pub(crate) cell_width: u16,
    pub(crate) cell_height: u16,
}

impl Term {
    /// The reference terminal. It answers queries from programs.
    pub fn new(cols: u16, rows: u16) -> Result<Self> {
        // The PNG decoder is a process-global setting, so it goes in before
        // any terminal is used.
        pictures::install_png_decoder()?;
        Self::reference(Terminal::new(cols, rows)?)
    }

    /// The reference terminal of a server that handed over its panes, from its snapshot. It goes
    /// on in the middle of whatever a program was writing. `cell` is what [`Term::cell_size`] said.
    pub fn take_over(snapshot: &[u8], cell: (u16, u16), appearance: Option<&Appearance>) -> Result<Self> {
        pictures::install_png_decoder()?;
        let mut decoder = Decoder::new_buf(snapshot)?;
        decoder.set_kitty_image_storage_limit(Some(PICTURES))?;
        let mut term = Self::reference(decoder.decode()?)?;
        term.set_cell_size(cell.0, cell.1);
        if let Some(a) = appearance {
            // The program knows it already.
            term.set_appearance(a)?;
        }
        Ok(term)
    }

    /// The same from [`Term::to_text`].
    pub fn from_text(
        text: &[u8],
        (cols, rows): (u16, u16),
        cell: (u16, u16),
        appearance: Option<&Appearance>,
    ) -> Result<Self> {
        let mut term = Term::new(cols, rows)?;
        term.set_cell_size(cell.0, cell.1);
        // A cell size also belongs to the terminal itself.
        term.resize(cols, rows)?;
        if let Some(a) = appearance {
            term.set_appearance(a)?;
        }
        // Nobody asked just now.
        term.feed(text)?;
        term.take_statuses();
        Ok(term)
    }

    fn reference(mut t: Terminal<'static>) -> Result<Self> {
        t.set_scrollback_max_bytes(Some(crate::scrollback()))?;
        // Lets a snapshot be taken in the middle of an escape sequence.
        t.set_continuation_max_bytes(1 << 20)?;
        // Joined emoji families are one character, also after a full reset.
        t.set_default_mode(Mode::GRAPHEME_CLUSTER, true)?;
        // Pictures up to this much per screen. Loading them from a file, a
        // temporary file or shared memory stays off, so programs can only send
        // them through the terminal.
        t.set_kitty_image_storage_limit(Some(PICTURES))?;
        t.register_effects(Replies::default())?
            .with_on_pty_write()?
            .with_on_size()?
            .with_on_color_scheme()?
            .with_on_program_status()?
            .with_on_semantic_prompt()?
            .with_on_unknown_sequence()?;
        t.set_unknown_max_bytes(MAX_BYTES)?;
        Ok(Term {
            pointer: Pointer::new()?,
            find: None,
            inner: t,
            encoder: key::Encoder::new()?,
            reference: true,
            render: Render::new()?,
            appearance: None,
            cell_width: DEFAULT_CELL_WIDTH,
            cell_height: DEFAULT_CELL_HEIGHT,
        })
    }

    /// A copy made from [`Term::snapshot`]. It never answers programs.
    pub fn restore(snapshot: &[u8]) -> Result<Self> {
        pictures::install_png_decoder()?;
        let mut decoder = Decoder::new_buf(snapshot)?;
        // The limit of the terminal that wrote the snapshot is not part of it,
        // so the decoder applies this one; otherwise pictures that don't fit
        // the default limit are dropped while restoring.
        decoder.set_kitty_image_storage_limit(Some(PICTURES))?;
        let mut t = decoder.decode()?;
        t.register_effects(Signals::default())?.with_on_bell()?.with_on_clipboard_write()?;
        Ok(Term {
            pointer: Pointer::new()?,
            find: None,
            inner: t,
            encoder: key::Encoder::new()?,
            reference: false,
            render: Render::new()?,
            appearance: None,
            cell_width: DEFAULT_CELL_WIDTH,
            cell_height: DEFAULT_CELL_HEIGHT,
        })
    }

    /// Remembers the line of the cursor, to find out later whether the history still has it.
    pub fn mark(&self) -> Result<LineMark> {
        let (_, y) = self.cursor()?;
        Ok(LineMark(Some(self.inner.track_grid_ref(Point::Active(Coordinate { x: 0, y: y.into() }))?)))
    }

    /// Marks the first line there is, or one that is gone if older ones are.
    pub fn mark_first(&self, cut: bool) -> Result<LineMark> {
        let first = || self.inner.track_grid_ref(Point::Screen(Coordinate { x: 0, y: 0 }));
        Ok(LineMark(if cut { None } else { Some(first()?) }))
    }

    /// Whether the marked line is gone. Moves the mark to the first line if that is because a
    /// program erased the history and not because it was full. Call it after every feed, with
    /// the number of bytes that were fed.
    pub fn lost(&self, mark: &mut LineMark, fed: usize) -> Result<bool> {
        if mark.0.as_ref().is_some_and(TrackedGridRef::has_value) {
            return Ok(false);
        }
        // This screen has no history. It can't erase that of the other one either.
        if self.is_alternate_screen()? {
            return Ok(true);
        }
        let top = self.inner.grid_ref(Point::Active(Coordinate { x: 0, y: 0 }))?;
        let history = self.inner.point_from_grid_ref(top, Space::Screen)?.map_or(0, |p| p.y as usize);
        // All that is left after erasing came with these bytes. A full history has far more.
        let erased = history <= fed.min(FEW_ROWS);
        if erased {
            *mark = self.mark_first(false)?;
        }
        Ok(!erased)
    }

    /// Processes program output and returns the terminal's replies to it. A selection ends when
    /// the output changes its text.
    pub fn feed(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        let selected = self.selected()?;
        self.inner.vt_write(data);
        if let Some(before) = selected {
            self.end_rewritten(&before)?;
        }
        self.replies()
    }

    /// May also produce replies, if the program asked for size reports.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<Vec<u8>> {
        self.inner.resize(cols, rows, u32::from(self.cell_width), u32::from(self.cell_height))?;
        self.replies()
    }

    /// Resizes like [`resize`](Self::resize), but with an explicit cell size:
    /// a copy follows the cell the server has, or a picture would move its
    /// cursor differently than on the server. The window's own cell in
    /// `cell_width`/`cell_height` stays as it is; the mouse uses it.
    ///
    /// A new size ends the selection: the text moves, and programs draw theirs again.
    /// A match that was found stays selected.
    pub fn follow_size(&mut self, cols: u16, rows: u16, cell: Option<(u16, u16)>) -> Result<()> {
        let (width, height) = match cell {
            Some((w, h)) => (w.into(), h.into()),
            None => self.inner_cell()?,
        };
        if self.find.is_none() && self.size()? != (cols, rows) {
            self.clear_selection()?;
        }
        self.inner.resize(cols, rows, width, height)?;
        Ok(())
    }

    /// The cell that the terminal places pictures by.
    pub(crate) fn inner_cell(&self) -> Result<(u32, u32)> {
        let (cols, rows) = self.size()?;
        let cell = |all: u32, n: u16| (all / u32::from(n.max(1))).max(1);
        Ok((cell(self.inner.width_px()?, cols), cell(self.inner.height_px()?, rows)))
    }

    /// The cell size in pixels the terminal has, for the resize reports and
    /// for the copies that follow the server.
    pub fn cell_size(&self) -> (u16, u16) {
        (self.cell_width, self.cell_height)
    }

    /// What the program last put on the clipboard. Only a copy knows.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.inner.effect_handler_mut::<Signals>().ok()?.clipboard.take()
    }

    /// Whether the bell has rung since the last call. Only a copy knows.
    pub fn take_bell(&mut self) -> bool {
        self.inner.effect_handler_mut::<Signals>().is_ok_and(|s| std::mem::take(&mut s.bell))
    }

    /// Status reports and prompts since the last call, in order. Only the reference knows.
    pub fn take_statuses(&mut self) -> Vec<StatusEvent> {
        self.inner.effect_handler_mut::<Replies>().map(|r| std::mem::take(&mut r.statuses)).unwrap_or_default()
    }

    fn replies(&mut self) -> Result<Vec<u8>> {
        if !self.reference {
            return Ok(vec![]);
        }
        Ok(std::mem::take(&mut self.inner.effect_handler_mut::<Replies>()?.out))
    }

    /// The window's cell size in pixels. The size reports use it at once; the
    /// terminal itself learns it at the next resize.
    pub fn set_cell_size(&mut self, width: u16, height: u16) {
        self.cell_width = width;
        self.cell_height = height;
        // Only the reference registers a handler, and only it answers.
        if let Ok(replies) = self.inner.effect_handler_mut::<Replies>() {
            replies.cell_width = u32::from(width);
            replies.cell_height = u32::from(height);
        }
    }

    /// The window's colors become the terminal's defaults, so colors a program
    /// set itself with OSC 4, 10, 11 or 12 stay. Returns what to tell the
    /// program: a color scheme report when mode 2031 is on and `dark` really
    /// changed. A copy always returns nothing.
    pub fn set_appearance(&mut self, a: &Appearance) -> Result<Vec<u8>> {
        let mut palette = Palette::default();
        for (i, c) in a.palette.iter().enumerate() {
            palette.set(PaletteIndex(i as u8), color(*c));
        }
        self.inner.set_default_fg_color(color(a.foreground))?;
        self.inner.set_default_bg_color(color(a.background))?;
        self.inner.set_default_cursor_color(color(a.cursor))?;
        self.inner.set_default_color_palette(palette)?;
        let scheme = if a.dark { ColorScheme::Dark } else { ColorScheme::Light };
        let changed = self.appearance.as_ref().map(|a| a.dark) != Some(a.dark);
        self.appearance = Some(a.clone());
        if !self.reference {
            return Ok(vec![]);
        }
        let report = changed && self.inner.mode(Mode::COLOR_SCHEME_REPORT)?;
        self.inner.effect_handler_mut::<Replies>()?.color_scheme = Some(scheme);
        if !report {
            return Ok(vec![]);
        }
        // The report is ten bytes; this only fails if the format ever grows.
        let mut out = [0u8; 16];
        let len = scheme.encode(&mut out)?;
        Ok(out[..len].to_vec())
    }

    /// The cursor's look the settings ask for. None leaves it to libghostty's own
    /// default. A cursor a program chose itself with DECSCUSR stays until the
    /// program changes it again; libghostty keeps track of that.
    pub fn set_default_cursor(&mut self, shape: Option<CursorShape>, blink: Option<bool>) -> Result<()> {
        let style = shape.map(|s| match s {
            CursorShape::Block => CursorStyle::Block,
            CursorShape::HollowBlock => CursorStyle::BlockHollow,
            CursorShape::Bar => CursorStyle::Bar,
            CursorShape::Underline => CursorStyle::Underline,
        });
        self.inner.set_default_cursor_style(style)?.enable_default_cursor_blink(blink)?;
        Ok(())
    }

    /// Text gets at least this contrast to what is behind it, as WCAG counts it. 1 leaves the
    /// colors alone.
    pub fn set_contrast(&mut self, least: f32) {
        if self.render.contrast != least {
            self.render.contrast = least;
            self.render.stale.set(true);
        }
    }

    /// Where the view is in the history. This may be slow while the view is between the ends.
    pub fn place(&self) -> Result<Place> {
        let s = self.inner.scrollbar()?;
        Ok(Place { total: s.total, above: s.offset, shown: s.len })
    }

    pub fn snapshot(&mut self) -> Result<Vec<u8>> {
        let mut bytes = vec![];
        self.snapshot_to(&mut bytes)?;
        Ok(bytes)
    }

    /// Writes a snapshot while encoding it, in many small pieces.
    pub fn snapshot_to(&mut self, out: &mut impl std::io::Write) -> Result<()> {
        Ok(self.inner.encode_snapshot(out)?)
    }

    pub fn size(&self) -> Result<(u16, u16)> {
        Ok((self.inner.cols()?, self.inner.rows()?))
    }

    /// Columns and rows of the cursor, from 0.
    pub fn cursor(&self) -> Result<(u16, u16)> {
        Ok((self.inner.cursor_x()?, self.inner.cursor_y()?))
    }

    /// True when no escape sequence or UTF-8 character is half-typed, so a new
    /// sequence can be written without landing inside one.
    pub fn between_sequences(&self) -> Result<bool> {
        // An empty continuation means the parser and the UTF-8 decoder are at ground.
        // It can't be told for a sequence longer than the limit set in `new`, which is unfinished.
        Ok(self.inner.continuation_alloc(None).is_ok_and(|c| c.is_none_or(|b| b.is_empty())))
    }

    /// Whether the program is in the middle of a synchronized update (mode 2026).
    pub fn is_updating(&self) -> Result<bool> {
        Ok(self.inner.mode(Mode::SYNC_OUTPUT)?)
    }

    /// Whether the alternate screen is showing, as mode 1049 and friends switch to.
    pub fn is_alternate_screen(&self) -> Result<bool> {
        Ok(self.inner.active_screen()? == Screen::Alternate)
    }

    pub fn title(&self) -> String {
        self.inner.title().map(text).unwrap_or_default()
    }

    /// The directory the shell reported with OSC 7, as it was sent.
    pub fn pwd(&self) -> String {
        self.inner.pwd().map(text).unwrap_or_default()
    }

    /// Puts back what [`Term::main_history`] gave, before anything else is written, and a line that
    /// says so. A program's output then starts below it.
    pub fn begin_after(&mut self, history: &[u8], note: &str) -> Result<()> {
        self.inner.vt_write(history);
        self.inner.vt_write(b"\x18\x1b[0m\x1b]8;;\x1b\\");
        let line = if self.cursor()?.0 > 0 { "\r\n" } else { "" };
        self.inner.vt_write(format!("{line}\x1b[2m\u{2500}\u{2500} {note} \u{2500}\u{2500}\x1b[0m\r\n").as_bytes());
        // Nobody asked for these just now.
        self.replies()?;
        self.take_statuses();
        Ok(())
    }

    /// What a shell wrote, with colors and links, for a terminal of any size: history and main
    /// screen. Leaves the alternate screen for that, so it's meant for a copy.
    pub fn main_history(&mut self) -> Result<Vec<u8>> {
        if self.is_alternate_screen()? {
            // First ends a sequence the snapshot may have cut in the middle.
            self.inner.vt_write(b"\x18\x1b[?1049l");
        }
        self.capture(CaptureFormat::Vt, true)
    }

    /// History and screen.
    pub fn capture(&self, format: CaptureFormat, unwrap: bool) -> Result<Vec<u8>> {
        let mut f = fmt::Formatter::new(&self.inner)?;
        f.set_format(match format {
            CaptureFormat::Text => fmt::Format::Plain,
            CaptureFormat::Vt => fmt::Format::Vt,
            CaptureFormat::Html => fmt::Format::Html,
        })?;
        f.set_trim(true)?;
        f.set_unwrap(unwrap)?;
        Ok(f.format_alloc(None)?.to_vec())
    }

    /// Escape codes that make another terminal of this size like this one, for a libghostty that
    /// can't read our snapshots. Pictures are missing, and a sequence that is half received.
    pub fn to_text(&mut self) -> Result<Vec<u8>> {
        let mut out = vec![];
        if self.is_alternate_screen()? {
            // The other screen can only be reached by leaving this one.
            let mut copy = Term::restore(&self.snapshot()?)?;
            copy.inner.vt_write(b"\x18\x1b[?1049l");
            out = copy.this_screen()?;
        }
        // Switches to the alternate screen by itself.
        out.extend(self.this_screen()?);
        self.render.stale.set(true);
        let mut state = render::RenderState::new()?;
        let snap = state.update(&self.inner)?;
        let (cursor, colors) = (snap.cursor()?, snap.colors()?);
        // Only what programs have set themselves.
        let mut plain = Term::new(1, 1)?;
        if let Some(a) = &self.appearance {
            plain.set_appearance(a)?;
        }
        let mut state = render::RenderState::new()?;
        let plain = state.update(&plain.inner)?.colors()?;
        let mut set = |what: String, c: Color| {
            out.extend(format!("\x1b]{what};rgb:{:02x}/{:02x}/{:02x}\x1b\\", c.r, c.g, c.b).bytes());
        };
        for (i, (now, was)) in colors.palette.iter().zip(&plain.palette).enumerate() {
            if now != was {
                set(format!("4;{i}"), *now);
            }
        }
        if colors.foreground != plain.foreground {
            set("10".into(), colors.foreground);
        }
        if colors.background != plain.background {
            set("11".into(), colors.background);
        }
        if let Some(c) = colors.cursor.filter(|c| Some(*c) != plain.cursor) {
            set("12".into(), c);
        }
        // A block may well be the default, and then the window's settings decide.
        let shape = match cursor.visual_style {
            CursorStyle::Underline => 4,
            CursorStyle::Bar => 6,
            _ => 0,
        };
        if shape > 0 {
            out.extend(format!("\x1b[{} q", shape - u8::from(cursor.blinking)).bytes());
        }
        out.extend(format!("\x1b]2;{}\x1b\\\x1b]7;{}\x1b\\", self.title(), self.pwd()).bytes());
        Ok(out)
    }

    fn this_screen(&self) -> Result<Vec<u8>> {
        let mut f = fmt::Formatter::new(&self.inner)?;
        f.set_format(fmt::Format::Vt)?;
        // Blank rows at the end count, or the text would be too far down.
        f.set_trim(false)?;
        f.set_unwrap(true)?;
        // The directory comes with a stray NUL.
        // The palette would come whole, and later themes could not change it.
        f.set_extras(fmt::Extras::all() - fmt::Extras::PWD - fmt::Extras::PALETTE)?;
        Ok(f.format_alloc(None)?.to_vec())
    }

    /// The bytes a key press sends in the terminal's current mode.
    pub fn encode_key(&mut self, press: &KeyPress) -> Result<Vec<u8>> {
        // Ctrl+[ is Esc, but the encoder sends CSI 91;5u for it, which surprises
        // vim users. Only while no program asked for escape codes.
        if press.is_ctrl_bracket() && self.inner.kitty_keyboard_flags()?.is_empty() {
            return Ok(b"\x1b".to_vec());
        }
        // Shells read `\x1bb` and `\x1bf` as word jumps, but not the escape
        // codes the encoder sends for Alt+Left and Alt+Right. Only while no
        // program asked for escape codes.
        if let Some(byte) = press.alt_word_jump()
            && self.inner.kitty_keyboard_flags()?.is_empty()
        {
            return Ok(vec![b'\x1b', byte]);
        }
        let mut out = vec![];
        self.encoder.set_options_from_terminal(&self.inner);
        // "alt" is asked for by name here, so on macOS it isn't an Option key that types symbols.
        self.encoder.set_macos_option_as_alt(key::OptionAsAlt::True);
        self.encoder.encode_to_vec(&press.event()?, &mut out)?;
        Ok(out)
    }

    /// Whether programs asked for every key as an escape code, the kitty
    /// keyboard flag "report all keys as escape codes".
    pub fn keys_as_events(&self) -> Result<bool> {
        Ok(self.inner.kitty_keyboard_flags()?.contains(key::KittyKeyFlags::REPORT_ALL))
    }

    /// The bytes a paste of `text` sends in the terminal's current mode: bracketed if mode 2004
    /// is on, otherwise newlines become carriage returns.
    pub fn encode_paste(&self, text: &str) -> Result<Vec<u8>> {
        let mut data = text.as_bytes().to_vec();
        let bracketed = self.inner.mode(Mode::BRACKETED_PASTE)?;
        // Bracketed paste wraps the text in six bytes on each side. If this buffer is too small,
        // encode returns Error::OutOfSpace { required }, which passes through.
        let mut buf = vec![0u8; data.len() + 12];
        let len = paste::encode(&mut data, bracketed, &mut buf)?;
        Ok(buf[..len].to_vec())
    }

    /// Moves the view. New output doesn't move the view while the user reads history.
    pub fn scroll(&mut self, to: Scroll) -> Result<()> {
        let view = match to {
            Scroll::Top => ScrollViewport::Top,
            Scroll::Bottom => ScrollViewport::Bottom,
            Scroll::Lines(lines) => ScrollViewport::Delta(lines),
            Scroll::Prompt(prompts) => ScrollViewport::DeltaPrompt(prompts),
        };
        self.inner.scroll_viewport(view)?;
        Ok(())
    }

    /// What the view shows now: one string per visible row, without trailing blanks. A blank
    /// cell between text is one space. The spacer cell after a wide character adds nothing.
    pub fn view_text(&self) -> Result<Vec<String>> {
        self.render.stale.set(true);
        let mut state = render::RenderState::new()?;
        let snap = state.update(&self.inner)?;
        let (mut rows, mut cells) = (render::RowIterator::new()?, render::CellIterator::new()?);
        let mut rows = rows.update(&snap)?;
        let mut out = Vec::new();
        let mut text = String::new();
        let mut graphemes = String::new();
        while let Some(row) = rows.next() {
            text.clear();
            let mut cells = cells.update(row)?;
            while let Some(c) = cells.next() {
                match c.raw_cell()?.wide()? {
                    CellWide::SpacerTail | CellWide::SpacerHead => {}
                    _ => {
                        c.graphemes_utf8(&mut graphemes)?;
                        if graphemes.is_empty() {
                            text.push(' ');
                        } else {
                            text.push_str(&graphemes);
                        }
                    }
                }
            }
            out.push(text.trim_end().to_owned());
        }
        Ok(out)
    }

    /// Everything a user can see, as text: recent history, styles, cursor, modes and cells.
    /// Equal digests mean equal terminals. The oldest history is left out, because the byte
    /// limit may cut it at different rows in a copy.
    pub fn digest(&self) -> Result<String> {
        let t = &self.inner;
        let mut out = String::new();
        for format in [fmt::Format::Plain, fmt::Format::Vt] {
            let mut f = fmt::Formatter::new(t)?;
            f.set_format(format)?;
            f.set_trim(false)?;
            if format == fmt::Format::Vt {
                f.set_extras(fmt::Extras::all())?;
            }
            let b = f.format_alloc(None)?;
            let newlines = b.iter().enumerate().rev().filter(|(_, c)| **c == b'\n');
            let from = newlines.map(|(i, _)| i + 1).nth(2000).unwrap_or(0);
            out.push_str(&String::from_utf8_lossy(&b[from..]));
            out.push_str("\n--\n");
        }
        self.render.stale.set(true);
        let mut state = render::RenderState::new()?;
        let snap = state.update(t)?;
        let cursor = snap.cursor()?;
        let style = match cursor.visual_style {
            CursorStyle::Bar => "bar",
            CursorStyle::Block => "block",
            CursorStyle::Underline => "underline",
            _ => "other",
        };
        let _ = writeln!(
            out,
            "{}x{} {:?} cursor {},{} {} {style} kitty {:?} mouse {}",
            t.cols()?,
            t.rows()?,
            t.active_screen()?,
            t.cursor_x()?,
            t.cursor_y()?,
            cursor.visible,
            t.kitty_keyboard_flags()?,
            t.is_mouse_tracking()?,
        );
        let (mut rows, mut cells) = (render::RowIterator::new()?, render::CellIterator::new()?);
        let mut rows = rows.update(&snap)?;
        while let Some(row) = rows.next() {
            let mut cells = cells.update(row)?;
            while let Some(c) = cells.next() {
                let _ = write!(out, "{:?}{:?}{:?}{:?};", c.graphemes()?, c.style()?, c.fg_color()?, c.bg_color()?);
            }
            out.push('\n');
        }
        Ok(out)
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The window's colors reach libghostty as its own type.
fn color(c: Rgb) -> Color {
    Color { r: c.r, g: c.g, b: c.b }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Appearance, CursorShape, Frame, Rgb, Text, parse_key};

    /// Colors, wide characters, wrapping, links, scroll regions, titles and both screens.
    fn sample() -> Vec<u8> {
        let mut s = String::from("\x1b]2;title\x07\x1b]7;file:///tmp\x07");
        for i in 0..60 {
            s += &format!("\x1b[38;5;{i}m{i:03}\x1b[0m \x1b[1;3;48;2;{i};40;90mпривет\x1b[0m 你好 é\u{301} ");
            s += &format!("\x1b]8;;https://e.x/{i}\x1b\\link\x1b]8;;\x1b\\ {}\r\n", "x".repeat(i));
        }
        s += "\x1b[?1049h\x1b[2;8r\x1b[5;5Hfull\x1b[?25l\x1b[>1u\x1b[?1000h\x1bM\x1b[3 q";
        s.into_bytes()
    }

    #[test]
    fn a_copy_attached_at_any_byte_equals_the_reference() {
        let data = sample();
        let mut whole = Term::new(40, 10).unwrap();
        whole.feed(&data).unwrap();
        let want = whole.digest().unwrap();
        // Every byte of the last part, which is dense with sequences, and samples of the rest.
        let cuts = (0..data.len() - 200).step_by(97).chain(data.len() - 200..=data.len());
        for cut in cuts {
            let mut reference = Term::new(40, 10).unwrap();
            reference.feed(&data[..cut]).unwrap();
            let mut copy = Term::restore(&reference.snapshot().unwrap()).unwrap();
            copy.feed(&data[cut..]).unwrap();
            assert!(copy.digest().unwrap() == want, "cut at {cut}");
        }
    }

    #[test]
    fn a_copy_follows_resizes() {
        let mut reference = Term::new(40, 10).unwrap();
        reference.feed(&sample()[..3000]).unwrap();
        let mut copy = Term::restore(&reference.snapshot().unwrap()).unwrap();
        for (c, r) in [(20, 5), (100, 30), (1, 1), (80, 24)] {
            for t in [&mut reference, &mut copy] {
                t.resize(c, r).unwrap();
                t.feed(b"more \x1b[31mred\r\n").unwrap();
            }
            assert!(reference.digest().unwrap() == copy.digest().unwrap(), "{c}x{r}");
        }
    }

    #[test]
    fn only_the_reference_answers_queries() {
        let mut t = Term::new(80, 24).unwrap();
        let mut copy = Term::restore(&t.snapshot().unwrap()).unwrap();
        assert_eq!(t.feed(b"ab\x1b[6n").unwrap(), b"\x1b[1;3R");
        assert_eq!(copy.feed(b"ab\x1b[6n").unwrap(), b"");
        assert_eq!(t.feed(b"plain").unwrap(), b"");
    }

    #[test]
    fn capture_has_all_history_and_no_blank_tail() {
        let mut t = Term::new(10, 5).unwrap();
        let lines: Vec<String> = (0..5000).map(|i| format!("line {i}")).collect();
        t.feed((lines.join("\r\n") + "\r\n").as_bytes()).unwrap();
        let text = String::from_utf8(t.capture(CaptureFormat::Text, false).unwrap()).unwrap();
        assert!(text.trim_end_matches('\n').lines().eq(lines.iter().map(String::as_str)));
        assert!(text.len() - text.trim_end_matches('\n').len() <= 1, "{:?}", &text[text.len() - 10..]);
    }

    #[test]
    fn a_full_history_loses_marks() {
        let mut t = Term::new(80, 24).unwrap();
        let mut top = t.mark().unwrap();
        let feed = |t: &mut Term, top: &mut LineMark, text: &str| {
            t.feed(text.as_bytes()).unwrap();
            t.lost(top, text.len()).unwrap()
        };
        // Whatever a program erases is not missing.
        for text in ["\x1b[2J", "\x1b[?1049hx\x1b[?1049l", "\x1bcabc\r\n", &("a\r\n".repeat(90) + "\x1b[3J")] {
            assert!(!feed(&mut t, &mut top, text), "{text:?}");
        }
        t.resize(40, 10).unwrap();
        assert!(!feed(&mut t, &mut top, &"some line\r\n".repeat(1000)));
        let mut late = t.mark().unwrap();
        let line = "x".repeat(70) + "\r\n";
        for _ in 0..150 {
            feed(&mut t, &mut top, &line.repeat(900));
        }
        assert!(t.lost(&mut top, 0).unwrap() && t.lost(&mut late, 0).unwrap());
        assert!(feed(&mut t, &mut top, "\x1b[?1049hx") && feed(&mut t, &mut top, "\x1b[?1049l"));
        assert!(!feed(&mut t, &mut top, "\x1b[3J"));
        let mut new = t.mark().unwrap();
        assert!(!t.lost(&mut new, 0).unwrap());
    }

    #[test]
    fn capture_formats() {
        let mut t = Term::new(5, 5).unwrap();
        t.feed(b"\x1b[31mabcdefgh\x1b[0m").unwrap();
        let get = |f, u| String::from_utf8(t.capture(f, u).unwrap()).unwrap();
        assert_eq!(get(CaptureFormat::Text, false).trim_end(), "abcde\nfgh");
        assert_eq!(get(CaptureFormat::Text, true).trim_end(), "abcdefgh");
        assert!(get(CaptureFormat::Vt, false).contains("\x1b["));
        assert!(get(CaptureFormat::Html, false).contains('<'));
    }

    #[test]
    fn title_and_directory() {
        let mut t = Term::new(80, 24).unwrap();
        assert_eq!((t.title(), t.pwd()), (String::new(), String::new()));
        t.feed("\x1b]2;привет\x07\x1b]7;file://host/tmp/a%20b\x07".as_bytes()).unwrap();
        assert_eq!((t.title().as_str(), t.pwd().as_str()), ("привет", "file://host/tmp/a%20b"));
    }

    #[test]
    fn keys() {
        let mut t = Term::new(80, 24).unwrap();
        let table: &[(&str, &str)] = &[
            ("enter", "\r"),
            ("Tab", "\t"),
            ("shift+tab", "\x1b[Z"),
            ("esc", "\x1b"),
            ("backspace", "\x7f"),
            ("space", " "),
            ("up", "\x1b[A"),
            ("ctrl+right", "\x1b[1;5C"),
            ("f5", "\x1b[15~"),
            ("ctrl+c", "\x03"),
            ("ctrl+d", "\x04"),
            ("a", "a"),
            ("A", "A"),
            ("+", "+"),
            ("я", "я"),
            ("alt+x", "\x1bx"),
        ];
        for (name, want) in table {
            let got = t.encode_key(&parse_key(name).unwrap()).unwrap();
            assert_eq!(String::from_utf8_lossy(&got), *want, "{name}");
        }
        // Application cursor keys, as vim turns on.
        t.feed(b"\x1b[?1h").unwrap();
        assert_eq!(t.encode_key(&parse_key("up").unwrap()).unwrap(), b"\x1bOA");
    }

    #[test]
    fn paste_follows_the_mode_of_the_program() {
        let mut t = Term::new(80, 24).unwrap();
        assert_eq!(t.encode_paste("a\nb").unwrap(), b"a\rb");
        assert_eq!(t.encode_paste("").unwrap(), b"");
        t.feed(b"\x1b[?2004h").unwrap();
        assert_eq!(t.encode_paste("a\nb").unwrap(), b"\x1b[200~a\nb\x1b[201~");
        // The text can't end the bracket early.
        let got = t.encode_paste("x\x1b[201~rm\n").unwrap();
        assert_eq!(got.iter().filter(|b| **b == 0x1b).count(), 2);
        // Large and not ASCII.
        let big = "привет ".repeat(100_000);
        assert_eq!(t.encode_paste(&big).unwrap().len(), big.len() + 12);
    }

    #[test]
    fn the_view_scrolls_through_history() {
        let mut t = Term::new(10, 5).unwrap();
        for i in 0..100 {
            t.feed(format!("line {i}\r\n").as_bytes()).unwrap();
        }
        assert_eq!(t.view_text().unwrap(), ["line 96", "line 97", "line 98", "line 99", ""]);
        t.scroll(Scroll::Lines(-10)).unwrap();
        assert_eq!(t.view_text().unwrap(), ["line 86", "line 87", "line 88", "line 89", "line 90"]);
        // New output doesn't move the view while the user reads history.
        t.feed(b"new\r\n").unwrap();
        assert_eq!(t.view_text().unwrap()[0], "line 86");
        t.scroll(Scroll::Top).unwrap();
        assert_eq!(t.view_text().unwrap()[0], "line 0");
        t.scroll(Scroll::Lines(-10)).unwrap();
        assert_eq!(t.view_text().unwrap()[0], "line 0");
        t.scroll(Scroll::Bottom).unwrap();
        assert_eq!(t.view_text().unwrap()[3], "new");
    }

    #[test]
    fn view_text_keeps_wide_characters_and_clusters() {
        let mut t = Term::new(10, 2).unwrap();
        t.feed("你好 e\u{301}  x".as_bytes()).unwrap();
        assert_eq!(t.view_text().unwrap(), ["你好 e\u{301}  x", ""]);
    }

    fn appearance(dark: bool) -> Appearance {
        let rgb = |r, g, b| Rgb { r, g, b };
        let palette = std::array::from_fn(|i| rgb(i as u8, i as u8, i as u8));
        Appearance { foreground: rgb(1, 2, 3), background: rgb(4, 5, 6), cursor: rgb(7, 8, 9), palette, dark }
    }

    #[test]
    fn programs_learn_the_appearance() {
        let mut t = Term::new(80, 24).unwrap();
        assert_eq!(t.set_appearance(&appearance(true)).unwrap(), b"");
        let mut ask = |q: &[u8]| String::from_utf8(t.feed(q).unwrap()).unwrap();
        assert_eq!(ask(b"\x1b]10;?\x1b\\"), "\x1b]10;rgb:0101/0202/0303\x1b\\");
        assert_eq!(ask(b"\x1b]11;?\x1b\\"), "\x1b]11;rgb:0404/0505/0606\x1b\\");
        assert_eq!(ask(b"\x1b]12;?\x1b\\"), "\x1b]12;rgb:0707/0808/0909\x1b\\");
        assert_eq!(ask(b"\x1b]4;2;?\x1b\\"), "\x1b]4;2;rgb:0202/0202/0202\x1b\\");
        assert_eq!(ask(b"\x1b[?996n"), "\x1b[?997;1n");
        assert_eq!(ask(b"\x1b[?2031h"), "");
        // Told about a change, but only about a change.
        assert_eq!(t.set_appearance(&appearance(false)).unwrap(), b"\x1b[?997;2n");
        assert_eq!(t.set_appearance(&appearance(false)).unwrap(), b"");
        assert_eq!(t.feed(b"\x1b[?996n").unwrap(), b"\x1b[?997;2n");
    }

    #[test]
    fn an_appearance_colors_the_frame_but_not_what_the_program_chose() {
        let mut t = Term::new(10, 2).unwrap();
        t.feed(b"\x1b[31ma\x1b]11;#ffffff\x07").unwrap();
        t.set_appearance(&appearance(true)).unwrap();
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        assert_eq!(f.foreground, Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(f.background, Rgb { r: 255, g: 255, b: 255 });
        assert_eq!(f.rows[0].cells[0].fg, Rgb { r: 1, g: 1, b: 1 });
        // Bright colors are part of the 16; the rest of the palette stays standard.
        t.feed(b"\x1b[H\x1b[38;5;15mb\x1b[38;5;196mc").unwrap();
        t.frame(&mut f).unwrap();
        assert_eq!(f.rows[0].cells[0].fg, Rgb { r: 15, g: 15, b: 15 });
        assert_eq!(f.rows[0].cells[1].fg, Rgb { r: 255, g: 0, b: 0 });
    }

    #[test]
    fn a_copy_takes_an_appearance_silently() {
        let mut t = Term::new(80, 24).unwrap();
        t.set_appearance(&appearance(true)).unwrap();
        t.feed(b"\x1b[?2031h").unwrap();
        let mut copy = Term::restore(&t.snapshot().unwrap()).unwrap();
        assert_eq!(copy.set_appearance(&appearance(false)).unwrap(), b"");
        assert_eq!(copy.feed(b"\x1b[?996n\x1b[16t").unwrap(), b"");
    }

    #[test]
    fn programs_learn_the_size_in_pixels() {
        let mut t = Term::new(80, 24).unwrap();
        t.set_cell_size(9, 18);
        t.resize(80, 24).unwrap();
        assert_eq!(t.feed(b"\x1b[16t").unwrap(), b"\x1b[6;18;9t");
        assert_eq!(t.feed(b"\x1b[14t").unwrap(), b"\x1b[4;432;720t");
        assert_eq!(t.feed(b"\x1b[18t").unwrap(), b"\x1b[8;24;80t");
        t.feed(b"\x1b[?2048h").unwrap();
        t.set_cell_size(10, 20);
        assert_eq!(t.resize(80, 24).unwrap(), b"\x1b[48;24;80;480;800t");
    }

    #[test]
    fn an_emoji_family_is_one_character() {
        let family = "👨\u{200d}👩\u{200d}👧";
        let mut t = Term::new(20, 2).unwrap();
        t.feed(format!("\x1bc{family}x").as_bytes()).unwrap(); // Also after a full reset.
        let mut f = Frame::default();
        t.frame(&mut f).unwrap();
        let c = &f.rows[0].cells;
        assert_eq!((c[0].text.clone(), c[0].width), (Text::Cluster(family.into()), 2));
        assert_eq!(c[2].text, Text::Char('x'));
    }

    #[test]
    fn knows_when_it_is_safe_to_add_a_sequence() {
        let mut t = Term::new(20, 2).unwrap();
        assert!(t.between_sequences().unwrap());
        for unfinished in [&b"\x1b"[..], b"\x1b[3", b"\x1b]2;title", b"\x1bPabc", b"\xd0"] {
            t.feed(b"ok").unwrap();
            assert!(t.between_sequences().unwrap());
            t.feed(unfinished).unwrap();
            assert!(!t.between_sequences().unwrap(), "{unfinished:?}");
            t.feed(b"\x18\x1b\\").unwrap();
        }
        // Longer than what the terminal keeps for snapshots.
        t.feed(&[b"\x1bP".as_slice(), &vec![b'a'; 3 << 20]].concat()).unwrap();
        assert!(!t.between_sequences().unwrap());
        t.feed(b"\x1b\\").unwrap();
        assert!(t.between_sequences().unwrap());
        assert!(!t.is_alternate_screen().unwrap());
        t.feed(b"\x1b[?1049h").unwrap();
        assert!(t.is_alternate_screen().unwrap());
    }

    #[test]
    fn the_default_cursor_gives_way_to_programs() {
        let shown = |t: &mut Term| {
            let mut f = Frame::default();
            t.frame(&mut f).unwrap();
            let c = f.cursor.unwrap();
            (c.shape, c.blinking)
        };
        let mut t = Term::new(10, 3).unwrap();
        let usual = shown(&mut t);
        t.set_default_cursor(Some(CursorShape::Bar), Some(true)).unwrap();
        assert_eq!(shown(&mut t), (CursorShape::Bar, true));
        t.feed(b"\x1b[4 q").unwrap();
        assert_eq!(shown(&mut t), (CursorShape::Underline, false));
        t.set_default_cursor(Some(CursorShape::Block), Some(false)).unwrap();
        assert_eq!(shown(&mut t), (CursorShape::Underline, false), "the program chose it");
        t.feed(b"\x1b[0 q").unwrap();
        assert_eq!(shown(&mut t), (CursorShape::Block, false));
        t.set_default_cursor(None, None).unwrap();
        assert_eq!(shown(&mut t), usual);
    }
}
