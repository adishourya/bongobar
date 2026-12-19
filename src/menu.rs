//! The sound pack menu: right-click the speaker on a floating tabby for the installed packs and
//! Off, the one playing marked. Logical pixels throughout.

use crate::bar::Ctx;
use crate::draw::{self, Rgba, Text};

const PAD: f32 = 6.0;
const ROW: f32 = 28.0;
const TEXT_X: f32 = 28.0;
const MIN_W: f32 = 170.0;
const MAX_W: f32 = 340.0;

pub struct Item {
    /// The pack's folder; None is Off
    pub pack: Option<String>,
    pub label: String,
    /// Can be picked (a note such as "no packs" can't)
    pub enabled: bool,
}

/// Off, then each pack (folder, name), or a note when there are none
pub fn items(packs: Vec<(String, String)>) -> Vec<Item> {
    let mut out = vec![Item { pack: None, label: "Off".into(), enabled: true }];
    if packs.is_empty() {
        out.push(Item { pack: None, label: "No sound packs installed".into(), enabled: false });
    }
    out.extend(packs.into_iter().map(|(p, name)| Item { pack: Some(p), label: name, enabled: true }));
    out
}

/// The menu's logical size for these items, its text at `px` and scale `s`
pub fn size(text: &mut Text, s: f32, px: f32, items: &[Item]) -> (u32, u32) {
    let widest = items.iter().map(|i| text.width(&i.label, px * s) / s).fold(0.0, f32::max);
    let w = (TEXT_X + widest + 16.0).clamp(MIN_W, MAX_W);
    (w.ceil() as u32, (2.0 * PAD + ROW * items.len() as f32).ceil() as u32)
}

/// The item under y, if it can be picked
pub fn hit(items: &[Item], y: f32) -> Option<usize> {
    let i = ((y - PAD) / ROW).floor();
    (i >= 0.0 && (i as usize) < items.len() && items[i as usize].enabled).then_some(i as usize)
}

/// Draws the menu: `current` is the item playing (Off when sound is off)
pub fn draw(c: &mut Ctx, w: f32, h: f32, items: &[Item], current: Option<usize>, hover: Option<usize>) {
    let t = c.theme;
    draw::clear(c.pm, Rgba(0, 0, 0, 0));
    c.rounded(0.0, 0.0, w, h, 10.0, t.bg);
    for (i, it) in items.iter().enumerate() {
        let y = PAD + ROW * i as f32;
        if hover == Some(i) {
            c.rounded(4.0, y + 1.0, w - 8.0, ROW - 2.0, 7.0, t.pill_hi);
        }
        if current == Some(i) {
            c.circle(TEXT_X / 2.0 + 1.0, y + ROW / 2.0, 3.5, t.accent);
        }
        let col = if !it.enabled { t.fg_faint } else if current == Some(i) { t.fg } else { t.fg_dim };
        c.text(&it.label, TEXT_X, y, ROW, t.text_size, col);
        // a line under Off
        if i == 0 && items.len() > 1 {
            c.rounded(10.0, y + ROW - 0.5, w - 20.0, 1.0, 0.5, t.pill);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menu, to look at: `MENU_PNG=out.png cargo test --release menu_sheet -- --ignored`
    #[test]
    #[ignore]
    fn menu_sheet() {
        let theme = crate::theme::Theme::default();
        let font = crate::theme::font_path(&theme.font).expect("font");
        let mut text = Text::load(&font).expect("font");
        let mut art = crate::art::Art::new(None);
        let s = 2.0;
        let it = items(vec![
            ("cherrymx-blue-pbt".into(), "Cherry MX Blue - PBT keycaps".into()),
            ("eg-oreo".into(), "EG Oreo".into()),
            ("topre-purple-hybrid-pbt".into(), "Topre Purple Hybrid - PBT keycaps".into()),
        ]);
        let (w, h) = size(&mut text, s, theme.text_size, &it);
        let mut pm = tiny_skia::Pixmap::new((w as f32 * s) as u32, (h as f32 * s) as u32).unwrap();
        let mut c = Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
        draw(&mut c, w as f32, h as f32, &it, Some(2), Some(1));
        pm.save_png(std::env::var("MENU_PNG").unwrap_or("menu.png".into())).unwrap();
    }

    #[test]
    fn rows_and_notes() {
        let it = items(vec![("a".into(), "A".into()), ("b".into(), "B".into())]);
        assert_eq!(it.len(), 3);
        assert_eq!(hit(&it, PAD + 1.0), Some(0));
        assert_eq!(hit(&it, PAD + ROW * 2.5), Some(2));
        assert_eq!(hit(&it, PAD + ROW * 3.5), None);
        assert_eq!(hit(&it, 1.0), None);
        let none = items(Vec::new());
        assert_eq!(hit(&none, PAD + ROW * 1.5), None, "the note can't be picked");
    }
}
