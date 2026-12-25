//! Copies files to other computers and back, with scp.
use crate::address::Host;
use anyhow::{Context, bail};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

/// One side of a copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Here(PathBuf),
    /// Relative to the home there.
    There(String),
}

impl Place {
    /// A path on the other computer has a colon in front.
    pub fn parse(text: &str) -> Self {
        match text.strip_prefix(':') {
            Some(there) => Place::There(there.into()),
            None => Place::Here(text.into()),
        }
    }
}

/// Copies files and whole folders into `to`, or to that name if it is a single one. With
/// `show`, scp speaks to the terminal itself.
pub fn copy(host: &Host, from: &[Place], to: &Place, show: bool) -> anyhow::Result<()> {
    if from.iter().any(|p| matches!(p, Place::There(_)) == matches!(to, Place::There(_))) {
        bail!("a copy goes from one computer to the other; put a colon in front of paths on {host}");
    }
    let mut cmd = host.scp()?;
    for p in from.iter().chain([to]) {
        match p {
            // Anything with a colon would be a host for scp, and a dash an option.
            Place::Here(p) if p.is_absolute() => cmd.arg(p),
            Place::Here(p) => cmd.arg(Path::new(".").join(p)),
            Place::There(p) => cmd.arg(format!("{}:{p}", host.for_scp())),
        };
    }
    if show {
        let status = cmd.status().context("can't start scp")?;
        if !status.success() {
            bail!("not everything was copied");
        }
        return Ok(());
    }
    let done = cmd.stdin(Stdio::null()).output().context("can't start scp")?;
    if !done.status.success() {
        let said = String::from_utf8_lossy(&done.stderr);
        bail!("{}", said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("scp failed"));
    }
    Ok(())
}

/// Copies files into a new temporary folder there that only the user can read. Returns their
/// paths there.
pub fn hand_over(host: &Host, files: &[PathBuf]) -> anyhow::Result<Vec<String>> {
    let folder = host.run("mktemp -d /tmp/ottertty-files-XXXXXXXX", Stdio::null())?;
    // A greeting of the shell there may come first.
    let folder = folder.lines().rfind(|l| l.starts_with("/tmp/")).context("no folder was made there")?.trim();
    let from: Vec<_> = files.iter().cloned().map(Place::Here).collect();
    copy(host, &from, &Place::There(format!("{folder}/")), false)?;
    let name = |f: &PathBuf| Some(format!("{folder}/{}", f.file_name()?.to_str()?));
    files.iter().map(|f| name(f).with_context(|| format!("{} has an odd name", f.display()))).collect()
}

/// The paths as if typed in a shell, as other terminals write them for dropped files. Agents
/// recognize files by this. None if a name could do something when it is typed.
pub fn typed<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut text = String::new();
    for path in paths {
        for c in path.chars() {
            if c.is_control() {
                return None;
            }
            if c.is_ascii() && !c.is_ascii_alphanumeric() && !"/._-+,:@%=".contains(c) {
                text.push('\\');
            }
            text.push(c);
        }
        text.push(' ');
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_written_for_a_shell() {
        let t = typed(["/a/b.png", "/it's (1) $x/привет мир"]).unwrap();
        assert_eq!(t, "/a/b.png /it\\'s\\ \\(1\\)\\ \\$x/привет\\ мир ");
        assert_eq!(typed(["/a\nrm -rf x"]), None);
        assert_eq!(typed(["/a\x1b[201~"]), None);
    }

    #[test]
    fn a_colon_marks_the_other_computer() {
        assert_eq!(Place::parse(":a/b"), Place::There("a/b".into()));
        assert_eq!(Place::parse(":"), Place::There(String::new()));
        assert_eq!(Place::parse("a:b"), Place::Here("a:b".into()));
        let host = crate::hosts::parse("nowhere").unwrap().host().unwrap().clone();
        let (here, there) = (Place::parse("a"), Place::parse(":b"));
        assert!(copy(&host, std::slice::from_ref(&here), &here, false).is_err());
        assert!(copy(&host, &[here, there.clone()], &there, false).is_err());
    }
}
