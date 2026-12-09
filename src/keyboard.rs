//! The critters' keyboard, drawn in code between a critter's body and its paws (behind the whole
//! traced bongo cat, along its slanted lower edge). On each key press the paw that comes down
//! lights a key or two where it lands; they stay lit, a pixel lower, until the paw lifts.
//!
//! Geometry is in the art's units (every frame is 200 x 126), scaled to the frame's pixels.

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::art::Paw;
use crate::draw::Rgba;

/// A keyboard: a slab whose top edge runs from (x0, top0) at `slope`, `depth` deep
#[derive(Clone, Copy, Debug)]
pub struct Board {
    x0: f32,
    x1: f32,
    top0: f32,
    slope: f32,
    depth: f32,
}

impl Board {
    fn top(&self, x: f32) -> f32 {
        self.top0 + self.slope * (x - self.x0)
    }
}

pub fn board(kind: &str) -> Board {
    match kind {
        // just under the cat's lower edge, which runs y = 70 + 0.229 (x - 20)
        "bongo" => Board { x0: 12.0, x1: 182.0, top0: 70.0 + 0.229 * (12.0 - 20.0) + 4.0, slope: 0.229, depth: 14.0 },
        // in front of the body, under the paws
        _ => Board { x0: 40.0, x1: 160.0, top0: 98.0, slope: 0.0, depth: 23.0 },
    }
}

/// How far a paw that is down covers the keyboard: half its width, and how far below the
/// board's top edge its bottom reaches
fn paw_reach(kind: &str) -> (f32, f32) {
    match kind {
        // the body around the paw comes down with it
        "bongo" => (21.0, 12.5),
        _ => (15.0, 11.5),
    }
}

/// Where the paw that is down lands, along x
fn impact(kind: &str, paw: Paw) -> Option<f32> {
    match (kind, paw) {
        (_, Paw::Rest) => None,
        ("bongo", Paw::Left) => Some(138.0),
        ("bongo", Paw::Right) => Some(30.0),
        (_, Paw::Left) => Some(70.0),
        (_, Paw::Right) => Some(130.0),
    }
}

pub struct Colours {
    pub slab: Rgba,
    pub keys: Rgba,
    pub lit: Rgba,
    pub outline: Rgba,
}

/// One key: column and row
type Key = (usize, usize);

struct Layout {
    rows: usize,
    cols: usize,
    /// key pitch and the key's own size, in units
    pitch: f32,
    row_h: f32,
    gap: f32,
    pad: f32,
}

/// Fewer rows when the keyboard is small on screen; `k` is pixels per unit
fn layout(b: &Board, k: f32) -> Layout {
    let lip = b.depth * 0.14;
    let pad = 2.2;
    let face = b.depth - lip - 2.0 * pad;
    let rows = if face * k >= 13.0 {
        3
    } else if face * k >= 7.0 {
        2
    } else {
        1
    };
    let gap = (1.4_f32).max(1.0 / k);
    let row_h = face / rows as f32;
    let pitch = (row_h * 1.6).max(11.0);
    let cols = (((b.x1 - b.x0 - 2.0 * pad) / pitch).floor() as usize).max(4);
    let pitch = (b.x1 - b.x0 - 2.0 * pad) / cols as f32;
    Layout { rows, cols, pitch, row_h, gap, pad }
}

/// How far beside the paw a lit key may be
const SPLASH: f32 = 10.0;

/// The keys the paw lights for press number `stroke`: one, sometimes two, where it lands. Only
/// keys that show are picked: just beside the paw, or in front of it where it doesn't reach.
fn lit_keys(kind: &str, paw: Paw, stroke: u32, b: &Board, l: &Layout) -> Vec<Key> {
    let Some(x) = impact(kind, paw) else { return vec![] };
    let (half, below) = paw_reach(kind);
    let near: Vec<Key> = (0..l.cols)
        .flat_map(|c| (0..l.rows).map(move |r| (c, r)))
        .filter(|&(c, r)| {
            let d = (b.x0 + l.pad + (c as f32 + 0.5) * l.pitch - x).abs();
            let in_front = l.pad + r as f32 * l.row_h + l.gap >= below;
            (d > half && d <= half + SPLASH) || (d <= half && in_front)
        })
        .collect();
    if near.is_empty() {
        return vec![];
    }
    // a cheap hash, so the same press always lights the same keys
    let h = stroke.wrapping_mul(2_654_435_761).rotate_left(13) ^ (kind.len() as u32).wrapping_mul(97);
    let mut out = vec![near[h as usize % near.len()]];
    if h.is_multiple_of(3) {
        let second = near[(h / 7) as usize % near.len()];
        if second != out[0] {
            out.push(second);
        }
    }
    out
}

