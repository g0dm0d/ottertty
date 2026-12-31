-- Settings of ottertty. The window reads this file again whenever you save it.
-- Everything is optional; the lines below show the defaults.
local o = ottertty

-- Any installed font. The palette shows them under "Choose Font…".
-- o.font.family = "Menlo"
-- o.font.size = 13
-- The space between lines, as a factor of the font size.
-- o.font.line_height = 1
-- Fonts of their own for bold and italic text; unset, the font itself is made bold or slanted.
-- o.font.bold = "Menlo"
-- o.font.italic = "Menlo"
-- o.font.bold_italic = "Menlo"
-- false: signs like -> and != stay apart, also if the font can join them.
-- o.font.ligatures = true
-- OpenType features: "ss01" is on, "-zero" off, "cv02=3" has a value.
-- o.font.features = {}
-- The least contrast between text and its background, from 1 (colors stay as they are) to 21.
-- o.contrast = 1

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

-- true: windows come back with the size they had, and a new one gets that of the one in front.
-- false: they always open with width and height. A desktop that tiles windows decides itself.
-- o.window.remember_size = true
-- In points, or in cells: "100c" and "30c".
-- o.window.width = 900
-- o.window.height = 600
-- "normal", "maximized" or "fullscreen".
-- o.window.start = "normal"

-- true: selected text is copied at once.
-- o.mouse.copy_on_select = false
-- The middle button pastes; on Linux what was selected last. By default only on Linux.
-- o.mouse.middle_click_paste = true
-- How far the wheel goes, as a factor.
-- o.mouse.scroll = 1
-- The key that opens links and files with a click, and underlines them while it is held:
-- "ctrl", "alt" or "cmd". By default "cmd" on macOS, else "ctrl".
-- o.mouse.link_key = "ctrl"
-- true: the pane under the mouse gets the focus.
-- o.mouse.focus_follows = false

-- "auto": the scrollbar shows while you are in the history; or "always", "never".
-- o.scrollbar = "auto"

-- false: the bell makes no sound.
-- o.bell = true

-- For new panes: the shell, by default your own, and how much history they keep, in MB.
-- o.shell = "fish"
-- o.scrollback = 64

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

-- What the settings, "Review Changes" and files you click open in: text, or a list of words. Unset, the settings
-- open in $VISUAL or $EDITOR, and the changes in git's pager.
-- o.editor = "nvim"

-- The words "Review Changes" runs instead; text is a line for sh. Without an editor:
-- o.review = { "/bin/sh", "-c", "git status --short; git --paginate diff HEAD" }

-- A shortcut runs a command of the app, or a function.
-- o.bind("cmd-d", "split_right")
-- o.unbind("cmd-k")
-- Several keys one after another work, too. The leader opens the ones the app has; wait after
-- it to see them. By default it is Cmd+; on macOS, else Ctrl+;. false: there are none.
-- o.leader = "ctrl-a"
-- "leader" stands for it in shortcuts of your own, and a group is what the hints call them:
-- o.group("leader g", "Git")
-- o.bind("leader g l", function() o.float({ command = { "lazygit" } }) end, "Lazygit")
-- false: nothing shows which keys can follow the first one.
-- o.key_hints = true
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
