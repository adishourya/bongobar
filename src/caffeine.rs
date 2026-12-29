//! Caffeine (the `caffeine` bar item, `bongobar ipc caffeine …`): keeps the laptop from going to
//! sleep, turned on by hand or by a program that is at work ([caffeine] programs).
//!
//! It is a logind inhibitor lock, which logind drops by itself if bongobar exits or crashes. It
//! covers the lid too: closing it does nothing while the lock is held. By hand it also counts as
//! activity, so hypridle neither locks nor blanks the screen; for a program the screen still does
//! both, and only the machine stays awake.
//!
//! A program counts while it runs, except Claude Code, which counts while it works: it notes
//! "busy" or "idle" for each of its processes in `sessions/<pid>.json` in its config folder. One
//! waiting at its prompt, or for a permission, lets the laptop sleep.
//!
//! All of it is on a thread of its own: a look through /proc every few seconds, and D-Bus.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::channel::Sender;

const EVERY: Duration = Duration::from_secs(5);
/// A program done with its work still counts this long, so a short pause doesn't let it sleep
const LINGER: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    pub name: String,
    pub pid: u32,
}

/// What the bar shows
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// Turned on by hand
    pub manual: bool,
    /// Programs may turn it on
    pub auto: bool,
    /// The programs keeping it awake
    pub holders: Vec<Holder>,
    /// The lock was refused, and why
    pub error: Option<String>,
}

impl Status {
    pub fn wanted(&self) -> bool {
        self.manual || !self.holders.is_empty()
    }

    pub fn on(&self) -> bool {
        self.wanted() && self.error.is_none()
    }

    /// "claude 1427, 1429, cargo 2210": the first `most` processes
    pub fn who(&self, most: usize) -> String {
        let mut out = String::new();
        let mut last = "";
        for h in self.holders.iter().take(most) {
            if !out.is_empty() {
                out += ", ";
            }
            if h.name != last {
                out += &format!("{} ", h.name);
            }
            last = &h.name;
            out += &h.pid.to_string();
        }
        if self.holders.len() > most {
            out += &format!(" and {} more", self.holders.len() - most);
        }
        out
    }

    /// The line beside the item, with the pointer on it
    pub fn detail(&self) -> String {
        match (&self.error, self.manual, self.holders.is_empty()) {
            (Some(e), _, _) if self.wanted() => format!("Can't stay awake: {e}"),
            (_, true, true) => "Staying awake · click to stop".into(),
            (_, true, false) => format!("Staying awake, and for {}", self.who(4)),
            (_, false, false) => format!("Awake for {}", self.who(4)),
            _ => "Caffeine off · click to stay awake".into(),
        }
    }

    /// The answer to `ipc caffeine status`: on or off, then a line for each cause
    pub fn report(&self) -> String {
        let mut out = vec![if self.on() { "on" } else { "off" }.to_string()];
        out.extend(self.manual.then(|| "by hand".to_string()));
        out.extend(self.holders.iter().map(|h| format!("{}\t{}", h.pid, h.name)));
        out.extend((!self.auto).then(|| "automatic is off".to_string()));
        out.extend(self.error.iter().map(|e| format!("refused: {e}")));
        out.join("\n")
    }
}

pub enum Cmd {
    /// On or off by hand; None: the other way
    Manual(Option<bool>),
    Auto(Option<bool>),
    /// The item is in the bar, and the programs that turn it on
    Config(bool, Vec<String>),
}

/// A path's last part, without what Nix wraps a program's name in (.x-wrapped)
fn base(p: &str) -> &str {
    let n = p.rsplit('/').next().unwrap_or(p);
    n.strip_prefix('.').and_then(|n| n.strip_suffix("-wrapped")).unwrap_or(n)
}

/// Which of `programs` a command line is: by the program, or the script an interpreter runs
fn program<'a>(args: &[&str], programs: &'a [String]) -> Option<&'a String> {
    let first = base(args.first()?);
    let script = ["python", "bash", "sh", "zsh", "node", "perl", "ruby"].iter().any(|i| {
        first.strip_prefix(i).is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
    });
    let second = if script { args.iter().skip(1).find(|a| !a.starts_with('-')).map(|a| base(a)) } else { None };
    programs.iter().find(|p| *p == first || Some(p.as_str()) == second)
}

