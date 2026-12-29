//! The frame: a band in the bar's colour along the three screen edges the bar isn't on, so the
//! bar and the frame ring the screen, with rounded corners on the inside.
//!
//! Each edge is its own layer surface, reserving its width so windows stay inside. The two edges
//! across the bar's ends are made first: the compositor places them beside the bar, and they run
//! from the bar to the screen's far edge. Each draws the two inside corners: one where it meets
//! the bar, at its end, and one where it meets the far edge's band, that band's width short of its
//! other end. The far edge, made last, fits between them and is
//! only a band. Pointer input goes through all of them.

use smithay_client_toolkit::shell::wlr_layer::Anchor;
use tiny_skia::{PathBuilder, Pixmap};

use crate::draw::{self, Rgba};
use crate::theme::Edge;

/// The frame's edges for a bar on `bar`, in the order to make them, and whether each draws the
/// rounded corners at its ends
pub fn edges(bar: Edge) -> [(Edge, bool); 3] {
    [(Edge::Left, true), (Edge::Right, true), (if bar == Edge::Bottom { Edge::Top } else { Edge::Bottom }, false)]
}

/// The free height of a side `h` high, between the bar and the far edge's band
fn inside(bar: Edge, h: f32, width: f32) -> (f32, f32) {
    if bar == Edge::Bottom { (width, h) } else { (0.0, h - width) }
}

pub fn anchor(edge: Edge) -> Anchor {
    match edge {
        Edge::Top => Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
        Edge::Bottom => Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        Edge::Left => Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM,
        Edge::Right => Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
    }
}

/// The surface's size to ask for: `across` thick, the length left to the compositor
pub fn size(edge: Edge, across: u32) -> (u32, u32) {
    match edge {
        Edge::Top | Edge::Bottom => (0, across),
        Edge::Left | Edge::Right => (across, 0),
    }
}

/// How far a band reaches past the width it reserves, over the edge of a window against it
const OVERLAP: f32 = 1.0;

/// How thick its surface is: the band, plus room for the corners when it draws them (else for the
/// overlap)
pub fn across(width: u32, radius: f32, corners: bool) -> u32 {
    width + if corners { (radius.ceil() as u32).max(OVERLAP as u32) } else { OVERLAP as u32 }
}

/// Draws one edge on a surface `w`×`h` logical: a band `width` thick along the
/// screen edge and, with `corners`, a rounded inside corner of `radius` at each end of its free
/// height, for a bar on `bar`. `glass` is how see-through it is, 0 for not at all.
pub fn draw(pm: &mut Pixmap, bar: Edge, edge: Edge, corners: bool, (w, h): (f32, f32), width: f32, radius: f32, col: Rgba, glass: f32) {
    band(pm, bar, edge, corners, (w, h), width, radius, col, if glass > 0.0 { 0.0 } else { OVERLAP });
    if glass > 0.0 {
        // drawn solid first, so where its parts meet doesn't show
        draw::fade(pm, 1.0 - glass);
    }
}

