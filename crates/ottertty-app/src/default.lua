-- Settings of ottertty. The window reads this file again whenever you save it.
-- Everything is optional; the lines below show the defaults.
local o = ottertty

-- Any installed font. The palette shows them under "Choose Font…".
-- o.font.family = "Menlo"
-- o.font.size = 13
-- The space between lines, as a factor of the font size.
-- o.font.line_height = 1

-- The window follows the system between these two.
-- o.theme.dark = "catppuccin-mocha"
-- o.theme.light = "catppuccin-latte"
-- The built-in themes: atom-one-dark, catppuccin-latte, catppuccin-mocha, dracula,
-- everforest-dark, everforest-light, gruvbox-dark, gruvbox-light, kanagawa, nord,
-- rose-pine, rose-pine-dawn, solarized-dark, solarized-light, tokyo-night, tokyo-night-day
-- One of your own, made from one of these:
-- o.themes.mine = { base = "nord", background = "#000000", bright_red = "#ff5555" }
-- o.theme.dark = "mine"

-- How the whole window looks: default, strict, soft, zen or tiles.
-- o.look = "default"
-- Every part of it can be changed, and widgets can be added:
-- o.ui.tabs.position = "bottom"
-- o.ui.status.right = { "branch", "clock" }
-- o.animate("panes", { curve = "snappy" })
-- docs/SETTINGS.md has all of it.

-- Parts of the look: the space around each pane, how solid it is, whether it blurs
-- what is behind, and how much panes without the focus fade.
-- o.window.padding = 2
-- o.window.opacity = 1
-- o.window.blur = false
-- o.window.dim = 0.3

-- The cursor until a program chooses its own: "block", "bar" or "underline".
-- o.cursor.shape = "bar"
-- o.cursor.blink = true

-- A color for the session chip and the focused pane; unset is the session's color.
-- o.accent = "#89b4fa"

-- "always": the bar of tabs is always there; "auto" hides it with one tab.
-- o.tab_bar = "always"

-- true: the sidebar is open at the start.
-- o.sidebar = false

-- true: Option works as Alt instead of typing symbols.
-- o.option_as_alt = false

-- false: the system doesn't tell you when a program needs you or has finished.
-- o.notifications = true

-- The agents that "New Agent…" offers: a list of words to start each with, or false to leave one out.
-- o.agents = { ["Claude Code"] = { "claude", "--continue" }, Aider = { "aider" } }
-- With the command that may continue a conversation by itself after a restart; o.uuid is its ID:
-- o.agents.Mine = { command = { "mine" }, resume = { "mine", "--resume", o.uuid } }

-- The words "Review Changes" runs in a pane of its own; text is a line for sh. By default:
-- o.review = { "/bin/sh", "-c", "git status --short; git --paginate diff HEAD" }

-- A shortcut runs a command of the app, or a function.
-- o.bind("cmd-d", "split_right")
-- o.unbind("cmd-k")
-- o.bind("cmd-g", function()
--   o.split("right", { command = { "lazygit" }, directory = o.pane().directory })
-- end, "Lazygit")

-- After a restart of the server, agents continue their conversations by themselves. Other
-- programs that say how to continue them are only offered, unless a rule matches every word.
-- o.trust("nvim", "-S", o.any)     -- o.any is one word of any kind, o.uuid one ID
-- false: nothing starts by itself.
-- o.resume = true

-- false: what panes show is not kept on the disk, and what was kept is deleted.
-- o.save_history = true

-- false: the shells don't tell about their prompts and commands.
-- o.shell_integration = true
