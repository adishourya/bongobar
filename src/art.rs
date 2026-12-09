//! The critters' artwork: SVGs compiled into the binary, parsed on first use and rasterised once
//! per (kind, paw, size), then reused for every key press.

use std::collections::HashMap;

use resvg::usvg;
use tiny_skia::{Pixmap, PixmapPaint, PremultipliedColorU8, Transform};

use crate::draw::Rgba;

pub const KINDS: [&str; 6] = ["bongo", "cat", "bunny", "bear", "frog", "penguin"];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Paw {
    #[default]
    Rest,
    Left,
    Right,
}

fn source(kind: &str, paw: Paw) -> &'static [u8] {
    macro_rules! art {
        ($k:literal) => {
            match paw {
                Paw::Rest => include_bytes!(concat!("../assets/critters/", $k, "-rest.svg")).as_slice(),
                Paw::Left => include_bytes!(concat!("../assets/critters/", $k, "-left.svg")).as_slice(),
                Paw::Right => include_bytes!(concat!("../assets/critters/", $k, "-right.svg")).as_slice(),
            }
        };
    }
    match kind {
        "cat" => art!("cat"),
        "bunny" => art!("bunny"),
        "bear" => art!("bear"),
        "frog" => art!("frog"),
        "penguin" => art!("penguin"),
        _ => art!("bongo"),
    }
}

/// Every frame is 200x126, so the size is just the width.
pub const ASPECT: f32 = 126.0 / 200.0;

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

#[derive(Default)]
pub struct Art {
    trees: HashMap<(&'static str, Paw), usvg::Tree>,
    frames: HashMap<(&'static str, Paw, u32), Pixmap>,
    icons: HashMap<IconKey, Option<Pixmap>>,
    /// A second font for text workspace icons (a Nerd Font, say), when the config names one
    pub icon_font: Option<crate::draw::Text>,
}

fn kind_key(kind: &str) -> &'static str {
    KINDS.iter().find(|k| **k == kind).copied().unwrap_or("bongo")
}

impl Art {
    pub fn new(icon_font: Option<crate::draw::Text>) -> Self {
        Art { icon_font, ..Default::default() }
    }

    /// The frame at `width` physical pixels.
    pub fn frame(&mut self, kind: &str, paw: Paw, width: u32) -> Option<&Pixmap> {
        let kind = kind_key(kind);
        let key = (kind, paw, width);
        if !self.frames.contains_key(&key) {
            let tree = match self.trees.entry((kind, paw)) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let t = usvg::Tree::from_data(source(kind, paw), &usvg::Options::default(), &Default::default()).ok()?;
                    e.insert(t)
                }
            };
            let size = tree.size();
            let height = ((width as f32) * ASPECT).round().max(1.0) as u32;
            let mut pm = Pixmap::new(width.max(1), height)?;
            let s = width as f32 / size.width();
            resvg::render(tree, Transform::from_scale(s, s), &mut pm.as_mut());
            self.frames.insert(key, pm);
        }
        self.frames.get(&key)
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

    /// After the config changes: icons are drawn again from their files
    pub fn forget_icons(&mut self) {
        self.icons.clear();
    }

    /// Drops rasterised frames of sizes no longer in use (after a resize).
    pub fn forget_sizes_except(&mut self, keep: &[u32]) {
        self.frames.retain(|(_, _, w), _| keep.contains(w));
    }
}

/// Draws a frame onto `dst` with its top-left at (x, y), optionally tinted to `tint` (the white
/// critters on a light bar would vanish otherwise; the bar keeps them white).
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
