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

/// "#rrggbb", "#rrggbbaa", or "none" (fully transparent)
pub fn parse_colour(s: &str) -> Option<Rgba> {
    if s.trim().eq_ignore_ascii_case("none") {
        return Some(Rgba(0, 0, 0, 0));
    }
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
    layout: LayoutFile,
    colours: ColoursFile,
    light: LightFile,
    clock: ClockFile,
    window: WindowFile,
    workspaces: WsFile,
    battery: BatteryFile,
    caffeine: CaffeineFile,
    click: ClickFile,
    critters: CrittersFile,
    sounds: SoundsFile,
    notifications: NotifsFile,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct BarFile {
    /// "dark", "light", or "auto": light over a light wallpaper
    mode: String,
    /// Its thickness
    height: u32,
    /// "top" or "bottom"
    position: String,
    /// Space between the screen edges and the first/last item
    padding: f32,
    /// Size of the small text on the right (battery %, hover details)
    text_size: f32,
    /// A band in the bar's colour along the other screen edges, rounded on the inside
    frame: bool,
    frame_width: u32,
    frame_radius: f32,
    /// Let the background show through the bar and the frame while no window is open
    glass: bool,
    glass_opacity: f32,
}

impl Default for BarFile {
    fn default() -> Self {
        BarFile {
            height: 34,
            position: "top".into(),
            padding: 8.0,
            text_size: 13.0,
            frame: false,
            frame_width: 8,
            frame_radius: 20.0,
            mode: "auto".into(),
            glass: false,
            glass_opacity: 0.65,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LayoutFile {
    left: Vec<String>,
    centre: Vec<String>,
    right: Vec<String>,
    /// Space between neighbouring items
    gap: f32,
}

impl Default for LayoutFile {
    fn default() -> Self {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
        LayoutFile { left: v(&["workspaces"]), centre: v(&["clock"]), right: v(&["critters", "wifi", "battery", "notifications"]), gap: 0.0 }
    }
}

/// A screen edge: the bar runs along the top or bottom, the frame along the rest
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "top" => Edge::Top,
            "bottom" => Edge::Bottom,
            _ => return Err(format!("bar.position must be \"top\" or \"bottom\", not \"{s}\"")),
        })
    }
}

/// An item of the bar, for [layout]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Module {
    Workspaces,
    Clock,
    Critters,
    Wifi,
    Battery,
    Notifications,
    /// The laptop keyboard switch (laptopkb.rs)
    LaptopKeyboard,
    /// Keeps the laptop awake (caffeine.rs)
    Caffeine,
    /// Opens the settings
    Settings,
    /// The focused window's program name
    Window,
}

impl Module {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "workspaces" | "workspace" => Module::Workspaces,
            "clock" | "time" => Module::Clock,
            "critters" | "cat" | "bongo" => Module::Critters,
            "wifi" | "network" => Module::Wifi,
            "battery" => Module::Battery,
            "notifications" | "bell" => Module::Notifications,
            "laptop_keyboard" | "laptop-keyboard" => Module::LaptopKeyboard,
            "caffeine" => Module::Caffeine,
            "settings" => Module::Settings,
            "window" => Module::Window,
            _ => return Err(format!("unknown bar item \"{s}\" (workspaces, window, clock, critters, wifi, battery, notifications, laptop_keyboard, caffeine, settings)")),
        })
    }
}

/// A workspace slot's label, drawn over its shape
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Number,
    Pacman,
    Ghost,
    /// The NixOS snowflake in its own colours
    Nixos,
    /// The snowflake in the slot's colour
    NixosMono,
    None,
    /// Any text: a symbol, an emoji the font has, a Nerd Font glyph (with label_font)
    Text(String),
    /// An .svg or .png
    Image(String),
}

