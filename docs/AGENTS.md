# Coding agents in ottertty

ottertty shows what your agents are doing, takes you to the one that needs you, and lets them use panes that you can see.

## Statuses, and starting agents

Claude Code, Codex, OpenCode, omp and Pi tell ottertty by themselves whether they work, need you or have finished. Tabs show it as ● ▲ ✓, or ✕ if something failed, and the system notifies you when you are looking elsewhere. Any other program can do the same with [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status) or from a script:

```sh
ottertty report working -m 'Migrating' --progress 40
ottertty report blocked --kind question -m 'Which region?'
ottertty report done
```

**New Agent** (Cmd+Shift+A) starts one of the agents that are installed, in a new tab in the directory of the focused pane. `o.agents` changes a command, leaves an agent out with `false`, or adds one: `{ ["Claude Code"] = { "claude", "--continue" }, Aider = { "aider" } }`.

An agent can also say which command may continue its conversation by itself after a restart. The program has to report that command with [OSC 7577](https://www.superlogical.com/rex/docs/build/program-resume), and every word has to match; `o.uuid` stands for an ID. `resume = false` makes the pane ask first.

```lua
o.agents.Mine = { command = { "mine" }, resume = { "mine", "--resume", o.uuid } }
o.agents.Codex = { resume = false }
```

The agents ottertty knows are written the same way, in [agents.lua](../crates/ottertty-client/src/agents.lua).

**New Agent in a Worktree…** asks for a name, then an agent, and starts it in a new tab in a git worktree with a branch of its own, made from the focused pane's directory, so work that must not touch your files stays out of them. `ottertty worktree add NAME [-- claude]` does the same from the command line and prints the pane's ID; `ottertty worktree rm NAME` closes the panes in it and removes it, refusing while changes are not committed. The branch always stays.

**Send Selection to Agent** (Cmd+Shift+S) pastes the selection into an agent's pane of the same session, without pressing Enter: this is how you point an agent at an error. **Review Changes** (Cmd+Shift+R) shows what is not committed in a split at the right: in your editor if you set [`o.editor`](SETTINGS.md#editor), else in git's pager. `o.review` runs something else, such as `{ "lazygit" }`.

To teach agents to run servers and tests in panes you can see:

```sh
ottertty skill setup --dry-run   # which files would change
ottertty skill setup             # a skill, and a hook for Claude Code and Codex
ottertty skill remove
```

Your other hooks stay. Codex runs the new hook only after you trust it with `/hooks`.
