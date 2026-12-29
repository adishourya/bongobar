//! A workspace slot's look and its animation. Each slot (one per workspace id) has a target look
//! for its state (active, occupied or empty, from [workspaces.*] in the config). When the state
//! changes, the slot eases from wherever it is to the new look: length, thickness, corner radius,
//! outline and colours move together, and a changed label cross-fades.

use std::collections::HashMap;

use crate::draw::Rgba;
use crate::hypr::Workspaces;
use crate::theme::Icon;

/// What one slot shows: a rounded rectangle and a label over it
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Along the bar
    pub length: f32,
    /// Across it
    pub thickness: f32,
    /// Corner radius; drawn clamped to half the smaller side
    pub radius: f32,
    /// 0: filled; else a ring this thick
    pub outline: f32,
    /// Fully transparent: no shape
    pub colour: Rgba,
    pub label: Icon,
    pub label_size: f32,
    pub label_colour: Rgba,
}

/// Indexes into the three looks: active, occupied, empty
pub const ACTIVE: usize = 0;
pub const OCCUPIED: usize = 1;
pub const EMPTY: usize = 2;

/// Which look workspace `id` takes
pub fn state(ws: &Workspaces, id: i32) -> usize {
    if id == ws.active {
        ACTIVE
    } else if ws.occupied.contains(&id) {
        OCCUPIED
    } else {
        EMPTY
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Colours mix straight; going to or from transparent keeps the other's hue, so a shape fading in
/// doesn't pass through grey
pub fn mix_colour(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (a, b) = match (a.3, b.3) {
        (0, _) => (Rgba(b.0, b.1, b.2, 0), b),
        (_, 0) => (a, Rgba(a.0, a.1, a.2, 0)),
        _ => (a, b),
    };
    let m = |x: u8, y: u8| mix(x as f32, y as f32, t).round() as u8;
    Rgba(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2), m(a.3, b.3))
}

impl Look {
    /// The look `t` of the way from `a` to `b` (t already eased); the label is whichever is
    /// further along
    pub fn lerp(a: &Look, b: &Look, t: f32) -> Look {
        Look {
            length: mix(a.length, b.length, t),
            thickness: mix(a.thickness, b.thickness, t),
            radius: mix(a.radius.min(a.length.min(a.thickness) / 2.0), b.radius.min(b.length.min(b.thickness) / 2.0), t),
            outline: mix(a.outline, b.outline, t),
            colour: mix_colour(a.colour, b.colour, t),
            label: if t < 0.5 { a.label.clone() } else { b.label.clone() },
            label_size: mix(a.label_size, b.label_size, t),
            label_colour: mix_colour(a.label_colour, b.label_colour, t),
        }
    }
}

/// A slot as it is now: on its way from one look to another
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub from: Look,
    pub to: Look,
    /// How far along, eased: 0 to 1
    pub t: f32,
}

impl Slot {
    pub fn still(look: Look) -> Self {
        Slot { from: look.clone(), to: look, t: 1.0 }
    }

    pub fn now(&self) -> Look {
        Look::lerp(&self.from, &self.to, self.t)
    }
}

fn ease(p: f64) -> f32 {
    let p = p.clamp(0.0, 1.0);
    (1.0 - (1.0 - p).powi(3)) as f32
}

/// One number on its way to another
#[derive(Default)]
pub struct Fade(Option<(f32, f32, f64)>);

impl Fade {
    /// Sends it towards `target` from wherever it is at `now`; the first time it starts there
    pub fn set(&mut self, target: f32, now: f64, dur: f64) {
        self.0 = match self.0 {
            Some((_, to, _)) if to == target => return,
            Some(_) => Some((self.at(now, dur), target, now)),
            None => Some((target, target, f64::NEG_INFINITY)),
        };
    }

    pub fn at(&self, now: f64, dur: f64) -> f32 {
        let Some((from, to, start)) = self.0 else { return 0.0 };
        if self.busy(now, dur) { mix(from, to, ease((now - start) / dur)) } else { to }
    }

    pub fn busy(&self, now: f64, dur: f64) -> bool {
        self.0.is_some_and(|(_, _, start)| now - start < dur)
    }
}

/// Every slot's transition, by workspace id
#[derive(Default)]
pub struct Anim {
    /// Seconds a transition takes
    dur: f64,
    slots: HashMap<i32, (Look, Look, f64)>,
}

impl Anim {
    pub fn new(dur: f64) -> Self {
        Anim { dur, slots: HashMap::new() }
    }

    /// Sends slot `id` towards `target`, from wherever it is at `now`. A slot seen for the first
    /// time starts there.
    pub fn set(&mut self, id: i32, target: Look, now: f64) {
        let dur = self.dur;
        let from = match self.slots.get(&id) {
            Some((_, to, _)) if *to == target => return,
            Some(_) if dur > 0.0 => self.slot(id, now).map(|s| s.now()),
            _ => None,
        };
        let entry = match from {
            Some(from) => (from, target, now),
            None => (target.clone(), target, f64::NEG_INFINITY),
        };
        self.slots.insert(id, entry);
    }

