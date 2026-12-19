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
//!
//! Smooth motion: besides the stepped [`Frame`], each gives a [`Pose`], two frames and how far
//! along from one to the other, changing continuously. [`Sprites::draw_pose`] makes the frame in
//! between by morphing: the motion between the two (assets/tabby/flow.bin, made offline by
//! tools/prep_flow.py) moves each frame's pixels part of the way, and the two are blended. Where
//! the motion isn't trusted it is a plain crossfade.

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

/// What a tabby shows at one instant: frame `a` on its way to `b`, `t` of the way (0 is `a`).
/// Both are in the same row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub a: Frame,
    pub b: Frame,
    pub t: f32,
}

impl Pose {
    pub fn still(f: Frame) -> Self {
        Pose { a: f, b: f, t: 0.0 }
    }
}

/// Smoothstep: eases in and out
fn ease(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// A paw going down onto a key takes this long, then stays for the rest of PAW_DOWN
pub const TAP_IN: f64 = 0.035;
/// and comes back up over this
pub const TAP_OUT: f64 = 0.06;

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

    /// Where it is now, moving smoothly: breathing goes 0…4…0 along a sine at the same pace as
    /// the steps (BREATH a frame); a paw eases down onto its key over TAP_IN (a SLAM or BANG
    /// speeding up into the hit), stays, and eases back up over TAP_OUT.
    pub fn pose(&self, now: f64) -> Pose {
        if self.asleep(now) {
            let since = if self.last_press.is_some() { now - self.asleep_from() } else { now };
            let cycle = BREATH * BREATHING.len() as f64;
            let phase = (since.max(0.0) % cycle) / cycle;
            let p = 2.0 * (1.0 - (std::f64::consts::TAU * phase).cos()); // 0 → 4 → 0
            let a = (p.floor() as usize).min(3);
            return Pose { a: (Row::Sleep, a), b: (Row::Sleep, a + 1), t: (p - a as f64).clamp(0.0, 1.0) as f32 };
        }
        let alert = Pose::still((Row::Type, ALERT));
        let Some((f, until)) = self.down else { return alert };
        let dt = now - (until - PAW_DOWN);
        let t = if dt < 0.0 {
            0.0
        } else if dt < TAP_IN {
            let x = dt / TAP_IN;
            if f >= SLAM_LEFT { x * x } else { 1.0 - (1.0 - x) * (1.0 - x) }
        } else if dt < PAW_DOWN {
            1.0
        } else {
            1.0 - ease((dt - PAW_DOWN) / TAP_OUT)
        };
        if t <= 0.0 {
            alert
        } else {
            Pose { a: (Row::Type, ALERT), b: (Row::Type, f), t: t as f32 }
        }
    }

    /// Whether its pose is changing by itself now (breathing, or a paw on its way)
    pub fn moving(&self, now: f64) -> bool {
        self.asleep(now) || self.down.is_some_and(|(_, until)| now < until + TAP_OUT)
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

    /// Its pose now, if petted: through the row and round again, easing from stroke to stroke
    pub fn pose(&self, now: f64) -> Option<Pose> {
        (now < self.until).then(|| {
            let s = (now - self.since).max(0.0) / STROKE;
            let k = s.floor();
            let a = k as usize % 5;
            Pose { a: (Row::Pet, a), b: (Row::Pet, (a + 1) % 5), t: ease(s - k) as f32 }
        })
    }

    pub fn moving(&self, now: f64) -> bool {
        now < self.until
    }
}

/// What one tabby shows: being petted wins over the keyboard
pub fn shown(mood: &Mood, pet: &Pet, now: f64) -> Frame {
    pet.frame(now).unwrap_or_else(|| mood.frame(now))
}

/// The same, moving smoothly
pub fn shown_pose(mood: &Mood, pet: &Pet, now: f64) -> Pose {
    pet.pose(now).unwrap_or_else(|| mood.pose(now))
}

/// The motion between pairs of frames, from tools/prep_flow.py; see its docstring for the layout
static FLOW: &[u8] = include_bytes!("../assets/tabby/flow.bin");
const FLOW_CELL: usize = 10;

/// The grid and canvas sizes in FLOW, and the start of each pair's cells: (row, a, b, offset)
struct FlowIndex {
    gw: usize,
    gh: usize,
    cw: f32,
    pairs: Vec<(u8, u8, u8, usize)>,
}

fn flow_index() -> Option<FlowIndex> {
    let u16_at = |i: usize| FLOW.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    if FLOW.get(..4)? != b"TFLW" || u16_at(4)? != 1 {
        return None;
    }
    let (gw, gh, cw, n) = (u16_at(6)?, u16_at(8)?, u16_at(10)?, u16_at(14)?);
    let mut at = 16;
    let mut pairs = Vec::with_capacity(n);
    for _ in 0..n {
        let h = FLOW.get(at..at + 4)?;
        pairs.push((h[0], h[1], h[2], at + 4));
        at += 4 + gw * gh * FLOW_CELL;
        if at > FLOW.len() {
            return None;
        }
    }
    Some(FlowIndex { gw, gh, cw: cw as f32, pairs })
}

/// The motion of one pair at one size, a cell a pixel: A→B and B→A in pixels (×16), and the
/// confidence
struct Field {
    key: (Row, usize, usize, u32),
    cells: Vec<([i16; 4], u8)>,
}

impl Field {
    /// The pair's motion scaled up to `w`×`h` pixels, for a canvas `w` wide; None without one
    fn make(row: Row, a: usize, b: usize, w: u32, h: u32) -> Option<Field> {
        let ix = flow_index()?;
        let &(_, _, _, off) = ix.pairs.iter().find(|p| (p.0 as usize, p.1 as usize, p.2 as usize) == (row.index(), a, b))?;
        let cell = |gx: usize, gy: usize| -> ([f32; 4], f32) {
            let i = off + (gy.min(ix.gh - 1) * ix.gw + gx.min(ix.gw - 1)) * FLOW_CELL;
            let c = &FLOW[i..i + FLOW_CELL];
            let v = |k: usize| i16::from_le_bytes([c[2 * k], c[2 * k + 1]]) as f32;
            ([v(0), v(1), v(2), v(3)], c[8] as f32)
        };
        let k = w as f32 / ix.cw; // screen px per canvas px
        let g = ix.cw / ix.gw as f32; // canvas px per grid cell
        let mut cells = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let gy = ((y as f32 + 0.5) / k / g - 0.5).max(0.0);
            let (y0, fy) = (gy.floor() as usize, gy.fract());
            for x in 0..w {
                let gx = ((x as f32 + 0.5) / k / g - 0.5).max(0.0);
                let (x0, fx) = (gx.floor() as usize, gx.fract());
                let (q00, c00) = cell(x0, y0);
                let (q10, c10) = cell(x0 + 1, y0);
                let (q01, c01) = cell(x0, y0 + 1);
                let (q11, c11) = cell(x0 + 1, y0 + 1);
                let mix = |a: f32, b: f32, c: f32, d: f32| (a * (1.0 - fx) + b * fx) * (1.0 - fy) + (c * (1.0 - fx) + d * fx) * fy;
                let q = std::array::from_fn(|j| (mix(q00[j], q10[j], q01[j], q11[j]) * k).round().clamp(-32768.0, 32767.0) as i16);
                cells.push((q, mix(c00, c10, c01, c11).round() as u8));
            }
        }
        Some(Field { key: (row, a, b, w), cells })
    }
}

