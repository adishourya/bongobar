//! The workspaces on the frame: the first display's down its left side, the others' down its right.
//! Each workspace in use is a stretch of a line that runs down the middle of the band, touching its
//! neighbours; an empty one is just the frame. At both ends the line bends round the frame's own
//! corners into the bar, or the far edge's band, filling its whole width and fading out along it: an
//! L, square outside and rounded inside, as the frame is.
//!
//! The line crosses several surfaces (the bar and the frame's edges), so it is worked out in screen
//! coordinates and each surface draws the part that falls on it.

use crate::bar::{Ctx, Hit, Hits, Model};
use crate::draw::Rgba;
use crate::theme::Theme;
use crate::wsanim::{mix_colour, Look, EMPTY};

/// How far the line runs on past a corner, along the bar or the far band
const TAIL: f32 = 100.0;
/// The line's width down the sides, as a part of the band's
const WIDTH: f32 = 0.5;

/// Whether the workspaces are on the frame rather than in the bar
pub fn shown(t: &Theme) -> bool {
    t.frame && t.ws.on_frame
}

/// The frame on a screen `w` by `h`
#[derive(Clone, Copy)]
pub struct Geo {
    w: f32,
    h: f32,
    /// The windows' area, inside the bar and the frame, from here to here down the screen
    top: f32,
    bottom: f32,
    band: f32,
    radius: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Left,
    Right,
}

impl Geo {
    pub fn new(t: &Theme, w: f32, h: f32) -> Self {
        let (bar, band) = (t.height as f32, t.frame_width as f32);
        let (top, bottom) = if t.bottom() { (band, h - bar) } else { (bar, h - band) };
        Geo { w, h, top, bottom, band, radius: t.frame_radius.min((bottom - top) / 2.0) }
    }

    /// The corner's length along the line
    fn arc(&self) -> f32 {
        (self.radius + self.band / 2.0) * std::f32::consts::FRAC_PI_2
    }

    fn straight(&self) -> f32 {
        self.bottom - self.top - 2.0 * self.radius
    }

    fn len(&self) -> f32 {
        2.0 * (TAIL + self.arc()) + self.straight()
    }

    /// The point `p` along the line, from its end at the top to its end at the bottom, and the
    /// direction from there away from the windows
    fn at(&self, side: Side, p: f32) -> ((f32, f32), (f32, f32)) {
        let half = self.len() / 2.0;
        // worked out for the top left quarter, the rest mirrored
        let q = if p > half { self.len() - p } else { p };
        let r = self.radius + self.band / 2.0;
        let (cx, cy) = (self.band + self.radius, self.top + self.radius);
        let ((x, y), (nx, ny)) = if q < TAIL {
            ((cx + TAIL - q, cy - r), (0.0, -1.0))
        } else if q < TAIL + self.arc() {
            let (sin, cos) = ((q - TAIL) / r).sin_cos();
            ((cx - r * sin, cy - r * cos), (-sin, -cos))
        } else {
            ((self.band / 2.0, cy + q - TAIL - self.arc()), (-1.0, 0.0))
        };
        let (y, ny) = if p > half { (self.top + self.bottom - y, -ny) } else { (y, ny) };
        if side == Side::Left { ((x, y), (nx, ny)) } else { ((self.w - x, y), (-nx, ny)) }
    }

    /// The point (x, y) of the screen in the line's terms: how far along it, how far off its middle,
    /// away from the windows, and how far in from the screen's side. None beyond its ends and among
    /// the windows.
    fn locate(&self, side: Side, x: f32, y: f32) -> Option<(f32, f32, f32)> {
        let x = if side == Side::Left { x } else { self.w - x };
        let lower = y > (self.top + self.bottom) / 2.0;
        let y = if lower { self.top + self.bottom - y } else { y };
        let r = self.radius + self.band / 2.0;
        let (dx, dy) = (x - self.band - self.radius, y - self.top - self.radius);
        let (q, off) = match (dx > 0.0, dy < 0.0) {
            (true, true) => (TAIL - dx, -dy - r),
            (true, false) => return None,
            (false, true) => (TAIL + (-dx).atan2(-dy) * r, dx.hypot(dy) - r),
            (false, false) => (TAIL + self.arc() + dy, -dx - r),
        };
        (q >= 0.0).then_some((if lower { self.len() - q } else { q }, off, x))
    }

