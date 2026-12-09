//! The bar: workspaces on the left, the time in the middle, the cat, wifi and battery on the right.
//! Everything is in logical pixels and multiplied by the surface scale when drawn.

use tiny_skia::{PathBuilder, Pixmap};

use crate::draw::{self, Rgba, Text};
use crate::theme::Theme;

/// What the bar shows; the rest of the program fills it in.
#[derive(Default)]
pub struct Model {
    pub time: String,
    pub date: String,
    pub ws: crate::hypr::Workspaces,
    pub battery: Option<crate::sys::Battery>,
    pub net: crate::sys::Net,
    /// Asked for when the pointer first rests on the wifi icon
    pub ssid: Option<String>,
    pub notif_count: usize,
    pub dnd: bool,
    /// Kinds of the critters sitting in the bar, in order
    pub docked: Vec<String>,
    pub paw: crate::art::Paw,
    pub wpm: u32,
}

/// Clickable parts of the bar, in logical coordinates, filled in by the last draw.
#[derive(Default, Clone)]
pub struct Hits {
    pub items: Vec<(Hit, f32, f32)>, // (what, x0, x1)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Clock,
    Workspace(i32),
    /// The strip as a whole, for scrolling through workspaces
    Workspaces,
    Cat,
    Wifi,
    Battery,
    Notifs,
}

impl Hits {
    /// The most specific item under x: items pushed later sit on top
    pub fn at(&self, x: f32) -> Option<Hit> {
        self.items.iter().rev().find(|(_, a, b)| x >= *a && x < *b).map(|(h, _, _)| *h)
    }
}

pub struct Ctx<'a> {
    pub pm: &'a mut Pixmap,
    pub text: &'a mut Text,
    pub s: f32,
    pub theme: &'a Theme,
    pub art: &'a mut crate::art::Art,
}

impl Ctx<'_> {
    pub fn rounded(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        draw::rounded(self.pm, x * self.s, y * self.s, w * self.s, h * self.s, r * self.s, c);
    }

    pub fn text_w(&mut self, t: &str, px: f32) -> f32 {
        self.text.width(t, px * self.s) / self.s
    }

    pub fn text(&mut self, t: &str, x: f32, top: f32, h: f32, px: f32, c: Rgba) -> f32 {
        let s = self.s;
        self.text.draw_centred_v(self.pm, t, x * s, top * s, h * s, px * s, c) / s
    }

    /// Text whose line box starts at `top` (the baseline is one ascent below)
    pub fn text_at(&mut self, t: &str, x: f32, top: f32, px: f32, c: Rgba) -> f32 {
        let s = self.s;
        let baseline = (top * s + self.text.ascent(px * s)).round();
        self.text.draw(self.pm, t, x * s, baseline, px * s, c) / s
    }

    pub fn circle(&mut self, x: f32, y: f32, r: f32, c: Rgba) {
        draw::circle(self.pm, x * self.s, y * self.s, r * self.s, c);
    }

    /// An arc of the circle around (cx, cy), from angle a0 to a1 (radians, 0 = right, clockwise)
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, width: f32, c: Rgba) {
        let s = self.s;
        let mut pb = PathBuilder::new();
        let steps = 12;
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * i as f32 / steps as f32;
            let (x, y) = ((cx + r * a.cos()) * s, (cy + r * a.sin()) * s);
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        draw::stroke_path(self.pm, pb, width * s, c);
    }

    pub fn poly(&mut self, pts: &[(f32, f32)], c: Rgba) {
        let s = self.s;
        let mut pb = PathBuilder::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            if i == 0 {
                pb.move_to(x * s, y * s);
            } else {
                pb.line_to(x * s, y * s);
            }
        }
        pb.close();
        draw::fill_path(self.pm, pb, c);
    }
}

