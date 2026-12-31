//! The ottertty window.
mod ask;
mod carry;
mod composing;
mod dress;
mod field;
mod finder;
mod float;
mod hints;
mod keyboard;
mod logins;
mod menu;
mod moves;
mod palette;
mod pictures;
mod pointer;
mod ports;
mod reopen;
mod rows;
mod servers;
mod session;
mod settings;
mod sidebar;
mod sprites;
mod stats;
mod view;
mod welcome;
mod widgets;
mod window;
mod windows;

use anyhow::{Context as _, bail};
use gpui::*;
use gpui_platform::application;
use ottertty_client::{
    Address, askpass,
    running::{self, First, Request},
};
use ottertty_server::paths;
use std::{path::PathBuf, process::ExitCode, time::Duration};

#[derive(Default)]
struct Args {
    session: Option<String>,
    /// Prints every key press and what became of it.
    keys: bool,
    /// Prints how long drawing takes, every second.
    stats: bool,
    /// Saves the window as a picture and quits. For checks by script.
    shot: Option<PathBuf>,
    after: Duration,
    /// Shortcuts to press before that, one every 400 ms. "text:abc" types.
    press: Vec<String>,
}

fn args() -> anyhow::Result<Args> {
    let mut a = Args { after: Duration::from_secs(1), ..Args::default() };
    let mut given = std::env::args().skip(1);
    while let Some(arg) = given.next() {
        match arg.as_str() {
            "--keys" => a.keys = true,
            "--stats" => a.stats = true,
            "--shot" if cfg!(feature = "shot") => a.shot = Some(given.next().context("--shot needs a file")?.into()),
            "--press" if cfg!(feature = "shot") => a.press.push(given.next().context("--press needs a shortcut")?),
            "--after" => a.after = Duration::from_millis(given.next().context("--after needs milliseconds")?.parse()?),
            s if s.starts_with('-') => bail!("unknown option {s}"),
            _ if a.session.is_none() => a.session = Some(arg),
            _ => bail!("unexpected argument {arg}"),
        }
    }
    Ok(a)
}