/// A premultiplied RGBA pixmap's colour at (x, y) in 1/16 px (pixel centres on whole pixels),
/// bilinear, transparent outside; channels ×256
#[inline]
fn sample16(px: &[u8], w: i32, h: i32, x16: i32, y16: i32) -> [u32; 4] {
    let (x0, y0) = (x16 >> 4, y16 >> 4);
    let (fx, fy) = ((x16 & 15) as u32, (y16 & 15) as u32);
    let (w00, w10, w01, w11) = ((16 - fx) * (16 - fy), fx * (16 - fy), (16 - fx) * fy, fx * fy);
    let mut out = [0u32; 4];
    if x0 >= 0 && y0 >= 0 && x0 + 1 < w && y0 + 1 < h {
        let i = ((y0 * w + x0) * 4) as usize;
        let j = i + (w * 4) as usize;
        for c in 0..4 {
            out[c] = px[i + c] as u32 * w00 + px[i + 4 + c] as u32 * w10 + px[j + c] as u32 * w01 + px[j + 4 + c] as u32 * w11;
        }
        return out;
    }
    for (dx, dy, wgt) in [(0, 0, w00), (1, 0, w10), (0, 1, w01), (1, 1, w11)] {
        let (xi, yi) = (x0 + dx, y0 + dy);
        if wgt == 0 || xi < 0 || yi < 0 || xi >= w || yi >= h {
            continue;
        }
        let i = ((yi * w + xi) * 4) as usize;
        for c in 0..4 {
            out[c] += px[i + c] as u32 * wgt;
        }
    }
    out
}

