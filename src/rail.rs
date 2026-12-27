//! The workspaces on the frame: the first display's down its left side, the others' down its right.
//! They are a straight line down the middle of the band, as high as the windows' area: from the bar
//! to the far edge's band. Each workspace has an even stretch of it in its own colour, touching its
//! neighbours. An empty one is just the frame.

use crate::bar::{Ctx, Hit, Hits, Model};
use crate::draw::Rgba;
use crate::theme::Theme;
use crate::wsanim::{mix_colour, Look, EMPTY};

/// The line's width, as a part of the band's
const WIDTH: f32 = 0.5;

/// Whether the workspaces are on the frame rather than in the bar
pub fn shown(t: &Theme) -> bool {
    t.frame && t.ws.on_frame
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Left,
    Right,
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

/// Where the line starts and ends on a side's surface `h` high, which runs from the bar to the far
/// edge of the screen
fn span(t: &Theme, h: f32) -> (f32, f32) {
    let band = t.frame_width as f32;
    if t.bottom() { (band, h) } else { (0.0, h - band) }
}

/// Which workspace is where down a side's surface, `h` high. The first and last reach its ends.
pub fn hits(t: &Theme, m: &Model, side: Side, h: f32) -> Hits {
    let ids = ids(t, m, side);
    let n = ids.len();
    let (top, bottom) = span(t, h);
    let cut = |i: usize| match i {
        0 => 0.0,
        i if i == n => h,
        i => top + (bottom - top) * i as f32 / n as f32,
    };
    let mut hits = Hits::default();
    if n > 0 {
        hits.items.push((Hit::Workspaces, 0.0, h));
    }
    hits.items.extend(ids.into_iter().enumerate().map(|(i, id)| (Hit::Workspace(id), cut(i), cut(i + 1))));
    hits
}

/// Draws a side's workspaces on its surface, `w` by `h`
pub fn draw(c: &mut Ctx, m: &Model, hover: Option<Hit>, side: Side, (w, h): (f32, f32)) {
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
    let cols: Vec<Rgba> = ids(t, m, side)
        .into_iter()
        .map(|id| {
            let slot = m.slot(t, id);
            let col = mix_colour(ink(&slot.from), ink(&slot.to), slot.t);
            match hover == Some(Hit::Workspace(id)) {
                true if col.3 == 0 => t.pill_hi,
                true => mix_colour(col, t.fg, 0.25),
                false => col,
            }
        })
        .collect();
    if c.dry || cols.is_empty() {
        return;
    }
    let s = c.s;
    let band = t.frame_width as f32;
    let line = band * WIDTH;
    let x = (band - line) / 2.0 + if side == Side::Left { 0.0 } else { w - band };
    let (x0, x1) = (x * s, (x + line) * s);
    // how much of each pixel across it the line covers
    let first = x0.floor();
    let row: Vec<u8> = (0..(x1.ceil() - first) as i32)
        .map(|i| {
            let px = first + i as f32;
            (((px + 1.0).min(x1) - px.max(x0)).clamp(0.0, 1.0) * 255.0).round() as u8
        })
        .collect();
    let (top, bottom) = span(t, h);
    for py in 0..c.pm.height() as i32 {
        let y = (py as f32 + 0.5) / s;
        if y >= top && y < bottom {
            let i = ((y - top) / (bottom - top) * cols.len() as f32) as usize;
            let col = cols[i.min(cols.len() - 1)];
            if col.3 > 0 {
                crate::draw::blend_mask(c.pm, first as i32, py, row.len(), 1, &row, col);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: &str = "[bar]\nframe = true\nheight = 42\nframe_width = 12\nframe_radius = 20";

    #[test]
    fn a_side_per_display() {
        let t = Theme::parse(FRAME).unwrap();
        assert!(shown(&t));
        let homes = (1..=10).map(|i| (i, if i < 6 { "eDP-1" } else { "HDMI-A-1" }.to_string())).collect();
        let mut m = Model { ws: crate::hypr::Workspaces { active: 2, homes, ..Default::default() }, ..Default::default() };
        assert_eq!((ids(&t, &m, Side::Left), ids(&t, &m, Side::Right)), (vec![1, 2, 3, 4, 5], vec![6, 7, 8, 9, 10]));
        let h = hits(&t, &m, Side::Right, 1158.0);
        assert_eq!((h.at(0.0), h.at(1157.0)), (Some(Hit::Workspace(6)), Some(Hit::Workspace(10))));
        for w in h.items[1..].windows(2) {
            assert_eq!(w[0].2, w[1].1, "no gaps to click between");
        }
        let high = |id| h.span(Hit::Workspace(id)).map(|(a, b)| b - a).unwrap();
        assert!((high(6) - high(7)).abs() < 0.01, "even down the side: {} {}", high(6), high(7));
        // one display: all on the left, nothing to click on the right
        m.ws.homes.clear();
        assert_eq!(ids(&t, &m, Side::Left).len(), 10);
        assert!(hits(&t, &m, Side::Right, 1158.0).items.is_empty());
    }

    /// From the bar to the far band, straight, whichever edge the bar is on
    #[test]
    fn as_high_as_the_windows() {
        for (pos, rows) in [("top", 0..1146), ("bottom", 12..1158)] {
            let t = Theme::parse(&format!("{FRAME}\nposition = \"{pos}\"")).unwrap();
            let Some(font) = crate::theme::font_path(&t.font) else { return };
            let mut text = crate::draw::Text::load(&font).unwrap();
            let mut art = crate::art::Art::new(None);
            let mut m = Model { ws: crate::hypr::Workspaces { active: 1, ..Default::default() }, ..Default::default() };
            m.ws.occupied = (1..=10).collect();
            for (side, w, x) in [(Side::Left, 32, 0), (Side::Right, 32, 20)] {
                m.ws.homes = (1..=10).map(|i| (i, if i < 6 { "a" } else { "b" }.to_string())).collect();
                let mut pm = tiny_skia::Pixmap::new(w, 1158).unwrap();
                let mut c = Ctx { pm: &mut pm, text: &mut text, s: 1.0, theme: &t, art: &mut art, dry: false };
                draw(&mut c, &m, None, side, (w as f32, 1158.0));
                for y in 0..1158 {
                    for i in 0..w {
                        let on = rows.contains(&y) && (x + 3..x + 9).contains(&i);
                        assert_eq!(pm.pixel(i, y).unwrap().alpha() > 0, on, "{pos} {side:?} at {i},{y}");
                    }
                }
                // solid colours: down the left the focused one's, then the busy ones', nothing between
                let mut seen: Vec<_> = rows.clone().map(|y| pm.pixel(x + 5, y).unwrap()).collect();
                seen.dedup();
                assert_eq!(seen.len(), if side == Side::Left { 2 } else { 1 }, "{pos} {side:?}: {seen:?}");
            }
        }
    }
}
