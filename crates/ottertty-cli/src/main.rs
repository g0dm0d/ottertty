mod agents;
mod args;
mod offer;

use args::{Api, Cli, Command, Destination, Server, Target, Worktree};
use clap::Parser;
use ottertty_client::{
    Address, Client, Error, Host, address, closed,
    copy::{self, Place},
    forward::{self, Forward},
    inbox,
    running::{self, Request},
    search, sessions, worktree,
};
use ottertty_proto::api::{self, *};
use ottertty_server::paths;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    fmt::Write as _,
    io::{self, IsTerminal, Read, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{ExitCode, Stdio},
    time::{Duration, Instant},
};

enum Failure {
    /// Nobody reads our output any more, as in `capture | head`. Not an error.
    OutputClosed,
    Usage(String),
    /// The program we waited for ended with this code. There is nothing to report.
    Exit(u8),
    /// `wait` ran out of time.
    TimedOut,
    /// The command goes on, but nobody can tell any more how it ends.
    Lost(String),
    Client(Error),
}

impl<E: Into<Error>> From<E> for Failure {
    fn from(e: E) -> Self {
        Failure::Client(e.into())
    }
}

pub(crate) type Result<T = (), E = Failure> = std::result::Result<T, E>;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    let (code, status, message) = match run(cli) {
        Ok(()) | Err(Failure::OutputClosed) => return ExitCode::SUCCESS,
        Err(Failure::Exit(code)) => return ExitCode::from(code),
        Err(Failure::Usage(m)) => ("usage".into(), 2, m),
        Err(Failure::Lost(m)) => ("lost".into(), 125, m),
        Err(Failure::TimedOut) => ("timeout".into(), 124, "timed out".into()),
        Err(Failure::Client(e)) => {
            let (code, status) = match &e {
                Error::Api(a) => {
                    let status = if matches!(a.code, ErrorCode::NotFound | ErrorCode::Ambiguous) { 3 } else { 1 };
                    (serde_json::to_value(a.code).unwrap_or_default().as_str().unwrap_or("internal").to_owned(), status)
                }
                Error::NoServer => ("no_server".into(), 4),
                Error::NotInstalled(_) => ("not_installed".into(), 1),
                _ => ("failed".into(), 1),
            };
            let mut message = e.to_string();
            if let Error::NotInstalled(host) | Error::TooOld(host) = &e {
                message += &format!("; to put it there: ottertty -S ssh://{host} server install");
            }
            (code, status, message)
        }
    };
    let _ = if json {
        writeln!(io::stderr(), "{}", json!({"error": {"code": code, "message": message}}))
    } else {
        writeln!(io::stderr(), "ottertty: {message}")
    };
    ExitCode::from(status)
}

fn print(bytes: &[u8]) -> Result {
    let mut out = io::stdout().lock();
    out.write_all(bytes).and_then(|_| out.flush()).map_err(output)
}

fn output(e: io::Error) -> Failure {
    match e.kind() {
        io::ErrorKind::BrokenPipe => Failure::OutputClosed,
        _ => Failure::Client(Error::Io(e)),
    }
}

fn print_json(value: &impl Serialize) -> Result {
    print(format!("{}\n", serde_json::to_string(value).expect("results serialize")).as_bytes())
}

