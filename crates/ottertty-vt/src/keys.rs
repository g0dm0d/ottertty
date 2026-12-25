use crate::Result;
use libghostty_vt::key::{Action, Event, Key, Mods};

/// The modifier keys as the window reports them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
}

impl From<Modifiers> for Mods {
    fn from(m: Modifiers) -> Mods {
        let mut set = Mods::empty();
        set.set(Mods::CTRL, m.ctrl);
        set.set(Mods::ALT, m.alt);
        set.set(Mods::SHIFT, m.shift);
        set.set(Mods::SUPER, m.cmd);
        set
    }
}

/// A key with modifiers, such as `ctrl+c`.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyPress {
    key: Key,
    mods: Mods,
    /// The character of the key itself, without modifiers, for a character key.
    /// It is the unshifted code point the program hears about.
    char: Option<char>,
    /// What the key types, if it types anything, with the shift already folded
    /// in, so the program types the text once and the shift counts as spent.
    text: Option<String>,
    /// True while the key is held, which programs that asked for key events
    /// see as a repeat.
    held: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown key \"{0}\"; use names such as enter, ctrl+c, shift+tab, f5 or a single character")]
pub struct KeyError(String);

pub fn parse_key(name: &str) -> std::result::Result<KeyPress, KeyError> {
    let err = || KeyError(name.into());
    // The last part is the key. It may be "+" itself, as in "ctrl++".
    let (mods, key) = match name.strip_suffix('+') {
        Some("") => ("", "+"),
        Some(rest) => (rest.strip_suffix('+').ok_or_else(err)?, "+"),
        None => match name.rsplit_once('+') {
            Some(("", _)) => return Err(err()),
            Some(parts) => parts,
            None => ("", name),
        },
    };
    let mut set = Modifiers::default();
    for m in mods.split('+').filter(|_| !mods.is_empty()) {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => set.ctrl = true,
            "alt" | "opt" | "option" => set.alt = true,
            "shift" => set.shift = true,
            "super" | "cmd" | "command" => set.cmd = true,
            _ => return Err(err()),
        }
    }
    // An uppercase character means the shift was held to type it.
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_uppercase()
    {
        set.shift = true;
    }
    KeyPress::new(key, set, None, false).ok_or_else(err)
}

fn char_key(c: char) -> Key {
    let offset = |base: Key, from: char| Key::try_from(base as i32 + (c.to_ascii_lowercase() as i32 - from as i32));
    match c {
        'a'..='z' | 'A'..='Z' => offset(Key::A, 'a').unwrap_or(Key::Unidentified),
        '0'..='9' => offset(Key::Digit0, '0').unwrap_or(Key::Unidentified),
        ' ' => Key::Space,
        _ => Key::Unidentified,
    }
}

fn named_key(name: &str) -> Option<Key> {
    Some(match name {
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "space" => Key::Space,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" => Key::Insert,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        _ => {
            let n: i32 = name.strip_prefix('f')?.parse().ok().filter(|n| (1..=25).contains(n))?;
            Key::try_from(Key::F1 as i32 + n - 1).ok()?
        }
    })
}

/// The text a key types, if it types any. The encoder must not be given C0
/// control characters, which are never text a person typed.
fn printable(typed: Option<&str>) -> Option<String> {
    let t = typed?;
    (!t.is_empty() && t.chars().all(|c| !c.is_control())).then(|| t.to_owned())
}

/// Fold the shift into the text when it is held, so the shifted form reaches
/// the encoder once instead of being applied to the unshifted character.
fn shifted(text: String, mods: Mods) -> String {
    if !mods.contains(Mods::SHIFT) {
        return text;
    }
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => {
            let upper = c.to_uppercase().next().unwrap_or(c);
            format!("{upper}{}", chars.as_str())
        }
        None => text,
    }
}

impl KeyPress {
    /// A press from the key as a GUI reports it: its name or character, the
    /// modifiers held, and the text the key would type. None for a name that
    /// is not a key.
    pub fn new(key: &str, mods: Modifiers, typed: Option<&str>, held: bool) -> Option<KeyPress> {
        let set: Mods = mods.into();
        let mut chars = key.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_control() {
                return None;
            }
            // A character key types its own character unless told otherwise.
            let text = printable(typed).unwrap_or_else(|| c.to_string());
            return Some(KeyPress { key: char_key(c), mods: set, char: Some(c), text: Some(shifted(text, set)), held });
        }
        let key = named_key(&key.to_ascii_lowercase())?;
        // Space is the one named key that types a character of its own.
        let text = printable(typed).or_else(|| (key == Key::Space).then(|| " ".to_owned()));
        Some(KeyPress { key, mods: set, char: None, text, held })
    }

    /// Whether this is Ctrl+[ and nothing else. The encoder sends CSI 91;5u
    /// for it, but Esc is what Ctrl+[ has always meant to a program.
    pub(crate) fn is_ctrl_bracket(&self) -> bool {
        self.char == Some('[') && self.mods == Mods::CTRL
    }

    /// Alt+Left or Alt+Right and nothing else, and the byte the shell reads as
    /// a word jump: `b` back one word, `f` forward one. Shells do not bind the
    /// escape codes the encoder would send for them.
    pub(crate) fn alt_word_jump(&self) -> Option<u8> {
        if self.mods != Mods::ALT {
            return None;
        }
        match self.key {
            Key::ArrowLeft => Some(b'b'),
            Key::ArrowRight => Some(b'f'),
            _ => None,
        }
    }

    pub(crate) fn event(&self) -> Result<Event<'static>> {
        let mut e = Event::new()?;
        let action = if self.held { Action::Repeat } else { Action::Press };
        e.set_action(action).set_key(self.key).set_mods(self.mods);
        if let Some(t) = &self.text {
            // The unshifted code point is the key itself. The shift counts as
            // consumed when the text already carries it, so it is not typed twice.
            if let Some(c) = t.chars().next() {
                e.set_unshifted_codepoint(self.char.unwrap_or(c).to_lowercase().next().unwrap_or(c));
                if self.mods.contains(Mods::SHIFT) && c.is_uppercase() {
                    e.set_consumed_mods(Mods::SHIFT);
                }
            }
            e.set_utf8(Some(t.as_str()));
        }
        Ok(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(parse_key("Ctrl+C").unwrap().mods, Mods::CTRL | Mods::SHIFT);
        assert_eq!(parse_key("ctrl++").unwrap().text, Some("+".to_owned()));
        assert_eq!(parse_key("control+alt+delete").unwrap().key, Key::Delete);
        for bad in ["", "ctrl+", "hyper+a", "entr", "f0", "f99", "+a", "\n"] {
            assert!(parse_key(bad).is_err(), "{bad:?}");
        }
    }
}