    /// How the line looks at `p`: how far it reaches from its middle towards the windows, and how
    /// solid it is. Round the corners it widens to the frame's inside edge and fades out. Its other
    /// edge is a straight line down the side of the screen, `margin` in, right into the corners.
    fn stroke(&self, p: f32) -> (f32, f32) {
        let q = p.min(self.len() - p);
        let k = (1.0 - (q - TAIL) / self.arc()).clamp(0.0, 1.0);
        let k = k * k * (3.0 - 2.0 * k);
        let (thin, mid) = (self.band * WIDTH / 2.0, self.band / 2.0);
        (thin + (mid - thin) * k, (q / (TAIL + self.arc())).clamp(0.0, 1.0).powi(4))
    }

    fn margin(&self) -> f32 {
        self.band * (1.0 - WIDTH) / 2.0
    }
}

/// The workspaces down a side: the first display's on the left, the rest on the right
fn ids(t: &Theme, m: &Model, side: Side) -> Vec<i32> {
    let last = m.ws.last(t.ws.shown);
    let mut groups = match m.ws.groups(last) {
        g if t.ws.split.is_some() && !g.is_empty() => g.into_iter(),
        _ => vec![(String::new(), (1..=last).collect())].into_iter(),
    };
    match side {
        Side::Left => groups.next().map(|g| g.1).unwrap_or_default(),
        Side::Right => groups.skip(1).flat_map(|g| g.1).collect(),
    }
}

/// Each workspace's stretch of the line: (workspace, start, end). They share the windows' height
/// evenly; the first and last have the bends at the ends besides.
fn stretches(t: &Theme, m: &Model, g: &Geo, side: Side) -> Vec<(i32, f32, f32)> {
    let ids = ids(t, m, side);
    let n = ids.len();
    let bend = TAIL + g.arc();
    let cut = |i: usize| match i {
        0 => 0.0,
        i if i == n => g.len(),
        // how far down the straight part
        i => bend + ((g.bottom - g.top) * i as f32 / n as f32 - g.radius).clamp(0.0, g.straight()),
    };
    ids.into_iter().enumerate().map(|(i, id)| (id, cut(i), cut(i + 1))).collect()
}

/// Which workspace is where down a side's surface, which starts at `y0` on the screen and is `h`
/// high. The first and last reach its ends.
pub fn hits(t: &Theme, m: &Model, g: &Geo, side: Side, y0: f32, h: f32) -> Hits {
    let all = stretches(t, m, g, side);
    let n = all.len();
    let mut hits = Hits::default();
    if n > 0 {
        hits.items.push((Hit::Workspaces, 0.0, h));
    }
    for (i, (id, a, b)) in all.into_iter().enumerate() {
        let a = if i == 0 { 0.0 } else { g.at(side, a).0.1 - y0 };
        let b = if i + 1 == n { h } else { g.at(side, b).0.1 - y0 };
        hits.items.push((Hit::Workspace(id), a, b));
    }
    hits
}