pub fn draw(c: &mut Ctx, w: f32, m: &Model, hover: Option<Hit>) -> Hits {
    let t = c.theme;
    draw::clear(c.pm, t.bg);
    let mut hits = Hits::default();
    let h = t.height as f32;

    workspaces(c, m, hover, &mut hits);

    // Centre: the time
    let px = t.clock_size;
    let tw = c.text_w(&m.time, px);
    let pad = 12.0;
    let cx = (w - tw) / 2.0;
    if hover == Some(Hit::Clock) {
        c.rounded(cx - pad, 5.0, tw + pad * 2.0, h - 10.0, (h - 10.0) / 2.0, t.pill);
    }
    c.text(&m.time, cx, 0.0, h, px, t.clock);
    hits.items.push((Hit::Clock, cx - pad, cx + tw + pad));
    if hover == Some(Hit::Clock) && t.date_on_hover && !m.date.is_empty() {
        let dw = c.text_w(&m.date, t.text_size);
        c.text(&m.date, cx - pad - 10.0 - dw, 0.0, h, t.text_size, t.fg_dim);
    }

    right(c, w, m, hover, &mut hits);
    hits
}

/// Right, from the edge inwards: notifications, battery, wifi, the cat's slot. Hovering an item
/// shows its details as text just left of the group.
fn right(c: &mut Ctx, w: f32, m: &Model, hover: Option<Hit>, hits: &mut Hits) {
    let t = c.theme;
    let h = t.height as f32;
    let ts = t.text_size;
    let cy = h / 2.0;
    let mut x = w - t.padding;

    // Notifications: a bell, with a dot when something is waiting; crossed out in do-not-disturb
    let bw = 30.0;
    x -= bw;
    hover_pill(c, hover == Some(Hit::Notifs), x, bw);
    bell(c, x + bw / 2.0, cy, if m.dnd { t.fg_faint } else { t.fg });
    if m.notif_count > 0 && !m.dnd {
        c.circle(x + bw / 2.0 + 5.5, cy - 6.0, 3.0, t.urgent);
    }
    if m.dnd {
        let s = c.s;
        let mut pb = PathBuilder::new();
        pb.move_to((x + 8.0) * s, (cy - 7.0) * s);
        pb.line_to((x + bw - 8.0) * s, (cy + 7.0) * s);
        draw::stroke_path(c.pm, pb, 1.6 * s, t.fg_faint);
    }
    hits.items.push((Hit::Notifs, x, x + bw));

    // Battery: an outline filled to the charge, the percentage beside it
    if let Some(b) = &m.battery {
        let label = if t.bat_percent { format!("{}%", b.percent) } else { String::new() };
        let lw = if label.is_empty() { -6.0 } else { c.text_w(&label, ts) };
        let iw = 22.0;
        let bw = iw + 6.0 + lw + 16.0;
        x -= bw;
        hover_pill(c, hover == Some(Hit::Battery), x, bw);
        let col = battery_colour(t, b);
        battery(c, x + 8.0, cy, b, col);
        if !label.is_empty() {
            c.text(&label, x + 8.0 + iw + 6.0, 0.0, h, ts, col);
        }
        hits.items.push((Hit::Battery, x, x + bw));
    }

    // Network
    let nw = 32.0;
    x -= nw;
    hover_pill(c, hover == Some(Hit::Wifi), x, nw);
    match m.net {
        crate::sys::Net::Wifi(q) => wifi(c, x + nw / 2.0, cy + 6.0, q, t.fg, t.fg_faint),
        crate::sys::Net::Wired => ethernet(c, x + nw / 2.0, cy, t.fg),
        crate::sys::Net::Offline => wifi(c, x + nw / 2.0, cy + 6.0, 0, t.fg_faint, t.fg_faint),
    }
    hits.items.push((Hit::Wifi, x, x + nw));

    // The critters sitting in the bar, then the typing speed
    let wpm = if t.show_wpm { format!("{} wpm", m.wpm) } else { String::new() };
    let ww = if wpm.is_empty() { -4.0 } else { c.text_w(&wpm, ts - 1.0) };
    let cw_ = t.critter_w;
    let cw = m.docked.len() as f32 * (cw_ + 2.0) + ww + 18.0;
    x -= cw;
    hover_pill(c, hover == Some(Hit::Cat), x, cw);
    let mut cx = x + 8.0;
    for kind in &m.docked {
        let s = c.s;
        let pw = (cw_ * s).round() as u32;
        let ph = (cw_ * crate::art::ASPECT * s).round() as i32;
        let top = ((h * s - ph as f32) / 2.0).round() as i32;
        if let Some(frame) = c.art.frame(kind, m.paw, pw) {
            crate::art::blit(c.pm, frame, (cx * s).round() as i32, top);
        }
        cx += cw_ + 2.0;
    }
    if !wpm.is_empty() {
        let col = if m.wpm > 0 { t.fg_dim } else { t.fg_faint };
        c.text(&wpm, cx + 2.0, 0.0, h, ts - 1.0, col);
    }
    hits.items.push((Hit::Cat, x, x + cw));
    let group_left = x;

    // Details for whatever the pointer is on
    let detail = match hover {
        Some(Hit::Wifi) => Some(match (&m.net, &m.ssid) {
            (crate::sys::Net::Wifi(q), Some(ssid)) => format!("{ssid} · {q}%"),
            (crate::sys::Net::Wifi(q), None) => format!("Wi-Fi · {q}%"),
            (crate::sys::Net::Wired, _) => "Ethernet".to_string(),
            (crate::sys::Net::Offline, _) => "Offline".to_string(),
        }),
        Some(Hit::Battery) => m.battery.as_ref().map(|b| {
            if b.charging {
                "Charging".to_string()
            } else if b.plugged {
                "Plugged in".to_string()
            } else {
                "On battery".to_string()
            }
        }),
        Some(Hit::Cat) => Some(if m.docked.is_empty() { "Click to dock the critters".to_string() } else { "Click to set them floating".to_string() }),
        Some(Hit::Notifs) => Some(match (m.dnd, m.notif_count) {
            (true, _) => "Do not disturb".to_string(),
            (false, 0) => "No notifications".to_string(),
            (false, 1) => "1 notification".to_string(),
            (false, n) => format!("{n} notifications"),
        }),
        _ => None,
    };
    if let Some(d) = detail {
        let dw = c.text_w(&d, ts);
        c.text(&d, group_left - 8.0 - dw, 0.0, h, ts, t.fg_dim);
    }
}

