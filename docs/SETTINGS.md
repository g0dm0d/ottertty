# Settings

## The file

`~/.config/ottertty/config.lua` is a Lua 5.4 script. The window reads it again whenever you save it, and tells you about mistakes. Everything is optional:

```lua
local o = ottertty

o.font.family = "Menlo"
o.font.size = 13
o.theme.dark = "catppuccin-mocha"   -- the window follows the system
o.theme.light = "catppuccin-latte"
o.option_as_alt = false             -- true: Option works as Alt instead of typing symbols
o.sidebar = true                    -- open the sidebar at the start
o.window = { padding = 8, opacity = 0.9, blur = true, dim = 0.3 }
o.cursor = { shape = "bar", blink = false }
o.notifications = true              -- false: the system doesn't tell you when a program needs you
o.save_history = true               -- false: nothing your panes show is kept on the disk
o.resume = true                     -- false: no program starts by itself after a restart
o.shell_integration = true          -- false: the shells don't tell about their commands
o.trust("nvim", "-S", o.any)        -- but this one may, too; o.any is one word, o.uuid one ID

o.bind("cmd-shift-d", "zoom_pane")  -- a command by name
o.unbind("cmd-k")                   -- the key goes to the program
o.bind("cmd-g", function()          -- or your own function; the label shows it in the palette
  o.split("right", { command = { "lazygit" }, directory = o.pane().directory })
end, "Lazygit")
o.bind("cmd-shift-g", function()    -- the same over the other panes; the key again hides it
  o.float { command = { "lazygit" } }
end, "Floating Lazygit")
```

- **Commands** are named like in the palette, in lower case with underscores: `split_right`, `new_tab`, `focus_left`, `tab_1` to `tab_8`, and `session_1` to `session_8`. The full list is in [menu.rs](../crates/ottertty-app/src/menu.rs).
- **Inside a function:** `o.run(command)`, `o.split(side, options)`, `o.tab(options)`, `o.float(options)`, `o.send(text)`, and `o.pane()` with `id`, `command`, `directory` and `title`. The options are `command` (a list of words, or a line for `sh`), `directory`, `env`, `keep_open`, `focus`, and `label` for tabs. What it asks for happens after it returns.
- **Themes:** `atom-one-dark`, `catppuccin-latte`, `catppuccin-mocha`, `dracula`, `everforest-dark`, `everforest-light`, `gruvbox-dark`, `gruvbox-light`, `kanagawa`, `nord`, `rose-pine`, `rose-pine-dawn`, `solarized-dark`, `solarized-light`, `tokyo-night`, `tokyo-night-day`. The other settings for the look are `font.line_height`, `accent` (one color for every session instead of a color each) and `tab_bar = "auto"` (hidden with one tab).
- **Your own theme** is `o.themes.NAME = { foreground = "#cdd6f4", background = "#1e1e2e", cursor = "#f5e0dc", palette = { … } }` with 16 colors in `palette`; `cursor` is optional. To change only some colors of a built-in theme, name it as `base`: `o.themes.NAME = { base = "nord", background = "#000000", bright_red = "#ff5555" }`. The 16 are called `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, and the same with `bright_`.
- **Font:** `o.font.family` takes any installed font. **Choose Font…** in the palette lists those made for terminals and shows each as you move through the list. Icons of Nerd Fonts, which nvim and many prompts use, are built in and work with every font; one that has its own icons is used for them.
- **Choose Theme…** in the palette previews each theme as you move through the list and keeps the chosen one on Enter; Esc goes back, and the message it shows says which line of `config.lua` keeps the theme for good.
- `require("name")` loads `name.lua` from the same folder. The script runs with your rights, like a shell's startup file.

## Keys

Press the leader, Cmd+; on macOS and Ctrl+; on Linux, and wait a moment: the window shows every key that can follow. [The guide](GUIDE.md#the-leader) lists them. `o.bind` adds your own; "leader" at the start stands for whatever the leader is:

```lua
o.leader = "ctrl-a"                                   -- like tmux; false: no leader
o.bind("leader ctrl-a", function() o.send("\x01") end, "Send Ctrl+A")  -- for the program itself
o.bind("leader tab", "recent_tab")
o.unbind("leader x")

