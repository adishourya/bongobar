//! Battery and network from kernel files, read on a slow timer: a few small reads every ten
//! seconds, no D-Bus and no helper processes.

use std::fs;
use std::path::Path;

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    /// On mains power and not charging (full, or held at a charge limit)
    pub plugged: bool,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub enum Net {
    #[default]
    Offline,
    /// Signal 0..=100
    Wifi(u8),
    Wired,
}

fn read(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

pub fn battery() -> Option<Battery> {
    let mut bat = None;
    let mut ac = false;
    for e in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let p = e.path();
        match read(&p.join("type")).as_deref() {
            Some("Battery") if bat.is_none() => {
                let percent = read(&p.join("capacity")).and_then(|s| s.parse().ok()).unwrap_or(0);
                let status = read(&p.join("status")).unwrap_or_default();
                bat = Some((percent, status));
            }
            Some("Mains") => ac |= read(&p.join("online")).as_deref() == Some("1"),
            _ => {}
        }
    }
    let (percent, status) = bat?;
    Some(Battery { percent, charging: status == "Charging", plugged: ac })
}

/// Wifi signal from /proc/net/wireless ("link" quality out of 70), the first wireless interface
/// that is up; else wired if any ethernet interface is up.
pub fn net() -> Net {
    if let Ok(entries) = fs::read_dir("/sys/class/net") {
        let mut wired = false;
        for e in entries.flatten() {
            let p = e.path();
            if read(&p.join("operstate")).as_deref() != Some("up") {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if p.join("wireless").exists() {
                return Net::Wifi(wifi_quality(&name).unwrap_or(0));
            }
            if name != "lo" && read(&p.join("type")).as_deref() == Some("1") {
                wired = true;
            }
        }
        if wired {
            return Net::Wired;
        }
    }
    Net::Offline
}

fn wifi_quality(iface: &str) -> Option<u8> {
    let s = fs::read_to_string("/proc/net/wireless").ok()?;
    parse_quality(&s, iface)
}

fn parse_quality(s: &str, iface: &str) -> Option<u8> {
    for line in s.lines().skip(2) {
        let (name, rest) = line.split_once(':')?;
        if name.trim() == iface {
            let link: f32 = rest.split_whitespace().nth(1)?.trim_end_matches('.').parse().ok()?;
            return Some(((link / 70.0) * 100.0).clamp(0.0, 100.0) as u8);
        }
    }
    None
}

/// The connected network's name, asked of NetworkManager once, for the hover line.
pub fn ssid() -> Option<String> {
    let out = std::process::Command::new("nmcli").args(["-t", "-f", "active,ssid", "dev", "wifi"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("yes:").map(|s| s.replace("\\:", ":")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_from_proc() {
        let s = "Inter-| sta-|   Quality        |   Discarded packets               | Missed | WE\n face | tus | link level noise |  nwid  crypt   frag  retry   misc | beacon | 22\n  wlo1: 0000   67.  -43.  -256        0      0      0      0      0        0\n";
        assert_eq!(parse_quality(s, "wlo1"), Some(95));
        assert_eq!(parse_quality(s, "wlan0"), None);
    }
}
