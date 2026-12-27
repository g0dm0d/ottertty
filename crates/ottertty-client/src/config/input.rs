//! Reads how windows open, what the mouse does and how the font draws.
use super::*;

/// Fonts for text that isn't plain. None is the usual font, bold or slanted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Styles {
    pub bold: Option<String>,
    pub italic: Option<String>,
    pub bold_italic: Option<String>,
}

/// A width or a height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Extent {
    /// In points, of the whole window.
    Points(f32),
    /// Columns or rows of a terminal that has the window for itself.
    Cells(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    Normal,
    Maximized,
    Fullscreen,
}

/// How a window opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    /// Windows come back with the size they had, and new ones get that of the one in front.
    pub remember_size: bool,
    pub width: Extent,
    pub height: Extent,
    pub start: Shown,
}

impl Default for Opening {
    fn default() -> Self {
        Opening { remember_size: true, width: Extent::Points(900.), height: Extent::Points(600.), start: Shown::Normal }
    }
}

/// The key that opens links when clicking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKey {
    Ctrl,
    Alt,
    /// Super on Linux.
    Cmd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MouseInput {
    /// Selected text goes to the clipboard at once.
    pub copy_on_select: bool,
    /// The middle button pastes: on Linux what was selected last, else the clipboard.
    pub middle_click_paste: bool,
    /// How far the wheel goes, as a factor.
    pub scroll: f32,
    pub link_key: LinkKey,
    /// The pane under the mouse gets the focus.
    pub focus_follows: bool,
}

