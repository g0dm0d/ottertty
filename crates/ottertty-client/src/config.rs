//! The settings: a Lua file that fills in the table `ottertty`. A wrong value never stops
//! the app: that setting keeps its default. An error in the Lua code discards the whole file.
pub use crate::look::WindowLook;
use crate::{
    agents::{self, Agent},
    look::{Look, Rule, Tint, Ui},
    motion::Motion,
    theme,
};
pub use input::{Extent, LinkKey, MouseInput, Opening, Scrollbar, Shown, Styles};
use mlua::{Function, HookTriggers, Lua, Table, Value, Variadic, VmState};
use ottertty_proto::api::{Program, RestoreSettings, Side, TrustWord};
use ottertty_vt::{Appearance, CursorShape, Rgb};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io,
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

mod input;
mod looks;
mod motion;
mod widgets;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// None is the system's usual font for terminals.
    pub font_family: Option<String>,
    /// In points.
    pub font_size: f32,
    /// Fonts of their own for bold and italic text.
    pub styles: Styles,
    /// OpenType features and their values.
    pub features: Vec<(String, u32)>,
    /// Signs such as -> become one, if the font can do that.
    pub ligatures: bool,
    /// The space between lines, as a factor of the font size.
    pub line_height: f32,
    /// The least contrast between text and what is behind it. 1 leaves colors alone.
    pub contrast: f32,
    /// For when the system is dark, and when it is light.
    pub dark: Appearance,
    pub light: Appearance,
    /// The name of the look that `ui` and `window` come from.
    pub look: String,
    pub ui: Ui,
    pub window: WindowLook,
    /// How new windows open.
    pub opening: Opening,
    pub mouse: MouseInput,
    pub scrollbar: Scrollbar,
    /// The bell makes a sound.
    pub bell: bool,
    /// How single panes differ.
    pub rules: Vec<Rule>,
    pub motion: Motion,
    pub cursor: CursorLook,
    /// A color for the session chip and the focused pane; None is the session's color.
    pub accent: Option<Rgb>,
    pub tab_bar: TabBar,
    /// The sidebar is open at the start.
    pub sidebar: bool,
    /// The keys that open the shortcuts of the app that are several keys long. None: there are none.
    pub leader: Option<String>,
    /// After the first keys of a longer shortcut the window shows what can follow.
    pub key_hints: bool,
    /// Option works as Alt instead of typing symbols.
    pub option_as_alt: bool,
    /// The system tells about programs that need the user.
    pub notifications: bool,
    /// What a restart of the server brings back.
    pub restore: RestoreSettings,
    /// The agents that can be started from the window, and the command that starts each.
    pub agents: Vec<Agent>,
    /// The editor for the settings and for Review Changes, with its arguments. None leaves it to
    /// `$VISUAL` and `$EDITOR`, and the changes to git's pager.
    pub editor: Option<Vec<String>>,
    /// The words Review Changes runs instead.
    pub review: Option<Vec<String>>,
}

/// Uses the editor in its arguments, or vi on a computer that doesn't have it.
const EDITOR: &str = r#"command -v "$1" >/dev/null || set -- vi"#;

impl Config {
    /// The command that opens a file in the user's editor.
    pub fn edit(&self, file: &str) -> Vec<String> {
        let sh = |script: String| vec!["/bin/sh".into(), "-c".into(), script, file.into()];
        match &self.editor {
            None => sh(r#"exec ${VISUAL:-${EDITOR:-vi}} "$0""#.into()),
            Some(editor) => [sh(format!(r#"{EDITOR}; exec "$@" "$0""#)), editor.clone()].concat(),
        }
    }

    /// The command that opens a file in the user's editor at a line and a column. An editor that
    /// isn't known to have a way for that just opens the file.
    pub fn edit_at(&self, file: &str, line: Option<u32>, column: Option<u32>) -> Vec<String> {
        let Some(line) = line else { return self.edit(file) };
        let column = column.unwrap_or(1);
        let (choose, editor) = match &self.editor {
            None => ("set -- ${VISUAL:-${EDITOR:-vi}}", vec![]),
            Some(editor) => (EDITOR, editor.clone()),
        };
        let script = format!(
            r#"{choose}
case "${{1##*/}}" in
vim|nvim|gvim|mvim) set -- "$@" "+call cursor({line},{column})" "$0" ;;
vi|view) set -- "$@" "+{line}" "$0" ;;
nano) set -- "$@" "+{line},{column}" "$0" ;;
emacs|emacsclient|kak|micro) set -- "$@" "+{line}:{column}" "$0" ;;
code|code-insiders|codium|cursor|windsurf) set -- "$@" -g "$0:{line}:{column}" ;;
hx|helix|zed|subl) set -- "$@" "$0:{line}:{column}" ;;
*) set -- "$@" "$0" ;;
esac
exec "$@""#
        );
        [vec!["/bin/sh".into(), "-c".into(), script, file.into()], editor].concat()
    }

    /// The command for Review Changes, and whether its pane stays after it has ended.
    pub fn review(&self) -> (Vec<String>, bool) {
        let sh = |script: &str| vec!["/bin/sh".into(), "-c".into(), script.into()];
        match (&self.review, &self.editor) {
            (Some(review), _) => (review.clone(), true),
            (None, None) => (sh("git status --short; git --paginate diff HEAD"), true),
            (None, Some(editor)) => {
                // A file and not a pipe, since every editor can open one. Its name tells the language.
                let script = format!(
                    r#"dir=$(mktemp -d) || exit; trap 'rm -rf "$dir"' EXIT; file=$dir/changes.diff
{{ git -c color.status=false status --short && echo && git diff --no-color --no-ext-diff HEAD; }} >"$file"
if ! grep -q . "$file"; then echo "There are no changes to show. Enter closes this pane."; read -r _; exit; fi
{EDITOR}; "$@" "$file""#
                );
                ([sh(&script), vec!["sh".into()], editor.clone()].concat(), false)
            }
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            font_family: None,
            font_size: 13.,
            styles: Styles::default(),
            features: vec![],
            ligatures: true,
            line_height: 1.,
            contrast: 1.,
            dark: theme::MOCHA,
            light: theme::LATTE,
            look: "default".into(),
            ui: Ui::default(),
            window: WindowLook::default(),
            opening: Opening::default(),
            mouse: MouseInput::default(),
            scrollbar: Scrollbar::Auto,
            bell: true,
            rules: vec![],
            motion: Motion::default(),
            cursor: CursorLook::default(),
            accent: None,
            tab_bar: TabBar::Always,
            sidebar: false,
            leader: Some(LEADER.into()),
            key_hints: true,
            option_as_alt: false,
            notifications: true,
            restore: RestoreSettings::default(),
            agents: agents::known(),
            editor: None,
            review: None,
        }
    }
}

/// The cursor's look. None leaves it to the program in the pane.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CursorLook {
    pub shape: Option<CursorShape>,
    pub blink: Option<bool>,
}

/// When the bar of tabs shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabBar {
    Always,
    /// Hides the bar when there is one tab.
    Auto,
}

/// Programs in a terminal never see Cmd, and hardly any uses Ctrl+;, which few terminals can even send.
const LEADER: &str = if cfg!(target_os = "macos") { "cmd-;" } else { "ctrl-;" };

/// The font sizes that make sense, also when changed with the keyboard.
pub const FONT_SIZES: Range<f32> = 6. ..72.;

/// How long Lua code may run. The window waits for it.
const PATIENCE: Duration = Duration::from_secs(1);

/// What a rule about commands that may start by themselves consists of.
const RULE: &str = "a program's name, then words, ottertty.uuid or ottertty.any";

/// What a shortcut from the settings does.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// A command of the app, by name.
    Command(String),
    /// A function of the script, by number, and what to call it in the palette.
    Function(usize, Option<String>),
    /// Nothing: the key goes to the program.
    Nothing,
}

/// The focused pane, as functions in the settings see it.
#[derive(Clone, Debug, Default)]
pub struct Current {
    pub id: String,
    pub command: String,
    pub directory: String,
    pub title: String,
}

/// What a function in the settings asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Command(String),
    Split {
        side: Side,
        program: Program,
        focus: bool,
    },
    Tab {
        label: Option<String>,
        program: Program,
        focus: bool,
    },
    /// Shows or hides the floating pane with this program.
    Float(Program),
    /// Text to type into the focused pane.
    Send(String),
    /// Shows a pane, by its ID.
    Focus(String),
}

/// What the app knows and the settings refer to.
#[derive(Clone, Copy)]
pub struct Names<'a> {
    pub commands: &'a [&'a str],
    pub is_key: fn(&str) -> bool,
}

