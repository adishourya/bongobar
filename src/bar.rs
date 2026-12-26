//! The bar: three sections (left, centre, right), each holding the items the config's [layout]
//! lists, in order. Every item can measure itself (a dry run draws nothing), so a section is
//! measured, placed, then drawn. Everything is in logical pixels, multiplied by the surface scale
//! when drawn.
//!
//! A bar on the left or right runs the same sections down the screen (left at the top, right at
//! the bottom), with each item in its stacked form; hover details go in a tooltip beside it.

use tiny_skia::{PathBuilder, Pixmap};

use crate::draw::{self, Rgba, Text};
use crate::theme::{Icon, Module, Theme};

/// What the bar shows; the rest of the program fills it in.
#[derive(Default)]
pub struct Model {
    pub time: String,
    pub date: String,
    pub ws: crate::hypr::Workspaces,
    /// The focused window's program: empty with none focused, None where it can't be known
    pub app: Option<String>,
    pub battery: Option<crate::sys::Battery>,
    pub net: crate::sys::Net,
    /// Asked for when the pointer first rests on the wifi icon
    pub ssid: Option<String>,
    pub notif_count: usize,
    pub dnd: bool,
    /// How many tabbies sit in the bar
    pub docked: usize,
    /// The displays the floating critters are on (one entry each), by connector name
    pub floating_on: Vec<String>,
    /// The display of the bar being drawn
    pub here: String,
    /// What the docked tabbies show (in the bar being drawn: it may be petted there)
    pub tabby: Option<crate::tabby::Pose>,
    /// The paw on a key, for the pacman workspace icon
    pub paw: crate::art::Paw,
    pub wpm: u32,
    /// Each workspace slot as it is now (index: id - 1), while animating; a slot missing here is
    /// drawn still, in its state's look
    pub ws_slots: Vec<crate::wsanim::Slot>,
    /// The laptop keyboard switch: None while no external keyboard is connected (hidden), else
    /// whether the laptop keyboard is off
    pub laptop_kb: Option<bool>,
}

/// Clickable parts of the bar, in logical coordinates, filled in by the last draw.
#[derive(Default, Clone)]
pub struct Hits {
    /// (what, start, end) along the bar: x across a horizontal bar, y down a vertical one
    pub items: Vec<(Hit, f32, f32)>,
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
    /// The laptop keyboard switch
    LaptopKb,
}

impl Hits {
    /// The most specific item under x: items pushed later sit on top
    pub fn at(&self, x: f32) -> Option<Hit> {
        self.items.iter().rev().find(|(_, a, b)| x >= *a && x < *b).map(|(h, _, _)| *h)
    }

    /// Where an item lies along the bar
    pub fn span(&self, hit: Hit) -> Option<(f32, f32)> {
        self.items.iter().find(|(h, _, _)| *h == hit).map(|(_, a, b)| (*a, *b))
    }
}

pub struct Ctx<'a> {
    pub pm: &'a mut Pixmap,
    pub text: &'a mut Text,
    pub s: f32,
    pub theme: &'a Theme,
    pub art: &'a mut crate::art::Art,
    /// Measuring only: nothing is painted
    pub dry: bool,
}

impl Ctx<'_> {
    pub fn rounded(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        if !self.dry {
            draw::rounded(self.pm, x * self.s, y * self.s, w * self.s, h * self.s, r * self.s, c);
        }
    }

    /// A filled rectangle with only some corners rounded: [top-left, top-right, bottom-right,
    /// bottom-left]
    pub fn rounded_corners(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, round: [bool; 4], c: Rgba) {
        if !self.dry {
            let s = self.s;
            draw::rounded_corners(self.pm, x * s, y * s, w * s, h * s, r * s, round, c);
        }
    }

    /// The outline of a rounded rectangle, `width` thick, inside its bounds
    pub fn rounded_ring(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Rgba) {
        if !self.dry {
            let s = self.s;
            draw::rounded_ring(self.pm, x * s, y * s, w * s, h * s, r * s, width * s, c);
        }
    }

    pub fn text_w(&mut self, t: &str, px: f32) -> f32 {
        self.text.width(t, px * self.s) / self.s
    }

    /// Text centred vertically in the band [top, top + h]; returns its width
    pub fn text(&mut self, t: &str, x: f32, top: f32, h: f32, px: f32, c: Rgba) -> f32 {
        let s = self.s;
        if self.dry {
            return self.text_w(t, px);
        }
        self.text.draw_centred_v(self.pm, t, x * s, top * s, h * s, px * s, c) / s
    }

    /// Text whose line box starts at `top` (the baseline is one ascent below)
    pub fn text_at(&mut self, t: &str, x: f32, top: f32, px: f32, c: Rgba) -> f32 {
        let s = self.s;
        if self.dry {
            return self.text_w(t, px);
        }
        let baseline = (top * s + self.text.ascent(px * s)).round();
        self.text.draw(self.pm, t, x * s, baseline, px * s, c) / s
    }

    pub fn circle(&mut self, x: f32, y: f32, r: f32, c: Rgba) {
        if !self.dry {
            draw::circle(self.pm, x * self.s, y * self.s, r * self.s, c);
        }
    }

    /// A path in logical coordinates: `build` gets a builder and the scale
    pub fn fill(&mut self, c: Rgba, build: impl FnOnce(&mut PathBuilder, f32)) {
        if !self.dry {
            let mut pb = PathBuilder::new();
            build(&mut pb, self.s);
            draw::fill_path(self.pm, pb, c);
        }
    }

    pub fn stroke(&mut self, width: f32, c: Rgba, build: impl FnOnce(&mut PathBuilder, f32)) {
        if !self.dry {
            let mut pb = PathBuilder::new();
            build(&mut pb, self.s);
            draw::stroke_path(self.pm, pb, width * self.s, c);
        }
    }

    /// An arc of the circle around (cx, cy), from angle a0 to a1 (radians, 0 = right, clockwise)
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, width: f32, c: Rgba) {
        self.stroke(width, c, |pb, s| {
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
        });
    }
}