    pub fn slot(&self, id: i32, now: f64) -> Option<Slot> {
        let (from, to, start) = self.slots.get(&id)?;
        let p = if self.dur > 0.0 { (now - start) / self.dur } else { 1.0 };
        Some(Slot { from: from.clone(), to: to.clone(), t: ease(p) })
    }

    /// Whether any slot is still on its way
    pub fn busy(&self, now: f64) -> bool {
        self.slots.values().any(|(_, _, start)| now - start < self.dur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(length: f32, colour: Rgba) -> Look {
        Look { length, thickness: 4.0, radius: 2.0, outline: 0.0, colour, label: Icon::None, label_size: 13.0, label_colour: colour }
    }

    #[test]
    fn lerp_ends_and_middle() {
        let (a, b) = (look(4.0, Rgba(0, 0, 0, 255)), look(20.0, Rgba(200, 100, 0, 255)));
        assert_eq!(Look::lerp(&a, &b, 0.0).length, 4.0);
        assert_eq!(Look::lerp(&a, &b, 1.0).length, 20.0);
        let m = Look::lerp(&a, &b, 0.5);
        assert_eq!((m.length, m.colour), (12.0, Rgba(100, 50, 0, 255)));
        // a radius past half the thickness is clamped before mixing
        let round = Look { radius: 99.0, ..b.clone() };
        assert_eq!(Look::lerp(&a, &round, 0.5).radius, 2.0);
        // fading in from transparent keeps the hue
        assert_eq!(mix_colour(Rgba(0, 0, 0, 0), Rgba(200, 100, 0, 255), 0.5), Rgba(200, 100, 0, 128));
    }

    #[test]
    fn a_switch_eases_and_settles() {
        let (empty, active) = (look(4.0, Rgba(1, 1, 1, 255)), look(20.0, Rgba(2, 2, 2, 255)));
        let mut a = Anim::new(0.2);
        a.set(3, empty.clone(), 0.0);
        assert!(!a.busy(0.0), "first sight: no animation");
        a.set(3, active.clone(), 1.0);
        assert!(a.busy(1.1));
        let mid = a.slot(3, 1.1).unwrap();
        assert!(mid.t > 0.5 && mid.t < 1.0, "ease-out: past halfway at half the time");
        assert!(!a.busy(1.21));
        assert_eq!(a.slot(3, 1.3).unwrap().now(), active);
        // the same target again changes nothing
        a.set(3, active.clone(), 2.0);
        assert!(!a.busy(2.0));
    }

    #[test]
    fn an_interrupted_switch_turns_back_from_where_it_is() {
        let (empty, active) = (look(4.0, Rgba(1, 1, 1, 255)), look(20.0, Rgba(2, 2, 2, 255)));
        let mut a = Anim::new(0.2);
        a.set(1, empty.clone(), 0.0);
        a.set(1, active, 1.0);
        let halfway = a.slot(1, 1.1).unwrap().now().length;
        a.set(1, empty, 1.1);
        let s = a.slot(1, 1.1).unwrap();
        assert_eq!(s.t, 0.0);
        assert_eq!(s.now().length, halfway);
    }

    #[test]
    fn a_fade_turns_back_from_where_it_is() {
        let mut f = Fade::default();
        f.set(0.4, 0.0, 0.2);
        assert_eq!((f.at(0.0, 0.2), f.busy(0.0, 0.2)), (0.4, false), "the first time there at once");
        f.set(0.0, 1.0, 0.2);
        let half = f.at(1.1, 0.2);
        assert!(half > 0.0 && half < 0.4 && f.busy(1.1, 0.2));
        f.set(0.4, 1.1, 0.2);
        assert_eq!(f.at(1.1, 0.2), half);
        assert_eq!((f.at(1.4, 0.2), f.busy(1.4, 0.2)), (0.4, false));
        f.set(0.0, 2.0, 0.0);
        assert_eq!(f.at(2.0, 0.0), 0.0, "no duration: at once");
    }

    #[test]
    fn no_duration_jumps() {
        let mut a = Anim::new(0.0);
        a.set(1, look(4.0, Rgba(1, 1, 1, 255)), 0.0);
        a.set(1, look(20.0, Rgba(1, 1, 1, 255)), 1.0);
        assert!(!a.busy(1.0));
        assert_eq!(a.slot(1, 1.0).unwrap().now().length, 20.0);
    }

    #[test]
    fn states() {
        let ws = Workspaces { occupied: vec![1, 2], active: 2, ..Default::default() };
        assert_eq!([state(&ws, 1), state(&ws, 2), state(&ws, 3)], [OCCUPIED, ACTIVE, EMPTY]);
    }
}
