//! CPU drawing: a tiny-skia pixmap for shapes, fontdue for text, and the copy into a wl_shm
//! buffer. Nothing here touches the GPU, which is the point: no EGL means the NVIDIA driver is
//! never loaded into this process.

use std::collections::HashMap;

use fontdue::{Font, FontSettings, Metrics};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, PremultipliedColorU8, Rect, Transform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const fn hex(v: u32) -> Self {
        Rgba((v >> 16) as u8, (v >> 8) as u8, v as u8, 0xff)
    }

    fn paint(self) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(self.0, self.1, self.2, self.3));
        p.anti_alias = true;
        p
    }
}

/// Rasterised glyphs, keyed by character and pixel size (in 1/64 px, so sizes hash exactly).
pub struct Text {
    font: Font,
    cache: HashMap<(char, u32), (Metrics, Vec<u8>)>,
}

impl Text {
    pub fn load(path: &str) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let font = Font::from_bytes(bytes, FontSettings::default()).map_err(|e| format!("{path}: {e}"))?;
        Ok(Text { font, cache: HashMap::new() })
    }

    fn glyph(&mut self, c: char, px: f32) -> &(Metrics, Vec<u8>) {
        let key = (c, (px * 64.0) as u32);
        let font = &self.font;
        self.cache.entry(key).or_insert_with(|| font.rasterize(c, px))
    }

    /// Width of `s` at `px`, in pixels.
    pub fn width(&mut self, s: &str, px: f32) -> f32 {
        s.chars().map(|c| self.glyph(c, px).0.advance_width).sum()
    }

    /// The ascent at `px`, to place a baseline so text sits centred in a box.
    pub fn ascent(&self, px: f32) -> f32 {
        self.font.horizontal_line_metrics(px).map_or(px * 0.8, |m| m.ascent)
    }

    pub fn descent(&self, px: f32) -> f32 {
        self.font.horizontal_line_metrics(px).map_or(-px * 0.2, |m| m.descent)
    }

    /// Draws `s` with its left edge at `x` and its baseline at `baseline`; returns the end x.
    pub fn draw(&mut self, pm: &mut Pixmap, s: &str, x: f32, baseline: f32, px: f32, col: Rgba) -> f32 {
        let mut pen = x;
        for c in s.chars() {
            let (m, bitmap) = self.glyph(c, px);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
            blend_mask(pm, gx, gy, m.width, m.height, bitmap, col);
            let m = *m;
            pen += m.advance_width;
        }
        pen
    }

    /// Breaks `s` into lines no wider than `max_w` at `px`, at most `max_lines` (the last one
    /// ending in an ellipsis if text was cut). Words longer than a line are broken by character.
    pub fn wrap(&mut self, s: &str, px: f32, max_w: f32, max_lines: usize) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        'paras: for para in s.split('\n') {
            let mut line = String::new();
            for word in para.split_whitespace() {
                let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if self.width(&candidate, px) <= max_w {
                    line = candidate;
                    continue;
                }
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    if lines.len() >= max_lines {
                        break 'paras;
                    }
                }
                // the word alone may still be too wide: break it by character
                let mut piece = String::new();
                for c in word.chars() {
                    piece.push(c);
                    if self.width(&piece, px) > max_w && piece.chars().count() > 1 {
                        piece.pop();
                        lines.push(std::mem::take(&mut piece));
                        piece.push(c);
                        if lines.len() >= max_lines {
                            break 'paras;
                        }
                    }
                }
                line = piece;
            }
            if !line.is_empty() {
                lines.push(line);
            }
            if lines.len() >= max_lines {
                break;
            }
        }
        let full: usize = s.split_whitespace().map(|w| w.chars().count()).sum();
        let shown: usize = lines.iter().map(|l| l.split_whitespace().map(|w| w.chars().count()).sum::<usize>()).sum();
        if shown < full
            && let Some(last) = lines.last_mut() {
                while !last.is_empty() && self.width(&format!("{last}…"), px) > max_w {
                    last.pop();
                }
                last.push('…');
            }
        lines
    }

    /// Cuts `s` to fit `max_w`, with an ellipsis if anything was cut.
    pub fn ellipsize(&mut self, s: &str, px: f32, max_w: f32) -> String {
        if self.width(s, px) <= max_w {
            return s.to_string();
        }
        let mut out: String = s.to_string();
        while !out.is_empty() && self.width(&format!("{out}…"), px) > max_w {
            out.pop();
        }
        out.push('…');
        out
    }

    /// Draws `s` centred vertically in the band [top, top + h].
    pub fn draw_centred_v(&mut self, pm: &mut Pixmap, s: &str, x: f32, top: f32, h: f32, px: f32, col: Rgba) -> f32 {
        let (a, d) = (self.ascent(px), self.descent(px));
        let baseline = top + (h + a + d) / 2.0;
        self.draw(pm, s, x, baseline.round(), px, col)
    }
}

