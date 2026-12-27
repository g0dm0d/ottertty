//! Reads the look of the window and the rules for panes.
use super::*;
use crate::look::{
    Change, Edge, Focus, Look, Match, Paint, Position, Rule, TabStyle, Tint, Title, Ui, UiFamily, WindowLook, built_in,
};
use ottertty_proto::api::State as Status;

/// The tables that are there from the start, so that `ui.tabs.radius = 8` works.
pub(super) fn tables(lua: &Lua) -> mlua::Result<Table> {
    let ui = lua.create_table()?;
    for part in ["colors", "font", "tabs", "panes", "sidebar", "status", "palette"] {
        ui.set(part, lua.create_table()?)?;
    }
    ui.get::<Table>("panes")?.set("inactive", lua.create_table()?)?;
    Ok(ui)
}

/// `alpha` and `mix`, which make a color of others, and `rule`.
pub(super) fn functions(lua: &Lua, api: &Table, state: &Rc<RefCell<super::State>>) -> mlua::Result<()> {
    api.set(
        "alpha",
        lua.create_function(|lua, (color, alpha): (Value, f64)| {
            let t = lua.create_table()?;
            t.set("alpha", alpha)?;
            t.set(1, color)?;
            Ok(t)
        })?,
    )?;
    api.set(
        "mix",
        lua.create_function(|lua, (a, b, share): (Value, Value, f64)| {
            let t = lua.create_table()?;
            t.set("mix", share)?;
            t.set(1, a)?;
            t.set(2, b)?;
            Ok(t)
        })?,
    )?;
    let s = Rc::clone(state);
    api.set(
        "rule",
        lua.create_function(move |lua, rule: Table| {
            let line = at_line(lua, "rule");
            s.borrow_mut().rules.push((line, rule));
            Ok(())
        })?,
    )
}

impl Reader {
    /// All looks by name, each with what the file changes about any of them.
    pub(super) fn looks(
        &mut self,
        api: &Table,
        ready: &Table,
        state: &RefCell<super::State>,
    ) -> mlua::Result<(String, BTreeMap<String, Look>)> {
        let mut looks: BTreeMap<_, _> =
            crate::look::LOOKS.iter().filter_map(|n| Some(((*n).to_owned(), built_in(n)?))).collect();
        self.table("looks", api.get("looks")?, |r, key, path, v| {
            if let Some(look) = r.look(path, v, ready) {
                looks.insert(key.to_owned(), look);
            }
            true
        });
        let mut name = "default".to_owned();
        match api.get("look")? {
            Value::Nil => {}
            v => {
                if let Some(wanted) = self.string("look", &v) {
                    if looks.contains_key(&wanted) {
                        name = wanted;
                    } else {
                        self.wrong("look", &format!("there is no look \"{wanted}\""));
                    }
                }
            }
        }
        let notes = std::mem::take(&mut state.borrow_mut().motion);
        for (n, look) in &mut looks {
            // The same mistakes are found in every look; once is enough.
            let mut quiet = Reader { problems: vec![] };
            let r = if *n == name { &mut *self } else { &mut quiet };
            r.ui("ui", api.get("ui")?, &mut look.ui, &mut look.window, ready);
            r.window("window", api.get("window")?, &mut look.window);
            r.motion(&notes, &mut look.motion);
        }
        Ok((name, looks))
    }

    /// A look from the file: another one, and what is different.
    fn look(&mut self, name: &str, value: &Value, ready: &Table) -> Option<Look> {
        let base = value.as_table().and_then(|t| t.get::<Value>("base").ok()).filter(|v| !v.is_nil());
        let mut look = Look::default();
        if let Some(base) = base {
            let path = format!("{name}.base");
            let base = self.string(&path, &base)?;
            match built_in(&base) {
                Some(l) => look = l,
                None => self.wrong(&path, &format!("there is no built-in look \"{base}\"")),
            }
        }
        self.table(name, value.clone(), |r, key, path, v| {
            match key {
                "base" => {}
                "ui" => r.ui(path, v.clone(), &mut look.ui, &mut look.window, ready),
                "window" => r.window(path, v.clone(), &mut look.window),
                "motion" => r.motion_table(path, v, &mut look.motion),
                _ => return false,
            }
            true
        });
        value.is_table().then_some(look)
    }

