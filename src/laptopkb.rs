//! The laptop's own keyboard on and off, for resting an external keyboard on top of it (the
//! `laptop_keyboard` bar item, `bongobar ipc laptop-keyboard on|off|toggle`).
//!
//! "Off" is an exclusive evdev grab (EVIOCGRAB) on the laptop's keyboard devices: their key
//! presses then reach only this process, which never reads them, instead of the compositor. It
//! works under any compositor, and the kernel lets go by itself if bongobar exits or crashes.
//!
//! - It only turns the laptop keyboard off while an external keyboard is connected, and turns it
//!   back on by itself when the last one goes, so you can't end up with none.
//! - The Legion's keyboard is two devices: the PS/2 one (most keys) and an ITE USB controller
//!   (the Fn keys); both are grabbed. Its other ITE devices (radio switch, mouse half) and the
//!   power and lid buttons are left alone.

use std::path::PathBuf;

use evdev::{Device, Key};

/// The built-in keyboards, by evdev device name
const INTERNAL: [&str; 2] = ["AT Translated Set 2 keyboard", "ITE Tech. Inc. ITE Device(8176) Keyboard"];

/// A device that types: has letters and a space bar
fn is_typing_keyboard(dev: &Device) -> bool {
    dev.supported_keys().is_some_and(|k| k.contains(Key::KEY_A) && k.contains(Key::KEY_SPACE))
}

fn is_internal(dev: &Device) -> bool {
    dev.name().is_some_and(|n| INTERNAL.contains(&n))
}

#[derive(Default)]
pub struct LaptopKb {
    /// The grabbed devices while the laptop keyboard is off; dropping one lets go of it
    grabbed: Vec<(PathBuf, Device)>,
    off: bool,
    /// An external keyboard is connected
    external: bool,
}

impl LaptopKb {
    /// What the bar shows: None (hidden, no external keyboard) or whether the laptop keyboard is off
    pub fn shown(&self) -> Option<bool> {
        self.external.then_some(self.off)
    }

    /// Looks at the keyboards again: notes whether an external one is connected, turns the laptop
    /// keyboard back on if none is, and grabs laptop keyboard devices that came back (resume)
    pub fn refresh(&mut self) {
        let mut external = false;
        let mut internal = Vec::new();
        for (path, dev) in evdev::enumerate() {
            if is_internal(&dev) {
                internal.push((path, dev));
            } else if is_typing_keyboard(&dev) {
                external = true;
            }
        }
        self.external = external;
        if self.off && !external {
            let _ = self.set_off(false);
            return;
        }
        if self.off {
            self.grabbed.retain(|(p, _)| internal.iter().any(|(q, _)| q == p));
            for (path, mut dev) in internal {
                if !self.grabbed.iter().any(|(p, _)| *p == path) && dev.grab().is_ok() {
                    self.grabbed.push((path, dev));
                }
            }
        }
    }

    /// Turns the laptop keyboard off or on; off only while an external keyboard is connected.
    /// Returns an error message when it can't.
    pub fn set_off(&mut self, off: bool) -> Result<(), String> {
        if !off {
            self.grabbed.clear(); // closing the devices ends the grabs
            self.off = false;
            return Ok(());
        }
        self.refresh();
        if !self.external {
            return Err("no external keyboard is connected".into());
        }
        self.off = true;
        self.refresh();
        if self.grabbed.is_empty() {
            self.off = false;
            return Err("couldn't take the laptop keyboard (is the user in the input group?)".into());
        }
        Ok(())
    }

    pub fn toggle(&mut self) -> Result<(), String> {
        self.set_off(!self.off)
    }
}
