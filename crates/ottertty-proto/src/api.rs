//! Control messages, sent as JSON in control frames.
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;

// Handshake

/// The first message on a connection, from client to server.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub version: String,
    /// Snapshots are only exchanged when both sides use the same format.
    pub snapshot_format: String,
    pub encodings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Welcome {
    pub protocol: u32,
    pub version: String,
    pub snapshot_format: String,
    /// The control encoding the server picked. Only `json` exists so far.
    pub encoding: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelloReply {
    Welcome(Welcome),
    Error(ApiError),
}

// Envelopes

/// A request whose method and parameters are not checked yet.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// Anything the server sends after the handshake.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerMessage {
    Result { id: u64, result: Value },
    Error { id: Option<u64>, error: ApiError },
    Event(Event),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    UnknownMethod,
    InvalidParams,
    NotFound,
    Ambiguous,
    PaneExited,
    /// The pane can't take the command right now, like a shell still running a command.
    Busy,
    HasSessions,
    Unsupported,
    SpawnFailed,
    /// The server goes on as it was.
    UpdateFailed,
    Internal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, thiserror::Error)]
#[error("{message}")]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        ApiError { code, message: message.into() }
    }
}

// Shared types

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionInfo {
    pub id: String,
    pub label: Option<String>,
    pub tabs: Vec<TabInfo>,
    /// The ID of the tab on screen.
    pub current_tab: String,
    /// Larger for sessions used more recently.
    pub used: u64,
}

impl SessionInfo {
    pub fn panes(&self) -> impl Iterator<Item = &PaneInfo> {
        self.tabs.iter().flat_map(|t| &t.panes)
    }

