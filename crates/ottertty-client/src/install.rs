//! Puts ottertty on another computer, over the same ssh that reaches it later.
use crate::{
    address::Host,
    client::{Error, Result, server_binary},
};
use anyhow::{Context, bail};
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
};

/// Receives a program of $1 bytes. The old one is only replaced once the new one has run there.
const RECEIVE: &str = r#"
set -e
dir="$HOME/.local/bin" new="$HOME/.local/bin/.ottertty.$$"
mkdir -p "$dir"
trap "rm -f \"$new\"" EXIT
cat > "$new"
[ "$(wc -c < "$new")" -eq SIZE ] || { echo "the file did not arrive whole" >&2; exit 1; }
chmod 755 "$new"
"$new" --version
mv -f "$new" "$dir/ottertty"
"#;

/// Installs to `~/.local/bin/ottertty` there and returns what its `--version` says. Without a
/// `program`, one that comes with this ottertty and fits the other computer.
pub fn install(host: &Host, program: Option<&Path>) -> Result<String> {
    let program = match program {
        Some(p) => p.to_owned(),
        None => {
            let system = host.run("uname -sm", Stdio::null()).with_context(|| format!("can't look at {host}"))?;
            let own = std::env::current_exe().map_err(Error::Io)?;
            fitting(system.trim(), &server_binary(&own).canonicalize().unwrap_or(own))?
        }
    };
    let file = File::open(&program).with_context(|| format!("can't read {}", program.display()))?;
    let size = file.metadata().map_err(Error::Io)?.len();
    let script = RECEIVE.replace("SIZE", &size.to_string());
    let version = host.run(&script, file.into()).with_context(|| format!("can't install ottertty on {host}"))?;
    Ok(version.trim().to_owned())
}

/// The program for a computer by its `uname -sm`. `own` is the one for this computer.
fn fitting(system: &str, own: &Path) -> anyhow::Result<PathBuf> {
    let (os, arch) = system.split_once(' ').unwrap_or((system, ""));
    let arch = match arch {
        "arm64" => "aarch64",
        "amd64" => "x86_64",
        a => a,
    };
    // In the app: Contents/MacOS/ottertty and Contents/Resources/hosts/. In a Linux package:
    // bin/ottertty and lib/ottertty/hosts/, which leaves out the one that bin/ottertty already is.
    if let ("Linux", Some(root)) = (os, own.ancestors().nth(2)) {
        let shipped = ["Resources/hosts", "lib/ottertty/hosts"]
            .map(|folder| root.join(folder).join(format!("ottertty-linux-{arch}")));
        if let Some(p) = shipped.into_iter().find(|p| p.exists()) {
            return Ok(p);
        }
    }
    let here = if cfg!(target_os = "macos") { "Darwin" } else { "Linux" };
    if (os, arch) == (here, std::env::consts::ARCH) {
        return Ok(own.to_owned());
    }
    bail!("this ottertty brings no program for {system}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_fits_the_other_computer() {
        let dir = std::env::temp_dir().join(format!("ottertty-fit-{}", std::process::id()));
        let (own, hosts) = (dir.join("MacOS/ottertty"), dir.join("Resources/hosts"));
        std::fs::create_dir_all(&hosts).unwrap();
        for arch in ["x86_64", "aarch64"] {
            std::fs::write(hosts.join(format!("ottertty-linux-{arch}")), "").unwrap();
        }
        let name = |system| fitting(system, &own).map(|p| p.strip_prefix(&dir).unwrap().display().to_string());
        assert_eq!(name("Linux x86_64").unwrap(), "Resources/hosts/ottertty-linux-x86_64");
        assert_eq!(name("Linux aarch64").unwrap(), "Resources/hosts/ottertty-linux-aarch64");
        for bad in ["Linux riscv64", "FreeBSD amd64", "", "Linux ../../x"] {
            assert!(name(bad).is_err(), "{bad}");
        }
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            assert_eq!(name("Darwin arm64").unwrap(), "MacOS/ottertty");
            assert!(name("Darwin x86_64").is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_linux_package_brings_programs_for_other_computers() {
        let dir = std::env::temp_dir().join(format!("ottertty-fit-package-{}", std::process::id()));
        let (own, hosts) = (dir.join("bin/ottertty"), dir.join("lib/ottertty/hosts"));
        std::fs::create_dir_all(&hosts).unwrap();
        std::fs::write(hosts.join("ottertty-linux-aarch64"), "").unwrap();
        assert_eq!(fitting("Linux aarch64", &own).unwrap(), hosts.join("ottertty-linux-aarch64"));
        assert!(fitting("Linux riscv64", &own).is_err());
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(fitting("Linux x86_64", &own).unwrap(), own);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