/// Draws the part of both lines that falls on a surface whose corner is at `origin` on the screen
pub fn draw(c: &mut Ctx, m: &Model, hover: Option<Hit>, g: &Geo, origin: (f32, f32)) {
    let t = c.theme;
    let empty = &t.ws.states[EMPTY];
    // an empty workspace is only the frame; a look that is only a label shows in its colour
    let ink = |l: &Look| {
        if (l.colour, l.label_colour) == (empty.colour, empty.label_colour) {
            Rgba(0, 0, 0, 0)
        } else if l.colour.3 == 0 {
            l.label_colour
        } else {
            l.colour
        }
    };
    for side in [Side::Left, Side::Right] {
        for (id, a, b) in stretches(t, m, g, side) {
            let slot = m.slot(t, id);
            let mut col = mix_colour(ink(&slot.from), ink(&slot.to), slot.t);
            if hover == Some(Hit::Workspace(id)) {
                col = if col.3 == 0 { t.pill_hi } else { mix_colour(col, t.fg, 0.25) };
            }
            if col.3 > 0 {
                stretch(c, g, side, (a, b), origin, col);
            }
        }
    }
}

/// Paints one stretch, pixel by pixel: its width and how solid it is change along it
fn stretch(c: &mut Ctx, g: &Geo, side: Side, (a, b): (f32, f32), (ox, oy): (f32, f32), col: Rgba) {
    if c.dry {
        return;
    }
    let s = c.s;
    let (pw, ph) = (c.pm.width() as i32, c.pm.height() as i32);
    // the part of the surface the line can touch
    let reach = g.band + g.radius + TAIL;
    let (x0, x1) = if side == Side::Left { (0.0, reach) } else { (g.w - reach, g.w) };
    let (x0, x1) = ((((x0 - ox) * s).floor() as i32).clamp(0, pw), (((x1 - ox) * s).ceil() as i32).clamp(0, pw));
    if x1 <= x0 {
        return;
    }
    let mut row = vec![0u8; (x1 - x0) as usize];
    for py in 0..ph {
        let y = (py as f32 + 0.5) / s + oy;
        let mut any = false;
        for (i, m) in row.iter_mut().enumerate() {
            let x = ((x0 + i as i32) as f32 + 0.5) / s + ox;
            *m = match g.locate(side, x, y) {
                Some((p, off, x)) if p >= a && p < b => {
                    let (inner, solid) = g.stroke(p);
                    let cover = ((x - g.margin()).min(off + inner) * s + 0.5).clamp(0.0, 1.0);
                    (cover * solid * 255.0).round() as u8
                }
                _ => 0,
            };
            any |= *m > 0;
        }
        if any {
            crate::draw::blend_mask(c.pm, x0, py, row.len(), 1, &row, col);
        }
    }
}