    /// The tab on screen.
    pub fn current(&self) -> Option<&TabInfo> {
        self.tabs.iter().find(|t| t.id == self.current_tab)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TabInfo {
    pub id: String,
    pub label: Option<String>,
    /// The ID of the focused pane.
    pub active_pane: String,
    /// Whether the focused pane of the layout covers the whole tab.
    pub zoomed: bool,
    pub layout: LayoutInfo,
    /// Those of the layout, then those that float.
    pub panes: Vec<PaneInfo>,
    /// The pane that lies over the layout. While there is one, it has the focus.
    #[serde(default)]
    pub floating: Option<FloatingInfo>,
    /// The IDs of all floating panes, also of hidden ones. The one used last is at the end.
    #[serde(default)]
    pub floats: Vec<String>,
}

impl TabInfo {
    /// The focused pane of the layout, which may be under a floating one.
    pub fn under(&self) -> &str {
        self.floating.as_ref().map_or(&self.active_pane, |f| &f.over)
    }

    /// Whether the pane is on screen when the tab is.
    pub fn shows(&self, pane: &str) -> bool {
        if self.floats.iter().any(|f| f == pane) {
            return self.active_pane == pane;
        }
        self.panes.iter().any(|p| p.id == pane) && (!self.zoomed || self.under() == pane)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FloatingInfo {
    pub pane: String,
    pub spot: Spot,
    /// The pane of the layout that gets the focus once this one is hidden.
    pub over: String,
}

/// The place of a floating pane. 10000 is the width or height of the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Spot {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayoutInfo {
    Pane {
        pane: String,
    },
    /// Each child's share is its weight out of the sum of `weights`.
    Split {
        direction: Direction,
        children: Vec<LayoutInfo>,
        weights: Vec<u32>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Side by side.
    Row,
    /// One above another.
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PaneInfo {
    pub id: String,
    /// The program in the foreground, or the one that has exited.
    pub command: String,
    pub directory: String,
    pub title: String,
    pub cols: u16,
    pub rows: u16,
    /// Present once the program has ended. Such a pane exists only with `keep_open`.
    pub exit: Option<ExitInfo>,
    /// The most urgent of what the pane's programs say about themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusInfo>,
    /// How the program is started again after a restart of the server, if that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<ResumeInfo>,
    /// Present if the pane's shell tells ottertty about its commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<ShellInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShellInfo {
    /// The command line that runs, empty if the shell doesn't tell. Null while the shell waits for one.
    pub running: Option<String>,
    /// The exit code of the last command.
    pub exit: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResumeInfo {
    pub command: Vec<String>,
    /// It starts by itself. Otherwise the user is asked.
    pub trusted: bool,
}

/// What a program says about itself, through OSC 7501 or `pane.report`. All texts come from
/// the program and may be untrue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusInfo {
    pub state: State,
    /// What a blocked program needs, if it said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BlockedKind>,
    /// In percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// The part of the work this is about. Empty for all of it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// Later ones are more urgent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Idle,
    Working,
    /// Finished, and the user hasn't looked yet.
    Done,
    /// Failed, and the user hasn't looked yet.
    Error,
    /// Can't go on without the user.
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlockedKind {
    Permission,
    Question,
    Auth,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExitInfo {
    /// 128 plus the signal's number if a signal ended the program, as in a shell.
    pub code: u32,
    /// The signal that ended the program, if one did.
    pub signal: Option<String>,
}

// Parameters and results

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServerStatus {
    pub version: String,
    pub protocol: u32,
    pub pid: u32,
    pub socket: String,
    pub uptime_seconds: u64,
    pub sessions: usize,
    pub clients: usize,
    /// Differs between servers built from different sources. Empty if the server is too old to say.
    #[serde(default)]
    pub build: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateParams {
    /// The absolute path of the ottertty to go on with. Null for the server's own file, which may
    /// have been replaced.
    #[serde(default)]
    pub program: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StopParams {
    /// Stop even if sessions exist. Their programs are ended.
    #[serde(default)]
    pub force: bool,
    /// Start the installed version again afterwards, which restores the sessions.
    #[serde(default)]
    pub restart: bool,
    /// The absolute path of the ottertty to start then. Null for the server's own file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    #[serde(default)]
    pub label: Option<String>,
    /// An absolute path. The home directory by default.
    #[serde(default)]
    pub directory: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// The program and its arguments. A login shell by default.
    #[serde(default)]
    pub command: Vec<String>,
    /// Run the command as a job of a login shell that stays afterwards.
    #[serde(default)]
    pub in_shell: bool,
    /// Keep the pane readable after the program ends.
    #[serde(default)]
    pub keep_open: bool,
    #[serde(default)]
    pub cols: Option<u16>,
    #[serde(default)]
    pub rows: Option<u16>,
}

/// What to run in a new pane of an existing session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Program {
    /// An absolute path. By default the directory of the pane it starts from.
    #[serde(default)]
    pub directory: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// The program and its arguments. A login shell by default.
    #[serde(default)]
    pub command: Vec<String>,
    /// Run the command as a job of a login shell that stays afterwards.
    #[serde(default)]
    pub in_shell: bool,
    /// Keep the pane readable after the program ends.
    #[serde(default)]
    pub keep_open: bool,
}

/// The session, the new tab's label, and what to run in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CreateTabParams {
    pub session: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(flatten)]
    pub program: Program,
    /// Show the new tab.
    #[serde(default)]
    pub focus: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TabParams {
    /// A tab ID or a unique prefix of one.
    pub tab: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameTabParams {
    pub tab: String,
    /// `null` removes the label.
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveTabParams {
    pub tab: String,
    /// The new position in the session, from 0. Past the end means the end.
    pub index: usize,
}

/// The pane to split, named by `pane` or `session`, and what to run next to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SplitParams {
    #[serde(flatten)]
    pub target: Target,
    pub side: Side,
    #[serde(flatten)]
    pub program: Program,
    /// Focus the new pane.
    #[serde(default)]
    pub focus: bool,
}

/// The pane to move, named by `pane` or `session`, and either `beside` with `side`, or `new_tab_in`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MovePaneParams {
    #[serde(flatten)]
    pub target: Target,
    /// The pane to go next to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beside: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// The session that gets a new tab with this pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_tab_in: Option<String>,
    /// Focus the pane in its new place.
    #[serde(default)]
    pub focus: bool,
}

/// The pane, named by `pane` or `session`, and either the pane `with` or its neighbor on a `side`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SwapParams {
    #[serde(flatten)]
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
}

/// The pane, named by `pane` or `session`, and which of its edges moves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GrowParams {
    #[serde(flatten)]
    pub target: Target,
    pub side: Side,
    /// In percent of the tab. A negative number makes the pane smaller.
    pub percent: i32,
}

/// The pane, named by `pane` or `session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FocusParams {
    #[serde(flatten)]
    pub target: Target,
    /// Focus the neighbor on this side instead. Without one, the focus stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
}

/// The pane, named by `pane` or `session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ZoomParams {
    #[serde(flatten)]
    pub target: Target,
    /// Switches between the two if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoomed: Option<bool>,
}

/// A pane of the tab, named by `pane` or `session`, and which floating pane is meant: the one
/// opened with the same command, or without a command the one used last.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FloatParams {
    #[serde(flatten)]
    pub target: Target,
    #[serde(flatten)]
    pub program: Program,
    /// Open another one even if there is one.
    #[serde(default)]
    pub new: bool,
    /// Switches between the two if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<bool>,
}

/// The floating pane, named by `pane` or `session`, and its new place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaceFloatingParams {
    #[serde(flatten)]
    pub target: Target,
    pub spot: Spot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeightsParams {
    pub tab: String,
    /// Which split: child numbers from the root of the layout. Empty for the root itself.
    pub path: Vec<usize>,
    /// One for each child, none of them 0.
    pub weights: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClosedKind {
    Pane,
    Tab,
    Session,
}

/// Something that was closed and can be opened again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClosedInfo {
    pub id: String,
    pub kind: ClosedKind,
    pub session: String,
    pub session_label: Option<String>,
    pub tab_label: Option<String>,
    /// Of the pane that had the focus, like the command and the directory.
    pub title: String,
    pub command: String,
    pub directory: String,
    pub panes: usize,
    pub seconds_ago: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClosedInfos {
    /// The newest first.
    pub closed: Vec<ClosedInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReopenParams {
    /// An ID from `closed.list`. The newest if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Where a pane is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PanePlace {
    pub session: String,
    pub tab: String,
    pub pane: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionList {
    pub sessions: Vec<SessionInfo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionParams {
    /// A session ID, a label, or a unique ID prefix.
    pub session: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameParams {
    pub session: String,
    /// `null` removes the label.
    pub label: Option<String>,
}

/// Names a pane directly, or through its session. Exactly one field is set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Target {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// Names a pane directly with `pane`, or through its session with `session`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaneParams {
    #[serde(flatten)]
    pub target: Target,
}

/// The pane, named by `pane` or `session`, and the text to type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WriteParams {
    #[serde(flatten)]
    pub target: Target,
    pub text: String,
}

/// The pane, named by `pane` or `session`, and the keys to press in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SendKeyParams {
    #[serde(flatten)]
    pub target: Target,
    /// Such as `enter`, `ctrl+c` or `shift+tab`.
    pub keys: Vec<String>,
}

/// The pane, named by `pane` or `session`, and the command line to type into it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunLineParams {
    #[serde(flatten)]
    pub target: Target,
    /// One command line. Not empty, and without control characters.
    pub line: String,
}

/// What a command line did. Its output follows in capture frames.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LineResult {
    pub stream: u32,
    pub pane: String,
    /// Null if the shell didn't run the line.
    pub exit: Option<i32>,
    /// Whether the start of the output is missing because the history is full.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptureFormat {
    #[default]
    Text,
    Vt,
    Html,
}

/// The pane, named by `pane` or `session`, and the output format.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureParams {
    #[serde(flatten)]
    pub target: Target,
    #[serde(default)]
    pub format: CaptureFormat,
    /// Join lines that the terminal wrapped.
    #[serde(default)]
    pub unwrap: bool,
}

/// A color, written in JSON as `"#rrggbb"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 3]);

impl Color {
    /// Reads `"#rrggbb"`, and returns None for anything else.
    fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some(Color([r, g, b]))
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let [r, g, b] = self.0;
        serializer.collect_str(&format_args!("#{r:02x}{g:02x}{b:02x}"))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Color::parse(&text).ok_or_else(|| {
            <D::Error as serde::de::Error>::invalid_value(
                serde::de::Unexpected::Str(&text),
                &"a color like \"#rrggbb\"",
            )
        })
    }
}

