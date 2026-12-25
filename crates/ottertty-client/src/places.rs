//! Which windows were open and where, in a file of its own.
use crate::Address;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// The other computer whose session it showed. None is this one.
    #[serde(default)]
    host: Option<String>,
    pub session: String,
    /// The screen, by an ID that stays the same.
    #[serde(default)]
    pub screen: Option<String>,
    /// Left, top, width and height, in points from the corner of the screen.
    pub area: [f32; 4],
}

impl Place {
    pub fn new(server: &Address, session: String, screen: Option<String>, area: [f32; 4]) -> Self {
        Place { host: server.host().map(|_| server.to_string()), session, screen, area }
    }

    /// Where the session is; `home` is the server here. None if the file has nonsense.
    pub fn server(&self, home: &Address) -> Option<Address> {
        self.host.as_ref().map_or(Some(home.clone()), |h| crate::hosts::parse(h).ok())
    }
}

/// A file that is missing or broken means no windows. Impossible sizes are left out.
pub fn load(file: &Path) -> Vec<Place> {
    let text = std::fs::read(file).unwrap_or_default();
    let mut all: Vec<Place> = serde_json::from_slice(&text).unwrap_or_default();
    all.retain(|p| p.area.iter().all(|n| n.is_finite()) && p.area[2] >= 100. && p.area[3] >= 60.);
    all
}

pub fn save(file: &Path, places: &[Place]) -> anyhow::Result<()> {
    let new = file.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, serde_json::to_vec_pretty(places)?)?;
    Ok(std::fs::rename(new, file)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_remembered() {
        let file = std::env::temp_dir().join(format!("ottertty-places-{}", std::process::id()));
        assert_eq!(load(&file), []);
        let home = Address::Local("/tmp/x".into());
        let far = crate::hosts::parse("me@dev:22").unwrap();
        let area = [10., 20., 900., 600.];
        let all = [Place::new(&home, "s_1".into(), None, area), Place::new(&far, "s_2".into(), Some("a".into()), area)];
        save(&file, &all).unwrap();
        let read = load(&file);
        assert_eq!(read, all);
        assert_eq!(read[0].server(&home), Some(home.clone()));
        assert_eq!(read[1].server(&home), Some(far.clone()));
        save(&file, &[Place::new(&far, "s_3".into(), None, [0., 0., 1., 1.])]).unwrap();
        assert_eq!(load(&file), []);
        std::fs::write(&file, "nonsense").unwrap();
        assert_eq!(load(&file), []);
        std::fs::remove_file(&file).unwrap();
    }
}