/// Low (on battery, at or under the threshold), charging, plugged in and full, or normal
pub fn battery_colour(t: &Theme, b: &crate::sys::Battery) -> Rgba {
    if b.charging {
        t.bat_charging
    } else if b.plugged {
        t.bat_plugged
    } else if b.percent <= t.bat_low_at {
        t.bat_low
    } else {
        t.bat_normal
    }
}

fn hover_pill(c: &mut Ctx, on: bool, x: f32, w: f32) {
    if on {
        let h = c.theme.height as f32 - 10.0;
        let col = c.theme.pill;
        c.rounded(x + 1.0, 5.0, w - 2.0, h, h / 2.0, col);
    }
}

/// Three arcs and a dot, as many lit as the signal allows; (cx, by) is the dot at the bottom
fn wifi(c: &mut Ctx, cx: f32, by: f32, q: u8, on: Rgba, off: Rgba) {
    use std::f32::consts::PI;
    let lit = match q {
        0 => 0,
        1..=33 => 1,
        34..=66 => 2,
        _ => 3,
    };
    c.circle(cx, by - 1.0, 1.6, if q > 0 { on } else { off });
    for i in 1..=3 {
        let r = 4.0 * i as f32;
        let col = if i <= lit { on } else { off };
        c.arc(cx, by, r, -PI * 0.75, -PI * 0.25, 1.7, col);
    }
}

fn ethernet(c: &mut Ctx, cx: f32, cy: f32, col: Rgba) {
    c.rounded(cx - 6.0, cy - 6.0, 12.0, 9.0, 1.5, col);
    let bg = c.theme.bg;
    c.rounded(cx - 3.0, cy - 3.0, 6.0, 4.0, 0.5, bg);
    c.rounded(cx - 2.5, cy + 3.0, 5.0, 3.0, 0.5, col);
}