#[derive(Default)]
struct State {
    binds: Vec<(String, Job)>,
    groups: Vec<(String, String)>,
    trust: Vec<Vec<TrustWord>>,
    /// With their lines.
    rules: Vec<(String, Table)>,
    /// The calls of `curve` and `animate`: line, which one, name and value.
    motion: Vec<(String, &'static str, String, Value)>,
    functions: Vec<Function>,
    /// With their lines, if known.
    problems: Vec<String>,
    /// Set while a function runs.
    current: Option<Current>,
    effects: Vec<Effect>,
    deadline: Option<Instant>,
}

/// The settings as read from the file.
pub struct Loaded {
    pub config: Config,
    /// In the order of the file. Later ones replace earlier ones.
    pub binds: Vec<(String, Job)>,
    /// The first keys of longer shortcuts and what to call those that begin with them.
    pub groups: Vec<(String, String)>,
    pub problems: Vec<String>,
    /// The code failed, so nothing of the file was used.
    pub failed: bool,
    /// Every built-in theme and the ones the file defines, by name.
    pub themes: BTreeMap<String, Appearance>,
    /// The same for looks, with what the file changes about all of them.
    pub looks: BTreeMap<String, Look>,
    script: Option<Script>,
}

impl Default for Loaded {
    fn default() -> Self {
        Loaded {
            config: Config::default(),
            binds: vec![],
            groups: vec![],
            problems: vec![],
            failed: false,
            themes: built_in(),
            looks: crate::look::LOOKS
                .iter()
                .filter_map(|n| Some(((*n).to_owned(), crate::look::built_in(n)?)))
                .collect(),
            script: None,
        }
    }
}

/// Puts the leader's keys in place of the word "leader" at the start.
fn with_leader(keys: &str, leader: &str) -> String {
    match keys.strip_prefix("leader") {
        Some(rest) if rest.is_empty() || rest.starts_with(' ') => format!("{leader}{rest}"),
        _ => keys.into(),
    }
}

/// The built-in themes, by the name the settings use.
fn built_in() -> BTreeMap<String, Appearance> {
    theme::THEMES.iter().map(|(name, appearance)| ((*name).to_owned(), appearance.clone())).collect()
}

struct Script {
    lua: Lua,
    state: Rc<RefCell<State>>,
    /// The ready widgets.
    ready: Table,
}

/// `$XDG_CONFIG_HOME/ottertty/config.lua`, by default in `~/.config`.
pub fn path() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(dir.join("ottertty/config.lua"))
}

/// Changes whenever a Lua file next to the settings does, since they may load each other.
pub fn stamp() -> Vec<(PathBuf, Option<SystemTime>)> {
    let entries = path().and_then(|p| std::fs::read_dir(p.parent()?).ok()).into_iter().flatten().flatten();
    let lua = entries.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "lua"));
    // Follows links, as people keep their settings elsewhere.
    let mut all: Vec<_> = lua.map(|p| (p.clone(), p.metadata().and_then(|m| m.modified()).ok())).collect();
    all.sort();
    all
}

/// Reads the settings. Without a file there is nothing wrong.
pub fn load(names: Names) -> Loaded {
    let Some(path) = path() else { return empty(names) };
    match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text, path.parent(), names),
        Err(e) if e.kind() == io::ErrorKind::NotFound => empty(names),
        Err(e) => {
            Loaded { problems: vec![format!("can't read {}: {e}", path.display())], failed: true, ..empty(names) }
        }
    }
}

/// Runs the text of a settings file. `directory` is where `require` looks first.
pub fn parse(text: &str, directory: Option<&Path>, names: Names) -> Loaded {
    match run(text, directory, names) {
        Ok(loaded) => loaded,
        Err(e) => Loaded { problems: vec![message(&e)], failed: true, ..empty(names) },
    }
}

/// What there is without a file. The ready widgets still work.
fn empty(names: Names) -> Loaded {
    run("", None, names).unwrap_or_default()
}

fn run(text: &str, directory: Option<&Path>, names: Names) -> mlua::Result<Loaded> {
    let lua = Lua::new();
    let state = Rc::new(RefCell::new(State::default()));
    let (s, every) = (Rc::clone(&state), HookTriggers::new().every_nth_instruction(10_000));
    lua.set_hook(every, move |_, at| match s.borrow().deadline {
        Some(end) if Instant::now() > end => {
            let line = at.current_line().map(|l| format!("line {l}: ")).unwrap_or_default();
            Err(mlua::Error::runtime(format!("{line}the code ran for too long")))
        }
        _ => Ok(VmState::Continue),
    })?;
    if let Some(dir) = directory {
        let package: Table = lua.globals().get("package")?;
        let old: String = package.get("path")?;
        package.set("path", format!("{}/?.lua;{old}", dir.display()))?;
    }
    let api = api(&lua, &state, names)?;
    let ready = widgets::table(&lua, &api)?;
    api.set("widget", &ready)?;
    state.borrow_mut().deadline = Some(Instant::now() + PATIENCE);
    lua.load(text).set_name("@config.lua").exec()?;
    let mut r = Reader { problems: vec![] };
    let (mut config, themes) = r.config(&api)?;
    if let Some(keys) = config.leader.take_if(|k| !(names.is_key)(k)) {
        r.wrong("leader", &format!("\"{keys}\" is not a shortcut like \"ctrl-a\""));
        config.leader = Some(LEADER.into());
    }
    let looks;
    (config.look, looks) = r.looks(&api, &ready, &state)?;
    Look { ui: config.ui, window: config.window, motion: config.motion } = looks[&config.look].clone();
    let in_tables = r.problems.len();
    let rules = std::mem::take(&mut state.borrow_mut().rules);
    config.rules = rules.into_iter().filter_map(|(line, rule)| r.rule(&line, rule, &themes)).collect();
    config.restore.trust.append(&mut state.borrow_mut().trust);
    // The order of a table is not the order of the file.
    r.problems[..in_tables].sort();
    let mut problems = std::mem::take(&mut state.borrow_mut().problems);
    problems.extend(r.problems);
    // Only now is it known, as the file may set it after its shortcuts. Without one, these have no key.
    let leader = config.leader.as_deref();
    let known = |keys: &String| leader.is_some() || with_leader(keys, "") == *keys;
    let whole = |keys: String| with_leader(&keys, leader.unwrap_or_default());
    let binds = std::mem::take(&mut state.borrow_mut().binds);
    let binds = binds.into_iter().filter(|(k, _)| known(k)).map(|(k, job)| (whole(k), job)).collect();
    let groups = std::mem::take(&mut state.borrow_mut().groups);
    let groups = groups.into_iter().filter(|(k, _)| known(k)).map(|(k, name)| (whole(k), name)).collect();
    Ok(Loaded {
        config,
        binds,
        groups,
        problems,
        failed: false,
        themes,
        looks,
        script: Some(Script { lua, state, ready }),
    })
}

/// The table `ottertty`. Settings are plain fields in it.
fn api(lua: &Lua, state: &Rc<RefCell<State>>, names: Names) -> mlua::Result<Table> {
    let api = lua.create_table()?;
    for section in ["font", "theme", "themes", "looks", "window", "cursor", "mouse", "agents"] {
        api.set(section, lua.create_table()?)?;
    }
    api.set("ui", looks::tables(lua)?)?;
    looks::functions(lua, &api, state)?;
    motion::functions(lua, &api, state)?;
    let commands: Vec<String> = names.commands.iter().map(|c| (*c).to_owned()).collect();
    // Any leader will do to see whether the rest is right.
    let is_key = move |keys: &str| (names.is_key)(&with_leader(keys, "ctrl-a"));
    let known = move |name: &str| {
        let found = commands.iter().any(|c| c == name);
        found.then_some(()).ok_or_else(|| format!("there is no command \"{name}\""))
    };

    let (s, k) = (Rc::clone(state), known.clone());
    api.set(
        "bind",
        lua.create_function(move |lua, (key, to, label): (String, Value, Option<String>)| {
            let mut s = s.borrow_mut();
            let job = match to {
                _ if !is_key(&key) => Err(format!("\"{key}\" is not a shortcut like \"cmd-shift-d\"")),
                Value::Function(f) => {
                    s.functions.push(f);
                    Ok(Job::Function(s.functions.len() - 1, label))
                }
                Value::String(name) => {
                    let name = name.to_string_lossy();
                    k(&name).map(|()| Job::Command(name))
                }
                _ => Err("expected a command's name or a function".into()),
            };
            match job {
                Ok(job) => s.binds.push((key, job)),
                Err(what) => s.problems.push(at_line(lua, &what)),
            }
            Ok(())
        })?,
    )?;
    let s = Rc::clone(state);
    api.set(
        "unbind",
        lua.create_function(move |lua, key: String| {
            let mut s = s.borrow_mut();
            if is_key(&key) {
                s.binds.push((key, Job::Nothing));
            } else {
                s.problems.push(at_line(lua, &format!("\"{key}\" is not a shortcut like \"cmd-shift-d\"")));
            }
            Ok(())
        })?,
    )?;

    let s = Rc::clone(state);
    api.set(
        "group",
        lua.create_function(move |lua, (key, name): (String, String)| {
            let mut s = s.borrow_mut();
            if is_key(&key) {
                s.groups.push((key, name));
            } else {
                s.problems.push(at_line(lua, &format!("\"{key}\" is not a shortcut like \"ctrl-a g\"")));
            }
            Ok(())
        })?,
    )?;

    // Stand for one word each in a rule. Only these very tables do.
    let (uuid, any) = (lua.create_table()?, lua.create_table()?);
    api.set("uuid", &uuid)?;
    api.set("any", &any)?;
    let s = Rc::clone(state);
    api.set(
        "trust",
        lua.create_function(move |lua, words: Variadic<Value>| {
            let mut s = s.borrow_mut();
            match agents::rule(&words, &uuid, &any) {
                Some(rule) => s.trust.push(rule),
                None => s.problems.push(at_line(lua, &format!("expected {RULE}"))),
            }
            Ok(())
        })?,
    )?;

    // These only make sense while a shortcut's function runs.
    let s = Rc::clone(state);
    api.set(
        "run",
        lua.create_function(move |_, name: String| {
            known(&name).map_err(mlua::Error::runtime)?;
            push(&s, Effect::Command(name))
        })?,
    )?;
    let s = Rc::clone(state);
    api.set(
        "split",
        lua.create_function(move |_, (side, options): (String, Option<Table>)| {
            let side = match side.as_str() {
                "left" => Side::Left,
                "right" => Side::Right,
                "up" => Side::Up,
                "down" => Side::Down,
                _ => return Err(mlua::Error::runtime("expected left, right, up or down")),
            };
            let o = options.map(|t| start(&t, false)).transpose()?.unwrap_or_default();
            push(&s, Effect::Split { side, program: o.program, focus: o.focus })
        })?,
    )?;
    let s = Rc::clone(state);
    api.set(
        "tab",
        lua.create_function(move |_, options: Option<Table>| {
            let o = options.map(|t| start(&t, true)).transpose()?.unwrap_or_default();
            push(&s, Effect::Tab { label: o.label, program: o.program, focus: o.focus })
        })?,
    )?;
    let s = Rc::clone(state);
    api.set(
        "float",
        lua.create_function(move |_, options: Option<Table>| {
            let o = options.map(|t| start(&t, false)).transpose()?.unwrap_or_default();
            push(&s, Effect::Float(o.program))
        })?,
    )?;
    let s = Rc::clone(state);
    api.set("focus", lua.create_function(move |_, pane: String| push(&s, Effect::Focus(pane)))?)?;
    let s = Rc::clone(state);
    api.set("send", lua.create_function(move |_, text: String| push(&s, Effect::Send(text)))?)?;
    let s = Rc::clone(state);
    api.set(
        "pane",
        lua.create_function(move |lua, ()| {
            let Some(c) = s.borrow().current.clone() else { return Err(outside()) };
            lua.create_table_from([
                ("id", c.id),
                ("command", c.command),
                ("directory", c.directory),
                ("title", c.title),
            ])
        })?,
    )?;
    Ok(api)
}

