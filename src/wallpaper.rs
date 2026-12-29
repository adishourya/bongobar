//! How bright each display's wallpaper is, for bar.mode = "auto": light colours over a light one.
//!
//! The bar can't see the wallpaper. The settings window (settings/) works it out whenever it draws
//! one, writes it to ~/.local/state/bongobar/wallpaper.json and says `bongobar ipc wallpaper`.
//! Anything else that sets wallpapers can do the same: {"*": 0.8, "<display's description>": 0.1},
//! from 0 black to 1 white, "*" for every display not named.

use std::collections::HashMap;

/// From this bright on, a wallpaper is a light one
const LIGHT: f32 = 0.55;

pub fn load() -> HashMap<String, f32> {
    let path = crate::critters::state_dir().join("bongobar/wallpaper.json");
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Whether the display described so (wl_output's words, with its port at the end or not) has one
pub fn light(all: &HashMap<String, f32>, description: &str) -> bool {
    let named = description.rsplit_once(" (").map_or(description, |(d, _)| d);
    all.get(named).or_else(|| all.get("*")).is_some_and(|b| *b >= LIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_own_or_everyones() {
        let all: HashMap<String, f32> = serde_json::from_str(r#"{"*": 0.8, "Acme P27 A1": 0.1}"#).unwrap();
        assert!(!light(&all, "Acme P27 A1 (DP-1)"));
        assert!(light(&all, "Other"));
        assert!(!light(&HashMap::new(), "Other"), "not known: dark");
    }
}
