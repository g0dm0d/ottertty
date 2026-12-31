//! The view of one pane: input and painting.
use crate::{
    composing,
    dress::Dress,
    finder::Finder,
    menu::*,
    pictures::Pictures,
    pointer::{Bar, Pointer, modifiers},
    rows::{Fonts, Painted, RowCache, color, grid, underline},
    settings::{self, Settings},
    stats::Stats,
    window::waker,
};
use futures::StreamExt;
use gpui::*;
use ottertty_client::{Address, Client, HOLD, Look, Route, Screen, State, Stream, Stroke, copy, route};
use ottertty_vt::{Cell, Cursor, CursorShape, Frame, KeyPress, PictureLayer, Rgb, Scroll};
use std::{
    ops::Range,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

/// The longest the terminal copy may work before the window gets to draw.
const BUDGET: Duration = Duration::from_millis(8);
/// How long to wait before trying to reach a far server again.
const RETRY: Duration = Duration::from_secs(2);
const BLINK: Duration = Duration::from_millis(530);

/// The least time between two size changes. Each one wraps the whole history again.
const RESIZE: Duration = Duration::from_millis(50);

/// What the window has to do for a pane.
pub enum Wish {
    /// A link was clicked.
    Follow(String),
    /// The name of a file was clicked.
    Edit(FileAt),
    /// Something to tell the user.
    Say(String),
    /// The mouse went over the pane, and that is how the user moves the focus.
    Focus,
}

/// A file on the pane's computer.
#[derive(Clone, Debug, PartialEq)]
pub struct FileAt {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl EventEmitter<Wish> for TerminalView {}

pub struct TerminalView {
    /// Where the pane is.
    pub(crate) server: Address,
    /// Files that the mouse holds over the pane.
    pub dragged: Option<Vec<PathBuf>>,
    pub(crate) pane: String,
    /// Open once the size of the pane is known.
    pub(crate) screen: Option<Screen>,
    pub(crate) look: Look,
    /// How it fits the frame around it.
    pub(crate) dress: Dress,
    /// When the size last changed, and the change that has to wait.
    resized: Instant,
    resize: Option<Task<()>>,
    pub(crate) fonts: Fonts,
    rows: RowCache,
    pictures: Pictures,
    pub focus: FocusHandle,
    /// What the program was last told about the focus.
    told_focus: Option<bool>,
    /// A hidden pane takes nothing in. Its stream fills up, and the server waits
    /// with the rest until the pane is shown.
    visible: bool,
    /// Taking in what happened while hidden. Old bells and clipboard texts don't count.
    catching_up: bool,
    /// Text that an input method is still composing.
    marked: Option<String>,
    /// Where the cursor was painted last. Input methods open their menus there.
    cursor_at: Bounds<Pixels>,
    /// A blinking cursor is hidden half of the time.
    blink_hidden: bool,
    pub(crate) pointer: Pointer,
    /// As it was painted last, if it was.
    pub(crate) bar: Option<Bar>,
    pub(crate) finder: Option<Finder>,
    stats: Option<Stats>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Opening the stream, while there is no screen yet.
    attaching: Option<Task<()>>,
    /// The last try to open the stream failed.
    offline: bool,
    /// Typed before the terminal was there. A far server takes a moment.
    early: Vec<Early>,
    _pump: Task<()>,
    /// Draws again when a program takes too long over a synchronized update.
    redraw: Option<Task<()>>,
    _blink: Task<()>,
}

/// Something typed.
enum Early {
    Key(KeyPress),
    Text(String),
}

impl TerminalView {
    pub fn new(server: Address, pane: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let blink = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                if this.update_in(cx, |this, window, cx| this.blink(window, cx)).is_err() {
                    return;
                }
            }
        });
        let (wake, mut rx) = waker();
        let pump = cx.spawn_in(window, async move |this, cx| {
            while rx.next().await.is_some() {
                while let Ok(true) = this.update_in(cx, |this, window, cx| this.take_in(window, cx)) {
                    // Lets the window draw and take input.
                    cx.background_executor().timer(Duration::from_millis(1)).await;
                }
            }
        });
        let appearance = settings::appearance(window, cx);
        let shared = cx.global::<Settings>();
        TerminalView {
            server,
            dragged: None,
            pane,
            screen: None,
            look: Look {
                appearance,
                cols: 0,
                rows: 0,
                cell_width: 0,
                cell_height: 0,
                cursor: shared.config.cursor.clone(),
                contrast: shared.config.contrast,
            },
            dress: Dress::default(),
            resized: Instant::now(),
            resize: None,
            fonts: Fonts::new(shared.faces(), shared.font_size, shared.config.line_height, window),
            stats: shared.stats.then(Stats::default),
            rows: RowCache::default(),
            pictures: Pictures::default(),
            focus: cx.focus_handle(),
            told_focus: None,
            visible: true,
            catching_up: false,
            marked: None,
            cursor_at: Bounds::default(),
            blink_hidden: false,
            pointer: Pointer::new(),
            bar: None,
            finder: None,
            wake: Arc::new(wake),
            attaching: None,
            offline: false,
            early: vec![],
            _pump: pump,
            redraw: None,
            _blink: blink,
        }
    }

    /// Hides or shows the pane.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if visible && !self.visible {
            self.catching_up = true;
            (self.wake)();
            cx.notify();
        }
        self.visible = visible;
    }

    /// Opens the stream. A lost server is the window's business, so failures only go to the log.
    fn attach(&mut self, cx: &mut Context<Self>) {
        // After a loss the old picture stays until there is a new one.
        let again = self.screen.is_some();
        self.attaching = Some(cx.spawn(async move |this, cx| {
            if again {
                cx.background_executor().timer(RETRY).await;
            }
            loop {
                let now = this.update(cx, |this, _| (this.server.clone(), this.pane.clone(), this.look.clone()));
                let Ok((server, pane, look)) = now else { return };
                let open = async move { Stream::open(Client::connect(&server)?, &pane, look) };
                let stream = cx.background_executor().spawn(open).await;
                let again = this.update(cx, |this, cx| this.attached(stream, cx)).unwrap_or(false);
                if !again {
                    return;
                }
                cx.background_executor().timer(RETRY).await;
            }
        }));
    }

    /// Starts with the stream. Returns whether to try again: another computer can be out of reach
    /// for a while, but a server here that doesn't answer is gone.
    fn attached(&mut self, stream: ottertty_client::Result<Stream>, cx: &mut Context<Self>) -> bool {
        cx.notify();
        let wake = Arc::clone(&self.wake);
        let failed = match stream.and_then(|s| Screen::new(s, move || wake())) {
            Ok(mut screen) => {
                // The window may have changed in the meantime.
                screen.set_look(self.look.clone());
                self.screen = Some(screen);
                self.find_again(cx);
                self.offline = false;
                (self.wake)();
                None
            }
            Err(e) => Some(e),
        };
        let Some(e) = failed else {
            self.attaching = None;
            return false;
        };
        eprintln!("ottertty-app: can't open pane {}: {e:#}", self.pane);
        self.offline = true;
        self.early.clear();
        // An answer won't change, such as that the pane is gone.
        let again = self.server.host().is_some() && !matches!(e, ottertty_client::Error::Api(_));
        if !again {
            self.attaching = None;
        }
        again
    }

    /// Types what was typed before there was a terminal to type into.
    fn catch_up_typing(&mut self) {
        let Some(screen) = self.screen.as_mut().filter(|s| s.term().is_some()) else { return };
        for early in self.early.drain(..) {
            let done = match early {
                Early::Key(press) => screen.key(&press),
                Early::Text(text) => screen.text(&text),
            };
            if let Err(e) = done {
                eprintln!("ottertty-app: {e}");
            }
        }
    }

    /// Types, now or as soon as there is a terminal.
    fn type_in(&mut self, what: Early, cx: &mut Context<Self>) {
        self.blink_hidden = false;
        if !self.offline {
            self.early.push(what);
            self.catch_up_typing();
        }
        cx.notify();
    }

    /// Takes in what the server has sent. Returns true if there is more.
    fn take_in(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(screen) = self.screen.as_mut().filter(|_| self.visible) else { return false };
        let start = Instant::now();
        let more = match screen.pump(BUDGET) {
            Ok(more) => more,
            Err(e) => {
                eprintln!("ottertty-app: {e:#}");
                return false;
            }
        };
        if let Some(stats) = &mut self.stats {
            stats.pumped(start.elapsed());
        }
        let (text, bell) = (screen.take_clipboard(), screen.take_bell());
        if !self.catching_up {
            if let Some(text) = text.filter(|_| window.is_window_active() && self.focus.is_focused(window)) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            if bell && cx.global::<Settings>().config.bell {
                window.play_system_bell();
            }
        }
        // The window notices when all is lost. This pane's connection can also break alone.
        let lost = screen.state() == State::Lost;
        if lost && !more && self.attaching.is_none() && self.server.host().is_some() {
            self.attach(cx);
        }
        self.catching_up &= more;
        self.catch_up_typing();
        self.keep_finding(cx);
        cx.notify();
        more
    }

    fn blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        let blinking = window.is_window_active()
            && self.focus.is_focused(window)
            && self.screen.as_mut().is_some_and(|s| s.frame().is_ok_and(|(f, _)| f.cursor.is_some_and(|c| c.blinking)));
        if blinking || self.blink_hidden {
            self.blink_hidden = blinking && !self.blink_hidden;
            cx.notify();
        }
    }

    /// Does something to the screen and draws it again.
    pub(crate) fn act(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Screen) -> ottertty_client::Result<()>) {
        self.blink_hidden = false;
        if let Some(Err(e)) = self.screen.as_mut().map(f) {
            eprintln!("ottertty-app: {e}");
        }
        cx.notify();
    }

    /// A page is one line less than there are, so that one stays in sight.
    fn scroll_pages(&mut self, pages: f32, cx: &mut Context<Self>) {
        let page = self.look.rows.saturating_sub(1).max(1) as f32;
        self.act(cx, |s| s.scroll(Scroll::Lines((page * pages).round() as isize)));
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            // For the search bar.
            return;
        }
        let k = &e.keystroke;
        let m = k.modifiers;
        let mods = modifiers(m);
        let stroke = Stroke { key: &k.key, typed: k.key_char.as_deref(), mods, held: e.is_held };
        let events = self.screen.as_ref().and_then(Screen::term).is_some_and(|t| t.keys_as_events().unwrap_or(false));
        let shared = cx.global::<Settings>();
        let route = route(&stroke, events, shared.config.option_as_alt);
        if shared.keys {
            eprintln!("{stroke:?} -> {route:?}");
        }
        if route == Route::Shortcut {
            // Known ones were taken by their key bindings before.
            return;
        }
        if self.screen.as_ref().map_or(self.offline, |s| s.state() == State::Lost) {
            // The window has a use for Enter then.
            return;
        }
        if self.marked.is_some() {
            // The input method has seen this key already.
            return;
        }
        let alternate =
            self.screen.as_ref().and_then(Screen::term).is_some_and(|t| t.is_alternate_screen().unwrap_or(false));
        let page = isize::try_from(self.look.rows.saturating_sub(1).max(1)).unwrap_or(1);
        match (route, k.key.as_str()) {
            (_, "pageup") if m.shift && !alternate => self.act(cx, |s| s.scroll(Scroll::Lines(-page))),
            (_, "pagedown") if m.shift && !alternate => self.act(cx, |s| s.scroll(Scroll::Lines(page))),
            (Route::Press(press), _) => self.type_in(Early::Key(press), cx),
            // The system would offer accents for a key that is held. In a terminal it repeats.
            (Route::Text, _) if e.is_held && k.key_char.is_some() => {
                let text = k.key_char.clone().unwrap_or_default();
                self.type_in(Early::Text(text), cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Pastes the clipboard. Asks first if that could run commands.
    /// Programs here can look into the clipboard themselves. One on another computer can't, so
    /// it gets the picture as a file.
    fn paste_picture(&mut self, copied: &ClipboardItem, cx: &mut Context<Self>) {
        let picture = copied.entries().iter().find_map(|e| match e {
            ClipboardEntry::Image(i) => Some(i.clone()),
            _ => None,
        });
        let Some(picture) = picture.filter(|_| self.server.host().is_some()) else { return };
        let write = move || -> anyhow::Result<PathBuf> {
            let dir = std::env::temp_dir().join(format!("ottertty-paste-{}-{}", std::process::id(), picture.id));
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
            let file = dir.join("picture").with_extension(picture.format.extension());
            std::fs::write(&file, &picture.bytes)?;
            Ok(file)
        };
        match write() {
            Ok(file) => self.hand_over(vec![file.clone()], file.parent().map(Into::into), cx),
            Err(e) => cx.emit(Wish::Say(format!("Can't paste the picture: {e:#}."))),
        }
    }

    /// Types the paths of files, after copying them if the pane is on another computer. Then
    /// removes a folder that was only made for this.
    pub fn hand_over(&mut self, files: Vec<PathBuf>, remove: Option<PathBuf>, cx: &mut Context<Self>) {
        let host = self.server.host().cloned();
        if let Some(h) = crate::servers::called_short(&self.server, cx) {
            let what = if files.len() == 1 { "a file".into() } else { format!("{} files", files.len()) };
            cx.emit(Wish::Say(format!("Copying {what} to {h}…")));
        }
        let find = cx.background_executor().spawn(async move {
            let paths = match &host {
                Some(h) => copy::hand_over(h, &files),
                None => Ok(files.iter().map(|f| f.to_string_lossy().into_owned()).collect()),
            };
            if let Some(dir) = remove {
                let _ = std::fs::remove_dir_all(dir);
            }
            paths
        });
        cx.spawn(async move |this, cx| {
            let paths = find.await;
            let _ = this.update(cx, |this, cx| match paths {
                Ok(paths) => match copy::typed(paths.iter().map(String::as_str)) {
                    Some(text) => this.act(cx, |s| s.paste(&text)),
                    None => cx.emit(Wish::Say("The name of a file has characters that can't be typed.".into())),
                },
                Err(e) => cx.emit(Wish::Say(format!("Can't copy the files: {e:#}."))),
            });
        })
        .detach();
    }

    fn paste_clipboard(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(copied) = cx.read_from_clipboard() {
            self.paste(copied, window, cx);
        }
    }

    pub(crate) fn paste(&mut self, copied: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        let files = copied.entries().iter().find_map(|e| match e {
            ClipboardEntry::ExternalPaths(p) => Some(p.paths().to_vec()),
            _ => None,
        });
        if let Some(files) = files.filter(|f| !f.is_empty()) {
            return self.hand_over(files, None, cx);
        }
        let Some(text) = copied.text().filter(|t| !t.is_empty()) else { return self.paste_picture(&copied, cx) };
        if !self.screen.as_ref().is_some_and(|s| s.is_risky_paste(&text).unwrap_or(true)) {
            return self.act(cx, |s| s.paste(&text));
        }
        let detail: String = text.chars().take(400).collect();
        let question = "Paste several lines? The program may run them at once.";
        let answer = window.prompt(PromptLevel::Warning, question, Some(&detail), &["Paste", "Cancel"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.act(cx, |s| s.paste(&text)));
            }
        })
        .detach();
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Ok(Some(text))) = self.screen.as_ref().map(Screen::selected_text) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Fits the grid to the pane and opens the stream once there is a size.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let shared = cx.global::<Settings>();
        let line_height = shared.config.line_height;
        let faces = shared.faces();
        if !self.fonts.fit(&faces, shared.font_size, line_height, window.scale_factor()) {
            self.fonts = Fonts::new(faces, shared.font_size, line_height, window);
            self.rows = RowCache::default();
        }
        let cell = self.fonts.cell;
        let pad = self.dress.pad();
        let (cols, rows) = grid(bounds.size - size(pad * 2., pad * 2.), cell);
        // Programs that draw pictures want device pixels.
        let device = |v: Pixels| (f32::from(v) * self.fonts.scale).round() as u16;
        let cursor = shared.config.cursor.clone();
        let look = Look {
            appearance: self.dress.theme.clone().unwrap_or_else(|| settings::appearance(window, cx)),
            cols,
            rows,
            cell_width: device(cell.width),
            cell_height: device(cell.height),
            cursor,
            contrast: shared.config.contrast,
        };
        if self.screen.is_none() {
            if self.look != look {
                self.look = look;
                // One that is on its way gets the look once it is here.
                if self.attaching.is_none() {
                    self.attach(cx);
                }
            }
        } else if look != self.look {
            let wait = RESIZE.saturating_sub(self.resized.elapsed());
            if wait.is_zero() {
                self.resized = Instant::now();
                self.look = look.clone();
                if let Some(s) = &mut self.screen {
                    s.set_look(look);
                }
            } else if self.resize.is_none() {
                self.resize = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        this.resize = None;
                        cx.notify();
                    });
                }));
            }
        }
        let focused = window.is_window_active() && self.focus.is_focused(window);
        if self.told_focus != Some(focused)
            && let Some(s) = self.screen.as_mut().filter(|s| s.term().is_some())
        {
            let _ = s.focus(focused);
            self.told_focus = Some(focused);
        }
    }

    /// What is under the mouse may have moved, and a window that isn't in front hears of no keys.
    fn follow_mouse(&mut self, window: &Window, cx: &mut Context<Self>) {
        // The one that is captured never is.
        if !window.is_window_active() && !cfg!(feature = "shot") {
            self.pointer.let_go();
        }
        self.find_link(cx);
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (pad, corners) = (self.dress.pad(), self.dress.corners());
        let backed = self.dress.backed;
        let back = |paint: Rgb, alpha: f32| fill(bounds, color(paint).opacity(alpha)).corner_radii(corners);
        let held = self.screen.as_mut().is_some_and(|s| s.frame().is_ok() && s.is_held());
        let marks = self.screen.as_mut().and_then(|s| s.marks().ok()).unwrap_or_default().to_vec();
        if let Some(screen) = &mut self.screen {
            self.pictures.update(screen, window);
        }
        let place = self.screen.as_ref().and_then(Screen::term).and_then(|t| t.place().ok()).unwrap_or_default();
        self.bar = Bar::new(place, cx.global::<Settings>().config.scrollbar, bounds);
        let frame = match self.screen.as_mut().map(Screen::frame) {
            // Nothing has arrived yet.
            None => {
                if let Some(alpha) = backed {
                    window.paint_quad(back(self.look.appearance.background, alpha));
                }
                return;
            }
            Some(Ok((frame, _))) if frame.rows.is_empty() => {
                if let Some(alpha) = backed {
                    window.paint_quad(back(self.look.appearance.background, alpha));
                }
                return;
            }
            Some(Ok((frame, _))) => frame,
            Some(Err(e)) => return eprintln!("ottertty-app: {e}"),
        };
        if held && self.redraw.is_none() {
            self.redraw = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOLD).await;
                let _ = this.update(cx, |this, cx| {
                    this.redraw = None;
                    cx.notify();
                });
            }));
        }
        let fonts = &mut self.fonts;
        self.rows.update(&frame.rows, fonts, window);
        let origin = bounds.origin + point(pad, pad);
        let cell = fonts.cell;
        let row_at = |y: usize| origin + point(px(0.), cell.height * y as f32);
        // One that a program set is its own and stays solid.
        if frame.background != self.look.appearance.background {
            window.paint_quad(back(frame.background, 1.));
        } else if let Some(alpha) = backed {
            window.paint_quad(back(frame.background, alpha));
        }
        self.pictures.paint(PictureLayer::BelowBackground, origin, cell, window);
        for (y, row) in self.rows.rows.iter().enumerate() {
            row.paint_backgrounds(row_at(y), fonts, window);
        }
        let marked = color(self.look.appearance.palette[3]).opacity(0.35);
        for m in marks {
            let at = row_at(usize::from(m.row)) + point(cell.width * f32::from(m.from), px(0.));
            let width = cell.width * f32::from(m.to + 1 - m.from);
            window.paint_quad(fill(Bounds::new(at, size(width, cell.height)), marked));
        }
        // The match one is at has to stand out from the others.
        let selected = match self.finder {
            Some(_) => color(self.look.appearance.palette[4]).opacity(0.5),
            None => self.dress.selection.unwrap_or(color(frame.foreground).opacity(0.25)),
        };
        let selected_text = self.dress.selection_text.filter(|_| self.finder.is_none());
        for (y, row) in self.rows.rows.iter().enumerate() {
            row.paint_selection(row_at(y), fonts, selected, window);
        }
        self.pictures.paint(PictureLayer::BelowText, origin, cell, window);
        for (y, row) in self.rows.rows.iter().enumerate() {
            row.paint_text(row_at(y), fonts, selected_text, window);
        }
        for m in self.pointer.link_marks() {
            let blue = self.look.appearance.palette[4];
            underline(row_at(usize::from(m.row)), m.from, m.to, blue, fonts, window);
        }
        self.pictures.paint(PictureLayer::AboveText, origin, cell, window);
        if let Some(bar) = &self.bar {
            let strong = if self.pointer.is_scrolling() { 0.6 } else { 0.35 };
            window.paint_quad(fill(bar.thumb, color(frame.foreground).opacity(strong)).corner_radii(px(2.)));
        }
        let Some((cursor, under)) = frame.cursor.and_then(|c| locate(c, frame)) else { return };
        let at = row_at(usize::from(cursor.y)) + point(cell.width * f32::from(cursor.x), px(0.));
        let block = Bounds::new(at, size(cell.width * f32::from(under.width.max(1)), cell.height));
        self.cursor_at = block;
        if let Some(text) = &self.marked {
            let line = fonts.composing(text, color(frame.foreground), window);
            // Stays inside the window at the end of a row.
            let x = at.x.min(bounds.right() - line.width()).max(bounds.left());
            let at = point(x, at.y);
            // Always solid: it covers the text below.
            window.paint_quad(fill(Bounds::new(at, size(line.width(), cell.height)), color(frame.background)));
            let _ = line.paint(at, cell.height, TextAlign::Left, None, window, cx);
        } else if !(cursor.blinking && self.blink_hidden) {
            let focused = window.is_window_active() && self.focus.is_focused(window);
            paint_cursor(cursor, under, block, frame, focused, fonts, window);
        }
    }
}

