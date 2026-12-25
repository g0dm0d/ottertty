//! Ports of other computers that the window leads to ports here.
use crate::{
    dress::Colors,
    menu::ForwardPort,
    palette::Item,
    servers::{self, FAR},
    window::{Pick, WindowView},
};
use gpui::{prelude::FluentBuilder, *};
use ottertty_client::{
    Address, Host,
    forward::{self, Forward},
};
use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// How often to look whether a port still works.
const LOOK: Duration = Duration::from_secs(1);

pub(crate) struct Port {
    remote: u16,
    /// The port here, once it works. It stays the same after a loss.
    local: Option<u16>,
    works: bool,
    /// An address to open as soon as it works: what comes after the port, and the scheme.
    then: Option<String>,
    /// The ssh, while it works.
    held: Held,
    /// Opens it again after a loss.
    _keep: Task<()>,
}

fn lock(held: &Held) -> MutexGuard<'_, Option<Forward>> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Port {
    fn drop(&mut self) {
        *lock(&self.held) = None;
    }
}

/// Shared with the task that looks after it, which is not dropped in time when the app quits.
type Held = Arc<Mutex<Option<Forward>>>;

/// The ports of all computers. Every window shows them.
#[derive(Default)]
struct Ports(Vec<(Address, Port)>);

impl Global for Ports {}

fn port<'a>(at: &Address, remote: u16, cx: &'a mut App) -> Option<&'a mut Port> {
    let all = cx.default_global::<Ports>().0.iter_mut();
    all.filter(|(a, _)| a == at).map(|(_, p)| p).find(|p| p.remote == remote)
}

fn close(at: &Address, remote: u16, cx: &mut App) {
    cx.default_global::<Ports>().0.retain(|(a, p)| a != at || p.remote != remote);
    cx.refresh_windows();
}

/// Closes all ports when the app quits. One that uses a shared connection would stay open.
pub(crate) fn close_at_quit(cx: &mut App) {
    cx.on_app_quit(|cx| {
        cx.default_global::<Ports>().0.clear();
        async {}
    })
    .detach();
}

/// Closes every port of a computer.
pub(crate) fn close_all(at: &Address, cx: &mut App) {
    cx.default_global::<Ports>().0.retain(|(a, _)| a != at);
}

impl WindowView {
    /// Asks for a port of the shown session's computer, and offers those something listens on.
    pub(crate) fn forward_port(&mut self, _: &ForwardPort, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let Some(host) = self.here.host().cloned() else {
            return self.say("Ports here need no forwarding. Go to a session on another computer first.".into(), cx);
        };
        let prompt = format!(
            "Port on {}: 3000, or 8080:3000 for another one here",
            servers::called_short(&self.here, cx).unwrap_or_default()
        );
        self.ask_or_typed(prompt, vec![], typed, window, cx);
        let asked = self.palette.as_ref().map(|(p, _)| p.entity_id());
        let look = cx.background_executor().spawn(async move { forward::listening(&host) });
        cx.spawn(async move |this, cx| {
            // Without the list, the number can still be typed.
            let Ok(found) = look.await else { return };
            let _ = this.update(cx, |this, cx| {
                let Some((palette, _)) = this.palette.as_ref().filter(|(p, _)| Some(p.entity_id()) == asked) else {
                    return;
                };
                let item = |l: &forward::Listening| Item {
                    title: l.port.to_string(),
                    note: if l.own { "listening" } else { "listening, not yours" }.into(),
                    value: Pick::Port(None, l.port),
                };
                let items = found.iter().map(item).collect();
                palette.update(cx, |p, cx| p.add(items, cx));
            });
        })
        .detach();
    }

    /// Leads a port here to one on the shown session's computer until it is removed.
    pub(crate) fn add_port(&mut self, local: Option<u16>, remote: u16, then: Option<String>, cx: &mut Context<Self>) {
        let at = self.here.clone();
        let Some(host) = at.host().cloned() else { return };
        if let Some(p) = port(&at, remote, cx).filter(|p| local.is_none() || p.local == local) {
            match (p.works, p.local) {
                (true, Some(local)) => open(&then.unwrap_or_else(|| "http://\n".into()), local, cx),
                _ => p.then = then,
            }
            return;
        }
        // With another number here, it replaces the one there was.
        close(&at, remote, cx);
        let held = Held::default();
        let keep = keep(host, at.clone(), local, remote, held.clone(), cx.weak_entity());
        // Not a task of this window: the port outlives it.
        let _keep = App::spawn(cx, keep);
        cx.default_global::<Ports>().0.push((at, Port { remote, local, works: false, then, held, _keep }));
        self.sidebar = true;
        cx.refresh_windows();
    }

