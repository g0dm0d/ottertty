//! What a key press in a window means.
use ottertty_vt::{KeyPress, Modifiers};

/// A key press as a GUI toolkit reports it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stroke<'a> {
    /// The key itself: a name such as `enter`, or its character without modifiers.
    /// On a layout without Latin letters it is still the Latin one.
    pub key: &'a str,
    /// What the key would type, if anything.
    pub typed: Option<&'a str>,
    pub mods: Modifiers,
    pub held: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    /// One for the app.
    Shortcut,
    /// Send it to the program with [`Screen::key`](crate::Screen::key).
    Press(KeyPress),
    /// Leave it to the system's text input, which may be composing.
    Text,
}

/// What a key press in the window means: a shortcut for the app, a press for
/// the program, or text for the system's input methods, which may be composing.
pub fn route(s: &Stroke, keys_as_events: bool, option_as_alt: bool) -> Route {
    if s.mods.cmd {
        // Like other terminals on macOS: the start and the end of the line,
        // and delete up to the start, when Cmd is the only modifier held. The
        // encoder writes the control codes in the terminal's current mode.
        let alone = !s.mods.ctrl && !s.mods.alt && !s.mods.shift;
        let key = match s.key.to_ascii_lowercase().as_str() {
            "left" if alone => "a",
            "right" if alone => "e",
            "backspace" if alone => "u",
            _ => return Route::Shortcut,
        };
        let mods = Modifiers { ctrl: true, ..Modifiers::default() };
        return press(&Stroke { key, typed: None, mods, held: s.held }, None);
    }
    if named(s.key) {
        return press(s, s.typed);
    }
    if s.mods.ctrl || (s.mods.alt && option_as_alt) {
        // The key's own character, not the symbol Option would type.
        return press(s, (s.key.chars().count() == 1).then_some(s.key));
    }
    if keys_as_events {
        return press(s, s.typed);
    }
    Route::Text
}

/// The press for a stroke, or text when the key is not one the encoder knows.
fn press(s: &Stroke, typed: Option<&str>) -> Route {
    match KeyPress::new(s.key, s.mods, typed, s.held) {
        Some(k) => Route::Press(k),
        None => Route::Text,
    }
}

