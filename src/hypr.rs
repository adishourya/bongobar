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
}

impl Workspaces {
    /// The workspace shown on the monitor `name`, else the focused one
    pub fn active_on(&self, name: &str) -> i32 {
        self.per_monitor.iter().find(|(n, _)| n == name).map_or(self.active, |(_, id)| *id)
    }
}

pub fn workspaces() -> Option<Workspaces> {
    let list: Vec<WsJson> = serde_json::from_str(&request("j/workspaces").ok()?).ok()?;
    let active: ActiveJson = serde_json::from_str(&request("j/activeworkspace").ok()?).ok()?;
    let mut occupied: Vec<i32> = list.iter().filter(|w| w.id > 0 && w.windows > 0).map(|w| w.id).collect();
    occupied.sort_unstable();
    let per_monitor = monitors().unwrap_or_default().into_iter().map(|m| (m.name, m.active.id)).collect();
    Some(Workspaces { occupied, active: active.id, per_monitor })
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
    fn event_filter() {
        assert!(affects_workspaces("workspacev2>>3,3"));
        assert!(affects_workspaces("closewindow>>abc"));
        assert!(!affects_workspaces("activewindow>>kitty,title"));
        assert!(!affects_workspaces("submap>>"));
    }
}