/// The items of each section, as the layout has them
fn sections(t: &Theme, _: &Model) -> [(Vec<Module>, Side); 3] {
    [(t.left.clone(), Side::Left), (t.centre.clone(), Side::Centre), (t.right.clone(), Side::Right)]
}

/// Draws the bar; `len` is its length (its width, or its height when vertical)
pub fn draw(c: &mut Ctx, len: f32, m: &Model, hover: Option<Hit>) -> Hits {
    if c.theme.vertical() {
        return draw_vertical(c, len, m, hover);
    }
    let w = len;
    let t = c.theme;
    draw::clear(c.pm, t.bg);
    let mut hits = Hits::default();

    // Measure each section, then place and draw it
    let mut placed: Vec<(Module, Side, f32, f32)> = Vec::new();
    for (mods, side) in sections(t, m) {
        let mut scratch = Hits::default();
        c.dry = true;
        let widths: Vec<f32> = mods.iter().map(|md| item(c, *md, m, hover, 0.0, &mut scratch)).collect();
        c.dry = false;
        let shown = widths.iter().filter(|w| **w > 0.0).count();
        let total: f32 = widths.iter().sum::<f32>() + t.gap * shown.saturating_sub(1) as f32;
        let mut x = match side {
            Side::Left => t.padding,
            Side::Centre => ((w - total) / 2.0).round(),
            Side::Right => w - t.padding - total,
        };
        for (md, mw) in mods.iter().zip(widths) {
            if mw <= 0.0 {
                continue;
            }
            item(c, *md, m, hover, x, &mut hits);
            placed.push((*md, side, x, x + mw));
            x += mw + t.gap;
        }
    }

    // Details for whatever the pointer is on, beside its section, towards the middle
    if let Some(d) = detail(t, m, hover) {
        let module = match hover {
            Some(Hit::Clock) => Module::Clock,
            Some(Hit::Wifi) => Module::Wifi,
            Some(Hit::Battery) => Module::Battery,
            Some(Hit::Cat) => Module::Critters,
            Some(Hit::Notifs) => Module::Notifications,
            Some(Hit::LaptopKb) => Module::LaptopKeyboard,
            _ => return hits,
        };
        if let Some(&(_, side, x0, x1)) = placed.iter().find(|p| p.0 == module) {
            let (lo, hi) = placed.iter().filter(|p| p.1 == side).fold((x0, x1), |(a, b), p| (a.min(p.2), b.max(p.3)));
            let dw = c.text_w(&d, t.text_size);
            let dx = match side {
                Side::Left => hi + 10.0,
                Side::Right => lo - 10.0 - dw,
                Side::Centre => x0 - 10.0 - dw,
            };
            let h = t.height as f32;
            c.rounded(dx - 6.0, 4.0, dw + 12.0, h - 8.0, 6.0, t.bg);
            c.text(&d, dx, 0.0, h, t.text_size, t.fg_dim);
        }
    }
    hits
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Centre,
    Right,
}

/// Draws one item at x (or measures it, in a dry run); returns its width
fn item(c: &mut Ctx, md: Module, m: &Model, hover: Option<Hit>, x: f32, hits: &mut Hits) -> f32 {
    match md {
        Module::Workspaces => workspaces(c, m, hover, x, hits),
        Module::Clock => clock(c, m, hover, x, hits),
        Module::Critters => critters(c, m, hover, x, hits),
        Module::Wifi => wifi_item(c, m, hover, x, hits),
        Module::Battery => battery_item(c, m, hover, x, hits),
        Module::Notifications => notifications(c, m, hover, x, hits),
        Module::LaptopKeyboard => laptop_kb_item(c, m, hover, x, hits),
        Module::Window => window(c, m, x),
    }
}

pub fn detail(t: &Theme, m: &Model, hover: Option<Hit>) -> Option<String> {
    match hover {
        Some(Hit::Clock) => (t.date_on_hover && !m.date.is_empty()).then(|| m.date.clone()),
        Some(Hit::Wifi) => Some(match (&m.net, &m.ssid) {
            (crate::sys::Net::Wifi(q), Some(ssid)) => format!("{ssid} · {q}%"),
            (crate::sys::Net::Wifi(q), None) => format!("Wi-Fi · {q}%"),
            (crate::sys::Net::Wired, _) => "Ethernet".to_string(),
            (crate::sys::Net::Offline, _) => "Offline".to_string(),
        }),
        Some(Hit::Battery) => m.battery.as_ref().map(|b| {
            let state = if b.charging {
                "Charging"
            } else if b.plugged {
                "Plugged in"
            } else {
                "On battery"
            };
            if t.bat_percent { state.to_string() } else { format!("{state} · {}%", b.percent) }
        }),
        Some(Hit::Cat) => Some(
            if m.docked > 0 {
                "Click to set it floating here"
            } else if m.floating_on.contains(&m.here) {
                "Click to dock it"
            } else if !m.floating_on.is_empty() {
                "Click to bring it here"
            } else {
                "Click for a tabby here"
            }
            .to_string(),
        ),
        Some(Hit::LaptopKb) => m.laptop_kb.map(|off| {
            if off { "Laptop keyboard off · click to turn it on" } else { "Laptop keyboard on · click to turn it off" }.to_string()
        }),
        Some(Hit::Notifs) => Some(match (m.dnd, m.notif_count) {
            (true, _) => "Do not disturb".to_string(),
            (false, 0) => "No notifications".to_string(),
            (false, 1) => "1 notification".to_string(),
            (false, n) => format!("{n} notifications"),
        }),
        _ => None,
    }
}