impl JsonSchema for Color {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Color".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::Color").into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": "^#[0-9a-fA-F]{6}$",
        })
    }
}

/// The colors that programs are told about. The palette has exactly 16 colors:
/// the normal ones, then the bright ones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppearanceParams {
    pub foreground: Color,
    pub background: Color,
    pub cursor: Color,
    pub palette: Vec<Color>,
    pub dark: bool,
}

/// The pane, named by `pane` or `session`, and its new size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResizeParams {
    #[serde(flatten)]
    pub target: Target,
    pub cols: u16,
    pub rows: u16,
    /// Size of a cell in pixels, for programs that ask. Both must be set or both left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_width: Option<u16>,
    /// The height of a cell in pixels, paired with [`cell_width`](Self::cell_width).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_height: Option<u16>,
}

/// Text to look for in a pane, named by `pane` or `session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SearchParams {
    #[serde(flatten)]
    pub target: Target,
    /// Not empty. ASCII letters match in either case.
    pub text: String,
    /// How many lines to send at most.
    pub limit: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SearchResult {
    /// How many lines have the text.
    pub total: usize,
    /// The newest of them, newest first. Very long ones are cut.
    pub lines: Vec<String>,
}

/// Names of files as they stand in a pane, which is named by `pane` or `session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FindFileParams {
    #[serde(flatten)]
    pub target: Target,
    /// Absolute, from `~/`, or relative to the pane's directory or the repository around it.
    /// The first 16 count.
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FoundFile {
    /// Which of the names it was, from 0.
    pub index: usize,
    /// The absolute path.
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FindFileResult {
    /// The first name that there is a file for.
    pub file: Option<FoundFile>,
}

/// The stream whose frames carry the data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StreamInfo {
    pub stream: u32,
    pub pane: String,
    /// For a capture: whether the start is missing because the history is full.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StreamParams {
    pub stream: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessInfo {
    pub pane: String,
    /// The process the pane started.
    pub pid: Option<u32>,
    pub foreground_pid: Option<u32>,
    pub command: String,
    pub directory: String,
    pub exit: Option<ExitInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeParams {
    /// Only events of this session.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Subscribed {
    /// The sequence number of the last event before the subscription.
    pub seq: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MethodList {
    pub methods: Vec<MethodSummary>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MethodSummary {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DescribeParams {
    pub method: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MethodDescription {
    pub name: String,
    pub description: String,
    pub params: Value,
    pub result: Value,
}

pub struct Method {
    pub name: &'static str,
    pub description: &'static str,
    params: fn() -> schemars::Schema,
    result: fn() -> schemars::Schema,
}

impl Method {
    pub fn describe(&self) -> MethodDescription {
        MethodDescription {
            name: self.name.into(),
            description: self.description.into(),
            params: (self.params)().to_value(),
            result: (self.result)().to_value(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReportParams {
    #[serde(flatten)]
    pub target: Target,
    /// Null removes the status with this `id` and those beneath it.
    pub state: Option<State>,
    #[serde(default)]
    pub kind: Option<BlockedKind>,
    /// In percent, while working or blocked.
    #[serde(default)]
    pub progress: Option<u8>,
    /// Names separated by slashes, for one part of the work. Empty for all of it.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub message: String,
    /// The caller's process group, if the caller ends right after this call. The status then
    /// isn't tied to it.
    #[serde(default)]
    pub caller_group: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReportResumeParams {
    #[serde(flatten)]
    pub target: Target,
    /// Continues what the caller's program does now.
    pub command: Vec<String>,
    pub directory: String,
    /// The calling process. The program is the nearest of its ancestors that is not a shell.
    pub caller: i32,
}

/// What a restart of the server brings back. The server remembers it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestoreSettings {
    /// Commands that may start by themselves; by default those that continue the conversations of
    /// known agents. A command must match all words of a rule, and the first one can only be `is`.
    #[serde(default = "agents")]
    pub trust: Vec<Vec<TrustWord>>,
    /// Whether anything starts by itself.
    #[serde(default = "yes")]
    pub resume: bool,
    /// Whether history is kept on the disk.
    #[serde(default = "yes")]
    pub save_history: bool,
    /// Whether new shells tell ottertty about their prompts and commands.
    #[serde(default = "yes")]
    pub shell_integration: bool,
    /// The shell of new panes: a path, or a name to look up in PATH. None is the user's own.
    // Left out if unset, so that older servers understand the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    /// How much history new panes keep, in MB. None is the usual amount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrollback: Option<u32>,
}

fn yes() -> bool {
    true
}

/// The same as in the client's agents.lua, for a server that no window has told its settings yet.
/// These only open a conversation, and then wait for the user.
fn agents() -> Vec<Vec<TrustWord>> {
    use TrustWord::{Is, Uuid};
    let agent = |program: &str, resume: &str| vec![Is(program.into()), Is(resume.into()), Uuid];
    vec![agent("claude", "--resume"), agent("codex", "resume"), agent("pi", "--session")]
}

impl Default for RestoreSettings {
    fn default() -> Self {
        RestoreSettings {
            trust: agents(),
            resume: true,
            save_history: true,
            shell_integration: true,
            shell: None,
            scrollback: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrustWord {
    Is(String),
    Uuid,
    Any,
}

macro_rules! methods {
    ($($variant:ident($params:ty) -> $result:ty = $name:literal, $description:literal;)*) => {
        /// A request with checked parameters.
        #[derive(Clone, Debug, PartialEq)]
        pub enum Call { $($variant($params),)* }

        impl Call {
            pub fn parse(method: &str, params: Value) -> Result<Self, ApiError> {
                let params = if params.is_null() { Value::Object(Default::default()) } else { params };
                match method {
                    $($name => serde_json::from_value(params).map(Call::$variant)
                        .map_err(|e| ApiError::new(ErrorCode::InvalidParams, format!("{method}: {e}"))),)*
                    _ => Err(ApiError::new(ErrorCode::UnknownMethod, format!("unknown method: {method}"))),
                }
            }

            pub fn method(&self) -> &'static str {
                match self { $(Call::$variant(_) => $name,)* }
            }

            pub fn params(&self) -> Value {
                match self { $(Call::$variant(p) => serde_json::to_value(p),)* }.expect("parameters serialize")
            }
        }

        pub const METHODS: &[Method] = &[$(Method {
            name: $name,
            description: $description,
            params: || schemars::schema_for!($params),
            result: || schemars::schema_for!($result),
        },)*];
    };
}

methods! {
    ServerStatus(Empty) -> ServerStatus = "server.status", "Reports the server's version, address and load.";
    ServerUpdate(UpdateParams) -> Empty = "server.update", "Replaces the server with another version while programs run. There is an answer only if that can't be done: otherwise the connection closes, and the next one reaches the new server.";
    ServerStop(StopParams) -> Empty = "server.stop", "Stops the server. Refuses while sessions exist, unless forced.";
    ServerSetAppearance(AppearanceParams) -> Empty = "server.set_appearance", "Sets the colors that programs are told about. The last client to call it wins.";
    ServerSetRestore(RestoreSettings) -> Empty = "server.set_restore", "Sets what a restart of the server brings back. The last client to call it wins.";
    SessionCreate(CreateParams) -> SessionInfo = "session.create", "Starts a program in a new session with one tab and one pane.";
    SessionList(Empty) -> SessionList = "session.list", "Lists sessions, oldest first.";
    SessionGet(SessionParams) -> SessionInfo = "session.get", "Returns one session.";
    SessionRename(RenameParams) -> SessionInfo = "session.rename", "Changes or removes a session's label.";
    SessionClose(SessionParams) -> Empty = "session.close", "Closes a session and ends its programs.";
    TabCreate(CreateTabParams) -> PanePlace = "tab.create", "Starts a program in a new tab at the end of a session.";
    TabRename(RenameTabParams) -> Empty = "tab.rename", "Changes or removes a tab's label.";
    TabMove(MoveTabParams) -> Empty = "tab.move", "Changes a tab's position in its session.";
    TabClose(TabParams) -> Empty = "tab.close", "Closes a tab and ends its programs.";
    PaneGet(PaneParams) -> PanePlace = "pane.get", "Returns the session and tab a pane is in.";
    PaneSplit(SplitParams) -> PanePlace = "pane.split", "Starts a program in a new pane next to another one.";
    PaneMove(MovePaneParams) -> PanePlace = "pane.move", "Moves a pane next to another one or into a new tab. Its program keeps running.";
    PaneSwap(SwapParams) -> PanePlace = "pane.swap", "Trades the places of two panes.";
    PaneTurn(PaneParams) -> Empty = "pane.turn", "Turns the layout of the tab a pane is in: panes side by side come to stand one above another, and the other way round.";
    PaneGrow(GrowParams) -> Empty = "pane.grow", "Moves an edge of a pane, so it gets larger or smaller.";
    PaneFocus(FocusParams) -> PanePlace = "pane.focus", "Focuses a pane, or its neighbor on one side, and shows its tab.";
    PaneZoom(ZoomParams) -> Empty = "pane.zoom", "Makes a pane cover its whole tab, or ends that. The pane gets the focus in its tab.";
    PaneFloat(FloatParams) -> PanePlace = "pane.float", "Shows a floating pane over the layout of a tab, where it has the focus, or hides it. Opens one if there is none yet.";
    PanePlaceFloating(PlaceFloatingParams) -> Empty = "pane.place_floating", "Moves or resizes a floating pane. The place is made to fit into the tab.";
    LayoutSetWeights(WeightsParams) -> Empty = "layout.set_weights", "Changes the shares of the panes in one split.";
    PaneWrite(WriteParams) -> Empty = "pane.write", "Types text exactly as given.";
    PaneSendKey(SendKeyParams) -> Empty = "pane.send_key", "Presses keys, encoded the way the running program expects.";
    PaneRunLine(RunLineParams) -> PanePlace = "pane.run_line", "Types a command line into a shell that waits at an empty prompt, and presses Enter.";
    PaneRunLineWait(RunLineParams) -> LineResult = "pane.run_line_wait", "Like pane.run_line, but answers when the command has ended, and sends its output in capture frames.";
    PaneSearch(SearchParams) -> SearchResult = "pane.search", "Finds the lines on the screen and in the history that have a text.";
    PaneFindFile(FindFileParams) -> FindFileResult = "pane.find_file", "Finds the file that a name in a pane's text means, on the pane's computer.";
    PaneCapture(CaptureParams) -> StreamInfo = "pane.capture", "Sends the pane's history and screen in capture frames.";
    PaneProcess(PaneParams) -> ProcessInfo = "pane.process", "Reports what runs in a pane.";
    PaneResize(ResizeParams) -> Empty = "pane.resize", "Changes a pane's size.";
    PaneClear(PaneParams) -> Empty = "pane.clear", "Erases the history and asks the program to redraw. Does nothing while a full-screen program runs.";
    PaneAttach(PaneParams) -> StreamInfo = "pane.attach", "Opens a stream: a snapshot, then live output. It also accepts input frames.";
    PaneOpenInput(PaneParams) -> StreamInfo = "pane.open_input", "Opens a stream that only accepts input frames.";
    PaneDetach(StreamParams) -> Empty = "pane.detach", "Closes a stream. Its pane keeps running.";
    PaneReport(ReportParams) -> Empty = "pane.report", "Sets or removes a status, for programs that can't write OSC 7501 to the pane.";
    PaneReportResume(ReportResumeParams) -> Empty = "pane.report_resume", "Says how to continue the calling program after a restart, for programs that don't send OSC 7577.";
    PaneSeen(PaneParams) -> Empty = "pane.seen", "Removes the pane's done and error statuses, because the user has looked at it. A program that gave its name and still runs becomes idle.";
    PaneClose(PaneParams) -> Empty = "pane.close", "Closes a pane and ends its program.";
    ClosedList(Empty) -> ClosedInfos = "closed.list", "Lists the panes, tabs and sessions that were closed and can be opened again.";
    ClosedReopen(ReopenParams) -> PanePlace = "closed.reopen", "Opens again what was closed, in its old place and with its history, and focuses it. Agents go on with their conversation; other programs are offered.";
    EventsSubscribe(SubscribeParams) -> Subscribed = "events.subscribe", "Starts sending events on this connection.";
    ApiList(Empty) -> MethodList = "api.list", "Lists methods.";
    ApiDescribe(DescribeParams) -> MethodDescription = "api.describe", "Returns a method's JSON Schemas.";
}

// Events

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    /// Grows by one with every event on the server.
    pub seq: u64,
    pub session: String,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventKind {
    SessionCreated {
        label: Option<String>,
    },
    SessionRenamed {
        label: Option<String>,
    },
    SessionClosed,
    PaneCreated {
        pane: String,
    },
    PaneTitleChanged {
        pane: String,
        title: String,
    },
    PaneDirectoryChanged {
        pane: String,
        directory: String,
    },
    /// Another program came to the foreground.
    PaneProgramChanged {
        pane: String,
        command: String,
    },
    PaneExited {
        pane: String,
        exit: ExitInfo,
    },
    PaneClosed {
        pane: String,
    },
    /// A command was started in a shell that tells about its commands.
    PaneCommandStarted {
        pane: String,
        command: String,
    },
    PaneCommandEnded {
        pane: String,
        exit: Option<i32>,
    },
    /// Null when there is nothing to show any more.
    PaneStatusChanged {
        pane: String,
        status: Option<StatusInfo>,
    },
    /// Tabs, splits, focus or zoom changed. Ask for the session to see how.
    LayoutChanged,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_method_has_schemas_and_a_unique_name() {
        let mut names: Vec<_> = METHODS.iter().map(|m| m.name).collect();
        for m in METHODS {
            let d = m.describe();
            assert!(d.params.is_object() && d.result.is_object(), "{}", d.name);
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), METHODS.len());
    }

    #[test]
    fn calls_round_trip() {
        let call = Call::parse("pane.capture", json!({"session": "api", "format": "vt"})).unwrap();
        let Call::PaneCapture(p) = &call else { panic!("{call:?}") };
        assert_eq!((p.target.session.as_deref(), p.format, p.unwrap), (Some("api"), CaptureFormat::Vt, false));
        assert_eq!(Call::parse(call.method(), call.params()).unwrap(), call);
    }

    #[test]
    fn mistakes_have_different_codes() {
        let code = |m: &str, p| Call::parse(m, p).unwrap_err().code;
        assert_eq!(code("session.fly", json!({})), ErrorCode::UnknownMethod);
        assert_eq!(code("session.get", Value::Null), ErrorCode::InvalidParams);
        assert_eq!(code("session.create", json!({"lable": "x"})), ErrorCode::InvalidParams);
        assert!(Call::parse("session.list", Value::Null).is_ok());
    }

    #[test]
    fn server_messages_are_told_apart() {
        let back =
            |m: &ServerMessage| serde_json::from_str::<ServerMessage>(&serde_json::to_string(m).unwrap()).unwrap();
        let event = Event { seq: 3, session: "s_1".into(), kind: EventKind::PaneClosed { pane: "p_1".into() } };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({"seq": 3, "session": "s_1", "event": "pane_closed", "pane": "p_1"})
        );
        assert!(matches!(back(&ServerMessage::Event(event)), ServerMessage::Event(_)));
        assert!(matches!(
            back(&ServerMessage::Result { id: 1, result: Value::Null }),
            ServerMessage::Result { id: 1, .. }
        ));
        let e = ServerMessage::Error { id: None, error: ApiError::new(ErrorCode::InvalidRequest, "x") };
        assert!(matches!(back(&e), ServerMessage::Error { id: None, .. }));
    }

    #[test]
    fn colors_are_hex_strings() {
        assert_eq!(serde_json::to_value(Color([0, 0xab, 5])).unwrap(), "#00ab05");
        assert_eq!(serde_json::from_value::<Color>(json!("#00Ab05")).unwrap(), Color([0, 0xab, 5]));
        for bad in ["", "#", "red", "00ab05", "#00ab0", "#00ab055", "#+0ab05", "#00ab0ж"] {
            let error = serde_json::from_value::<Color>(json!(bad)).unwrap_err().to_string();
            assert!(error.contains(&format!("{bad:?}")), "{error}");
        }
    }
}
