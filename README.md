# ottertty

An open source, native terminal multiplexer written in Rust. *Otter* + *TTY*.

- **Programs outlive the window.** A background server owns them: close the window, open it again, and everything is still running. After a reboot, layout, history and agents' conversations come back.
- **You see what your agents are doing.** Claude Code, Codex, OpenCode, omp and Pi show on their tabs whether they work, need you or have finished. Cmd+J takes you to the next one that needs you.
- **People, scripts and agents use the same CLI.** Whatever the window does, `ottertty` does too, with `--json`.
- **Native.** GPUI for the window and Ghostty's terminal core. No web view, no account, no telemetry.

![Claude Code starts a server and the tests in panes next to it, and fixes the test that fails](assets/demo/agent.gif)

*Claude Code uses the terminal it runs in: it starts the server and the tests in panes you can see, reads what they print, and fixes the bug.*

**Status:** early development, macOS on Apple Silicon and Linux (Wayland and X11). On Linux most shortcuts use Ctrl+Shift where macOS uses Cmd, and plain Ctrl for keys programs hardly use: Ctrl+T, Ctrl+F, Ctrl+B, Ctrl+1 to Ctrl+9 for tabs, Ctrl+= and Ctrl+- ([all keys](docs/GUIDE.md#the-window); Ctrl+Shift+P shows them all).

## What it does

### Shows which agent needs you

Cmd+B opens the sidebar with all sessions and their agents, Cmd+J goes to the next one that waits for you, and Cmd+I lists what all of them say. [More about agents](docs/AGENTS.md)

![The sidebar shows three agents; Cmd+J goes to the one with a question](assets/demo/inbox.gif)

### Has a shortcut for everything

Splits, tabs, zoom and floating panes, and [your own functions](docs/SETTINGS.md) on any key, such as lazygit over your work. Cmd+P finds the rest. [All keys](docs/GUIDE.md#the-window)

![Panes are split, zoomed and resized, and lazygit opens in a floating pane](assets/demo/panes.gif)

### Keeps programs running without a window

![The app quits and is opened again; the server in it went on](assets/demo/survive.gif)

### Does the same from scripts

![ottertty split, run --wait, search and ls in a shell](assets/demo/cli.gif)

### Looks the way you want

Choose a look and a theme from the palette and see each one as you move through the list, or [write your own](docs/SETTINGS.md#looks), as in these recordings.

![Looks and themes change while moving through the palette](assets/demo/looks.gif)

## Install

On a Mac with Apple Silicon, download the `.dmg` from the [releases](../../releases), open it and drag ottertty into Applications. It has no certificate from Apple yet, so macOS refuses the first start: allow it in System Settings → Privacy & Security → Open Anyway. The releases also have the server and the command line for Linux.

### Build it yourself

You need Apple's Command Line Tools (`xcode-select --install`), [rustup](https://rustup.rs) and Zig 0.17 (`brew install zig`). Then, in a copy of this repository:

```sh
scripts/bundle-macos.sh --install     # builds ottertty.app and puts it into /Applications
open -a ottertty
```

If ottertty.app is already in `~/Applications`, it is replaced there.

To get a disk image instead, with the app to drag into Applications, run `scripts/bundle-macos.sh --dmg` (needs `brew install uv`).

On Linux you need [rustup](https://rustup.rs), Zig 0.17 and the headers of fontconfig, Wayland, xkbcommon-x11 and x11-xcb (on Debian and Ubuntu `libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev`, on Arch `fontconfig wayland libxkbcommon-x11 libx11`). Then:

```sh
scripts/install-linux.sh              # builds both programs and puts them into ~/.local/bin, with a menu entry
ottertty open
```

`--prefix DIR` installs elsewhere, `--uninstall` takes it away again.

### Afterwards

macOS asks once per folder, such as Documents, whether ottertty may read it. That holds for everything in its panes, and for later versions too. [More about permissions](docs/TROUBLESHOOTING.md#macos-keeps-asking-for-permissions).

Inside ottertty the `ottertty` command just works. To have it in other terminals too:

```sh
sudo ln -s /Applications/ottertty.app/Contents/MacOS/ottertty /usr/local/bin/ottertty
```

## First steps

| Keys | |
|---|---|
| Cmd+P | every command, tab and session |
| Cmd+T, Cmd+D, Cmd+Shift+D | new tab, split right, split down |
| Cmd+B | sidebar with sessions and agents |
| Cmd+Shift+A | start an agent |
| Cmd+J | go to the one that needs you |
| Cmd+W | close the pane and **end its program** |
| Cmd+; | the leader: wait a moment to see the keys that can follow |
| Cmd+Q | quit the window; programs keep running |

And from the command line:

```sh
ottertty new api -c ~/code/api          # start a shell in a new session
ottertty run --wait -s api -- npm test  # run in a pane beside it, print the output, return the exit code
ottertty capture -s api                 # print its history and screen
ottertty open api                       # look at it in a window
```

**What your panes show is kept on the disk** as plain text that only your user can read, secrets included. [How to turn that off](docs/GUIDE.md#after-a-restart).

## Documentation

- [Using ottertty](docs/GUIDE.md): all keys, the command line, restarts, shell integration
- [Coding agents](docs/AGENTS.md)
- [Settings](docs/SETTINGS.md): fonts, themes, shortcuts, your own functions in Lua
- [Troubleshooting](docs/TROUBLESHOOTING.md)
- For contributors: [building and testing](CONTRIBUTING.md), [architecture](docs/ARCHITECTURE.md)

## License

[GPL-3.0-only](LICENSE)
