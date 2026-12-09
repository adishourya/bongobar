//! Colours and the font. Defaults match the Caelestia dark scheme this replaces.

use crate::draw::Rgba;

pub struct Theme {
    pub bg: Rgba,
    pub pill: Rgba,
    pub pill_hi: Rgba,
    pub fg: Rgba,
    pub fg_dim: Rgba,
    pub fg_faint: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub urgent: Rgba,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            bg: Rgba::hex(0x0e0e0e),
            pill: Rgba::hex(0x202020),
            pill_hi: Rgba::hex(0x3b3b3b),
            fg: Rgba::hex(0xe5e5e5),
            fg_dim: Rgba::hex(0xababab),
            fg_faint: Rgba::hex(0x767676),
            accent: Rgba::hex(0xc7c7c7),
            on_accent: Rgba::hex(0x404040),
            urgent: Rgba::hex(0xd78890),
        }
    }
}

/// The font file: $BONGOBAR_FONT, else whatever fontconfig picks for "Martian Grotesk", else any
/// sans it picks. fc-match runs once at startup, so fontconfig is never linked in.
pub fn font_path() -> Option<String> {
    if let Ok(p) = std::env::var("BONGOBAR_FONT") {
        return Some(p);
    }
    for pattern in ["Martian Grotesk", "sans-serif"] {
        let out = std::process::Command::new("fc-match").args(["-f", "%{file}", pattern]).output().ok()?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !path.is_empty() && std::path::Path::new(&path).exists() {
            return Some(path);
        }
    }
    None
}
