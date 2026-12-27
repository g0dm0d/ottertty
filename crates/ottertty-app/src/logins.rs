//! What ssh asks while it logs in to another computer: a password, a passphrase, or whether an
//! unknown computer is the right one.
//!
//! A question comes up only where it can't catch what the user types for something else: in the
//! window that is waiting for that computer, or where the user has just asked for it.
use crate::{
    palette::{Outcome, Palette},
    servers, settings,
    window::{Pick, WindowView},
    windows,
};
use futures::{
    StreamExt,
    channel::{mpsc, oneshot},
};
use gpui::*;
use ottertty_client::{
    Address,
    askpass::{self, Kind, Question},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// How long after a click a question still belongs to it. The network may be slow.
const WANTED: Duration = Duration::from_secs(120);
/// How often to look whether another question or list has gone.
const BUSY: Duration = Duration::from_millis(200);

/// Where and when the user has asked for a computer.
#[derive(Default)]
struct Wanted(HashMap<String, (AnyWindowHandle, Instant)>);

impl Global for Wanted {}

type Reply = oneshot::Sender<Option<String>>;

/// Answers ssh from now on.
pub fn serve(cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded::<(Question, Reply)>();
    let answer = move |q| {
        let (reply, answer) = oneshot::channel();
        tx.unbounded_send((q, reply)).ok()?;
        futures::executor::block_on(answer).ok().flatten()
    };
    if let Err(e) = std::env::current_exe().map_err(Into::into).and_then(|me| askpass::serve(me, answer)) {
        eprintln!("ottertty-app: can't ask for passwords: {e:#}");
        return;
    }
    cx.on_app_quit(|_| {
        askpass::stop();
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Some((question, reply)) = rx.next().await {
            cx.update(|cx| put(question, reply, cx));
        }
    })
    .detach();
}

/// The user wants this computer now, so ssh may ask.
pub(crate) fn want(at: &Address, window: &Window, cx: &mut App) {
    let Some(host) = at.host() else { return };
    askpass::allow(host);
    cx.default_global::<Wanted>().0.insert(host.to_string(), (window.window_handle(), Instant::now()));
}

/// Whether only the user can go on with this computer.
pub(crate) fn is_needed(at: &Address) -> bool {
    at.host().is_some_and(askpass::is_refused)
}

/// Puts a question to the user. Without a fitting window, nobody answers.
fn put(question: Question, reply: Reply, cx: &mut App) {
    let Ok(at) = format!("ssh://{}", question.host).parse::<Address>() else { return };
    let wanted = cx.try_global::<Wanted>().and_then(|w| w.0.get(&question.host));
    let wanted = wanted.filter(|(_, since)| since.elapsed() < WANTED).map(|(window, _)| *window);
    let views = windows::views(cx);
    let waiting = |(_, view): &&(AnyWindowHandle, WeakEntity<WindowView>)| {
        view.upgrade().is_some_and(|v| v.read(cx).waits_for(&at))
    };
    let found = views.iter().find(|(w, _)| Some(*w) == wanted).or_else(|| views.iter().find(waiting));
    let Some((window, view)) = found.cloned() else { return };
    cx.spawn(async move |cx| {
        loop {
            // One thing at a time, and never in the middle of something else.
            let busy = window.update(cx, |_, window, cx| {
                window.has_active_prompt() || view.upgrade().is_some_and(|v| v.read(cx).palette.is_some())
            });
            let Ok(busy) = busy else { return };
            if !busy {
                break;
            }
            cx.background_executor().timer(BUSY).await;
        }
        let _ = window.update(cx, |_, window, cx| view.update(cx, |v, cx| v.put(at, question, reply, window, cx)));
    })
    .detach();
}

impl WindowView {
    /// Whether this window has nothing to show until that computer is there.
    fn waits_for(&self, at: &Address) -> bool {
        self.here == *at && (self.workspace.is_none() || self.notice.is_some())
    }

    fn put(&mut self, at: Address, q: Question, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        let name = servers::called(&at, cx).unwrap_or_default();
        match q.kind {
            Kind::Notice => {
                self.say_for(format!("{name}: {}", q.text.trim()), Duration::from_secs(20), cx);
                let _ = reply.send(None);
            }
            Kind::Confirm => {
                let title = format!("Connect to {name}?");
                // The buttons ask what its last line does.
                let lines: Vec<_> = q.text.trim().lines().filter(|l| !l.contains("(yes/no")).collect();
                let detail = lines.join("\n");
                let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &["Connect", "Cancel"], cx);
                cx.spawn(async move |_, _| {
                    let yes = answer.await == Ok(0);
                    let _ = reply.send(yes.then(|| "yes".into()));
                })
                .detach();
            }
            Kind::Secret => {
                let look = settings::appearance(window, cx);
                let colors = (crate::rows::color(look.foreground), crate::rows::color(look.background));
                let text = q.text.trim().trim_end_matches(':').to_owned();
                let prompt = if q.again { format!("Wrong, once more: {text}") } else { text };
                let palette = cx.new(|cx| Palette::<Pick>::secret(prompt, colors, cx));
                // Dropped with the palette, however that goes away, and then ssh gives up.
                let mut reply = Some(reply);
                let done = cx.subscribe_in(&palette, window, move |this, _, outcome: &Outcome<Pick>, window, cx| {
                    if let (Outcome::Named(secret), Some(reply)) = (outcome, reply.take()) {
                        let _ = reply.send(Some(secret.clone()));
                    }
                    this.close_palette(window, cx);
                });
                let focus = palette.read(cx).focus.clone();
                self.palette = Some((palette, done));
                self.sync(window, cx);
                // Without a session there is nothing to sync, and nothing that gives it the focus.
                window.focus(&focus, cx);
                cx.notify();
            }
        }
    }
}
