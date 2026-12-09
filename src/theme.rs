//! The settings: ~/.config/bongobar/config.toml, read at start and again whenever it is saved.
//! Every key is optional; the defaults are the Caelestia dark look this replaced. A colour left
//! out of a later section follows the [colours] it is derived from.

use std::path::PathBuf;

use serde::Deserialize;

use crate::draw::Rgba;

/// "#rrggbb" or "#rrggbbaa"
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour(pub Rgba);

impl<'de> Deserialize<'de> for Colour {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        parse_colour(&s).map(Colour).ok_or_else(|| serde::de::Error::custom(format!("\"{s}\" is not a colour (#rrggbb or #rrggbbaa)")))
    }
}

pub fn parse_colour(s: &str) -> Option<Rgba> {
    let h = s.trim().strip_prefix('#')?;
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    match h.len() {
        6 => Some(Rgba::hex(v)),
        8 => Some(Rgba((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8)),
        _ => None,
    }
}

fn c(v: u32) -> Colour {
    Colour(Rgba::hex(v))
}

// ---- the file, as written ----

#[derive(Deserialize, Clone)]
#[serde(transparent)]
struct FontName(String);

impl Default for FontName {
    fn default() -> Self {
        FontName("Martian Grotesk".into())
    }
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct File {
    /// A font family (looked up with fc-match) or a path to a .ttf/.otf
    font: FontName,
    bar: BarFile,
    colours: ColoursFile,
    clock: ClockFile,
    workspaces: WsFile,
    battery: BatteryFile,
    critters: CrittersFile,
    notifications: NotifsFile,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct BarFile {
    height: u32,
    /// "top" or "bottom"
    position: String,
    /// Space between the screen edges and the first/last item
    padding: f32,
    /// Size of the small text on the right (battery %, hover details)
    text_size: f32,
}

impl Default for BarFile {
    fn default() -> Self {
        BarFile { height: 34, position: "top".into(), padding: 8.0, text_size: 13.0 }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ColoursFile {
    background: Colour,
    pill: Colour,
    pill_hover: Colour,
    text: Colour,
    text_dim: Colour,
    text_faint: Colour,
    accent: Colour,
    on_accent: Colour,
    urgent: Colour,
}

impl Default for ColoursFile {
    fn default() -> Self {
        ColoursFile {
            background: c(0x0e0e0e),
            pill: c(0x202020),
            pill_hover: c(0x3b3b3b),
            text: c(0xe5e5e5),
            text_dim: c(0xababab),
            text_faint: c(0x767676),
            accent: c(0xc7c7c7),
            on_accent: c(0x404040),
            urgent: c(0xd78890),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ClockFile {
    /// strftime, as in `date +FORMAT`
    format: String,
    date_format: String,
    size: f32,
    /// Show the date beside the time when the pointer is on it
    date_on_hover: bool,
    colour: Option<Colour>,
}

impl Default for ClockFile {
    fn default() -> Self {
        ClockFile { format: "%H:%M".into(), date_format: "%a %-d %b".into(), size: 14.0, date_on_hover: true, colour: None }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WsFile {
    /// Always shown; higher ones appear while in use
    shown: i32,
    slot_width: f32,
    active_width: f32,
    size: f32,
    active: Option<Colour>,
    active_text: Option<Colour>,
    occupied: Option<Colour>,
    empty: Option<Colour>,
}

impl Default for WsFile {
    fn default() -> Self {
        WsFile { shown: 10, slot_width: 24.0, active_width: 36.0, size: 13.0, active: None, active_text: None, occupied: None, empty: None }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct BatteryFile {
    normal: Option<Colour>,
    charging: Option<Colour>,
    /// On mains power and not charging (full, or held at a charge limit)
    plugged: Option<Colour>,
    low: Option<Colour>,
    low_at: u8,
    show_percent: bool,
}

impl Default for BatteryFile {
    fn default() -> Self {
        BatteryFile { normal: None, charging: None, plugged: None, low: None, low_at: 15, show_percent: true }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CrittersFile {
    /// Width of a critter docked in the bar
    bar_size: f32,
    show_wpm: bool,
}

impl Default for CrittersFile {
    fn default() -> Self {
        CrittersFile { bar_size: 38.0, show_wpm: true }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NotifsFile {
    /// Seconds a toast stays when the sender leaves it to us
    timeout: f32,
    max_toasts: usize,
    toast_width: f32,
    centre_width: f32,
}

impl Default for NotifsFile {
    fn default() -> Self {
        NotifsFile { timeout: 5.0, max_toasts: 3, toast_width: 360.0, centre_width: 380.0 }
    }
}

// ---- resolved, as the drawing code reads it ----

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub bg: Rgba,
    pub pill: Rgba,
    pub pill_hi: Rgba,
    pub fg: Rgba,
    pub fg_dim: Rgba,
    pub fg_faint: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub urgent: Rgba,

    pub font: String,
    pub height: u32,
    pub bottom: bool,
    pub padding: f32,
    pub text_size: f32,

    pub clock_format: String,
    pub date_format: String,
    pub clock_size: f32,
    pub date_on_hover: bool,
    pub clock: Rgba,

    pub ws_shown: i32,
    pub ws_slot: f32,
    pub ws_active_w: f32,
    pub ws_size: f32,
    pub ws_active: Rgba,
    pub ws_active_text: Rgba,
    pub ws_occupied: Rgba,
    pub ws_empty: Rgba,

    pub bat_normal: Rgba,
    pub bat_charging: Rgba,
    pub bat_plugged: Rgba,
    pub bat_low: Rgba,
    pub bat_low_at: u8,
    pub bat_percent: bool,

    pub critter_w: f32,
    pub show_wpm: bool,

    pub toast_timeout: std::time::Duration,
    pub toasts_max: usize,
    pub toast_w: f32,
    pub centre_w: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::resolve(File::default())
    }
}

impl Theme {
    fn resolve(f: File) -> Self {
        let k = &f.colours;
        let or = |o: Option<Colour>, d: Colour| o.unwrap_or(d).0;
        Theme {
            bg: k.background.0,
            pill: k.pill.0,
            pill_hi: k.pill_hover.0,
            fg: k.text.0,
            fg_dim: k.text_dim.0,
            fg_faint: k.text_faint.0,
            accent: k.accent.0,
            on_accent: k.on_accent.0,
            urgent: k.urgent.0,

            font: f.font.0.clone(),
            height: f.bar.height.clamp(16, 200),
            bottom: f.bar.position.eq_ignore_ascii_case("bottom"),
            padding: f.bar.padding.max(0.0),
            text_size: f.bar.text_size.clamp(6.0, 64.0),

            clock_format: f.clock.format.clone(),
            date_format: f.clock.date_format.clone(),
            clock_size: f.clock.size.clamp(6.0, 96.0),
            date_on_hover: f.clock.date_on_hover,
            clock: or(f.clock.colour, k.text),

            ws_shown: f.workspaces.shown.clamp(0, 50),
            ws_slot: f.workspaces.slot_width.max(8.0),
            ws_active_w: f.workspaces.active_width.max(8.0),
            ws_size: f.workspaces.size.clamp(6.0, 64.0),
            ws_active: or(f.workspaces.active, k.accent),
            ws_active_text: or(f.workspaces.active_text, k.on_accent),
            ws_occupied: or(f.workspaces.occupied, k.text),
            ws_empty: or(f.workspaces.empty, k.text_faint),

            bat_normal: or(f.battery.normal, k.text),
            bat_charging: or(f.battery.charging, k.text),
            bat_plugged: or(f.battery.plugged, k.text),
            bat_low: or(f.battery.low, k.urgent),
            bat_low_at: f.battery.low_at.min(100),
            bat_percent: f.battery.show_percent,

            critter_w: f.critters.bar_size.clamp(16.0, 200.0),
            show_wpm: f.critters.show_wpm,

            toast_timeout: std::time::Duration::from_secs_f32(f.notifications.timeout.clamp(0.5, 3600.0)),
            toasts_max: f.notifications.max_toasts.clamp(1, 10),
            toast_w: f.notifications.toast_width.clamp(200.0, 1200.0),
            centre_w: f.notifications.centre_width.clamp(200.0, 1200.0),
        }
    }

    /// Parses a config file's text
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str::<File>(text).map(Theme::resolve).map_err(|e| e.to_string())
    }

    /// Reads the config file. A missing file is the defaults; a broken one is an error, and the
    /// caller keeps what it had.
    pub fn load() -> Result<Self, String> {
        match std::fs::read_to_string(config_path()) {
            Ok(s) => Self::parse(&s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Theme::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Whether the clock shows seconds, so it must tick every second
    pub fn clock_has_seconds(&self) -> bool {
        ["%S", "%s", "%T", "%r", "%X", "%c"].iter().any(|s| self.clock_format.contains(s) || self.date_format.contains(s))
    }
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("bongobar")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// The font file: a path as it is, a family through fc-match (run once per change, so
/// fontconfig is never linked in), falling back to Martian Grotesk, then any sans.
pub fn font_path(font: &str) -> Option<String> {
    if font.contains('/') {
        let p = shellexpand_home(font);
        if std::path::Path::new(&p).exists() {
            return Some(p);
        }
    }
    for pattern in [font, "Martian Grotesk", "sans-serif"] {
        if pattern.contains('/') {
            continue;
        }
        let Ok(out) = std::process::Command::new("fc-match").args(["-f", "%{file}", pattern]).output() else { continue };
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !path.is_empty() && std::path::Path::new(&path).exists() {
            return Some(path);
        }
    }
    None
}

fn shellexpand_home(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", std::env::var("HOME").unwrap_or_default()),
        None => p.to_string(),
    }
}

/// The documented default config, written by `bongobar --default-config`
pub const EXAMPLE: &str = include_str!("../config.example.toml");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_parses_to_the_defaults() {
        assert_eq!(Theme::parse(EXAMPLE).unwrap(), Theme::default());
        assert_eq!(Theme::parse("").unwrap(), Theme::default());
    }

    #[test]
    fn derived_colours_follow_their_source() {
        let t = Theme::parse("[colours]\naccent = \"#ff0000\"\n[battery]\ncharging = \"#00ff0080\"").unwrap();
        assert_eq!(t.ws_active, Rgba(255, 0, 0, 255));
        assert_eq!(t.bat_charging, Rgba(0, 255, 0, 128));
        assert_eq!(t.bat_plugged, t.fg);
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(Theme::parse("[bar]\nheigth = 30").unwrap_err().contains("heigth"));
        assert!(Theme::parse("[colours]\ntext = \"red\"").unwrap_err().contains("not a colour"));
    }
}

/// Watches the config folder (and its parent, for the folder appearing) with inotify. The fd
/// becomes readable on any change; `drain` empties it.
pub fn watch() -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    rewatch(&fd);
    Some(fd)
}

/// (Re)adds the watches; the folder may have been created, or replaced by a new symlink.
pub fn rewatch(fd: &std::os::fd::OwnedFd) {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let dir = config_dir();
    let add = |p: &std::path::Path, mask: u32| {
        if let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) {
            unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c.as_ptr(), mask) };
        }
    };
    if let Some(parent) = dir.parent() {
        add(parent, libc::IN_CREATE | libc::IN_MOVED_TO);
    }
    add(&dir, libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM);
}

/// Reads and discards every pending event.
pub fn drain(fd: &std::os::fd::OwnedFd) {
    use std::os::fd::AsRawFd;
    let mut buf = [0u8; 4096];
    while unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
}