o.group("leader g", "Git")                            -- what the hints call these
o.bind("leader g l", function() o.float({ command = { "lazygit" } }) end, "Lazygit")
```

Without the leader `o.bind` takes one shortcut, or several keys to press one after another, as in `o.bind("ctrl-b h", "focus_left")`. The first needs Ctrl, Alt, Shift or Cmd, or is an F key; those after it can be plain letters. When one shortcut is the beginning of another, the later line counts: that one takes Ctrl+B from the sidebar on Linux.

Esc cancels. A key that means nothing after the leader does nothing; after other first keys, all of it goes to the program. `o.key_hints = false` turns the hints off, and the keys go on working.

On Linux, some input methods use Ctrl+; themselves: Fcitx 5 opens its clipboard with it. Change it there, or set `o.leader`.

These commands have no key without the leader at first:

| Commands | |
|---|---|
| `split_left`, `split_up`, `even_panes` | split to the other sides; give all panes of a split the same space |
| `resize_mode` | H, J, K, L or arrows move the divider, = makes panes even, until Esc |
| `focus_next`, `focus_previous`, `recent_pane` | the panes in order; back to the one before |
| `move_to_next_tab`, `move_to_previous_tab`, `move_to_new_tab` | take the pane to another tab |
| `recent_tab`, `move_tab_first`, `move_tab_last`, `close_tab` | |
| `recent_session`, `close_session` | |
| `scroll_line_up`, `scroll_half_up`, `scroll_page_up`, and the same with `_down` | |

On macOS H, J, K and L work like the arrows with Cmd+Option (focus), Cmd+Option+Shift (move the pane) and Cmd+Ctrl (move the divider). On Linux they don't at first: those keys belong to Emacs and to some desktops.

## Editor

```lua
o.editor = "nvim"                   -- or with arguments: "code --wait", { "emacs", "-nw" }
```

- **Open Settings** (Cmd+,) and **Review Changes** (Cmd+Shift+R) open in it. The changes come as one file, `changes.diff`: the list of `git status`, then the diff to the last commit. It is a copy that is deleted when the editor ends.
- A click on the name of a file opens it at its line in Vim, Neovim, vi, nano, Emacs, Kakoune, micro, Helix, VS Code, Cursor, Windsurf, Zed and Sublime Text. Others just open the file.
- An editor with a window of its own has to wait until you close the file, as `code --wait` does.
- Unset, the settings open in `$VISUAL` or `$EDITOR`, else in vi, and the changes in git's pager. On another computer that doesn't have your editor, the changes open in vi.
- `o.review` puts something else in place of Review Changes. This shows each file side by side in Neovim: `o.review = "git difftool --no-prompt --tool=nvimdiff HEAD"`.

## Windows, mouse and shell

```lua
o.window.remember_size = false      -- always open with the size below
o.window.width = 700                -- in points, or in cells: "100c"
o.window.height = "30c"
o.window.start = "normal"           -- "maximized", "fullscreen"

o.mouse.copy_on_select = true       -- selected text is copied at once
o.mouse.middle_click_paste = true   -- the default on Linux
o.mouse.scroll = 2                  -- the wheel goes twice as far
o.mouse.link_key = "ctrl"           -- opens links with a click; or "alt", "cmd"
o.mouse.focus_follows = true        -- the pane under the mouse gets the focus

o.shell = "fish"                    -- a name or a path; unset is your own shell
o.scrollback = 128                  -- history of a pane, in MB; 64 is the default
o.scrollbar = "auto"                -- while you are in the history; or "always", "never"
o.bell = false                      -- no sound

