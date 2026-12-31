# Using ottertty

The window, the command line, and what happens after a restart. See also [agents](AGENTS.md), [settings](SETTINGS.md) and [troubleshooting](TROUBLESHOOTING.md).

## The window

| Keys on macOS | |
|---|---|
| Cmd+P | palette: every command, tab and session |
| Cmd+I | inbox: what the programs in all sessions say about themselves |
| Cmd+B | sidebar: all sessions and their agents |
| Cmd+J | go to the next one that needs you, failed or finished |
| Cmd+Shift+A | start an installed agent in a new tab |
| Cmd+Shift+S | send the selection to an agent's pane, without Enter |
| Cmd+Shift+R | review the changes in a split at the right |
| Cmd+T, Cmd+N | new tab, new session; drag a tab to move it |
| Cmd+Option+N | new window with a new session; Cmd+click a session in the sidebar to open it in a window of its own |
| Cmd+Shift+N | connect to another computer |
| Cmd+D, Cmd+Shift+D | split right, split down |
| Cmd+R | turn the tab's layout: panes side by side go one above another, and back |
| Cmd+E | show a floating pane over the others, or hide it; its program goes on |
| Cmd+Option+H, J, K, L or arrows | focus the pane on that side |
| Cmd+Option+Shift+H, J, K, L or arrows | move the pane: it trades places with the one on that side |
| Cmd+Ctrl+H, J, K, L or arrows | move the divider, or the floating pane; the mouse works too |
| drag the bar at the top of a pane | to an edge of another pane: go next to it; to its middle: trade places; to a tab, to + or to a session in the sidebar: go there |
| Option+Left, Option+Right | one word back or forward, as the shells read it |
| Cmd+Left, Cmd+Right, Cmd+Backspace | the start and the end of the line, and delete up to the start |
| Cmd+Shift+Enter | zoom the pane, and back |
| Cmd+1 to Cmd+8, Cmd+9 | a tab by number, the last tab |
| Cmd+Option+[, Cmd+Option+] | move the tab to the left or right |
| Cmd+Shift+Down, Cmd+Shift+Up | the session after or before this one |
| Cmd+Up, Cmd+Down | the previous or next prompt, as the shells mark them |
| Cmd+Ctrl+1 to Cmd+Ctrl+8 | a session by number |
| Cmd+F | find on the screen and in its history; Enter goes to older matches, Shift+Enter to newer ones |
| Cmd+click | open the web address or the file under the mouse; while Cmd is held, it is underlined. On Linux Ctrl+click |
| Cmd+Shift+F | find in all panes of all sessions, on every connected computer |
| Cmd+W | close the pane and **end its program** |
| Cmd+Shift+T | open again what was closed last, and what was closed before that |
| Cmd+Shift+W, Cmd+Q | close the window, quit; programs keep running |
| Cmd+Ctrl+F | full screen, and back |
| Cmd+, | open the settings |

### The leader

Press Cmd+; (on Linux Ctrl+;), let go, and press one of these. If you wait a moment, the window shows them. Esc cancels.

| After the leader | |
|---|---|
| H, J, K, L | focus the pane on that side |
| V, - | split right, split down |
| Z, R, = | zoom the pane, turn the layout, make panes even |
| M | resize: H, J, K, L or arrows move the divider as often as you like, until Esc |
| X | close the pane and **end its program** |
| ; | the pane before this one |
| Space, / | palette, find |
| P, then … | pane: H, J, K, L move it; T to a new tab, N or B to the next or previous one; F floating pane |
| T, then … | tab: N new, R rename, H or L move, T the one before, X close |
| S, then … | session: N new, R rename, S the one before, W open one in a new window, X close |
| A, then … | agents: N new, W new in a worktree, I inbox, J next waiting, D review changes |
| O, then … | view: B sidebar, T theme, L look, F font, Z full screen, "," settings |

