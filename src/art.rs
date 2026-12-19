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

#[derive(Default)]
pub struct Art {
    icons: HashMap<IconKey, Option<Pixmap>>,
    /// A second font for text workspace icons (a Nerd Font, say), when the config names one
    pub icon_font: Option<crate::draw::Text>,
    /// The tabby's frames, one set per width on screen (physical pixels)
    tabbies: HashMap<u32, crate::tabby::Sprites>,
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