fn run(cli: Cli) -> Result {
    let json = cli.json;
    // The pane we may be in belongs to the server around us, not to one that was named.
    let inside = cli.server.is_none().then(|| env::var("OTTERTTY_PANE").ok().filter(|p| !p.is_empty())).flatten();
    let resolve = |t| resolve(t, inside.clone());
    let named = cli.server.is_some();
    let server = match cli.server {
        Some(a) => a,
        None => Address::from_env()?,
    };
    let connect = || Client::connect_or_start(&server);
    let to_run = |p| to_run(p, &server);
    match cli.command {
        Command::New { label, program } => {
            let Program { directory, env, command, in_shell, keep_open } = to_run(program)?;
            let params = CreateParams { label, directory, env, command, in_shell, keep_open, ..Default::default() };
            let session: SessionInfo = connect()?.call(Call::SessionCreate(params))?;
            if json {
                return print_json(&session);
            }
            let label = session.label.map(|l| format!("  {l}")).unwrap_or_default();
            print(format!("{}{label}\n", session.id).as_bytes())
        }
        Command::Tab { target, label, focus, program } => {
            let (mut c, target, program) = (connect()?, resolve(target)?, to_run(program)?);
            let session = place(&mut c, target)?.session;
            show(json, &c.call(Call::TabCreate(CreateTabParams { session, label, program, focus }))?)
        }
        Command::Split { side, target, focus, program } => {
            let params = SplitParams { target: resolve(target)?, side: side.into(), program: to_run(program)?, focus };
            show(json, &connect()?.call(Call::PaneSplit(params))?)
        }
        Command::Float { target, new, hide, program } => {
            let (target, program) = (resolve(target)?, to_run(program)?);
            let params = FloatParams { target, program, new, shown: hide.then_some(false) };
            show(json, &connect()?.call(Call::PaneFloat(params))?)
        }
        Command::Run { target, wait, here: true, program, .. } => {
            let target = resolve(target)?;
            if program.command.is_empty() {
                return Err(Failure::Usage("no command: put it after --, as in: ottertty run --here -- make".into()));
            }
            run_here(&mut connect()?, target, &program.command, wait, json)
        }
        Command::Run { target, side, tab, wait, focus, here: false, program } => {
            let target = resolve(target)?;
            let mut program = to_run(program)?;
            if program.command.is_empty() {
                return Err(Failure::Usage("no command: put it after --, as in: ottertty run -- make".into()));
            }
            let keep = program.keep_open;
            // The result has to outlive the program until it's read.
            program.keep_open |= wait;
            let mut c = connect()?;
            if wait {
                // Before the program starts, so its end can't be missed.
                c.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams::default()))?;
            }
            let at: PanePlace = if tab {
                let session = place(&mut c, target)?.session;
                c.call(Call::TabCreate(CreateTabParams { session, label: None, program, focus }))?
            } else {
                c.call(Call::PaneSplit(SplitParams { target, side: side.into(), program, focus }))?
            };
            if wait { finish(c, &server, at, keep, json) } else { show(json, &at) }
        }
        Command::Focus { side, target } => {
            let params = FocusParams { target: resolve(target)?, side: side.map(Into::into) };
            show(json, &connect()?.call(Call::PaneFocus(params))?)
        }
        Command::Move { target, to, focus } => {
            let (mut c, target) = (connect()?, resolve(target)?);
            let Destination { left_of, right_of, above, below, new_tab, to_session } = to;
            let sides = [(left_of, Side::Left), (right_of, Side::Right), (above, Side::Up), (below, Side::Down)];
            let (beside, side) = sides.into_iter().find_map(|(p, s)| Some((p?, s))).unzip();
            let new_tab_in = if new_tab { Some(place(&mut c, target.clone())?.session) } else { to_session };
            show(json, &c.call(Call::PaneMove(MovePaneParams { target, beside, side, new_tab_in, focus }))?)
        }
        Command::Swap { side, with, target } => {
            let params = SwapParams { target: resolve(target)?, with, side: side.map(Into::into) };
            show(json, &connect()?.call(Call::PaneSwap(params))?)
        }
        Command::Turn { target } => {
            connect()?.call::<Empty>(Call::PaneTurn(PaneParams { target: resolve(target)? }))?;
            done(json)
        }
        Command::Resize { side, percent, target } => {
            let params = GrowParams { target: resolve(target)?, side: side.into(), percent };
            connect()?.call::<Empty>(Call::PaneGrow(params))?;
            done(json)
        }
        Command::Completions { shell } => {
            let mut script = vec![];
            clap_complete::generate(shell, &mut <Cli as clap::CommandFactory>::command(), "ottertty", &mut script);
            print(&script)
        }
        Command::Zoom { target, on, off } => {
            let zoomed = (on || off).then_some(on);
            connect()?.call::<Empty>(Call::PaneZoom(ZoomParams { target: resolve(target)?, zoomed }))?;
            done(json)
        }
        Command::Close { target, tab } => {
            let (mut c, target) = (connect()?, resolve(target)?);
            let call = if tab {
                Call::TabClose(TabParams { tab: place(&mut c, target)?.tab })
            } else {
                Call::PaneClose(PaneParams { target })
            };
            c.call::<Empty>(call)?;
            done(json)
        }
        Command::Reopen { list: true, .. } => {
            let found: ClosedInfos = connect()?.call(Call::ClosedList(Empty {}))?;
            if json {
                return print_json(&found);
            }
            let home = env::home_dir().filter(|_| server.host().is_none());
            let row = |c: &ClosedInfo| [c.id.clone(), closed::name(c, home.as_deref()), closed::note(c)];
            print(columns(&found.closed.iter().map(row).collect::<Vec<_>>()).as_bytes())
        }
        Command::Reopen { id, .. } => show(json, &connect()?.call(Call::ClosedReopen(ReopenParams { id }))?),
        Command::Open { session } => {
            // A typo is reported here, where the user looks, and not by the window.
            let session = match session {
                Some(session) => Some(connect()?.call::<SessionInfo>(Call::SessionGet(SessionParams { session }))?.id),
                None => None,
            };
            if server.host().is_some() {
                // The window can't ask for a password or tell this terminal what went wrong.
                connect()?;
            }
            // An app that runs already gets another window. It knows this computer's socket.
            let home = match &server {
                Address::Local(socket) => socket.clone(),
                Address::Ssh(_) => paths::socket().map_err(Error::Other)?,
            };
            match running::ask(&home, &Request::new(&server, session.clone())) {
                Some(asked) => asked.map_err(Error::Other)?,
                None => open_window(session, named.then_some(&server))?,
            }
            done(json)
        }
        Command::Ls => {
            let list: SessionList = connect()?.call(Call::SessionList(Empty {}))?;
            if json { print_json(&list) } else { print(table(&list.sessions).as_bytes()) }
        }
        Command::Worktree(Worktree::Add { name, session, focus, command }) => {
            local(&server)?;
            let mut c = connect()?;
            // The session comes first, so that a wrong one leaves no worktree behind.
            let session = place(&mut c, resolve(Target { pane: None, session })?)?.session;
            worktree_add(&mut c, json, session, focus, &name, command)
        }
        Command::Worktree(Worktree::Rm { name }) => {
            local(&server)?;
            let mut c = connect()?;
            worktree_rm(&mut c, json, &name)
        }
        Command::Search { text, lines } => {
            let hits = search::everywhere(&mut connect()?, &text, lines)?;
            if json {
                return print_json(&json!({"panes": hits}));
            }
            let mut out = String::new();
            for h in &hits {
                let _ = writeln!(out, "{}  {}  {}  {}", h.pane, h.session_name, h.command, count(h.total));
                h.lines.iter().rev().for_each(|l| out.extend(["    ", l, "\n"]));
            }
            print(out.as_bytes())
        }
        Command::Agents => {
            let list: SessionList = connect()?.call(Call::SessionList(Empty {}))?;
            if json {
                let agents: Vec<_> = with_status(&list.sessions)
                    .map(|(s, p, st)| AgentEntry {
                        pane: p.id.clone(),
                        session: s.id.clone(),
                        session_name: sessions::name(s),
                        directory: p.directory.clone(),
                        status: st.clone(),
                    })
                    .collect();
                return print_json(&json!({"agents": agents}));
            }
            let rows: Vec<Vec<String>> = with_status(&list.sessions)
                .map(|(s, p, st)| {
                    vec![p.id.clone(), sessions::name(s), status(st), inbox::app(p, st), st.message.clone()]
                })
                .collect();
            print(columns(&rows).as_bytes())
        }
        Command::Send { target, text } => {
            let target = resolve(target)?;
            let mut c = connect()?;
            if text == "-" {
                send_stream(&mut c, target, io::stdin().lock())?;
            } else if text.len() > 64 << 10 {
                send_stream(&mut c, target, text.as_bytes())?;
            } else {
                c.call::<Empty>(Call::PaneWrite(WriteParams { target, text }))?;
            }
            done(json)
        }
        Command::SendKey { target, keys } => {
            let target = resolve(target)?;
            connect()?.call::<Empty>(Call::PaneSendKey(SendKeyParams { target, keys }))?;
            done(json)
        }
        Command::Capture { target, format, unwrap } => {
            let call = Call::PaneCapture(CaptureParams { target: resolve(target)?, format: format.into(), unwrap });
            let mut c = connect()?;
            if json {
                let mut all = vec![];
                let info: StreamInfo = c.capture(call, |b| all.write_all(b)).map_err(output)??;
                return print_json(&json!({"pane": info.pane, "text": String::from_utf8_lossy(&all)}));
            }
            let mut out = io::stdout().lock();
            let mut last = b'\n';
            let result = c.capture::<StreamInfo>(call, |b| {
                last = *b.last().unwrap_or(&last);
                out.write_all(b)
            });
            result.map_err(output)??;
            let end: &[u8] = if last == b'\n' { b"" } else { b"\n" };
            out.write_all(end).and_then(|_| out.flush()).map_err(output)
        }
        Command::Report { state, target, message, kind, progress, id, app, title } => {
            let params = ReportParams {
                target: resolve(target)?,
                state: state.into(),
                kind: kind.map(Into::into),
                progress,
                id,
                app,
                title,
                message,
                // SAFETY: a plain call without arguments.
                caller_group: Some(unsafe { libc::getpgrp() }),
            };
            connect()?.call::<Empty>(Call::PaneReport(params))?;
            done(json)
        }
        Command::Kill { sessions } => {
            let mut c = connect()?;
            // All targets are looked up first, so a typo closes nothing.
            let mut ids = vec![];
            for session in sessions {
                let info: SessionInfo = c.call(Call::SessionGet(SessionParams { session }))?;
                if !ids.contains(&info.id) {
                    ids.push(info.id);
                }
            }
            for session in ids {
                match c.call::<Empty>(Call::SessionClose(SessionParams { session })) {
                    // It ended by itself in the meantime.
                    Err(Error::Api(e)) if e.code == ErrorCode::NotFound => {}
                    other => {
                        other?;
                    }
                }
            }
            done(json)
        }
        Command::Events { session } => {
            let mut c = connect()?;
            let one = session.is_some();
            c.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams { session }))?;
            loop {
                let event = c.event()?;
                if json {
                    print_json(&event)?
                } else {
                    print(describe(&event).as_bytes())?
                }
                if one && event.kind == EventKind::SessionClosed {
                    return Ok(());
                }
            }
        }
        Command::Wait { target, for_states, next, timeout } => {
            let target = resolve(target)?;
            let states: Vec<State> = for_states.into_iter().map(State::from).collect();
            wait(connect()?, &server, target, &states, next, timeout, json)
        }
        Command::Skill(command) => {
            local(&server)?;
            agents::skill(command, json)
        }
        Command::Hook => agents::hook(&paths::socket()?),
        Command::Offer { command } => Err(offer::run(&command).into()),
        Command::Server(Server::TakeoverInfo) => print(format!("{}\n", ottertty_server::takeover_info()).as_bytes()),
        Command::Server(Server::Run { take_over }) => {
            let filter = tracing_subscriber::EnvFilter::try_from_env("OTTERTTY_LOG").unwrap_or_else(|_| "info".into());
            let ansi = io::stderr().is_terminal();
            tracing_subscriber::fmt().with_env_filter(filter).with_writer(io::stderr).with_ansi(ansi).init();
            #[cfg(target_os = "macos")]
            ottertty_server::responsible::take();
            Ok(ottertty_server::run(&local(&server)?, take_over)?)
        }
        Command::Server(Server::Proxy { start }) => {
            let socket = local(&server)?;
            if start {
                Client::connect_or_start(&socket)?;
            }
            let stream = std::os::unix::net::UnixStream::connect(&socket).map_err(|e| match e.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Error::NoServer,
                _ => Error::Io(e),
            })?;
            Ok(address::proxy(stream)?)
        }
        Command::Server(Server::Status) => {
            let s: api::ServerStatus = Client::connect(&server)?.call(Call::ServerStatus(Empty {}))?;
            if json {
                return print_json(&s);
            }
            let text = format!(
                "version   {}\npid       {}\nsocket    {}\nuptime    {} s\nsessions  {}\nclients   {}\n",
                s.version, s.pid, s.socket, s.uptime_seconds, s.sessions, s.clients
            );
            print(text.as_bytes())
        }
        Command::Cp { from, to } => {
            let from: Vec<_> = from.iter().map(|p| Place::parse(p)).collect();
            copy::copy(&far(&server, "cp")?, &from, &Place::parse(&to), true)?;
            done(json)
        }
        Command::Forward { ports } => forward_ports(&far(&server, "forward")?, &ports, json),
        Command::Server(Server::Install { program, restart }) => {
            let host = &far(&server, "server install")?;
            let version = ottertty_client::install::install(host, program.as_deref())?;
            if restart {
                match replace_server(&server) {
                    Err(Failure::Client(Error::NoServer)) => {}
                    r => r?,
                }
            }
            if json {
                return print_json(&serde_json::json!({ "version": version }));
            }
            print(format!("{version} is installed on {host}\n").as_bytes())
        }
        Command::Server(Server::Restart { end_programs: true }) => {
            ottertty_client::end_and_restart(&server)?;
            done(json)
        }
        Command::Server(Server::Restart { end_programs: false }) => {
            replace_server(&server)?;
            done(json)
        }
        Command::Server(Server::Stop { force }) => {
            let mut c = Client::connect(&server)?;
            c.call::<Empty>(Call::ServerStop(StopParams { force, restart: false, program: None }))?;
            // The connection closes once every program has ended.
            while c.frame().is_ok() {}
            done(json)
        }
        Command::Api(Api::List) => {
            let list: MethodList = connect()?.call(Call::ApiList(Empty {}))?;
            if json {
                return print_json(&list);
            }
            let line = |m: &MethodSummary| format!("{:<18}  {}\n", m.name, m.description);
            print(list.methods.iter().map(line).collect::<String>().as_bytes())
        }
        Command::Api(Api::Describe { method }) => {
            let d: MethodDescription = connect()?.call(Call::ApiDescribe(DescribeParams { method }))?;
            if json {
                return print_json(&d);
            }
            print(format!("{}\n", serde_json::to_string_pretty(&d).expect("schemas serialize")).as_bytes())
        }
        Command::Api(Api::Call { method, params }) => {
            let params = params.map(|p| serde_json::from_str::<Value>(&p)).transpose();
            let params = params.map_err(|e| Failure::Usage(format!("PARAMS is not JSON: {e}")))?;
            print_json(&connect()?.call_raw(&method, params.unwrap_or(Value::Null))?)
        }
    }
}