/// Blends an 8-bit coverage mask of colour `col` onto the pixmap at (x, y).
pub fn blend_mask(pm: &mut Pixmap, x: i32, y: i32, w: usize, h: usize, mask: &[u8], col: Rgba) {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let pixels = pm.pixels_mut();
    for row in 0..h as i32 {
        let py = y + row;
        if py < 0 || py >= ph {
            continue;
        }
        for colx in 0..w as i32 {
            let px = x + colx;
            if px < 0 || px >= pw {
                continue;
            }
            let cov = mask[(row as usize) * w + colx as usize] as u32;
            if cov == 0 {
                continue;
            }
            let a = cov * col.3 as u32 / 255;
            let dst = &mut pixels[(py * pw + px) as usize];
            let inv = 255 - a;
            // premultiplied source over premultiplied destination
            let r = (col.0 as u32 * a + dst.red() as u32 * inv) / 255;
            let g = (col.1 as u32 * a + dst.green() as u32 * inv) / 255;
            let b = (col.2 as u32 * a + dst.blue() as u32 * inv) / 255;
            let al = a + dst.alpha() as u32 * inv / 255;
            *dst = PremultipliedColorU8::from_rgba(r as u8, g as u8, b as u8, al.min(255) as u8)
                .unwrap_or(*dst);
        }
    }
}

/// Makes everything drawn so far `opacity` as solid
pub fn fade(pm: &mut Pixmap, opacity: f32) {
    let k = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    for p in pm.pixels_mut() {
        let m = |v: u8| (v as u32 * k / 255) as u8;
        *p = PremultipliedColorU8::from_rgba(m(p.red()), m(p.green()), m(p.blue()), m(p.alpha())).unwrap_or(*p);
    }
}

pub fn clear(pm: &mut Pixmap, col: Rgba) {
    pm.fill(Color::from_rgba8(col.0, col.1, col.2, col.3));
}

pub fn rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, col: Rgba) {
    if let Some(r) = Rect::from_xywh(x, y, w, h) {
        pm.fill_rect(r, &col.paint(), Transform::identity(), None);
    }
}

pub fn rounded(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, col: Rgba) {
    if let Some(path) = rounded_path(x, y, w, h, r).finish() {
        pm.fill_path(&path, &col.paint(), FillRule::Winding, Transform::identity(), None);
    }
}

/// The outline of a rounded rectangle, `width` thick, drawn inside (x, y, w, h)
pub fn rounded_ring(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, col: Rgba) {
    let i = (width / 2.0).min(w / 2.0).min(h / 2.0);
    if let Some(path) = rounded_path(x + i, y + i, w - 2.0 * i, h - 2.0 * i, (r - i).max(0.0)).finish() {
        let stroke = tiny_skia::Stroke { width, ..Default::default() };
        pm.stroke_path(&path, &col.paint(), &stroke, Transform::identity(), None);
    }
}

fn rounded_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> PathBuilder {
    corners_path(x, y, w, h, r, [true; 4])
}

/// A rectangle with only some corners rounded: [top-left, top-right, bottom-right, bottom-left]
fn corners_path(x: f32, y: f32, w: f32, h: f32, r: f32, round: [bool; 4]) -> PathBuilder {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let [tl, tr, br, bl] = round.map(|on| if on { r } else { 0.0 });
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    pb.quad_to(x + w, y, x + w, y + tr);
    pb.line_to(x + w, y + h - br);
    pb.quad_to(x + w, y + h, x + w - br, y + h);
    pb.line_to(x + bl, y + h);
    pb.quad_to(x, y + h, x, y + h - bl);
    pb.line_to(x, y + tl);
    pb.quad_to(x, y, x + tl, y);
    pb.close();
    pb
}

