//! The colours and the font: the bar's, from bongobar's settings, so the two look like one.

use gpui::{Hsla, SharedString, rgba};

#[derive(Clone, Debug)]
pub struct Theme {
    pub font: SharedString,
    pub back: Hsla,
    /// A card, and what stands on it.
    pub card: Hsla,
    pub raised: Hsla,
    pub text: Hsla,
    pub dim: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub danger: Hsla,
}

/// "#rrggbb" or "#rrggbbaa".
pub fn colour(s: &str) -> Option<Hsla> {
    let h = s.strip_prefix('#')?;
    let n = u32::from_str_radix(h, 16).ok()?;
    match h.len() {
        6 => Some(rgba(n << 8 | 0xff).into()),
        8 => Some(rgba(n).into()),
        _ => None,
    }
}

impl Theme {
    pub fn load() -> Theme {
        Theme::from(&std::fs::read_to_string(crate::barconf::path()).unwrap_or_default())
    }

    fn from(config: &str) -> Theme {
        let t: toml::Table = config.parse().unwrap_or_default();
        let of = |k: &str, usual: &str| t.get("colours").and_then(|c| c.get(k)?.as_str()).and_then(colour).or(colour(usual)).expect("a colour");
        let (back, text) = (of("background", "#0e0e0e"), of("text", "#e5e5e5"));
        let mut card = of("pill", "#202020");
        // Between the window and the pills.
        card.l = (card.l + back.l) / 2.0;
        // A path to a font file is only bongobar's to read.
        let font = t.get("font").and_then(|f| f.as_str()).filter(|f| !f.contains('/')).unwrap_or("Inter").to_string();
        Theme {
            font: font.into(), back, card, raised: of("pill", "#202020").blend(text.alpha(0.05)), text,
            dim: of("text_dim", "#ababab"), faint: of("text_faint", "#767676"), accent: of("accent", "#88c0d0"), on_accent: back.alpha(1.0), danger: of("urgent", "#d78890"),
        }
    }

    pub fn ink(&self, a: f32) -> Hsla {
        self.text.alpha(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_bars_colours() {
        let t = Theme::from("font = \"Martian Grotesk\"\n[colours]\naccent = \"#ff0000\"\ntext = 3\n");
        assert_eq!(t.font.as_ref(), "Martian Grotesk");
        assert_eq!((t.accent, t.text), (colour("#ff0000").unwrap(), colour("#e5e5e5").unwrap()));
        assert_eq!(Theme::from("not toml [").font.as_ref(), "Inter");
    }
}