/// Copies `src` into `dst` with its top-left at (x, y), replacing what was there
pub fn put(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let sw = src.width() as i32;
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + sw).min(dw), (y + src.height() as i32).min(dh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let n = ((x1 - x0) * 4) as usize;
    for yy in y0..y1 {
        let so = (((yy - y) * sw + (x0 - x)) * 4) as usize;
        let dof = ((yy * dw + x0) * 4) as usize;
        dst.data_mut()[dof..dof + n].copy_from_slice(&src.data()[so..so + n]);
    }
}

/// Draws `src` over `dst` with its top-left at (x, y), unscaled: premultiplied source-over in
/// integers, many times quicker than a general draw_pixmap
fn blit_over(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + sw).min(dw), (y + sh).min(dh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let s = src.data();
    let d = dst.data_mut();
    for yy in y0..y1 {
        let so = (((yy - y) * sw + (x0 - x)) * 4) as usize;
        let dof = ((yy * dw + x0) * 4) as usize;
        let n = ((x1 - x0) * 4) as usize;
        for (sp, dp) in s[so..so + n].chunks_exact(4).zip(d[dof..dof + n].chunks_exact_mut(4)) {
            match sp[3] {
                0 => {}
                255 => dp.copy_from_slice(sp),
                a => {
                    let k = 255 - a as u32;
                    for c in 0..4 {
                        dp[c] = (sp[c] as u32 + (dp[c] as u32 * k + 127) / 255) as u8;
                    }
                }
            }
        }
    }
}


/// The frames at one size. Only the row on screen is held: a row is decoded and scaled when it
/// is taken up (a few milliseconds), and the row before is let go.
pub struct Sprites {
    width: u32,
    height: u32,
    held: Option<(Row, Vec<Pixmap>)>,
    /// The motion of the pair last morphed, at this size
    field: Option<Field>,
    /// Where the frame in between is made
    scratch: Option<Pixmap>,
}

impl Sprites {
    /// Frames `width` physical pixels across the canvas
    pub fn new(width: u32) -> Self {
        let width = width.max(1);
        Sprites { width, height: ((width as f32 * ASPECT).round() as u32).max(1), held: None, field: None, scratch: None }
    }

    /// The canvas's size on screen, physical pixels
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Draws a pose: a keyframe when it is at one, else the frame in between, morphed
    pub fn draw_pose(&mut self, dst: &mut Pixmap, pose: Pose, x: i32, y: i32) {
        if pose.t <= 0.002 || pose.a == pose.b || pose.a.0 != pose.b.0 {
            return self.draw(dst, pose.a, x, y);
        }
        if pose.t >= 0.998 {
            return self.draw(dst, pose.b, x, y);
        }
        if self.morph(pose).is_some() {
            if let Some(s) = self.scratch.as_ref() {
                blit_over(dst, s, x, y);
            }
        }
    }

