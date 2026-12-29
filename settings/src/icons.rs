//! Line icons on a 24-unit grid, served to GPUI as SVG files.

use gpui::{AssetSource, Hsla, Result, SharedString, Svg, prelude::*, px, svg};
use std::borrow::Cow;

macro_rules! icons {
    ($($name:ident $body:literal)*) => {
        $(pub const $name: &str = concat!("icons/", stringify!($name), ".svg");)*
        const BODIES: &[(&str, &str)] = &[$(($name, $body)),*];
    };
}

icons! {
    WIFI r#"<path d="M3 9.500a13 13 0 0 1 18 0M6 13a8.700 8.700 0 0 1 12 0M9 16.300a4.300 4.300 0 0 1 6 0"/><path d="M12 19.300h.01" stroke-width="2.600"/>"#
    SOUND r#"<path d="M4 9.500v5h3.500L12 18.500v-13L7.500 9.500zM15.500 9a4.200 4.200 0 0 1 0 6M18 6.500a7.800 7.800 0 0 1 0 11"/>"#
    MUTED r#"<path d="M4 9.500v5h3.500L12 18.500v-13L7.500 9.500zM16 9.800l4.500 4.500M20.500 9.800L16 14.300"/>"#
    MIC r#"<rect x="9" y="3.500" width="6" height="11" rx="3"/><path d="M5.500 11.500a6.500 6.500 0 0 0 13 0M12 18v3"/>"#
    MIC_OFF r#"<rect x="9" y="3.500" width="6" height="11" rx="3"/><path d="M5.500 11.500a6.500 6.500 0 0 0 13 0M12 18v3M4 4l16 16"/>"#
    PICTURE r#"<rect x="3.500" y="4.500" width="17" height="15" rx="2.500"/><circle cx="8.800" cy="9.500" r="1.500"/><path d="M4 17l5-4.500 3.500 3 3-2.500 5 4"/>"#
    LOCK r#"<rect x="5.500" y="10.500" width="13" height="9.500" rx="2.500"/><path d="M8.500 10.500V8a3.500 3.500 0 0 1 7 0v2.500"/>"#
    CHECK r#"<path d="M5 12.500l4.500 4.500L19 7.500"/>"#
    EYE r#"<path d="M2.500 12S6 5.500 12 5.500 21.500 12 21.500 12 18 18.500 12 18.500 2.500 12 2.500 12z"/><circle cx="12" cy="12" r="3"/>"#
    REFRESH r#"<path d="M19.500 12a7.500 7.500 0 1 1-2.300-5.400M19.500 3.500v4h-4"/>"#
    FOLDER r#"<path d="M3.500 7A1.500 1.500 0 0 1 5 5.500h4l2 2.500h8A1.500 1.500 0 0 1 20.500 9.500v8A1.500 1.500 0 0 1 19 19H5a1.500 1.500 0 0 1-1.500-1.500z"/>"#
    CLOSE r#"<path d="M7 7l10 10M17 7L7 17"/>"#
    CABLE r#"<rect x="4" y="4.500" width="16" height="12" rx="2.500"/><path d="M8 4.500v4M12 4.500v4M16 4.500v4M12 16.500v4"/>"#
    MINUS r#"<path d="M5.500 12h13"/>"#
    BACK r#"<path d="M14 7l-5 5 5 5"/>"#
    FORWARD r#"<path d="M10 7l5 5-5 5"/>"#
    BAR r#"<rect x="3.500" y="4.500" width="17" height="15" rx="2.500"/><path d="M3.500 9h17M6.500 6.800h2M15.500 6.800h2"/>"#
    PLUS r#"<path d="M12 5.500v13M5.500 12h13"/>"#
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(BODIES.iter().find(|(i, _)| *i == path).map(|(_, body)| {
            Cow::Owned(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><g fill="none" stroke="#000" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{body}</g></svg>"##).into_bytes())
        }))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(BODIES.iter().filter(|(i, _)| i.starts_with(path)).map(|(i, _)| (*i).into()).collect())
    }
}

pub fn icon(i: &'static str, size: f32, color: impl Into<Hsla>) -> Svg {
    svg().path(i).size(px(size)).flex_none().text_color(color.into())
}