fn done(json: bool) -> Result {
    if json { print_json(&json!({})) } else { Ok(()) }
}

/// Prints a new or changed pane: its ID, or where it is as JSON.
fn show(json: bool, at: &PanePlace) -> Result {
    if json { print_json(at) } else { print(format!("{}\n", at.pane).as_bytes()) }
}

fn place(c: &mut Client, target: api::Target) -> Result<PanePlace> {
    Ok(c.call(Call::PaneGet(PaneParams { target }))?)
}

/// Adds a worktree and opens a tab in it, labeled with its name. When the tab doesn't
/// open, the worktree goes away again; the branch stays, for it may have existed before.
fn worktree_add(c: &mut Client, json: bool, session: String, focus: bool, name: &str, command: Vec<String>) -> Result {
    let from = env::current_dir().map_err(Error::Io)?;
    let wt = worktree::add(&from, name)?;
    let in_shell = !command.is_empty();
    let program = Program {
        directory: Some(wt.directory.to_string_lossy().into_owned()),
        env: BTreeMap::new(),
        command,
        in_shell,
        keep_open: false,
    };
    let tab: PanePlace =
        match c.call(Call::TabCreate(CreateTabParams { session, label: Some(name.into()), program, focus })) {
            Ok(at) => at,
            Err(e) => {
                let _ = worktree::remove(&from, name);
                return Err(e.into());
            }
        };
    if json {
        print_json(&json!({"pane": tab.pane, "directory": wt.directory, "branch": wt.branch}))
    } else {
        print(format!("{}\n", tab.pane).as_bytes())
    }
}

