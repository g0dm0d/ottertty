//! `Screen`, the window's side of a pane, against a real server.
mod common;

use common::*;
use ottertty_client::{Look, Screen, State, config::CursorLook};
use ottertty_proto::api::*;
use ottertty_vt::{Appearance, Rgb, Scroll, Text, parse_key};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    thread::sleep,
    time::{Duration, Instant},
};

fn look(cols: u16, rows: u16) -> Look {
    let grey = |v| Rgb { r: v, g: v, b: v };
    let palette = std::array::from_fn(|i| grey(i as u8 * 10));
    let appearance = Appearance { foreground: grey(200), background: grey(20), cursor: grey(255), palette, dark: true };
    Look { appearance, cols, rows, cell_width: 8, cell_height: 17, cursor: CursorLook::default(), contrast: 1. }
}

fn pane(e: &Env, session: &str) -> String {
    let s: SessionInfo = e.client().call(Call::SessionGet(SessionParams { session: session.into() })).unwrap();
    s.tabs[0].panes[0].id.clone()
}

fn open(e: &Env, session: &str, look: Look) -> Screen {
    Screen::open(e.client(), &pane(e, session), look, || {}).unwrap()
}

const BUDGET: Duration = Duration::from_millis(8);

fn pump_until(s: &mut Screen, what: &str, mut check: impl FnMut(&mut Screen) -> bool) {
    let end = Instant::now() + LONG;
    while !check(s) {
        assert!(Instant::now() < end, "timed out waiting for {what}; on screen: {:?}", lines(s));
        if !s.pump(BUDGET).unwrap() {
            sleep(Duration::from_millis(1));
        }
    }
}

fn lines(s: &Screen) -> Vec<String> {
    s.term().map(|t| t.view_text().unwrap()).unwrap_or_default()
}

fn shows(s: &Screen, text: &str) -> bool {
    lines(s).iter().any(|l| l.contains(text))
}

#[test]
fn a_screen_shows_takes_input_and_sizes_its_pane() {
    let e = Env::new("scr-io");
    e.script("p", "stty size; read a; echo got-$a; read b; stty size; echo end; sleep 30");
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    let wake = move || {
        w.fetch_add(1, SeqCst);
    };
    let mut s = Screen::open(e.client(), &pane(&e, "p"), look(90, 20), wake).unwrap();
    assert_eq!(s.state(), State::Connecting);
    pump_until(&mut s, "the first screen", |s| s.state() == State::Live);
    assert!(woken.load(SeqCst) > 0);
    s.text("приве").unwrap();
    s.text("т").unwrap();
    s.key(&parse_key("enter").unwrap()).unwrap();
    pump_until(&mut s, "the echo", |s| shows(s, "got-привет"));
    let (frame, changed) = s.frame().unwrap();
    assert!(changed);
    assert_eq!((frame.rows.len(), frame.rows[0].cells.len()), (20, 90));
    assert_eq!(frame.background, Rgb { r: 20, g: 20, b: 20 });
    assert!(frame.rows.iter().any(|r| r.cells[0].text == Text::Char('g')));
    assert!(!s.frame().unwrap().1);

    s.set_look(look(70, 15));
    pump_until(&mut s, "the new size", |s| s.term().unwrap().size().unwrap() == (70, 15));
    s.key(&parse_key("enter").unwrap()).unwrap();
    pump_until(&mut s, "the program's new size", |s| shows(s, "15 70") && shows(s, "end"));
}

#[test]
fn a_flood_neither_freezes_nor_changes_the_copy() {
    let e = Env::new("scr-flood");
    e.script("busy", &format!("read x; {BUSY}; {BUSY}; printf '\\033]2;END\\007'; sleep 100"));
    let mut s = open(&e, "busy", look(80, 24));
    pump_until(&mut s, "the first screen", |s| s.state() == State::Live);
    s.key(&parse_key("enter").unwrap()).unwrap();
    let mut busy = vec![];
    let end = Instant::now() + LONG;
    while s.title() != "END" {
        assert!(Instant::now() < end, "timed out waiting for the end of the flood");
        let start = Instant::now();
        let more = s.pump(BUDGET).unwrap();
        // Restoring a snapshot can't be split up, so the median matters, not one slow call.
        if more {
            busy.push(start.elapsed());
        } else {
            sleep(Duration::from_millis(1));
        }
    }
    busy.sort();
    let median = busy.get(busy.len() / 2).copied().unwrap_or_default();
    assert!(median < Duration::from_millis(200), "pump took {median:?}, {} times", busy.len());
    let mut fresh = open(&e, "busy", look(80, 24));
    pump_until(&mut fresh, "a second copy", |s| s.state() == State::Live);
    assert!(s.term().unwrap().digest().unwrap() == fresh.term().unwrap().digest().unwrap());
}