fn clock(c: &mut Ctx, m: &Model, hover: Option<Hit>, x: f32, hits: &mut Hits) -> f32 {
    let t = c.theme;
    let h = t.height as f32;
    let tw = c.text_w(&m.time, t.clock_size);
    let pad = 12.0;
    hover_pill(c, hover == Some(Hit::Clock), x, tw + 2.0 * pad);
    c.text(&m.time, x + pad, 0.0, h, t.clock_size, t.clock);
    hits.items.push((Hit::Clock, x, x + tw + 2.0 * pad));
    tw + 2.0 * pad
}

/// The focused window's program name, in a slot of fixed width so the items beside it stay put
fn window(c: &mut Ctx, m: &Model, x: f32) -> f32 {
    let Some(app) = &m.app else { return 0.0 };
    let t = c.theme;
    let pad = 6.0;
    if !c.dry && !app.is_empty() {
        let s = c.s;
        let name = c.text.ellipsize(app, t.window_size * s, (t.window_w - 2.0 * pad) * s);
        c.text(&name, x + pad, 0.0, t.height as f32, t.window_size, t.window);
    }
    t.window_w
}

/// A bell, with a dot when something is waiting; crossed out in do-not-disturb
fn notifications(c: &mut Ctx, m: &Model, hover: Option<Hit>, x: f32, hits: &mut Hits) -> f32 {
    let t = c.theme;
    let cy = t.height as f32 / 2.0;
    let bw = 30.0;
    hover_pill(c, hover == Some(Hit::Notifs), x, bw);
    bell(c, x + bw / 2.0, cy, if m.dnd { t.fg_faint } else { t.fg });
    if m.notif_count > 0 && !m.dnd {
        c.circle(x + bw / 2.0 + 5.5, cy - 6.0, 3.0, t.urgent);
    }
    if m.dnd {
        c.stroke(1.6, t.fg_faint, |pb, s| {
            pb.move_to((x + 8.0) * s, (cy - 7.0) * s);
            pb.line_to((x + bw - 8.0) * s, (cy + 7.0) * s);
        });
    }
    hits.items.push((Hit::Notifs, x, x + bw));
    bw
}

/// The battery icon, the percentage beside it; nothing without a battery
fn battery_item(c: &mut Ctx, m: &Model, hover: Option<Hit>, x: f32, hits: &mut Hits) -> f32 {
    let Some(b) = &m.battery else { return 0.0 };
    let t = c.theme;
    let h = t.height as f32;
    let label = if t.bat_percent { format!("{}%", b.percent) } else { String::new() };
    let lw = if label.is_empty() { -6.0 } else { c.text_w(&label, t.text_size) };
    let iw = BATTERY_W;
    let bw = iw + 6.0 + lw + 16.0;
    hover_pill(c, hover == Some(Hit::Battery), x, bw);
    let col = battery_colour(t, b);
    battery(c, x + 8.0, h / 2.0, b, col);
    if !label.is_empty() {
        c.text(&label, x + 8.0 + iw + 6.0, 0.0, h, t.text_size, col);
    }
    hits.items.push((Hit::Battery, x, x + bw));
    bw
}

fn wifi_item(c: &mut Ctx, m: &Model, hover: Option<Hit>, x: f32, hits: &mut Hits) -> f32 {
    let t = c.theme;
    let cy = t.height as f32 / 2.0;
    let nw = 32.0;
    hover_pill(c, hover == Some(Hit::Wifi), x, nw);
    match m.net {
        crate::sys::Net::Wifi(q) => wifi(c, x + nw / 2.0, cy + 6.0, q, t.fg, t.fg_faint),
        crate::sys::Net::Wired => ethernet(c, x + nw / 2.0, cy, t.fg),
        crate::sys::Net::Offline => wifi(c, x + nw / 2.0, cy + 6.0, 0, t.fg_faint, t.fg_faint),
    }
    hits.items.push((Hit::Wifi, x, x + nw));
    nw
}

/// The laptop keyboard switch, shown while an external keyboard is connected: lit while the
/// laptop keyboard is off
fn laptop_kb_item(c: &mut Ctx, m: &Model, hover: Option<Hit>, x: f32, hits: &mut Hits) -> f32 {
    let Some(off) = m.laptop_kb else { return 0.0 };
    let t = c.theme;
    let bw = 32.0;
    hover_pill(c, hover == Some(Hit::LaptopKb), x, bw);
    laptop_kb_icon(c, x + bw / 2.0, t.height as f32 / 2.0, off);
    hits.items.push((Hit::LaptopKb, x, x + bw));
    bw
}