impl Geo {
    /// Where the frame's `edge`, `w` by `h`, has its corner on the screen
    pub fn origin(&self, edge: crate::theme::Edge, w: f32, h: f32) -> (f32, f32) {
        use crate::theme::Edge;
        // the sides start at the screen's top, or under a bar there
        let side = if self.top > self.h - self.bottom { self.top } else { 0.0 };
        match edge {
            Edge::Left => (0.0, side),
            Edge::Right => (self.w - w, side),
            Edge::Top => (self.band, 0.0),
            Edge::Bottom => (self.band, self.h - h),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn a_side_per_display() {
        let t = Theme::parse("[bar]\nframe = true\nheight = 42\nframe_width = 12").unwrap();
        assert!(shown(&t));
        let homes = (1..=10).map(|i| (i, if i < 6 { "eDP-1" } else { "HDMI-A-1" }.to_string())).collect();
        let mut m = Model { ws: crate::hypr::Workspaces { active: 2, homes, ..Default::default() }, ..Default::default() };
        assert_eq!((ids(&t, &m, Side::Left), ids(&t, &m, Side::Right)), (vec![1, 2, 3, 4, 5], vec![6, 7, 8, 9, 10]));
        let g = Geo::new(&t, 1920.0, 1200.0);
        let h = hits(&t, &m, &g, Side::Right, 42.0, 1158.0);
        assert_eq!((h.at(0.0), h.at(1157.0)), (Some(Hit::Workspace(6)), Some(Hit::Workspace(10))));
        for w in h.items[1..].windows(2) {
            assert_eq!(w[0].2, w[1].1, "no gaps to click between");
        }
        let high = |id| h.span(Hit::Workspace(id)).map(|(a, b)| b - a).unwrap();
        assert!((high(6) - high(7)).abs() < 0.01, "even down the side: {} {}", high(6), high(7));
        // one display: all on the left, nothing to click on the right
        m.ws.homes.clear();
        assert_eq!(ids(&t, &m, Side::Left).len(), 10);
        assert!(hits(&t, &m, &g, Side::Right, 42.0, 1158.0).items.is_empty());
    }

    #[test]
    fn the_line_follows_the_frame() {
        let t = Theme::parse("[bar]\nframe = true\nheight = 42\nframe_width = 12\nframe_radius = 20").unwrap();
        let g = Geo::new(&t, 1920.0, 1200.0);
        let (l, r) = (|p| g.at(Side::Left, p).0, |p| g.at(Side::Right, p).0);
        assert!(close(l(0.0), (32.0 + TAIL, 36.0)), "in the bar's lower edge");
        assert!(close(l(g.len() / 2.0), (6.0, 615.0)), "down the middle of the band");
        assert!(close(l(g.len()), (32.0 + TAIL, 1194.0)), "in the bottom band");
        assert!(close(r(0.0), (1920.0 - 32.0 - TAIL, 36.0)));
        // no jumps anywhere
        for i in 0..(g.len() as i32) {
            let (a, b) = (l(i as f32), l(i as f32 + 1.0));
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 1.01, "at {i}");
        }
        // and back: each point of the line is found on it
        for side in [Side::Left, Side::Right] {
            for p in [5.0, TAIL + 9.0, 400.0, g.len() - TAIL - 9.0, g.len() - 5.0] {
                let ((x, y), _) = g.at(side, p);
                let (q, off, _) = g.locate(side, x, y).unwrap();
                assert!((q - p).abs() < 0.05 && off.abs() < 0.05, "{side:?} {p}: {q} {off}");
            }
        }
        assert_eq!(g.locate(Side::Left, 900.0, 600.0), None, "among the windows");
        // thin and solid down the side; out to the frame's inside edge, and gone, at the ends
        assert_eq!(g.stroke(g.len() / 2.0), (3.0, 1.0));
        assert_eq!(g.stroke(0.0), (6.0, 0.0));
        assert_eq!(g.stroke(g.len()), (6.0, 0.0));
        assert_eq!(g.margin(), 3.0);
    }

    /// The outside of the bend is square: the bar's very corner is painted, not cut round
    #[test]
    fn the_corner_is_an_l() {
        let t = Theme::parse("[bar]\nframe = true\nheight = 42\nframe_width = 12\nframe_radius = 20").unwrap();
        let Some(font) = crate::theme::font_path(&t.font) else { return };
        let mut text = crate::draw::Text::load(&font).unwrap();
        let mut art = crate::art::Art::new(None);
        let mut pm = tiny_skia::Pixmap::new(1920, 42).unwrap();
        let m = Model { ws: crate::hypr::Workspaces { active: 1, ..Default::default() }, ..Default::default() };
        let mut c = Ctx { pm: &mut pm, text: &mut text, s: 1.0, theme: &t, art: &mut art, dry: false };
        draw(&mut c, &m, None, &Geo::new(&t, 1920.0, 1200.0), (0.0, 0.0));
        let a = |x: u32, y: u32| pm.pixel(x, y).unwrap().alpha();
        assert!(a(4, 0) > 40, "the corner: {}", a(4, 0));
        assert!((0..42).all(|y| a(1, y) == 0 && a(4, y) > 0), "a straight edge up the side");
        assert!(a(40, 0) > 0 && a(40, 41) > 0, "the whole height of the bar");
        assert_eq!(a(200, 20), 0, "faded out");
    }
}