/// A filled rectangle with only the corners in `round` rounded: [top-left, top-right,
/// bottom-right, bottom-left]
pub fn rounded_corners(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, round: [bool; 4], col: Rgba) {
    if let Some(path) = corners_path(x, y, w, h, r, round).finish() {
        pm.fill_path(&path, &col.paint(), FillRule::Winding, Transform::identity(), None);
    }
}

/// Puts `col` in place of what's there, see-through or not
pub fn replace(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, col: Rgba) {
    if let Some(r) = Rect::from_xywh(x, y, w, h) {
        let paint = Paint { blend_mode: tiny_skia::BlendMode::Source, ..col.paint() };
        pm.fill_rect(r, &paint, Transform::identity(), None);
    }
}

/// The corner at (x, y) filled out to a quarter circle that is hollow towards (x + dx, y + dy)
pub fn fillet(pm: &mut Pixmap, x: f32, y: f32, dx: f32, dy: f32, col: Rgba) {
    if let Some(path) = fillet_path(x, y, dx, dy) {
        pm.fill_path(&path, &col.paint(), FillRule::Winding, Transform::identity(), None);
    }
}

/// Clears what a fillet there would fill
pub fn cut_fillet(pm: &mut Pixmap, x: f32, y: f32, dx: f32, dy: f32) {
    if let Some(path) = fillet_path(x, y, dx, dy) {
        let paint = Paint { blend_mode: tiny_skia::BlendMode::DestinationOut, ..Rgba(0, 0, 0, 255).paint() };
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn fillet_path(x: f32, y: f32, dx: f32, dy: f32) -> Option<tiny_skia::Path> {
    const K: f32 = 1.0 - 0.552_284_8; // a cubic's control distance for a quarter circle
    let mut pb = PathBuilder::new();
    // from a pixel inside what it joins: two edges sharing a pixel would show a seam between them
    let (ix, iy) = (x - dx.signum(), y - dy.signum());
    pb.move_to(ix, iy);
    pb.line_to(x + dx, iy);
    pb.line_to(x + dx, y);
    pb.cubic_to(x + dx * K, y, x, y + dy * K, x, y + dy);
    pb.line_to(ix, y + dy);
    pb.close();
    pb.finish()
}

pub fn circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, col: Rgba) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        pm.fill_path(&path, &col.paint(), FillRule::Winding, Transform::identity(), None);
    }
}

pub fn fill_path(pm: &mut Pixmap, pb: PathBuilder, col: Rgba) {
    if let Some(path) = pb.finish() {
        pm.fill_path(&path, &col.paint(), FillRule::Winding, Transform::identity(), None);
    }
}

pub fn stroke_path(pm: &mut Pixmap, pb: PathBuilder, width: f32, col: Rgba) {
    if let Some(path) = pb.finish() {
        let stroke = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
        pm.stroke_path(&path, &col.paint(), &stroke, Transform::identity(), None);
    }
}

/// Copies premultiplied RGBA into a wl_shm ARGB8888 buffer (little-endian BGRA in memory).
pub fn to_shm(pm: &Pixmap, out: &mut [u8]) {
    for (src, dst) in pm.data().as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Square corners are filled to the corner; round ones leave it clear
    #[test]
    fn only_the_round_corners_are_cut() {
        let mut pm = Pixmap::new(40, 40).unwrap();
        fillet(&mut pm, 40.0, 0.0, -20.0, 20.0, Rgba(255, 255, 255, 255));
        let alpha = |x, y| pm.pixel(x, y).unwrap().alpha();
        assert_eq!((alpha(38, 1), alpha(39, 12), alpha(28, 0)), (255, 255, 255), "along both edges");
        assert_eq!((alpha(24, 16), alpha(30, 10), alpha(38, 30)), (0, 0, 0), "hollow outside, and nothing past it");
        pm.fill(tiny_skia::Color::TRANSPARENT);
        rounded_corners(&mut pm, 0.0, 0.0, 40.0, 40.0, 16.0, [true, false, false, true], Rgba(255, 255, 255, 255));
        let alpha = |x: u32, y: u32| pm.pixel(x, y).unwrap().alpha();
        assert_eq!(alpha(0, 0), 0, "top-left round");
        assert_eq!(alpha(0, 39), 0, "bottom-left round");
        assert_eq!(alpha(39, 0), 255, "top-right square");
        assert_eq!(alpha(39, 39), 255, "bottom-right square");
        assert_eq!(alpha(20, 20), 255);
    }
}
