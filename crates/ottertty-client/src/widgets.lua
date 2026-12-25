-- The elements that widgets are made of, and the ready widgets. These use nothing that a
-- settings file couldn't use, so any of them can be copied there and changed.
local o = ottertty
local w = {}

for _, kind in ipairs { "row", "column", "text", "icon", "button", "space", "progress", "image" } do
  w[kind] = function(t)
    if type(t) ~= "table" or t.kind then t = { t } end
    t.kind = kind
    return t
  end
end

-- Runs a widget again every few seconds, for what changes by itself.
function w.every(seconds, widget)
  return { every = seconds, widget }
end

local signs = { blocked = "▲", error = "✕", done = "✓", working = "●", idle = "○" }

-- What a program says about itself, as a colored sign.
function w.sign(status)
  return status and w.text { signs[status], color = status } or false
end

function w.mode(c)
  local color = c.mode == "normal" and "accent" or "yellow"
  return w.text { c.mode:upper(), color = "bg", background = color, bold = true, padding = { 8, 2 } }
end

function w.session(c)
  return w.button { c.session.name, color = "accent", bold = true, tooltip = "Sessions", on_click = "sidebar" }
end

function w.host(c)
  return c.host and w.row { w.icon("server"), c.host, gap = 4, color = "muted" }
end

function w.tabs(c)
  local row = { gap = 2 }
  for i, tab in ipairs(c.tabs) do
    row[i] = w.button {
      w.text { tab.number .. ":" .. tab.title, bold = tab.active },
      w.sign(tab.status),
      gap = 4,
      color = tab.active and "accent" or "muted",
      on_click = function() o.focus(tab.pane) end,
    }
  end
  return w.row(row)
end

function w.waiting(c)
  return c.waiting > 0 and w.button {
    w.icon("bell"), c.waiting .. " waiting", gap = 4, color = "blocked", on_click = "inbox",
  }
end

function w.agents(c)
  local row = { gap = 2 }
  for i, agent in ipairs(c.agents) do
    row[i] = w.button {
      w.sign(agent.status),
      agent.app,
      agent.progress and w.progress { agent.progress / 100, width = 40 },
      gap = 4,
      tooltip = agent.message ~= "" and agent.message or agent.title,
      on_click = function() o.focus(agent.pane) end,
    }
  end
  return w.row(row)
end

function w.branch(c)
  return c.pane and c.pane.branch and w.row { w.icon("branch"), c.pane.branch, gap = 4, color = "muted" }
end

function w.directory(c)
  return c.pane and w.row { w.icon("folder"), c.pane.directory:match("[^/]+/?$") or "/", gap = 4, color = "muted" }
end

function w.clock(c)
  return w.text { os.date("%H:%M", c.time), color = "muted" }
end

function w.buttons()
  return w.row {
    w.button { w.icon("sidebar"), tooltip = "Sidebar", on_click = "sidebar" },
    w.button { w.icon("agent"), tooltip = "New Agent", on_click = "new_agent" },
    w.button { w.icon("search"), tooltip = "Commands", on_click = "command_palette" },
    w.button { w.icon("settings"), tooltip = "Settings", on_click = "open_settings" },
    gap = 2,
    color = "muted",
  }
end

return w