#[test]
fn a_huge_paste_into_a_deaf_program_blocks_nothing() {
    let e = Env::new("scr-paste");
    e.script("deaf", "stty raw -echo; printf 'ready\\r\\n'; sleep 1; echo alive; sleep 100");
    let mut s = open(&e, "deaf", look(80, 24));
    pump_until(&mut s, "ready", |s| shows(s, "ready"));
    let big = "0123456789abcdef".repeat(1 << 20); // 16 MiB
    let start = Instant::now();
    s.paste(&big).unwrap();
    s.set_look(look(81, 24));
    // It takes 25 ms alone, and seconds on a slow machine where all tests want the processor.
    // Waiting for the program would take 100 seconds.
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    pump_until(&mut s, "output after the paste", |s| shows(s, "alive"));
}

#[test]
fn history_scrolls_and_typing_returns_to_the_bottom() {
    let e = Env::new("scr-scroll");
    e.script("p", "i=0; while [ $i -lt 100 ]; do echo line-$i; i=$((i+1)); done; cat");
    let mut s = open(&e, "p", look(40, 10));
    pump_until(&mut s, "output", |s| shows(s, "line-99"));
    s.scroll(Scroll::Top).unwrap();
    assert_eq!(lines(&s)[0], "line-0");
    s.text("x").unwrap();
    assert!(shows(&s, "line-99"));
    s.scroll(Scroll::Top).unwrap();
    s.clear();
    pump_until(&mut s, "an erased history", |s| {
        s.scroll(Scroll::Top).unwrap();
        !shows(s, "line-0")
    });
}

#[test]
fn the_last_screen_stays_when_the_program_or_the_server_ends() {
    let e = Env::new("scr-end");
    e.script("short", "echo bye; read x");
    e.script("long", "echo still-here; sleep 100");
    let mut a = open(&e, "short", look(80, 24));
    let mut b = open(&e, "long", look(80, 24));
    pump_until(&mut a, "bye", |s| shows(s, "bye"));
    pump_until(&mut b, "still-here", |s| shows(s, "still-here"));
    a.key(&parse_key("enter").unwrap()).unwrap();
    pump_until(&mut a, "the end", |s| s.state() == State::Ended);
    e.ok(&["server", "stop", "--force"]);
    // The program is ended first, so both endings are possible here.
    pump_until(&mut b, "the loss", |s| s.state() == State::Lost);
    for s in [&mut a, &mut b] {
        s.text("ignored").unwrap();
        s.scroll(Scroll::Lines(-1)).unwrap();
        s.set_look(look(50, 10));
    }
    assert!(shows(&a, "bye") && shows(&b, "still-here"));
}

#[test]
fn dropping_a_screen_disconnects() {
    let e = Env::new("scr-drop");
    e.script("p", "sleep 100");
    let clients = || e.client().call::<ServerStatus>(Call::ServerStatus(Empty {})).unwrap().clients;
    let before = clients();
    let s = open(&e, "p", look(80, 24));
    assert_eq!(clients(), before + 1);
    drop(s);
    until("the client to go", || clients() == before);
}

#[test]
fn a_synchronized_update_is_drawn_when_it_ends_or_takes_too_long() {
    let e = Env::new("scr-sync");
    e.script("p", "read a; printf '\\033[?2026hhalf'; read b; printf ' whole\\033[?2026l'; read c; printf '\\033[?2026hstuck'; sleep 30");
    let mut s = open(&e, "p", look(40, 5));
    pump_until(&mut s, "the first screen", |s| s.state() == State::Live);
    s.frame().unwrap();
    let enter = parse_key("enter").unwrap();
    let drawn = |s: &mut Screen, c: char| {
        s.frame().unwrap().0.rows.iter().any(|r| r.cells.iter().any(|cell| cell.text == Text::Char(c)))
    };
    s.key(&enter).unwrap();
    pump_until(&mut s, "half of the update", |s| shows(s, "half"));
    assert!(!drawn(&mut s, 'h'));
    assert!(s.is_held());
    s.key(&enter).unwrap();
    pump_until(&mut s, "the whole update", |s| shows(s, "whole"));
    assert!(drawn(&mut s, 'w'));
    assert!(!s.is_held());
    s.key(&enter).unwrap();
    pump_until(&mut s, "an update that never ends", |s| shows(s, "stuck"));
    assert!(!drawn(&mut s, 'k'));
    sleep(ottertty_client::HOLD);
    assert!(drawn(&mut s, 'k'));
}

