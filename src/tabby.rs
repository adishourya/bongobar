//! The tabby: an orange cat at its keyboard, the one critter. Three rows of five frames from its
//! sprite sheet (assets/tabby, cut and lined up by tools/prep_tabby.py):
//!
//! - typing: alert between key presses; a tap with the left paw, then the right, as you type;
//!   from `slam_wpm` a SLAM (left) and a BANG (right) instead;
//! - sleeping: once no key has been pressed for `nap_after`, it breathes through the row;
//! - getting petted: while the pointer is rubbed over it, and a little after.
//!
//! [`Mood`] is what every tabby shows (they all hear the same keyboard) and [`Pet`] the petting
//! of one; both are behaviour alone, time passed in, so they can be tested. [`Sprites`] holds the
//! frames scaled for one size on screen.

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// The frames' canvas, in sheet pixels; every frame's keyboard is at the same place on it
pub const CANVAS: (f32, f32) = (236.0, 224.0);
/// Height over width
pub const ASPECT: f32 = CANVAS.1 / CANVAS.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    Sleep,
    Pet,
    Type,
}

impl Row {
    fn index(self) -> usize {
        match self {
            Row::Sleep => 0,
            Row::Pet => 1,
            Row::Type => 2,
        }
    }
}

/// A frame: its row and its place in the row
pub type Frame = (Row, usize);

/// In the typing row
pub const ALERT: usize = 0;
const TAP_LEFT: usize = 1;
const TAP_RIGHT: usize = 2;
const SLAM_LEFT: usize = 3;
const BANG_RIGHT: usize = 4;

static FRAMES: [[&[u8]; 5]; 3] = {
    macro_rules! row {
        ($a:literal) => {
            [
                include_bytes!(concat!("../assets/tabby/", $a, "-0.png")).as_slice(),
                include_bytes!(concat!("../assets/tabby/", $a, "-1.png")).as_slice(),
                include_bytes!(concat!("../assets/tabby/", $a, "-2.png")).as_slice(),
                include_bytes!(concat!("../assets/tabby/", $a, "-3.png")).as_slice(),
                include_bytes!(concat!("../assets/tabby/", $a, "-4.png")).as_slice(),
            ]
        };
    }
    [row!("sleep"), row!("pet"), row!("type")]
};

/// How long a paw stays down on a key
pub const PAW_DOWN: f64 = 0.12;
/// Asleep: one breath step, through the row and back (0 1 2 3 4 3 2 1)
const BREATH: f64 = 0.7;
const BREATHING: [usize; 8] = [0, 1, 2, 3, 4, 3, 2, 1];
/// Petted: one frame of the row
const STROKE: f64 = 0.28;
/// How long petting goes on after the last rub
const PET_LINGER: f64 = 1.4;
/// How far the pointer must move over it, within RUB_WITHIN seconds, to count as a rub
const RUB_DIST: f64 = 90.0;
const RUB_WITHIN: f64 = 0.5;

/// What every tabby shows from the keyboard: typing along, or asleep
#[derive(Clone, Debug)]
pub struct Mood {
    pub slam_wpm: u32,
    pub nap_after: f64,
    /// When the last key went down (None: not since start, so asleep)
    last_press: Option<f64>,
    /// Presses so far: odd ones are the left paw's
    presses: u64,
    /// The paw on the key: its frame, and until when
    down: Option<(usize, f64)>,
}

impl Mood {
    pub fn new(slam_wpm: u32, nap_after: f64) -> Self {
        Mood { slam_wpm, nap_after, last_press: None, presses: 0, down: None }
    }

    /// A key went down, `wpm` being the typing speed now
    pub fn press(&mut self, now: f64, wpm: u32) {
        self.presses += 1;
        let left = self.presses % 2 == 1;
        let frame = match (wpm >= self.slam_wpm, left) {
            (false, true) => TAP_LEFT,
            (false, false) => TAP_RIGHT,
            (true, true) => SLAM_LEFT,
            (true, false) => BANG_RIGHT,
        };
        self.last_press = Some(now);
        self.down = Some((frame, now + PAW_DOWN));
    }

    /// When it fell (or falls) asleep
    fn asleep_from(&self) -> f64 {
        self.last_press.map_or(f64::NEG_INFINITY, |t| t + self.nap_after)
    }

    pub fn asleep(&self, now: f64) -> bool {
        now >= self.asleep_from()
    }

    pub fn frame(&self, now: f64) -> Frame {
        if self.asleep(now) {
            let since = if self.last_press.is_some() { now - self.asleep_from() } else { now };
            return (Row::Sleep, BREATHING[(since.max(0.0) / BREATH) as usize % BREATHING.len()]);
        }
        match self.down {
            Some((f, until)) if now < until => (Row::Type, f),
            _ => (Row::Type, ALERT),
        }
    }

    /// When the paw on a key comes up, while one is down
    pub fn paw_up(&self, now: f64) -> Option<f64> {
        self.down.map(|(_, until)| until).filter(|u| now < *u)
    }

    /// When the frame changes next by itself: the paw coming up, falling asleep, the next breath
    pub fn next_change(&self, now: f64) -> f64 {
        if self.asleep(now) {
            let start = if self.last_press.is_some() { self.asleep_from() } else { 0.0 };
            return start + ((now - start) / BREATH).floor() * BREATH + BREATH;
        }
        match self.down {
            Some((_, until)) if now < until => until,
            _ => self.asleep_from(),
        }
    }
}

/// One tabby's petting: the pointer rubbed over it
#[derive(Clone, Debug, Default)]
pub struct Pet {
    /// Petted until then
    until: f64,
    /// When this petting began, for the frame
    since: f64,
    /// The rubbing so far: last motion time, distance since, last position
    rub: (f64, f64, Option<(f64, f64)>),
}