/// Draws the keyboard for a frame whose top-left is at (ox, oy) and that is `width` pixels wide
#[allow(clippy::too_many_arguments)]
pub fn draw(pm: &mut Pixmap, kind: &str, paw: Paw, stroke: u32, ox: f32, oy: f32, width: f32, col: &Colours) {
    let b = board(kind);
    let k = width / 200.0;
    let l = layout(&b, k);
    let lit = lit_keys(kind, paw, stroke, &b, &l);
    let at = |x: f32, y: f32| (ox + x * k, oy + y * k);
    let quad = |x0: f32, x1: f32, dy0: f32, dy1: f32| {
        let mut pb = PathBuilder::new();
        let p = [at(x0, b.top(x0) + dy0), at(x1, b.top(x1) + dy0), at(x1, b.top(x1) + dy1), at(x0, b.top(x0) + dy1)];
        pb.move_to(p[0].0, p[0].1);
        for q in &p[1..] {
            pb.line_to(q.0, q.1);
        }
        pb.close();
        pb.finish()
    };
    let paint = |c: Rgba| {
        let mut p = Paint::default();
        p.set_color_rgba8(c.0, c.1, c.2, c.3);
        p.anti_alias = true;
        p
    };

    // the slab, its front lip a shade darker, and the outline in the art's ink
    let lip = b.depth * 0.14;
    if let Some(p) = quad(b.x0, b.x1, 0.0, b.depth) {
        pm.fill_path(&p, &paint(col.slab), FillRule::Winding, Transform::identity(), None);
    }
    if let Some(p) = quad(b.x0, b.x1, b.depth - lip, b.depth) {
        pm.fill_path(&p, &paint(shade(col.slab, 0.7)), FillRule::Winding, Transform::identity(), None);
    }
    if let Some(p) = quad(b.x0, b.x1, 0.0, b.depth) {
        let stroke = Stroke { width: (2.6 * k).max(1.0), line_join: tiny_skia::LineJoin::Round, ..Default::default() };
        pm.stroke_path(&p, &paint(col.outline), &stroke, Transform::identity(), None);
    }

    // the keys: rows of parallelograms on the slab's face
    let key_w = l.pitch - l.gap;
    let key_h = l.row_h - l.gap;
    for r in 0..l.rows {
        for c in 0..l.cols {
            let on = lit.contains(&(c, r));
            let x = b.x0 + l.pad + c as f32 * l.pitch + l.gap / 2.0;
            // a pressed key sits a pixel lower
            let down = if on { 1.0 / k } else { 0.0 };
            let dy = l.pad + r as f32 * l.row_h + l.gap / 2.0 + down;
            if let Some(p) = quad(x, x + key_w, dy, dy + key_h) {
                pm.fill_path(&p, &paint(if on { col.lit } else { col.keys }), FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

/// The colour darkened (f < 1) or lightened (f > 1)
pub fn shade(c: Rgba, f: f32) -> Rgba {
    let ch = |v: u8| if f <= 1.0 { (v as f32 * f) as u8 } else { (v as f32 + (255.0 - v as f32) * (f - 1.0)).min(255.0) as u8 };
    Rgba(ch(c.0), ch(c.1), ch(c.2), c.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paw_lights_keys_where_it_lands() {
        for kind in ["bongo", "cat"] {
            let b = board(kind);
            let l = layout(&b, 1.0);
            assert_eq!(l.rows, if kind == "bongo" { 2 } else { 3 });
            assert!(lit_keys(kind, Paw::Rest, 5, &b, &l).is_empty());
            for stroke in 0..50 {
                for paw in [Paw::Left, Paw::Right] {
                    let keys = lit_keys(kind, paw, stroke, &b, &l);
                    assert!(!keys.is_empty());
                    let x = impact(kind, paw).unwrap();
                    for (c, _) in keys {
                        let kx = b.x0 + l.pad + (c as f32 + 0.5) * l.pitch;
                        assert!((kx - x).abs() <= paw_reach(kind).0 + SPLASH, "{kind} {paw:?}: key at {kx}, paw at {x}");
                    }
                }
            }
        }
        // small in the bar: a single row
        assert_eq!(layout(&board("cat"), 0.2).rows, 1);
    }

    #[test]
    fn the_bongo_board_fits_the_frame() {
        let b = board("bongo");
        assert!(b.top(b.x1) + b.depth <= 126.0);
        assert!(b.top(b.x0) > 70.0 + 0.229 * (b.x0 - 20.0));
    }
}