/// What to start, as an options table in Lua says it.
struct Start {
    program: Program,
    label: Option<String>,
    focus: bool,
}

impl Default for Start {
    fn default() -> Self {
        // Whoever presses a key wants to use what appears.
        Start { program: Program::default(), label: None, focus: true }
    }
}

fn start(t: &Table, tab: bool) -> mlua::Result<Start> {
    let mut o = Start::default();
    for pair in t.pairs::<String, Value>() {
        let (key, v) = pair?;
        let wrong = |what: &str| mlua::Error::runtime(format!("{key}: expected {what}"));
        match (key.as_str(), &v) {
            ("command", Value::Table(words)) => {
                o.program.command = words.sequence_values().collect::<mlua::Result<_>>()?;
            }
            ("command", Value::String(line)) => {
                o.program.command = ["/bin/sh".into(), "-c".into(), line.to_string_lossy()].into();
            }
            ("command", _) => return Err(wrong("text or a list of words")),
            ("directory", Value::String(d)) => o.program.directory = Some(expand(&d.to_string_lossy())),
            ("directory", _) => return Err(wrong("text")),
            ("env", Value::Table(vars)) => o.program.env = vars.pairs().collect::<mlua::Result<BTreeMap<_, _>>>()?,
            ("env", _) => return Err(wrong("a table")),
            ("keep_open", Value::Boolean(b)) => o.program.keep_open = *b,
            ("focus", Value::Boolean(b)) => o.focus = *b,
            ("keep_open" | "focus", _) => return Err(wrong("true or false")),
            ("label", Value::String(l)) if tab => o.label = Some(l.to_string_lossy()),
            _ => return Err(mlua::Error::runtime(format!("unknown option \"{key}\""))),
        }
    }
    Ok(o)
}

/// `~/` is a habit from shells, and there is no shell here to replace it.
fn expand(directory: &str) -> String {
    let home = || std::env::var("HOME").ok().filter(|h| !h.is_empty());
    match directory.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with('/')).zip(home()) {
        Some((rest, home)) => home + rest,
        None => directory.into(),
    }
}

fn outside() -> mlua::Error {
    mlua::Error::runtime("this only works in a function for a shortcut or a click")
}

fn push(state: &Rc<RefCell<State>>, effect: Effect) -> mlua::Result<()> {
    let mut s = state.borrow_mut();
    if s.current.is_none() {
        return Err(outside());
    }
    s.effects.push(effect);
    Ok(())
}

/// The problem with the line that the running code is at.
fn at_line(lua: &Lua, what: &str) -> String {
    match lua.inspect_stack(1, |d| d.current_line()).flatten() {
        Some(line) => format!("line {line}: {what}"),
        None => what.into(),
    }
}

/// The first line of an error, which says where it is. The rest is a stack trace.
fn message(e: &mlua::Error) -> String {
    let cause = match e {
        mlua::Error::CallbackError { traceback, cause } => {
            // The cause doesn't know its place; the first line of our file in the trace is it.
            let place = traceback.split("config.lua:").nth(1).and_then(|t| t.split(':').next());
            return match place {
                Some(line) => format!("line {line}: {}", message(cause)),
                None => message(cause),
            };
        }
        mlua::Error::SyntaxError { message, .. } | mlua::Error::RuntimeError(message) => message.clone(),
        other => other.to_string(),
    };
    let first = cause.lines().next().unwrap_or_default();
    match first.strip_prefix("config.lua:") {
        Some(rest) => format!("line {rest}"),
        None => first.into(),
    }
}

impl Loaded {
    /// Runs a function from the settings and returns what it asked for.
    pub fn call(&self, function: usize, current: Current) -> Result<Vec<Effect>, String> {
        let f = self.script.as_ref().and_then(|s| s.state.borrow().functions.get(function).cloned());
        f.map_or(Ok(vec![]), |f| self.run(&f, current))
    }

    fn run(&self, f: &Function, current: Current) -> Result<Vec<Effect>, String> {
        let Some(Script { lua, state, .. }) = &self.script else { return Ok(vec![]) };
        {
            let mut s = state.borrow_mut();
            s.effects.clear();
            s.current = Some(current);
            s.deadline = Some(Instant::now() + PATIENCE);
        }
        let done = f.call::<()>(());
        let _ = lua.gc_step();
        let mut s = state.borrow_mut();
        s.current = None;
        // Half of what a failed function wanted is worse than nothing.
        let effects = std::mem::take(&mut s.effects);
        done.map(|()| effects).map_err(|e| message(&e))
    }
}

/// Reads values and notes which are wrong.
struct Reader {
    problems: Vec<String>,
}

impl Reader {
    fn wrong(&mut self, name: &str, what: &str) {
        self.problems.push(format!("{name}: {what}"));
    }

