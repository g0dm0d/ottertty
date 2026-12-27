<div align="center">

<img src="assets/icon.svg" width="112" alt="">

# ottertty

**The terminal multiplexer that keeps your programs running and shows which agent needs you.**

Native, in Rust. *Otter* + *TTY*.

[![CI](https://github.com/g0dm0d/ottertty/actions/workflows/ci.yml/badge.svg)](https://github.com/g0dm0d/ottertty/actions/workflows/ci.yml)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)
![macOS and Linux](https://img.shields.io/badge/runs%20on-macOS%20%7C%20Linux-lightgrey)

[Install](#install) · [First steps](#first-steps) · [Guide](docs/GUIDE.md) · [Agents](docs/AGENTS.md) · [Settings](docs/SETTINGS.md)

[![A tour of ottertty: a server and tests in split panes, the leader key, Pi fixing a failing test on a local model while omp asks a question, the review of its changes, lazygit in a floating pane, looks and themes, and programs that go on after the window was closed](assets/demo/tour.webp)](assets/demo/tour.mp4)

<sub>One take in the real app with Pi and omp on a local Qwen model, waits shortened. Click it for a video you can pause.</sub>

</div>

## Why ottertty

- **Programs outlive the window.** A background server owns them: close the window, open it again, and everything is still running. After a reboot, layout, history and agents' conversations come back.
- **You see what your agents are doing.** Claude Code, Codex, OpenCode, omp and Pi show on their tabs whether they work, need you or have finished.
- **People, scripts and agents use the same CLI.** Whatever the window does, `ottertty` does too, with `--json`.
- **Native.** GPUI for the window and Ghostty's terminal core. No web view, no account, no telemetry.

> [!NOTE]
> Early development. Runs on macOS on Apple Silicon and on Linux (Wayland and X11). The keys below are those of macOS; Linux mostly uses Ctrl+Shift instead of Cmd ([all keys](docs/GUIDE.md#the-window)).

## What it does

<table>
<tr>
<td width="50%" valign="top">
<img src="assets/demo/agents.png" alt="The sidebar shows one agent at work and one with a question">

**Shows which agent needs you**<br>
Cmd+B lists all sessions and their agents, Cmd+J goes to the next one that waits for you. Agents run servers and tests in panes you can watch. [Agents](docs/AGENTS.md)

</td>
<td width="50%" valign="top">
<img src="assets/demo/leader.png" alt="After the leader key, the window lists the keys that can follow">

**Has a key for everything, and tells you which**<br>
Press the leader, Cmd+;, and the window shows what can follow: splits, zoom, resizing, tabs, sessions. Every key can be changed. [Keys](docs/GUIDE.md#the-leader)

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="assets/demo/float.png" alt="lazygit in a floating pane over the others">

**Floats a pane over your work**<br>
Cmd+E for a quick shell, or a key of your own for lazygit and the like, in a few lines of Lua. [Your own functions](docs/SETTINGS.md#the-file)

</td>
<td width="50%" valign="top">
<img src="assets/demo/themes.png" alt="The same window in a dark and a light theme">

**Looks the way you want**<br>
Five looks and sixteen themes that you see as you move through the list, or your own bars, widgets, motion and rules. [Looks](docs/SETTINGS.md#looks)

</td>
</tr>
</table>

And also:

- **Other computers** over SSH in the same window, with their ports and files. [More](docs/GUIDE.md#other-computers)
- **Agents in git worktrees**, each with a branch and a tab of its own. [More](docs/AGENTS.md#statuses-and-starting-agents)
- **Closed by mistake?** Cmd+Shift+T brings back a pane, tab or session with its history. [More](docs/GUIDE.md#closed-by-mistake)
- **Search** in all panes and their history, **pictures** with the kitty graphics protocol, and **shell integration** for zsh, bash and fish without setup.

## Install

**macOS, Apple Silicon:** download the `.dmg` from the [releases](../../releases), open it and drag ottertty into Applications. It has no certificate from Apple yet, so macOS refuses the first start: allow it in System Settings → Privacy & Security → Open Anyway.

**Linux**, x86_64 and ARM, from the [releases](../../releases):

| | |
|---|---|
| Debian 12, Ubuntu 22.04 and newer | `sudo apt install ./ottertty_*.deb` |
| Fedora | `sudo dnf install ./ottertty-*.rpm` |
| openSUSE Tumbleweed | `sudo zypper install --allow-unsigned-rpm ./ottertty-*.rpm` |
| Arch | `sudo pacman -U ottertty-*.pkg.tar.zst` |
| Others with glibc 2.35 or newer | `sudo tar -xzf ottertty-*-linux-*.tar.gz -C /usr/local --strip-components=1` |
| Without a screen, any Linux | `ottertty-linux-x86_64` or `ottertty-linux-aarch64`: one static file with the server and the command line. Make it executable and put it into your `PATH` as `ottertty` |

The window needs a driver for Vulkan or OpenGL ES, which a desktop usually has.

<details>
<summary><b>NixOS and Nix</b></summary>

`nix profile install github:g0dm0d/ottertty` installs it for your user. For the whole system, in a flake:

```nix
{
  inputs.ottertty.url = "github:g0dm0d/ottertty";

  outputs = { nixpkgs, ottertty, ... }: {
    nixosConfigurations.HOST = nixpkgs.lib.nixosSystem {
      modules = [
        ./configuration.nix
        ottertty.nixosModules.default
        { programs.ottertty.enable = true; }
      ];
    };
  };
}
```

There is also `overlays.default`, which adds `pkgs.ottertty`, and `nix develop` for working on ottertty. On another system than NixOS, the window may need [nixGL](https://github.com/nix-community/nixGL) to find the graphics driver.

</details>

### Build it yourself

<details>
<summary><b>macOS</b></summary>

You need Apple's Command Line Tools (`xcode-select --install`), [rustup](https://rustup.rs) and Zig 0.17 (`brew install zig`). Then, in a copy of this repository:

```sh
scripts/bundle-macos.sh --install     # builds ottertty.app and puts it into /Applications
open -a ottertty
```

If ottertty.app is already in `~/Applications`, it is replaced there.

To get a disk image instead, with the app to drag into Applications, run `scripts/bundle-macos.sh --dmg` (needs `brew install uv`).

</details>

<details>
<summary><b>Linux</b></summary>

You need [rustup](https://rustup.rs), Zig 0.17 and the headers of fontconfig, Wayland, xkbcommon-x11 and x11-xcb (on Debian and Ubuntu `libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev`, on Arch `fontconfig wayland libxkbcommon-x11 libx11`). Then:

```sh
scripts/install-linux.sh              # builds both programs and puts them into ~/.local/bin, with a menu entry
ottertty open
```

`--prefix DIR` installs elsewhere, `--uninstall` takes it away again.

</details>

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
