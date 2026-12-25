//! Which other computers a window shows sessions of, and which ones ssh knows.
use crate::Address;
use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

/// What the window remembers about other computers, in a file of its own: the settings are the
/// user's to write.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hosts {
    /// As `ssh://HOST`, in the order they were added.
    hosts: Vec<String>,
    /// Where the session shown last is. None is this computer.
    last: Option<String>,
    /// What the user calls them.
    names: BTreeMap<String, String>,
}

impl Hosts {
    /// A file that is missing or broken is an empty list.
    pub fn load(file: &Path) -> Self {
        let text = std::fs::read(file).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    /// Other windows may have changed the file, so a change starts from what is in it now.
    pub fn change(file: &Path, change: impl FnOnce(&mut Self)) -> anyhow::Result<()> {
        let before = Self::load(file);
        let mut now = before.clone();
        change(&mut now);
        if now == before {
            return Ok(());
        }
        std::fs::create_dir_all(file.parent().context("no folder")?)?;
        let new = file.with_extension(format!("{}.new", std::process::id()));
        let mut f = std::fs::File::create(&new)?;
        f.write_all(&serde_json::to_vec_pretty(&now)?)?;
        Ok(std::fs::rename(new, file)?)
    }

    pub fn all(&self) -> Vec<Address> {
        self.hosts.iter().filter_map(|h| parse(h).ok()).collect()
    }

    /// The other computer whose session was shown last.
    pub fn last(&self) -> Option<Address> {
        parse(self.last.as_ref()?).ok()
    }

    /// Notes that a session there is shown, and keeps the host.
    pub fn shown(&mut self, server: &Address) {
        let host = server.host().map(|_| server.to_string());
        if let Some(h) = host.as_ref().filter(|h| !self.hosts.contains(h)) {
            self.hosts.push(h.clone());
        }
        self.last = host;
    }

    /// What the user calls a computer, if they gave it a name.
    pub fn name(&self, server: &Address) -> Option<&str> {
        self.names.get(&server.to_string()).map(String::as_str)
    }

    /// Without a name, or with an empty one, it goes by its address again.
    pub fn rename(&mut self, server: &Address, name: &str) {
        match name.trim() {
            "" => self.names.remove(&server.to_string()),
            name => self.names.insert(server.to_string(), name.into()),
        };
    }

    pub fn forget(&mut self, server: &Address) {
        let host = server.to_string();
        self.hosts.retain(|h| *h != host);
        self.last.take_if(|h| *h == host);
        self.names.remove(&host);
    }
}

/// What a person types for another computer: `dev`, `me@dev:2222`, `ssh dev` or `ssh://dev`.
pub fn parse(text: &str) -> anyhow::Result<Address> {
    let text = text.trim();
    let text = text.strip_prefix("ssh ").unwrap_or(text).trim();
    let address: Address = match text.strip_prefix("ssh://") {
        Some(_) => text.parse()?,
        None => format!("ssh://{text}").parse()?,
    };
    if address.host().is_none() {
        bail!("{text:?} is not another computer");
    }
    Ok(address)
}

/// The names in the user's ssh configuration, without patterns.
pub fn from_ssh_config() -> Vec<String> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return vec![] };
    let mut names = vec![];
    read_config(&home.join(".ssh/config"), &home, 0, &mut names);
    names
}

fn read_config(file: &Path, home: &Path, depth: usize, names: &mut Vec<String>) {
    let Ok(text) = std::fs::read_to_string(file) else { return };
    for line in text.lines() {
        // `Host a b`, `Host=a` and `host "a"` all mean the same.
        let line = line.trim().replace(['=', '"'], " ");
        let mut words = line.split_whitespace();
        match words.next().map(str::to_lowercase).as_deref() {
            Some("host") => {
                for name in words.take_while(|w| !w.starts_with('#')) {
                    if !name.contains(['*', '?', '!']) && parse(name).is_ok() && !names.iter().any(|n| n == name) {
                        names.push(name.into());
                    }
                }
            }
            // Files by pattern are left out; names from there can still be typed.
            Some("include") if depth < 4 => {
                for path in words {
                    let path = match path.strip_prefix("~/") {
                        Some(rest) => home.join(rest),
                        None => home.join(".ssh").join(path),
                    };
                    read_config(&path, home, depth + 1, names);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ottertty-hosts-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn people_write_hosts_in_many_ways() {
        for text in ["me@dev:22", " me@dev:22 ", "ssh me@dev:22", "ssh://me@dev:22"] {
            assert_eq!(parse(text).unwrap().to_string(), "ssh://me@dev:22", "{text}");
        }
        for text in ["", "ssh", "-oProxyCommand=x", "a b", "/tmp/socket", "http://dev"] {
            assert!(parse(text).is_err() || text == "ssh", "{text}");
        }
    }

    #[test]
    fn hosts_are_kept_until_they_are_forgotten() {
        let dir = folder("kept");
        let file = dir.join("s.hosts");
        assert_eq!(Hosts::load(&file), Hosts::default());
        let (dev, nas) = (parse("dev").unwrap(), parse("nas").unwrap());
        for at in [&dev, &nas, &dev] {
            Hosts::change(&file, |h| h.shown(at)).unwrap();
        }
        let h = Hosts::load(&file);
        assert_eq!((h.all(), h.last()), (vec![dev.clone(), nas.clone()], Some(dev.clone())));
        // Being here again keeps the hosts.
        Hosts::change(&file, |h| h.shown(&Address::Local("/s".into()))).unwrap();
        assert_eq!((Hosts::load(&file).all().len(), Hosts::load(&file).last()), (2, None));
        Hosts::change(&file, |h| h.shown(&dev)).unwrap();
        Hosts::change(&file, |h| h.rename(&dev, " my box ")).unwrap();
        Hosts::change(&file, |h| h.rename(&nas, "x")).unwrap();
        Hosts::change(&file, |h| h.rename(&nas, " ")).unwrap();
        assert_eq!((Hosts::load(&file).name(&dev), Hosts::load(&file).name(&nas)), (Some("my box"), None));
        Hosts::change(&file, |h| h.forget(&dev)).unwrap();
        assert_eq!(Hosts::load(&file).name(&dev), None);
        assert_eq!((Hosts::load(&file).all(), Hosts::load(&file).last()), (vec![nas], None));
        std::fs::write(&file, "{broken").unwrap();
        assert_eq!(Hosts::load(&file), Hosts::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_come_from_the_ssh_configuration() {
        let dir = folder("ssh");
        std::fs::create_dir_all(dir.join(".ssh")).unwrap();
        let config =
            "Include more\nHost dev nas # mine\n  HostName 10.0.0.1\nHost *.lan !x\nhost = \"box\"\nHost dev\n";
        std::fs::write(dir.join(".ssh/config"), config).unwrap();
        std::fs::write(dir.join(".ssh/more"), "Host first\nInclude config\n").unwrap();
        let mut names = vec![];
        read_config(&dir.join(".ssh/config"), &dir, 0, &mut names);
        names.sort();
        assert_eq!(names, ["box", "dev", "first", "nas"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
