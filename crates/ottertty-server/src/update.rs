//! Replacing the server while programs run: the hub's part.
use crate::{
    handover::{self, Handover, Screen},
    hub::{Hub, Msg},
    outbox::Reply,
    pane::{self, Cmd},
};
use anyhow::{Context, anyhow};
use ottertty_core::{Id, Kind};
use ottertty_proto::api::{ApiError, ErrorCode};
use ottertty_vt::SNAPSHOT_FORMAT;
use std::{
    collections::HashMap,
    os::fd::RawFd,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc::UnboundedReceiver, oneshot, watch},
    time::{sleep, timeout_at},
};

/// How long panes may take to stop. Programs wait for that long at most.
const HOLD: Duration = Duration::from_secs(2);
/// How long panes may take to write down their terminals.
const DESCRIBE: Duration = Duration::from_secs(10);
/// How long to try again while panes are being closed.
const PATIENCE: Duration = Duration::from_secs(8);

/// What the hub needs to pass the socket on.
pub struct Door {
    pub listener: RawFd,
    pub lock: RawFd,
    /// Whether new connections are taken. Meanwhile they wait in the socket.
    pub open: watch::Sender<bool>,
}

/// An update that is ready to happen.
pub struct Update {
    program: PathBuf,
    /// It reads other snapshots than we write.
    as_text: bool,
    until: Instant,
    reply: Reply,
}

enum Stopped {
    /// Something is just ending or starting. A moment later it works.
    Later,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Stopped {
    fn from(e: anyhow::Error) -> Self {
        Stopped::Failed(e)
    }
}

fn error(e: &anyhow::Error) -> ApiError {
    ApiError::new(ErrorCode::UpdateFailed, format!("the server goes on as it was: {e:#}"))
}

impl Hub {
    /// Does everything that takes long, while programs go on.
    pub(crate) fn prepare_update(&mut self, program: Option<String>, reply: Reply) {
        if std::mem::replace(&mut self.updating, true) {
            return reply.err(error(&anyhow!("another update is under way")));
        }
        let program = program.map(PathBuf::from).map_or_else(crate::own_program, Ok);
        // Saved first, so little is left to do later, and little is lost if all goes wrong.
        let saved: Vec<_> = self.panes.values().map(|p| ask(&p.handle, Cmd::Save)).collect();
        let (tx, store) = (self.tx.clone(), self.store.clone());
        tokio::spawn(async move {
            for s in saved {
                let _ = s.await;
            }
            let ready = tokio::task::spawn_blocking(move || {
                store.finish();
                let program = program?;
                if !program.is_absolute() {
                    return Err(anyhow!("{} is not an absolute path", program.display()));
                }
                handover::ask(&program).map(|info| (program, info.snapshot_format != SNAPSHOT_FORMAT))
            });
            let ready = ready.await.map_err(anyhow::Error::from).flatten();
            let _ = tx.send(match ready {
                Ok((program, as_text)) => {
                    Msg::Update(Update { program, as_text, until: Instant::now() + PATIENCE, reply })
                }
                Err(e) => {
                    reply.err(error(&e));
                    Msg::NoUpdate
                }
            });
        });
    }

