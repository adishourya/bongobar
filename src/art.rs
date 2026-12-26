//! Pictures: the workspace icons (SVG or PNG, rasterised once per size and tint) and the tabby's
//! frames, scaled once per size on screen.

use std::collections::HashMap;

use resvg::usvg;
use tiny_skia::{Pixmap, PixmapPaint, PremultipliedColorU8, Transform};

use crate::draw::Rgba;

/// Which paw is on a key: the pacman workspace icon chomps along with it
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Paw {
    #[default]
    Rest,
    Left,
    Right,
}

/// Where a workspace icon's picture comes from
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum IconSrc {
    /// The NixOS snowflake in its two blues (nixos-artwork, CC-BY 4.0)
    Nixos,
    /// The same in white, for tinting
    NixosWhite,
    /// An .svg or .png of the user's
    File(String),
}

/// An icon at a size, maybe tinted
type IconKey = (IconSrc, u32, Option<(u8, u8, u8, u8)>);

/// A battery icon: width, height, percent, charging, colour
type BatteryKey = (u32, u32, u8, bool, (u8, u8, u8, u8));

#[derive(Default)]
pub struct Art {
    icons: HashMap<IconKey, Option<Pixmap>>,
    /// A second font for text workspace icons (a Nerd Font, say), when the config names one
    pub icon_font: Option<crate::draw::Text>,
    /// The tabby's frames, one set per width on screen (physical pixels)
    tabbies: HashMap<u32, crate::tabby::Sprites>,
    /// The battery icon as drawn lately
    batteries: HashMap<BatteryKey, Option<Pixmap>>,
    /// Where the last bar drawn placed its docked tabbies: (x, y, width), physical pixels
    pub docked_at: Vec<(i32, i32, u32)>,
}

impl Art {
    pub fn new(icon_font: Option<crate::draw::Text>) -> Self {
        Art { icon_font, ..Default::default() }
    }

    /// The icon fitted into a `size` square (physical pixels), tinted to `tint` if given.
    /// A file that can't be read gives None, and is not tried again until the config changes.
    pub fn icon(&mut self, src: &IconSrc, size: u32, tint: Option<Rgba>) -> Option<&Pixmap> {
        let key = (src.clone(), size, tint.map(|c| (c.0, c.1, c.2, c.3)));
        if !self.icons.contains_key(&key) {
            let pm = render_icon(src, size.max(1)).map(|pm| match tint {
                Some(c) => tinted(&pm, c),
                None => pm,
            });
            self.icons.insert(key.clone(), pm);
        }
        self.icons.get(&key).and_then(Option::as_ref)
    }

    /// The battery icon, `w` by `h` physical pixels
    pub fn battery(&mut self, w: u32, h: u32, percent: u8, charging: bool, col: Rgba) -> Option<&Pixmap> {
        let key = (w, h, percent, charging, (col.0, col.1, col.2, col.3));
        // a few at a time: one per display scale, not one per percent it has been at
        if self.batteries.len() > 8 && !self.batteries.contains_key(&key) {
            self.batteries.clear();
        }
        self.batteries.entry(key).or_insert_with(|| render_battery(w, h, percent, charging, col)).as_ref()
    }

    /// The tabby's frames, `width` physical pixels across
    pub fn tabby(&mut self, width: u32) -> &mut crate::tabby::Sprites {
        self.tabbies.entry(width.max(1)).or_insert_with(|| crate::tabby::Sprites::new(width))
    }

    /// After the config changes: icons are drawn again from their files
    pub fn forget_icons(&mut self) {
        self.icons.clear();
    }

    /// Drops the tabby's frames at sizes no longer on screen (after a resize, say)
    pub fn forget_sizes_except(&mut self, keep: &[u32]) {
        self.tabbies.retain(|w, _| keep.contains(w));
    }
}