    /// Makes the frame in between into `scratch`
    fn morph(&mut self, pose: Pose) -> Option<()> {
        let (w, h) = (self.width, self.height);
        let row = pose.a.0;
        // the stored pair runs one way; going the other way is the same with t turned round
        let (a, b, t) = match flow_index().map(|ix| ix.pairs.iter().any(|p| (p.0 as usize, p.1 as usize, p.2 as usize) == (row.index(), pose.b.1, pose.a.1))) {
            Some(true) => (pose.b.1, pose.a.1, 1.0 - pose.t),
            _ => (pose.a.1, pose.b.1, pose.t),
        };
        if self.field.as_ref().is_none_or(|f| f.key != (row, a, b, w)) {
            self.field = Field::make(row, a, b, w, h);
        }
        if self.scratch.as_ref().is_none_or(|s| s.width() != w || s.height() != h) {
            self.scratch = Pixmap::new(w, h);
        }
        self.row(row);
        let frames = self.held.as_ref().map(|(_, f)| f)?;
        let (fa, fb) = (frames.get(a)?.data(), frames.get(b)?.data());
        let field = self.field.as_ref();
        let out = self.scratch.as_mut()?.data_mut();
        let (wi, hi) = (w as i32, h as i32);
        let tb = (t * 256.0).round() as u32;
        let ta = 256 - tb;
        for y in 0..hi {
            for x in 0..wi {
                let i = (y * wi + x) as usize;
                let o = i * 4;
                // below ~6% confidence the warp makes no visible difference: crossfade
                let cell = field.map(|f| f.cells[i]).filter(|(_, c)| *c > 16);
                let Some((q, conf)) = cell else {
                    // plain crossfade, in integers; nothing to do where both are clear
                    if fa[o + 3] == 0 && fb[o + 3] == 0 {
                        out[o..o + 4].fill(0);
                    } else {
                        for c in 0..4 {
                            out[o + c] = ((fa[o + c] as u32 * ta + fb[o + c] as u32 * tb + 128) >> 8) as u8;
                        }
                    }
                    continue;
                };
                // clear in both, and nothing moving in from more than a pixel away: stays clear
                if fa[o + 3] == 0 && fb[o + 3] == 0 && q.iter().all(|v| v.unsigned_abs() < 16) {
                    out[o..o + 4].fill(0);
                    continue;
                }
                // fixed point: positions in 1/16 px (the flow's own unit), weights out of 256
                let (x16, y16) = (x * 16, y * 16);
                let (ti, ui) = (tb as i32, ta as i32);
                let pa = sample16(fa, wi, hi, x16 - ((ti * q[0] as i32) >> 8), y16 - ((ti * q[1] as i32) >> 8));
                let pb = sample16(fb, wi, hi, x16 - ((ui * q[2] as i32) >> 8), y16 - ((ui * q[3] as i32) >> 8));
                let k = conf as i32 + 1;
                let mut px = [0i32; 4];
                for c in 0..4 {
                    let cross = (fa[o + c] as i32 * ui + fb[o + c] as i32 * ti) >> 8;
                    let warped = (pa[c] as i32 * ui + pb[c] as i32 * ti) >> 16;
                    px[c] = cross + (((warped - cross) * k) >> 8);
                }
                let alpha = px[3].clamp(0, 255);
                out[o + 3] = alpha as u8;
                for c in 0..3 {
                    out[o + c] = px[c].clamp(0, alpha) as u8;
                }
            }
        }
        Some(())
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
            blit_over(dst, f, x, y);
        }
    }
}