#[test]
fn a_screen_reports_the_mouse_and_focus_and_passes_the_clipboard_on() {
    use ottertty_vt::{Modifiers, Mouse, MouseAction, MouseButton, Select};
    let e = Env::new("scr-mouse");
    e.script(
        "p",
        "stty raw -echo; printf 'pick me\\r\\n\\033[?1000;1006;1004h\\033]52;c;b2xk\\007ready'; head -c 12 | od -An -c; sleep 30",
    );
    let mut s = open(&e, "p", look(90, 8));
    pump_until(&mut s, "the program", |s| shows(s, "ready"));
    // The program may have written this before the window came.
    assert!(s.take_clipboard().is_none_or(|t| t == "old"));
    s.select(Select::Press { time: Duration::ZERO }, 1., 1.).unwrap();
    s.select(Select::Drag { rectangle: false }, 31., 1.).unwrap();
    s.select(Select::Release, 31., 1.).unwrap();
    let mods = Modifiers::default();
    s.focus(true).unwrap();
    s.mouse(&Mouse { action: MouseAction::Press, button: Some(MouseButton::Left), mods, x: 9., y: 18. }).unwrap();
    pump_until(&mut s, "the reports", |s| shows(s, "033   [   I 033   [   <   0   ;   2   ;   2   M"));
    assert_eq!(s.selected_text().unwrap().as_deref(), Some("pick"), "reports leave the selection alone");
    s.text("x").unwrap();
    assert_eq!(s.selected_text().unwrap(), None, "typing drops it");
}

#[test]
fn the_mouse_selects_what_is_under_it_after_the_font_size_changed() {
    use ottertty_vt::Select;
    let e = Env::new("scr-zoom");
    e.script("p", "printf 'row0\\r\\nrow1\\r\\nrow2\\r\\nrow3\\r\\nrow4\\r\\nrow5'; sleep 100");
    let mut s = open(&e, "p", look(80, 24));
    pump_until(&mut s, "the rows", |s| shows(s, "row5"));
    for (cols, rows, cell_width, cell_height) in [(40, 12, 16, 34), (80, 24, 8, 17)] {
        s.set_look(Look { cell_width, cell_height, ..look(cols, rows) });
        pump_until(&mut s, "the new size", |s| s.term().unwrap().size().unwrap() == (cols, rows));
        // The middle of the row, from the first cell to the fourth.
        let (y, end) = (f64::from(cell_height) * 2.5, f64::from(cell_width) * 4. - 1.);
        s.select(Select::Press { time: Duration::ZERO }, 1., y).unwrap();
        s.select(Select::Drag { rectangle: false }, end, y).unwrap();
        s.select(Select::Release, end, y).unwrap();
        assert_eq!(s.selected_text().unwrap().as_deref(), Some("row2"), "cells of {cell_width}x{cell_height}");
    }
}

#[test]
fn a_search_survives_a_new_copy() {
    let e = Env::new("scr-find");
    e.script("x", "seq 1 5000; echo needle; seq 1 200; read go; yes filler | head -c 40000000; echo END; sleep 100");
    e.wait_for("x", "needle");
    let mut s = open(&e, "x", look(80, 24));
    // Before the first snapshot.
    s.find("needle").unwrap();
    let search = |s: &mut Screen| {
        while s.find_step(BUDGET).unwrap() {}
        s.found().unwrap().total
    };
    pump_until(&mut s, "the match", |s| search(s) == 1);
    s.find_next(true).unwrap();
    assert!(shows(&s, "needle") && s.marks().unwrap().len() == 1);
    // The window falls behind and gets a new copy.
    s.text("\r").unwrap();
    sleep(Duration::from_secs(1));
    pump_until(&mut s, "the end", |s| shows(s, "END"));
    s.find("END").unwrap();
    assert_eq!(search(&mut s), 1);
}

