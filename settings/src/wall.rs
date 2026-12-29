//! Wallpapers: which picture each display has, remembered by the display's make, model and
//! serial number (so it's the same on any port), and swaybg, which draws them.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const MODES: [(&str, &str); 5] = [("fill", "Fill"), ("fit", "Fit"), ("stretch", "Stretch"), ("center", "Centre"), ("tile", "Tile")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paper {
    pub image: PathBuf,
    pub mode: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Walls {
    /// For every display without its own.
    pub all: Option<Paper>,
    /// By the display's description.
    pub displays: BTreeMap<String, Paper>,
    pub folders: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// Its port: DP-1.
    pub port: String,
    /// Make, model and serial.
    pub about: String,
    pub title: String,
    pub on: bool,
    /// In the desktop's units: left, top, width, height.
    pub place: [f32; 4],
    pub pixels: (u32, u32),
}

pub fn home(p: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    match p.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => p.into(),
    }
}

/// `$XDG_…/dials`, or its usual place.
fn dir(var: &str, usual: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home(usual)).join("dials")
}

fn file() -> PathBuf {
    dir("XDG_CONFIG_HOME", "~/.config").join("wallpapers.json")
}

/// What waypaper had, for a first start.
fn from_waypaper(ini: &str) -> Walls {
    let value = |k: &str| ini.lines().filter_map(|l| l.split_once('=')).find(|(a, _)| a.trim() == k).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
    let mode = value("fill").map(|m| m.to_lowercase()).filter(|m| MODES.iter().any(|x| x.0 == m)).unwrap_or("fill".into());
    Walls {
        all: value("wallpaper").map(|w| Paper { image: home(&w), mode }).filter(|p| p.image.is_file()),
        folders: value("folder").map(|f| home(&f)).filter(|f| f.is_dir()).into_iter().collect(),
        ..Default::default()
    }
}

impl Walls {
    pub fn load() -> Result<Walls, String> {
        let mut w = match std::fs::read(file()) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", file().display()))?,
            Err(_) => from_waypaper(&std::fs::read_to_string(home("~/.config/waypaper/config.ini")).unwrap_or_default()),
        };
        if w.folders.is_empty() {
            w.folders.push(home("~/Pictures"));
        }
        let usual = home("~/Pictures/Wallpapers");
        if !file().exists() && usual.is_dir() && !w.folders.contains(&usual) {
            w.folders.push(usual);
        }
        Ok(w)
    }

    pub fn save(&self) -> Result<(), String> {
        let (to, new) = (file(), file().with_extension("new"));
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(to.parent().expect("a folder"))?;
            std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(&new, &to)
        };
        write().map_err(|e| format!("{}: {e}", to.display()))
    }

    pub fn of(&self, d: &Display) -> Option<&Paper> {
        self.displays.get(&d.about).or(self.all.as_ref())
    }

    /// One display's, or with none everyone's.
    pub fn set(&mut self, display: Option<&str>, paper: Paper) {
        match display {
            Some(d) => drop(self.displays.insert(d.into(), paper)),
            None => {
                self.displays.clear();
                self.all = Some(paper);
            }
        }
    }

    /// swaybg's arguments. It knows a display by its description too, so one plugged in later
    /// gets its own picture.
    fn arguments(&self) -> Vec<String> {
        let mut out = vec![];
        let all = self.all.iter().map(|p| ("*", p));
        for (name, p) in all.chain(self.displays.iter().map(|(n, p)| (n.as_str(), p))) {
            if p.image.is_file() {
                out.extend(["-o", name, "-c", "#000000", "-m", &p.mode, "-i", &p.image.to_string_lossy()].map(String::from));
            }
        }
        out
    }
}

/// The swaybg processes drawing on this same desktop.
fn painters() -> Vec<u32> {
    let mine = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let name = |p: &str| p.rsplit('/').next().unwrap_or("").to_string();
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| {
        let pid: u32 = e.file_name().to_str()?.parse().ok()?;
        let comm = std::fs::read_to_string(e.path().join("comm")).ok()?;
        // Nix wraps programs: .swaybg-wrapped.
        if !comm.contains("swaybg") {
            return None;
        }
        let env = std::fs::read(e.path().join("environ")).ok()?;
        let on = env.split(|b| *b == 0).find_map(|v| v.strip_prefix(b"WAYLAND_DISPLAY=")).map(|v| String::from_utf8_lossy(v).into_owned())?;
        (name(&on) == name(&mine)).then_some(pid)
    }).collect()
}

