//! The roaming cat: an orange tabby that lives on the desktop, over the windows. It does four
//! things, each a row of five frames from its sprite sheet (assets/roamer, cut by
//! tools/prep_roamer.py):
//!
//! - sleeps, most of the time, wherever it is;
//! - runs: on waking, sometimes after the pointer, sometimes off to another spot;
//! - plays with the pointer: having caught up, it bats at it while it stays near;
//! - gets petted: rub the pointer over it.
//!
//! [`Roamer`] is the behaviour alone (time passed in, no Wayland), so it can be tested;
//! [`Sprites`] holds the frames, scaled once for the size on screen.

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// The frames' canvas, in sheet pixels; every frame's ground line is at the same height
pub const CANVAS: (f32, f32) = (260.0, 210.0);
/// Where the paw reaches when it bats (canvas pixels, facing right): the pointer is kept just
/// past it, outside the cat, so clicks there still reach the window under it
const PAW: (f32, f32) = (226.0, 160.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Sleep,
    Run,
    Play,
    Pet,
}

impl Act {
    fn row(self) -> usize {
        match self {
            Act::Sleep => 0,
            Act::Run => 1,
            Act::Pet => 2,
            Act::Play => 3,
        }
    }
}

/// The frames, row by row: sleep, run, pet, play
static FRAMES: [[&[u8]; 5]; 4] = {
    macro_rules! row {
        ($a:literal) => {
            [
                include_bytes!(concat!("../assets/roamer/", $a, "-0.png")).as_slice(),
                include_bytes!(concat!("../assets/roamer/", $a, "-1.png")).as_slice(),
                include_bytes!(concat!("../assets/roamer/", $a, "-2.png")).as_slice(),
                include_bytes!(concat!("../assets/roamer/", $a, "-3.png")).as_slice(),
                include_bytes!(concat!("../assets/roamer/", $a, "-4.png")).as_slice(),
            ]
        };
    }
    [row!("sleep"), row!("run"), row!("pet"), row!("play")]
};

/// The frames at one size: decoded and scaled once, so drawing is a copy
pub struct Sprites {
    width: u32,
    frames: Vec<Vec<Pixmap>>,
    /// Per row: the opaque part of all its frames, (x0, y0, x1, y1) in canvas pixels
    boxes: [(f32, f32, f32, f32); 4],
}

impl Sprites {
    /// The frames scaled to `width` physical pixels across the canvas
    pub fn new(width: u32) -> Self {
        let k = width as f32 / CANVAS.0;
        let height = (CANVAS.1 * k).round() as u32;
        let mut boxes = [(CANVAS.0, CANVAS.1, 0.0_f32, 0.0_f32); 4];
        let frames = FRAMES
            .iter()
            .enumerate()
            .map(|(r, row)| {
                row.iter()
                    .filter_map(|png| {
                        let src = Pixmap::decode_png(png).ok()?;
                        let b = &mut boxes[r];
                        if let Some((x0, y0, x1, y1)) = opaque_box(&src) {
                            *b = (b.0.min(x0), b.1.min(y0), b.2.max(x1), b.3.max(y1));
                        }
                        let mut pm = Pixmap::new(width.max(1), height.max(1))?;
                        let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
                        pm.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_scale(k, k), None);
                        Some(pm)
                    })
                    .collect()
            })
            .collect();
        Sprites { width, frames, boxes }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    /// Draws a frame at the top-left of `dst`, mirrored when facing left
    pub fn draw(&self, dst: &mut Pixmap, act: Act, i: usize, left: bool) {
        let Some(frame) = self.frames.get(act.row()).and_then(|r| r.get(i % r.len().max(1))) else { return };
        let tf = if left { Transform::from_row(-1.0, 0.0, 0.0, 1.0, frame.width() as f32, 0.0) } else { Transform::identity() };
        dst.draw_pixmap(0, 0, frame.as_ref(), &PixmapPaint::default(), tf, None);
    }

    /// Where the cat is in its canvas for an act, as a fraction of the canvas (x0, y0, x1, y1),
    /// mirrored when facing left: the part that takes the pointer
    pub fn body(&self, act: Act, left: bool) -> (f32, f32, f32, f32) {
        let (x0, y0, x1, y1) = self.boxes[act.row()];
        let (x0, x1) = if left { (CANVAS.0 - x1, CANVAS.0 - x0) } else { (x0, x1) };
        (x0 / CANVAS.0, y0 / CANVAS.1, x1 / CANVAS.0, y1 / CANVAS.1)
    }
}

fn opaque_box(pm: &Pixmap) -> Option<(f32, f32, f32, f32)> {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let px = pm.pixels();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if px[y * w + x].alpha() > 25 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    (x1 > x0).then_some((x0 as f32, y0 as f32, x1 as f32, y1 as f32))
}