/// A small keyboard: a rounded slab, two rows of keys and a space bar; struck through, in the
/// accent, while the laptop keyboard is off
fn laptop_kb_icon(c: &mut Ctx, cx: f32, cy: f32, off: bool) {
    let t = c.theme;
    let col = if off { t.accent } else { t.fg };
    let (w, h) = (20.0, 13.0);
    let (x, y) = (cx - w / 2.0, cy - h / 2.0);
    c.rounded(x, y, w, h, 3.0, col);
    let bg = t.bg;
    c.rounded(x + 1.5, y + 1.5, w - 3.0, h - 3.0, 1.8, bg);
    for row in 0..2 {
        for k in 0..5 {
            c.rounded(x + 3.2 + k as f32 * 2.9, y + 3.2 + row as f32 * 2.6, 1.8, 1.6, 0.4, col);
        }
    }
    c.rounded(x + 6.0, y + h - 4.2, w - 12.0, 1.6, 0.6, col);
    if off {
        c.stroke(3.6, bg, |pb, s| {
            pb.move_to((cx - 10.0) * s, (cy - 9.0) * s);
            pb.line_to((cx + 10.0) * s, (cy + 9.0) * s);
        });
        c.stroke(1.6, col, |pb, s| {
            pb.move_to((cx - 10.0) * s, (cy - 9.0) * s);
            pb.line_to((cx + 10.0) * s, (cy + 9.0) * s);
        });
    }
}

/// A docked tabby's width (logical): as set, but within the bar's thickness
pub fn tabby_size(t: &Theme) -> f32 {
    if t.vertical() { t.critter_w.min(t.width as f32 - 6.0) } else { t.critter_w.min((t.height as f32 - 2.0) / crate::tabby::ASPECT) }
}

/// One docked tabby, `size` wide with its canvas's top-left at (x, y), logical. Its place is
/// noted in `art.docked_at`; with no pose in the model it is left for the caller to draw there
/// (so the bar under it can be kept, and the tabby alone redrawn as it moves).
fn tabby(c: &mut Ctx, m: &Model, size: f32, x: f32, y: f32) {
    if c.dry {
        return;
    }
    let s = c.s;
    let (px, py, pw) = ((x * s).round() as i32, (y * s).round() as i32, (size * s).round() as u32);
    c.art.docked_at.push((px, py, pw));
    if let Some(pose) = m.tabby {
        c.art.tabby(pw).draw_pose(c.pm, pose, px, py);
    }
}