/// Every pair it blends between, `steps` in-betweens across, one pair a line, each frame `width`
/// wide: for checking the morphs by eye (`bongobar --tabby-sheet out.png`)
pub fn contact_sheet(width: u32, steps: usize) -> Option<Pixmap> {
    let mut pairs: Vec<(Row, usize, usize)> = (0..4).map(|i| (Row::Sleep, i, i + 1)).collect();
    pairs.extend((0..5).map(|i| (Row::Pet, i, (i + 1) % 5)));
    pairs.extend((1..5).map(|i| (Row::Type, ALERT, i)));
    let mut sp = Sprites::new(width);
    let cols = steps.max(2);
    let mut sheet = Pixmap::new(width * cols as u32, sp.height * pairs.len() as u32)?;
    sheet.fill(tiny_skia::Color::from_rgba8(40, 40, 46, 255));
    for (r, &(row, a, b)) in pairs.iter().enumerate() {
        for c in 0..cols {
            let t = c as f32 / (cols - 1) as f32;
            sp.draw_pose(&mut sheet, Pose { a: (row, a), b: (row, b), t }, (c as u32 * width) as i32, (r as u32 * sp.height) as i32);
        }
    }
    Some(sheet)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breathing_is_continuous_and_spans_the_row() {
        let m = Mood::new(25, 20.0);
        let pos = |p: Pose| p.a.1 as f32 + p.t;
        let mut prev = pos(m.pose(0.0));
        assert_eq!(prev, 0.0);
        let mut top: f32 = 0.0;
        for i in 1..=5600 {
            let p = m.pose(i as f64 * 0.001);
            assert_eq!(p.a.0, Row::Sleep);
            assert!((0.0..=1.0).contains(&p.t));
            let now = pos(p);
            assert!((now - prev).abs() < 0.02, "no jumps at 1 ms steps: {prev} -> {now}");
            top = top.max(now);
            prev = now;
        }
        assert!(top > 3.99, "reaches the last frame");
        assert!(prev < 0.01, "and comes back in one cycle");
    }

    #[test]
    fn a_tap_eases_down_holds_and_comes_back() {
        let mut m = Mood::new(25, 20.0);
        m.press(1.0, 10);
        let t = |s: f64| m.pose(1.0 + s);
        assert_eq!(t(0.0).t, 0.0);
        assert!(t(TAP_IN / 2.0).t > 0.5, "taps ease out: fast first");
        assert_eq!(t(TAP_IN).b, (Row::Type, TAP_LEFT));
        assert_eq!(t(TAP_IN + 0.01).t, 1.0);
        assert_eq!(t(PAW_DOWN).t, 1.0);
        assert!(t(PAW_DOWN + TAP_OUT / 2.0).t > 0.0 && t(PAW_DOWN + TAP_OUT / 2.0).t < 1.0);
        assert_eq!(t(PAW_DOWN + TAP_OUT), Pose::still((Row::Type, ALERT)));
        assert!(m.moving(1.0 + PAW_DOWN));
        assert!(!m.moving(1.0 + PAW_DOWN + TAP_OUT + 0.01));
        // a slam speeds up into the hit
        m.press(2.0, 80);
        assert!(m.pose(2.0 + TAP_IN / 2.0).t < 0.5);
    }

    #[test]
    fn petting_eases_round_the_row() {
        let mut p = Pet::default();
        p.motion(0.0, (0.0, 0.0));
        assert!(p.motion(0.1, (200.0, 0.0)));
        let at = |s: f64| p.pose(0.1 + s).expect("petted");
        assert_eq!(at(0.0), Pose { a: (Row::Pet, 0), b: (Row::Pet, 1), t: 0.0 });
        assert!((at(STROKE / 2.0).t - 0.5).abs() < 1e-6);
        assert_eq!(at(STROKE * 4.5).a, (Row::Pet, 4));
        assert_eq!(at(STROKE * 4.5).b, (Row::Pet, 0), "round again");
        assert!(p.pose(0.1 + PET_LINGER).is_none());
    }

    #[test]
    fn in_betweens_draw_without_motion_data_too() {
        let sheet = contact_sheet(60, 3).expect("sheet");
        assert!(sheet.data().chunks(4).any(|px| px[0] > 150), "the art is drawn");
    }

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

#[cfg(test)]
mod bench {
    use super::*;

    /// `cargo test --release bench_morph -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_morph() {
        let mut sp = Sprites::new(220);
        let mut dst = Pixmap::new(260, 260).expect("pixmap");
        let n = 600;
        let t0 = std::time::Instant::now();
        for i in 0..n {
            let t = (i % 97) as f32 / 97.0 * 0.9 + 0.05;
            sp.draw_pose(&mut dst, Pose { a: (Row::Sleep, 1), b: (Row::Sleep, 2), t }, 0, 0);
        }
        let per = t0.elapsed().as_secs_f64() / n as f64 * 1000.0;
        println!("morph 220 px: {per:.3} ms a frame");
        let t0 = std::time::Instant::now();
        for _ in 0..n {
            sp.draw_pose(&mut dst, Pose::still((Row::Pet, 1)), 0, 0);
        }
        println!("still 220 px: {:.3} ms a frame", t0.elapsed().as_secs_f64() / n as f64 * 1000.0);
    }
}
