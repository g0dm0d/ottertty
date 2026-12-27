use clap::{Args, Parser, Subcommand, ValueEnum};
use ottertty_client::Address;
use ottertty_proto::api::{self, CaptureFormat};
use std::{path::PathBuf, time::Duration};

/// Terminal sessions that live in a background server.
#[derive(Parser)]
#[command(
    name = "ottertty",
    version,
    after_help = "Exit codes: 0 success, 1 failure, 2 bad usage, 3 target not found or ambiguous, 4 no server, 124 wait timed out."
)]
pub struct Cli {
    /// Print JSON
    #[arg(long, global = true)]
    pub json: bool,
    /// The server to talk to: ssh://[USER@]HOST[:PORT], or the path of a socket
    #[arg(short = 'S', long, global = true, value_name = "ADDRESS")]
    pub server: Option<Address>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Start a program in a new session
    New {
        label: Option<String>,
        #[command(flatten)]
        program: Program,
    },
    /// Start a program in a new tab, and print its pane
    Tab {
        #[command(flatten)]
        target: Target,
        #[arg(short, long)]
        label: Option<String>,
        /// Show the new tab
        #[arg(long)]
        focus: bool,
        #[command(flatten)]
        program: Program,
    },
    /// Start a program next to a pane, and print the new pane
    Split {
        side: Side,
        #[command(flatten)]
        target: Target,
        /// Focus the new pane
        #[arg(long)]
        focus: bool,
        #[command(flatten)]
        program: Program,
    },
    /// Run a command in a new pane, and print the pane or wait for the result
    #[command(
        after_help = "With --wait, the exit code is that of COMMAND. 125 means that it goes on, but the connection to it is lost."
    )]
    Run {
        #[command(flatten)]
        target: Target,
        /// Where the new pane goes
        #[arg(long, default_value = "down")]
        side: Side,
        /// Use a new tab instead of a split
        #[arg(long, conflicts_with = "side")]
        tab: bool,
        /// Wait for the command to end, print its output and close the pane
        #[arg(long)]
        wait: bool,
        /// Focus the new pane
        #[arg(long)]
        focus: bool,
        /// Type the command into the pane's shell, instead of opening a new pane
        #[arg(long, conflicts_with_all = ["tab", "side", "focus", "directory", "env", "keep_open", "in_shell"])]
        here: bool,
        #[command(flatten)]
        program: Program,
    },
    /// Focus a pane, or its neighbor on one side
    Focus {
        side: Option<Side>,
        #[command(flatten)]
        target: Target,
    },
    /// Move a pane; its program keeps running
    Move {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        to: Destination,
        /// Focus the pane in its new place
        #[arg(long)]
        focus: bool,
    },
    /// Trade the places of two panes
    Swap {
        /// With the neighbor on this side
        #[arg(required_unless_present = "with", conflicts_with = "with")]
        side: Option<Side>,
        #[arg(long, value_name = "PANE")]
        with: Option<String>,
        #[command(flatten)]
        target: Target,
    },
    /// Turn a tab's layout: panes side by side go one above another, and back
    Turn {
        #[command(flatten)]
        target: Target,
    },
    /// Move an edge of a pane
    Resize {
        /// Which edge
        side: Side,
        /// How far outwards, in percent of the tab; a negative number makes the pane smaller
        #[arg(default_value_t = 10, allow_negative_numbers = true, value_parser = clap::value_parser!(i32).range(-100..=100))]
        percent: i32,
        #[command(flatten)]
        target: Target,
    },
    /// Make a pane cover its whole tab, or end that
    Zoom {
        #[command(flatten)]
        target: Target,
        #[arg(long, conflicts_with = "off")]
        on: bool,
        #[arg(long)]
        off: bool,
    },
    /// Show a pane that floats over the others and takes the focus, or hide it, and print it
    #[command(
        after_help = "With COMMAND, this is about the floating pane that was opened with it. Without one, it is about the one used last."
    )]
    Float {
        #[command(flatten)]
        target: Target,
        /// Open another one
        #[arg(long, conflicts_with = "hide")]
        new: bool,
        /// Only hide it
        #[arg(long)]
        hide: bool,
        #[command(flatten)]
        program: Program,
    },
    /// Close a pane and end its program
    Close {
        #[command(flatten)]
        target: Target,
        /// Close the whole tab the pane is in
        #[arg(long)]
        tab: bool,
    },
    /// Open again what was closed last: a pane, a tab or a session, in its old place
    #[command(
        after_help = "Its history comes back. Agents go on with their conversation, and other programs are offered. The server remembers the last 20 until it is restarted."
    )]
    Reopen {
        /// An ID from --list
        id: Option<String>,
        /// Show what can be opened again, the newest first
        #[arg(long, conflicts_with = "id")]
        list: bool,
    },
    /// Print a script that lets a shell complete ottertty's commands
    #[command(
        after_help = "For zsh: ottertty completions zsh > ~/.zfunc/_ottertty, with ~/.zfunc in fpath.\nFor bash: add  source <(ottertty completions bash)  to ~/.bashrc.\nFor fish: ottertty completions fish > ~/.config/fish/completions/ottertty.fish"
    )]
    Completions { shell: clap_complete::Shell },
    /// Open a window on a session: the newest one by default, or a new one
    Open { session: Option<String> },
    /// List sessions
    Ls,
    /// Work in a git worktree with a branch and a tab of its own
    #[command(subcommand)]
    Worktree(Worktree),
    /// Find text in the panes of all sessions; capital letters don't matter
    Search {
        text: String,
        /// How many lines of each pane to show, the newest ones
        #[arg(short = 'n', long, default_value_t = 5)]
        lines: usize,
    },
    /// One line for every pane with a status
    Agents,
    /// Type text exactly as given; "-" reads standard input
    Send {
        #[command(flatten)]
        target: Target,
        #[arg(allow_hyphen_values = true)]
        text: String,
    },
    /// Press keys, such as enter, ctrl+c or shift+tab
    SendKey {
        #[command(flatten)]
        target: Target,
        #[arg(required = true)]
        keys: Vec<String>,
    },
    /// Print a pane's history and screen
    Capture {
        #[command(flatten)]
        target: Target,
        #[arg(long, value_enum, default_value_t)]
        format: Format,
        /// Join lines that the terminal wrapped
        #[arg(long)]
        unwrap: bool,
    },
    /// Say what the program in this pane is doing, for the tabs and the inbox
    Report {
        state: ReportState,
        #[command(flatten)]
        target: Target,
        #[arg(short, long, default_value = "")]
        message: String,
        /// What a blocked program needs
        #[arg(long)]
        kind: Option<BlockedKind>,
        /// In percent, while working or blocked
        #[arg(long, value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(0..=100))]
        progress: Option<u8>,
        /// One part of the work, such as deploy/eu
        #[arg(long, default_value = "")]
        id: String,
        /// The name of the program
        #[arg(long, default_value = "")]
        app: String,
        #[arg(long, default_value = "")]
        title: String,
    },
    /// Close sessions and end their programs
    Kill {
        #[arg(required = true, value_name = "SESSION")]
        sessions: Vec<String>,
    },
    /// Print events until interrupted
    Events {
        /// Only this session, until it closes
        #[arg(short, long)]
        session: Option<String>,
    },
    /// Wait until a pane's status is one of the states, and print it
    Wait {
        #[command(flatten)]
        target: Target,
        /// The states to wait for
        #[arg(
            long = "for",
            value_name = "STATE",
            value_delimiter = ',',
            value_enum,
            default_values_t = vec![WaitState::Done, WaitState::Error, WaitState::Blocked, WaitState::Idle]
        )]
        for_states: Vec<WaitState>,
        /// Wait for a change of the status, not one already there
        #[arg(long)]
        next: bool,
        /// Give up after this many seconds
        #[arg(long, value_name = "SECONDS", value_parser = seconds)]
        timeout: Option<Duration>,
    },
    /// Copy files and folders to the computer that -S names, or from it
    #[command(
        after_help = "Paths there have a colon in front and start at the home:\n  ottertty -S ssh://dev cp notes.md :work/\n  ottertty -S ssh://dev cp :work/result.csv ."
    )]
    Cp {
        #[arg(required = true, value_name = "FROM")]
        from: Vec<String>,
        #[arg(value_name = "TO")]
        to: String,
    },
    /// Lead ports here to ports on the computer that -S names, until interrupted
    #[command(after_help = "Without PORT, lists what listens there.")]
    Forward {
        /// The port there, or HERE:THERE. Without HERE it is the same one, or a free one
        #[arg(value_name = "PORT")]
        ports: Vec<String>,
    },
    /// Teach coding agents to use ottertty
    #[command(subcommand)]
    Skill(Skill),
    /// Called by agents' hooks when a session starts
    #[command(hide = true)]
    Hook,
    /// Asks in a restored pane whether to run its command again
    #[command(hide = true)]
    Offer {
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Run, inspect or stop the server
    #[command(subcommand)]
    Server(Server),
    /// Use the API directly
    #[command(subcommand)]
    Api(Api),
}