/// The battery outline with its fill, left edge at x, centred on cy; a bolt while charging
fn battery(c: &mut Ctx, x: f32, cy: f32, b: &crate::sys::Battery, col: Rgba) {
    let (w, h) = (20.0, 11.0);
    let top = cy - h / 2.0;
    c.rounded(x, top, w, h, 3.0, col);
    let bg = c.theme.bg;
    c.rounded(x + 1.5, top + 1.5, w - 3.0, h - 3.0, 2.0, bg);
    c.rounded(x + w + 0.5, cy - 2.5, 2.0, 5.0, 1.0, col);
    let fill = (w - 5.0) * b.percent.min(100) as f32 / 100.0;
    if fill > 0.5 {
        c.rounded(x + 2.5, top + 2.5, fill, h - 5.0, 1.2, col);
    }
    if b.charging {
        let bx = x + w / 2.0;
        let pts = [(bx + 1.0, top - 1.0), (bx - 3.5, cy + 0.8), (bx - 0.2, cy + 0.8), (bx - 1.0, top + h + 1.0), (bx + 3.5, cy - 0.8), (bx + 0.2, cy - 0.8)];
        let bg = c.theme.bg;
        // outline the bolt in the bar colour so it reads over the fill
        c.poly(&pts.map(|(px, py)| (px + (px - bx) * 0.25, py + (py - cy) * 0.15)), bg);
        c.poly(&pts, col);
    }
}

/// A bell: dome, rim and clapper
fn bell(c: &mut Ctx, cx: f32, cy: f32, col: Rgba) {
    let s = c.s;
    let mut pb = PathBuilder::new();
    pb.move_to((cx - 6.0) * s, (cy + 4.0) * s);
    pb.quad_to((cx - 4.5) * s, (cy + 2.0) * s, (cx - 4.5) * s, (cy - 1.0) * s);
    pb.quad_to((cx - 4.5) * s, (cy - 7.0) * s, cx * s, (cy - 7.0) * s);
    pb.quad_to((cx + 4.5) * s, (cy - 7.0) * s, (cx + 4.5) * s, (cy - 1.0) * s);
    pb.quad_to((cx + 4.5) * s, (cy + 2.0) * s, (cx + 6.0) * s, (cy + 4.0) * s);
    pb.close();
    draw::fill_path(c.pm, pb, col);
    c.circle(cx, cy + 6.0, 1.8, col);
}

/// Left: one slot per workspace. The active one is a filled pill, occupied ones are bright, empty
/// ones faint.
fn workspaces(c: &mut Ctx, m: &Model, hover: Option<Hit>, hits: &mut Hits) {
    let t = c.theme;
    let h = t.height as f32;
    let px = t.ws_size;
    let slot = t.ws_slot;
    let pill_h = h - 12.0;
    let last = m.ws.occupied.iter().copied().chain([m.ws.active]).max().unwrap_or(1).max(t.ws_shown);
    let x0 = t.padding;
    let mut x = x0;
    for id in 1..=last {
        let label = id.to_string();
        let active = id == m.ws.active;
        let occupied = m.ws.occupied.contains(&id);
        let w = if active { t.ws_active_w } else { slot };
        if active {
            c.rounded(x + 1.0, 6.0, w - 2.0, pill_h, pill_h / 2.0, t.ws_active);
        } else if hover == Some(Hit::Workspace(id)) {
            c.rounded(x + 1.0, 6.0, w - 2.0, pill_h, pill_h / 2.0, t.pill);
        }
        let col = if active {
            t.ws_active_text
        } else if occupied {
            t.ws_occupied
        } else {
            t.ws_empty
        };
        let tw = c.text_w(&label, px);
        c.text(&label, x + (w - tw) / 2.0, 0.0, h, px, col);
        hits.items.push((Hit::Workspace(id), x, x + w));
        x += w;
    }
    hits.items.insert(0, (Hit::Workspaces, x0, x));
}
