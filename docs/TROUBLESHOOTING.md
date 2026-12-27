# Troubleshooting

## No notifications

macOS allows them only for apps in `~/Applications` or `/Applications`, so install with `scripts/bundle-macos.sh --install`. If you once answered "Don't Allow", macOS doesn't ask again: switch them on in System Settings → Notifications → ottertty. They come only while the window is open, for panes you aren't looking at, and for finished work only if it took more than 10 seconds.

## macOS keeps asking for permissions

macOS asks in the name of ottertty for whatever runs in its panes, once for each folder or device. If the question comes again and again, an old version is still running beside the new one. Versions built before 2026-12-26 were a different app to macOS each time, so the two take the permission from each other. To end that:

1. Install the current version, quit the window with Cmd+Q and open it again. If it offers to update the server, accept.
2. Run `ottertty server restart` if it didn't offer that. Programs go on.
3. Forget the old answers: `tccutil reset All dev.ottertty.ottertty`. Then answer once more.
4. Panes that were open before still ask in their own name, such as "zsh". New ones don't.

An app you build yourself has no certificate, and macOS knows it only by its name, `dev.ottertty.ottertty`. Another program on your Mac could use that name and get the same permissions. Signing with a certificate (`SIGN_IDENTITY`) prevents that.

## After an update something new doesn't work

The old server is probably still running; closing the window doesn't end it. `ottertty server restart` puts the installed version in place, and programs go on. A server from before this was possible says so: then `--end-programs` is needed once, which brings back layout, history and agents' conversations, but not other programs.

## An agent shows no status

`ottertty agents` lists what the server knows. Claude Code, Codex, OpenCode, omp and Pi report by themselves when they run directly in a pane; inside `tmux`, or over `ssh` with one in between, the reports may not get through.

## An agent's conversation doesn't come back

- Claude Code and Codex need `ottertty skill setup`, before the conversation starts. Codex also asks you to trust the hook: `/hooks`.
- `ottertty skill status` shows what is installed.
- omp and OpenCode don't tell how to continue; only their history comes back.

## Prompts, ✕ on tabs and `run --here` don't work

They need the shell integration: zsh, fish, or bash 4.4 and newer. Apple's `/bin/bash` is 3.2. Shells that you start inside another shell, or over `ssh`, don't have it.

## The settings are ignored

The window shows mistakes in `config.lua` at the bottom, with the line. After a mistake the settings before it stay in force until you save a correct file.

## Looking deeper

| What | Where |
|---|---|
| The server's log | `~/Library/Application Support/ottertty/server.sock.log`; on Linux `$XDG_RUNTIME_DIR/ottertty/server.sock.log` |
| Kept layout and history | the folder `server.sock.state` beside it; on Linux `~/.local/state/ottertty/server.sock.state` |
| The window's messages | start `ottertty.app/Contents/MacOS/ottertty-app` from another terminal |
| What a key press becomes | the same with `--keys` |

`ottertty server status` tells whether a server runs and which one.

## The window stays black on Linux

This happens on Debian 12 and Ubuntu 22.04 without a graphics card, such as in a virtual machine: the Vulkan that their Mesa computes on the processor shows nothing. Make ottertty use OpenGL instead: `VK_DRIVER_FILES=/none VK_ICD_FILENAMES=/none ottertty-app`.

## Removing ottertty

```sh
ottertty skill remove
ottertty server stop --force       # ends every program in it
rm -r /Applications/ottertty.app    # or ~/Applications/ottertty.app
tccutil reset All dev.ottertty.ottertty
rm -r ~/Library/Application\ Support/ottertty ~/.config/ottertty   # history and settings
```