impl Default for MouseInput {
    fn default() -> Self {
        let mac = cfg!(target_os = "macos");
        MouseInput {
            copy_on_select: false,
            middle_click_paste: !mac,
            scroll: 1.,
            // Desktops on Linux keep Super for themselves.
            link_key: if mac { LinkKey::Cmd } else { LinkKey::Ctrl },
            focus_follows: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scrollbar {
    /// While the view is not at the end.
    Auto,
    Always,
    Never,
}

impl Reader {
    /// The part of `window` that is not a look. Other fields are read with the looks.
    pub(super) fn opening(&mut self, value: Value) -> Opening {
        let mut o = Opening::default();
        // What isn't a table is reported there, too.
        if value.is_table() {
            self.table("window", value, |r, key, path, v| {
                match key {
                    "remember_size" => o.remember_size = r.boolean(path, v).unwrap_or(o.remember_size),
                    "width" => o.width = r.extent(path, v, 100., 10).unwrap_or(o.width),
                    "height" => o.height = r.extent(path, v, 60., 4).unwrap_or(o.height),
                    "start" => {
                        let words = [
                            ("normal", Shown::Normal),
                            ("maximized", Shown::Maximized),
                            ("fullscreen", Shown::Fullscreen),
                        ];
                        r.choice(path, v, &words, &mut o.start);
                    }
                    _ => {}
                }
                true
            });
        }
        o
    }

    /// Points as a number, or cells as text like "100c".
    fn extent(&mut self, name: &str, v: &Value, points: f32, cells: u16) -> Option<Extent> {
        let size = match v.as_string() {
            Some(text) => {
                let text = text.to_string_lossy();
                let count = text.strip_suffix('c').and_then(|n| n.parse().ok());
                count.filter(|n| (cells..=1000).contains(n)).map(Extent::Cells)
            }
            None => {
                let n = v.as_f64().or(v.as_integer().map(|i| i as f64)).map(|n| n as f32);
                n.filter(|n| (points..=10000.).contains(n)).map(Extent::Points)
            }
        };
        if size.is_none() {
            self.wrong(
                name,
                &format!("expected a number from {points} to 10000, or cells from \"{cells}c\" to \"1000c\""),
            );
        }
        size
    }

    pub(super) fn mouse(&mut self, value: Value) -> MouseInput {
        let mut m = MouseInput::default();
        self.table("mouse", value, |r, key, path, v| {
            match key {
                "copy_on_select" => m.copy_on_select = r.boolean(path, v).unwrap_or(m.copy_on_select),
                "middle_click_paste" => m.middle_click_paste = r.boolean(path, v).unwrap_or(m.middle_click_paste),
                "focus_follows" => m.focus_follows = r.boolean(path, v).unwrap_or(m.focus_follows),
                "scroll" => r.amount(path, v, 0.1..=20., &mut m.scroll),
                "link_key" => {
                    let words = [("ctrl", LinkKey::Ctrl), ("alt", LinkKey::Alt), ("cmd", LinkKey::Cmd)];
                    r.choice(path, v, &words, &mut m.link_key);
                }
                _ => return false,
            }
            true
        });
        m
    }

    /// OpenType features: "ss01" turns one on, "-calt" off, and "cv02=3" gives it a value.
    pub(super) fn features(&mut self, name: &str, v: &Value) -> Vec<(String, u32)> {
        const WHAT: &str = "expected a list like { \"ss01\", \"-calt\", \"cv02=3\" }";
        let one = |text: &str| {
            let (tag, value) = match (text.strip_prefix('-'), text.split_once('=')) {
                (Some(tag), _) => (tag, 0),
                (None, Some((tag, value))) => (tag, value.parse().ok()?),
                (None, None) => (text, 1),
            };
            (tag.len() == 4 && tag.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| (tag.to_owned(), value))
        };
        if v.as_table().is_some_and(|t| t.is_empty()) {
            return vec![];
        }
        let words = self.words(name, v, WHAT).unwrap_or_default();
        let all: Option<Vec<_>> = words.iter().map(|w| one(w)).collect();
        all.unwrap_or_else(|| {
            self.wrong(name, WHAT);
            vec![]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Loaded {
        parse(text, None, Names { commands: &[], is_key: |_| true })
    }

    #[test]
    fn windows_the_mouse_and_the_font_can_be_set() {
        let l = read(
            r##"
            local o = ottertty
            o.window.remember_size = false
            o.window.width = 700
            o.window.height = "30c"
            o.window.start = "maximized"
            o.window.padding = 5
            o.mouse = { copy_on_select = true, middle_click_paste = false, scroll = 2.5, link_key = "alt", focus_follows = true }
            o.font.bold = "A"
            o.font.italic = "B"
            o.font.bold_italic = "C"
            o.font.features = { "ss01", "-calt", "cv02=3" }
            o.font.ligatures = false
            o.contrast = 4.5
            o.scrollbar = "never"
            o.bell = false
            o.shell = "fish"
            o.scrollback = 128
            o.ui.colors.selection = "blue"
            o.ui.colors.selection_text = "#ffffff"
            "##,
        );
        assert_eq!(l.problems, [""; 0]);
        let c = l.config;
        let (width, height) = (Extent::Points(700.), Extent::Cells(30));
        assert_eq!(c.opening, Opening { remember_size: false, width, height, start: Shown::Maximized });
        assert_eq!(c.window.padding, 5.);
        let mouse = MouseInput {
            copy_on_select: true,
            middle_click_paste: false,
            scroll: 2.5,
            link_key: LinkKey::Alt,
            focus_follows: true,
        };
        assert_eq!(c.mouse, mouse);
        let name = |n: &str| Some(n.to_owned());
        assert_eq!(c.styles, Styles { bold: name("A"), italic: name("B"), bold_italic: name("C") });
        assert_eq!(c.features, [("ss01".into(), 1), ("calt".into(), 0), ("cv02".into(), 3)]);
        assert_eq!((c.ligatures, c.contrast, c.scrollbar, c.bell), (false, 4.5, Scrollbar::Never, false));
        assert_eq!((c.restore.shell.as_deref(), c.restore.scrollback), (Some("fish"), Some(128)));
        assert_eq!(c.ui.colors.selection, Some(Tint::Palette(4)));
        assert!(c.ui.colors.selection_text.is_some());
    }

    #[test]
    fn wrong_values_keep_the_default() {
        let size = "expected a number from 100 to 10000, or cells from \"10c\" to \"1000c\"";
        for (text, want) in [
            ("window.width = 5", format!("window.width: {size}")),
            ("window.width = '5c'", format!("window.width: {size}")),
            ("window.width = '700'", format!("window.width: {size}")),
            ("window.start = 'big'", "window.start: expected \"normal\", \"maximized\" or \"fullscreen\"".into()),
            ("mouse.wheel = 1", "mouse.wheel: there is no such setting".into()),
            ("mouse.scroll = 0", "mouse.scroll: expected a number from 0.1 to 20".into()),
            ("scrollback = 0", "scrollback: expected a number from 1 to 1024".into()),
            (
                "font.features = { 'long1' }",
                "font.features: expected a list like { \"ss01\", \"-calt\", \"cv02=3\" }".into(),
            ),
            ("looks.a = { window = { width = 700 } }", "looks.a.window.width: there is no such setting".into()),
        ] {
            let l = read(&format!("ottertty.{text}"));
            assert_eq!(l.problems, [want], "{text}");
            assert_eq!((l.config.opening, l.config.mouse), (Opening::default(), MouseInput::default()));
        }
    }
}