    fn config(&mut self, api: &Table) -> mlua::Result<(Config, BTreeMap<String, Appearance>)> {
        let mut config = Config::default();
        let mut themes = built_in();
        self.table("themes", api.get("themes")?, |r, key, path, v| {
            if let Some(theme) = r.theme(path, v) {
                themes.insert(key.to_owned(), theme);
            }
            true
        });
        self.table("font", api.get("font")?, |r, key, path, v| {
            match key {
                "family" => config.font_family = r.string(path, v),
                "size" => config.font_size = r.size(path, v).unwrap_or(config.font_size),
                "bold" => config.styles.bold = r.string(path, v),
                "italic" => config.styles.italic = r.string(path, v),
                "bold_italic" => config.styles.bold_italic = r.string(path, v),
                "features" => config.features = r.features(path, v),
                "ligatures" => config.ligatures = r.boolean(path, v).unwrap_or(config.ligatures),
                "line_height" => {
                    config.line_height = r.number(path, v, 0.8..=2., "a number").unwrap_or(config.line_height)
                }
                _ => return false,
            }
            true
        });
        self.table("cursor", api.get("cursor")?, |r, key, path, v| {
            match key {
                "shape" => {
                    if let Some(name) = r.string(path, v) {
                        match name.as_str() {
                            "block" => config.cursor.shape = Some(CursorShape::Block),
                            "bar" => config.cursor.shape = Some(CursorShape::Bar),
                            "underline" => config.cursor.shape = Some(CursorShape::Underline),
                            _ => r.wrong(path, "expected \"block\", \"bar\" or \"underline\""),
                        }
                    }
                }
                "blink" => config.cursor.blink = r.boolean(path, v).or(config.cursor.blink),
                _ => return false,
            }
            true
        });
        self.table("theme", api.get("theme")?, |r, key, path, v| {
            let slot = match key {
                "dark" => &mut config.dark,
                "light" => &mut config.light,
                _ => return false,
            };
            if let Some(name) = r.string(path, v) {
                match themes.get(&name) {
                    Some(theme) => *slot = theme.clone(),
                    None => r.wrong(path, &format!("there is no theme \"{name}\"")),
                }
            }
            true
        });
        config.opening = self.opening(api.get("window")?);
        config.mouse = self.mouse(api.get("mouse")?);
        const FUNCTIONS: [&str; 19] = [
            "group", "curve", "animate", "widget", "focus", "rule", "alpha", "mix", "bind", "unbind", "run", "split",
            "tab", "float", "send", "pane", "trust", "uuid", "any",
        ];
        let sections = ["font", "theme", "themes", "look", "looks", "ui", "window", "cursor", "mouse"];
        self.table("ottertty", Value::Table(api.clone()), |r, key, path, v| {
            match key {
                "option_as_alt" => config.option_as_alt = r.boolean(path, v).unwrap_or(config.option_as_alt),
                "notifications" => config.notifications = r.boolean(path, v).unwrap_or(config.notifications),
                "leader" if v.as_boolean() == Some(false) => config.leader = None,
                "leader" => config.leader = r.string(path, v).or(config.leader.take()),
                "key_hints" => config.key_hints = r.boolean(path, v).unwrap_or(config.key_hints),
                "sidebar" => config.sidebar = r.boolean(path, v).unwrap_or(config.sidebar),
                "agents" => r.agents(path, v, api, &mut config),
                "editor" => config.editor = r.editor(path, v),
                "review" => config.review = r.review(path, v),
                "resume" => config.restore.resume = r.boolean(path, v).unwrap_or(config.restore.resume),
                "save_history" => {
                    config.restore.save_history = r.boolean(path, v).unwrap_or(config.restore.save_history)
                }
                "shell_integration" => {
                    config.restore.shell_integration = r.boolean(path, v).unwrap_or(config.restore.shell_integration)
                }
                "shell" => config.restore.shell = r.string(path, v).map(|s| expand(&s)),
                "scrollback" => {
                    config.restore.scrollback = r.number(path, v, 1. ..=1024., "a number").map(|mb| mb as u32)
                }
                "bell" => config.bell = r.boolean(path, v).unwrap_or(config.bell),
                "contrast" => r.amount(path, v, 1. ..=21., &mut config.contrast),
                "scrollbar" => {
                    let words = [("auto", Scrollbar::Auto), ("always", Scrollbar::Always), ("never", Scrollbar::Never)];
                    r.choice(path, v, &words, &mut config.scrollbar);
                }
                "accent" => config.accent = r.color(path, v),
                "tab_bar" => {
                    if let Some(name) = r.string(path, v) {
                        match name.as_str() {
                            "always" => config.tab_bar = TabBar::Always,
                            "auto" => config.tab_bar = TabBar::Auto,
                            _ => r.wrong(path, "expected \"always\" or \"auto\""),
                        }
                    }
                }
                _ => return sections.contains(&key) || FUNCTIONS.contains(&key),
            }
            true
        });
        Ok((config, themes))
    }

    /// Visits the fields of a table, with their full names. `visit` returns false for one it doesn't know.
    fn table(&mut self, name: &str, value: Value, mut visit: impl FnMut(&mut Self, &str, &str, &Value) -> bool) {
        let Value::Table(table) = value else { return self.wrong(name, "expected a table") };
        for (key, v) in table.pairs::<Value, Value>().flatten() {
            let key = match &key {
                Value::String(s) => s.to_string_lossy(),
                other => other.to_string().unwrap_or_default(),
            };
            let path = if name == "ottertty" { key.clone() } else { format!("{name}.{key}") };
            if !visit(self, &key, &path, &v) {
                self.wrong(&path, "there is no such setting");
            }
        }
    }

    fn string(&mut self, name: &str, v: &Value) -> Option<String> {
        let text = v.as_string().map(|s| s.to_string_lossy()).filter(|s| !s.is_empty());
        if text.is_none() {
            self.wrong(name, "expected text in quotes");
        }
        text
    }

    /// A number within a range. `kind` names it in the message, "a size" or "a number".
    fn number(&mut self, name: &str, v: &Value, range: RangeInclusive<f32>, kind: &str) -> Option<f32> {
        let number = v.as_f64().or(v.as_integer().map(|i| i as f64)).map(|n| n as f32);
        let value = number.filter(|n| range.contains(n));
        if value.is_none() {
            self.wrong(name, &format!("expected {kind} from {} to {}", range.start(), range.end()));
        }
        value
    }

    fn size(&mut self, name: &str, v: &Value) -> Option<f32> {
        self.number(name, v, FONT_SIZES.start..=FONT_SIZES.end, "a size")
    }

    /// A true or false.
    fn boolean(&mut self, name: &str, v: &Value) -> Option<bool> {
        let b = v.as_boolean();
        if b.is_none() {
            self.wrong(name, "expected true or false");
        }
        b
    }

    /// The agents from the settings, by name: a list of words, a table with `command` and `resume`,
    /// or false to remove one. The known ones keep their place; new ones go at the end, sorted by name.
    /// One that is removed is only not offered: what runs in a pane still continues after a restart.
    fn agents(&mut self, name: &str, value: &Value, api: &Table, config: &mut Config) {
        const WHAT: &str = "expected a list of words, a table with command and resume, or false";
        let mut all: Vec<(Agent, bool)> = agents::known().into_iter().map(|a| (a, true)).collect();
        let known = all.len();
        self.table(name, value.clone(), |r, key, path, v| {
            let at = all.iter().position(|(a, _)| a.name == key);
            if let Value::Boolean(false) = v {
                if let Some(i) = at {
                    all[i].1 = false;
                }
                return true;
            }
            let mut agent =
                at.map_or_else(|| Agent { name: key.to_owned(), command: vec![], resume: None }, |i| all[i].0.clone());
            match v {
                Value::Table(t) if t.raw_len() == 0 && !t.is_empty() => r.table(path, v.clone(), |r, key, path, v| {
                    match key {
                        "command" => {
                            if let Some(words) = r.words(path, v, "expected a list of words") {
                                agent.command = words;
                            }
                        }
                        "resume" => match r.resume(v, api) {
                            Some(rule) => agent.resume = rule,
                            None => r.wrong(path, &format!("expected false, or a list: {RULE}")),
                        },
                        _ => return false,
                    }
                    true
                }),
                _ => match r.words(path, v, WHAT) {
                    Some(words) => agent.command = words,
                    None => return true,
                },
            }
            match at {
                Some(i) => all[i].0 = agent,
                None if agent.command.is_empty() => r.wrong(path, "a new agent needs a command"),
                None => all.push((agent, true)),
            }
            true
        });
        all[known..].sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));
        config.restore.trust = all.iter().filter_map(|(a, _)| a.resume.clone()).collect();
        config.agents = all.into_iter().filter(|(_, offered)| *offered).map(|(a, _)| a).collect();
    }

    /// How to continue an agent, or that nothing does. None if it is neither.
    fn resume(&self, v: &Value, api: &Table) -> Option<Option<Vec<TrustWord>>> {
        let Value::Table(words) = v else { return (v.as_boolean() == Some(false)).then_some(None) };
        let words = words.sequence_values().collect::<mlua::Result<Vec<Value>>>().ok()?;
        agents::rule(&words, &api.get("uuid").ok()?, &api.get("any").ok()?).map(Some)
    }

    /// The command for Review Changes: text for `/bin/sh -c`, or a list of words.
    fn review(&mut self, name: &str, v: &Value) -> Option<Vec<String>> {
        if let Some(text) = v.as_string() {
            let text = text.to_string_lossy();
            if text.is_empty() {
                self.wrong(name, "expected text or a list of words");
                return None;
            }
            return Some(vec!["/bin/sh".into(), "-c".into(), text]);
        }
        self.words(name, v, "expected text or a list of words")
    }

    /// An editor: text that is split at its spaces, as in `$EDITOR`, or a list of words.
    fn editor(&mut self, name: &str, v: &Value) -> Option<Vec<String>> {
        const WHAT: &str = "expected text or a list of words";
        let mut words = match v.as_string() {
            Some(text) => text.to_string_lossy().split_whitespace().map(String::from).collect(),
            None => self.words(name, v, WHAT)?,
        };
        match words.first_mut() {
            Some(program) => *program = expand(program),
            None => self.wrong(name, WHAT),
        }
        (!words.is_empty()).then_some(words)
    }

    /// A list of words: a table of strings with at least one.
    fn words(&mut self, name: &str, v: &Value, what: &str) -> Option<Vec<String>> {
        let Some(table) = v.as_table() else {
            self.wrong(name, what);
            return None;
        };
        let mut out = Vec::new();
        for value in table.sequence_values::<Value>().flatten() {
            match value.as_string() {
                Some(word) => out.push(word.to_string_lossy()),
                None => {
                    self.wrong(name, what);
                    return None;
                }
            }
        }
        if out.is_empty() {
            self.wrong(name, what);
            return None;
        }
        Some(out)
    }

    fn color(&mut self, name: &str, v: &Value) -> Option<Rgb> {
        let text = v.as_string().map(|s| s.to_string_lossy()).unwrap_or_default();
        let color = hex(&text);
        if color.is_none() {
            self.wrong(name, "expected a color like \"#1e1e2e\"");
        }
        color
    }

    /// A theme needs its colors complete, so that text can't end up invisible.
    fn theme(&mut self, name: &str, value: &Value) -> Option<Appearance> {
        let (mut foreground, mut background, mut cursor, mut palette) = (None, None, None, None);
        let (mut base, mut single) = (None, vec![]);
        let before = self.problems.len();
        self.table(name, value.clone(), |r, key, path, v| {
            match key {
                "foreground" => foreground = r.color(path, v),
                "background" => background = r.color(path, v),
                "cursor" => cursor = r.color(path, v),
                "palette" => {
                    let colors = v.as_table().into_iter().flat_map(|t| t.sequence_values::<Value>()).flatten();
                    let colors: Vec<_> = colors.filter_map(|c| r.color(path, &c)).collect();
                    palette = <[Rgb; 16]>::try_from(colors).ok();
                    if palette.is_none() {
                        r.wrong(path, "expected 16 colors");
                    }
                }
                "base" => {
                    let Some(wanted) = r.string(path, v) else { return true };
                    base = theme::THEMES.iter().find(|(n, _)| *n == wanted).map(|(_, t)| t.clone());
                    if base.is_none() {
                        r.wrong(path, &format!("there is no built-in theme \"{wanted}\""));
                    }
                }
                // One of the 16 by its name.
                key => match Tint::named(key) {
                    Some(Tint::Palette(i)) => single.extend(r.color(path, v).map(|c| (i, c))),
                    _ => return false,
                },
            }
            true
        });
        if let Some(base) = base {
            foreground = foreground.or(Some(base.foreground));
            background = background.or(Some(base.background));
            cursor = cursor.or(Some(base.cursor));
            palette = palette.or(Some(base.palette));
        }
        let (Some(foreground), Some(background), Some(mut palette)) = (foreground, background, palette) else {
            if self.problems.len() == before {
                self.wrong(name, "a theme needs base, or foreground, background and palette");
            }
            return None;
        };
        for (i, color) in single {
            palette[i] = color;
        }
        let light = |c: Rgb| 299 * u32::from(c.r) + 587 * u32::from(c.g) + 114 * u32::from(c.b);
        Some(Appearance {
            foreground,
            background,
            cursor: cursor.unwrap_or(foreground),
            palette,
            dark: light(background) < light(foreground),
        })
    }
}