/// Settings, from [cat] in the config
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cfg {
    /// Width of its canvas on screen, logical pixels
    pub size: f32,
    /// Running speed, logical pixels a second
    pub speed: f32,
    /// How long it naps: 0 hardly at all, 1 a long time
    pub sleepiness: f32,
    /// How often it goes after the pointer on waking (else somewhere else)
    pub chase: f32,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { size: 130.0, speed: 260.0, sleepiness: 0.5, chase: 0.6 }
    }
}

impl Cfg {
    pub fn height(&self) -> f32 {
        self.size * CANVAS.1 / CANVAS.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Goal {
    Spot(f32, f32),
    Pointer,
}

/// How long it keeps at it once awake before it naps again, wherever it is
const AWAKE_FOR: f64 = 45.0;
/// How far the pointer may get from its paw before it runs after it again
const PLAY_REACH: f32 = 60.0;
/// How long petting lasts after the last rub
const PET_LINGER: f64 = 1.4;

pub struct Roamer {
    pub cfg: Cfg,
    /// Its canvas's top-left, logical pixels from the output's corner
    pub pos: (f32, f32),
    /// The area it keeps to: (x0, y0, x1, y1), logical
    pub area: (f32, f32, f32, f32),
    pub left: bool,
    pub act: Act,
    since: f64,
    awake_since: f64,
    goal: Goal,
    wake_at: f64,
    play_until: f64,
    pet_until: f64,
    /// What it goes back to after being petted
    resume: Act,
    rng: u64,
}

impl Roamer {
    /// Asleep, near the bottom-right of the area
    pub fn new(cfg: Cfg, area: (f32, f32, f32, f32), now: f64, seed: u64) -> Self {
        let pos = (area.2 - cfg.size - 60.0, area.3 - cfg.height() - 30.0);
        let mut r = Roamer {
            cfg,
            pos,
            area,
            left: true,
            act: Act::Sleep,
            since: now,
            awake_since: now,
            goal: Goal::Pointer,
            wake_at: now,
            play_until: now,
            pet_until: now,
            resume: Act::Sleep,
            rng: seed | 1,
        };
        r.pos = r.clamp(pos);
        r.wake_at = now + r.nap();
        r
    }

    fn rand(&mut self) -> f32 {
        // xorshift: plenty for a cat's whims
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Seconds of the next nap: 20 s to 4 min, longer the sleepier
    fn nap(&mut self) -> f64 {
        let s = self.cfg.sleepiness.clamp(0.0, 1.0) as f64;
        let r = self.rand() as f64;
        20.0 + (40.0 + 200.0 * s) * (0.3 + 0.7 * r)
    }

    fn clamp(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let (x0, y0, x1, y1) = self.area;
        (x.clamp(x0, (x1 - self.cfg.size).max(x0)), y.clamp(y0, (y1 - self.cfg.height()).max(y0)))
    }

    fn set(&mut self, act: Act, now: f64) {
        if act != self.act {
            self.act = act;
            self.since = now;
        }
    }

    fn sleep(&mut self, now: f64) {
        self.set(Act::Sleep, now);
        self.wake_at = now + self.nap();
    }

    /// Where its canvas goes so the pointer at `p` sits just past its paw, and which way it faces
    fn reach(&self, p: (f32, f32)) -> ((f32, f32), bool) {
        let k = self.cfg.size / CANVAS.0;
        let centre = self.pos.0 + self.cfg.size / 2.0;
        let left = p.0 < centre;
        let px = if left { CANVAS.0 - PAW.0 } else { PAW.0 } * k;
        (self.clamp((p.0 - px, p.1 - PAW.1 * k)), left)
    }

    fn paw(&self) -> (f32, f32) {
        let k = self.cfg.size / CANVAS.0;
        let px = if self.left { CANVAS.0 - PAW.0 } else { PAW.0 } * k;
        (self.pos.0 + px, self.pos.1 + PAW.1 * k)
    }

    /// Whether its tick at `now` needs to know where the pointer is: while it runs or plays,
    /// and as it wakes (to choose whether to chase). Asleep or petted, nobody asks Hyprland.
    pub fn needs_pointer(&self, now: f64) -> bool {
        match self.act {
            Act::Run | Act::Play => true,
            Act::Sleep => now >= self.wake_at,
            Act::Pet => false,
        }
    }

    /// The pointer moved back and forth over it
    pub fn rubbed(&mut self, now: f64) {
        if self.act != Act::Pet {
            self.resume = if self.act == Act::Run { Act::Play } else { self.act };
            self.set(Act::Pet, now);
        }
        self.pet_until = now + PET_LINGER;
    }

    /// Clicked: it wakes and comes for the pointer
    pub fn poked(&mut self, now: f64) {
        if matches!(self.act, Act::Sleep | Act::Pet) {
            self.awake_since = now;
            self.goal = Goal::Pointer;
            self.set(Act::Run, now);
        }
    }

    /// Wakes it now (from the command line), to go after the pointer
    pub fn wake(&mut self, now: f64) {
        self.poked(now);
    }

    /// Moves time on to `now`, `dt` seconds after the last tick, with the pointer at `pointer`
    /// (logical, from the output's corner; None when it's on another output). Returns how many
    /// seconds until it next needs a tick.
    pub fn tick(&mut self, now: f64, dt: f64, pointer: Option<(f32, f32)>) -> f64 {
        match self.act {
            Act::Sleep => {
                if now >= self.wake_at {
                    self.awake_since = now;
                    self.goal = if pointer.is_some() && self.rand() < self.cfg.chase {
                        Goal::Pointer
                    } else {
                        let (x0, y0, x1, y1) = self.area;
                        let (rx, ry) = (self.rand(), self.rand());
                        Goal::Spot(x0 + (x1 - x0) * rx, y0 + (y1 - y0) * ry)
                    };
                    self.set(Act::Run, now);
                    return 1.0 / 30.0;
                }
                (self.wake_at - now).clamp(0.05, 1.0 / SLEEP_FPS)
            }
            Act::Pet => {
                if now >= self.pet_until {
                    match self.resume {
                        Act::Sleep => self.sleep(now),
                        Act::Play => {
                            self.play_until = now + 4.0;
                            self.set(Act::Play, now);
                        }
                        a => self.set(a, now),
                    }
                    return 1.0 / 30.0;
                }
                1.0 / PET_FPS
            }
            Act::Run => {
                if now - self.awake_since > AWAKE_FOR {
                    self.sleep(now);
                    return 1.0 / SLEEP_FPS;
                }
                let target = match self.goal {
                    Goal::Spot(x, y) => self.clamp((x, y)),
                    Goal::Pointer => match pointer {
                        Some(p) => self.reach(p).0,
                        None => {
                            self.sleep(now);
                            return 1.0 / SLEEP_FPS;
                        }
                    },
                };
                let (dx, dy) = (target.0 - self.pos.0, target.1 - self.pos.1);
                let dist = (dx * dx + dy * dy).sqrt();
                let step = self.cfg.speed * dt as f32;
                if dist <= step.max(2.0) {
                    self.pos = target;
                    match (self.goal, pointer) {
                        (Goal::Pointer, Some(p)) => {
                            self.left = self.reach(p).1;
                            self.play_until = now + 4.0 + 6.0 * self.rand() as f64;
                            self.set(Act::Play, now);
                        }
                        _ => self.sleep(now),
                    }
                } else {
                    self.pos = (self.pos.0 + dx / dist * step, self.pos.1 + dy / dist * step);
                    if dx.abs() > 1.0 {
                        self.left = dx < 0.0;
                    }
                }
                1.0 / 30.0
            }
            Act::Play => {
                let Some(p) = pointer else {
                    self.sleep(now);
                    return 1.0 / SLEEP_FPS;
                };
                if now >= self.play_until || now - self.awake_since > AWAKE_FOR {
                    self.sleep(now);
                    return 1.0 / SLEEP_FPS;
                }
                let paw = self.paw();
                if (p.0 - paw.0).hypot(p.1 - paw.1) > PLAY_REACH {
                    self.goal = Goal::Pointer;
                    self.set(Act::Run, now);
                    return 1.0 / 30.0;
                }
                1.0 / PLAY_FPS
            }
        }
    }

    /// The frame to show now
    pub fn frame(&self, now: f64) -> usize {
        let t = (now - self.since).max(0.0);
        let at = |fps: f64, seq: &[usize]| seq[(t * fps) as usize % seq.len()];
        match self.act {
            Act::Sleep => at(SLEEP_FPS, &[0, 1, 2, 3, 4, 3, 2, 1]),
            Act::Run => at(RUN_FPS, &[0, 1, 2, 3, 4]),
            // reach in, pat, pat, and draw back only once the rubbing stops
            Act::Pet if now >= self.pet_until - 0.4 => 4,
            Act::Pet => {
                if t < 1.0 / PET_FPS {
                    0
                } else {
                    at(PET_FPS, &[1, 2, 3, 2])
                }
            }
            Act::Play => {
                if t < 1.0 / PLAY_FPS {
                    0
                } else {
                    at(PLAY_FPS, &[1, 2, 3, 2, 3, 4, 1])
                }
            }
        }
    }
}

const SLEEP_FPS: f64 = 1.5;
const RUN_FPS: f64 = 12.0;
const PET_FPS: f64 = 5.0;
const PLAY_FPS: f64 = 7.0;

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: (f32, f32, f32, f32) = (0.0, 40.0, 1920.0, 1200.0);

    fn cat(chase: f32) -> Roamer {
        Roamer::new(Cfg { chase, ..Cfg::default() }, AREA, 0.0, 42)
    }

    /// Runs ticks from `t` for `secs`, the pointer fixed; returns the time reached
    fn run(c: &mut Roamer, mut t: f64, secs: f64, p: Option<(f32, f32)>) -> f64 {
        let end = t + secs;
        while t < end {
            let dt = c.tick(t, 1.0 / 30.0, p).min(1.0 / 30.0);
            t += dt;
        }
        t
    }

    #[test]
    fn sleeps_then_catches_the_pointer_and_plays() {
        let mut c = cat(1.0);
        assert_eq!(c.act, Act::Sleep);
        let p = (300.0, 500.0);
        let w = c.wake_at;
        let t = run(&mut c, 0.0, w - 0.1, Some(p));
        assert_eq!(c.act, Act::Sleep, "still napping");
        let t = run(&mut c, t, 0.2, Some(p));
        assert_eq!(c.act, Act::Run);
        assert!(c.left, "the pointer is to its left");
        let t = run(&mut c, t, 10.0, Some(p));
        assert_eq!(c.act, Act::Play);
        let paw = c.paw();
        assert!((paw.0 - p.0).hypot(paw.1 - p.1) < 3.0, "pointer at its paw: {paw:?}");
        // the pointer goes: it runs after it
        let p2 = (1500.0, 300.0);
        run(&mut c, t, 0.1, Some(p2));
        assert_eq!(c.act, Act::Run);
        assert!(!c.left);
    }

    #[test]
    fn wanders_to_a_spot_and_naps_there() {
        let mut c = cat(0.0);
        let w = c.wake_at;
        let t = run(&mut c, 0.0, w + 0.05, Some((10.0, 10.0)));
        assert_eq!(c.act, Act::Run);
        assert!(matches!(c.goal, Goal::Spot(..)));
        run(&mut c, t, 15.0, Some((10.0, 10.0)));
        assert_eq!(c.act, Act::Sleep);
        let (x0, y0, x1, y1) = AREA;
        assert!(c.pos.0 >= x0 && c.pos.1 >= y0 && c.pos.0 + c.cfg.size <= x1 && c.pos.1 + c.cfg.height() <= y1);
    }

    #[test]
    fn petting_wakes_nothing_and_ends() {
        let mut c = cat(1.0);
        c.rubbed(1.0);
        assert_eq!(c.act, Act::Pet);
        run(&mut c, 1.0, 1.0, None);
        assert_eq!(c.act, Act::Pet, "still being petted");
        c.rubbed(2.0);
        run(&mut c, 2.0, PET_LINGER + 0.2, None);
        assert_eq!(c.act, Act::Sleep, "back to sleep after");
        // petted mid-run, it plays after
        c.poked(10.0);
        assert_eq!(c.act, Act::Run);
        c.rubbed(10.1);
        run(&mut c, 10.1, PET_LINGER + 0.1, Some((900.0, 600.0)));
        assert!(matches!(c.act, Act::Play | Act::Run));
    }

    #[test]
    fn gets_tired_and_stops_where_the_pointer_left() {
        let mut c = cat(1.0);
        c.poked(0.0);
        // the pointer keeps running off: after a while it gives up and naps
        let mut t = 0.0;
        for i in 0..200 {
            let p = if i % 2 == 0 { (100.0, 900.0) } else { (1800.0, 200.0) };
            t = run(&mut c, t, 0.5, Some(p));
        }
        assert_eq!(c.act, Act::Sleep);
        // and it stops chasing if the pointer leaves the screen
        c.poked(t);
        run(&mut c, t, 0.1, None);
        assert_eq!(c.act, Act::Sleep);
    }

    #[test]
    fn frames_stay_in_range() {
        let mut c = cat(1.0);
        for act in [Act::Sleep, Act::Run, Act::Play, Act::Pet] {
            c.act = act;
            for i in 0..100 {
                assert!(c.frame(i as f64 * 0.037) < 5);
            }
        }
    }

    #[test]
    fn sprites_load_and_scale() {
        let s = Sprites::new(130);
        assert_eq!(s.frames.iter().map(Vec::len).collect::<Vec<_>>(), vec![5; 4]);
        assert_eq!((s.frames[0][0].width(), s.frames[0][0].height()), (130, 105));
        let (x0, _, x1, _) = s.body(Act::Play, false);
        assert!(x1 * CANVAS.0 < PAW.0, "the pointer sits past the cat");
        let (l0, _, l1, _) = s.body(Act::Play, true);
        assert!((l0 - (1.0 - x1)).abs() < 1e-4 && (l1 - (1.0 - x0)).abs() < 1e-4);
    }
}
