-- The agents ottertty knows, in the order "New Agent…" shows them. Written with nothing but what
-- `o.agents` takes in the settings, where each can be changed and others added.
-- `resume` is the command that continues a conversation and may start by itself after a restart.
local o = ...
return {
  { name = "Claude Code", command = { "claude" }, resume = { "claude", "--resume", o.uuid } },
  { name = "Codex", command = { "codex" }, resume = { "codex", "resume", o.uuid } },
  { name = "OpenCode", command = { "opencode" } },
  { name = "omp", command = { "omp" } },
  { name = "Pi", command = { "pi" }, resume = { "pi", "--session", o.uuid } },
  { name = "Gemini", command = { "gemini" } },
}