fn hex(text: &str) -> Option<Rgb> {
    let hex = text.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    u32::from_str_radix(hex, 16).ok().map(theme::rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ottertty_vt::CursorShape;

    const NAMES: Names = Names { commands: &["split_right", "zoom_pane"], is_key: |k| k.contains('-') };

    fn read(text: &str) -> Loaded {
        parse(text, None, NAMES)
    }

    #[test]
    fn an_empty_file_is_the_default() {
        let l = read("");
        assert_eq!((l.config, l.binds, l.problems, l.failed), (Config::default(), vec![], vec![], false));
    }

    #[test]
    fn every_setting_works() {
        let l = read(
            r##"
            local o = ottertty
            o.font = { family = "JetBrains Mono", size = 14.5 }
            o.option_as_alt = true
            o.notifications = false
            o.resume = false
            o.shell_integration = false
            o.save_history = false
            o.trust('nvim', '-S', o.any)
            o.trust('pi', '--session', o.uuid)
            local palette = {}
            for i = 0, 15 do palette[i + 1] = string.format("#0000%02x", i) end
            o.themes.mine = { foreground = "#FFFFFF", background = "#010203", palette = palette }
            o.theme.dark = "mine"
            o.theme.light = "catppuccin-mocha"
            o.bind("cmd-d", "split_right")
            o.unbind("cmd-k")
            "##,
        );
        assert_eq!(l.problems, [""; 0]);
        let c = l.config;
        assert_eq!((c.font_family.as_deref(), c.font_size, c.option_as_alt), (Some("JetBrains Mono"), 14.5, true));
        assert!(!c.notifications && !c.restore.resume && !c.restore.shell_integration && !c.restore.save_history);
        let is = |w: &str| TrustWord::Is(w.into());
        let rules = [vec![is("nvim"), is("-S"), TrustWord::Any], vec![is("pi"), is("--session"), TrustWord::Uuid]];
        let default = RestoreSettings::default().trust;
        assert_eq!(c.restore.trust, [&default[..], &rules].concat());
        assert_eq!(c.light, theme::MOCHA);
        assert_eq!((c.dark.background, c.dark.cursor), (Rgb { r: 1, g: 2, b: 3 }, Rgb { r: 255, g: 255, b: 255 }));
        assert_eq!(c.dark.palette[15], Rgb { r: 0, g: 0, b: 15 });
        assert!(c.dark.dark);
        assert_eq!(l.binds, [("cmd-d".into(), Job::Command("split_right".into())), ("cmd-k".into(), Job::Nothing)]);
    }

    #[test]
    fn the_leader_can_be_changed_or_turned_off() {
        let binds = |l: &Loaded| l.binds.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        // Also when it is set after the shortcuts.
        let text = "local o = ottertty; o.bind('leader g', 'zoom_pane'); o.unbind('cmd-k'); o.group('leader g', 'Git')";
        let l = read(&format!("{text}; o.leader = 'ctrl-b'"));
        assert_eq!((binds(&l), l.problems), (vec!["ctrl-b g".into(), "cmd-k".into()], vec![]));
        assert_eq!(l.groups, [("ctrl-b g".into(), "Git".into())]);
        assert_eq!(binds(&read(text))[0], format!("{LEADER} g"));
        let l = read(&format!("{text}; o.leader = false"));
        assert_eq!((binds(&l), l.config.leader, l.groups), (vec!["cmd-k".into()], None, vec![]));
        let l = read("ottertty.leader = 'x'");
        assert_eq!(l.config.leader.as_deref(), Some(LEADER));
        assert_eq!(l.problems, ["leader: \"x\" is not a shortcut like \"ctrl-a\""]);
        assert_eq!(read("ottertty.group('x', 'X')").problems.len(), 1);
    }

    #[test]
    fn the_look_can_be_changed() {
        let l = read(
            r##"
            local o = ottertty
            o.font.line_height = 1.25
            o.window = { padding = 12, opacity = 0.85, blur = true, dim = 0 }
            o.cursor = { shape = "bar", blink = false }
            o.accent = "#ff8800"
            o.tab_bar = "auto"
            o.sidebar = true
            o.key_hints = false
            o.theme.dark = "tokyo-night"
            o.theme.light = "solarized-light"
            "##,
        );
        assert_eq!(l.problems, [""; 0]);
        let c = l.config;
        assert_eq!(c.line_height, 1.25);
        assert_eq!(c.window, WindowLook { padding: 12., opacity: 0.85, blur: true, dim: 0. });
        assert_eq!(c.cursor, CursorLook { shape: Some(CursorShape::Bar), blink: Some(false) });
        assert_eq!(c.accent, Some(Rgb { r: 255, g: 136, b: 0 }));
        assert_eq!((c.tab_bar, c.sidebar, c.key_hints), (TabBar::Auto, true, false));
        assert_eq!((c.dark, c.light), (theme::TOKYO_NIGHT, theme::SOLARIZED_LIGHT));
        for (name, shape) in [("block", CursorShape::Block), ("underline", CursorShape::Underline)] {
            assert_eq!(read(&format!("ottertty.cursor.shape = '{name}'")).config.cursor.shape, Some(shape));
        }
    }

    #[test]
    fn a_wrong_look_keeps_the_default() {
        let d = Config::default();
        assert_eq!((d.line_height, d.accent, d.tab_bar, d.sidebar), (1., None, TabBar::Always, false));
        assert!(d.key_hints);
        assert_eq!(d.window, WindowLook { padding: 2., opacity: 1., blur: false, dim: 0.3 });
        assert_eq!(d.cursor, CursorLook { shape: None, blink: None });
        for (text, want) in [
            ("font.line_height = 3", "font.line_height: expected a number from 0.8 to 2"),
            ("window.padding = -1", "window.padding: expected a number from 0 to 40"),
            ("window.padding = 0/0", "window.padding: expected a number from 0 to 40"),
            ("window.opacity = 0", "window.opacity: expected a number from 0.3 to 1"),
            ("window.dim = 'a'", "window.dim: expected a number from 0 to 0.8"),
            ("window.blur = 1", "window.blur: expected true or false"),
            ("window.size = 1", "window.size: there is no such setting"),
            ("window = 5", "window: expected a table"),
            ("cursor.shape = 'round'", "cursor.shape: expected \"block\", \"bar\" or \"underline\""),
            ("cursor.blink = 'no'", "cursor.blink: expected true or false"),
            ("accent = 'red'", "accent: expected a color like \"#1e1e2e\""),
            ("tab_bar = 'never'", "tab_bar: expected \"always\" or \"auto\""),
            ("sidebar = 'left'", "sidebar: expected true or false"),
        ] {
            let l = read(&format!("ottertty.{text}"));
            assert_eq!((l.config, l.failed), (Config::default(), false), "{text}");
            assert_eq!(l.problems, [want], "{text}");
        }
    }

    #[test]
    fn a_look_is_chosen_changed_and_made() {
        use crate::look::{Paint, Position, Tint, UiFamily, built_in};
        let l = read("ottertty.look = 'strict'");
        assert_eq!((l.config.look.as_str(), &l.problems[..]), ("strict", &[][..]));
        let strict = built_in("strict").unwrap();
        assert_eq!((&l.config.ui, &l.config.window), (&strict.ui, &strict.window));
        let l = read(
            r##"
            local o = ottertty
            o.look = "mine"
            o.looks.mine = { base = "soft", ui = { tabs = { position = "bottom" }, font = { family = "terminal" } } }
            o.ui.panes.border_color = { "blue", o.alpha("magenta", 0.5), angle = 45 }
            o.ui.panes.inactive.dim = 0.2
            o.ui.colors.bar = o.mix("bg", "#ffffff", 0.25)
            o.window.padding = 5
            "##,
        );
        assert_eq!(l.problems, [""; 0]);
        let (ui, soft) = (&l.config.ui, built_in("soft").unwrap());
        assert_eq!((ui.tabs.position, ui.tabs.radius), (Position::Bottom, soft.ui.tabs.radius));
        assert_eq!(ui.font.family, UiFamily::Terminal);
        assert_eq!(ui.panes.border_color, Paint::Gradient(Tint::Palette(4), Tint::Palette(5).alpha(0.5), 45.));
        assert_eq!(ui.colors.bar, Tint::Background.mix(Tint::Exact(Rgb { r: 255, g: 255, b: 255 }), 0.25));
        assert_eq!((l.config.window.padding, l.config.window.dim), (5., 0.2));
        // What the file changes goes along when another look is chosen in the window.
        assert_eq!((l.looks.len(), l.looks["zen"].window.padding), (6, 5.));
        assert_eq!(l.looks["zen"].ui.tabs.position, Position::Hidden);
        assert_eq!(Loaded::default().looks.len(), 5);
    }

    #[test]
    fn the_file_and_the_look_say_what_moves() {
        use crate::motion::{Curve, Style};
        let l = read(
            r#"
            local o = ottertty
            o.look = "mine"
            o.looks.mine = { base = "tiles", motion = { tabs = false } }
            o.animate("panes", { curve = "own", time = 0.5 })
            o.curve("own", { spring = { stiffness = 100, damping = 10 } })
            o.animate("panes.close", { style = "fade" })
            o.animate("border", false)
            "#,
        );
        assert_eq!(l.problems, [""; 0]);
        let m = &l.config.motion;
        let own = Curve::Spring { stiffness: 100., damping: 10. };
        assert_eq!(m.of("panes.move").map(|s| (s.curve, s.time)), Some((own, 0.5)));
        assert_eq!(m.of("panes.close").map(|s| s.style), Some(Style::Fade));
        assert!(m.of("tabs").is_none() && m.of("border").is_none() && m.of("palette").is_some());
        // The usual look stands still, until the file wants something.
        assert_eq!(read("").config.motion.of("panes.open"), None);
        assert!(read("ottertty.animate('panes', {})").config.motion.of("panes.open").is_some());
        for (code, want) in [
            ("o.animate('pane', {})", "there is no \"pane\" to move"),
            ("o.animate('panes', { curve = 'x' })", "there is no curve \"x\""),
            ("o.animate('panes', { style = 'spin' })", "expected \"slide\", \"pop\" or \"fade\""),
            ("o.curve('a', { bezier = { 2, 0, 1, 1 } })", "with x from 0 to 1"),
            ("o.curve('a', {})", "expected spring or bezier"),
        ] {
            let l = read(&format!("local o = ottertty\n{code}"));
            assert!(l.problems.len() == 1 && l.problems[0].contains(want), "{code}: {:?}", l.problems);
        }
    }

    #[test]
    fn widgets_run_when_something_changes() {
        use crate::widget::{Click, Context, Drawn, Kind, PaneNote, Place, SessionNote, Shown, Slot};
        let l = read(
            r##"
            local o, w = ottertty, ottertty.widget
            count = 0
            o.ui.status.left = { "mode", function(c) count = count + 1; return "run " .. count end }
            o.ui.status.right = {
              w.every(5, function(c) return { c.time, w.text { "x", color = o.alpha("red", 0.5), padding = { 4, 2 } } } end),
              function(c) return c.waiting > 0 and w.button { "go", on_click = function() o.focus(c.pane.id) end } end,
              function() error("oops") end,
              w.icon("bell"),
            }
            o.ui.tabs.item = function(tab, c) return tab.title .. c.session.name end
            "##,
        );
        assert_eq!(l.problems, [""; 0]);
        let mut c = Context {
            mode: "normal",
            session: "s".into(),
            sessions: vec![SessionNote { id: "s".into(), name: "api".into(), ..Default::default() }],
            panes: vec![PaneNote { id: "p".into(), active: true, ..Default::default() }],
            tabs: vec![crate::widget::TabNote { id: "t".into(), title: "one ".into(), ..Default::default() }],
            ..Default::default()
        };
        let (ui, mut shown) = (&l.config.ui, Shown::default());
        let at = |place, i| Slot::At(place, i);
        let text = |shown: &Shown, slot: &Slot| match shown.get(slot) {
            Drawn::Tree(n) => match &n.kind {
                Kind::Text(t) => t.clone(),
                other => format!("{other:?}"),
            },
            other => format!("{other:?}"),
        };
        assert!(shown.is_old(ui, &c, 100));
        l.draw(ui, &c, 100, &mut shown);
        assert!(!shown.is_old(ui, &c, 100) && shown.is_old(ui, &c, 105));
        assert_eq!(text(&shown, &at(Place::StatusLeft, 0)), "NORMAL");
        assert_eq!(text(&shown, &at(Place::StatusLeft, 1)), "run 1");
        assert_eq!(text(&shown, &Slot::Tab("t".into())), "one api");
        assert_eq!(shown.get(&at(Place::StatusRight, 1)), &Drawn::Nothing);
        let Drawn::Broken(why) = shown.get(&at(Place::StatusRight, 2)) else { panic!() };
        assert!(why.ends_with("oops"), "{why}");
        // Five seconds later only one has a reason to run.
        l.draw(ui, &c, 105, &mut shown);
        assert_eq!(text(&shown, &at(Place::StatusLeft, 1)), "run 1");
        let Drawn::Tree(n) = shown.get(&at(Place::StatusRight, 0)) else { panic!() };
        assert_eq!((&n.kind, &n.children[0].kind), (&Kind::Row, &Kind::Text("105".into())));
        assert_eq!(n.children[1].style.padding, Some((4., 2.)));
        c.waiting = 1;
        l.draw(ui, &c, 105, &mut shown);
        assert_eq!(text(&shown, &at(Place::StatusLeft, 1)), "run 2");
        let Drawn::Tree(n) = shown.get(&at(Place::StatusRight, 1)) else { panic!() };
        let effects = l.click(n.on_click.as_ref().unwrap(), Current::default());
        assert_eq!(effects, Ok(vec![Effect::Focus("p".into())]));
        assert_eq!(l.click(&Click::Command("a".into()), Current::default()), Ok(vec![Effect::Command("a".into())]));
    }

    #[test]
    fn every_ready_widget_works() {
        use crate::widget::{AgentNote, Context, Drawn, PaneNote, Place, SessionNote, Shown, Slot, TabNote};
        const ALL: [&str; 10] =
            ["mode", "session", "host", "tabs", "waiting", "agents", "branch", "directory", "clock", "buttons"];
        let l = read(&format!("ottertty.ui.status.left = {{ '{}' }}\nottertty = nil", ALL.join("', '")));
        // The global is gone, but the table was already read.
        assert!(l.failed || l.problems.is_empty(), "{:?}", l.problems);
        let l = read(&format!("ottertty.ui.status.left = {{ '{}' }}", ALL.join("', '")));
        assert_eq!(l.problems, [""; 0]);
        let full = Context {
            mode: "zoomed",
            host: Some("prod".into()),
            waiting: 2,
            session: "s".into(),
            sessions: vec![SessionNote { id: "s".into(), name: "api".into(), ..Default::default() }],
            tabs: vec![TabNote { title: "a".into(), active: true, status: Some("done"), ..Default::default() }],
            panes: vec![PaneNote {
                directory: "/a/b".into(),
                branch: Some("main".into()),
                active: true,
                ..Default::default()
            }],
            agents: vec![AgentNote {
                app: "claude".into(),
                status: "blocked",
                progress: Some(50),
                ..Default::default()
            }],
        };
        let mut shown = Shown::default();
        l.draw(&l.config.ui, &full, 0, &mut shown);
        for (i, name) in ALL.iter().enumerate() {
            let drawn = shown.get(&Slot::At(Place::StatusLeft, i));
            assert!(matches!(drawn, Drawn::Tree(_)), "{name}: {drawn:?}");
        }
        // With as little as there can be, none of them fails.
        let bare = Context { mode: "normal", sessions: full.sessions, session: "s".into(), ..Default::default() };
        l.draw(&l.config.ui, &bare, 0, &mut shown);
        for (i, name) in ALL.iter().enumerate() {
            let drawn = shown.get(&Slot::At(Place::StatusLeft, i));
            assert!(!matches!(drawn, Drawn::Broken(_)), "{name}: {drawn:?}");
        }
    }

    #[test]
    fn a_bad_widget_is_stopped_and_named() {
        use crate::widget::{Context, Drawn, Place, Shown, Slot};
        for (code, want) in [
            ("function() while true do end end", "ran for too long"),
            ("function() return ottertty.widget.icon('nope') end", "there is no icon \"nope\""),
            ("function() return ottertty.widget.text { 'a', colour = 'red' } end", "colour: there is no such property"),
            ("function() return ottertty.widget.row { 'a', gap = -1 } end", "gap: expected a number from 0 to 200"),
            ("function() return print end", "expected an element, got a function"),
            ("function() local t = {}; t[1] = t; return t end", "nested too deeply"),
            ("function() ottertty.send('x') end", "this only works in a function for a shortcut or a click"),
        ] {
            let l = read(&format!("ottertty.ui.status.left = {{ {code} }}"));
            assert_eq!(l.problems, [""; 0], "{code}");
            let mut shown = Shown::default();
            l.draw(&l.config.ui, &Context::default(), 0, &mut shown);
            let drawn = shown.get(&Slot::At(Place::StatusLeft, 0));
            assert!(matches!(drawn, Drawn::Broken(why) if why.contains(want)), "{code}: {drawn:?}");
        }
        // Three times is enough.
        let l = read("n = 0\nottertty.ui.status.left = { function() n = n + 1; error('at ' .. n) end }");
        let mut shown = Shown::default();
        for waiting in 0..5 {
            l.draw(&l.config.ui, &Context { waiting, ..Default::default() }, 0, &mut shown);
        }
        let drawn = shown.get(&Slot::At(Place::StatusLeft, 0));
        assert!(matches!(drawn, Drawn::Broken(why) if why.ends_with("at 3")), "{drawn:?}");
        let l = read("ottertty.ui.status.left = { 'nope', 5 }\nottertty.ui.titlebar = 'none'");
        assert_eq!(l.problems.len(), 3, "{:?}", l.problems);
    }

    #[test]
    fn a_wrong_value_in_a_look_is_named_once() {
        for (text, want) in [
            ("look = 'nice'", "look: there is no look \"nice\""),
            ("looks.a = { base = 'b' }", "looks.a.base: there is no built-in look \"b\""),
            ("looks.a = { tabs = {} }", "looks.a.tabs: there is no such setting"),
            ("ui.tabs.position = 'left'", "ui.tabs.position: expected \"top\", \"bottom\" or \"hidden\""),
            ("ui.tabs.radius = 99", "ui.tabs.radius: expected a number from 0 to 30"),
            ("ui.tab = {}", "ui.tab: there is no such setting"),
            (
                "ui.panes.border_color = { 'red' }",
                "ui.panes.border_color: expected a color, or two of them with an angle",
            ),
            ("ui.panes.inactive.size = 1", "ui.panes.inactive.size: there is no such setting"),
            ("rule {}", "line 1: rule: match has to name something"),
            ("rule { match = {}, dim = 0 }", "line 1: rule: match has to name something"),
            ("rule { match = { user = 'a' } }", "line 1: rule.match.user: there is no such setting"),
            ("rule { match = { title = 'a' }, theme = 'b' }", "line 1: rule.theme: there is no theme \"b\""),
        ] {
            let l = read(&format!("ottertty.{text}"));
            assert_eq!((l.config, l.problems), (Config::default(), vec![want.to_owned()]), "{text}");
        }
        let l = read("local o = ottertty\nlocal c = {alpha = 1}\nc[1] = c\no.ui.colors.bar = c");
        assert_eq!((l.config, l.problems.len()), (Config::default(), 1));
    }

    #[test]
    fn rules_keep_their_order() {
        use crate::look::{Paint, Tint};
        let l = read(
            "local o = ottertty\no.rule { match = { host = 'prod' }, theme = 'nord', title = 'PRODUCTION' }\n\
             o.rule { match = { status = 'blocked', floating = false }, border_color = 'yellow', opacity = 0.9 }",
        );
        assert_eq!(l.problems, [""; 0]);
        let [a, b] = &l.config.rules[..] else { panic!("{:?}", l.config.rules) };
        assert_eq!((a.when.host.as_deref(), a.change.title.as_deref()), (Some("prod"), Some("PRODUCTION")));
        assert_eq!(a.change.theme, Some(theme::NORD));
        assert_eq!((b.when.status, b.when.floating), (Some(ottertty_proto::api::State::Blocked), Some(false)));
        assert_eq!((&b.change.border_color, b.change.opacity), (&Some(Paint::Plain(Tint::Palette(3))), Some(0.9)));
    }

    #[test]
    fn themes_are_complete_and_a_new_one_can_be_defined() {
        let names: Vec<_> = theme::THEMES.iter().map(|(n, _)| *n).collect();
        assert!(names.is_sorted() && names.len() == 16, "{names:?}");
        for name in &names {
            let l = read(&format!("ottertty.theme.dark = '{name}'"));
            assert_eq!(l.problems, [""; 0], "{name}");
        }
        // For choosing one in the app: the built-in ones and the user's, by name.
        let palette = "'#000000',".repeat(16);
        let l = read(&format!(
            "ottertty.themes.aa = {{ foreground = '#ffffff', background = '#000000', palette = {{ {palette} }} }}"
        ));
        assert_eq!(l.themes.len(), 17);
        assert_eq!(l.themes.keys().next().map(String::as_str), Some("aa"));
        assert_eq!(l.themes["nord"], theme::NORD);
        assert_eq!(Loaded::default().themes.len(), 16);
    }

    #[test]
    fn a_theme_can_change_a_few_colors_of_another() {
        let l = read(
            "local o = ottertty\n\
             o.themes.night = { base = 'nord', background = '#000000', bright_red = '#ff0000' }\n\
             o.themes.day = { base = 'nord', foreground = '#000000', background = '#ffffff' }\n\
             o.theme.dark = 'night'",
        );
        assert_eq!(l.problems, [""; 0]);
        let mut want = theme::NORD;
        want.background = theme::rgb(0);
        want.palette[9] = theme::rgb(0xff0000);
        assert_eq!(l.themes["night"], want);
        // Whether it is a dark one is seen from its own colors.
        assert!(l.themes["night"].dark && !l.themes["day"].dark);
        assert_eq!(l.themes["day"].cursor, theme::NORD.cursor);
        for (table, want) in [
            ("{ base = 'nope' }", "themes.a.base: there is no built-in theme \"nope\""),
            ("{ background = '#000000' }", "themes.a: a theme needs base, or foreground, background and palette"),
            ("{ base = 'nord', red = 'x' }", "themes.a.red: "),
            ("{ base = 'nord', accent = '#000000' }", "themes.a.accent: "),
        ] {
            let l = read(&format!("ottertty.themes.a = {table}"));
            assert!(l.problems.len() == 1 && l.problems[0].starts_with(want), "{table}: {:?}", l.problems);
        }
    }

    #[test]
    fn agents_can_be_changed_removed_and_added() {
        let l = read(
            "local o = ottertty\n\
             o.agents = { ['Claude Code'] = { 'claude', '--continue' }, Codex = false, Zed = { 'zed' }, Aider = { 'aider' } }\n\
             o.review = { 'lazygit' }",
        );
        assert_eq!(l.problems, [""; 0]);
        let names: Vec<_> = l.config.agents.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Claude Code", "OpenCode", "omp", "Pi", "Gemini", "Aider", "Zed"]);
        assert_eq!(l.config.agents[0].command, ["claude", "--continue"]);
        assert_eq!(l.config.review(), (vec!["lazygit".to_owned()], true));
        let text = read("ottertty.review = 'git show | cat'; ottertty.editor = 'nvim'").config.review();
        assert_eq!(text, (["/bin/sh", "-c", "git show | cat"].map(String::from).to_vec(), true));
        for (text, want) in [
            (
                "agents.Codex = 'codex'",
                "agents.Codex: expected a list of words, a table with command and resume, or false",
            ),
            ("agents.Codex = {}", "agents.Codex: expected a list of words, a table with command and resume, or false"),
            (
                "agents.Codex = { 1 }",
                "agents.Codex: expected a list of words, a table with command and resume, or false",
            ),
            ("agents = 1", "agents: expected a table"),
            ("review = {}", "review: expected text or a list of words"),
            ("review = false", "review: expected text or a list of words"),
            ("editor = ' '", "editor: expected text or a list of words"),
            ("editor = {}", "editor: expected text or a list of words"),
            ("editor = 1", "editor: expected text or a list of words"),
        ] {
            let l = read(&format!("ottertty.{text}"));
            assert_eq!((l.config, l.problems), (Config::default(), vec![want.to_owned()]), "{text}");
        }
    }

    #[test]
    fn the_editor_opens_the_settings_and_the_changes() {
        let run = |words: &[String], dir: &Path| {
            let mut c = std::process::Command::new(&words[0]);
            c.args(&words[1..]).current_dir(dir).env("EDITOR", "echo from the environment");
            let out = c.stdin(std::process::Stdio::null()).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let dir = std::env::temp_dir().join(format!("ottertty-editor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let editor = |text: &str| read(&format!("ottertty.editor = {text}")).config;

        assert_eq!(run(&Config::default().edit("a b.lua"), &dir), "from the environment a b.lua\n");
        assert_eq!(run(&editor("'echo  --wait'").edit("a b.lua"), &dir), "--wait a b.lua\n");
        assert_eq!(run(&editor("{ 'echo', 'x  y' }").edit("a b.lua"), &dir), "x  y a b.lua\n");

        // Editors that print how they were called.
        use std::os::unix::fs::PermissionsExt;
        let tools = dir.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        for name in ["nvim", "nano", "code", "hx", "other"] {
            let file = tools.join(name);
            std::fs::write(&file, "#!/bin/sh\nprintf '%s|' \"$@\"").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for (name, want) in [
            ("nvim", "-x|+call cursor(4,2)|/a b|"),
            ("nano", "-x|+4,2|/a b|"),
            ("code", "-x|-g|/a b:4:2|"),
            ("hx", "-x|/a b:4:2|"),
            ("other", "-x|/a b|"),
        ] {
            let c = editor(&format!("{{ '{}', '-x' }}", tools.join(name).display()));
            assert_eq!(run(&c.edit_at("/a b", Some(4), Some(2)), &dir), want);
            assert_eq!(run(&c.edit_at("/a b", None, None), &dir), "-x|/a b|");
        }
        assert_eq!(run(&Config::default().edit_at("a b", Some(4), None), &dir), "from the environment a b\n");
        std::fs::remove_dir_all(&tools).unwrap();

        let git = "git init -q; echo old >f; git add f; git -c user.name=a -c user.email=a@b commit -qm a";
        run(&["/bin/sh", "-c", git].map(String::from), &dir);
        let (review, stays) = editor("'cat'").review();
        assert!(!stays && run(&review, &dir).starts_with("There are no changes"));
        std::fs::write(dir.join("f"), "new\n").unwrap();
        std::fs::write(dir.join("untracked"), "").unwrap();
        let seen = run(&review, &dir);
        assert!(seen.starts_with(" M f\n?? untracked\n\ndiff --git") && seen.ends_with("-old\n+new\n"), "{seen}");
        // The file is gone when the editor has ended.
        let file = run(&editor("'echo'").review().0, &dir);
        assert!(file.ends_with("/changes.diff\n") && !Path::new(file.trim()).exists(), "{file}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_agent_says_how_it_continues() {
        let trust = |text: &str| {
            let l = read(&format!("local o = ottertty\n{text}"));
            assert_eq!(l.problems, [""; 0], "{text}");
            (l.config.agents, l.config.restore.trust)
        };
        let is = |w: &str| TrustWord::Is(w.into());
        let default = RestoreSettings::default().trust;
        let (all, rules) = trust("o.agents.Mine = { command = { 'mine' }, resume = { 'mine', '-r', o.uuid } }");
        let mine = vec![is("mine"), is("-r"), TrustWord::Uuid];
        assert_eq!((all.last().unwrap().name.as_str(), rules.last()), ("Mine", Some(&mine)));
        assert_eq!(rules.len(), default.len() + 1);
        // Another command, or not being offered, changes nothing about conversations that run.
        assert_eq!(trust("o.agents = { ['Claude Code'] = { 'claude', '--continue' }, Codex = false }").1, default);
        let (all, rules) = trust("o.agents.Codex = { resume = false }");
        assert_eq!((all.len(), all[1].command.join(" ")), (agents::known().len(), "codex".to_owned()));
        assert!(rules.len() == default.len() - 1 && rules.iter().all(|r| r[0] != is("codex")));
        for (text, want) in [
            ("Codex = { resume = { o.any } }", "agents.Codex.resume: expected false, or a list: a program's name"),
            ("Codex = { resume = true }", "agents.Codex.resume: expected false, or a list: a program's name"),
            ("Codex = { start = 1 }", "agents.Codex.start: there is no such setting"),
            ("New = { resume = { 'new' } }", "agents.New: a new agent needs a command"),
        ] {
            let l = read(&format!("local o = ottertty\no.agents = {{ {text} }}"));
            assert!(l.problems.len() == 1 && l.problems[0].starts_with(want), "{:?}", l.problems);
            assert_eq!(l.config, Config::default(), "{text}");
        }
    }

    #[test]
    fn a_rule_names_its_program() {
        let l = read("local o = ottertty\no.trust()\no.trust(o.any)\no.trust('a', 5)\no.trust('a', {})\no.trust('ok')");
        assert_eq!(l.problems.len(), 4, "{:?}", l.problems);
        assert!(l.problems[1].starts_with("line 3: expected a program's name"), "{:?}", l.problems);
        assert_eq!(l.config.restore.trust.last().unwrap(), &[TrustWord::Is("ok".into())]);
    }

    #[test]
    fn a_mistake_spares_the_rest() {
        let l = read(
            "local o = ottertty\no.font = { family = 3, size = 15, colour = 1 }\no.theme.dark = 'nope'\n\
             o.option_as_alt = 'yes'\no.tabs = 1\no.bind('cmd-x', 'fly')\no.bind('x', 'zoom_pane')\no.unbind('y')\n\
             o.bind('cmd-y', 5)\no.themes.a = { foreground = '#fff' }\no.themes.b = { background = '#000000' }",
        );
        assert_eq!(l.config, Config { font_size: 15., ..Config::default() });
        assert_eq!((l.failed, l.binds), (false, vec![]));
        assert_eq!(
            l.problems,
            [
                "line 6: there is no command \"fly\"",
                "line 7: \"x\" is not a shortcut like \"cmd-shift-d\"",
                "line 8: \"y\" is not a shortcut like \"cmd-shift-d\"",
                "line 9: expected a command's name or a function",
                "font.colour: there is no such setting",
                "font.family: expected text in quotes",
                "option_as_alt: expected true or false",
                "tabs: there is no such setting",
                "theme.dark: there is no theme \"nope\"",
                "themes.a.foreground: expected a color like \"#1e1e2e\"",
                "themes.b: a theme needs base, or foreground, background and palette",
            ]
        );
        for size in ["0", "5.9", "1000", "0/0", "'big'", "-3", "{}"] {
            let l = read(&format!("ottertty.font.size = {size}"));
            assert_eq!((l.config.font_size, l.problems.len()), (13., 1), "{size}");
        }
    }

    #[test]
    fn broken_code_discards_the_file_and_names_the_line() {
        for (text, want) in [
            ("ottertty.font.size = 20\nlocal = 3", "line 2: "),
            ("ottertty.font.size = 20\n\nerror('oops')", "line 3: oops"),
            ("ottertty.font.size = 20\nottertty.send('x')", "line 2: this only works"),
            ("ottertty.font.size = 20\nnothing.x = 1", "line 2: "),
            ("while true do end", "line 1: the code ran for too long"),
        ] {
            let l = read(text);
            assert_eq!((l.config, l.failed, l.problems.len()), (Config::default(), true, 1), "{text}");
            assert!(l.problems[0].starts_with(want), "{:?}", l.problems);
        }
        assert_eq!(read("ottertty = 5").problems, [""; 0]);
        assert_eq!(read("ottertty.font = 5").problems, ["font: expected a table"]);
    }

    #[test]
    fn functions_ask_for_things() {
        let l = read(
            "local o, n = ottertty, 0\n\
             o.bind('cmd-g', function()\n\
               n = n + 1\n\
               local p = o.pane()\n\
               if p.command == 'nvim' then o.send(':w\\r') return end\n\
               o.split('down', { command = { 'lazygit', '-p' }, directory = p.directory, focus = false })\n\
               o.tab { label = 'n' .. n, command = 'echo $X', env = { X = '1' }, keep_open = true }\n\
               o.run('zoom_pane')\n\
               o.float { command = { 'htop' } }\n\
             end, 'Git')\n\
             o.bind('cmd-e', function() o.send('x') o.split('sideways') end)\n\
             o.bind('cmd-o', function() o.split('up', { colour = 1 }) end)\n\
             o.bind('cmd-l', function() while true do end end)",
        );
        assert_eq!(l.problems, [""; 0]);
        assert_eq!(l.binds[0], ("cmd-g".into(), Job::Function(0, Some("Git".into()))));
        let at = |command: &str| Current { command: command.into(), directory: "/tmp".into(), ..Current::default() };
        assert_eq!(l.call(0, at("nvim")).unwrap(), [Effect::Send(":w\r".into())]);
        let git = Program {
            command: vec!["lazygit".into(), "-p".into()],
            directory: Some("/tmp".into()),
            ..Program::default()
        };
        let echo = Program {
            command: ["/bin/sh", "-c", "echo $X"].map(String::from).into(),
            env: BTreeMap::from([("X".into(), "1".into())]),
            keep_open: true,
            ..Program::default()
        };
        assert_eq!(
            l.call(0, at("zsh")).unwrap(),
            [
                Effect::Split { side: Side::Down, program: git, focus: false },
                // The second call: functions keep their variables.
                Effect::Tab { label: Some("n2".into()), program: echo, focus: true },
                Effect::Command("zoom_pane".into()),
                Effect::Float(Program { command: vec!["htop".into()], ..Program::default() }),
            ]
        );
        assert_eq!(l.call(1, at("")).unwrap_err(), "line 11: expected left, right, up or down");
        assert_eq!(l.call(2, at("")).unwrap_err(), "line 12: unknown option \"colour\"");
        assert_eq!(l.call(3, at("")).unwrap_err(), "line 13: the code ran for too long");
        assert_eq!(l.call(0, at("nvim")).unwrap().len(), 1, "a failure doesn't break the others");
    }

    #[test]
    fn files_can_load_each_other() {
        let dir = std::env::temp_dir().join(format!("ottertty-config-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("fonts.lua"), "return { size = 20 }").unwrap();
        let l = parse("ottertty.font = require('fonts')", Some(&dir), NAMES);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((l.config.font_size, l.problems), (20., vec![]));
    }
}