    fn window(&mut self, name: &str, value: Value, w: &mut WindowLook) {
        self.table(name, value, |r, key, path, v| {
            match key {
                "padding" => r.amount(path, v, 0. ..=40., &mut w.padding),
                "opacity" => r.amount(path, v, 0.3..=1., &mut w.opacity),
                "blur" => w.blur = r.boolean(path, v).unwrap_or(w.blur),
                "dim" => r.amount(path, v, 0. ..=0.8, &mut w.dim),
                // Not a part of a look; see `opening`.
                "remember_size" | "width" | "height" | "start" => return name == "window",
                _ => return false,
            }
            true
        });
    }

    pub(super) fn amount(&mut self, name: &str, v: &Value, range: RangeInclusive<f32>, to: &mut f32) {
        *to = self.number(name, v, range, "a number").unwrap_or(*to);
    }

    /// One of a few words.
    pub(super) fn choice<T: Copy>(&mut self, name: &str, v: &Value, words: &[(&str, T)], to: &mut T) {
        let word = v.as_string().map(|s| s.to_string_lossy()).unwrap_or_default();
        match words.iter().find(|(w, _)| *w == word) {
            Some((_, value)) => *to = *value,
            None => {
                let quoted: Vec<_> = words.iter().map(|(w, _)| format!("\"{w}\"")).collect();
                let (last, others) = quoted.split_last().expect("there are words");
                self.wrong(name, &format!("expected {} or {last}", others.join(", ")));
            }
        }
    }

