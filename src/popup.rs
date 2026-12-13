//! The notification surfaces: toasts (top-right, newest first, at most three) and the
//! notification centre (a column on the right with the history, do-not-disturb and clear-all).
//! Both exist only while they have something to show. Logical pixels throughout.

use crate::bar::Ctx;
use crate::draw::{self, Rgba, Text};
use crate::notifs::Notif;

/// Space around the cards on the toast column, in the bar's colour
pub const TOAST_PAD: f32 = 10.0;
const PAD: f32 = 14.0;
const GAP: f32 = 8.0;
const HEADER: f32 = 56.0;

const APP_PX: f32 = 11.0;
const SUM_PX: f32 = 14.0;
const BODY_PX: f32 = 13.0;
const APP_LH: f32 = 16.0;
const SUM_LH: f32 = 20.0;
const BODY_LH: f32 = 18.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PopHit {
    /// A card: clicking it runs its default action (if any) and dismisses it
    Card(u32),
    /// A card's close button
    Close(u32),
    Dnd,
    Clear,
}

#[derive(Default)]
pub struct Hits {
    items: Vec<(PopHit, [f32; 4])>,
}

impl Hits {
    pub fn at(&self, x: f32, y: f32) -> Option<PopHit> {
        self.items.iter().rev().find(|(_, [x0, y0, x1, y1])| x >= *x0 && x < *x1 && y >= *y0 && y < *y1).map(|(h, _)| *h)
    }
    fn push(&mut self, h: PopHit, x: f32, y: f32, w: f32, hh: f32) {
        self.items.push((h, [x, y, x + w, y + hh]));
    }
}

/// A notification laid out for a given width
pub struct Card {
    pub n: Notif,
    app: String,
    summary: Vec<String>,
    body: Vec<String>,
    pub h: f32,
}

/// Lays `n` out in a card `w` wide. `s` is the surface scale, so line breaks match what is drawn.
pub fn card(text: &mut Text, s: f32, n: &Notif, w: f32, body_lines: usize) -> Card {
    let inner = (w - 2.0 * PAD - 22.0) * s; // room for the close button
    // osd.sh names the app after the summary; say it once
    let app = if n.app == n.summary { String::new() } else { text.ellipsize(&n.app, APP_PX * s, inner) };
    let summary_src = if n.summary.is_empty() { &n.app } else { &n.summary };
    let summary = text.wrap(summary_src, SUM_PX * s, inner, 2);
    let body = if n.body.is_empty() { Vec::new() } else { text.wrap(&n.body, BODY_PX * s, (w - 2.0 * PAD) * s, body_lines) };
    let app_lh = if app.is_empty() { 0.0 } else { APP_LH };
    let mut h = PAD + app_lh + summary.len() as f32 * SUM_LH + body.len() as f32 * BODY_LH + PAD;
    if n.value.is_some() {
        h += 14.0;
    }
    Card { n: n.clone(), app, summary, body, h }
}

/// Height the toast surface needs for these cards
pub fn toasts_height(cards: &[Card]) -> f32 {
    cards.iter().map(|c| c.h).sum::<f32>() + GAP * cards.len().saturating_sub(1) as f32 + 2.0 * TOAST_PAD
}

fn draw_card(c: &mut Ctx, card: &Card, x: f32, y: f32, w: f32, hover: Option<PopHit>, hits: &mut Hits) {
    let t = c.theme;
    let id = card.n.id;
    let bg = if hover == Some(PopHit::Card(id)) || hover == Some(PopHit::Close(id)) { t.pill_hi } else { t.pill };
    c.rounded(x, y, w, card.h, 14.0, bg);
    if card.n.urgency == 2 {
        c.rounded(x, y + 10.0, 3.0, card.h - 20.0, 1.5, t.urgent);
    }
    hits.push(PopHit::Card(id), x, y, w, card.h);

    let mut ty = y + PAD;
    if !card.app.is_empty() {
        c.text_at(&card.app, x + PAD, ty, APP_PX, t.fg_faint);
        ty += APP_LH;
    }
    for l in &card.summary {
        c.text_at(l, x + PAD, ty, SUM_PX, t.fg);
        ty += SUM_LH;
    }
    for l in &card.body {
        c.text_at(l, x + PAD, ty, BODY_PX, t.fg_dim);
        ty += BODY_LH;
    }
    if let Some(v) = card.n.value {
        let (bx, bw) = (x + PAD, w - 2.0 * PAD);
        c.rounded(bx, ty + 6.0, bw, 4.0, 2.0, t.bg);
        let fill = bw * v as f32 / 100.0;
        if fill > 0.5 {
            c.rounded(bx, ty + 6.0, fill.max(4.0), 4.0, 2.0, t.accent);
        }
    }

    // Close: an x in the top-right corner, with a pill under it on hover
    let (cx, cy) = (x + w - PAD - 6.0, y + PAD + 6.0);
    if hover == Some(PopHit::Close(id)) {
        c.circle(cx, cy, 11.0, t.bg);
    }
    let col = if hover == Some(PopHit::Close(id)) { t.fg } else { t.fg_faint };
    cross(c, cx, cy, 4.0, col);
    hits.push(PopHit::Close(id), cx - 12.0, cy - 12.0, 24.0, 24.0);
}

fn cross(c: &mut Ctx, cx: f32, cy: f32, r: f32, col: Rgba) {
    let s = c.s;
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to((cx - r) * s, (cy - r) * s);
    pb.line_to((cx + r) * s, (cy + r) * s);
    pb.move_to((cx + r) * s, (cy - r) * s);
    pb.line_to((cx - r) * s, (cy + r) * s);
    draw::stroke_path(c.pm, pb, 1.6 * s, col);
}