    /// Opens a link from a pane. One to the pane's own computer first needs a way there.
    pub(crate) fn follow_link(&mut self, url: &str, cx: &mut Context<Self>) {
        match forward::local_url(url).filter(|_| self.here.host().is_some()) {
            None => browse(url, cx),
            Some((port, path)) => {
                let scheme = url.split("://").next().unwrap_or("http");
                self.add_port(None, port, Some(format!("{scheme}://\n{path}")), cx);
            }
        }
    }

    /// The ports of a computer, below its sessions. A click opens one in the browser.
    pub(crate) fn port_rows(&self, at: &Address, colors: &Colors, cx: &mut Context<Self>) -> Vec<Div> {
        let fg = colors.fg;
        let row = |(remote, works, local): (u16, bool, Option<u16>)| {
            let name = match local {
                Some(l) if l != remote => format!("localhost:{l} → {remote}"),
                _ => format!("localhost:{remote}"),
            };
            let (here, gone) = (at.clone(), at.clone());
            div()
                .flex()
                .items_center()
                .px(px(8.))
                .py(px(3.))
                .text_size(px(11.))
                .text_color(fg.opacity(if works { 0.85 } else { 0.4 }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(&mut Port { works: true, local: Some(local), .. }) = port(&here, remote, cx) {
                            open("http://\n", local, cx);
                        }
                    }),
                )
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(name))
                .when(!works, |d| d.child("…"))
                .child(
                    div()
                        .id(SharedString::from(format!("close {at} {remote}")))
                        .flex_shrink_0()
                        .px_1()
                        .text_color(fg.opacity(0.4))
                        .hover(|d| d.text_color(fg))
                        .child("×")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |_, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                close(&gone, remote, cx);
                            }),
                        ),
                )
        };
        let Some(Ports(all)) = cx.try_global::<Ports>() else { return vec![] };
        let known: Vec<_> = all.iter().filter(|(a, _)| a == at).map(|(_, p)| (p.remote, p.works, p.local)).collect();
        known.into_iter().map(row).collect()
    }
}

/// What the text in the palette means.
fn typed(text: &str) -> Option<Item<Pick>> {
    let (local, remote) = forward::parse(text)?;
    let title = match local {
        Some(l) => format!("Forward port {remote} to {l} here"),
        None => format!("Forward port {remote}"),
    };
    Some(Item { title, note: String::new(), value: Pick::Port(local, remote) })
}

/// Opens a web page on a port here. A newline stands where the name and the port go.
fn open(url: &str, port: u16, cx: &App) {
    browse(&url.replacen('\n', &format!("localhost:{port}"), 1), cx);
}

/// Opens the port, and opens it again whenever the connection ends.
fn keep(
    host: Host,
    at: Address,
    wanted: Option<u16>,
    remote: u16,
    held: Held,
    asked: WeakEntity<WindowView>,
) -> impl AsyncFnOnce(&mut AsyncApp) + 'static {
    async move |cx| {
        let (mut local, mut pause, mut worked) = (wanted, *FAR.start(), false);
        loop {
            let (to, wanted) = (host.clone(), local);
            let opened = cx.background_executor().spawn(async move { Forward::open(&to, wanted, remote) }).await;
            let forward = match opened {
                Ok(f) => f,
                // The first time somebody waits for it. Later it's only the network.
                Err(e) if !worked => {
                    let _ = asked.update(cx, |view, cx| view.say(format!("{e:#}"), cx));
                    cx.update(|cx| close(&at, remote, cx));
                    return;
                }
                Err(_) => {
                    cx.background_executor().timer(Duration::from_secs(pause)).await;
                    pause = (pause * 2).min(*FAR.end());
                    continue;
                }
            };
            let here = forward.local;
            (local, pause, worked) = (Some(here), *FAR.start(), true);
            *lock(&held) = Some(forward);
            cx.update(|cx| {
                let Some(port) = port(&at, remote, cx) else { return };
                (port.local, port.works) = (local, true);
                if let Some(url) = port.then.take() {
                    open(&url, here, cx);
                }
                cx.refresh_windows();
            });
            while lock(&held).as_mut().is_some_and(|f| f.ended().is_none()) {
                cx.background_executor().timer(LOOK).await;
            }
            cx.update(|cx| {
                if let Some(p) = port(&at, remote, cx) {
                    p.works = false;
                }
                cx.refresh_windows();
            });
        }
    }
}

/// Opens a page in the browser. When a picture is taken, it is only named.
fn browse(url: &str, cx: &App) {
    if cfg!(feature = "shot") {
        eprintln!("ottertty-app: would open {url}");
    } else {
        cx.open_url(url);
    }
}