    /// Returns if the update can't be done. Then everything goes on.
    pub(crate) async fn update(&mut self, update: Update, rx: &mut UnboundedReceiver<Msg>) {
        let start = Instant::now();
        self.door.open.send_replace(false);
        let Err(why) = self.hand_over(&update, rx).await;
        self.panes.values().for_each(|p| p.handle.send(Cmd::GoOn));
        self.door.open.send_replace(true);
        let why = match why {
            Stopped::Later if self.stopping => return,
            Stopped::Later if start < update.until => {
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    sleep(Duration::from_millis(50)).await;
                    let _ = tx.send(Msg::Update(update));
                });
                return;
            }
            Stopped::Later => anyhow!("a program is ending just now and takes long"),
            Stopped::Failed(e) => e,
        };
        self.updating = false;
        tracing::error!("the update failed: {why:#}");
        update.reply.err(error(&why));
    }

    async fn hand_over(
        &mut self,
        update: &Update,
        rx: &mut UnboundedReceiver<Msg>,
    ) -> Result<std::convert::Infallible, Stopped> {
        let start = Instant::now();
        // Threads of closed panes, whose programs are ending.
        if self.running != self.panes.len() {
            return Err(Stopped::Later);
        }
        let held = self.ask_all(|done| Cmd::Hold { whole: update.as_text, done }, HOLD).await?;
        // Now nothing comes from panes but what they said before.
        while let Ok(msg) = rx.try_recv() {
            self.handle(msg);
        }
        if self.changed(&held) {
            return Err(Stopped::Later);
        }
        let mut screens = self.ask_all(|to| Cmd::HandOver { as_text: update.as_text, to }, DESCRIBE).await?;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                // Typed just now, and the pane has said already what it holds.
                Msg::Input { client, stream, bytes, .. } => {
                    let pane = self.clients.get(&client).and_then(|c| c.streams.get(&stream));
                    if let Some(s) = pane.and_then(|p| screens.get_mut(p)) {
                        s.input.extend(bytes);
                    }
                }
                msg => self.handle(msg),
            }
        }
        if self.changed(&screens) {
            return Err(Stopped::Later);
        }

        let state = self.state();
        self.store.state(&state);
        for (_, id) in self.closed.drain(..) {
            self.store.forget(id);
        }
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || store.finish()).await.context("can't save")?;

        let handed = self.describe_all(screens, state);
        let file = handed.write(self.store.dir()).context("can't write the state")?;
        tracing::info!(program = %update.program.display(), held = ?start.elapsed(), as_text = update.as_text, "handing over");
        let e = handed.exec(&file, &update.program, &self.socket);
        Err(Stopped::Failed(anyhow!(e).context(format!("can't start {}", update.program.display()))))
    }

    /// Whether panes were opened or closed since these answered.
    fn changed<T>(&self, known: &HashMap<Id, T>) -> bool {
        self.stopping || self.running != self.panes.len() || !same(known, &self.panes)
    }

    async fn ask_all<T>(
        &self,
        cmd: impl Fn(oneshot::Sender<T>) -> Cmd,
        limit: Duration,
    ) -> Result<HashMap<Id, T>, Stopped> {
        let end = tokio::time::Instant::now() + limit;
        let waiting: Vec<_> = self.panes.iter().map(|(id, p)| (*id, ask(&p.handle, &cmd))).collect();
        let mut answers = HashMap::new();
        for (id, answer) in waiting {
            match timeout_at(end, answer).await {
                Ok(Ok(a)) => drop(answers.insert(id, a)),
                Ok(Err(_)) => return Err(Stopped::Later), // It is ending.
                Err(_) => return Err(anyhow!("pane {id} is too busy").into()),
            }
        }
        Ok(answers)
    }

    fn describe_all(&self, screens: HashMap<Id, Screen>, state: crate::store::State) -> Handover {
        let mut handed = Handover::new(self.door.listener, self.door.lock, state);
        handed.appearance.clone_from(&self.appearance_params);
        handed.seq = self.seq;
        for (id, screen) in screens {
            let p = &self.panes[&id];
            let pane = handover::Pane {
                pid: p.handle.pid(),
                pty: p.handle.pty().map(|f| std::os::fd::AsRawFd::as_raw_fd(&f)),
                keep_open: p.keep_open,
                exit: p.exit.clone(),
                shown: p.handle.fallback(),
                program: p.program.clone(),
                token: p.token.clone(),
                offered: p.offered,
                records: p.records.clone(),
                resumes: p.resumes.clone(),
                shell: p.shell.as_ref().map(|s| (s.info.clone(), s.directory.clone())),
                screen,
            };
            handed.panes.insert(id.to_string(), pane);
        }
        handed
    }

    /// Goes on with the panes of the server that was in this process before.
    pub fn take_over(&mut self, mut handed: Handover) {
        self.model = handed.state.model();
        self.set_settings(handed.state.settings.clone());
        self.seq = handed.seq;
        if let Some(p) = handed.appearance.take() {
            self.set_appearance(p);
        }
        for (name, p) in std::mem::take(&mut handed.panes) {
            let Some((id, saved)) = Id::parse(Kind::Pane, &name).zip(handed.state.panes.remove(&name)) else {
                tracing::error!(pane = name, "a pane was handed over that isn't in the layout");
                continue;
            };
            if let Err(e) = self.take_over_pane(id, p, saved) {
                tracing::error!(pane = name, "can't take over a pane: {e:#}");
            }
        }
        for id in self.model.sessions().iter().flat_map(ottertty_core::Session::panes).collect::<Vec<_>>() {
            if !self.panes.contains_key(&id) {
                self.model.remove_pane(id);
            }
        }
        tracing::info!(panes = self.panes.len(), "took over");
    }
}

fn same<A, B>(a: &HashMap<Id, A>, b: &HashMap<Id, B>) -> bool {
    a.len() == b.len() && a.keys().all(|k| b.contains_key(k))
}

fn ask<T>(pane: &pane::Handle, cmd: impl FnOnce(oneshot::Sender<T>) -> Cmd) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    pane.send(cmd(tx));
    rx
}