/// Whether what Claude Code notes about a process says it's at work
fn claude_busy(session: &str) -> Option<bool> {
    let v: serde_json::Value = serde_json::from_str(session).ok()?;
    Some(!matches!(v["status"].as_str()?, "idle" | "waiting"))
}

fn claude_works(pid: u32, args: &[&str]) -> bool {
    let env = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    let var = |k: &str| env.split(|b| *b == 0).find_map(|v| std::str::from_utf8(v).ok()?.strip_prefix(k)?.strip_prefix('=').filter(|v| !v.is_empty()));
    let dir = var("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| Some(PathBuf::from(var("HOME")?).join(".claude")));
    let noted = dir.and_then(|d| fs::read_to_string(d.join(format!("sessions/{pid}.json"))).ok()).and_then(|s| claude_busy(&s));
    // one run for a single answer (claude -p) is at work until it exits
    noted.unwrap_or_else(|| args.iter().any(|a| matches!(*a, "-p" | "--print")))
}

/// The processes at work now
fn scan(programs: &[String]) -> Vec<Holder> {
    if programs.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Holder> = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let line = fs::read(e.path().join("cmdline")).ok()?;
            let line = String::from_utf8_lossy(&line);
            let args: Vec<&str> = line.split('\0').filter(|a| !a.is_empty()).collect();
            let name = program(&args, programs)?;
            (name != "claude" || claude_works(pid, &args)).then(|| Holder { name: name.clone(), pid })
        })
        .collect();
    out.sort_by(|a, b| (&a.name, a.pid).cmp(&(&b.name, b.pid)));
    out
}

/// Those at work, and those that were a moment ago and still run
fn linger(seen: &mut HashMap<u32, (String, Instant)>, now: Vec<Holder>, at: Instant, alive: impl Fn(u32) -> bool) -> Vec<Holder> {
    for h in now {
        seen.insert(h.pid, (h.name, at));
    }
    seen.retain(|pid, (_, t)| *t == at || (at.duration_since(*t) < LINGER && alive(*pid)));
    let mut out: Vec<Holder> = seen.iter().map(|(pid, (name, _))| Holder { name: name.clone(), pid: *pid }).collect();
    out.sort_by(|a, b| (&a.name, a.pid).cmp(&(&b.name, b.pid)));
    out
}

/// Takes logind's lock; it lasts until the returned descriptor is closed
fn inhibit(what: &str, why: &str) -> Result<std::os::fd::OwnedFd, String> {
    let err = |e: zbus::Error| match e {
        zbus::Error::MethodError(name, text, _) => text.unwrap_or_else(|| name.to_string()),
        e => e.to_string(),
    };
    let bus = zbus::blocking::Connection::system().map_err(err)?;
    let reply = bus
        .call_method(Some("org.freedesktop.login1"), "/org/freedesktop/login1", Some("org.freedesktop.login1.Manager"), "Inhibit", &(what, "bongobar", why, "block"))
        .map_err(err)?;
    let fd: zbus::zvariant::OwnedFd = reply.body().deserialize().map_err(err)?;
    Ok(fd.into())
}

/// What the lock covers
fn covers(manual: bool) -> &'static str {
    if manual { "sleep:idle:handle-lid-switch" } else { "sleep:handle-lid-switch" }
}