/// The cursor and the cell it is on. On the second half of a wide character it moves to the first.
fn locate(mut cursor: Cursor, frame: &Frame) -> Option<(Cursor, &Cell)> {
    let row = frame.rows.get(usize::from(cursor.y))?;
    if cursor.x > 0 && row.cells.get(usize::from(cursor.x))?.width == 0 {
        cursor.x -= 1;
    }
    Some((cursor, row.cells.get(usize::from(cursor.x))?))
}

fn paint_cursor(
    cursor: Cursor,
    under: &Cell,
    block: Bounds<Pixels>,
    frame: &Frame,
    focused: bool,
    fonts: &mut Fonts,
    window: &mut Window,
) {
    let paint = color(cursor.color.unwrap_or(under.fg));
    let shape = if focused { cursor.shape } else { CursorShape::HollowBlock };
    let thickness = window.pixel_snap((fonts.size / 8.).max(px(1.)));
    match shape {
        CursorShape::Block => {
            window.paint_quad(fill(block, paint));
            let cell = Cell { fg: under.bg.unwrap_or(frame.background), ..under.clone() };
            let single: Painted = RowCache::single(&cell, fonts, window);
            single.paint_text(block.origin, fonts, None, window);
        }
        CursorShape::HollowBlock => window.paint_quad(outline(block, paint, BorderStyle::Solid)),
        CursorShape::Bar => {
            window.paint_quad(fill(Bounds::new(block.origin, size(thickness, block.size.height)), paint));
        }
        CursorShape::Underline => {
            let at = point(block.left(), block.bottom() - thickness);
            window.paint_quad(fill(Bounds::new(at, size(block.size.width, thickness)), paint));
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (before, view, focus) = (cx.entity(), cx.entity(), self.focus.clone());
        let terminal = canvas(
            move |bounds, window, cx| {
                before.update(cx, |this, cx| {
                    this.layout(bounds, window, cx);
                    this.follow_mouse(window, cx);
                });
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |bounds, hitbox, window, cx| {
                let pad = view.read(cx).dress.pad();
                Pointer::listen(&view, bounds.origin + point(pad, pad), &hitbox, window, cx);
                window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    view.update(cx, |this, cx| {
                        let start = Instant::now();
                        this.paint(bounds, window, cx);
                        if let Some(stats) = &mut this.stats {
                            stats.painted(start.elapsed());
                        }
                    });
                });
            },
        );
        div()
            .size_full()
            .relative()
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste_clipboard))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.open_finder(window, cx)))
            .on_action(cx.listener(|this, _: &Clear, _, cx| {
                this.act(cx, |s| {
                    s.clear();
                    Ok(())
                });
            }))
            .on_action(cx.listener(|this, _: &PreviousPrompt, _, cx| this.act(cx, |s| s.scroll(Scroll::Prompt(-1)))))
            .on_action(cx.listener(|this, _: &NextPrompt, _, cx| this.act(cx, |s| s.scroll(Scroll::Prompt(1)))))
            .on_action(cx.listener(|this, _: &ScrollLineUp, _, cx| this.act(cx, |s| s.scroll(Scroll::Lines(-1)))))
            .on_action(cx.listener(|this, _: &ScrollLineDown, _, cx| this.act(cx, |s| s.scroll(Scroll::Lines(1)))))
            .on_action(cx.listener(|this, _: &ScrollHalfUp, _, cx| this.scroll_pages(-0.5, cx)))
            .on_action(cx.listener(|this, _: &ScrollHalfDown, _, cx| this.scroll_pages(0.5, cx)))
            .on_action(cx.listener(|this, _: &ScrollPageUp, _, cx| this.scroll_pages(-1., cx)))
            .on_action(cx.listener(|this, _: &ScrollPageDown, _, cx| this.scroll_pages(1., cx)))
            .on_action(cx.listener(|this, _: &ScrollToTop, _, cx| this.act(cx, |s| s.scroll(Scroll::Top))))
            .on_action(cx.listener(|this, _: &ScrollToBottom, _, cx| this.act(cx, |s| s.scroll(Scroll::Bottom))))
            // Not on_drop: that ignores files when a key was the last input before them.
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                let over = e.bounds.contains(&e.event.position);
                this.dragged = over.then(|| e.drag(cx).paths().to_vec());
            }))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(terminal.size_full())
            .children(self.finder_bar(cx))
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (text, range) = composing::slice(self.marked.as_ref()?, range);
        *adjusted = Some(range);
        Some(text.to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.marked.as_deref().map_or(0, composing::len);
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|t| 0..composing::len(t))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        // The system ends a composition this way when it keeps the text as it is.
        if let Some(text) = self.marked.take() {
            self.type_in(Early::Text(text), cx);
        }
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.type_in(Early::Text(text.into()), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.cursor_at)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
