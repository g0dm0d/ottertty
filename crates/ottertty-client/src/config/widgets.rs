//! Reads widgets and the trees that they return, and runs them.
use super::*;
use crate::{
    icons,
    look::Tint,
    widget::{Click, Context, Kind, Node, Shown, Source, Style, Widget},
};
use mlua::{Function, Table, Value};

/// How much a widget may return.
const NODES: usize = 500;
const DEPTH: usize = 12;
/// How long a widget may run before it is stopped.
const LIMIT: Duration = Duration::from_millis(100);

/// The table `ottertty.widget`.
pub(super) fn table(lua: &Lua, api: &Table) -> mlua::Result<Table> {
    // The file may replace the global, but not under the ready widgets.
    lua.globals().set("ottertty", api)?;
    lua.load(include_str!("../widgets.lua")).set_name("=widgets.lua").call(())
}

impl Reader {
    /// A list of widgets, or a single one.
    pub(super) fn widgets(&mut self, name: &str, v: &Value, ready: &Table) -> Option<Vec<Widget>> {
        let list = match v {
            Value::Table(t) if !is_tree(t) && !t.contains_key("every").unwrap_or(false) => {
                t.sequence_values::<Value>().collect::<mlua::Result<Vec<_>>>().ok()?
            }
            one => vec![one.clone()],
        };
        let mut out = vec![];
        for (i, v) in list.iter().enumerate() {
            let widget = match v {
                Value::Function(f) => Some(Widget::Function(f.clone())),
                Value::String(s) => {
                    let s = s.to_string_lossy();
                    let known = ready.get::<Value>(s.as_str()).is_ok_and(|v| v.is_function());
                    known.then_some(Widget::Ready(s))
                }
                Value::Table(t) if is_tree(t) => Some(Widget::Fixed(t.clone())),
                Value::Table(t) => match (t.get::<Option<u64>>("every"), t.get::<Value>(1)) {
                    (Ok(Some(s @ 1..=86_400)), Ok(Value::Function(f))) => Some(Widget::Every(s, f)),
                    _ => None,
                },
                _ => None,
            };
            match widget {
                Some(w) => out.push(w),
                None => self.wrong(
                    &format!("{name}[{}]", i + 1),
                    "expected a function, an element or the name of a ready widget",
                ),
            }
        }
        Some(out)
    }

    pub(super) fn function(&mut self, name: &str, v: &Value) -> Option<Function> {
        let f = v.as_function().cloned();
        if f.is_none() {
            self.wrong(name, "expected a function");
        }
        f
    }
}

fn is_tree(t: &Table) -> bool {
    t.contains_key("kind").unwrap_or(false)
}

/// What a widget returned. Nothing is fine, too.
fn tree(v: &Value) -> Result<Option<Node>, String> {
    let mut left = NODES;
    match v {
        // A list without a kind is a row.
        Value::Table(t) if !is_tree(t) => {
            let children = children(t, 0, &mut left)?;
            Ok((!children.is_empty()).then(|| plain(Kind::Row, children)))
        }
        v => node(v, 0, &mut left),
    }
}

fn plain(kind: Kind, children: Vec<Node>) -> Node {
    Node { kind, style: Style::default(), children, on_click: None, on_right_click: None }
}

fn children(t: &Table, depth: usize, left: &mut usize) -> Result<Vec<Node>, String> {
    let mut out = vec![];
    // `false` and nil stand for nothing, so that `condition and element` works.
    for i in 1..=t.raw_len() {
        let v: Value = t.get(i).map_err(|e| message(&e))?;
        out.extend(node(&v, depth + 1, left)?);
    }
    Ok(out)
}

fn node(v: &Value, depth: usize, left: &mut usize) -> Result<Option<Node>, String> {
    *left = left.checked_sub(1).ok_or("a widget returned too many elements")?;
    if depth > DEPTH {
        return Err("elements are nested too deeply".into());
    }
    let t = match v {
        Value::Nil | Value::Boolean(false) => return Ok(None),
        Value::String(_) | Value::Integer(_) | Value::Number(_) => {
            return Ok(Some(plain(Kind::Text(words(v)?), vec![])));
        }
        Value::Table(t) => t,
        other => return Err(format!("expected an element, got a {}", other.type_name())),
    };
    let kind: Option<String> = t.get("kind").map_err(|e| message(&e))?;
    let first: Value = t.get(1).map_err(|e| message(&e))?;
    let mut inside = vec![];
    let kind = match kind.as_deref() {
        None => {
            inside = children(t, depth, left)?;
            Kind::Row
        }
        Some(k @ ("row" | "column" | "button")) => {
            inside = children(t, depth, left)?;
            match k {
                "row" => Kind::Row,
                "column" => Kind::Column,
                _ => Kind::Button,
            }
        }
        Some("text") => Kind::Text(words(&first)?),
        Some("space") => Kind::Space,
        Some("progress") => {
            let share = first.as_f64().or(first.as_integer().map(|i| i as f64));
            Kind::Progress(share.ok_or("progress: expected a number from 0 to 1")?.clamp(0., 1.) as f32)
        }
        Some("image") => Kind::Image(expand(&words(&first)?).into()),
        Some("icon") => {
            let name = words(&first)?;
            match icons::icon(&name) {
                Some(svg) => Kind::Icon(svg),
                None if name.contains('/') => Kind::IconFile(expand(&name).into()),
                None => return Err(format!("there is no icon \"{name}\"")),
            }
        }
        Some(other) => return Err(format!("there is no element \"{other}\"")),
    };
    let mut n = plain(kind, inside);
    for pair in t.pairs::<Value, Value>() {
        let (key, v) = pair.map_err(|e| message(&e))?;
        let Some(key) = key.as_string().map(|k| k.to_string_lossy()) else { continue };
        style(&mut n, &key, &v).map_err(|what| format!("{key}: {what}"))?;
    }
    Ok(Some(n))
}