/// How bright a picture looks, from 0 black to 1 white.
fn brightness(p: &Path) -> Option<f32> {
    let small = image::open(thumbnail(p)?).ok()?.to_rgb8();
    let seen = |p: &image::Rgb<u8>| {
        let f = |v: u8| (v as f32 / 255.0).powf(2.2);
        let y = 0.2126 * f(p.0[0]) + 0.7152 * f(p.0[1]) + 0.0722 * f(p.0[2]);
        // CIE lightness: as the eye takes it, not as the light measures.
        if y > 0.008856 { 1.16 * y.cbrt() - 0.16 } else { 9.033 * y }
    };
    Some(small.pixels().map(seen).sum::<f32>() / small.pixels().len().max(1) as f32)
}

/// Where the bar reads how bright each display's wallpaper is.
fn bright_file() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home("~/.local/state")).join("bongobar/wallpaper.json")
}

/// Whether the wallpapers are light ones, taken together.
pub fn light() -> bool {
    let all: BTreeMap<String, f32> = std::fs::read(bright_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    !all.is_empty() && all.values().sum::<f32>() / all.len() as f32 >= 0.55
}

/// Tells the bar how bright they are, for its light mode.
pub fn tell_bar(w: &Walls) {
    let all = w.all.iter().map(|p| ("*", p)).chain(w.displays.iter().map(|(n, p)| (n.as_str(), p)));
    let now: BTreeMap<&str, f32> = all.filter_map(|(n, p)| Some((n, (brightness(&p.image)? * 100.0).round() / 100.0))).collect();
    let Ok(text) = serde_json::to_string(&now) else { return };
    let file = bright_file();
    if std::fs::read_to_string(&file).is_ok_and(|old| old == text) {
        return;
    }
    let new = file.with_extension(format!("{}.new", std::process::id()));
    if std::fs::create_dir_all(file.parent().expect("a folder")).and_then(|()| std::fs::write(&new, text)).and_then(|()| std::fs::rename(&new, &file)).is_ok() {
        let _ = Command::new("bongobar").args(["ipc", "wallpaper"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// Draws them, in place of what was there.
pub fn show(w: &Walls) -> Result<(), String> {
    let args = w.arguments();
    if args.is_empty() {
        return Err("no wallpaper chosen, or its file is gone".into());
    }
    let old = painters();
    // A process group of its own: it stays when the window closes.
    let mut child = Command::new("swaybg").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().map_err(|e| format!("swaybg: {e}"))?;
    // The old one goes once the new one is drawn over it, so the desktop doesn't blink.
    std::thread::sleep(Duration::from_millis(if old.is_empty() { 100 } else { 700 }));
    if let Ok(Some(s)) = child.try_wait() {
        return Err(format!("swaybg stopped: {s}"));
    }
    for pid in old {
        let _ = Command::new("kill").arg(pid.to_string()).status();
    }
    // Collected when it ends, for no zombie to stay behind while the window is open.
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn parse_displays(v: &Value) -> Vec<Display> {
    let mut out: Vec<Display> = v.as_array().into_iter().flatten().map(|d| {
        let text = |k: &str| d[k].as_str().unwrap_or("").to_string();
        let port = text("name");
        let about = text("description");
        let about = about.strip_suffix(&format!(" ({port})")).unwrap_or(&about).to_string();
        let mode = d["modes"].as_array().into_iter().flatten().find(|m| m["current"] == true);
        let side = |k: &str| mode.and_then(|m| m[k].as_u64()).unwrap_or(0) as u32;
        let mut pixels = (side("width"), side("height"));
        if d["transform"].as_str().is_some_and(|t| t.contains("90") || t.contains("270")) {
            pixels = (pixels.1, pixels.0);
        }
        let scale = d["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0) as f32;
        let at = |k: &str| d["position"][k].as_f64().unwrap_or(0.0) as f32;
        // The laptop's own panel is better known as that than by its part number.
        let title = if port.starts_with("eDP") { "Laptop screen".into() } else {
            let t = format!("{} {}", text("make").split(' ').next().unwrap_or(""), text("model"));
            if t.trim().is_empty() { port.clone() } else { t.trim().to_string() }
        };
        Display { on: d["enabled"] == true, place: [at("x"), at("y"), pixels.0 as f32 / scale, pixels.1 as f32 / scale], port, about, title, pixels }
    }).collect();
    out.sort_by(|a, b| (!a.on, a.place[0]).partial_cmp(&(!b.on, b.place[0])).unwrap_or(std::cmp::Ordering::Equal));
    out
}

pub fn displays() -> Result<Vec<Display>, String> {
    let out = Command::new("wlr-randr").arg("--json").output().map_err(|e| format!("wlr-randr: {e}"))?;
    if !out.status.success() {
        return Err(format!("wlr-randr: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    serde_json::from_slice(&out.stdout).map(|v| parse_displays(&v)).map_err(|e| format!("wlr-randr: {e}"))
}

pub fn is_picture(p: &Path) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp") && p.is_file()
}

pub fn pictures(folder: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| is_picture(p) && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect();
    out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out
}

/// A small copy of a picture, made once and kept.
pub fn thumbnail(p: &Path) -> Option<PathBuf> {
    let meta = p.metadata().ok()?;
    let mut h = DefaultHasher::new();
    (p, meta.len(), meta.modified().ok()).hash(&mut h);
    let out = dir("XDG_CACHE_HOME", "~/.cache").join("thumbs").join(format!("{:016x}.jpg", h.finish()));
    if out.is_file() {
        return Some(out);
    }
    let mut reader = image::ImageReader::open(p).ok()?.with_guessed_format().ok()?;
    // An 8K picture takes more than the reader's usual allowance.
    reader.no_limits();
    let small = reader.decode().ok()?.thumbnail(640, 480).to_rgb8();
    std::fs::create_dir_all(out.parent()?).ok()?;
    let part = out.with_extension(format!("{}-{:?}.part", std::process::id(), std::thread::current().id()));
    small.save_with_format(&part, image::ImageFormat::Jpeg).ok()?;
    std::fs::rename(&part, &out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paper(p: &str) -> Paper {
        Paper { image: p.into(), mode: "fill".into() }
    }

    #[test]
    fn reads_displays() {
        let d = parse_displays(&json!([
            {"name": "eDP-1", "description": "XYZ 0x1234 0x1 (eDP-1)", "make": "XYZ", "model": "0x1234", "enabled": false, "modes": [], "position": null, "scale": null},
            {"name": "DP-1", "description": "Acme Displays P27 A1B2 (DP-1)", "make": "Acme Displays", "model": "P27", "enabled": true,
             "modes": [{"width": 3840, "height": 2160, "current": true}], "position": {"x": 0, "y": 0}, "transform": "90", "scale": 2.0}]));
        assert_eq!((d[0].title.as_str(), d[0].about.as_str()), ("Acme P27", "Acme Displays P27 A1B2"));
        assert_eq!(d[0].place, [0.0, 0.0, 1080.0, 1920.0]);
        assert_eq!((d[1].title.as_str(), d[1].on), ("Laptop screen", false));
    }

    #[test]
    fn a_display_has_its_own_or_everyones() {
        let d = Display { port: "DP-1".into(), about: "Acme".into(), title: String::new(), on: true, place: [0.0; 4], pixels: (0, 0) };
        let mut w = Walls::default();
        w.set(None, paper("/a.png"));
        w.set(Some("Acme"), paper("/b.png"));
        assert_eq!(w.of(&d), Some(&paper("/b.png")));
        w.set(None, paper("/c.png"));
        assert_eq!(w.of(&d), Some(&paper("/c.png")));
    }

    #[test]
    fn swaybg_gets_everyones_first() {
        let here = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let mut w = Walls::default();
        w.set(None, paper(here));
        w.set(Some("Acme"), paper(here));
        w.set(Some("Gone"), paper("/not/there.png"));
        let a = w.arguments();
        assert_eq!((a[1].as_str(), a[9].as_str(), a.len()), ("*", "Acme", 16));
    }

    #[test]
    fn tells_light_from_dark() {
        let dir = std::env::temp_dir().join(format!("dials-bright-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let of = |v: u8| {
            let p = dir.join(format!("{v}.png"));
            image::RgbImage::from_pixel(64, 48, image::Rgb([v; 3])).save(&p).unwrap();
            let b = brightness(&p).unwrap();
            let _ = std::fs::remove_file(thumbnail(&p).unwrap());
            b
        };
        let (dark, mid, white) = (of(20), of(119), of(255));
        assert!(dark < 0.1 && (0.45..0.55).contains(&mid) && white > 0.99, "{dark} {mid} {white}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_first_start_takes_waypapers() {
        let w = from_waypaper(&format!("[Settings]\nfolder = {0}\nwallpaper = {0}/Cargo.toml\nfill = Fit\n", env!("CARGO_MANIFEST_DIR")));
        assert_eq!(w.all.unwrap().mode, "fit");
        assert_eq!(w.folders.len(), 1);
    }
}
