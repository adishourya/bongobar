//! A floating critter: its own small overlay surface, placed by margins from the output's
//! top-left. Drag the body to move it, drag the bottom-right corner to resize it; hovering shows
//! add, dock and remove buttons along the top.

use crate::art::{self, Paw};
use crate::bar::Ctx;
use crate::draw::{self, Rgba};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FHit {
    Body,
    Add,
    Dock,
    Remove,
    Resize,
}

/// Size of the resize grip in the bottom-right corner
const GRIP: f32 = 18.0;

/// The buttons along the top: (what, centre x, centre y, radius), for a critter `w` wide
fn buttons(w: f32) -> [(FHit, f32, f32, f32); 3] {
    let r = ((w - 12.0) / 6.0 - 1.0).clamp(7.0, 11.0);
    let y = 6.0 + r;
    let mut x = w - 6.0 - r;
    let mut out = [(FHit::Remove, 0.0, 0.0, 0.0); 3];
    for (i, h) in [FHit::Remove, FHit::Dock, FHit::Add].into_iter().enumerate() {
        out[i] = (h, x, y, r);
        x -= 2.0 * r + 3.0;
    }
    out
}

/// What is under (x, y) on a critter `w` x `h` (logical) whose controls show while hovered
pub fn hit(w: f32, h: f32, x: f32, y: f32, hovered: bool) -> Option<FHit> {
    if x < 0.0 || y < 0.0 || x >= w || y >= h {
        return None;
    }
    if hovered {
        for (what, cx, cy, r) in buttons(w) {
            if (x - cx).powi(2) + (y - cy).powi(2) <= (r + 2.0).powi(2) {
                return Some(what);
            }
        }
    }
    if x >= w - GRIP && y >= h - GRIP {
        return Some(FHit::Resize);
    }
    Some(FHit::Body)
}

pub fn draw(c: &mut Ctx, kind: &str, paw: Paw, w: f32, h: f32, hover: Option<FHit>) {
    draw::clear(c.pm, Rgba(0, 0, 0, 0));
    let pw = (w * c.s).round() as u32;
    if let Some(frame) = c.art.frame(kind, paw, pw) {
        art::blit(c.pm, frame, 0, 0);
    }
    let Some(hover) = hover else { return };
    let t = c.theme;
    for (what, cx, cy, r) in buttons(w) {
        let bg = if hover == what { t.pill_hi } else { t.pill };
        c.circle(cx, cy, r, bg);
        let k = r * 0.42;
        let s = c.s;
        let mut pb = tiny_skia::PathBuilder::new();
        match what {
            FHit::Add => {
                pb.move_to((cx - k) * s, cy * s);
                pb.line_to((cx + k) * s, cy * s);
                pb.move_to(cx * s, (cy - k) * s);
                pb.line_to(cx * s, (cy + k) * s);
            }
            FHit::Remove => {
                let k = k * 0.85;
                pb.move_to((cx - k) * s, (cy - k) * s);
                pb.line_to((cx + k) * s, (cy + k) * s);
                pb.move_to((cx + k) * s, (cy - k) * s);
                pb.line_to((cx - k) * s, (cy + k) * s);
            }
            _ => {
                // dock: a chevron going up into a line (back to the bar)
                pb.move_to((cx - k) * s, (cy - k) * s);
                pb.line_to((cx + k) * s, (cy - k) * s);
                pb.move_to((cx - k) * s, (cy + k * 0.6) * s);
                pb.line_to(cx * s, (cy - k * 0.3) * s);
                pb.line_to((cx + k) * s, (cy + k * 0.6) * s);
            }
        }
        draw::stroke_path(c.pm, pb, 1.6 * s, t.fg);
    }
    // the resize grip: two short diagonals in the corner
    let s = c.s;
    let col = if hover == FHit::Resize { t.fg } else { t.fg_faint };
    let mut pb = tiny_skia::PathBuilder::new();
    for d in [5.0, 10.0] {
        pb.move_to((w - 3.0) * s, (h - 3.0 - d) * s);
        pb.line_to((w - 3.0 - d) * s, (h - 3.0) * s);
    }
    draw::stroke_path(c.pm, pb, 1.6 * s, col);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_only_when_hovered() {
        let (w, h) = (120.0, 120.0 * art::ASPECT);
        let [(_, cx, cy, _), ..] = buttons(w);
        assert_eq!(hit(w, h, cx, cy, true), Some(FHit::Remove));
        assert_eq!(hit(w, h, cx, cy, false), Some(FHit::Body));
        assert_eq!(hit(w, h, w - 2.0, h - 2.0, false), Some(FHit::Resize));
        assert_eq!(hit(w, h, w + 1.0, 0.0, true), None);
    }

    #[test]
    fn buttons_fit_the_smallest_critter() {
        let b = buttons(crate::critters::MIN_SIZE as f32);
        let leftmost = b[2].1 - b[2].3;
        assert!(leftmost >= 0.0, "{leftmost}");
    }
}
