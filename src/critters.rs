//! The critters: which ones there are, which sit in the bar and which float, and where; and the
//! paw they are hitting the desk with. Saved in ~/.local/state/bongobar/critters.json in the same
//! shape as Caelestia's bongo.json (v2), which it is imported from the first time.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::art::{Paw, KINDS};

pub const DEFAULT_SIZE: f64 = 120.0;
pub const MIN_SIZE: f64 = 60.0;
pub const MAX_SIZE: f64 = 420.0;
/// How long a paw stays down after a key press
pub const PAW_DOWN: Duration = Duration::from_millis(120);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Companion {
    pub id: String,
    pub kind: String,
    /// Top-left in logical pixels of the output; -1 until placed
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub docked: bool,
    /// The display it floats on, by connector name (HDMI-A-1); None until it has one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Store {
    version: u32,
    companions: Vec<Companion>,
}

pub struct Critters {
    pub list: Vec<Companion>,
    pub paw: Paw,
    /// Counts key presses, for which keys light
    pub stroke: u32,
    flip: bool,
    pub paw_until: Instant,
    pub wpm: u32,
    next_id: u64,
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"))
}

fn store_path() -> PathBuf {
    state_dir().join("bongobar/critters.json")
}

fn read_store(p: &PathBuf) -> Option<Vec<Companion>> {
    let s: Store = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
    Some(s.companions)
}

impl Critters {
    pub fn load() -> Self {
        let list = read_store(&store_path())
            .or_else(|| read_store(&state_dir().join("caelestia/bongo.json")).filter(|l| !l.is_empty()))
            .unwrap_or_else(|| vec![Companion { id: "c1".into(), kind: "bongo".into(), x: -1.0, y: -1.0, size: DEFAULT_SIZE, docked: true, output: None }]);
        let next_id = list.len() as u64 + 1;
        Critters { list, paw: Paw::Rest, stroke: 0, flip: false, paw_until: Instant::now(), wpm: 0, next_id }
    }

    pub fn save(&self) {
        let p = store_path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let store = Store { version: 2, companions: self.list.clone() };
        if let Ok(s) = serde_json::to_string(&store) {
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(tmp, p);
            }
        }
    }

    /// A key went down: the other paw hits the desk.
    pub fn press(&mut self) {
        self.flip = !self.flip;
        self.stroke = self.stroke.wrapping_add(1);
        self.paw = if self.flip { Paw::Left } else { Paw::Right };
        self.paw_until = Instant::now() + PAW_DOWN;
    }

    /// Back to rest once the paw has been down long enough; true if it changed.
    pub fn settle(&mut self, now: Instant) -> bool {
        if self.paw != Paw::Rest && now >= self.paw_until {
            self.paw = Paw::Rest;
            return true;
        }
        false
    }

    pub fn docked(&self) -> impl Iterator<Item = &Companion> {
        self.list.iter().filter(|c| c.docked)
    }

    pub fn floating(&self) -> impl Iterator<Item = &Companion> {
        self.list.iter().filter(|c| !c.docked)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Companion> {
        self.list.iter_mut().find(|c| c.id == id)
    }

    /// A new floating critter of `kind` on `output`, placed near (x, y) or left for the caller
    /// to place.
    pub fn add(&mut self, kind: &str, x: f64, y: f64, size: f64, output: Option<String>) -> String {
        let kind = KINDS.iter().find(|k| **k == kind).copied().unwrap_or("cat");
        let mut id;
        loop {
            id = format!("c{}", self.next_id);
            self.next_id += 1;
            if !self.list.iter().any(|c| c.id == id) {
                break;
            }
        }
        self.list.push(Companion { id: id.clone(), kind: kind.into(), x, y, size: size.clamp(MIN_SIZE, MAX_SIZE), docked: false, output });
        id
    }

    pub fn remove(&mut self, id: &str) {
        self.list.retain(|c| c.id != id);
    }

    /// Dock all if any floats, else set all floating (the bar slot's click)
    pub fn toggle_all(&mut self) {
        let any_floating = self.list.iter().any(|c| !c.docked);
        for c in &mut self.list {
            c.docked = any_floating;
        }
    }

    /// The next kind after the ones already out, for the add button
    pub fn next_kind(&self) -> &'static str {
        KINDS.iter().copied().find(|k| !self.list.iter().any(|c| c.kind == *k)).unwrap_or("cat")
    }
}

/// Sends a critter to another display (logical size `size`, if known): it keeps its place if
/// that is on the new display too, else goes to its corner
pub fn rehome(c: &mut Companion, output: &str, size: Option<(f64, f64)>) {
    if let Some((w, h)) = size
        && (c.x + c.size > w || c.y + c.size * crate::art::ASPECT as f64 > h)
    {
        (c.x, c.y) = (-1.0, -1.0);
    }
    c.output = Some(output.to_string());
}

/// The display for a critter saved before critters kept their display: the first output (name,
/// logical size) its top-left fits on, else None (the caller picks the focused one)
pub fn fitting_output<'a>(x: f64, y: f64, outputs: impl IntoIterator<Item = (&'a str, (f64, f64))>) -> Option<&'a str> {
    if x < 0.0 || y < 0.0 {
        return None;
    }
    outputs.into_iter().find(|(_, (w, h))| x < *w && y < *h).map(|(n, _)| n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paws_alternate_and_settle() {
        let mut c = Critters { list: vec![], paw: Paw::Rest, stroke: 0, flip: false, paw_until: Instant::now(), wpm: 0, next_id: 1 };
        c.press();
        let first = c.paw;
        c.press();
        assert_ne!(first, c.paw);
        assert!(!c.settle(Instant::now()));
        assert!(c.settle(Instant::now() + PAW_DOWN));
        assert_eq!(c.paw, Paw::Rest);
    }

    #[test]
    fn toggle_and_ids() {
        let mut c = Critters { list: vec![], paw: Paw::Rest, stroke: 0, flip: false, paw_until: Instant::now(), wpm: 0, next_id: 1 };
        let a = c.add("frog", 0.0, 0.0, 10.0, None);
        let b = c.add("frog", 0.0, 0.0, 999.0, Some("DP-1".into()));
        assert_ne!(a, b);
        assert_eq!(c.list[0].size, MIN_SIZE);
        assert_eq!(c.list[1].size, MAX_SIZE);
        c.toggle_all();
        assert!(c.list.iter().all(|x| x.docked));
        c.toggle_all();
        assert!(c.list.iter().all(|x| !x.docked));
    }

    #[test]
    fn old_files_load_and_find_their_display() {
        let old = r#"{"version":2,"companions":[{"id":"c1","kind":"bongo","x":2629.0,"y":124.0,"size":196.0,"docked":false}]}"#;
        let s: Store = serde_json::from_str(old).unwrap();
        assert_eq!(s.companions[0].output, None);
        // the laptop panel first, 1920 wide; the ultrawide, 2880 wide
        let outs = [("eDP-1", (1920.0, 1200.0)), ("HDMI-A-1", (2880.0, 1200.0))];
        assert_eq!(fitting_output(2629.0, 124.0, outs), Some("HDMI-A-1"));
        assert_eq!(fitting_output(100.0, 124.0, outs), Some("eDP-1"));
        assert_eq!(fitting_output(5000.0, 124.0, outs), None);
        assert_eq!(fitting_output(-1.0, -1.0, outs), None);
        // and what is saved again keeps it
        let c = Companion { output: Some("HDMI-A-1".into()), ..s.companions[0].clone() };
        assert!(serde_json::to_string(&c).unwrap().contains(r#""output":"HDMI-A-1""#));
    }
}