fn style(n: &mut Node, key: &str, v: &Value) -> Result<(), String> {
    let color =
        || -> Result<Option<Tint>, String> { looks::tint(v, 0).map(Some).ok_or_else(|| "expected a color".into()) };
    let number = |v: &Value, max: f32| -> Result<f32, String> {
        let n = v.as_f64().or(v.as_integer().map(|i| i as f64)).map(|n| n as f32);
        n.filter(|n| (0. ..=max).contains(n)).ok_or(format!("expected a number from 0 to {max}"))
    };
    let s = &mut n.style;
    match key {
        "kind" => {}
        "color" => s.color = color()?,
        "background" => s.background = color()?,
        "border" => s.border = color()?,
        "gap" => s.gap = Some(number(v, 200.)?),
        "radius" => s.radius = Some(number(v, 100.)?),
        "width" => s.width = Some(number(v, 2000.)?),
        "size" => s.size = Some(number(v, 100.)?),
        "bold" => s.bold = Some(v.as_boolean().ok_or("expected true or false")?),
        "tooltip" => s.tooltip = Some(words(v)?),
        "padding" => {
            s.padding = Some(match v.as_table() {
                Some(t) => {
                    let part = |i: i32| number(&t.get::<Value>(i).unwrap_or(Value::Nil), 200.);
                    (part(1)?, part(2)?)
                }
                None => {
                    let all = number(v, 200.)?;
                    (all, all)
                }
            });
        }
        "hover" => {
            let t = v.as_table().ok_or("expected a table with color or background")?;
            let part = |key: &str| -> Result<Option<Tint>, String> {
                match t.get::<Value>(key).unwrap_or(Value::Nil) {
                    Value::Nil => Ok(None),
                    v => looks::tint(&v, 0).map(Some).ok_or(format!("{key}: expected a color")),
                }
            };
            (s.hover_color, s.hover_background) = (part("color")?, part("background")?);
        }
        "on_click" | "on_right_click" => {
            let click = match v {
                Value::Function(f) => Click::Function(f.clone()),
                Value::String(name) => Click::Command(name.to_string_lossy()),
                _ => return Err("expected a function or a command's name".into()),
            };
            *(if key == "on_click" { &mut n.on_click } else { &mut n.on_right_click }) = Some(click);
        }
        _ => return Err("there is no such property".into()),
    }
    Ok(())
}

fn words(v: &Value) -> Result<String, String> {
    match v {
        Value::String(_) | Value::Integer(_) | Value::Number(_) => v.to_string().map_err(|e| message(&e)),
        other => Err(format!("expected text, got {}", other.type_name())),
    }
}

impl Loaded {
    /// Runs the widgets that have a reason to. `now` is the time in seconds.
    pub fn draw(&self, ui: &Ui, c: &Context, now: u64, shown: &mut Shown) {
        let Some(Script { lua, state, ready }) = &self.script else { return };
        let run = |source: &Source, (first, second): (&Table, Option<&Table>)| {
            let f = match source {
                Source::Fixed(t) => return tree(&Value::Table(t.clone())),
                Source::Function(f) => f,
            };
            state.borrow_mut().deadline = Some(Instant::now() + LIMIT);
            let result = match second {
                Some(second) => f.call::<Value>((first, second)),
                None => f.call::<Value>(first),
            };
            result.map_err(|e| message(&e)).and_then(|v| tree(&v))
        };
        let find = |name: &str| ready.get::<Function>(name).ok();
        if let Err(e) = shown.update(ui, c, now, lua, find, run) {
            tracing::warn!("can't run widgets: {e}");
        }
        let _ = lua.gc_step();
    }

    /// Does what a click on a widget asks for.
    pub fn click(&self, click: &Click, current: Current) -> Result<Vec<Effect>, String> {
        match click {
            Click::Command(name) => Ok(vec![Effect::Command(name.clone())]),
            Click::Function(f) => self.run(f, current),
        }
    }
}