/// Closes the panes in a worktree and removes it. Work that is not committed ends the
/// command before any pane closes; the branch stays.
fn worktree_rm(c: &mut Client, json: bool, name: &str) -> Result {
    let from = env::current_dir().map_err(Error::Io)?;
    let wt = worktree::find(&from, name)?;
    let root = wt.directory.canonicalize().unwrap_or_else(|_| wt.directory.clone());
    // It would close its own pane before the work is done.
    if from.canonicalize().is_ok_and(|d| d.starts_with(&root)) {
        return Err(Failure::Client(Error::Other(anyhow::anyhow!("run this outside of the worktree"))));
    }
    let dirty = worktree::changes(&wt)?;
    if !dirty.is_empty() {
        let lines = dirty.iter().map(|line| format!("  {line}")).collect::<Vec<_>>().join("\n");
        let why = format!("the worktree {name} has changes that are not committed:\n{lines}");
        return Err(Failure::Client(Error::Other(anyhow::anyhow!(why))));
    }
    // The panes close first, so that nothing runs in the folder that is about to go.
    let list: SessionList = c.call(Call::SessionList(Empty {}))?;
    let in_worktree = |dir: &str| {
        let dir = Path::new(dir);
        dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()).starts_with(&root)
    };
    for session in &list.sessions {
        for tab in &session.tabs {
            for pane in &tab.panes {
                if in_worktree(&pane.directory) {
                    let target = api::Target { pane: Some(pane.id.clone()), session: None };
                    match c.call::<Empty>(Call::PaneClose(PaneParams { target })) {
                        // It ended by itself in the meantime.
                        Err(Error::Api(e)) if e.code == ErrorCode::NotFound => {}
                        other => {
                            other?;
                        }
                    }
                }
            }
        }
    }
    worktree::remove(&from, name)?;
    done(json)
}

