//! Hyprland over its two sockets: .socket.sock for requests (one per connection), .socket2.sock
//! for the event stream. Events only mark the workspaces stale; the bar asks for the current list
//! once per pass of the loop, however many events came in.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use serde::Deserialize;

/// The running Hyprland's socket folder: the one $HYPRLAND_INSTANCE_SIGNATURE names, unless that
/// is stale (a systemd user manager can keep an old session's value), then the newest live one.
fn dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let hypr = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("hypr");
        if let Some(sig) = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE") {
            let d = hypr.join(sig);
            if UnixStream::connect(d.join(".socket.sock")).is_ok() {
                return Some(d);
            }
        }
        std::fs::read_dir(&hypr)
            .ok()?
            .flatten()
            .filter(|e| UnixStream::connect(e.path().join(".socket.sock")).is_ok())
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .map(|e| e.path())
    })
    .clone()
}

/// Sends one request and returns the whole reply.
pub fn request(cmd: &str) -> std::io::Result<String> {
    let path = dir().ok_or_else(|| std::io::Error::other("not under Hyprland"))?.join(".socket.sock");
    let mut s = UnixStream::connect(path)?;
    s.write_all(cmd.as_bytes())?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

pub fn events() -> std::io::Result<UnixStream> {
    let path = dir().ok_or_else(|| std::io::Error::other("not under Hyprland"))?.join(".socket2.sock");
    let s = UnixStream::connect(path)?;
    s.set_nonblocking(true)?;
    Ok(s)
}

/// Whether an event line (`name>>data`) can change what the workspace strip shows.
pub fn affects_workspaces(line: &str) -> bool {
    let name = line.split(">>").next().unwrap_or("");
    matches!(
        name,
        "workspace"
            | "workspacev2"
            | "createworkspace"
            | "createworkspacev2"
            | "destroyworkspace"
            | "destroyworkspacev2"
            | "moveworkspace"
            | "moveworkspacev2"
            | "renameworkspace"
            | "focusedmon"
            | "focusedmonv2"
            | "activespecial"
            | "activespecialv2"
            | "openwindow"
            | "closewindow"
            | "movewindow"
            | "movewindowv2"
            | "urgent"
            | "monitoradded"
            | "monitoraddedv2"
            | "monitorremoved"
            | "monitorremovedv2"
            | "configreloaded"
    )
}

/// Splits complete lines off the front of `buf`, leaving any partial line behind.
pub fn take_lines(buf: &mut Vec<u8>) -> Vec<String> {
    let mut lines = Vec::new();
    while let Some(i) = buf.iter().position(|&b| b == b'\n') {
        let line: Vec<u8> = buf.drain(..=i).collect();
        lines.push(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned());
    }
    lines
}

#[derive(Deserialize)]
struct WsJson {
    id: i32,
    #[serde(default)]
    windows: u32,
    #[serde(default)]
    monitor: String,
}

/// A workspace rule: which monitor a workspace opens on
#[derive(Deserialize)]
struct RuleJson {
    #[serde(rename = "workspaceString", default)]
    workspace: String,
    #[serde(default)]
    monitor: String,
}

#[derive(Deserialize)]
struct ActiveJson {
    id: i32,
}

#[derive(Deserialize)]
struct MonitorJson {
    name: String,
    #[serde(rename = "activeWorkspace")]
    active: ActiveJson,
    #[serde(default)]
    focused: bool,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Workspaces {
    /// Workspace ids that exist and hold windows
    pub occupied: Vec<i32>,
    /// The focused monitor's workspace
    pub active: i32,
    /// Each monitor's shown workspace, by connector name (HDMI-A-1); empty away from Hyprland
    pub per_monitor: Vec<(String, i32)>,
    /// The monitor each workspace belongs to: where it is, or, while it doesn't exist, where its
    /// workspace rule opens it. Connected monitors only; empty away from Hyprland
    pub homes: Vec<(i32, String)>,
}

impl Workspaces {
    /// The workspace shown on the monitor `name`, else the focused one
    pub fn active_on(&self, name: &str) -> i32 {
        self.per_monitor.iter().find(|(n, _)| n == name).map_or(self.active, |(_, id)| *id)
    }

    /// Whether workspace `id` has no windows, not even ones that float. Never for a named one
    /// (below 0), whose windows aren't kept.
    pub fn is_empty(&self, id: i32) -> bool {
        id > 0 && !self.occupied.contains(&id)
    }

    /// The last workspace to show: the highest in use on any monitor, at least `shown`
    pub fn last(&self, shown: i32) -> i32 {
        let on = self.per_monitor.iter().map(|(_, id)| *id);
        self.occupied.iter().copied().chain([self.active]).chain(on).max().unwrap_or(1).max(shown)
    }

    /// Workspaces 1 to `last` by the monitor they belong to, in the order of their first
    /// workspace. One with no home goes with the one before it. Empty when no homes are known.
    pub fn groups(&self, last: i32) -> Vec<(String, Vec<i32>)> {
        let home = |id: i32| self.homes.iter().find(|(i, _)| *i == id).map(|(_, m)| m);
        let Some(mut at) = (1..=last).find_map(home) else { return Vec::new() };
        let mut groups: Vec<(String, Vec<i32>)> = Vec::new();
        for id in 1..=last {
            at = home(id).unwrap_or(at);
            match groups.iter_mut().find(|(m, _)| m == at) {
                Some((_, ids)) => ids.push(id),
                None => groups.push((at.clone(), vec![id])),
            }
        }
        groups
    }
}

pub fn workspaces() -> Option<Workspaces> {
    let list: Vec<WsJson> = serde_json::from_str(&request("j/workspaces").ok()?).ok()?;
    let active: ActiveJson = serde_json::from_str(&request("j/activeworkspace").ok()?).ok()?;
    let mut occupied: Vec<i32> = list.iter().filter(|w| w.id > 0 && w.windows > 0).map(|w| w.id).collect();
    occupied.sort_unstable();
    let per_monitor: Vec<(String, i32)> = monitors().unwrap_or_default().into_iter().map(|m| (m.name, m.active.id)).collect();
    let rules: Vec<RuleJson> = request("j/workspacerules").ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    // where a workspace is comes before where its rule would open it
    let mut homes: Vec<(i32, String)> = list.into_iter().map(|w| (w.id, w.monitor)).collect();
    for r in rules {
        if let Ok(id) = r.workspace.parse()
            && !homes.iter().any(|(i, _)| *i == id)
        {
            homes.push((id, r.monitor));
        }
    }
    homes.retain(|(id, m)| *id > 0 && per_monitor.iter().any(|(n, _)| n == m));
    homes.sort_unstable();
    Some(Workspaces { occupied, active: active.id, per_monitor, homes })
}

/// The focused window, for its program's name and its menu
#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Window {
    pub address: String,
    pub class: String,
    pub floating: bool,
    /// 0: neither maximised nor fullscreen; from 2, fullscreen
    pub fullscreen: u8,
    workspace: WindowWs,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct WindowWs {
    id: i32,
}

impl Window {
    pub fn workspace(&self) -> i32 {
        self.workspace.id
    }
}

/// The focused window; its class is empty with none focused
pub fn active_window() -> Window {
    request("j/activewindow").ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Runs a Lua dispatcher, e.g. `window.close()`. Err is what Hyprland says is wrong with it.
pub fn dispatch(call: &str) -> Result<(), String> {
    match request(&format!("dispatch hl.dsp.{call}")) {
        Ok(r) if r.trim() == "ok" => Ok(()),
        Ok(r) => Err(r.trim().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// `s` as a Lua string
pub fn lua_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out + "\""
}

/// The class in an `activewindow>>class,title` event
pub fn activated_class(line: &str) -> Option<&str> {
    line.strip_prefix("activewindow>>")?.split(',').next()
}

fn monitors() -> Option<Vec<MonitorJson>> {
    serde_json::from_str(&request("j/monitors").ok()?).ok()
}

/// The focused monitor's connector name
pub fn focused_monitor() -> Option<String> {
    monitors()?.into_iter().find(|m| m.focused).map(|m| m.name)
}

/// Switches workspace. Hyprland 0.57 takes Lua dispatchers here, as binds.lua uses them.
pub fn focus_workspace(target: &str) {
    let _ = request(&format!("dispatch hl.dsp.focus({{ workspace = {target} }})"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_and_keep_partial() {
        let mut buf = b"workspacev2>>3,3\nopenwindow>>a,1,kitty,t\nclosewin".to_vec();
        let lines = take_lines(&mut buf);
        assert_eq!(lines, vec!["workspacev2>>3,3", "openwindow>>a,1,kitty,t"]);
        assert_eq!(buf, b"closewin");
    }

    #[test]
    fn workspaces_group_by_monitor() {
        let home = |ids: std::ops::RangeInclusive<i32>, m: &str| ids.map(|i| (i, m.to_string())).collect::<Vec<_>>();
        let mut ws = Workspaces { homes: [home(1..=5, "eDP-1"), home(6..=10, "HDMI-A-1")].concat(), ..Default::default() };
        let g = ws.groups(11);
        assert_eq!(g[0], ("eDP-1".to_string(), vec![1, 2, 3, 4, 5]));
        assert_eq!(g[1], ("HDMI-A-1".to_string(), vec![6, 7, 8, 9, 10, 11]), "11 has no home: with 10");
        ws.homes = home(3..=3, "DP-2");
        assert_eq!(ws.groups(4), vec![("DP-2".to_string(), vec![1, 2, 3, 4])]);
        assert!(Workspaces::default().groups(10).is_empty());
    }

    #[test]
    fn lua_strings_are_quoted() {
        assert_eq!(lua_str(r#"sh -c "a\b""#), r#""sh -c \"a\\b\"""#);
        assert_eq!(lua_str("a\nb\u{7}"), "\"a\\nb\"");
    }

    #[test]
    fn focused_class_from_event() {
        assert_eq!(activated_class("activewindow>>brave-browser,a, b"), Some("brave-browser"));
        assert_eq!(activated_class("activewindow>>,"), Some(""));
        assert_eq!(activated_class("activewindowv2>>55"), None);
    }

    #[test]
    fn event_filter() {
        assert!(affects_workspaces("workspacev2>>3,3"));
        assert!(affects_workspaces("closewindow>>abc"));
        assert!(!affects_workspaces("activewindow>>kitty,title"));
        assert!(!affects_workspaces("submap>>"));
    }
}