o.font.bold = "Iosevka Heavy"       -- also italic and bold_italic
o.font.features = { "ss01", "-zero", "cv02=3" }
o.font.ligatures = false            -- signs like -> and != stay apart
o.contrast = 4.5                    -- text gets at least this contrast, from 1 to 21
```

- **Size:** with `remember_size = true`, the default, `width` and `height` only count when there is no size to go by: windows come back as they were, and a new one gets the size of the one in front. A desktop that tiles windows decides about their size itself. A size in cells is meant for one pane, with the bars around it added; on Wayland with a scale like 1.25 it can be off by a cell.
- **Shell and history** count for new panes. The shell is only for this computer; others use their own.
- **Selecting and pasting:** on Linux, `copy_on_select` also sets the primary selection, and the middle button pastes that. Elsewhere it pastes the clipboard. While a program uses the mouse itself, hold Shift.
- **Links:** while the key is held, the link under the mouse is underlined: a web address, a link that a program marked with OSC 8, or the name of a file that exists on the pane's computer, such as `src/main.rs:42:7`. Names count from the pane's directory or the top of the repository around it. A file opens in [`o.editor`](#editor) in a new tab.
- Where there is no link, a click with Ctrl or Alt goes to the program.
- **Ligatures** join signs, not letters.
- **Contrast** leaves lines and blocks alone, so that they still join their neighbors.
- **Colors of selected text** are `o.ui.colors.selection` and `o.ui.colors.selection_text`.

## Looks

One line changes how the whole window looks:

```lua
o.look = "strict"
```

| Look | What it is |
|---|---|
| `default` | A bar of tabs at the top, a line over the focused pane |
| `strict` | Nothing round; one line of text at the bottom has the mode, the tabs, the branch and the directory |
| `soft` | Round tabs and buttons, space between the panes, round corners, and things fade in |
| `zen` | Only the panes; the tabs show while the mouse is at the upper edge |
| `tiles` | Panes as tiles with shadows and a gradient border that glide to their places, over a blurred, see-through window |

**Choose Look…** in the palette shows each look as you move through the list. Looks work with every theme.

Each value can be changed. These are the ones of `default`:

```lua
o.ui.font = { family = "system", size = 12 }  -- or "terminal", or any installed font
o.ui.tabs = {
  position = "top",        -- "bottom", "hidden"
  style = "line",          -- "pill", "block", "plain"
  height = 30, radius = 0, gap = 0,
  numbers = true,
  fill = false,            -- true: the tabs share the whole width
}
o.ui.panes = {
  gap_in = 0, gap_out = 0, -- between the panes, and around them
  radius = 0, border = 0,
  focus = "line",          -- "border", "none"
  shadow = false,
  title = false,           -- true: a line with the title above every pane
  border_color = "accent", -- or a gradient: { "accent", "magenta", angle = 45 }
  inactive = { opacity = 1, dim = 0.3, border_color = o.mix("bg", "fg", 0.25) },
}
o.ui.sidebar = { side = "left", width = 220 }
o.ui.status = { position = "bottom", height = 22 }  -- a line of widgets, if it has any
o.ui.titlebar = "system"   -- "hidden": the window's own bars take its place
o.ui.palette = { width = 520, radius = 6 }
```

Whether the title bar is hidden is decided when a window opens, so a change shows in the next one. Without it, empty parts of the bars move the window. On Linux it has no close button then either.

To change one value, write `o.ui.tabs.radius = 8`. What you set here stays when you choose another look.

**Colors** are in `o.ui.colors`: `bar`, `backdrop` (behind the panes), `text`, `muted`, `border`, `accent`, `hover`, `selection` and `selection_text` (in the panes), and `error`, `done`, `blocked`, `working`, `idle` for the signs of programs. A color is one of the theme's (`"fg"`, `"bg"`, `"red"`, `"bright_red"`, and the same for black, green, yellow, blue, magenta, cyan and white), `"accent"` for the color of the session, or `"#1e1e2e"`. `o.alpha("red", 0.5)` makes one see-through, `o.mix("bg", "fg", 0.1)` mixes two.

**Your own look** starts from a built-in one. It is a plain table, so it can be a file of its own that others use, too:

```lua
o.looks.mine = {
  base = "soft",
  ui = { tabs = { position = "bottom" }, panes = { radius = 14 } },
  window = { padding = 12 },
}
o.look = "mine"
```

## Widgets

A widget is a function that returns what to show. It gets `c`, which says what is going on:

```lua
local ui = o.widget

