//! What the critters need to know about typing, ported from bongo-keys: a press on any keyboard
//! (never which key), and the typing speed. Which key goes only to the switch sounds (sound.rs),
//! and only while they are on. One small thread per keyboard under /dev/input (the
//! user is in the `input` group), and one that does the speed maths and reports to the main loop.
//!
//! The speed is the typing-test measure: net characters (letters, digits, punctuation, Space, Tab
//! and Enter, minus one per Backspace) over five per word, divided by the time spent typing in the
//! last 30 seconds, where a pause between two characters counts for at most 2 seconds. Keys
//! pressed while Ctrl, Alt or Super is held are shortcuts and don't count. Five seconds after the
//! last character the speed goes back to 0.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use evdev::{Device, EventType, InputEventKind, Key};
use smithay_client_toolkit::reexports::calloop::channel::Sender as LoopSender;

const WINDOW: Duration = Duration::from_secs(30);
const MAX_GAP: Duration = Duration::from_secs(2);
const IDLE: Duration = Duration::from_secs(5);
const MIN_ACTIVE: Duration = Duration::from_secs(2);
const RESCAN: Duration = Duration::from_secs(5);
/// Reader threads only block on read() and send; they need very little stack
const STACK: usize = 64 * 1024;

pub enum Msg {
    Press,
    Wpm(u32),
}

enum Event {
    Press { typed: i32, shortcut_mod: bool },
    Release { shortcut_mod: bool },
    Gone(PathBuf),
}

/// +1 for a key that types a character, -1 for Backspace, 0 for anything else.
fn typed(key: Key) -> i32 {
    match key.code() {
        14 => -1,
        2..=13 | 15..=28 | 30..=41 | 43..=53 | 55 | 57 | 71..=83 | 96 | 98 => 1,
        _ => 0,
    }
}

fn is_shortcut_mod(key: Key) -> bool {
    matches!(
        key,
        Key::KEY_LEFTCTRL | Key::KEY_RIGHTCTRL | Key::KEY_LEFTALT | Key::KEY_RIGHTALT | Key::KEY_LEFTMETA | Key::KEY_RIGHTMETA
    )
}

fn is_keyboard(dev: &Device) -> bool {
    dev.supported_keys().is_some_and(|k| k.contains(Key::KEY_A) && k.contains(Key::KEY_SPACE))
}

fn watch(path: PathBuf, mut dev: Device, tx: Sender<Event>) {
    loop {
        let Ok(events) = dev.fetch_events() else {
            let _ = tx.send(Event::Gone(path));
            return;
        };
        for ev in events {
            if ev.event_type() != EventType::KEY {
                continue;
            }
            let InputEventKind::Key(key) = ev.kind() else { continue };
            let shortcut_mod = is_shortcut_mod(key);
            let sent = match ev.value() {
                1 => {
                    crate::sound::key(key.code(), true);
                    tx.send(Event::Press { typed: typed(key), shortcut_mod })
                }
                0 => {
                    crate::sound::key(key.code(), false);
                    tx.send(Event::Release { shortcut_mod })
                }
                _ => Ok(()),
            };
            if sent.is_err() {
                return;
            }
        }
    }
}

fn scan(watched: &mut HashSet<PathBuf>, tx: &Sender<Event>) {
    for (path, dev) in evdev::enumerate() {
        if watched.contains(&path) || !is_keyboard(&dev) {
            continue;
        }
        watched.insert(path.clone());
        let tx = tx.clone();
        let _ = thread::Builder::new().name("bongobar-kbd".into()).stack_size(STACK).spawn(move || watch(path, dev, tx));
    }
}

/// Typing speed from the recent characters (time, +1 or -1).
pub fn wpm(chars: &VecDeque<(Instant, i32)>, now: Instant) -> u32 {
    let Some(&(last, _)) = chars.back() else { return 0 };
    if now.duration_since(last) > IDLE {
        return 0;
    }
    let net: i32 = chars.iter().map(|&(_, d)| d).sum();
    if net <= 0 {
        return 0;
    }
    let mut active = Duration::ZERO;
    let mut prev: Option<Instant> = None;
    for &(t, _) in chars {
        if let Some(p) = prev {
            active += t.duration_since(p).min(MAX_GAP);
        }
        prev = Some(t);
    }
    let minutes = active.max(MIN_ACTIVE).as_secs_f64() / 60.0;
    (net as f64 / 5.0 / minutes).round() as u32
}

/// Starts the readers; returns false if no keyboard could be opened (not in the input group).
pub fn start(out: LoopSender<Msg>) -> bool {
    let (tx, rx) = mpsc::channel();
    let mut watched = HashSet::new();
    scan(&mut watched, &tx);
    let any = !watched.is_empty();

    let _ = thread::Builder::new().name("bongobar-wpm".into()).stack_size(STACK * 2).spawn(move || {
        let mut mods_down: u32 = 0;
        let mut chars: VecDeque<(Instant, i32)> = VecDeque::new();
        let mut shown = 0;
        let mut last_scan = Instant::now();
        loop {
            // Sleep long when nothing is being typed; tick while a speed is showing, to let it fall
            let wait = if chars.is_empty() && shown == 0 { RESCAN } else { Duration::from_millis(500) };
            match rx.recv_timeout(wait) {
                Ok(Event::Press { typed, shortcut_mod }) => {
                    if shortcut_mod {
                        mods_down += 1;
                    } else if typed != 0 && mods_down == 0 {
                        chars.push_back((Instant::now(), typed));
                    }
                    if out.send(Msg::Press).is_err() {
                        return;
                    }
                }
                Ok(Event::Release { shortcut_mod }) => {
                    if shortcut_mod {
                        mods_down = mods_down.saturating_sub(1);
                    }
                }
                Ok(Event::Gone(path)) => {
                    watched.remove(&path);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let now = Instant::now();
            while chars.front().is_some_and(|&(t, _)| now.duration_since(t) > WINDOW) {
                chars.pop_front();
            }
            if chars.back().is_some_and(|&(t, _)| now.duration_since(t) > IDLE) {
                chars.clear();
            }
            let speed = wpm(&chars, now);
            if speed != shown {
                shown = speed;
                if out.send(Msg::Wpm(speed)).is_err() {
                    return;
                }
            }
            if now.duration_since(last_scan) > RESCAN {
                last_scan = now;
                scan(&mut watched, &tx);
            }
        }
    });
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixty_wpm() {
        // 50 characters over 10 seconds: 10 words in 1/6 minute = 60 wpm
        let start = Instant::now();
        let chars: VecDeque<_> = (0..51).map(|i| (start + Duration::from_millis(i * 200), 1)).collect();
        let now = start + Duration::from_secs(10);
        assert_eq!(wpm(&chars, now), 61); // 51 chars
    }

    #[test]
    fn idle_and_backspace() {
        let start = Instant::now();
        let chars: VecDeque<_> = vec![(start, 1), (start + Duration::from_millis(100), -1)].into();
        assert_eq!(wpm(&chars, start + Duration::from_secs(1)), 0);
        let one: VecDeque<_> = vec![(start, 1)].into();
        assert_eq!(wpm(&one, start + Duration::from_secs(6)), 0);
    }
}
