//! The servers a window shows sessions of: the one on this computer, and those on others.
use crate::{
    logins,
    menu::{ConnectHost, ForgetHost, RenameHost},
    palette::{Item, Make, Outcome, Palette},
    ports, session,
    settings::{self, Settings},
    window::{Naming, Pick, WindowView, waker},
    windows,
};
use futures::StreamExt;
use gpui::*;
use ottertty_client::{
    Address, Error, Status, Workspace,
    hosts::{self, Hosts},
    inbox::{self, Entry, Inbox},
    install, sessions,
};
use ottertty_proto::api::SessionInfo;
use ottertty_server::paths;
use std::{collections::HashMap, path::PathBuf, time::Duration};

/// How long to wait before connecting again. A server here is back in a moment. Another
/// computer can be off for days, and every try starts an ssh.
const HERE: Duration = Duration::from_millis(500);
pub(crate) const FAR: std::ops::RangeInclusive<u64> = 2..=30;

/// How long the reason stays when another computer can't be reached. It can be long.
const REASON: Duration = Duration::from_secs(12);

pub(crate) struct Server {
    pub address: Address,
    /// Its sessions and their statuses. After a loss, what was there last.
    pub inbox: Option<Inbox>,
    /// Whether the inbox is up to date.
    pub live: bool,
    /// Why it isn't, unless there is just no server.
    pub trouble: Option<String>,
    /// Whether the trouble is that ottertty has to be installed there.
    pub missing: bool,
    listen: Task<()>,
    /// Wakes up for a note that has to wait.
    pub note_timer: Task<()>,
}

impl Server {
    pub fn new(address: Address) -> Self {
        let (listen, note_timer) = (Task::ready(()), Task::ready(()));
        Server { address, inbox: None, live: false, trouble: None, missing: false, listen, note_timer }
    }
}

/// What the user calls the computers. Every window shows it.
#[derive(Default)]
struct Names(Hosts);

impl Global for Names {}

pub(crate) fn load_names(cx: &mut App) {
    cx.set_global(Names(remembered()));
}

fn own_name(at: &Address, cx: &App) -> Option<String> {
    Some(cx.try_global::<Names>()?.0.name(at)?.to_owned())
}

/// A computer's name, else its address. None is this computer.
pub(crate) fn called(at: &Address, cx: &App) -> Option<String> {
    let host = at.host()?;
    Some(own_name(at, cx).unwrap_or_else(|| host.to_string()))
}

/// The same for where there is little room.
pub(crate) fn called_short(at: &Address, cx: &App) -> Option<String> {
    let host = at.host()?;
    Some(own_name(at, cx).unwrap_or_else(|| host.short().into()))
}

impl WindowView {
    pub(crate) fn server(&mut self, address: &Address) -> Option<&mut Server> {
        self.servers.iter_mut().find(|s| s.address == *address)
    }

    /// The server on this computer, which is always the first.
    pub(crate) fn local(&self) -> Address {
        self.servers[0].address.clone()
    }