#[allow(clippy::too_many_arguments)]
fn band(pm: &mut Pixmap, bar: Edge, edge: Edge, corners: bool, (w, h): (f32, f32), width: f32, radius: f32, col: Rgba, overlap: f32) {
    draw::clear(pm, Rgba(0, 0, 0, 0));
    // logical to buffer pixels, per axis: the buffer is rounded up to whole pixels and stretched
    // over the surface, so its last row and column are the screen's edge
    let (sx, sy) = (pm.width() as f32 / w.max(1.0), pm.height() as f32 / h.max(1.0));
    // along the edge (a) and in from the screen's border (b), to buffer pixels
    let len = if matches!(edge, Edge::Left | Edge::Right) { h } else { w };
    let at = |a: f32, b: f32| -> (f32, f32) {
        let (x, y) = match edge {
            Edge::Left => (b, a),
            Edge::Right => (w - b, a),
            Edge::Top => (a, b),
            Edge::Bottom => (a, h - b),
        };
        (x * sx, y * sy)
    };
    // the band reaches a pixel past its reserved width, under a window against it: at a fractional
    // scale the two would otherwise both part-cover a pixel and the wallpaper shows in a seam.
    // Not when see-through: there it would show, darker, over the next edge's band
    let (x0, y0) = at(0.0, 0.0);
    let (x1, y1) = at(len, width + overlap);
    draw::rect(pm, x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs(), col);
    if !corners || radius <= 0.0 {
        return;
    }
    // the corner: from the band's inner edge out along the neighbour, back along a quarter circle
    const K: f32 = 0.552_284_8; // a cubic's control distance for a quarter circle
    let (t, r) = (width, radius);
    // at the bar, and at the inner edge of the far edge's band
    let (start, end) = inside(bar, len, t);
    for first in [true, false] {
        let a = |d: f32| if first { start + d } else { end - d };
        let mut pb = PathBuilder::new();
        let p = |pb: &mut PathBuilder, f: fn(&mut PathBuilder, f32, f32), aa: f32, bb: f32| {
            let (x, y) = at(aa, bb);
            f(pb, x, y);
        };
        p(&mut pb, PathBuilder::move_to, a(0.0), t);
        p(&mut pb, PathBuilder::line_to, a(0.0), t + r);
        let (c1, c2, e) = (at(a(0.0), t + r - K * r), at(a(r - K * r), t), at(a(r), t));
        pb.cubic_to(c1.0, c1.1, c2.0, c2.1, e.0, e.1);
        pb.close();
        draw::fill_path(pm, pb, col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_fill_the_inside_corner_only() {
        let (t, r) = (8.0, 20.0);
        let (w, h) = (across(8, r, true) as f32, 300.0);
        let mut pm = Pixmap::new(w as u32, h as u32).unwrap();
        draw(&mut pm, Edge::Top, Edge::Left, true, (w, h), t, r, Rgba(255, 255, 255, 255), 0.0);
        let alpha = |x: u32, y: u32| pm.pixel(x, y).unwrap().alpha();
        assert_eq!(alpha(2, 150), 255, "the band");
        assert_eq!(alpha(20, 150), 0, "inside, mid-edge: clear");
        assert_eq!(alpha(9, 1), 255, "right by the inside corner: filled");
        assert_eq!(alpha(9, h as u32 - 10), 255, "the far corner, on the far band's inner edge");
        assert_eq!(alpha(20, h as u32 - 2), 0, "under the far band: left to it");
        assert_eq!(alpha(26, 18), 0, "past the curve: clear");
        // under a bar at the bottom, the same upside down
        draw(&mut pm, Edge::Bottom, Edge::Left, true, (w, h), t, r, Rgba(255, 255, 255, 255), 0.0);
        let alpha = |x: u32, y: u32| pm.pixel(x, y).unwrap().alpha();
        assert_eq!((alpha(9, 9), alpha(9, h as u32 - 2), alpha(20, 2)), (255, 255, 0));
    }

    #[test]
    fn far_edge_comes_last() {
        for bar in [Edge::Top, Edge::Bottom] {
            let e = edges(bar);
            assert!(e[0].1 && e[1].1 && !e[2].1);
            assert!(e.iter().all(|(x, _)| *x != bar));
        }
    }

    #[test]
    fn glass_is_even_and_doesnt_overlap() {
        let (t, r) = (12.0, 20.0);
        let (w, h) = (across(12, r, true) as f32, 300.0);
        let mut pm = Pixmap::new(w as u32, h as u32).unwrap();
        draw(&mut pm, Edge::Top, Edge::Left, true, (w, h), t, r, Rgba(14, 14, 14, 255), 0.4);
        let alpha = |x: u32, y: u32| pm.pixel(x, y).unwrap().alpha();
        assert_eq!([alpha(0, 150), alpha(11, 150), alpha(12, 0), alpha(12, 287)], [153; 4]);
        assert_eq!([alpha(12, 150), alpha(12, 295), alpha(31, 150)], [0; 3], "no reach past the band");
    }
}