`o.leader = "ctrl-a"` makes it another key, and `o.leader = false` turns it off. Many more commands have no key yet and wait for one of yours, also for several keys one after another, as in tmux, Vim and Emacs: see [Keys](SETTINGS.md#keys).

On Linux Ctrl stands where Cmd is, with Shift added (Ctrl+Shift+P, Ctrl+Shift+D), because Ctrl without Shift belongs to the programs. Keys that programs hardly use go without Shift:

| Keys on Linux | |
|---|---|
| Ctrl+T | new tab |
| Ctrl+Shift+T | open again what was closed last |
| Ctrl+F, Ctrl+Shift+F | find in the pane, find in all panes |
| Ctrl+B | sidebar |
| Ctrl+1 to Ctrl+8, Ctrl+9 | a tab by number, the last tab |
| Alt+1 to Alt+8 | a session by number |
| Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+PageDown, Ctrl+PageUp | the next or previous tab |
| Ctrl+Alt+arrows | focus the pane on that side |
| Alt+Shift+arrows | move the pane to that side |
| Ctrl+Alt+Shift+arrows | move the divider, or the floating pane |
| Alt+Shift+PageUp, Alt+Shift+PageDown | move the tab to the left or right |
| Ctrl+Alt+R | turn the tab's layout |
| Ctrl+=, Ctrl+-, Ctrl+0 | larger, smaller and the usual font size |
| Ctrl+, | open the settings |

Ctrl+T, Ctrl+F and Ctrl+B take the keys from programs that use them: fzf has Ctrl+T, vim and less page with Ctrl+F and Ctrl+B, and tmux waits for Ctrl+B. `o.unbind("ctrl-b")` and the like gives a key back.

Cmd+B, or a click on the session's name in the tab bar, opens the sidebar: every session with its color, name and directory, and below each one a line for every pane with an agent — what it says and for how long. Click a session to switch to it, or an agent line to go to its pane. `o.sidebar = true` keeps it open at the start.

A floating pane is for something short: a look at `git status` over an agent, without squeezing it. It has the focus as long as you see it, and a click on another pane hides it. ❐ in a tab means that one is hidden there. Drag its title bar to move it, its edges to resize it; a double click on the bar puts it back, and Cmd+Shift+Enter makes it cover the tab. "Put Floating Pane into Layout" in the palette makes it a pane like the others. A program can have a key of its own; see `o.float` in [SETTINGS.md](SETTINGS.md).

The windows that were open when you quit are there again the next time, each with its session and in its place. Two windows can show the same session; then they share its current tab and focus. `ottertty open NAME` in a terminal brings the session's window to the front, or opens one in the running app.

## The command line

```sh
ottertty new api -c ~/code/api          # start a shell in a new session
ottertty send -s api 'npm test'         # type into it
ottertty send-key -s api enter          # press a key
ottertty capture -s api                 # print its history and screen
ottertty open api                       # look at it in a window
ottertty split right -s api             # another shell beside it
ottertty float -- lazygit               # a pane over the others; again: hide it
ottertty search "error:"                # find text in all panes and their history
ottertty swap right -s api              # trade places with the neighbor
ottertty turn -s api                    # side by side becomes one above another, and back
ottertty resize right 20 -s api         # wider by 20% of the tab
ottertty run --wait -s api -- npm test  # run in a pane below, print the output, return the exit code
ottertty run --here --wait -- npm test  # the same in a shell that is already open
ottertty ls                             # sessions, tabs and panes
ottertty agents                         # one line for every pane with a status
ottertty wait -s api --timeout 60       # wait for a status; 124 when the time is up
ottertty kill api
ottertty reopen                         # open again what was closed last; --list shows more
```

Inside ottertty a command means the pane it runs in. Elsewhere it needs `-s SESSION` or `-p PANE`. `--json` works with every command, and `ottertty api list` and `ottertty api describe METHOD` document the API.

A pane keeps 64 MB of history, about 100,000 lines. If `run --wait` printed more, you get the end of it and a note on standard error.

`ottertty completions zsh` (or `bash`, `fish`) prints a script that completes commands and options with Tab. `ottertty completions --help` says where to put it.

## Other computers

Sessions on other computers live in the same window. Press Cmd+Shift+N, or click "Connect to Host…" at the bottom of the sidebar, and choose a name from your `~/.ssh/config` or type `user@host:port`. The host gets a group of its own in the sidebar:

```
This Mac
  api
  site
  + New Session
dev                  ×
  work
  + New Session
```

- A click, Cmd+Shift+↑/↓ and the palette go to any session, wherever it is. Cmd+N makes a new one on the computer of the shown session.
- The inbox, Cmd+J and notifications cover the agents on all computers.
- The window remembers its hosts and opens where you were last. If that host is out of reach, it opens a session here.
- When the network goes away, programs there go on, and the window comes back by itself. The other sessions stay usable meanwhile.
- Double-click the host's name in the sidebar, or use "Rename Host…", to call it something shorter than its address. The name is for the window only; commands still take the address.
- × or "Remove Host…" takes a host out of the window. Nothing ends there.

**Logging in** is up to `ssh`, with your keys, agent and `~/.ssh/config`. If it needs a password, the passphrase of a key or your word that an unknown computer is the right one, the window asks. One answer is enough for everything the window does there. It is not stored, so after the connection was lost for a while, or a minute after the last use, you are asked again. While you work in another session, no question gets in your way: the sidebar says "Not logged in", and a click there asks. Commands in a terminal ask in that terminal. With a key, none of this is needed.

**Ports.** Cmd+click (on Linux Ctrl+click) `http://localhost:3000` in a pane on another computer: the window leads that port here and opens the page. "Forward Port…" in the palette lists what listens there, and takes `3000` or `8080:3000` too. The ports are in the sidebar until you close them with × or quit; a click opens one in the browser. If the number is taken here, another one is used and shown. In a terminal: `ottertty -S ssh://dev forward 3000`.

**Files.** Drop files on a pane, or paste files copied in the Finder, and their paths are typed. If the pane is on another computer, they are copied to a new folder in `/tmp` there first. A picture in the clipboard goes the same way with Cmd+V, so an agent there can look at your screenshot. For everything else there is `cp`; paths there have a colon in front:

```sh
ottertty -S ssh://dev cp notes.md design/ :work/
ottertty -S ssh://dev cp :work/result.csv .
```

The host needs ottertty too. If it has none, the window offers to install it: one file in `~/.local/bin`, for Linux on x86_64 and ARM, or another Mac like yours. In a terminal, `ottertty -S ssh://dev server install` does the same. If the version there is another one, the window offers to update it when you look at a session of that host, and programs there go on; in a terminal that is `server install --restart`. No port is opened. Your settings apply everywhere.

For anything else, build it yourself and pass it with `--program FILE`. `scripts/build-linux.sh` makes the static files for Linux.

The commands take the host with `-S`, everywhere but where this computer's files matter:

```sh
ottertty -S ssh://dev new api -c /home/me/api
ottertty -S ssh://dev run --wait -s api -- npm test
ottertty -S ssh://dev open api
```

## Closed by mistake

Cmd+Shift+T brings back the pane, tab or session that was closed last, in its old place and with its history. Press it again for the one before. "Reopen Closed…" in the palette lists them all.

The old program has ended, so it is started anew, as after a restart: agents go on with their conversation, a shell opens in the same directory, and for other programs the pane asks. A shell that you left with Ctrl+D comes back too.

The server remembers the last 20, only in memory: closing a pane removes its history from the disk. A restart or an update of the server forgets them.

## After a restart

Sessions, tabs, splits and history come back after a reboot or a crash, each pane with a new shell in its directory. Agents continue their conversations; Claude Code and Codex need `ottertty skill setup` for that. If a pane was opened with a command, or its program said how to continue it with [OSC 7577](https://www.superlogical.com/rex/docs/build/program-resume), the pane asks whether to run it. Rules in the settings can let it start by itself.

**What your panes show is kept on the disk** as plain text that only your user can read, secrets included. `ottertty.save_history = false` turns that off and deletes what was kept.

## The server

The server is a process of your own user, reached through a socket file; it opens no network port. It starts with the first command and leaves 10 seconds after the last session closes, or 5 minutes if there is something to open again.

**Questions** such as "Update the server?" are answered with the keyboard too: Enter presses the marked button, ←/→ and Tab mark another one, Esc leaves everything as it is, and the first letter of a button presses it, unless two begin with the same.

**After an update of ottertty** the server that runs is still the old one. The window offers to replace it; "Restart Server" in the palette and `ottertty server restart` do the same. Programs go on, with their history, and only a moment passes. If the new version can't take over, the old one stays and says why. `ottertty server restart --end-programs` ends everything and restores it as after a reboot.

Any program running as your user can control every session, so treat access to the socket like access to your terminal.

## Shell integration

zsh, bash 4.4 or newer and fish tell ottertty about their prompts and commands. There is nothing to install, and your own startup files are not changed: the server hands each shell a script of its own through its environment. Apple's `/bin/bash` is too old and stays as it is. With the script, the window jumps between prompts (Cmd+Up, Cmd+Down), `ottertty run --here` types a command into a shell that waits for one, a tab shows ✕ when one of its commands failed while you were looking elsewhere, and after a restart of the server a command you typed is offered to run again. A command that starts with a space is not remembered.

## Pictures

Programs that know the kitty graphics protocol can show pictures. They have to send them through the terminal: ottertty opens no files and no shared memory for them.