/// The keys that are never text: they reach the program as themselves.
fn named(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    if matches!(
        key.as_str(),
        "enter"
            | "return"
            | "tab"
            | "esc"
            | "escape"
            | "backspace"
            | "delete"
            | "del"
            | "insert"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
    ) {
        return true;
    }
    key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=25).contains(&n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ottertty_vt::Term;

    const NONE: Modifiers = Modifiers { ctrl: false, alt: false, shift: false, cmd: false };
    const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
    const ALT: Modifiers = Modifiers { alt: true, ..NONE };
    const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
    const CMD: Modifiers = Modifiers { cmd: true, ..NONE };

    fn stroke<'a>(key: &'a str, typed: Option<&'a str>, mods: Modifiers) -> Stroke<'a> {
        Stroke { key, typed, mods, held: false }
    }

    /// What reaches the program: "text" for the input method, "app" for a shortcut, or bytes.
    fn sent(t: &mut Term, s: Stroke, option_as_alt: bool) -> String {
        match route(&s, t.keys_as_events().unwrap(), option_as_alt) {
            Route::Shortcut => "app".into(),
            Route::Text => "text".into(),
            Route::Press(k) => String::from_utf8(t.encode_key(&k).unwrap()).unwrap(),
        }
    }

    #[test]
    fn ordinary_keys() {
        let mut t = Term::new(80, 24).unwrap();
        let ctrl_shift = Modifiers { ctrl: true, shift: true, ..NONE };
        let table = [
            (stroke("a", Some("a"), NONE), "text"),
            (stroke("a", Some("A"), SHIFT), "text"),
            (stroke("space", Some(" "), NONE), "text"),
            (stroke("space", Some(" "), CTRL), "\0"),
            // The Russian layout: the key is Latin, the text is not.
            (stroke("c", Some("с"), NONE), "text"),
            (stroke("c", None, CTRL), "\x03"),
            (stroke("d", None, CTRL), "\x04"),
            (stroke("z", None, CTRL), "\x1a"),
            (stroke("c", Some("с"), CTRL), "\x03"),
            (stroke("c", None, CMD), "app"),
            // Like other terminals on macOS: the start and the end of the line, and delete up to the start.
            (stroke("left", None, CMD), "\x01"),
            (stroke("right", None, CMD), "\x05"),
            (stroke("backspace", None, CMD), "\x15"),
            (stroke("left", None, Modifiers { shift: true, ..CMD }), "app"),
            (stroke("up", None, CMD), "app"),
            (stroke("[", None, CTRL), "\x1b"),
            (stroke("enter", Some("\n"), NONE), "\r"),
            (stroke("tab", Some("\t"), NONE), "\t"),
            (stroke("tab", None, SHIFT), "\x1b[Z"),
            (stroke("escape", None, NONE), "\x1b"),
            (stroke("backspace", None, NONE), "\x7f"),
            (stroke("backspace", None, ALT), "\x1b\x7f"),
            (stroke("up", None, NONE), "\x1b[A"),
            // Shells know these as "back one word" and "forward one word".
            (stroke("left", None, ALT), "\x1bb"),
            (stroke("right", None, ALT), "\x1bf"),
            (stroke("up", None, ALT), "\x1b[1;3A"),
            (stroke("left", None, Modifiers { shift: true, ..ALT }), "\x1b[1;4D"),
            (stroke("right", None, ctrl_shift), "\x1b[1;6C"),
            (stroke("delete", None, NONE), "\x1b[3~"),
            (stroke("f5", None, NONE), "\x1b[15~"),
            (stroke("somekey", None, NONE), "text"),
        ];
        for (s, want) in table {
            assert_eq!(sent(&mut t, s, false), want, "{s:?}");
        }
    }

    #[test]
    fn option_types_symbols_or_is_alt() {
        let mut t = Term::new(80, 24).unwrap();
        let s = stroke("s", Some("ß"), ALT);
        assert_eq!(sent(&mut t, s, false), "text");
        assert_eq!(sent(&mut t, s, true), "\x1bs");
        let shifted = stroke("b", Some("ı"), Modifiers { alt: true, shift: true, ..NONE });
        assert_eq!(sent(&mut t, shifted, true), "\x1bB");
    }

    #[test]
    fn the_kitty_protocol() {
        let mut t = Term::new(80, 24).unwrap();
        // Disambiguate only: text stays text, and Ctrl+[ differs from Esc.
        t.feed(b"\x1b[>1u").unwrap();
        assert_eq!(sent(&mut t, stroke("a", Some("a"), NONE), false), "text");
        assert_eq!(sent(&mut t, stroke("[", None, CTRL), false), "\x1b[91;5u");
        assert_eq!(sent(&mut t, stroke("escape", None, NONE), false), "\x1b[27u");
        // A program that asked for escape codes gets the real key.
        assert_eq!(sent(&mut t, stroke("left", None, ALT), false), "\x1b[1;3D");
        // Event types: a held key is a repeat.
        t.feed(b"\x1b[>3u").unwrap();
        let held = Stroke { held: true, ..stroke("up", None, NONE) };
        assert_eq!(sent(&mut t, held, false), "\x1b[1;1:2A");
        // Everything as escape codes, with the text.
        t.feed(b"\x1b[>25u").unwrap();
        assert_eq!(sent(&mut t, stroke("a", Some("a"), NONE), false), "\x1b[97;;97u");
        assert_eq!(sent(&mut t, stroke("a", Some("A"), SHIFT), false), "\x1b[97;2;65u");
        assert_eq!(sent(&mut t, stroke("enter", Some("\n"), NONE), false), "\x1b[13u");
        t.feed(b"\x1b[<3u").unwrap();
        assert_eq!(sent(&mut t, stroke("a", Some("a"), NONE), false), "text");
    }
}
