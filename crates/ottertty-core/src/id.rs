use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Session,
    Tab,
    Pane,
}

impl Kind {
    fn prefix(self) -> u8 {
        match self {
            Kind::Session => b's',
            Kind::Tab => b't',
            Kind::Pane => b'p',
        }
    }
}

/// A prefix and 10 random characters, such as `s_4k7x2m9qda`.
/// With 32^10 values, a repeat isn't a practical concern.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id([u8; 12]);

/// Without i, l, o and u, which are easy to misread.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

impl Id {
    pub fn new(kind: Kind) -> Self {
        let mut id = [b'_'; 12];
        id[0] = kind.prefix();
        getrandom::fill(&mut id[2..]).expect("the system provides random bytes");
        for b in &mut id[2..] {
            *b = ALPHABET[*b as usize % 32];
        }
        Id(id)
    }

    /// An ID written down earlier.
    pub fn parse(kind: Kind, text: &str) -> Option<Self> {
        let id: [u8; 12] = text.as_bytes().try_into().ok()?;
        let ok = id[0] == kind.prefix() && id[1] == b'_' && id[2..].iter().all(|b| ALPHABET.contains(b));
        ok.then_some(Id(id))
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("IDs are ASCII")
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape() {
        let (a, b) = (Id::new(Kind::Pane), Id::new(Kind::Pane));
        assert_ne!(a, b);
        assert!(a.as_str().starts_with("p_") && a.as_str().len() == 12);
        assert_eq!(Id::parse(Kind::Pane, a.as_str()), Some(a));
        for bad in ["", "p_", "p_../../../x", "s_0123456789", "p_012345678l"] {
            assert_eq!(Id::parse(Kind::Pane, bad), None, "{bad}");
        }
    }
}
