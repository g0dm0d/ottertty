//! Ports of another computer, reachable on this one through ssh.
use crate::{address::Host, askpass};
use anyhow::{Context, bail};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    process::{Child, Stdio},
    time::Duration,
};

/// An ssh that leads one port here to one there. It ends with this value, and also when this
/// process dies: the command there waits for the end of its input, which is held here.
pub struct Forward {
    ssh: Child,
    said: File,
    pub local: u16,
    /// The host and the ports, if the shared connection has to be told to close them.
    shared: Option<(Host, String)>,
}

impl Forward {
    /// Leads `local` to `remote` on the host and returns once it works. Without `local`, the
    /// same number is used here, or any free one if that is taken.
    pub fn open(host: &Host, local: Option<u16>, remote: u16) -> anyhow::Result<Self> {
        let local = match local {
            Some(p) if !is_free(p) => bail!("port {p} is already used on this computer"),
            Some(p) => p,
            None if is_free(remote) => {
                let same = Self::lead(host, remote, remote);
                // Somebody else may have taken it just now.
                if same.is_ok() || is_free(remote) {
                    return same;
                }
                any_free()?
            }
            None => any_free()?,
        };
        Self::lead(host, local, remote)
    }

    fn lead(host: &Host, local: u16, remote: u16) -> anyhow::Result<Self> {
        let mut said = tempfile::tempfile()?;
        let lead = format!("-Llocalhost:{local}:localhost:{remote}");
        askpass::log_in(host)?;
        // The shared connection isn't used if it can be helped: it keeps the port open if this
        // process dies. But another login could need the password again.
        let shared = askpass::needed_answer(host).then(|| (host.clone(), lead.clone()));
        // The first value of an option counts, so these win.
        let own: &[&str] = if shared.is_some() { &[] } else { &["-oControlMaster=no", "-oControlPath=none"] };
        let mut cmd = host.ssh(&[own, &["-oExitOnForwardFailure=yes", "-oGatewayPorts=no", &lead]].concat())?;
        cmd.arg("exec sh -c 'echo ready; exec cat >/dev/null'");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(said.try_clone()?);
        let mut ssh = cmd.spawn().context("can't start ssh")?;
        // A greeting of the shell there may come first.
        let out = BufReader::new(ssh.stdout.take().expect("it is piped"));
        let ready = out.lines().map_while(Result::ok).any(|l| l == "ready");
        if ready {
            return Ok(Forward { ssh, said, local, shared });
        }
        let _ = ssh.kill();
        let _ = ssh.wait();
        bail!("can't reach port {remote} on {host}: {}", read(&mut said).unwrap_or("the connection failed".into()))
    }

    /// Why it doesn't work any more, if it doesn't.
    pub fn ended(&mut self) -> Option<String> {
        match self.ssh.try_wait() {
            Ok(None) => None,
            Ok(Some(_)) => Some(read(&mut self.said).unwrap_or("the connection was lost".into())),
            Err(e) => Some(e.to_string()),
        }
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        let _ = self.ssh.kill();
        let _ = self.ssh.wait();
        if let Some(Ok(mut cancel)) = self.shared.as_ref().map(|(h, lead)| h.command(&["-Ocancel", lead], false)) {
            let _ = cancel.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
}

/// What ssh had to say at the end.
fn read(said: &mut File) -> Option<String> {
    let mut text = vec![];
    said.rewind().and_then(|_| said.read_to_end(&mut text)).ok()?;
    let text = String::from_utf8_lossy(&text);
    // It also reports every single connection that found nobody there. The end is what counts.
    text.lines().map(str::trim).rfind(|l| !l.is_empty()).map(Into::into)
}

fn any_free() -> anyhow::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port())
}

/// Whether nothing on this computer has a port. ssh is content if it gets it for only one of
/// the two addresses, and the other one would lead somewhere else.
fn is_free(port: u16) -> bool {
    let addresses = [SocketAddr::from((Ipv4Addr::LOCALHOST, port)), (Ipv6Addr::LOCALHOST, port).into()];
    let answers = |a: &SocketAddr| TcpStream::connect_timeout(a, Duration::from_millis(200)).is_ok();
    TcpListener::bind(addresses[0]).is_ok() && !addresses.iter().any(answers)
}

/// `PORT` or `HERE:THERE`.
pub fn parse(text: &str) -> Option<(Option<u16>, u16)> {
    let port = |s: &str| s.trim().parse::<u16>().ok().filter(|p| *p > 0);
    match text.split_once(':') {
        Some((here, there)) => Some((Some(port(here)?), port(there)?)),
        None => Some((None, port(text)?)),
    }
}