impl Icon {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "number" => Icon::Number,
            "dot" | "ring" | "pellet" | "dash" | "long-dash" => {
                return Err(format!(
                    "workspace label \"{s}\" is a shape now: set length, thickness, radius and outline instead"
                ))
            }
            "pacman" => Icon::Pacman,
            "ghost" | "monster" => Icon::Ghost,
            "nixos" => Icon::Nixos,
            "nixos-mono" => Icon::NixosMono,
            "none" | "" => Icon::None,
            p if p.contains('/') || p.ends_with(".svg") || p.ends_with(".png") => {
                let path = shellexpand_home(p);
                if !std::path::Path::new(&path).is_file() {
                    return Err(format!("workspace label file {p} not found"));
                }
                Icon::Image(path)
            }
            t => Icon::Text(t.to_string()),
        })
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

/// The colours of light mode
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LightFile {
    background: Colour,
    pill: Colour,
    pill_hover: Colour,
    text: Colour,
    text_dim: Colour,
    text_faint: Colour,
    /// colours.accent, darkened until it stands out
    accent: Option<Colour>,
    /// Black or white, whichever reads better
    on_accent: Option<Colour>,
    urgent: Colour,
}

impl Default for LightFile {
    fn default() -> Self {
        LightFile {
            background: c(0xf1f1f1),
            pill: c(0xe0e0e0),
            pill_hover: c(0xcfcfcf),
            text: c(0x1b1b1b),
            text_dim: c(0x4a4a4a),
            text_faint: c(0x808080),
            accent: None,
            on_accent: None,
            urgent: c(0xb93a4b),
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

/// The focused window's program name
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WindowFile {
    /// The room kept for it, whatever the name, so its neighbours stay put
    width: f32,
    size: Option<f32>,
    colour: Option<Colour>,
}

impl Default for WindowFile {
    fn default() -> Self {
        WindowFile { width: 200.0, size: None, colour: None }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WsFile {
    /// Always shown; higher ones appear while in use
    shown: i32,
    /// Space between neighbouring slots
    spacing: f32,
    /// Milliseconds a slot takes to change its look; 0: at once
    animate: u64,
    /// The pill behind the hovered slot ("none": no pill); default: colours.pill
    hover: Option<Colour>,
    /// A font for text labels the main font lacks (a Nerd Font, say)
    label_font: Option<String>,
    /// A pill per display around its own workspaces, all the same length, labelled with its name
    split: bool,
    /// With the frame on, along its left band instead of in the bar
    on_frame: bool,
    split_colour: Option<Colour>,
    split_label_size: f32,
    active: StateFile,
    occupied: StateFile,
    empty: StateFile,
}

impl Default for WsFile {
    fn default() -> Self {
        WsFile {
            shown: 10,
            spacing: 14.0,
            animate: 160,
            hover: None,
            label_font: None,
            split: true,
            on_frame: true,
            split_colour: None,
            split_label_size: 11.0,
            active: StateFile::default(),
            occupied: StateFile::default(),
            empty: StateFile::default(),
        }
    }
}

/// One state's look ([workspaces.active], .occupied, .empty); what's left out takes that state's
/// default
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct StateFile {
    /// Along the bar
    length: Option<f32>,
    /// Across it
    thickness: Option<f32>,
    /// Corner radius, clamped to half the smaller side
    radius: Option<f32>,
    /// 0: filled; else a ring this thick
    outline: Option<f32>,
    /// "none": no shape, only the label
    colour: Option<Colour>,
    /// "", "number", any text, "pacman", "ghost", "nixos", "nixos-mono", or an .svg/.png
    label: Option<String>,
    /// Text size, or the height of a picture or Pac-Man
    label_size: Option<f32>,
    label_colour: Option<Colour>,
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
    /// Width of a tabby docked in the bar
    bar_size: f32,
    show_wpm: bool,
    /// From this typing speed the paws slam and bang instead of tapping
    slam_wpm: u32,
    /// Seconds without a key press before it falls asleep
    nap_after: f32,
    /// Moves smoothly between its frames, morphing, instead of stepping
    smooth: bool,
    /// Frames a second while moving smoothly; 0 is the display's own rate
    max_fps: u32,
    /// Frames a second while asleep (breathing is slow); 0 is the same as max_fps
    sleep_fps: u32,
}

impl Default for CrittersFile {
    fn default() -> Self {
        CrittersFile { bar_size: 38.0, show_wpm: true, slam_wpm: 25, nap_after: 20.0, smooth: true, max_fps: 0, sleep_fps: 30 }
    }
}

/// The commands clicking an item runs (sh); empty: none
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ClickFile {
    wifi: String,
    settings: String,
}

impl Default for ClickFile {
    fn default() -> Self {
        ClickFile { wifi: "dials network".into(), settings: "dials toggle".into() }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CaffeineFile {
    /// Programs that turn it on while they run; Claude Code while it works
    programs: Vec<String>,
}

impl Default for CaffeineFile {
    fn default() -> Self {
        CaffeineFile { programs: ["claude", "cargo", "nixos-rebuild", "nix-build", "rsync"].map(String::from).to_vec() }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SoundsFile {
    /// A pack's folder name under ~/.local/share/bongobar/sounds; empty is the first there
    pack: String,
    /// 0 to 100
    volume: u32,
    /// Key-up sounds, where the pack has them
    release: bool,
    /// Milliseconds of sound queued ahead: lower is a quicker sound, too low crackles
    latency: u32,
    /// Packs to fetch when missing: "all", bundled names, https:// zips
    download: Downloads,
}

impl Default for SoundsFile {
    fn default() -> Self {
        SoundsFile { pack: String::new(), volume: 60, release: true, latency: 20, download: Downloads::List(Vec::new()) }
    }
}

/// `download = "all"` or `download = ["eg-oreo", "https://..."]`
#[derive(Deserialize)]
#[serde(untagged)]
enum Downloads {
    One(String),
    List(Vec<String>),
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NotifsFile {
    /// "right" or "left": where toasts and the panel appear
    position: String,
    /// Seconds a toast stays when the sender leaves it to us
    timeout: f32,
    max_toasts: usize,
    toast_width: f32,
    centre_width: f32,
    /// How far the popups sweep out where they meet the bar and the edge
    flare: f32,
}

impl Default for NotifsFile {
    fn default() -> Self {
        NotifsFile { position: "right".into(), timeout: 5.0, max_toasts: 3, toast_width: 360.0, centre_width: 380.0, flare: 48.0 }
    }
}

// ---- resolved, as the drawing code reads it ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Dark,
    Light,
    /// By the wallpaper (wallpaper.rs)
    Auto,
}

/// What the other colours are measured against, in light mode
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    bg: Rgba,
    pill: Rgba,
    pill_hi: Rgba,
    fg: Rgba,
    fg_dim: Rgba,
    fg_faint: Rgba,
    accent: Option<Rgba>,
    on_accent: Option<Rgba>,
    urgent: Rgba,
}

/// WCAG's contrast between two colours, 1 to 21
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let lum = |c: Rgba| {
        let f = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
    };
    let (a, b) = (lum(a) + 0.05, lum(b) + 0.05);
    a.max(b) / a.min(b)
}

/// The colour, darkened until it stands out from a light `bg`
fn darken(mut c: Rgba, bg: Rgba) -> Rgba {
    while contrast(c, bg) < 3.2 && c.0.max(c.1).max(c.2) > 8 {
        let f = |v: u8| (v as f32 * 0.95) as u8;
        c = Rgba(f(c.0), f(c.1), f(c.2), c.3);
    }
    c
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub mode: Mode,
    light: Light,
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
    pub edge: Edge,
    pub frame: bool,
    pub frame_width: u32,
    pub frame_radius: f32,
    /// How see-through the bar and the frame are on a workspace with no windows; 0: not at all
    pub glass: f32,
    pub padding: f32,
    pub text_size: f32,
    pub left: Vec<Module>,
    pub centre: Vec<Module>,
    pub right: Vec<Module>,
    pub gap: f32,

    pub clock_format: String,
    pub date_format: String,
    pub clock_size: f32,
    pub date_on_hover: bool,
    pub clock: Rgba,

    pub window_w: f32,
    pub window_size: f32,
    pub window: Rgba,

    pub ws: WsTheme,
    /// A font for text labels (workspaces.label_font)
    pub icon_font: Option<String>,

    pub bat_normal: Rgba,
    pub bat_charging: Rgba,
    pub bat_plugged: Rgba,
    pub bat_low: Rgba,
    pub bat_low_at: u8,
    pub bat_percent: bool,

    pub critter_w: f32,
    pub show_wpm: bool,
    pub slam_wpm: u32,
    pub nap_after: f64,
    pub smooth: bool,
    pub max_fps: u32,
    pub sleep_fps: u32,
    /// What clicking the Wi-Fi and the settings icon runs
    pub click_wifi: String,
    pub click_settings: String,
    /// The programs that turn caffeine on
    pub caffeine: Vec<String>,
    pub sound_pack: String,
    pub sound_volume: u32,
    pub sound_release: bool,
    pub sound_latency: u32,
    pub sound_download: Vec<String>,

    pub notifs_left: bool,
    pub toast_timeout: std::time::Duration,
    pub toasts_max: usize,
    pub toast_w: f32,
    pub centre_w: f32,
    pub flare: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::resolve(File::default()).expect("the defaults are valid")
    }
}

/// The workspace strip, resolved
#[derive(Clone, Debug, PartialEq)]
pub struct WsTheme {
    /// Active, occupied, empty (wsanim::ACTIVE, OCCUPIED, EMPTY)
    pub states: [crate::wsanim::Look; 3],
    /// Ghost labels left without a colour take the four ghost colours in turn
    pub ghosts: [bool; 3],
    pub shown: i32,
    pub spacing: f32,
    /// Seconds
    pub animate: f64,
    pub hover: Option<Rgba>,
    /// The pill around each display's workspaces; None: one plain strip
    pub split: Option<Rgba>,
    pub split_label: f32,
    pub on_frame: bool,
}

impl WsTheme {
    /// What workspace `id` looks like in `state`
    pub fn target(&self, state: usize, id: i32) -> crate::wsanim::Look {
        let mut l = self.states[state].clone();
        if self.ghosts[state] {
            l.label_colour = ghost_colour(id);
        }
        l
    }
}

/// The four ghosts' colours, one per workspace in turn
pub fn ghost_colour(id: i32) -> Rgba {
    [Rgba::hex(0xff4d4d), Rgba::hex(0xffb8de), Rgba::hex(0x4dd8ff), Rgba::hex(0xffb852)][(id.max(1) as usize - 1) % 4]
}

/// One state's look from its table, over that state's defaults
fn state_look(
    f: &StateFile,
    (length, thickness, colour, label_colour): (f32, f32, Rgba, Rgba),
) -> Result<(crate::wsanim::Look, bool), String> {
    let label = Icon::parse(f.label.as_deref().unwrap_or(""))?;
    let ghosts = label == Icon::Ghost && f.label_colour.is_none();
    let (length, thickness) = (f.length.unwrap_or(length).clamp(0.0, 400.0), f.thickness.unwrap_or(thickness).clamp(0.0, 400.0));
    let look = crate::wsanim::Look {
        length,
        thickness,
        // no rounder than a half circle at the ends
        radius: f.radius.unwrap_or(99.0).clamp(0.0, length.min(thickness) / 2.0),
        outline: f.outline.unwrap_or(0.0).clamp(0.0, 50.0),
        colour: f.colour.map_or(colour, |c| c.0),
        label,
        label_size: f.label_size.unwrap_or(13.0).clamp(4.0, 128.0),
        label_colour: f.label_colour.map_or(label_colour, |c| c.0),
    };
    Ok((look, ghosts))
}

impl Theme {
    /// Whether the layout puts this item in the bar
    pub fn has(&self, md: Module) -> bool {
        [&self.left, &self.centre, &self.right].iter().any(|v| v.contains(&md))
    }

    fn resolve(f: File) -> Result<Self, String> {
        let k = &f.colours;
        let or = |o: Option<Colour>, d: Colour| o.unwrap_or(d).0;
        let modules = |v: &[String]| v.iter().map(|s| Module::parse(s)).collect::<Result<Vec<_>, _>>();
        let ws = &f.workspaces;
        // the defaults: a long accent dash, short dashes for busy ones, dots for empty ones
        let (a, o, e) = (
            state_look(&ws.active, (20.0, 4.0, k.accent.0, k.on_accent.0))?,
            state_look(&ws.occupied, (11.0, 4.0, k.text.0, k.background.0))?,
            state_look(&ws.empty, (4.0, 4.0, k.text_faint.0, k.text_dim.0))?,
        );
        let ws_theme = WsTheme {
            states: [a.0, o.0, e.0],
            ghosts: [a.1, o.1, e.1],
            shown: ws.shown.clamp(0, 50),
            spacing: ws.spacing.clamp(0.0, 100.0),
            animate: ws.animate.min(2000) as f64 / 1000.0,
            hover: Some(ws.hover.unwrap_or(if ws.split { k.pill_hover } else { k.pill }).0).filter(|c| c.3 > 0),
            split: ws.split.then(|| ws.split_colour.unwrap_or(k.pill).0),
            split_label: ws.split_label_size.clamp(6.0, 64.0),
            on_frame: ws.on_frame,
        };
        let position = |s: &str, a: &str, b: &str, what: &str| -> Result<bool, String> {
            match s.to_ascii_lowercase() {
                x if x == a => Ok(false),
                x if x == b => Ok(true),
                _ => Err(format!("{what} must be \"{a}\" or \"{b}\", not \"{s}\"")),
            }
        };
        let l = &f.light;
        Ok(Theme {
            mode: match f.bar.mode.to_ascii_lowercase().as_str() {
                "dark" => Mode::Dark,
                "light" => Mode::Light,
                "auto" => Mode::Auto,
                m => return Err(format!("bar.mode must be \"dark\", \"light\" or \"auto\", not \"{m}\"")),
            },
            light: Light {
                bg: l.background.0,
                pill: l.pill.0,
                pill_hi: l.pill_hover.0,
                fg: l.text.0,
                fg_dim: l.text_dim.0,
                fg_faint: l.text_faint.0,
                accent: l.accent.map(|c| c.0),
                on_accent: l.on_accent.map(|c| c.0),
                urgent: l.urgent.0,
            },
            frame: f.bar.frame,
            frame_width: f.bar.frame_width.clamp(1, 200),
            frame_radius: f.bar.frame_radius.clamp(0.0, 200.0),
            glass: if f.bar.glass { 1.0 - f.bar.glass_opacity.clamp(0.0, 1.0) } else { 0.0 },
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
            edge: Edge::parse(&f.bar.position)?,
            padding: f.bar.padding.max(0.0),
            text_size: f.bar.text_size.clamp(6.0, 64.0),
            left: modules(&f.layout.left)?,
            centre: modules(&f.layout.centre)?,
            right: modules(&f.layout.right)?,
            gap: f.layout.gap.max(0.0),

            clock_format: f.clock.format.clone(),
            date_format: f.clock.date_format.clone(),
            clock_size: f.clock.size.clamp(6.0, 96.0),
            date_on_hover: f.clock.date_on_hover,
            clock: or(f.clock.colour, k.text),

            window_w: f.window.width.clamp(20.0, 1000.0),
            window_size: f.window.size.unwrap_or(f.clock.size).clamp(6.0, 96.0),
            window: or(f.window.colour, f.clock.colour.unwrap_or(k.text)),

            ws: ws_theme,
            icon_font: ws.label_font.clone(),

            bat_normal: or(f.battery.normal, k.text),
            bat_charging: or(f.battery.charging, k.text),
            bat_plugged: or(f.battery.plugged, k.text),
            bat_low: or(f.battery.low, k.urgent),
            bat_low_at: f.battery.low_at.min(100),
            bat_percent: f.battery.show_percent,

            critter_w: f.critters.bar_size.clamp(16.0, 200.0),
            show_wpm: f.critters.show_wpm,
            slam_wpm: f.critters.slam_wpm.min(1000),
            nap_after: f.critters.nap_after.clamp(1.0, 86400.0) as f64,
            smooth: f.critters.smooth,
            max_fps: f.critters.max_fps.min(1000),
            sleep_fps: f.critters.sleep_fps.min(1000),
            click_wifi: f.click.wifi.clone(),
            click_settings: f.click.settings.clone(),
            caffeine: f.caffeine.programs.clone(),
            sound_pack: f.sounds.pack.clone(),
            sound_volume: f.sounds.volume.min(100),
            sound_release: f.sounds.release,
            sound_latency: f.sounds.latency.clamp(1, 200),
            sound_download: match &f.sounds.download {
                Downloads::One(s) if s.is_empty() => Vec::new(),
                Downloads::One(s) => vec![s.clone()],
                Downloads::List(l) => l.clone(),
            },

            notifs_left: position(&f.notifications.position, "right", "left", "notifications.position")?,
            toast_timeout: std::time::Duration::from_secs_f32(f.notifications.timeout.clamp(0.5, 3600.0)),
            toasts_max: f.notifications.max_toasts.clamp(1, 10),
            toast_w: f.notifications.toast_width.clamp(200.0, 1200.0),
            centre_w: f.notifications.centre_width.clamp(200.0, 1200.0),
            flare: f.notifications.flare.clamp(0.0, 120.0).round(),
        })
    }

    /// The same in light mode: [light]'s colours for [colours]' own, and any other the config gives
    /// an item, darkened where it would be lost on the light background
    pub fn lit(&self) -> Theme {
        let l = &self.light;
        let accent = l.accent.unwrap_or_else(|| darken(self.accent, l.bg));
        let best = |on: Rgba| if contrast(on, Rgba::hex(0xffffff)) >= contrast(on, Rgba::hex(0x000000)) { Rgba::hex(0xffffff) } else { Rgba::hex(0x111111) };
        let on_accent = l.on_accent.unwrap_or_else(|| best(accent));
        let ink = |c: Rgba| match c {
            c if c.3 == 0 => c,
            c if c == self.fg => l.fg,
            c if c == self.accent => accent,
            c if c == self.urgent => l.urgent,
            c if c == self.fg_dim => l.fg_dim,
            c if c == self.fg_faint => l.fg_faint,
            c if c == self.bg => l.bg,
            c if c == self.on_accent => on_accent,
            c => darken(c, l.bg),
        };
        let mut t = self.clone();
        for look in &mut t.ws.states {
            // a label on the accent is read against that, not the bar
            let on = look.colour == self.accent && look.label_colour == self.on_accent;
            (look.colour, look.label_colour) = (ink(look.colour), if on { on_accent } else { ink(look.label_colour) });
        }
        t.ws.hover = self.ws.hover.map(|c| if c == self.pill { l.pill } else { l.pill_hi });
        t.ws.split = self.ws.split.map(|_| l.pill);
        (t.clock, t.window) = (ink(self.clock), ink(self.window));
        (t.bat_normal, t.bat_charging, t.bat_plugged, t.bat_low) = (ink(self.bat_normal), ink(self.bat_charging), ink(self.bat_plugged), ink(self.bat_low));
        (t.bg, t.pill, t.pill_hi) = (l.bg, l.pill, l.pill_hi);
        (t.fg, t.fg_dim, t.fg_faint) = (l.fg, l.fg_dim, l.fg_faint);
        (t.accent, t.on_accent, t.urgent) = (accent, on_accent, l.urgent);
        t
    }

    /// Parses a config file's text
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str::<File>(text).map_err(|e| e.to_string()).and_then(Theme::resolve)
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
        let f = [&self.clock_format, &self.date_format];
        ["%S", "%s", "%T", "%r", "%X", "%c"].iter().any(|s| f.iter().any(|f| f.contains(s)))
    }

    pub fn bottom(&self) -> bool {
        self.edge == Edge::Bottom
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
        assert_eq!(t.ws.states[crate::wsanim::ACTIVE].colour, Rgba(255, 0, 0, 255));
        assert_eq!(t.bat_charging, Rgba(0, 255, 0, 128));
        assert_eq!(t.bat_plugged, t.fg);
    }

    #[test]
    fn workspace_states_and_layout() {
        use crate::wsanim::{ACTIVE, EMPTY, OCCUPIED};
        let t = Theme::parse(
            "[workspaces]\nspacing = 6\nanimate = 0\nhover = \"none\"\n\
             [workspaces.active]\nlength = 28\nthickness = 24\nradius = 12\nlabel = \"number\"\n\
             [workspaces.occupied]\ncolour = \"none\"\nlabel = \"ghost\"\n\
             [workspaces.empty]\noutline = 1.5\nlabel = \"·\"\n\
             [layout]\nleft = [\"clock\"]\nright = [\"workspaces\", \"bell\"]",
        )
        .unwrap();
        let ws = &t.ws;
        assert_eq!((ws.spacing, ws.animate, ws.hover), (6.0, 0.0, None));
        let a = &ws.states[ACTIVE];
        assert_eq!((a.length, a.thickness, a.radius, a.label.clone()), (28.0, 24.0, 12.0, Icon::Number));
        assert_eq!(ws.states[EMPTY].radius, 2.0, "99 on a 4-thick dot is 2");
        assert_eq!(a.colour, t.accent, "unset: the default colour");
        assert_eq!(ws.states[OCCUPIED].colour.3, 0, "none: no shape");
        assert!(ws.ghosts[OCCUPIED] && !ws.ghosts[ACTIVE]);
        assert_eq!(ws.target(OCCUPIED, 3).label_colour, ghost_colour(3));
        let e = &ws.states[EMPTY];
        assert_eq!((e.length, e.outline, e.label.clone()), (4.0, 1.5, Icon::Text("·".into())));
        assert_eq!(t.left, vec![Module::Clock]);
        assert_eq!(t.right, vec![Module::Workspaces, Module::Notifications]);
    }

    #[test]
    fn light_mode_reads_on_its_background() {
        // colours as a dark bar has them: each must stand out once lit
        let t = Theme::parse("[bar]\nmode = \"light\"\n[colours]\naccent = \"#88c0d0\"\n[battery]\nnormal = \"#e5e5e5\"\ncharging = \"#a3be8c\"\nlow = \"#bf616a\"\n[clock]\ncolour = \"#ebcb8b\"").unwrap();
        assert_eq!(t.mode, Mode::Light);
        let l = t.lit();
        assert_eq!((l.bg, l.fg, l.bat_normal), (Rgba::hex(0xf1f1f1), Rgba::hex(0x1b1b1b), Rgba::hex(0x1b1b1b)));
        for c in [l.fg, l.fg_dim, l.fg_faint, l.accent, l.urgent, l.clock, l.bat_charging, l.bat_low, l.ws.states[0].colour, l.ws.states[1].colour, l.ws.states[2].colour] {
            assert!(contrast(c, l.bg) >= 3.0, "{c:?}");
        }
        assert!(contrast(l.on_accent, l.accent) >= 3.0);
        assert_eq!((l.height, l.left.clone(), l.flare), (t.height, t.left.clone(), t.flare), "only colours change");
        assert!(Theme::parse("[bar]\nmode = \"dim\"").is_err());
        let own = Theme::parse("[light]\naccent = \"#ff0000\"").unwrap().lit();
        assert_eq!(own.accent, Rgba::hex(0xff0000));
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(Theme::parse("[layout]\nleft = [\"clok\"]").unwrap_err().contains("clok"));
        assert!(Theme::parse("[workspaces]\nstyle = \"dots\"").unwrap_err().contains("style"), "old keys are gone");
        assert!(Theme::parse("[workspaces.active]\nlabel = \"~/nope.svg\"").unwrap_err().contains("not found"));
        assert!(Theme::parse("[workspaces.empty]\nlabel = \"dot\"").unwrap_err().contains("shape now"));
        assert!(Theme::parse("[workspaces.active]\nlenght = 3").unwrap_err().contains("lenght"));
        assert!(Theme::parse("[bar]\nposition = \"side\"").unwrap_err().contains("bar.position"));
        assert!(Theme::parse("[bar]\nposition = \"left\"").unwrap_err().contains("bar.position"));
        assert!(Theme::parse("[bar]\nposition = \"Bottom\"").unwrap().bottom());
        assert!(Theme::parse("[bar]\nheigth = 30").unwrap_err().contains("heigth"));
        assert!(Theme::parse("[colours]\ntext = \"red\"").unwrap_err().contains("not a colour"));
    }

    #[test]
    fn a_mistake_starts_with_the_last_config_that_worked() {
        let d = std::env::temp_dir().join(format!("bongobar-start-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (c, k) = (d.join("config.toml"), d.join("state/last.toml"));
        assert_eq!(start(&c, &k), (Theme::default(), None), "no config: the defaults");
        std::fs::write(&c, "[bar]\nheigth = 42\n").unwrap();
        let (t, e) = start(&c, &k);
        assert!(t == Theme::default() && e.unwrap().contains("heigth"), "none has worked yet");
        std::fs::write(&c, "[bar]\nheight = 42\n").unwrap();
        let good = start(&c, &k);
        assert_eq!((good.0.height, &good.1), (42, &None));
        std::fs::write(&c, "[bar]\nheigth = 50\n").unwrap();
        let (t, e) = start(&c, &k);
        assert!(t == good.0 && e.is_some(), "the last that worked, and the mistake told");
        assert_eq!(saved(&k).as_deref(), Some("[bar]\nheight = 42\n"), "a broken one isn't kept");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_config_halfway_through_a_save_is_no_config() {
        let p = std::env::temp_dir().join(format!("bongobar-saved-{}.toml", std::process::id()));
        assert_eq!(saved(&p), None, "moved away");
        std::fs::write(&p, "\n").unwrap();
        assert_eq!(saved(&p), None, "emptied");
        std::fs::write(&p, "[bar]\nheight = 42\n").unwrap();
        assert_eq!(saved(&p).as_deref(), Some("[bar]\nheight = 42\n"));
        std::fs::remove_file(&p).unwrap();
    }
}

/// The config's text, unless the file is missing or blank. Editors that move the old file away or
/// empty it before writing leave it so for a moment: not a wish for the defaults.
pub fn saved(path: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(path).ok().filter(|s| !s.trim().is_empty())
}

/// Where the last config that worked is kept, for starting with while the real one has a mistake
pub fn kept_path() -> PathBuf {
    crate::critters::state_dir().join("bongobar/config.last-good.toml")
}

/// Keeps a config that worked
pub fn keep(kept: &std::path::Path, text: &str) {
    if std::fs::read_to_string(kept).is_ok_and(|t| t == text) {
        return;
    }
    if let Some(d) = kept.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // whole or not at all
    let part = kept.with_extension("part");
    if std::fs::write(&part, text).is_ok() {
        let _ = std::fs::rename(&part, kept);
    }
}

/// The settings to start with, and what is wrong with the config. One with a mistake gives way to
/// the last that worked; only without that are they the defaults.
pub fn start(config: &std::path::Path, kept: &std::path::Path) -> (Theme, Option<String>) {
    let e = match std::fs::read_to_string(config) {
        Ok(text) => match Theme::parse(&text) {
            Ok(t) => {
                if !text.trim().is_empty() {
                    keep(kept, &text);
                }
                return (t, None);
            }
            Err(e) => e,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Theme::default(), None),
        Err(e) => e.to_string(),
    };
    let last = saved(kept).and_then(|t| Theme::parse(&t).ok());
    (last.unwrap_or_default(), Some(e))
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
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM;
    add(&dir, mask);
    // where the file really is, when it's a link into a dotfiles repository
    if let Some(real) = std::fs::canonicalize(config_path()).ok().as_deref().and_then(std::path::Path::parent) {
        add(real, mask);
    }
}

/// Reads and discards every pending event.
pub fn drain(fd: &std::os::fd::OwnedFd) {
    use std::os::fd::AsRawFd;
    let mut buf = [0u8; 4096];
    while unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
}