impl Pet {
    /// The pointer moved over it to `p` (logical, its own surface's); true if that started or
    /// kept up petting
    pub fn motion(&mut self, now: f64, p: (f64, f64)) -> bool {
        let (t, dist, last) = self.rub;
        let dist = if now - t > RUB_WITHIN { 0.0 } else { dist } + last.map_or(0.0, |q| (p.0 - q.0).hypot(p.1 - q.1));
        if dist > RUB_DIST {
            if now >= self.until {
                self.since = now;
            }
            self.until = now + PET_LINGER;
            self.rub = (now, 0.0, Some(p));
            return true;
        }
        self.rub = (now, dist, Some(p));
        false
    }

    /// The pointer left it
    pub fn leave(&mut self) {
        self.rub = (0.0, 0.0, None);
    }

    /// The petting frame now, if it is being petted
    pub fn frame(&self, now: f64) -> Option<Frame> {
        (now < self.until).then(|| (Row::Pet, ((now - self.since).max(0.0) / STROKE) as usize % 5))
    }

    /// When its frame changes next by itself, while petted
    pub fn next_change(&self, now: f64) -> Option<f64> {
        (now < self.until).then(|| (self.since + ((now - self.since) / STROKE).floor() * STROKE + STROKE).min(self.until))
    }
}

/// What one tabby shows: being petted wins over the keyboard
pub fn shown(mood: &Mood, pet: &Pet, now: f64) -> Frame {
    pet.frame(now).unwrap_or_else(|| mood.frame(now))
}

/// The frames at one size. Only the row on screen is held: a row is decoded and scaled when it
/// is taken up (a few milliseconds), and the row before is let go.
pub struct Sprites {
    width: u32,
    height: u32,
    held: Option<(Row, Vec<Pixmap>)>,
}

impl Sprites {
    /// Frames `width` physical pixels across the canvas
    pub fn new(width: u32) -> Self {
        let width = width.max(1);
        Sprites { width, height: ((width as f32 * ASPECT).round() as u32).max(1), held: None }
    }

    fn row(&mut self, row: Row) -> &[Pixmap] {
        if self.held.as_ref().is_none_or(|(r, _)| *r != row) {
            let k = self.width as f32 / CANVAS.0;
            let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
            let frames = FRAMES[row.index()]
                .iter()
                .filter_map(|png| {
                    let src = Pixmap::decode_png(png).ok()?;
                    let mut pm = Pixmap::new(self.width, self.height)?;
                    pm.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_scale(k, k), None);
                    Some(pm)
                })
                .collect();
            self.held = Some((row, frames));
        }
        self.held.as_ref().map(|(_, f)| f.as_slice()).unwrap_or_default()
    }

    /// Draws a frame with the canvas's top-left at (x, y) on `dst`
    pub fn draw(&mut self, dst: &mut Pixmap, (row, i): Frame, x: i32, y: i32) {
        let frames = self.row(row);
        if let Some(f) = frames.get(i % frames.len().max(1)) {
            dst.draw_pixmap(x, y, f.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paws_alternate_and_slam_from_the_threshold() {
        let mut m = Mood::new(25, 20.0);
        m.press(0.0, 10);
        assert_eq!(m.frame(0.05), (Row::Type, TAP_LEFT));
        m.press(0.3, 10);
        assert_eq!(m.frame(0.35), (Row::Type, TAP_RIGHT));
        assert_eq!(m.frame(0.3 + PAW_DOWN), (Row::Type, ALERT));
        m.press(1.0, 25);
        assert_eq!(m.frame(1.0), (Row::Type, SLAM_LEFT));
        m.press(1.2, 80);
        assert_eq!(m.frame(1.2), (Row::Type, BANG_RIGHT));
    }

    #[test]
    fn naps_after_a_while_and_wakes_on_a_key() {
        let mut m = Mood::new(25, 20.0);
        assert!(m.asleep(0.0), "asleep until the first key");
        m.press(5.0, 30);
        assert_eq!(m.next_change(5.0), 5.0 + PAW_DOWN);
        assert_eq!(m.next_change(6.0), 25.0);
        assert_eq!(m.frame(24.9).0, Row::Type);
        assert_eq!(m.frame(25.0), (Row::Sleep, 0));
        // it breathes through the row and back
        let seq: Vec<usize> = (0..9).map(|i| m.frame(25.0 + i as f64 * BREATH + 0.01).1).collect();
        assert_eq!(seq, [0, 1, 2, 3, 4, 3, 2, 1, 0]);
        assert!((m.next_change(25.3) - (25.0 + BREATH)).abs() < 1e-9);
        m.press(40.0, 5);
        assert_eq!(m.frame(40.0).0, Row::Type);
    }

    #[test]
    fn rubbing_pets_and_it_lingers() {
        let mut p = Pet::default();
        let m = Mood::new(25, 20.0);
        assert!(!p.motion(0.0, (0.0, 0.0)));
        assert!(!p.motion(0.1, (50.0, 0.0)));
        assert!(p.motion(0.2, (100.0, 0.0)), "100 px within half a second is a rub");
        assert_eq!(shown(&m, &p, 0.2), (Row::Pet, 0));
        assert_eq!(shown(&m, &p, 0.2 + STROKE).1, 1);
        assert_eq!(shown(&m, &p, 0.2 + PET_LINGER).0, Row::Sleep);
        // slow motion is not rubbing
        let mut q = Pet::default();
        for i in 0..10 {
            assert!(!q.motion(i as f64, (i as f64 * 30.0, 0.0)));
        }
    }
}
