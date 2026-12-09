//! The critters' artwork: SVGs compiled into the binary, parsed on first use and rasterised once
//! per (kind, paw, size), then reused for every key press.

use std::collections::HashMap;

use resvg::usvg;
use tiny_skia::{Pixmap, PixmapPaint, Transform};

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

#[derive(Default)]
pub struct Art {
    trees: HashMap<(&'static str, Paw), usvg::Tree>,
    frames: HashMap<(&'static str, Paw, u32), Pixmap>,
}

fn kind_key(kind: &str) -> &'static str {
    KINDS.iter().find(|k| **k == kind).copied().unwrap_or("bongo")
}

impl Art {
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