/// The tabbies sitting in the bar, then the typing speed
fn critters(c: &mut Ctx, m: &Model, hover: Option<Hit>, x: f32, hits: &mut Hits) -> f32 {
    let t = c.theme;
    let h = t.height as f32;
    let ts = t.text_size;
    let wpm = if t.show_wpm { format!("{} wpm", m.wpm) } else { String::new() };
    let ww = if wpm.is_empty() { -4.0 } else { c.text_w(&wpm, ts - 1.0) };
    let size = tabby_size(t);
    let cw = m.docked as f32 * (size + 2.0) + ww + 18.0;
    hover_pill(c, hover == Some(Hit::Cat), x, cw);
    let mut cx = x + 8.0;
    for _ in 0..m.docked {
        tabby(c, m, size, cx, (h - size * crate::tabby::ASPECT) / 2.0);
        cx += size + 2.0;
    }
    if !wpm.is_empty() {
        let col = if m.wpm > 0 { t.fg_dim } else { t.fg_faint };
        c.text(&wpm, cx + 2.0, 0.0, h, ts - 1.0, col);
    }
    hits.items.push((Hit::Cat, x, x + cw));
    cw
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

/// The battery icon's size: the body and the terminal
const BATTERY_W: f32 = 28.0;
const BATTERY_H: f32 = 14.0;

/// The battery icon, left edge at x, centred on cy
fn battery(c: &mut Ctx, x: f32, cy: f32, b: &crate::sys::Battery, col: Rgba) {
    if c.dry {
        return;
    }
    let s = c.s;
    let (w, h) = ((BATTERY_W * s).round() as u32, (BATTERY_H * s).round() as u32);
    if let Some(pm) = c.art.battery(w, h, b.percent, b.charging, col) {
        crate::art::blit(c.pm, pm, (x * s).round() as i32, (cy * s - h as f32 / 2.0).round() as i32);
    }
}

/// A bell: dome, rim and clapper
fn bell(c: &mut Ctx, cx: f32, cy: f32, col: Rgba) {
    c.fill(col, |pb, s| {
        pb.move_to((cx - 6.0) * s, (cy + 4.0) * s);
        pb.quad_to((cx - 4.5) * s, (cy + 2.0) * s, (cx - 4.5) * s, (cy - 1.0) * s);
        pb.quad_to((cx - 4.5) * s, (cy - 7.0) * s, cx * s, (cy - 7.0) * s);
        pb.quad_to((cx + 4.5) * s, (cy - 7.0) * s, (cx + 4.5) * s, (cy - 1.0) * s);
        pb.quad_to((cx + 4.5) * s, (cy + 2.0) * s, (cx + 6.0) * s, (cy + 4.0) * s);
        pb.close();
    });
    c.circle(cx, cy + 6.0, 1.8, col);
}

/// The workspace strip along a horizontal bar, from x0
fn workspaces(c: &mut Ctx, m: &Model, hover: Option<Hit>, x0: f32, hits: &mut Hits) -> f32 {
    strip(c, m, hover, x0, hits, false)
}

/// Workspace `id`'s slot as it is now, and how much of the bar it takes: its shape's length or its
/// label's, whichever is longer, plus the spacing
fn ws_slot(c: &mut Ctx, m: &Model, id: i32, vertical: bool) -> (crate::wsanim::Slot, f32) {
    use crate::wsanim::{state, Look, Slot};
    let ws = &c.theme.ws;
    let slot = m.ws_slots.get(id as usize - 1).cloned().unwrap_or_else(|| Slot::still(ws.target(state(&m.ws, id), id)));
    let label_w = |c: &mut Ctx, l: &Look| label_extent(c, &l.label, id, l.label_size, vertical);
    let (lw0, lw1) = (label_w(c, &slot.from), label_w(c, &slot.to));
    let ext = slot.now().length.max(lw0 + (lw1 - lw0) * slot.t) + ws.spacing;
    (slot, ext)
}

/// The workspaces along the bar from `start`: with `workspaces.split`, a pill per display, all the
/// same length, each with the display's name and its own workspaces; else one plain run of slots
fn strip(c: &mut Ctx, m: &Model, hover: Option<Hit>, start: f32, hits: &mut Hits, vertical: bool) -> f32 {
    const PAD: f32 = 10.0;
    const LABEL_GAP: f32 = 6.0;
    const PILL_GAP: f32 = 8.0;
    let t = c.theme;
    let last = m.ws.occupied.iter().copied().chain([m.ws.active]).max().unwrap_or(1).max(t.ws.shown);
    let groups = if t.ws.split.is_some() { m.ws.groups(last) } else { Vec::new() };
    let mut p = start;
    let Some(pill) = t.ws.split.filter(|_| !groups.is_empty()) else {
        for id in 1..=last {
            p += slot(c, m, hover, id, p, hits, vertical);
        }
        hits.items.insert(0, (Hit::Workspaces, start, p));
        return p - start;
    };

    let cross = if vertical { t.width } else { t.height } as f32;
    let thick = if vertical { cross - 6.0 } else { (cross - 12.0).max(cross * 0.6) };
    // the name's size (shrunk to fit across a side bar) and the room it takes along the bar
    let size = t.ws.split_label;
    let names: Vec<(f32, f32)> = groups
        .iter()
        .map(|(name, _)| {
            let w = c.text_w(name, size);
            let px = if vertical { size * ((thick - 4.0) / w).min(1.0) } else { size };
            (px, w * px / size)
        })
        .collect();
    let label = if vertical { size * 1.4 } else { names.iter().fold(0.0, |a, n| n.1.max(a)) };
    let runs: Vec<f32> = groups.iter().map(|(_, ids)| ids.iter().map(|id| ws_slot(c, m, *id, vertical).1).sum()).collect();
    let run = runs.iter().copied().fold(0.0, f32::max);
    // the slots carry half their spacing at the ends already
    let len = PAD + label + LABEL_GAP + run + (PAD - t.ws.spacing / 2.0).max(0.0);
    for (i, (name, ids)) in groups.iter().enumerate() {
        if i > 0 {
            p += PILL_GAP;
        }
        let across = (cross - thick) / 2.0;
        let col = if *name == m.here { t.fg } else { t.fg_dim };
        let (px, w) = names[i];
        if vertical {
            c.rounded(across, p, thick, len, (thick / 2.0).min(14.0), pill);
            c.text(name, (cross - w) / 2.0, p + PAD, label, px, col);
        } else {
            c.rounded(p, across, len, thick, thick / 2.0, pill);
            c.text(name, p + PAD, 0.0, cross, px, col);
        }
        let mut at = p + PAD + label + LABEL_GAP + (run - runs[i]) / 2.0;
        for id in ids {
            at += slot(c, m, hover, *id, at, hits, vertical);
        }
        p += len;
    }
    hits.items.insert(0, (Hit::Workspaces, start, p));
    p - start
}

/// One workspace's slot at `p`: a rounded rectangle and a label, in the look of its state (active,
/// occupied, empty), part way through a change while it animates. Returns its extent.
fn slot(c: &mut Ctx, m: &Model, hover: Option<Hit>, id: i32, p: f32, hits: &mut Hits, vertical: bool) -> f32 {
    let t = c.theme;
    let ws = &t.ws;
    let cross = if vertical { t.width } else { t.height } as f32;
    // (along, across) to (x, y)
    let xy = |a: f32, b: f32| if vertical { (b, a) } else { (a, b) };
    let (slot, ext) = ws_slot(c, m, id, vertical);
    let look = slot.now();
    let mid = p + ext / 2.0;
    let cc = cross / 2.0;
    if hover == Some(Hit::Workspace(id))
        && let Some(col) = ws.hover
    {
        let inset = if ws.split.is_some() { 20.0 } else { 12.0 };
        let across = if vertical { (t.height as f32 - 12.0).min(cross - 8.0) } else { cross - inset }.max(4.0);
        let (x, y) = xy(p + 1.0, cc - across / 2.0);
        let (w, h) = xy(ext - 2.0, across);
        c.rounded(x, y, w, h, across / 2.0, col);
    }
    if look.colour.3 > 0 && look.length > 0.0 && look.thickness > 0.0 {
        let (w, h) = xy(look.length, look.thickness);
        let (x, y) = xy(mid - look.length / 2.0, cc - look.thickness / 2.0);
        let r = look.radius.min(w.min(h) / 2.0);
        if look.outline > 0.0 {
            c.rounded_ring(x, y, w, h, r, look.outline, look.colour);
        } else {
            c.rounded(x, y, w, h, r, look.colour);
        }
    }
    let (lx, ly) = xy(mid, cc);
    if slot.from.label == slot.to.label {
        ws_icon(c, &look.label, id, lx, ly, look.label_size, look.label_colour, m.paw);
    } else {
        // a new label fades in over the old one fading out
        let fade = |col: Rgba, a: f32| Rgba(col.0, col.1, col.2, (col.3 as f32 * a).round() as u8);
        ws_icon(c, &slot.from.label, id, lx, ly, look.label_size, fade(look.label_colour, 1.0 - slot.t), m.paw);
        ws_icon(c, &slot.to.label, id, lx, ly, look.label_size, fade(look.label_colour, slot.t), m.paw);
    }
    hits.items.push((Hit::Workspace(id), p, p + ext));
    ext
}

/// How much room a label takes along the bar
fn label_extent(c: &mut Ctx, label: &Icon, id: i32, size: f32, vertical: bool) -> f32 {
    match label {
        Icon::None => 0.0,
        Icon::Number if vertical => size,
        Icon::Number => c.text_w(&id.to_string(), size),
        Icon::Text(_) if vertical => size,
        Icon::Text(s) => {
            let sc = c.s;
            match c.art.icon_font.as_mut() {
                Some(font) => font.width(s, size * sc) / sc,
                None => c.text_w(s, size),
            }
        }
        Icon::Pacman | Icon::Ghost | Icon::Nixos | Icon::NixosMono | Icon::Image(_) => size,
    }
}

/// One workspace's label, centred on (cx, cy), `size` high
fn ws_icon(c: &mut Ctx, icon: &Icon, id: i32, cx: f32, cy: f32, size: f32, col: Rgba, paw: crate::art::Paw) {
    if col.3 == 0 {
        return;
    }
    let box_h = size * 1.6;
    match icon {
        Icon::None => {}
        Icon::Number => {
            let label = id.to_string();
            let tw = c.text_w(&label, size);
            c.text(&label, cx - tw / 2.0, cy - box_h / 2.0, box_h, size, col);
        }
        Icon::Pacman => pacman(c, cx, cy, size * 0.5, col, paw),
        Icon::Ghost => ghost(c, cx, cy, size * 0.5, col),
        Icon::Text(s) => {
            let sc = c.s;
            if c.dry {
                return;
            }
            if let Some(font) = c.art.icon_font.as_mut() {
                let w = font.width(s, size * sc) / sc;
                font.draw_centred_v(c.pm, s, (cx - w / 2.0) * sc, (cy - box_h / 2.0) * sc, box_h * sc, size * sc, col);
            } else {
                let tw = c.text_w(s, size);
                c.text(s, cx - tw / 2.0, cy - box_h / 2.0, box_h, size, col);
            }
        }
        Icon::Nixos | Icon::NixosMono | Icon::Image(_) => {
            if c.dry {
                return;
            }
            let px = (size * c.s).round() as u32;
            let tint = matches!(icon, Icon::NixosMono).then_some(col);
            let src = match icon {
                Icon::Nixos => crate::art::IconSrc::Nixos,
                Icon::NixosMono => crate::art::IconSrc::NixosWhite,
                Icon::Image(p) => crate::art::IconSrc::File(p.clone()),
                _ => return,
            };
            let sc = c.s;
            if let Some(pm) = c.art.icon(&src, px, tint) {
                let (w, h) = (pm.width() as f32, pm.height() as f32);
                crate::art::blit(c.pm, pm, (cx * sc - w / 2.0).round() as i32, (cy * sc - h / 2.0).round() as i32);
            }
        }
    }
}

/// Pac-Man facing right, chomping with the typing: mouth wide on one paw, nearly shut on the other
fn pacman(c: &mut Ctx, cx: f32, cy: f32, r: f32, col: Rgba, paw: crate::art::Paw) {
    use std::f32::consts::PI;
    let mouth = match paw {
        crate::art::Paw::Left => 0.30 * PI,
        crate::art::Paw::Right => 0.06 * PI,
        crate::art::Paw::Rest => 0.20 * PI,
    };
    c.fill(col, |pb, s| {
        pb.move_to(cx * s, cy * s);
        let steps = 24;
        for i in 0..=steps {
            let a = mouth + (2.0 * PI - 2.0 * mouth) * i as f32 / steps as f32;
            pb.line_to((cx + r * a.cos()) * s, (cy + r * a.sin()) * s);
        }
        pb.close();
    });
}

/// A ghost: a dome on a skirt with three points, two eyes looking right
fn ghost(c: &mut Ctx, cx: f32, cy: f32, r: f32, col: Rgba) {
    use std::f32::consts::PI;
    let (top, bottom) = (cy - r * 0.95, cy + r);
    let dome_cy = top + r * 0.85;
    c.fill(col, |pb, s| {
        pb.move_to((cx - r * 0.85) * s, bottom * s);
        pb.line_to((cx - r * 0.85) * s, dome_cy * s);
        let steps = 16;
        for i in 0..=steps {
            let a = PI + PI * i as f32 / steps as f32;
            pb.line_to((cx + r * 0.85 * a.cos()) * s, (dome_cy + r * 0.85 * a.sin()) * s);
        }
        pb.line_to((cx + r * 0.85) * s, bottom * s);
        // the skirt: three points along the bottom
        let w = r * 1.7 / 6.0;
        for i in 0..6 {
            let x = cx + r * 0.85 - w * (i + 1) as f32;
            let y = if i % 2 == 0 { bottom - r * 0.3 } else { bottom };
            pb.line_to(x * s, y * s);
        }
        pb.close();
    });
    let white = Rgba::hex(0xffffff);
    let pupil = Rgba::hex(0x2040c0);
    for ex in [cx - r * 0.33, cx + r * 0.33] {
        c.circle(ex, cy - r * 0.15, r * 0.24, white);
        c.circle(ex + r * 0.1, cy - r * 0.15, r * 0.12, pupil);
    }
}

/// The hover details of a vertical bar, in their own small surface
pub fn draw_tooltip(c: &mut Ctx, w: f32, h: f32, text: &str) {
    let t = c.theme;
    draw::clear(c.pm, Rgba(0, 0, 0, 0));
    c.rounded(0.0, 0.0, w, h, 8.0, t.bg);
    c.text(text, 10.0, 0.0, h, t.text_size, t.fg_dim);
}

// ---- the bar on the left or right ------------------------------------------------------------

fn draw_vertical(c: &mut Ctx, h: f32, m: &Model, hover: Option<Hit>) -> Hits {
    let t = c.theme;
    draw::clear(c.pm, t.bg);
    let mut hits = Hits::default();
    for (mods, side) in sections(t, m) {
        let mut scratch = Hits::default();
        c.dry = true;
        let heights: Vec<f32> = mods.iter().map(|md| item_v(c, *md, m, hover, 0.0, &mut scratch)).collect();
        c.dry = false;
        let shown = heights.iter().filter(|h| **h > 0.0).count();
        let total: f32 = heights.iter().sum::<f32>() + t.gap * shown.saturating_sub(1) as f32;
        let mut y = match side {
            Side::Left => t.padding,
            Side::Centre => ((h - total) / 2.0).round(),
            Side::Right => h - t.padding - total,
        };
        for (md, mh) in mods.iter().zip(heights) {
            if mh > 0.0 {
                item_v(c, *md, m, hover, y, &mut hits);
                y += mh + t.gap;
            }
        }
    }
    hits
}

/// Draws one item in its stacked form from y down (or measures it); returns its height
fn item_v(c: &mut Ctx, md: Module, m: &Model, hover: Option<Hit>, y: f32, hits: &mut Hits) -> f32 {
    let w = c.theme.width as f32;
    let (hit, h) = match md {
        Module::Workspaces => return workspaces_v(c, m, hover, y, hits),
        // a name has no room across a side bar
        Module::Window => return 0.0,
        Module::Clock => (Hit::Clock, clock_v(c, m, hover, y)),
        Module::Critters => (Hit::Cat, critters_v(c, m, hover, y)),
        Module::Wifi => {
            hover_pill_v(c, hover == Some(Hit::Wifi), y, 30.0);
            let t = c.theme;
            match m.net {
                crate::sys::Net::Wifi(q) => wifi(c, w / 2.0, y + 21.0, q, t.fg, t.fg_faint),
                crate::sys::Net::Wired => ethernet(c, w / 2.0, y + 15.0, t.fg),
                crate::sys::Net::Offline => wifi(c, w / 2.0, y + 21.0, 0, t.fg_faint, t.fg_faint),
            }
            (Hit::Wifi, 30.0)
        }
        Module::Notifications => {
            hover_pill_v(c, hover == Some(Hit::Notifs), y, 30.0);
            let t = c.theme;
            let (cx, cy) = (w / 2.0, y + 15.0);
            bell(c, cx, cy, if m.dnd { t.fg_faint } else { t.fg });
            if m.notif_count > 0 && !m.dnd {
                c.circle(cx + 5.5, cy - 6.0, 3.0, t.urgent);
            }
            if m.dnd {
                c.stroke(1.6, t.fg_faint, |pb, s| {
                    pb.move_to((cx - 7.0) * s, (cy - 7.0) * s);
                    pb.line_to((cx + 7.0) * s, (cy + 7.0) * s);
                });
            }
            (Hit::Notifs, 30.0)
        }
        Module::LaptopKeyboard => {
            let Some(off) = m.laptop_kb else { return 0.0 };
            hover_pill_v(c, hover == Some(Hit::LaptopKb), y, 30.0);
            laptop_kb_icon(c, w / 2.0, y + 15.0, off);
            (Hit::LaptopKb, 30.0)
        }
        Module::Battery => {
            let Some(b) = &m.battery else { return 0.0 };
            let t = c.theme;
            let col = battery_colour(t, b);
            let label = if t.bat_percent { b.percent.to_string() } else { String::new() };
            let bh = if label.is_empty() { 26.0 } else { 26.0 + t.text_size + 2.0 };
            hover_pill_v(c, hover == Some(Hit::Battery), y, bh);
            battery(c, (w - BATTERY_W) / 2.0, y + 13.0, b, col);
            if !label.is_empty() {
                let lw = c.text_w(&label, t.text_size - 1.0);
                c.text(&label, (w - lw) / 2.0, y + 22.0, t.text_size + 2.0, t.text_size - 1.0, col);
            }
            (Hit::Battery, bh)
        }
    };
    hits.items.push((hit, y, y + h));
    h
}

fn hover_pill_v(c: &mut Ctx, on: bool, y: f32, h: f32) {
    if on {
        let col = c.theme.pill;
        let w = c.theme.width as f32 - 8.0;
        c.rounded(4.0, y + 1.0, w, h - 2.0, (w / 2.0).min(h / 2.0 - 1.0).min(12.0), col);
    }
}

/// The time, one line per line of `clock.vertical_format`, each centred
fn clock_v(c: &mut Ctx, m: &Model, hover: Option<Hit>, y: f32) -> f32 {
    let t = c.theme;
    let w = t.width as f32;
    let lh = (t.clock_size * 1.25).round();
    let lines: Vec<&str> = m.time.lines().collect();
    let h = lines.len().max(1) as f32 * lh + 12.0;
    hover_pill_v(c, hover == Some(Hit::Clock), y, h);
    for (i, line) in lines.iter().enumerate() {
        let lw = c.text_w(line, t.clock_size);
        c.text(line, (w - lw) / 2.0, y + 6.0 + i as f32 * lh, lh, t.clock_size, t.clock);
    }
    h
}

/// The tabbies one under another, shrunk to the bar's width if need be, the typing speed under
fn critters_v(c: &mut Ctx, m: &Model, hover: Option<Hit>, y: f32) -> f32 {
    let t = c.theme;
    let w = t.width as f32;
    let size = tabby_size(t);
    let ch = size * crate::tabby::ASPECT;
    let ts = t.text_size - 2.0;
    let wpm = if t.show_wpm { m.wpm.to_string() } else { String::new() };
    let text_h = if wpm.is_empty() { 0.0 } else { ts + 4.0 };
    let h = m.docked as f32 * (ch + 2.0) + text_h + 10.0;
    hover_pill_v(c, hover == Some(Hit::Cat), y, h);
    let mut cy = y + 5.0;
    for _ in 0..m.docked {
        tabby(c, m, size, (w - size) / 2.0, cy);
        cy += ch + 2.0;
    }
    if !wpm.is_empty() {
        let col = if m.wpm > 0 { t.fg_dim } else { t.fg_faint };
        let lw = c.text_w(&wpm, ts);
        c.text(&wpm, (w - lw) / 2.0, cy, text_h, ts, col);
    }
    h
}

/// The workspace strip down a vertical bar, from y0
fn workspaces_v(c: &mut Ctx, m: &Model, hover: Option<Hit>, y0: f32, hits: &mut Hits) -> f32 {
    strip(c, m, hover, y0, hits, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vertical bar stacks its sections: workspaces from the top, the right section at the bottom
    #[test]
    fn vertical_layout() {
        let theme = Theme::parse("[bar]\nposition = \"left\"").unwrap();
        let Some(font) = crate::theme::font_path(&theme.font) else { return };
        let mut text = Text::load(&font).unwrap();
        let mut art = crate::art::Art::new(None);
        let mut pm = Pixmap::new(44, 900).unwrap();
        let m = Model { time: "17\n22".into(), ws: crate::hypr::Workspaces { active: 2, occupied: vec![1], ..Default::default() }, ..Default::default() };
        let mut c = Ctx { pm: &mut pm, text: &mut text, s: 1.0, theme: &theme, art: &mut art, dry: false };
        let hits = draw(&mut c, 900.0, &m, None);
        let (w0, w1) = hits.span(Hit::Workspaces).unwrap();
        assert_eq!(w0, theme.padding);
        assert_eq!(hits.span(Hit::Workspace(1)).unwrap().0, w0);
        assert!(w1 > w0 + 9.0 * theme.ws.spacing);
        let (c0, c1) = hits.span(Hit::Clock).unwrap();
        assert!((c0 + c1 - 900.0).abs() < 2.0, "clock centred: {c0}..{c1}");
        assert_eq!(hits.span(Hit::Notifs).unwrap().1, 900.0 - theme.padding);
        assert_eq!(hits.at(c0 + 1.0), Some(Hit::Clock));
    }

    /// Two displays: the second pill starts its slots exactly one pill further on, though the
    /// first holds the longer active slot
    #[test]
    fn a_pill_per_display() {
        let theme = Theme::parse("[layout]\nleft = [\"window\", \"workspaces\"]").unwrap();
        let Some(font) = crate::theme::font_path(&theme.font) else { return };
        let mut text = Text::load(&font).unwrap();
        let mut art = crate::art::Art::new(None);
        let mut pm = Pixmap::new(1600, 34).unwrap();
        let homes = (1..=10).map(|i| (i, if i < 6 { "eDP-1" } else { "HDMI-A-1" }.to_string())).collect();
        let ws = crate::hypr::Workspaces { active: 2, homes, ..Default::default() };
        let m = Model { ws, app: Some("Files".into()), ..Default::default() };
        let mut c = Ctx { pm: &mut pm, text: &mut text, s: 1.0, theme: &theme, art: &mut art, dry: false };
        let hits = draw(&mut c, 1600.0, &m, None);
        let (s0, s1) = hits.span(Hit::Workspaces).unwrap();
        assert_eq!(s0, theme.padding + theme.window_w);
        let mid = |a, b| (hits.span(Hit::Workspace(a)).unwrap().0 + hits.span(Hit::Workspace(b)).unwrap().1) / 2.0;
        let pitch = (s1 - s0 + 8.0) / 2.0;
        assert!((mid(6, 10) - mid(1, 5) - pitch).abs() < 0.1);
        assert_eq!(hits.at(hits.span(Hit::Workspace(6)).unwrap().0 - 5.0), Some(Hit::Workspaces), "between: the strip, to scroll");
    }
}