/// Becomes the app that has the windows. None if another one is and has taken over the job.
fn be_first(args: &Args, asked: &Address) -> anyhow::Result<Option<Option<First>>> {
    let home = paths::socket()?;
    // These say something in this terminal, so they need an app of their own.
    let own = args.keys || args.stats || args.shot.is_some();
    // The other one may be starting or leaving, and then it doesn't answer yet or any more.
    for _ in 0..50 {
        if let Some(first) = First::claim(&home)? {
            return Ok(Some(Some(first)));
        }
        if own {
            break;
        }
        if let Some(done) = running::ask(&home, &Request::new(asked, args.session.clone())) {
            return done.map(|()| None);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(Some(None))
}

fn main() -> ExitCode {
    // ssh starts this program again to ask for a password.
    if let Some(code) = askpass::help() {
        return code;
    }
    let start = || -> anyhow::Result<_> {
        let args = args()?;
        let asked = Address::from_env()?;
        let first = match be_first(&args, &asked) {
            Ok(Some(first)) => first,
            Ok(None) => return Ok(None),
            Err(e) => bail!(e),
        };
        // Asked for nothing in particular, the app goes on where it was.
        let plain = args.session.is_none() && asked.host().is_none();
        let far = match asked.host() {
            Some(_) => Some(asked.clone()),
            // Where the user was last, unless they want something else.
            None if args.session.is_none() => servers::remembered().last(),
            None => None,
        };
        let start = match far {
            Some(at) => window::Start::Far(at, args.session.clone()),
            None => {
                settings::prepare(&asked);
                let session = session::open(&asked, args.session.as_deref())?;
                window::Start::Session(asked, session.id)
            }
        };
        Ok(Some((args, start, plain, first)))
    };
    let (args, start, plain, first) = match start() {
        Ok(Some(s)) => s,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ottertty-app: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    // GPUI reports its troubles here too, such as notifications the system refuses.
    // It also warns about every installed font without Latin letters, which "Choose Font…" goes through.
    let filter = tracing_subscriber::EnvFilter::try_from_env("OTTERTTY_LOG").unwrap_or_else(|_| {
        "warn,gpui_platform_macos::system_notifications=info,gpui::text_system=error,\
         gpui_platform_apple::text_system=error"
            .into()
    });
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    application().run(move |cx: &mut App| {
        rows::add_icons(cx);
        ask::install(cx);
        let problems = settings::load(cx);
        moves::follow_system(cx);
        for p in &problems {
            eprintln!("ottertty-app: config.lua: {p}");
        }
        let shared = cx.global_mut::<settings::Settings>();
        (shared.keys, shared.stats) = (args.keys, args.stats);
        logins::serve(cx);
        ports::close_at_quit(cx);
        cx.on_action(|_: &menu::Quit, cx| cx.quit());
        let mut opening = vec![];
        let mut before = windows::begin(cx);
        // The window in front is the one opened last.
        let asked = before.iter().position(|(s, _)| !plain && *s == start);
        if let Some(i) = asked {
            let window = before.remove(i);
            before.push(window);
        }
        for (start, place) in before {
            let first = opening.is_empty();
            opening.push(windows::open(start, Some(&place), problems.clone(), first, cx));
        }
        if opening.is_empty() || (!plain && asked.is_none()) {
            let first = opening.is_empty();
            opening.push(windows::open(start, None, problems, first, cx));
        }
        if args.shot.is_none() {
            cx.activate(true);
        }
        if let Some(first) = first {
            windows::take_requests(first, cx);
        }
        cx.on_system_notification_response(move |response, cx| {
            cx.activate(true);
            windows::reveal(response.tag.to_string(), cx);
        });
        cx.spawn(async move |cx| {
            let mut window = None;
            for opened in opening {
                match opened.await {
                    Ok(w) => window = window.or(Some(w)),
                    Err(e) => eprintln!("ottertty-app: can't open a window: {e:#}"),
                }
            }
            let Some(window) = window else { std::process::exit(1) };
            if let Some(file) = args.shot {
                cx.background_executor().timer(args.after).await;
                for press in args.press {
                    // "2/cmd-t" goes to the second window.
                    let (at, what) =
                        press.split_once('/').and_then(|(n, w)| Some((n.parse().ok()?, w))).unwrap_or((1, &press));
                    let to = cx.update(|cx| windows::handles(cx).get(at - 1).copied()).unwrap_or(window.into());
                    // Not through the view, which the key press itself has to change.
                    let _ = cx.update_window(to, |_, window, cx| crate::press(what, window, cx));
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                }
                // Terminals connect when they are first drawn, and then need a moment.
                for _ in 0..2 {
                    for (i, w) in cx.update(|cx| windows::handles(cx)).into_iter().enumerate() {
                        let file = if i == 0 { file.clone() } else { file.with_extension(format!("{}.png", i + 1)) };
                        let _ = cx.update_window(w, |_, window, cx| shoot(window, cx, &file));
                    }
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                }
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    ExitCode::SUCCESS
}

#[cfg(feature = "shot")]
fn shoot(window: &mut Window, cx: &mut App, file: &std::path::Path) {
    // The system doesn't draw windows that are covered by others.
    window.refresh();
    window.draw(cx).clear(cx);
    if let Err(e) = window.render_to_image().and_then(|i| Ok(i.save(file)?)) {
        eprintln!("ottertty-app: {e:#}");
    }
}

#[cfg(not(feature = "shot"))]
fn shoot(_: &mut Window, _: &mut App, _: &std::path::Path) {}

/// Presses a shortcut, or types the text after "text:".
fn press(what: &str, window: &mut Window, cx: &mut App) {
    // cmd-hover:X,Y only moves the mouse there.
    if let Some((x, y)) = what.strip_prefix("cmd-hover:").and_then(|at| at.split_once(',')) {
        let position = point(px(x.parse().unwrap_or(0.)), px(y.parse().unwrap_or(0.)));
        window.draw(cx).clear(cx);
        let modifiers = Modifiers { platform: true, ..Modifiers::default() };
        window.dispatch_event(MouseMoveEvent { position, pressed_button: None, modifiers }.to_platform_input(), cx);
        return;
    }
    // click:X,Y or cmd-click:X,Y in points from the top left.
    let (cmd, what) = what.strip_prefix("cmd-click:").map_or((false, what), |_| (true, &what[4..]));
    if let Some((x, y)) = what.strip_prefix("click:").and_then(|at| at.split_once(',')) {
        let position = point(px(x.parse().unwrap_or(0.)), px(y.parse().unwrap_or(0.)));
        // A window nobody sees isn't drawn by itself, and a click goes to what was drawn last.
        window.draw(cx).clear(cx);
        let modifiers = Modifiers { platform: cmd, ..Modifiers::default() };
        let (button, click_count) = (MouseButton::Left, 1);
        window.dispatch_event(MouseMoveEvent { position, pressed_button: None, modifiers }.to_platform_input(), cx);
        let down = MouseDownEvent { button, position, modifiers, click_count, first_mouse: false };
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(MouseUpEvent { button, position, modifiers, click_count }.to_platform_input(), cx);
        return;
    }
    // drag:X,Y,X,Y from one point to another. With hold: the button stays down.
    let hold = what.starts_with("hold:");
    if let Some(at) = what.strip_prefix("drag:").or(what.strip_prefix("hold:")) {
        let n: Vec<Pixels> = at.split(',').filter_map(|n| n.parse().ok().map(px)).collect();
        let &[x, y, to_x, to_y] = n.as_slice() else { return };
        let (from, to, button) = (point(x, y), point(to_x, to_y), MouseButton::Left);
        let none = Modifiers::default();
        window.draw(cx).clear(cx);
        let down = MouseDownEvent { button, position: from, modifiers: none, click_count: 1, first_mouse: false };
        window.dispatch_event(down.to_platform_input(), cx);
        for position in [from + (to - from) * 0.5, to, to] {
            let moved = MouseMoveEvent { position, pressed_button: Some(button), modifiers: none };
            window.dispatch_event(moved.to_platform_input(), cx);
            window.draw(cx).clear(cx);
        }
        if hold {
            return;
        }
        let up = MouseUpEvent { button, position: to, modifiers: none, click_count: 1 };
        window.dispatch_event(up.to_platform_input(), cx);
        return;
    }
    // drop:FILE in the middle of the window.
    if let Some(file) = what.strip_prefix("drop:") {
        window.draw(cx).clear(cx);
        let size = window.viewport_size();
        let position = point(size.width / 2., size.height / 2.);
        let paths = ExternalPaths([PathBuf::from(file)].into_iter().collect());
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }), cx);
        window.draw(cx).clear(cx);
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit { position }), cx);
        return;
    }
    let keys = match what.strip_prefix("text:") {
        Some(text) => text.chars().map(|c| if c == ' ' { "space".into() } else { c.to_string() }).collect(),
        None => vec![what.to_owned()],
    };
    for mut key in keys.iter().filter_map(|k| menu::stroke(k)) {
        if what.starts_with("text:") {
            key.key_char = Some(if key.key == "space" { " ".into() } else { key.key.clone() });
        }
        window.dispatch_keystroke(key, cx);
    }
}