    fn ui(&mut self, name: &str, value: Value, ui: &mut Ui, window: &mut WindowLook, ready: &Table) {
        self.table(name, value, |r, part, path, v| {
            let v = v.clone();
            match part {
                "colors" => {
                    let c = &mut ui.colors;
                    r.table(path, v, |r, key, path, v| {
                        let slot = match key {
                            "bar" => &mut c.bar,
                            "backdrop" => &mut c.backdrop,
                            "text" => &mut c.text,
                            "muted" => &mut c.muted,
                            "border" => &mut c.border,
                            "error" => &mut c.error,
                            "done" => &mut c.done,
                            "blocked" => &mut c.blocked,
                            "working" => &mut c.working,
                            "idle" => &mut c.idle,
                            "accent" => {
                                c.accent = r.tint(path, v).or(c.accent.take());
                                return true;
                            }
                            "hover" => {
                                c.hover = r.tint(path, v).or(c.hover.take());
                                return true;
                            }
                            "selection" => {
                                c.selection = r.tint(path, v).or(c.selection.take());
                                return true;
                            }
                            "selection_text" => {
                                c.selection_text = r.tint(path, v).or(c.selection_text.take());
                                return true;
                            }
                            _ => return false,
                        };
                        if let Some(tint) = r.tint(path, v) {
                            *slot = tint;
                        }
                        true
                    });
                }
                "font" => r.table(path, v, |r, key, path, v| {
                    match key {
                        "family" => {
                            if let Some(name) = r.string(path, v) {
                                ui.font.family = match name.as_str() {
                                    "system" => UiFamily::System,
                                    "terminal" => UiFamily::Terminal,
                                    _ => UiFamily::Named(name),
                                };
                            }
                        }
                        "size" => r.amount(path, v, 8. ..=24., &mut ui.font.size),
                        _ => return false,
                    }
                    true
                }),
                "tabs" => {
                    let t = &mut ui.tabs;
                    r.table(path, v, |r, key, path, v| {
                        match key {
                            "position" => {
                                let words = [
                                    ("top", Position::Top),
                                    ("bottom", Position::Bottom),
                                    ("hidden", Position::Hidden),
                                ];
                                r.choice(path, v, &words, &mut t.position);
                            }
                            "style" => {
                                let words = [
                                    ("line", TabStyle::Line),
                                    ("pill", TabStyle::Pill),
                                    ("block", TabStyle::Block),
                                    ("plain", TabStyle::Plain),
                                ];
                                r.choice(path, v, &words, &mut t.style);
                            }
                            "height" => r.amount(path, v, 16. ..=60., &mut t.height),
                            "radius" => r.amount(path, v, 0. ..=30., &mut t.radius),
                            "gap" => r.amount(path, v, 0. ..=30., &mut t.gap),
                            "numbers" => t.numbers = r.boolean(path, v).unwrap_or(t.numbers),
                            "left" => t.left = r.widgets(path, v, ready).unwrap_or_default(),
                            "right" => t.right = r.widgets(path, v, ready).unwrap_or_default(),
                            "item" => t.item = r.function(path, v),
                            "fill" => t.fill = r.boolean(path, v).unwrap_or(t.fill),
                            _ => return false,
                        }
                        true
                    });
                }
                "panes" => {
                    let p = &mut ui.panes;
                    r.table(path, v, |r, key, path, v| {
                        match key {
                            "gap_in" => r.amount(path, v, 0. ..=60., &mut p.gap_in),
                            "gap_out" => r.amount(path, v, 0. ..=60., &mut p.gap_out),
                            "radius" => r.amount(path, v, 0. ..=30., &mut p.radius),
                            "border" => r.amount(path, v, 0. ..=10., &mut p.border),
                            "focus" => {
                                let words = [("line", Focus::Line), ("border", Focus::Border), ("none", Focus::None)];
                                r.choice(path, v, &words, &mut p.focus);
                            }
                            "shadow" => p.shadow = r.boolean(path, v).unwrap_or(p.shadow),
                            "title" => match v {
                                Value::Function(f) => p.title = Title::Own(f.clone()),
                                Value::Boolean(b) => p.title = if *b { Title::Yes } else { Title::No },
                                _ => r.wrong(path, "expected true, false or a function"),
                            },
                            "border_color" => {
                                if let Some(paint) = r.paint(path, v) {
                                    p.border_color = paint;
                                }
                            }
                            "inactive" => r.table(path, v.clone(), |r, key, path, v| {
                                match key {
                                    "opacity" => r.amount(path, v, 0.2..=1., &mut p.inactive_opacity),
                                    "dim" => r.amount(path, v, 0. ..=0.8, &mut window.dim),
                                    "border_color" => {
                                        if let Some(paint) = r.paint(path, v) {
                                            p.inactive_border = paint;
                                        }
                                    }
                                    _ => return false,
                                }
                                true
                            }),
                            _ => return false,
                        }
                        true
                    });
                }
                "sidebar" => r.table(path, v, |r, key, path, v| {
                    match key {
                        "side" => {
                            r.choice(path, v, &[("left", Edge::Left), ("right", Edge::Right)], &mut ui.sidebar.side)
                        }
                        "width" => r.amount(path, v, 120. ..=600., &mut ui.sidebar.width),
                        "top" => ui.sidebar.top = r.widgets(path, v, ready).unwrap_or_default(),
                        "bottom" => ui.sidebar.bottom = r.widgets(path, v, ready).unwrap_or_default(),
                        "item" => ui.sidebar.item = r.function(path, v),
                        _ => return false,
                    }
                    true
                }),
                "status" => {
                    let s = &mut ui.status;
                    r.table(path, v, |r, key, path, v| {
                        match key {
                            "position" => {
                                let words = [
                                    ("top", Position::Top),
                                    ("bottom", Position::Bottom),
                                    ("hidden", Position::Hidden),
                                ];
                                r.choice(path, v, &words, &mut s.position);
                            }
                            "height" => r.amount(path, v, 16. ..=60., &mut s.height),
                            "left" => s.left = r.widgets(path, v, ready).unwrap_or_default(),
                            "center" => s.center = r.widgets(path, v, ready).unwrap_or_default(),
                            "right" => s.right = r.widgets(path, v, ready).unwrap_or_default(),
                            _ => return false,
                        }
                        true
                    });
                }
                "titlebar" => {
                    r.choice(path, &v, &[("system", false), ("hidden", true)], &mut ui.titlebar_hidden);
                }
                "palette" => r.table(path, v, |r, key, path, v| {
                    match key {
                        "width" => r.amount(path, v, 240. ..=1200., &mut ui.palette.width),
                        "radius" => r.amount(path, v, 0. ..=30., &mut ui.palette.radius),
                        _ => return false,
                    }
                    true
                }),
                _ => return false,
            }
            true
        });
    }

