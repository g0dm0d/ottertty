//! Reads curves and what moves.
use super::*;
use crate::motion::{Curve, Motion, PARTS, Style};

/// `curve` and `animate`, which only take notes.
pub(super) fn functions(lua: &Lua, api: &Table, state: &Rc<RefCell<super::State>>) -> mlua::Result<()> {
    for function in ["curve", "animate"] {
        let s = Rc::clone(state);
        let note = move |lua: &Lua, (name, value): (String, Value)| {
            let line = at_line(lua, function);
            s.borrow_mut().motion.push((line, function, name, value));
            Ok(())
        };
        api.set(function, lua.create_function(note)?)?;
    }
    Ok(())
}

impl Reader {
    /// What the file says with `curve` and `animate`, on top of what the look has.
    pub(super) fn motion(&mut self, notes: &[(String, &'static str, String, Value)], m: &mut Motion) {
        // First the curves, so that the order in the file doesn't matter.
        for (line, _, name, v) in notes.iter().filter(|n| n.1 == "curve") {
            if let Some(c) = self.curve(line, v) {
                m.curves.insert(name.clone(), c);
            }
        }
        for (line, _, name, v) in notes.iter().filter(|n| n.1 == "animate") {
            self.part(line, name, v, m);
        }
    }

    /// The table `motion` of a look: names and what `animate` takes.
    pub(super) fn motion_table(&mut self, name: &str, v: &Value, m: &mut Motion) {
        self.table(name, v.clone(), |r, key, path, v| {
            r.part(path, key, v, m);
            true
        });
    }

    fn part(&mut self, at: &str, name: &str, v: &Value, m: &mut Motion) {
        if !PARTS.contains(&name) {
            return self.wrong(at, &format!("there is no \"{name}\" to move"));
        }
        let mut part = m.parts.get(name).cloned().unwrap_or_default();
        part.on = Some(true);
        match v {
            Value::Boolean(on) => part.on = Some(*on),
            v => self.table(at, v.clone(), |r, key, path, v| {
                match key {
                    "curve" => {
                        let Some(c) = r.string(path, v) else { return true };
                        if m.curve(&c).is_some() {
                            part.curve = Some(c);
                        } else {
                            r.wrong(path, &format!("there is no curve \"{c}\""));
                        }
                    }
                    "time" => part.time = r.number(path, v, 0.01..=3., "a number of seconds").or(part.time),
                    "style" => {
                        let words = [("slide", Style::Slide), ("pop", Style::Pop), ("fade", Style::Fade)];
                        let mut style = part.style.unwrap_or(Style::Pop);
                        r.choice(path, v, &words, &mut style);
                        part.style = Some(style);
                    }
                    _ => return false,
                }
                true
            }),
        }
        m.parts.insert(name.to_owned(), part);
    }

    fn curve(&mut self, at: &str, v: &Value) -> Option<Curve> {
        let mut out = None;
        self.table(at, v.clone(), |r, key, path, v| {
            match key {
                "bezier" => {
                    let points: Option<Vec<f32>> =
                        v.as_table().and_then(|t| t.sequence_values::<f32>().collect::<mlua::Result<_>>().ok());
                    match points.as_deref() {
                        Some(&[x1, y1, x2, y2])
                            if [x1, x2].iter().all(|x| (0. ..=1.).contains(x))
                                && [y1, y2].iter().all(|y| (-3. ..=3.).contains(y)) =>
                        {
                            out = Some(Curve::Bezier([x1, y1, x2, y2]));
                        }
                        _ => r.wrong(path, "expected { x1, y1, x2, y2 }, with x from 0 to 1"),
                    }
                }
                "spring" => {
                    let (mut stiffness, mut damping) = (300., 30.);
                    r.table(path, v.clone(), |r, key, path, v| {
                        match key {
                            "stiffness" => r.amount(path, v, 10. ..=2000., &mut stiffness),
                            "damping" => r.amount(path, v, 1. ..=200., &mut damping),
                            _ => return false,
                        }
                        true
                    });
                    out = Some(Curve::Spring { stiffness, damping });
                }
                _ => return false,
            }
            true
        });
        if v.as_table().is_some_and(|t| t.is_empty()) {
            self.wrong(at, "expected spring or bezier");
        }
        out
    }
}