/// The toast surface: the cards stacked from the top, on a clear background.
pub fn draw_toasts(c: &mut Ctx, w: f32, h: f32, cards: &[Card], hover: Option<PopHit>) -> Hits {
    let t = c.theme;
    draw::clear(c.pm, Rgba(0, 0, 0, 0));
    // a column against the bar and the screen's edge, rounded only at its free corner
    c.rounded_corners(0.0, 0.0, w, h, flush_radius(t), toast_corners(t), t.bg);
    let mut hits = Hits::default();
    let mut y = TOAST_PAD;
    for card in cards {
        draw_card(c, card, TOAST_PAD, y, w - 2.0 * TOAST_PAD, hover, &mut hits);
        y += card.h + GAP;
    }
    hits
}

/// The corners of flush surfaces: the frame's, so they match it
fn flush_radius(t: &crate::theme::Theme) -> f32 {
    if t.frame { t.frame_radius } else { 18.0 }
}

/// The panel touches the screen's edge on its side: its two corners away from it are round
/// ([top-left, top-right, bottom-right, bottom-left])
pub fn centre_corners(t: &crate::theme::Theme) -> [bool; 4] {
    let away_right = t.notifs_left;
    [!away_right, away_right, away_right, !away_right]
}

/// The toasts sit in a corner: only the corner across from it is round
pub fn toast_corners(t: &crate::theme::Theme) -> [bool; 4] {
    let (right, bottom) = (t.notifs_left, !t.bottom());
    [!right && !bottom, right && !bottom, right && bottom, !right && bottom]
}

/// How far the centre's list can scroll
pub fn centre_max_scroll(cards: &[Card], h: f32) -> f32 {
    let content = cards.iter().map(|c| c.h + GAP).sum::<f32>();
    (content - (h - HEADER - PAD)).max(0.0)
}

/// The notification centre: a rounded column with a header and the history, scrolled by `scroll`.
pub fn draw_centre(c: &mut Ctx, w: f32, h: f32, cards: &[Card], dnd: bool, scroll: f32, hover: Option<PopHit>) -> Hits {
    let t = c.theme;
    draw::clear(c.pm, Rgba(0, 0, 0, 0));
    let (radius, corners) = (flush_radius(t), centre_corners(t));
    c.rounded_corners(0.0, 0.0, w, h, radius, corners, t.bg);
    let mut hits = Hits::default();

    // The list first, so the header paints over cards scrolled up under it
    let mut y = HEADER - scroll;
    for card in cards {
        if y + card.h > HEADER - 40.0 && y < h {
            draw_card(c, card, PAD, y, w - 2.0 * PAD, hover, &mut hits);
        }
        y += card.h + GAP;
    }
    if cards.is_empty() {
        let msg = "Nothing new";
        let mw = c.text_w(msg, 13.0);
        c.text(msg, (w - mw) / 2.0, HEADER, h - HEADER - 40.0, 13.0, t.fg_faint);
    }
    // cards under the header should not be clickable
    hits.items.retain(|(_, [_, y0, _, y1])| *y1 > HEADER && *y0 < h);
    for (_, r) in hits.items.iter_mut() {
        r[1] = r[1].max(HEADER);
    }

    // Header
    let [tl, tr, ..] = corners;
    c.rounded_corners(0.0, 0.0, w, HEADER, radius, [tl, tr, false, false], t.bg);
    c.text("Notifications", PAD + 2.0, 0.0, HEADER, 16.0, t.fg);

    let mut bx = w - PAD;
    for (hit, label, on) in [(PopHit::Clear, "Clear", false), (PopHit::Dnd, "Silent", dnd)] {
        let lw = c.text_w(label, 12.0);
        let pw = lw + 24.0;
        bx -= pw;
        let (bg, fg) = if on {
            (t.accent, t.on_accent)
        } else if hover == Some(hit) {
            (t.pill_hi, t.fg)
        } else {
            (t.pill, t.fg_dim)
        };
        let ph = 26.0;
        let py = (HEADER - ph) / 2.0;
        c.rounded(bx, py, pw, ph, ph / 2.0, bg);
        c.text(label, bx + 12.0, py, ph, 12.0, fg);
        hits.push(hit, bx, py, pw, ph);
        bx -= 8.0;
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_prefer_later_items() {
        let mut h = Hits::default();
        h.push(PopHit::Card(1), 0.0, 0.0, 100.0, 50.0);
        h.push(PopHit::Close(1), 80.0, 0.0, 20.0, 20.0);
        assert_eq!(h.at(90.0, 10.0), Some(PopHit::Close(1)));
        assert_eq!(h.at(10.0, 10.0), Some(PopHit::Card(1)));
        assert_eq!(h.at(10.0, 60.0), None);
    }

    /// Toasts top-right (bar on top) round their bottom-left; the panel on the right rounds its
    /// left side; on the left, the other way round
    #[test]
    fn flush_corners() {
        let t = crate::theme::Theme::parse("").unwrap();
        assert_eq!(toast_corners(&t), [false, false, false, true]);
        assert_eq!(centre_corners(&t), [true, false, false, true]);
        let t = crate::theme::Theme::parse("[bar]\nposition = \"bottom\"\n[notifications]\nposition = \"left\"").unwrap();
        assert_eq!(toast_corners(&t), [false, true, false, false]);
        assert_eq!(centre_corners(&t), [false, true, true, false]);
    }

    #[test]
    fn the_toast_column_pads_its_cards() {
        assert_eq!(toasts_height(&[]), 2.0 * TOAST_PAD);
    }
}