    fn tint(&mut self, name: &str, v: &Value) -> Option<Tint> {
        let tint = tint(v, 0);
        if tint.is_none() {
            self.wrong(name, "expected a color like \"#1e1e2e\", \"red\", \"accent\", \"fg\" or \"bg\"");
        }
        tint
    }

    /// A color, or two with a gradient between them.
    fn paint(&mut self, name: &str, v: &Value) -> Option<Paint> {
        let Some(t) = v.as_table().filter(|t| !has(t, "alpha") && !has(t, "mix")) else {
            return self.tint(name, v).map(Paint::Plain);
        };
        let color = |i: i32| tint(&t.get::<Value>(i).ok()?, 0);
        let (Some(from), Some(to), 2) = (color(1), color(2), t.raw_len()) else {
            self.wrong(name, "expected a color, or two of them with an angle");
            return None;
        };
        let angle: Value = t.get("angle").ok()?;
        let angle = match angle {
            Value::Nil => 90.,
            v => self.number(&format!("{name}.angle"), &v, 0. ..=360., "a number")?,
        };
        Some(Paint::Gradient(from, to, angle))
    }

    /// A rule. One with a mistake is left out, since half of it could fit everything.
    pub(super) fn rule(&mut self, line: &str, rule: Table, themes: &BTreeMap<String, Appearance>) -> Option<Rule> {
        let before = self.problems.len();
        let (mut when, mut change) = (Match::default(), Change::default());
        self.table(line, Value::Table(rule), |r, key, path, v| {
            match key {
                "match" => r.table(path, v.clone(), |r, key, path, v| {
                    match key {
                        "command" => when.command = r.string(path, v),
                        "directory" => when.directory = r.string(path, v).map(|d| expand(&d)),
                        "title" => when.title = r.string(path, v),
                        "host" => when.host = r.string(path, v),
                        "session" => when.session = r.string(path, v),
                        "status" => {
                            let words = [
                                ("blocked", Status::Blocked),
                                ("error", Status::Error),
                                ("done", Status::Done),
                                ("working", Status::Working),
                                ("idle", Status::Idle),
                            ];
                            let mut status = Status::Idle;
                            r.choice(path, v, &words, &mut status);
                            when.status = Some(status);
                        }
                        "floating" => when.floating = r.boolean(path, v),
                        "focused" => when.focused = r.boolean(path, v),
                        _ => return false,
                    }
                    true
                }),
                "theme" => {
                    if let Some(name) = r.string(path, v) {
                        change.theme = themes.get(&name).cloned();
                        if change.theme.is_none() {
                            r.wrong(path, &format!("there is no theme \"{name}\""));
                        }
                    }
                }
                "border_color" => change.border_color = r.paint(path, v),
                "opacity" => change.opacity = r.number(path, v, 0.2..=1., "a number"),
                "dim" => change.dim = r.number(path, v, 0. ..=0.8, "a number"),
                "padding" => change.padding = r.number(path, v, 0. ..=40., "a number"),
                "title" => change.title = r.string(path, v),
                _ => return false,
            }
            true
        });
        if self.problems.len() == before && when == Match::default() {
            self.wrong(line, "match has to name something");
        }
        (self.problems.len() == before).then_some(Rule { when, change })
    }
}

fn has(t: &Table, key: &str) -> bool {
    t.contains_key(key).unwrap_or(false)
}

/// A name, a number like "#1e1e2e", or what `alpha` and `mix` return.
pub(super) fn tint(v: &Value, depth: usize) -> Option<Tint> {
    // A table may contain itself.
    if depth > 8 {
        return None;
    }
    if let Some(name) = v.as_string() {
        let name = name.to_string_lossy();
        return Tint::named(&name).or_else(|| hex(&name).map(Tint::Exact));
    }
    let t = v.as_table()?;
    let part = |i: i32| tint(&t.get::<Value>(i).ok()?, depth + 1);
    let share = |key: &str| t.get::<Option<f32>>(key).ok().flatten().filter(|s| (0. ..=1.).contains(s));
    match (share("alpha"), share("mix")) {
        (Some(a), None) => Some(part(1)?.alpha(a)),
        (None, Some(s)) => Some(part(1)?.mix(part(2)?, s)),
        _ => None,
    }
}