/// A port something listens on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listening {
    pub port: u16,
    /// Whether the user started what listens, and not the system.
    pub own: bool,
}

/// What listens on the host, the user's own programs first.
pub fn listening(host: &Host) -> anyhow::Result<Vec<Listening>> {
    const LOOK: &str = "if [ -r /proc/net/tcp ]; then id -u; cat /proc/net/tcp /proc/net/tcp6 2>/dev/null; \
        else PATH=\"$PATH:/usr/sbin\" lsof -nP -a -u $(id -u) -iTCP -sTCP:LISTEN -Fn 2>/dev/null; fi; true";
    Ok(ports(&host.run(LOOK, Stdio::null())?))
}

fn ports(text: &str) -> Vec<Listening> {
    let uid = text.lines().next().unwrap_or_default();
    let mut all: Vec<Listening> = vec![];
    for line in text.lines() {
        let found = match line.strip_prefix('n') {
            // From lsof, which was only asked for the user's own.
            Some(name) => name.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).map(|port| (port, true)),
            None => {
                let f: Vec<_> = line.split_whitespace().collect();
                // The state 0A is LISTEN.
                let listens = f.get(3) == Some(&"0A");
                let port = f.get(1).and_then(|a| u16::from_str_radix(a.rsplit_once(':')?.1, 16).ok());
                port.filter(|_| listens).map(|port| (port, f.get(7) == Some(&uid)))
            }
        };
        // Low ports of the system are its services, and not what somebody develops.
        let Some((port, own)) = found.filter(|(port, own)| *own || *port >= 1024) else { continue };
        match all.iter_mut().find(|l| l.port == port) {
            Some(l) => l.own |= own,
            None => all.push(Listening { port, own }),
        }
    }
    all.sort_by_key(|l| (!l.own, l.port));
    all
}

/// The port of a web address that means the computer it was written on, and the rest after it.
pub fn local_url(url: &str) -> Option<(u16, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if !port.ends_with(']') => (name, port.parse().ok()?),
        _ => (host, if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 }),
    };
    ["localhost", "127.0.0.1", "0.0.0.0", "[::1]", "[::]"].contains(&name).then_some((port, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_read_from_linux_and_macos() {
        let linux = "1000
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1 1 0 100 0 0 10 0
   1: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 2 1 0 100 0 0 10 0
   2: 0100007F:0BB8 0100007F:D2F0 01 00000000:00000000 00:00000000 00000000  1000        0 3 1 0 100 0 0 10 0
   3: 00000000:1538 00000000:0000 0A 00000000:00000000 00:00000000 00000000    70        0 4 1 0 100 0 0 10 0
  sl  local_address                         remote_address                        st tx_queue
   0: 00000000000000000000000001000000:0BB8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000 0 5
   1: 00000000000000000000000000000000:2382 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000 0 6
";
        let l = |port, own| Listening { port, own };
        assert_eq!(ports(linux), [l(3000, true), l(9090, true), l(5432, false)]);
        assert_eq!(ports("p12\nf3\nn*:5173\nn[::1]:3000\nn127.0.0.1:3000\n"), [l(3000, true), l(5173, true)]);
        assert_eq!(ports(""), []);
    }

    #[test]
    fn ports_are_written_alone_or_in_pairs() {
        assert_eq!(parse("3000"), Some((None, 3000)));
        assert_eq!(parse(" 8080:80 "), Some((Some(8080), 80)));
        for bad in ["", "0", "70000", "x", "1:2:3", ":3", "3:"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn addresses_of_the_other_computer_are_recognized() {
        assert_eq!(local_url("http://localhost:5173/a?b#c"), Some((5173, "/a?b#c")));
        assert_eq!(local_url("https://127.0.0.1"), Some((443, "")));
        assert_eq!(local_url("http://[::1]:80?x"), Some((80, "?x")));
        assert_eq!(local_url("http://0.0.0.0:8000/"), Some((8000, "/")));
        for other in
            ["http://localhost.evil.com:1/", "https://example.com", "mailto:me@localhost", "http://[fe80::1]:1/"]
        {
            assert_eq!(local_url(other), None, "{other}");
        }
    }

    #[test]
    fn a_taken_port_is_noticed_on_both_addresses() {
        for ip in [SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), (Ipv6Addr::LOCALHOST, 0).into()] {
            let l = TcpListener::bind(ip).unwrap();
            assert!(!is_free(l.local_addr().unwrap().port()), "{ip}");
        }
    }
}