    /// Listens to a server from now on, and connects again whenever the connection ends.
    pub(crate) fn listen(&mut self, address: &Address, window: &mut Window, cx: &mut Context<Self>) {
        let to = address.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let mut pause = *FAR.start();
            loop {
                let (wake, mut rx) = waker();
                let Ok(restore) = this.update(cx, |_, cx| cx.global::<Settings>().config.restore.clone()) else {
                    return;
                };
                let at = to.clone();
                let open = async move {
                    let inbox = Inbox::open(&at, wake)?;
                    // The one here was told when the settings were read.
                    if at.host().is_some() {
                        settings::tell(&at, restore);
                    }
                    Ok(inbox)
                };
                let opened: ottertty_client::Result<Inbox> = cx.background_executor().spawn(open).await;
                let connected = opened.is_ok();
                let kept = this.update(cx, |this, cx| {
                    let Some(s) = this.server(&to) else { return false };
                    s.live = connected;
                    s.missing = matches!(opened, Err(Error::NotInstalled(_) | Error::TooOld(_)));
                    match opened {
                        Ok(inbox) => (s.inbox, s.trouble) = (Some(inbox), None),
                        Err(Error::NoServer) => (s.inbox, s.trouble) = (None, None),
                        Err(_) if logins::is_needed(&to) => {
                            s.trouble = Some("Not logged in. Click here to log in.".into());
                        }
                        Err(e) => s.trouble = Some(format!("{e:#}")),
                    }
                    cx.notify();
                    true
                });
                if !kept.unwrap_or(false) {
                    return;
                }
                if connected {
                    pause = *FAR.start();
                    while rx.next().await.is_some() {
                        if this.update_in(cx, |this, window, cx| this.take_statuses(&to, window, cx)).is_err() {
                            return;
                        }
                    }
                    let _ = this.update(cx, |this, cx| {
                        let replaced = this.replacing.as_ref() == Some(&to);
                        if let Some(s) = this.server(&to) {
                            (s.live, s.trouble) = (false, (!replaced).then(|| "The connection is lost.".into()));
                        }
                        cx.notify();
                    });
                }
                if to.host().is_none() {
                    cx.background_executor().timer(HERE).await;
                } else {
                    cx.background_executor().timer(Duration::from_secs(pause)).await;
                    pause = (pause * 2).min(*FAR.end());
                }
            }
        });
        if let Some(s) = self.server(address) {
            s.listen = task;
        }
    }

    /// What the programs on all computers say. What is out of date doesn't count.
    pub(crate) fn entries(&self) -> Vec<&Entry> {
        inbox::merge(self.servers.iter().filter(|s| s.live).filter_map(|s| s.inbox.as_ref()))
    }

    /// The sessions on all computers that can be reached, in the order of the sidebar.
    pub(crate) fn sessions(&self) -> Vec<(Address, SessionInfo)> {
        let live = self.servers.iter().filter(|s| s.live);
        live.flat_map(|s| s.inbox.iter().flat_map(|i| &i.sessions).map(|i| (s.address.clone(), i.clone()))).collect()
    }

    /// The place in the palette of every session's color.
    pub(crate) fn places(&self) -> HashMap<String, usize> {
        sessions::colors(self.servers.iter().filter_map(|s| s.inbox.as_ref()).flat_map(|i| &i.sessions))
    }

    /// Where a pane is. IDs are random, so one server alone has it.
    pub(crate) fn server_of(&self, pane: &str) -> Address {
        let all = self.servers.iter();
        let mut has = all.filter(|s| s.inbox.iter().flat_map(|i| &i.sessions).any(|s| s.panes().any(|p| p.id == pane)));
        has.next().map_or_else(|| self.here.clone(), |s| s.address.clone())
    }

    /// The computer of the shown session, if it isn't this one.
    pub(crate) fn host(&self, cx: &App) -> Option<String> {
        called(&self.here, cx)
    }

    /// Asks for the name of the shown session's computer, or first which one is meant.
    pub(crate) fn rename_host(&mut self, _: &RenameHost, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let hosts: Vec<_> = self.servers.iter().map(|s| s.address.clone()).filter(|a| a.host().is_some()).collect();
        match hosts.as_slice() {
            [] => self.say("There is no other computer.".into(), cx),
            [only] => self.ask_host_name(only, window, cx),
            _ if self.here.host().is_some() => self.ask_host_name(&self.here.clone(), window, cx),
            _ => {
                let item = |at: &Address| {
                    Some(Item { title: called(at, cx)?, note: String::new(), value: Pick::NameHost(at.clone()) })
                };
                let items = hosts.iter().filter_map(item).collect();
                self.ask("Rename which host", String::new(), Some(items), None, window, cx);
            }
        }
    }

    pub(crate) fn ask_host_name(&mut self, at: &Address, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = at.host() else { return };
        let prompt = format!("Name for {host}; empty for its address");
        self.ask(prompt, own_name(at, cx).unwrap_or_default(), None, Some(Naming::Host(at.clone())), window, cx);
    }

    pub(crate) fn name_host(&mut self, at: Address, name: &str, cx: &mut Context<Self>) {
        cx.default_global::<Names>().0.rename(&at, name);
        let name = name.to_owned();
        self.remember(move |h| h.rename(&at, &name), cx);
        // The titles of the windows say it too.
        windows::each(None, cx, |v, window, cx| v.sync(window, cx));
    }

    /// Asks which computer to connect to: one that ssh knows, or any other by its name.
    pub(crate) fn connect_host(&mut self, _: &ConnectHost, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let known = hosts::from_ssh_config().into_iter().filter_map(|name| {
            let address = hosts::parse(&name).ok()?;
            let new = self.servers.iter().all(|s| s.address != address);
            new.then(|| Item { title: name, note: "~/.ssh/config".into(), value: Pick::Host(address) })
        });
        let known = known.collect();
        let typed = |text: &str| {
            let address = hosts::parse(text).ok()?;
            Some(Item {
                title: format!("Connect to {}", address.host()?),
                note: "ssh".into(),
                value: Pick::Host(address),
            })
        };
        self.ask_or_typed(
            "Computer to reach over ssh: user@address, or a name from ~/.ssh/config",
            known,
            typed,
            window,
            cx,
        );
    }

    /// Opens the palette with a list, or anything else that `typed` understands.
    pub(crate) fn ask_or_typed(
        &mut self,
        prompt: impl Into<SharedString>,
        items: Vec<Item<Pick>>,
        typed: Make<Pick>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let look = settings::appearance(window, cx);
        let colors = (crate::rows::color(look.foreground), crate::rows::color(look.background));
        let prompt = prompt.into();
        let palette = cx.new(|cx| Palette::new(prompt, String::new(), Some(items), colors, 0, cx).or_typed(typed));
        let done = cx.subscribe_in(&palette, window, |this, _, outcome: &Outcome<Pick>, window, cx| {
            if let Outcome::Moved(_) = outcome {
                return;
            }
            this.close_palette(window, cx);
            if let Outcome::Chosen(pick) = outcome {
                this.pick(pick.clone(), window, cx);
            }
        });
        self.palette = Some((palette, done));
        self.sync(window, cx);
    }

    /// Shows the session used last on that computer, or a new one, and keeps the computer.
    pub(crate) fn connect(&mut self, address: Address, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = address.host() else { return };
        logins::want(&address, window, cx);
        self.say_for(format!("Connecting to {host}…"), Duration::from_secs(60), cx);
        let at = address.clone();
        let find = cx.background_executor().spawn(async move { session::open(&at, None) });
        cx.spawn_in(window, async move |this, cx| {
            let found = find.await;
            let _ = this.update_in(cx, |this, window, cx| match found {
                Ok(s) => {
                    this.sidebar = true;
                    this.add_server(&address, window, cx);
                    this.show(&address, &s.id, window, cx);
                }
                Err(e @ (Error::NotInstalled(_) | Error::TooOld(_))) => this.offer_install(address, &e, window, cx),
                Err(e) => this.say_for(format!("{e:#}"), REASON, cx),
            });
        })
        .detach();
    }

    /// Asks whether to put ottertty on a computer that has none, does it, and connects.
    fn offer_install(&mut self, address: Address, why: &Error, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = address.host().cloned() else { return };
        self.message = None;
        let title = match why {
            Error::TooOld(_) => format!("Update ottertty on {host}?"),
            _ => format!("Install ottertty on {host}?"),
        };
        let detail = "One program goes to ~/.local/bin/ottertty there, over ssh. Nothing else is changed.";
        let answer = window.prompt(PromptLevel::Info, &title, Some(detail), &["Install", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            // Some megabytes can take minutes on a slow line.
            let text = format!("Installing ottertty on {host}…");
            let _ = this.update(cx, |this, cx| this.say_for(text, Duration::from_secs(3600), cx));
            let done = cx.background_executor().spawn(async move { install::install(&host, None) }).await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(_) => this.connect(address, window, cx),
                Err(e) => this.say_for(format!("{e:#}"), REASON, cx),
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn add_server(&mut self, address: &Address, window: &mut Window, cx: &mut Context<Self>) {
        if self.server(address).is_none() {
            self.servers.push(Server::new(address.clone()));
            self.listen(address, window, cx);
            // The other windows show the same computers.
            let address = address.clone();
            windows::each(Some(window.window_handle()), cx, move |v, window, cx| v.add_server(&address, window, cx));
        }
    }

    pub(crate) fn forget_host(&mut self, _: &ForgetHost, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let item = |s: &Server| {
            let title = called(&s.address, cx)?;
            Some(Item { title, note: "its sessions go on".into(), value: Pick::Forget(s.address.clone()) })
        };
        let items: Vec<_> = self.servers.iter().filter_map(item).collect();
        if items.is_empty() {
            return self.say("There is no other computer.".into(), cx);
        }
        self.ask("Remove which host from the window", String::new(), Some(items), None, window, cx);
    }

    /// Takes a computer out of the window. Nothing ends there.
    pub(crate) fn forget(&mut self, address: &Address, window: &mut Window, cx: &mut Context<Self>) {
        if address.host().is_none() {
            return;
        }
        ports::close_all(address, cx);
        cx.default_global::<Names>().0.forget(address);
        let other = address.clone();
        windows::each(Some(window.window_handle()), cx, move |v, _, cx| {
            if v.here != other {
                v.servers.retain(|s| s.address != other);
                cx.notify();
            }
        });
        self.servers.retain(|s| s.address != *address);
        let gone = address.clone();
        self.remember(move |h| h.forget(&gone), cx);
        if self.here == *address {
            self.go_home(window, cx);
        }
        cx.notify();
    }

    /// Shows the session used last on this computer, or a new one.
    pub(crate) fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let home = self.local();
        let at = home.clone();
        self.open(home, move || session::open(&at, None), "Can't start a session", window, cx);
    }

    /// Goes on with another session when the shown one has ended: one on the same computer if
    /// there is any, the one used last. Without any, the window closes.
    pub(crate) fn leave_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let closed = self.workspace.as_ref().map(|w| w.session.id.clone()).unwrap_or_default();
        // One that another window shows is in sight already.
        let elsewhere = windows::elsewhere(window, cx);
        let others = self.sessions().into_iter().filter(|(_, s)| s.id != closed && !elsewhere.contains(&s.id));
        match others.max_by_key(|(at, s)| (*at == self.here, s.used)) {
            Some((at, s)) => self.show(&at, &s.id, window, cx),
            None => window.remove_window(),
        }
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.workspace.as_ref().is_some_and(|w| Workspace::status(w) == Status::Closed)
    }

    /// Changes what is remembered about other computers, off the main thread.
    pub(crate) fn remember(&self, change: impl FnOnce(&mut Hosts) + Send + 'static, cx: &mut Context<Self>) {
        let Some(file) = file() else { return };
        let write = async move {
            if let Err(e) = Hosts::change(&file, change) {
                eprintln!("ottertty-app: can't remember the hosts: {e:#}");
            }
        };
        cx.background_executor().spawn(write).detach();
    }
}

fn file() -> Option<PathBuf> {
    paths::socket().ok().map(|s| paths::hosts_file(&s))
}

pub(crate) fn remembered() -> Hosts {
    file().map(|f| Hosts::load(&f)).unwrap_or_default()
}