o.ui.status.left  = { "mode", "session" }
o.ui.status.right = {
  "waiting",
  function(c)
    return c.pane.branch and ui.button {
      ui.icon("branch"), c.pane.branch,
      gap = 4,
      tooltip = "Open lazygit",
      on_click = function() o.float { command = { "lazygit" } } end,
    }
  end,
  ui.every(5, function() return os.date("%H:%M:%S") end),
}
```

**Places.** `o.ui.status.left`, `.center` and `.right`, `o.ui.tabs.left` and `.right`, `o.ui.sidebar.top` and `.bottom` take a list of widgets.

**Ready ones**, by name: `mode`, `session`, `host`, `tabs`, `waiting`, `agents`, `branch`, `directory`, `clock`, `buttons`. They are written in Lua with nothing but what is described here, in [widgets.lua](../crates/ottertty-client/src/widgets.lua), so that you can copy one and change it.

**Your own tabs, rows and titles.** These functions get the thing to draw first. Clicking and dragging stay as they are:

```lua
o.ui.tabs.item    = function(tab, c)     return ui.row { ui.sign(tab.status), tab.title:upper(), gap = 6 } end
o.ui.sidebar.item = function(session, c) return ui.column { session.name, ui.text { session.directory, color = "muted" } } end
o.ui.panes.title  = function(pane, c)    return ui.row { ui.icon("terminal"), pane.title, gap = 4 } end
```

**Elements.** Text and numbers can be used as they are. `false` and `nil` show nothing, so `condition and element` works.

| Element | What it is |
|---|---|
| `ui.row { … }`, `ui.column { … }` | Elements next to each other, or below each other |
| `ui.button { … }` | A row that reacts to the mouse |
| `ui.text { "…" }` | Text with properties |
| `ui.icon("bell")` | `agent`, `bell`, `branch`, `check`, `clock`, `close`, `folder`, `heart`, `home`, `play`, `plus`, `reload`, `search`, `server`, `settings`, `sidebar`, `split`, `star`, `stop`, `terminal`, `warning`, or the path of an SVG file, which gets the color of the text |
| `ui.progress(0.4)` | A bar; give it a `width` |
| `ui.image("~/a.png")` | A picture from a file |
| `ui.space()` | Room, as wide as `width` says |
| `ui.sign(status)` | The colored sign of a program's status |

Each takes `color`, `background`, `border`, `padding` (a number, or `{ sides, ends }`), `gap`, `radius`, `width`, `size`, `bold`, `tooltip`, `hover = { color, background }`, `on_click` and `on_right_click`. Besides the colors above there are `"muted"`, `"border"`, `"bar"`, and those of states, such as `"blocked"`. A click runs a function, or a command by the name that `o.bind` uses. In the function work `o.run`, `o.split`, `o.tab`, `o.float`, `o.send`, and `o.focus(pane_id)`.

**What `c` has:**

| Field | |
|---|---|
| `mode` | `"normal"`, `"zoomed"` or `"floating"` |
| `time` | In seconds, for `os.date` |
| `host` | The other computer the session is on, or nil |
| `waiting` | How many other panes wait for you |
| `session`, `sessions` | `id`, `name`, `directory`, `host`, `status`, `active` |
| `tabs` | `id`, `number`, `title`, `active`, `zoomed`, `floating`, `status`, `pane` |
| `pane`, `panes` | Of this tab: `id`, `command`, `directory`, `title`, `active`, `floating`, `status`, and `branch` for the focused one on this computer |
| `agents` | `app`, `title`, `message`, `status`, `progress`, `pane`, `session` |

A widget runs again when something in `c` changes, once a minute, and as `ui.every(seconds, …)` says, but never more than 20 times a second. One that fails shows ✕; the tooltip says why. After it failed or took longer than 20 ms three times in a row, it rests until you save the file. Don't wait for programs in a widget: the window waits with it.

## Motion

`tiles` and `soft` move, the others don't, unless you want it:

```lua
o.curve("springy", { spring = { stiffness = 300, damping = 28 } })
o.curve("gentle", { bezier = { 0.2, 0.9, 0.1, 1 } })
o.animate("panes", { curve = "springy" })
o.animate("panes.close", { style = "fade", time = 0.1 })
o.animate("border", false)
o.animate("all", false)       -- everything that isn't named itself
```

- **What moves:** `all`, `panes` (`panes.open`, `panes.close`, `panes.move`), `floating` (`floating.open`, `floating.close`), `tabs`, `sessions`, `palette`, `border`. What you leave out comes from the name before the dot, then from `all`.
- **How:** `curve` is one of yours or `linear`, `ease`, `snappy`, `bouncy`. `time` is in seconds; a spring takes as long as it needs. `style` is `slide`, `pop` or `fade`.
- **A look of your own** has the same in its table: `motion = { panes = { curve = "bouncy" }, tabs = false }`.

Only frames move. The program gets its new size at once, and so does your typing get to the new pane. "Reduce motion" in the system's settings turns all of it off, and nothing is drawn while nothing moves.

## Rules

A rule changes how some panes look, and follows what happens in them:

```lua
o.rule { match = { host = "prod" }, theme = "gruvbox-dark", title = "PRODUCTION", border_color = "red" }
o.rule { match = { status = "blocked" }, border_color = "yellow" }
o.rule { match = { command = "claude" }, border_color = { "red", "magenta", angle = 45 } }
o.rule { match = { directory = "~/work/*", focused = false }, dim = 0.5 }
```

- **Match:** `command`, `directory`, `title`, `host`, `session` (in these, `*` stands for anything), `status` (`blocked`, `error`, `done`, `working`, `idle`), `floating`, `focused`. All of them have to fit. `host` is the name you gave another computer, or its address; it never fits this one.
- **Change:** `theme`, `border_color`, `opacity`, `dim`, `padding`, `title`. If several rules fit, later ones win, value by value.