/// Starts the thread; it reports each change through `tx`
pub fn start(tx: Sender<Status>) -> mpsc::Sender<Cmd> {
    let (cmd_tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut shown, mut programs) = (false, Vec::new());
        let mut st = Status { auto: true, ..Default::default() };
        let mut seen = HashMap::new();
        // the lock, and what it was taken for
        let mut lock: Option<(std::os::fd::OwnedFd, String)> = None;
        let mut said = None;
        loop {
            // nothing to look for: only a command wakes it
            let next = if shown && st.auto && !programs.is_empty() { rx.recv_timeout(EVERY) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            match next {
                Ok(Cmd::Manual(on)) => st.manual = on.unwrap_or(!st.manual),
                Ok(Cmd::Auto(on)) => st.auto = on.unwrap_or(!st.auto),
                Ok(Cmd::Config(s, p)) => {
                    (shown, programs) = (s, p);
                    // nothing holds it unseen
                    st.manual &= shown;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if shown && st.auto {
                seen.retain(|_, (n, _)| programs.contains(n));
                st.holders = linger(&mut seen, scan(&programs), Instant::now(), |pid| fs::exists(format!("/proc/{pid}")).unwrap_or(false));
            } else {
                seen.clear();
                st.holders.clear();
            }
            if st.wanted() {
                let who = [st.manual.then(|| "turned on by hand".to_string()), (!st.holders.is_empty()).then(|| st.who(20))];
                let why = format!("Caffeine: {}", who.into_iter().flatten().collect::<Vec<_>>().join(", "));
                let want = format!("{} {why}", covers(st.manual));
                if lock.as_ref().is_none_or(|l| l.1 != want) {
                    // the new one before the old goes, so there's no gap
                    match inhibit(covers(st.manual), &why) {
                        Ok(fd) => (lock, st.error) = (Some((fd, want)), None),
                        Err(e) => (lock, st.error) = (None, Some(e)),
                    }
                }
            } else {
                (lock, st.error) = (None, None);
            }
            if said.as_ref() != Some(&st) {
                said = Some(st.clone());
                if tx.send(st.clone()).is_err() {
                    return;
                }
            }
        }
    });
    cmd_tx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    fn h(name: &str, pid: u32) -> Holder {
        Holder { name: name.into(), pid }
    }

    #[test]
    fn knows_programs_by_name() {
        let p = list(&["claude", "nixos-rebuild", "cargo"]);
        let is = |a: &[&str]| program(a, &p).map(String::as_str);
        assert_eq!(is(&["claude", "--resume"]), Some("claude"));
        assert_eq!(is(&["/nix/store/x/bin/cargo", "build"]), Some("cargo"));
        assert_eq!(is(&["/nix/store/x/bin/python3.13", "-I", "/nix/store/y/bin/.nixos-rebuild-wrapped", "switch"]), Some("nixos-rebuild"));
        assert_eq!(is(&["hx", "claude"]), None, "a file of that name being edited");
        assert_eq!(is(&["shfmt", "cargo"]), None);
        assert_eq!(is(&[]), None);
    }

    #[test]
    fn claude_counts_while_it_works() {
        assert_eq!(claude_busy(r#"{"pid":1,"status":"busy"}"#), Some(true));
        assert_eq!(claude_busy(r#"{"pid":1,"status":"idle"}"#), Some(false));
        assert_eq!(claude_busy(r#"{"pid":1,"status":"waiting"}"#), Some(false));
        assert_eq!(claude_busy(r#"{"pid":1}"#), None);
        assert_eq!(claude_busy(r#"{"pid":1,"sta"#), None, "half written");
    }

    #[test]
    fn a_short_pause_does_not_let_go() {
        let (mut seen, t) = (HashMap::new(), Instant::now());
        assert_eq!(linger(&mut seen, vec![h("claude", 7)], t, |_| true), [h("claude", 7)]);
        let soon = t + Duration::from_secs(10);
        assert_eq!(linger(&mut seen, vec![], soon, |_| true), [h("claude", 7)]);
        assert_eq!(linger(&mut seen.clone(), vec![], soon, |_| false), [], "it exited");
        assert_eq!(linger(&mut seen, vec![], t + LINGER, |_| true), []);
    }

    #[test]
    fn says_who() {
        let mut s = Status { auto: true, holders: vec![h("cargo", 9), h("claude", 1427), h("claude", 1429)], ..Default::default() };
        assert_eq!(s.detail(), "Awake for cargo 9, claude 1427, 1429");
        assert_eq!(s.who(1), "cargo 9 and 2 more");
        assert_eq!(s.report(), "on\n9\tcargo\n1427\tclaude\n1429\tclaude");
        s.error = Some("no".into());
        assert!(!s.on() && s.detail().contains("no"));
        assert_eq!(Status { auto: true, ..Default::default() }.report(), "off");
    }
}