/// The host, for what only makes sense with another computer.
fn far(server: &Address, command: &str) -> Result<Host> {
    let none = || Failure::Usage(format!("say which computer: ottertty -S ssh://HOST {command}"));
    server.host().cloned().ok_or_else(none)
}

/// Keeps ports open until it is interrupted or one of them is lost.
fn forward_ports(host: &Host, ports: &[String], json: bool) -> Result {
    if ports.is_empty() {
        let all = forward::listening(host)?;
        if json {
            let all: Vec<_> = all.iter().map(|l| json!({"port": l.port, "own": l.own})).collect();
            return print_json(&json!({ "ports": all }));
        }
        let line = |l: &forward::Listening| format!("{}{}\n", l.port, if l.own { "" } else { "  (not yours)" });
        return print(all.iter().map(line).collect::<String>().as_bytes());
    }
    let wrong = |p: &String| Failure::Usage(format!("{p:?} is not a port or HERE:THERE"));
    let ports: Vec<_> = ports.iter().map(|p| forward::parse(p).ok_or_else(|| wrong(p))).collect::<Result<_>>()?;
    let mut open = vec![];
    for (local, remote) in ports {
        let f = Forward::open(host, local, remote)?;
        if json {
            print_json(&json!({ "local": f.local, "remote": remote }))?;
        } else {
            print(format!("localhost:{} leads to port {remote} on {host}\n", f.local).as_bytes())?;
        }
        open.push(f);
    }
    loop {
        if let Some(why) = open.iter_mut().find_map(Forward::ended) {
            return Err(Failure::Client(Error::Other(anyhow::anyhow!("a port is lost: {why}"))));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The socket, for what only makes sense on this computer.
fn local(server: &Address) -> Result<PathBuf> {
    match server {
        Address::Local(p) => Ok(p.clone()),
        Address::Ssh(host) => Err(Failure::Usage(format!("this works only on this computer, not on {host}"))),
    }
}

fn to_run(p: args::Program, server: &Address) -> Result<Program> {
    let directory = match (server, p.directory) {
        // Our directory means nothing there. Without one, the server chooses.
        (Address::Ssh(_), None) => None,
        (Address::Ssh(host), Some(d)) if !d.is_absolute() => {
            return Err(Failure::Usage(format!("-c needs an absolute path on {host}")));
        }
        (Address::Ssh(_), Some(d)) => Some(d),
        (Address::Local(_), d) => {
            Some(std::path::absolute(d.unwrap_or(env::current_dir().map_err(Error::Io)?)).map_err(Error::Io)?)
        }
    };
    Ok(Program {
        directory: directory.map(|d| d.to_string_lossy().into_owned()),
        env: variables(p.env)?,
        command: p.command,
        in_shell: p.in_shell,
        keep_open: p.keep_open,
    })
}

/// Waits for a pane's program, prints what it wrote and ends with its exit code.
/// The client has to receive events since before the program started.
fn finish(mut c: Client, server: &Address, at: PanePlace, keep: bool, json: bool) -> Result {
    let target = api::Target { pane: Some(at.pane.clone()), session: None };
    let pid = c.call::<ProcessInfo>(Call::PaneProcess(PaneParams { target: target.clone() }))?.pid;
    let exit = loop {
        match c.event() {
            Ok(e) => match e.kind {
                EventKind::PaneExited { pane, exit } if pane == at.pane => break exit,
                EventKind::PaneClosed { pane } if pane == at.pane => {
                    return Err(Error::Other(anyhow::anyhow!("the pane was closed before its program ended")).into());
                }
                _ => {}
            },
            // Maybe the server was replaced. Then the program goes on, and so does this.
            Err(why) => {
                c = again(server).ok_or(why)?;
                match c.call::<ProcessInfo>(Call::PaneProcess(PaneParams { target: target.clone() })) {
                    Ok(p) if p.exit.is_some() => break p.exit.expect("just checked"),
                    Ok(p) if p.pid == pid => {}
                    _ => return Err(Error::Other(anyhow::anyhow!("the server ended, and the program too")).into()),
                }
            }
        }
    };
    let c = &mut c;
    let mut text = vec![];
    let params = CaptureParams { target: target.clone(), format: CaptureFormat::Text, unwrap: true };
    let info = c.capture::<StreamInfo>(Call::PaneCapture(params), |b| text.write_all(b)).map_err(output)??;
    if !keep {
        match c.call::<Empty>(Call::PaneClose(PaneParams { target })) {
            Err(Error::Api(e)) if e.code == ErrorCode::NotFound => {}
            other => {
                other?;
            }
        }
    }
    result(&at.pane, exit.code, &json!(exit), text, info.cut, json)
}

/// Connects and subscribes to a server that has just closed the connection, if it's back soon.
fn again(server: &Address) -> Option<Client> {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if let Ok(mut c) = Client::connect(server)
            && c.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams::default())).is_ok()
        {
            return Some(c);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Types a command into a shell that waits for one, and with `wait` ends like the command.
fn run_here(c: &mut Client, target: api::Target, command: &[String], wait: bool, json: bool) -> Result {
    let shell = c.call::<ProcessInfo>(Call::PaneProcess(PaneParams { target: target.clone() }))?.command;
    let params = RunLineParams { target, line: line(&shell, command) };
    if !wait {
        return show(json, &c.call(Call::PaneRunLine(params))?);
    }
    let mut text = vec![];
    let answer = c.capture(Call::PaneRunLineWait(params), |b| text.write_all(b)).map_err(output)?;
    let LineResult { pane, exit, cut, .. } = answer.map_err(|e| match e {
        // Which happens when the server is replaced.
        Error::Closed => Failure::Lost("the connection to the server is lost; the command may still run".into()),
        e => e.into(),
    })?;
    // Without a code the shell didn't run it, which is no success.
    result(&pane, exit.map_or(1, |e| u32::try_from(e).unwrap_or(1)), &json!({"code": exit}), text, cut, json)
}

/// A command as one would type it.
fn line(shell: &str, command: &[String]) -> String {
    // Words that would make the shell wait for more.
    const OPEN: [&str; 14] = [
        "if", "for", "while", "until", "case", "select", "function", "repeat", "foreach", "switch", "begin", "coproc",
        "then", "do",
    ];
    let word = |(i, w): (usize, &String)| {
        let plain = !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@,+%".contains(c));
        // zsh replaces =word by the path of a program.
        let special = w.starts_with('=') || i == 0 && OPEN.contains(&w.as_str());
        if plain && !special { w.clone() } else { ottertty_server::quote(shell, w) }
    };
    let line = command.iter().enumerate().map(word).collect::<Vec<_>>().join(" ");
    // fish knows its own words even in quotes.
    let own = ["if", "for", "while", "switch", "begin", "function", "case", "else", "end"];
    if shell == "fish" && own.contains(&command[0].as_str()) { format!("command {line}") } else { line }
}

/// Prints what a command wrote and ends with its exit code.
fn result(pane: &str, code: u32, exit: &serde_json::Value, mut text: Vec<u8>, cut: bool, json: bool) -> Result {
    if cut && !json {
        eprintln!("ottertty: the output was too long: only its end is here. Write it to a file to keep all of it.");
    }
    if json {
        print_json(&json!({"pane": pane, "exit": exit, "text": String::from_utf8_lossy(&text), "cut": cut}))?;
    } else {
        if text.last().is_some_and(|b| *b != b'\n') {
            text.push(b'\n');
        }
        print(&text)?;
    }
    // Only the lowest byte would survive, and a failure must not become a success.
    if code == 0 { Ok(()) } else { Err(Failure::Exit(u8::try_from(code).unwrap_or(1))) }
}

fn resolve(t: Target, inside: Option<String>) -> Result<api::Target> {
    if t.pane.is_some() || t.session.is_some() {
        return Ok(api::Target { pane: t.pane, session: t.session });
    }
    match inside {
        Some(p) => Ok(api::Target { pane: Some(p), session: None }),
        None => Err(Failure::Usage(
            "no target: use -s SESSION or -p PANE (only programs inside ottertty can omit it)".into(),
        )),
    }
}

/// Starts the window's program, which is next to this one, and lets go of it.
fn open_window(session: Option<String>, server: Option<&Address>) -> Result {
    let own = env::current_exe().and_then(|p| p.canonicalize()).map_err(Error::Io)?;
    let app = own.with_file_name("ottertty-app");
    let mut cmd = std::process::Command::new(&app);
    if let Some(s) = server {
        cmd.env(paths::SOCKET_ENV, s.to_string());
    }
    cmd.args(session).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own group, so that Ctrl+C in this terminal doesn't reach it.
    cmd.process_group(0);
    match cmd.spawn() {
        Ok(_) => Ok(()),
        Err(e) => Err(Error::Other(anyhow::anyhow!("can't start {}: {e}", app.display())).into()),
    }
}

fn variables(args: Vec<String>) -> Result<BTreeMap<String, String>> {
    let one = |a: String| match a.split_once('=') {
        Some((k, v)) => Ok((k.to_owned(), v.to_owned())),
        None => match env::var(&a) {
            Ok(v) => Ok((a, v)),
            Err(_) => Err(Failure::Usage(format!("{a} is not set; use --env {a}=VALUE"))),
        },
    };
    args.into_iter().map(one).collect()
}

fn send_stream(c: &mut Client, target: api::Target, mut from: impl Read) -> Result {
    let s: StreamInfo = c.call(Call::PaneOpenInput(PaneParams { target }))?;
    let mut buf = vec![0; 64 << 10];
    loop {
        match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => c.input(s.stream, &buf[..n])?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Failure::Client(Error::Io(e))),
        }
    }
    // Frames are handled in order, so an answer means the server has taken all the input.
    let target = api::Target { pane: Some(s.pane), session: None };
    c.call::<ProcessInfo>(Call::PaneProcess(PaneParams { target }))?;
    Ok(())
}

/// One line for a session with one pane. Otherwise its tabs and panes follow, and `*` marks
/// the current tab and the focused pane of each tab.
fn table(sessions: &[SessionInfo]) -> String {
    let home = env::var_os("HOME").map(PathBuf::from);
    let mut rows = vec![["ID", "LABEL", "COMMAND", "STATUS", "DIRECTORY"].map(String::from)];
    let program = |p: &PaneInfo| {
        let command = match &p.exit {
            Some(ExitInfo { signal: Some(s), .. }) => format!("{} ({s})", p.command),
            Some(e) => format!("{} (exit {})", p.command, e.code),
            None => p.command.clone(),
        };
        (command, p.status.as_ref().map(status).unwrap_or_default(), sessions::shorten(&p.directory, home.as_deref()))
    };
    let mark = |on: bool| if on { " *" } else { "" };
    for s in sessions {
        let label = s.label.clone().unwrap_or_default();
        let mut panes = s.panes();
        if let (Some(only), None) = (panes.next(), panes.next()) {
            let (command, status, directory) = program(only);
            rows.push([s.id.clone(), label, command, status, directory]);
            continue;
        }
        rows.push([s.id.clone(), label, String::new(), String::new(), String::new()]);
        for t in &s.tabs {
            let id = format!("  {}{}", t.id, mark(t.id == s.current_tab));
            rows.push([id, t.label.clone().unwrap_or_default(), String::new(), String::new(), String::new()]);
            for p in &t.panes {
                let (command, status, directory) = program(p);
                let id = format!("    {}{}", p.id, mark(p.id == t.active_pane));
                let place = if t.floats.contains(&p.id) { "floating" } else { "" };
                rows.push([id, place.into(), command, status, directory]);
            }
        }
    }
    columns(&rows)
}

/// The same columns in every row, aligned and separated by two spaces; each line is trimmed.
fn count(lines: usize) -> String {
    if lines == 1 { "1 line".into() } else { format!("{lines} lines") }
}

fn columns(rows: &[impl AsRef<[String]>]) -> String {
    let count = rows.first().map_or(0, |r| r.as_ref().len());
    let width = |i: usize| rows.iter().map(|r| r.as_ref()[i].chars().count()).max().unwrap_or(0);
    let widths: Vec<_> = (0..count).map(width).collect();
    let mut out = String::new();
    for r in rows {
        let line: Vec<_> = r.as_ref().iter().zip(&widths).map(|(c, w)| format!("{c:<w$}")).collect();
        out += line.join("  ").trim_end();
        out.push('\n');
    }
    out
}

/// Such as `working 40%`. The message is left to `--json`, as it can be long.
fn status(s: &StatusInfo) -> String {
    let state = match s.state {
        State::Idle => "idle",
        State::Working => "working",
        State::Done => "done",
        State::Error => "error",
        State::Blocked => "blocked",
    };
    s.progress.map_or(state.into(), |p| format!("{state} {p}%"))
}

/// `SEQ SESSION NAME field=value…`, with the event's fields as in JSON.
fn describe(event: &Event) -> String {
    let Ok(Value::Object(kind)) = serde_json::to_value(&event.kind) else { return String::new() };
    let mut line = format!("{} {} {}", event.seq, event.session, kind["event"].as_str().unwrap_or_default());
    for (k, v) in kind.iter().filter(|(k, _)| *k != "event") {
        line += &format!(" {k}={v}");
    }
    line + "\n"
}

/// One pane with a status, as `ottertty agents --json` prints it.
#[derive(Serialize)]
struct AgentEntry {
    pane: String,
    session: String,
    /// The session's name, as the window shows it.
    session_name: String,
    directory: String,
    status: StatusInfo,
}

/// Every pane with a status, in the order of sessions and tabs.
fn with_status(sessions: &[SessionInfo]) -> impl Iterator<Item = (&SessionInfo, &PaneInfo, &StatusInfo)> {
    sessions.iter().flat_map(|s| s.panes().filter_map(move |p| p.status.as_ref().map(|st| (s, p, st))))
}

/// Prints a status the way `ottertty ls` shows it, with its message, or the whole thing
/// as JSON.
fn show_status(json: bool, s: &StatusInfo) -> Result {
    if json {
        return print_json(s);
    }
    let mut line = status(s);
    if !s.message.is_empty() {
        line.push(' ');
        line.push_str(&s.message);
    }
    print(format!("{line}\n").as_bytes())
}

/// Waits until the pane's status is one of `states`, then prints it. With `next`, the
/// status it already has doesn't count, so that a wait begun right after a task was sent
/// ends at the answer to it.
fn wait(
    mut c: Client,
    server: &Address,
    target: api::Target,
    states: &[State],
    next: bool,
    timeout: Option<Duration>,
    json: bool,
) -> Result {
    let end = timeout.and_then(|t| Instant::now().checked_add(t));
    let mut found = wait_status(&mut c, target.clone(), states, next, end);
    // Maybe the server was replaced.
    while let Err(Failure::Client(Error::Closed)) = found
        && let Some(new) = again(server)
    {
        c = new;
        found = wait_status(&mut c, target.clone(), states, next, end);
    }
    match found {
        Ok(s) => show_status(json, &s),
        // A read gave up: the moment to end has come.
        Err(Failure::Client(Error::Io(e)))
            if end.is_some() && matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) =>
        {
            Err(Failure::TimedOut)
        }
        Err(e) => Err(e),
    }
}

