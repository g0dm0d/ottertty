# ottertty architecture

How ottertty is built, and why. To build and test it, see [CONTRIBUTING.md](../CONTRIBUTING.md).

## Stack

| Layer | Choice |
|---|---|
| Language | Rust 2024, version 1.100.1 pinned in `rust-toolchain.toml` |
| Emulation | `libghostty-vt` from `uzaaft/libghostty-rs`, pinned by `rev`, `vendored` feature. Needs Zig 0.17.x. `ReleaseFast` is set explicitly |
| GUI | `gpui` + `gpui_platform` `=0.3.0`. The palette is our own: a text field and a list didn't justify the 68 packages of `gpui-component` |
| Terminal drawing | Our own GPUI `Element`: rows cached by dirty flags, plain cells drawn with `paint_glyph` from a glyph cache |
| PTY | `portable-pty` |
| Server | `tokio` for sockets, one thread per terminal |
| API | `serde` + `schemars` (JSON Schema for `api describe`) |
| CLI | `clap`, with `--json` everywhere |
| Config | Lua 5.4 through `mlua`, built in, reloaded when saved. It runs in the window; the server has no settings |
| Logs and errors | `tracing`, `thiserror`/`anyhow` |

**License.** `GPL-3.0-only`, because kitty is GPLv3. MIT and Apache-2.0 code is compatible with it. Code ported from kitty keeps its copyright notices.

## Design

```
ottertty (GUI, GPUI) ─┐
ottertty CLI ─────────┼─ Unix socket ─ ottertty server ─ PTY ─ shell / agent
remote client ────────┘                  ├ Terminal (libghostty-vt), history
  via ssh … ottertty server proxy        ├ sessions, layout, statuses
                                         └ snapshots on disk
```

- **Model:** session → tab → pane. IDs never change, labels are optional. The layout is a tree of splits.
- **Terminal data:** the server holds the reference `Terminal`. An attaching client gets a snapshot, then the raw PTY bytes, and keeps its own copy. Scrolling, selection and search are then local and fast. Rejected: sending cell diffs, which needs a large protocol of its own and adds latency to every scroll.
- **Rules for copies:**
  - Only the server answers queries from programs (DA, OSC `?`).
  - Resizes travel in the same ordered stream as the bytes.
  - A client that falls behind stops getting the stream. Once its queue is empty, it gets a new snapshot. The snapshot doesn't count toward the queue limit.
  - The copy's screen and cursor equal the reference. The depth of the oldest history may differ, so history row numbers aren't shared between server and clients.
  - A client with a different snapshot format version gets a clear error.
- **Pane size** is set by the client that typed last.
- **Protocol:** framed messages over one connection. Control is JSON (requests, responses, events), terminal data is binary. One connection means SSH works over stdio with no open ports.
- **Access:** directory `0700`, socket `0600`, uid check. Any process of the same user can control every pane, and the docs say so plainly.

- **macOS permissions** belong to the app, not to single programs. The server in the app is "responsible" for its panes, since the window that started it may end before them (`responsible.rs`). It carries the app's identifier and `Info.plist`, and every build meets the same designated requirement (`bundle-macos.sh`).

**Crates** (`crates/`): `ottertty-proto` (frames, API types), `ottertty-core` (sessions, layout, statuses; no I/O), `ottertty-vt` (the only wrapper around `libghostty-vt`), `ottertty-server`, `ottertty-cli` (the `ottertty` binary), `ottertty-app` (GUI), `ottertty-agents` (skill and hook installation).

## Terminal protocols

- **From libghostty:** VT/xterm, truecolor, kitty keyboard, kitty graphics, OSC 8, 52 and 133, bracketed paste, mouse. Reading the clipboard with OSC 52 is off by default.
- **[OSC 7501](https://www.superlogical.com/rex/docs/build/program-status), program status:**
  - Storage and priorities are ported from kitty's `kitty/program_status.py`, with its tests.
  - Up to 256 records per pane, with priority `blocked > error > done > working > idle`.
  - `working` and `blocked` are dropped when the process exits or a new prompt starts (OSC 133 A). `done` and `error` stay until the user looks.
  - Notifications are rate limited.
- **[OSC 7577](https://www.superlogical.com/rex/docs/build/program-resume), program resume:** libghostty has no support, so it arrives through the unknown sequence callback. We check `mac`, `time` and `pid`, and run a command only under an explicit trust rule.
- **Shell integration:** scripts from Ghostty's `src/shell-integration`, checking the license of each file. The zsh and bash ones are GPLv3.

## Agent integration

- `ottertty skill setup | status | remove | show`, with `--dry-run`. Claude Code and Codex first, then OpenCode and Pi.
- The installed skill is a stub that tells the agent to run `ottertty skill show`. The guide ships in the binary, so it never goes stale.
- A `SessionStart` hook tells the agent its `OTTERTTY_PANE`. Statuses need no hooks: the agents send OSC 7501 themselves.
- Other tools' hooks are kept: we add our entry and remove only ours. Outside ottertty the hook exits at once.

## Updates and crashes

An update of the server doesn't end programs: it hands its panes to the new version and becomes it with `exec`, as the same process. A crash does end them. After a crash or a reboot, layout, history and agents' conversations come back; other programs are offered to run again at best.