/// Draws a picture onto `dst` with its top-left at (x, y)
pub fn blit(dst: &mut Pixmap, frame: &Pixmap, x: i32, y: i32) {
    dst.draw_pixmap(x, y, frame.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

fn render_icon(src: &IconSrc, size: u32) -> Option<Pixmap> {
    let data: Vec<u8> = match src {
        IconSrc::Nixos => include_bytes!("../assets/icons/nix-snowflake.svg").to_vec(),
        IconSrc::NixosWhite => include_bytes!("../assets/icons/nix-snowflake-white.svg").to_vec(),
        IconSrc::File(p) => std::fs::read(p).ok()?,
    };
    let is_png = data.starts_with(b"\x89PNG");
    let mut out = Pixmap::new(size, size)?;
    if is_png {
        let img = Pixmap::decode_png(&data).ok()?;
        let k = size as f32 / img.width().max(img.height()) as f32;
        let (w, h) = (img.width() as f32 * k, img.height() as f32 * k);
        let t = Transform::from_row(k, 0.0, 0.0, k, (size as f32 - w) / 2.0, (size as f32 - h) / 2.0);
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        out.draw_pixmap(0, 0, img.as_ref(), &paint, t, None);
    } else {
        let tree = usvg::Tree::from_data(&data, &usvg::Options::default(), &Default::default()).ok()?;
        let ts = tree.size();
        let k = size as f32 / ts.width().max(ts.height());
        let (w, h) = (ts.width() * k, ts.height() * k);
        let t = Transform::from_row(k, 0.0, 0.0, k, (size as f32 - w) / 2.0, (size as f32 - h) / 2.0);
        resvg::render(&tree, t, &mut out.as_mut());
    }
    Some(out)
}

/// Draws the battery at its exact pixel size, straight edges on whole pixels so they stay sharp at
/// any scale: a soft shell and terminal, the charge as a shaded, rounded bar inside, and a bolt cut
/// out of it while charging
fn render_battery(w: u32, h: u32, percent: u8, charging: bool, col: Rgba) -> Option<Pixmap> {
    let (wf, hf) = (w as f32, h as f32);
    let line = (hf * 0.09).round().max(1.0);
    let gap = line;
    let nub = (hf * 0.13).round().max(1.0);
    // the shell, and the room for the charge inside it
    let bw = wf - nub - line;
    let r = hf * 0.32;
    let (ix, iw, ih) = (line + gap, bw - 2.0 * (line + gap), hf - 2.0 * (line + gap));
    let ir = (r - line - gap / 2.0).max(1.0);
    let level = percent.min(100) as f32 / 100.0;
    let fill = if percent == 0 { 0.0 } else { (iw * level).round().max(line) };
    let shade = |to: f32, k: f32| {
        let m = |v: u8| (v as f32 + (to - v as f32) * k).round() as u8;
        format!("#{:02x}{:02x}{:02x}", m(col.0), m(col.1), m(col.2))
    };
    let (light, base, dark) = (shade(255.0, 0.28), shade(0.0, 0.0), shade(0.0, 0.14));
    let alpha = col.3 as f32 / 255.0;
    // the bolt, on a 10 by 16 grid, a little taller than the charge
    let k = hf * 0.80 / 16.0;
    let (bx, by) = (bw / 2.0 - 5.0 * k, hf / 2.0 - 8.0 * k);
    let bolt = "M6.4 0 L0.6 9 H4.5 L3.6 16 L9.4 6.6 H5.5 Z";
    let (cut, over) = if charging {
        (
            format!(r##"<path d="{bolt}" transform="translate({bx} {by}) scale({k})" fill="#000" stroke="#000" stroke-width="3.4" stroke-linejoin="round"/>"##),
            format!(r##"<path d="{bolt}" transform="translate({bx} {by}) scale({k})" fill="{light}" stroke="{light}" stroke-width="0.7" stroke-linejoin="round"/>"##),
        )
    } else {
        Default::default()
    };
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
<defs>
<linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{light}"/><stop offset="0.5" stop-color="{base}"/><stop offset="1" stop-color="{dark}"/></linearGradient>
<clipPath id="in"><rect x="{ix}" y="{ix}" width="{iw}" height="{ih}" rx="{ir}"/></clipPath>
<mask id="cut" maskUnits="userSpaceOnUse" x="0" y="0" width="{w}" height="{h}"><rect width="{w}" height="{h}" fill="#fff"/>{cut}</mask>
</defs>
<g opacity="{alpha}">
<g mask="url(#cut)">
<rect x="{half}" y="{half}" width="{sw}" height="{sh}" rx="{sr}" fill="{base}" fill-opacity="0.12" stroke="{base}" stroke-opacity="0.6" stroke-width="{line}"/>
<path d="M{nx} {ny0} a{nub} {nr} 0 0 1 0 {nh} z" fill="{base}" fill-opacity="0.6"/>
<g clip-path="url(#in)"><rect x="{ix}" y="{ix}" width="{fill}" height="{ih}" rx="{fr}" fill="url(#g)"/></g>
</g>
{over}
</g>
</svg>"##,
        half = line / 2.0,
        sw = bw - line,
        sh = hf - line,
        sr = r - line / 2.0,
        nx = bw + line,
        ny0 = hf * 0.32,
        nh = hf * 0.36,
        nr = hf * 0.18,
        fr = (hf * 0.08).min(fill / 2.0),
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &Default::default()).ok()?;
    let mut out = Pixmap::new(w, h)?;
    resvg::render(&tree, Transform::identity(), &mut out.as_mut());
    Some(out)
}

/// Every pixel in colour `c`, keeping its coverage
fn tinted(pm: &Pixmap, c: Rgba) -> Pixmap {
    let mut out = pm.clone();
    for px in out.pixels_mut() {
        let a = px.alpha() as u32 * c.3 as u32 / 255;
        let m = |v: u8| (v as u32 * a / 255) as u8;
        *px = PremultipliedColorU8::from_rgba(m(c.0), m(c.1), m(c.2), a as u8).unwrap_or(*px);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `BATTERY_SHEET=out.png cargo test battery_sheet -- --ignored`: the battery at several charges,
    /// plain, charging and low, at scales 1, 1.33 and 2, to look at
    #[test]
    #[ignore]
    fn battery_sheet() {
        let Ok(path) = std::env::var("BATTERY_SHEET") else { return };
        let mut sheet = Pixmap::new(560, 170).unwrap();
        crate::draw::clear(&mut sheet, Rgba::hex(0x0e0e0e));
        let mut y = 8;
        for s in [1.0_f32, 4.0 / 3.0, 2.0] {
            for (charging, col) in [(false, 0xe5e5e5), (true, 0xa3be8c)] {
                for (i, pct) in [0, 5, 20, 45, 70, 95, 100].into_iter().enumerate() {
                    let col = if !charging && pct <= 20 { 0xbf616a } else { col };
                    let pm = render_battery((28.0 * s).round() as u32, (14.0 * s).round() as u32, pct, charging, Rgba::hex(col)).unwrap();
                    blit(&mut sheet, &pm, 8 + i as i32 * 78, y);
                }
                y += (14.0 * s) as i32 + 8;
            }
        }
        sheet.save_png(path).unwrap();
    }

    #[test]
    fn a_fuller_battery_has_more_ink() {
        let ink = |pct| render_battery(37, 19, pct, false, Rgba::hex(0xffffff)).unwrap().pixels().iter().map(|p| p.alpha() as u32).sum::<u32>();
        assert!(ink(0) < ink(30) && ink(30) < ink(60) && ink(60) < ink(100));
    }
}