fn wait_status(
    c: &mut Client,
    target: api::Target,
    states: &[State],
    next: bool,
    end: Option<Instant>,
) -> Result<StatusInfo> {
    let failed = |why: &str| Failure::Client(Error::Other(anyhow::anyhow!("{why}")));
    bound_read(c, end)?;
    let pane = place(c, target)?.pane;
    // Subscribed before the status is read, so that no change between the two is missed.
    c.call::<Subscribed>(Call::EventsSubscribe(SubscribeParams::default()))?;
    let list: SessionList = c.call(Call::SessionList(Empty {}))?;
    let now = list.sessions.iter().flat_map(|s| s.panes()).find(|p| p.id == pane);
    let now = now.ok_or_else(|| failed("the pane was closed"))?;
    if let Some(s) = now.status.as_ref().filter(|s| !next && states.contains(&s.state)) {
        return Ok(s.clone());
    }
    if now.exit.is_some() {
        return Err(failed("the program in the pane has ended"));
    }
    // Every status comes with an event, so also one that is there only for a moment, and a
    // second "done" with the same words.
    loop {
        bound_read(c, end)?;
        match c.event()?.kind {
            EventKind::PaneStatusChanged { pane: p, status: Some(s) } if p == pane && states.contains(&s.state) => {
                return Ok(s);
            }
            EventKind::PaneExited { pane: p, .. } if p == pane => {
                return Err(failed("the program in the pane has ended"));
            }
            EventKind::PaneClosed { pane: p } if p == pane => return Err(failed("the pane was closed")),
            _ => {}
        }
    }
}

/// Bounds the next read by what is left until `end`, so that the end is a fixed moment and
/// events of other panes don't move it.
fn bound_read(c: &mut Client, end: Option<Instant>) -> Result {
    let Some(end) = end else { return Ok(()) };
    let left = end.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Failure::TimedOut);
    }
    Ok(c.set_timeout(left)?)
}

/// Lets the installed version of the server follow the one that runs.
fn replace_server(server: &Address) -> Result<(), Failure> {
    match ottertty_client::update(server) {
        Err(Error::Api(e)) if e.code == ErrorCode::UnknownMethod => {
            let list: SessionList = Client::connect(server)?.call(Call::SessionList(Empty {}))?;
            let lost = ottertty_client::lost(&list);
            let lost: String = lost.into_iter().map(|(p, text)| format!("\n  {}  {text}", p.id)).collect();
            let lost = if lost.is_empty() { lost } else { format!(". These would not come back:{lost}") };
            let text = format!("{}. Once more it takes `server restart --end-programs`{lost}", e.message);
            Err(Failure::Client(ApiError::new(e.code, text).into()))
        }
        r => Ok(r?),
    }
}
