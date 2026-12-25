# ottertty

An open source, native terminal multiplexer written in Rust. *Otter* + *TTY*.

- **Programs outlive the window.** A background server owns them: close the window, open it again, and everything is still running. After a reboot, layout, history and agents' conversations come back.
- **You see what your agents are doing.** Claude Code, Codex, OpenCode, omp and Pi show on their tabs whether they work, need you or have finished. Cmd+J takes you to the next one that needs you.
- **People, scripts and agents use the same CLI.** Whatever the window does, `ottertty` does too, with `--json`.
- **Native.** GPUI for the window and Ghostty's terminal core. No web view, no account, no telemetry.

**Status:** early development, macOS on Apple Silicon. The server and the CLI also run on Linux; the window there comes later.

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