#[derive(Args)]
pub struct Program {
    /// Start in this directory instead of the current one
    #[arg(short = 'c', long, value_name = "DIR")]
    pub directory: Option<PathBuf>,
    /// Set a variable, or pass on one of yours
    #[arg(long, value_name = "NAME[=VALUE]")]
    pub env: Vec<String>,
    /// Keep the pane readable after the program ends
    #[arg(long)]
    pub keep_open: bool,
    /// The program to run; a login shell by default
    #[arg(last = true, value_name = "COMMAND")]
    pub command: Vec<String>,
    /// Run the command as a job of a login shell that stays afterwards
    #[arg(long)]
    pub in_shell: bool,
}

#[derive(Subcommand)]
pub enum Worktree {
    /// Add a worktree with a branch and a tab in it, and print the pane
    Add {
        name: String,
        /// The session for the tab; inside ottertty, the current pane's session
        #[arg(short, long)]
        session: Option<String>,
        /// Show the new tab
        #[arg(long)]
        focus: bool,
        /// The command to run in a shell that stays; a shell alone without it
        #[arg(last = true, value_name = "COMMAND")]
        command: Vec<String>,
    },
    /// Close the panes in a worktree and remove it; the branch stays
    Rm { name: String },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct Destination {
    #[arg(long, value_name = "PANE")]
    pub left_of: Option<String>,
    #[arg(long, value_name = "PANE")]
    pub right_of: Option<String>,
    #[arg(long, value_name = "PANE")]
    pub above: Option<String>,
    #[arg(long, value_name = "PANE")]
    pub below: Option<String>,
    /// Into a new tab of its session
    #[arg(long)]
    pub new_tab: bool,
    /// Into a new tab of another session
    #[arg(long, value_name = "SESSION")]
    pub to_session: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ReportState {
    Idle,
    Working,
    /// Finished; shown until someone looks at the pane
    Done,
    /// Failed; shown until someone looks at the pane
    Error,
    /// Can't go on without the user
    Blocked,
    /// Nothing to show any more
    Clear,
}

impl From<ReportState> for Option<api::State> {
    fn from(s: ReportState) -> Self {
        Some(match s {
            ReportState::Idle => api::State::Idle,
            ReportState::Working => api::State::Working,
            ReportState::Done => api::State::Done,
            ReportState::Error => api::State::Error,
            ReportState::Blocked => api::State::Blocked,
            ReportState::Clear => return None,
        })
    }
}

/// The states `wait` can wait for.
#[derive(Clone, Copy, ValueEnum)]
pub enum WaitState {
    Idle,
    Working,
    Done,
    Error,
    Blocked,
}

impl From<WaitState> for api::State {
    fn from(s: WaitState) -> Self {
        match s {
            WaitState::Idle => api::State::Idle,
            WaitState::Working => api::State::Working,
            WaitState::Done => api::State::Done,
            WaitState::Error => api::State::Error,
            WaitState::Blocked => api::State::Blocked,
        }
    }
}

#[derive(Subcommand)]
pub enum Skill {
    /// Install the skill, and a hook that tells agents where they run. Other hooks stay as they are
    Setup(Agents),
    /// Remove both
    Remove(Agents),
    /// Show for which agents they are installed
    Status,
    /// Print the guide for agents
    Show,
}

#[derive(Args)]
pub struct Agents {
    /// Only for this agent; by default for all that are found
    #[arg(long)]
    pub agent: Vec<Agent>,
    /// Show which files would change, and change nothing
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Agent {
    Claude,
    Codex,
    /// OpenCode, omp, Pi and others that read ~/.agents/skills. They get the skill only
    Others,
}

impl From<Agent> for ottertty_agents::Agent {
    fn from(a: Agent) -> Self {
        match a {
            Agent::Claude => ottertty_agents::Agent::Claude,
            Agent::Codex => ottertty_agents::Agent::Codex,
            Agent::Others => ottertty_agents::Agent::Others,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum BlockedKind {
    Permission,
    Question,
    Auth,
}

impl From<BlockedKind> for api::BlockedKind {
    fn from(k: BlockedKind) -> Self {
        match k {
            BlockedKind::Permission => api::BlockedKind::Permission,
            BlockedKind::Question => api::BlockedKind::Question,
            BlockedKind::Auth => api::BlockedKind::Auth,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl From<Side> for api::Side {
    fn from(s: Side) -> Self {
        match s {
            Side::Left => api::Side::Left,
            Side::Right => api::Side::Right,
            Side::Up => api::Side::Up,
            Side::Down => api::Side::Down,
        }
    }
}

/// The pane to act on. Inside ottertty, the current one by default.
#[derive(Args)]
pub struct Target {
    /// A pane ID or a unique prefix of one
    #[arg(short, long, conflicts_with = "session")]
    pub pane: Option<String>,
    /// A session ID, a label or a unique ID prefix
    #[arg(short, long)]
    pub session: Option<String>,
}

#[derive(Clone, Copy, Default, ValueEnum)]
pub enum Format {
    #[default]
    Text,
    /// With colors and styles, as escape sequences
    Vt,
    Html,
}

impl From<Format> for CaptureFormat {
    fn from(f: Format) -> Self {
        match f {
            Format::Text => CaptureFormat::Text,
            Format::Vt => CaptureFormat::Vt,
            Format::Html => CaptureFormat::Html,
        }
    }
}

#[derive(Subcommand)]
pub enum Server {
    /// Run a server in the foreground
    Run {
        /// The open file with the state of the server that was in this process before
        #[arg(long, hide = true)]
        take_over: Option<i32>,
    },
    /// Tell a running server whether this program can follow it
    #[command(hide = true)]
    TakeoverInfo,
    /// Connect standard input and output to the server, for clients that come through ssh
    #[command(hide = true)]
    Proxy {
        /// Start a server if there is none
        #[arg(long)]
        start: bool,
    },
    /// Show the running server
    Status,
    /// Put ottertty on the computer that -S names, in ~/.local/bin there
    Install {
        /// Send this program instead of the one that comes with ottertty
        #[arg(long)]
        program: Option<PathBuf>,
        /// Then let the server there follow, while its programs go on
        #[arg(long)]
        restart: bool,
    },
    /// Replace the server with this version of it, while programs go on
    Restart {
        /// End all programs, and restore the sessions as after a reboot
        #[arg(long, alias = "force")]
        end_programs: bool,
    },
    /// Stop the server. The next one restores the sessions
    Stop {
        /// Stop even if sessions exist, ending their programs
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
pub enum Api {
    /// List methods
    List,
    /// Print a method's JSON Schemas
    Describe { method: String },
    /// Call a method and print its result
    Call {
        method: String,
        /// Parameters as a JSON object
        params: Option<String>,
    },
}

fn seconds(text: &str) -> Result<Duration, String> {
    let n: f64 = text.parse().map_err(|_| "expected a number of seconds")?;
    Duration::try_from_secs_f64(n).map_err(|e| e.to_string())
}