/// Not a check: prints numbers. Run in release mode with `--ignored --nocapture`.
#[test]
#[ignore]
fn measure() {
    let e = Env::new("scr-measure");
    let line = "0123456789 \x1b[31mred\x1b[0m some more text to fill the row, as a log would do it\r\n";
    std::fs::write(e.dir.join("data"), line.repeat(3_000_000)).unwrap();
    e.script("history", "stty raw; cat data; echo; echo END; sleep 100");
    e.wait_for("history", "END");
    let mut first: Vec<_> = (0..10)
        .map(|_| {
            let t = Instant::now();
            let mut s = open(&e, "history", look(150, 45));
            pump_until(&mut s, "the first screen", |s| shows(s, "END"));
            s.frame().unwrap();
            t.elapsed()
        })
        .collect();
    println!("first screen with full history, the first one also resizes it: {first:.0?}");
    first.sort();
    println!("first screen with full history: median {:?}, worst {:?}", first[5], first[9]);

    let mut s = open(&e, "history", look(150, 45));
    pump_until(&mut s, "the first screen", |s| shows(s, "END"));
    for text in ["nowhere", "red"] {
        let (start, mut worst) = (Instant::now(), Duration::ZERO);
        s.find(text).unwrap();
        loop {
            let t = Instant::now();
            let more = s.find_step(Duration::from_millis(4)).unwrap();
            worst = worst.max(t.elapsed());
            if !more {
                break;
            }
        }
        let (all, total) = (start.elapsed(), s.found().unwrap().total);
        let t = Instant::now();
        s.find_next(true).unwrap();
        let next = t.elapsed();
        let t = Instant::now();
        let marks = s.marks().unwrap().len();
        println!(
            "search for {text}: {total} in {all:?}, worst step {worst:?}, next {next:?}, {marks} marks {:?}",
            t.elapsed()
        );
    }

    // Dragging a divider: a new width every 50 ms, and each wraps the whole history again.
    let mut s = open(&e, "history", look(150, 45));
    pump_until(&mut s, "the first screen", |s| shows(s, "END"));
    let mut worst = Duration::ZERO;
    for i in 1..=20 {
        s.set_look(look(150 - i * 3, 45));
        let end = Instant::now() + Duration::from_millis(50);
        while Instant::now() < end {
            let t = Instant::now();
            s.pump(BUDGET).unwrap();
            worst = worst.max(t.elapsed());
            sleep(Duration::from_millis(2));
        }
    }
    let t = Instant::now();
    pump_until(&mut s, "the last size", |s| s.term().unwrap().size().unwrap().0 == 90);
    println!("resizing with full history: the last size came after {:?}, worst pump {worst:?}", t.elapsed());

    // A window takes 8 ms of output per frame, so it is behind the whole time.
    e.script("flood", "trap 'stty sane; echo STOPPED; sleep 100; exit' INT; while :; do cat data; done");
    let mut s = open(&e, "flood", look(150, 45));
    let mut frames = vec![];
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let t = Instant::now();
        s.pump(BUDGET).unwrap();
        s.frame().unwrap();
        frames.push(t.elapsed());
        sleep(Duration::from_millis(8));
    }
    frames.sort();
    println!(
        "flood: {} frames, median {:?}, worst {:?}",
        frames.len(),
        frames[frames.len() / 2],
        frames.last().unwrap()
    );
    // A hidden tab: nothing is taken in for a while, then it has to catch up.
    sleep(Duration::from_secs(3));
    let t = Instant::now();
    while s.pump(BUDGET).unwrap() && t.elapsed() < Duration::from_millis(500) {}
    println!("showing a hidden flood: caught up after {:?}", t.elapsed());
    let t = Instant::now();
    s.text("\x03").unwrap();
    pump_until(&mut s, "Ctrl+C", |s| shows(s, "STOPPED"));
    println!("flood: Ctrl+C took {:?}", t.elapsed());
}

#[test]
fn a_picture_reaches_the_window() {
    let e = Env::new("scr-pic");
    // 32 by 34 pixels, which is 4 by 2 cells of 8 by 17. Shown before and after a resize.
    let show =
        r"printf '\033_Ga=T,f=24,s=32,v=34,i=1,q=2;'; head -c 3264 /dev/zero | base64 | tr -d '\n'; printf '\033\\'";
    e.script("p", &format!("read a; {show}; echo one; read b; {show}; echo two; sleep 30"));
    let mut s = open(&e, "p", look(60, 20));
    for (typed, word, size) in [("\r", "one", (60, 20)), ("\r", "two", (70, 25))] {
        s.set_look(look(size.0, size.1));
        pump_until(&mut s, "the size", |s| s.term().is_some_and(|t| t.size().unwrap() == size));
        s.text(typed).unwrap();
        pump_until(&mut s, word, |s| shows(s, word));
        let picture = s.frame().unwrap().0.pictures.last().cloned().unwrap();
        assert_eq!((picture.width, picture.height), (4., 2.));
        assert!(s.term().unwrap().picture_pixels(picture.id).unwrap().is_some());
        // The text after it is where the server has it.
        let server = e.ok(&["capture", "-s", "p"]);
        let row = |lines: Vec<String>| lines.iter().position(|l| l.contains(word)).unwrap();
        assert_eq!(row(lines(&s)), row(server.lines().map(String::from).collect()));
    }
}
