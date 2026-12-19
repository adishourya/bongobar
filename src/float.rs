//! A floating tabby: its own small overlay surface, placed by margins from the output's top-left.
//! Drag the body to move it, drag the bottom-right corner to resize it; hovering shows switch
//! sounds on/off, dock and remove buttons along the top.

use crate::bar::Ctx;
use crate::draw::{self, Rgba};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FHit {
    Body,
    /// Switch sounds on or off
    Sound,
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
    for (i, h) in [FHit::Remove, FHit::Dock, FHit::Sound].into_iter().enumerate() {
        out[i] = (h, x, y, r);
        x -= 2.0 * r + 3.0;
    }
    out
}

/// Where a button sits on a critter `w` wide: (centre x, centre y, radius)
pub fn button(w: f32, what: FHit) -> Option<(f32, f32, f32)> {
    buttons(w).into_iter().find(|b| b.0 == what).map(|(_, x, y, r)| (x, y, r))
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

pub fn draw(c: &mut Ctx, pose: crate::tabby::Pose, w: f32, h: f32, hover: Option<FHit>, sound_on: bool) {
    draw::clear(c.pm, Rgba(0, 0, 0, 0));
    let pw = (w * c.s).round() as u32;
    c.art.tabby(pw).draw_pose(c.pm, pose, 0, 0);
    let Some(hover) = hover else { return };
    let t = c.theme;
    for (what, cx, cy, r) in buttons(w) {
        let bg = if hover == what { t.pill_hi } else { t.pill };
        c.circle(cx, cy, r, bg);
        let k = r * 0.42;
        let s = c.s;
        let mut pb = tiny_skia::PathBuilder::new();
        match what {
            FHit::Sound => {
                // a speaker, with a sound wave when on and a cross when off
                let x = cx - k * 0.35;
                pb.move_to((x - k * 0.75) * s, (cy - k * 0.35) * s);
                pb.line_to((x - k * 0.3) * s, (cy - k * 0.35) * s);
                pb.line_to((x + k * 0.25) * s, (cy - k * 0.9) * s);
                pb.line_to((x + k * 0.25) * s, (cy + k * 0.9) * s);
                pb.line_to((x - k * 0.3) * s, (cy + k * 0.35) * s);
                pb.line_to((x - k * 0.75) * s, (cy + k * 0.35) * s);
                pb.close();
                let r = x + k * 0.65;
                if sound_on {
                    pb.move_to(r * s, (cy - k * 0.55) * s);
                    pb.quad_to((r + k * 0.5) * s, cy * s, r * s, (cy + k * 0.55) * s);
                    pb.move_to((r + k * 0.35) * s, (cy - k * 0.95) * s);
                    pb.quad_to((r + k * 1.15) * s, cy * s, (r + k * 0.35) * s, (cy + k * 0.95) * s);
                } else {
                    let d = k * 0.4;
                    pb.move_to(r * s, (cy - d) * s);
                    pb.line_to((r + 2.0 * d) * s, (cy + d) * s);
                    pb.move_to((r + 2.0 * d) * s, (cy - d) * s);
                    pb.line_to(r * s, (cy + d) * s);
                }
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
        let (w, h) = (120.0, 120.0 * crate::tabby::ASPECT);
        let [(_, cx, cy, _), ..] = buttons(w);
        assert_eq!(hit(w, h, cx, cy, true), Some(FHit::Remove));
        assert_eq!(hit(w, h, cx, cy, false), Some(FHit::Body));
        assert_eq!(hit(w, h, w - 2.0, h - 2.0, false), Some(FHit::Resize));
        assert_eq!(hit(w, h, w + 1.0, 0.0, true), None);
    }

    /// The hover buttons, sound on then off, to look at:
    /// `BUTTONS_PNG=out.png cargo test --release button_sheet -- --ignored`
    #[test]
    #[ignore]
    fn button_sheet() {
        let theme = crate::theme::Theme::default();
        let font = crate::theme::font_path(&theme.font).expect("font");
        let mut text = crate::draw::Text::load(&font).expect("font");
        let mut art = crate::art::Art::new(None);
        let (w, s) = (160.0_f32, 2.0_f32);
        let h = w * crate::tabby::ASPECT;
        let mut sheet = tiny_skia::Pixmap::new((2.0 * w * s) as u32, (h * s) as u32).unwrap();
        sheet.fill(tiny_skia::Color::from_rgba8(40, 42, 54, 255));
        for (i, on) in [true, false].into_iter().enumerate() {
            let mut pm = tiny_skia::Pixmap::new((w * s) as u32, (h * s) as u32).unwrap();
            let mut c = Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
            let pose = crate::tabby::Pose::still((crate::tabby::Row::Type, 0));
            draw(&mut c, pose, w, h, Some(FHit::Sound), on);
            sheet.draw_pixmap((i as f32 * w * s) as i32, 0, pm.as_ref(), &Default::default(), tiny_skia::Transform::identity(), None);
        }
        sheet.save_png(std::env::var("BUTTONS_PNG").unwrap_or("buttons.png".into())).unwrap();
    }

    #[test]
    fn buttons_fit_the_smallest_critter() {
        let b = buttons(crate::critters::MIN_SIZE as f32);
        let leftmost = b[2].1 - b[2].3;
        assert!(leftmost >= 0.0, "{leftmost}");
    }
}
