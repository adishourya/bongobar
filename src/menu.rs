//! The menus: the sound packs (right-click the speaker on a floating tabby) with the one playing
//! marked, and the focused program's (click its name in the bar). Logical pixels throughout.

use crate::bar::Ctx;
use crate::draw::{self, Rgba, Text};

const PAD: f32 = 6.0;
const ROW: f32 = 28.0;
const TEXT_X: f32 = 28.0;
const MIN_W: f32 = 170.0;
const MAX_W: f32 = 340.0;
/// The workspace numbers in a [`Act::Workspaces`] row
const CHIP: f32 = 30.0;
const CHIP_X: f32 = 12.0;

/// What picking an item does
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Nothing: a note or a heading
    None,
    /// Play the pack in this folder; None is Off
    Pack(Option<String>),
    /// Run a Lua dispatcher
    Dispatch(String),
    /// Caffeine: by hand (true), or for programs (false), the other way
    Caffeine(bool),
    /// A row of workspace numbers, to move the window to one
    Workspaces(Vec<i32>),
}

pub struct Item {
    pub act: Act,
    pub label: String,
    /// A line under it
    pub line: bool,
    /// Marked, as something that is on
    pub on: bool,
}

impl Item {
    fn new(label: impl Into<String>, act: Act) -> Self {
        Item { act, label: label.into(), line: false, on: false }
    }
}

/// The focused program's menu: its own actions, then the window's. `others` is each other display
/// and the workspace it shows.
pub fn app_items(actions: &[(String, String)], w: &crate::hypr::Window, groups: &[(String, Vec<i32>)], others: &[(String, i32)]) -> Vec<Item> {
    use crate::hypr::lua_str;
    let win = format!("window = {}", lua_str(&format!("address:{}", w.address)));
    let mut out: Vec<Item> = actions.iter().map(|(n, cmd)| Item::new(n, Act::Dispatch(format!("exec_cmd({})", lua_str(cmd))))).collect();
    if let Some(i) = out.last_mut() {
        i.line = true;
    }
    let toggle = |on: bool| if on { "unset" } else { "set" };
    let full = w.fullscreen >= 2;
    out.push(Item::new(if w.floating { "Tile" } else { "Float" }, Act::Dispatch(format!("window.float({{ action = \"{}\", {win} }})", toggle(w.floating)))));
    out.push(Item::new(
        if full { "Leave Fullscreen" } else { "Fullscreen" },
        Act::Dispatch(format!("window.fullscreen({{ mode = \"fullscreen\", action = \"{}\", {win} }})", toggle(full))),
    ));
    for (name, ws) in others {
        out.push(Item::new(format!("Move to {name}"), Act::Dispatch(format!("window.move({{ workspace = {ws}, {win} }})"))));
    }
    if let Some(i) = out.last_mut() {
        i.line = true;
    }
    out.push(Item::new("Move to Workspace", Act::None));
    for (_, ids) in groups {
        out.extend(ids.chunks(5).map(|c| Item::new("", Act::Workspaces(c.to_vec()))));
    }
    if let Some(i) = out.last_mut() {
        i.line = true;
    }
    out.push(Item::new("Close Window", Act::Dispatch(format!("window.close({{ {win} }})"))));
    out
}

/// The dispatcher moving window `address` to a workspace
pub fn move_to(address: &str, ws: i32) -> String {
    format!("window.move({{ workspace = {ws}, window = {} }})", crate::hypr::lua_str(&format!("address:{address}")))
}

/// Off, then each pack (folder, name), or a note when there are none
pub fn items(packs: Vec<(String, String)>) -> Vec<Item> {
    let mut out = vec![Item { line: true, ..Item::new("Off", Act::Pack(None)) }];
    if packs.is_empty() {
        out.push(Item::new("No sound packs installed", Act::None));
    }
    out.extend(packs.into_iter().map(|(p, name)| Item::new(name, Act::Pack(Some(p)))));
    out
}

/// Caffeine's: its two switches, then each process keeping the laptop awake
pub fn caffeine_items(st: &crate::caffeine::Status) -> Vec<Item> {
    let mut out = vec![
        Item { on: st.manual, ..Item::new("Stay awake", Act::Caffeine(true)) },
        Item { on: st.auto, line: true, ..Item::new("Automatic, for programs", Act::Caffeine(false)) },
    ];
    out.extend(st.holders.iter().take(12).map(|h| Item::new(format!("{} · {}", h.name, h.pid), Act::None)));
    if st.holders.is_empty() {
        out.push(Item::new("No program needs it now", Act::None));
    }
    out
}

/// Where the labels start: past the mark, in a menu that marks an item
fn text_x(items: &[Item]) -> f32 {
    if items.iter().any(|i| matches!(i.act, Act::Pack(_) | Act::Caffeine(_))) { TEXT_X } else { 16.0 }
}

/// The menu's logical size for these items, its text at `px` and scale `s`
pub fn size(text: &mut Text, s: f32, px: f32, items: &[Item]) -> (u32, u32) {
    let widest = items.iter().map(|i| text.width(&i.label, px * s) / s).fold(0.0, f32::max);
    let w = (text_x(items) + widest + 16.0).clamp(MIN_W, MAX_W);
    (w.ceil() as u32, (2.0 * PAD + ROW * items.len() as f32).ceil() as u32)
}

/// What can be picked at (x, y): an item, and the number in it for a row of workspaces
pub fn hit(items: &[Item], x: f32, y: f32) -> Option<(usize, i32)> {
    let i = ((y - PAD) / ROW).floor();
    let it = items.get((i >= 0.0).then_some(i as usize)?)?;
    match &it.act {
        Act::None => None,
        Act::Workspaces(ids) => {
            let k = ((x - CHIP_X) / CHIP).floor();
            Some((i as usize, *ids.get((k >= 0.0).then_some(k as usize)?)?))
        }
        _ => Some((i as usize, 0)),
    }
}

/// What is marked in a menu
#[derive(Clone, Copy, Default)]
pub struct Marks {
    /// The item playing (Off when sound is off)
    pub current: Option<usize>,
    /// The workspace the window is on
    pub workspace: i32,
    pub hover: Option<(usize, i32)>,
}

/// Draws the menu, `glass` see-through, with only the corners in `round` rounded: [top-left, top-right, bottom-right,
/// bottom-left]
pub fn draw(c: &mut Ctx, w: f32, h: f32, items: &[Item], round: [bool; 4], m: Marks, glass: f32) {
    let t = c.theme;
    draw::clear(c.pm, Rgba(0, 0, 0, 0));
    c.rounded_corners(0.0, 0.0, w, h, 12.0, round, t.bg);
    if glass > 0.0 {
        draw::fade(c.pm, 1.0 - glass);
        // one round corner: against the bar and the frame's left side both
        if round.iter().filter(|r| **r).count() == 1 {
            c.leave_corner(0.0, if t.bottom() { h } else { 0.0 }, false, t.bottom(), glass);
        }
    }
    let tx = text_x(items);
    for (i, it) in items.iter().enumerate() {
        let y = PAD + ROW * i as f32;
        let on = m.hover.is_some_and(|(j, _)| j == i);
        if let Act::Workspaces(ids) = &it.act {
            for (k, id) in ids.iter().enumerate() {
                let x = CHIP_X + k as f32 * CHIP;
                let (here, over) = (*id == m.workspace, on && m.hover.is_some_and(|(_, n)| n == *id));
                if here || over {
                    c.rounded(x + 2.0, y + 2.0, CHIP - 4.0, ROW - 4.0, 7.0, if over { t.pill_hi } else { t.pill });
                }
                let label = id.to_string();
                let lw = c.text_w(&label, t.text_size);
                c.text(&label, x + (CHIP - lw) / 2.0, y, ROW, t.text_size, if here { t.accent } else { t.fg_dim });
            }
        } else {
            if on {
                c.rounded(4.0, y + 1.0, w - 8.0, ROW - 2.0, 7.0, t.pill_hi);
            }
            let current = m.current == Some(i) || it.on;
            if current {
                c.circle(TEXT_X / 2.0 + 1.0, y + ROW / 2.0, 3.5, t.accent);
            }
            let col = if it.act == Act::None { t.fg_faint } else if current || on { t.fg } else { t.fg_dim };
            c.text(&it.label, tx, y, ROW, t.text_size, col);
        }
        if it.line && i + 1 < items.len() {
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
        draw(&mut c, w as f32, h as f32, &it, [true; 4], Marks { current: Some(2), hover: Some((1, 0)), workspace: 0 }, 0.0);
        pm.save_png(std::env::var("MENU_PNG").unwrap_or("menu.png".into())).unwrap();
    }

    #[test]
    fn rows_and_notes() {
        let it = items(vec![("a".into(), "A".into()), ("b".into(), "B".into())]);
        assert_eq!(it.len(), 3);
        assert_eq!(hit(&it, 40.0, PAD + 1.0), Some((0, 0)));
        assert_eq!(hit(&it, 40.0, PAD + ROW * 2.5), Some((2, 0)));
        assert_eq!(hit(&it, 40.0, PAD + ROW * 3.5), None);
        assert_eq!(hit(&it, 40.0, 1.0), None);
        let none = items(Vec::new());
        assert_eq!(hit(&none, 40.0, PAD + ROW * 1.5), None, "the note can't be picked");
    }

    #[test]
    fn caffeines_menu() {
        let mut st = crate::caffeine::Status { auto: true, ..Default::default() };
        st.holders.push(crate::caffeine::Holder { name: "claude".into(), pid: 1427 });
        let it = caffeine_items(&st);
        assert_eq!(it.iter().map(|i| (i.label.as_str(), i.on)).collect::<Vec<_>>(), [("Stay awake", false), ("Automatic, for programs", true), ("claude · 1427", false)]);
        assert_eq!(hit(&it, 40.0, PAD + ROW * 2.5), None, "a process is only shown");
    }

    #[test]
    fn the_programs_menu() {
        let mut w = crate::hypr::Window::default();
        (w.address, w.floating) = ("0xab".into(), true);
        let groups = [("eDP-1".to_string(), vec![1, 2, 3, 4, 5]), ("DP-1".to_string(), vec![6, 7])];
        let it = app_items(&[("New Window".into(), "x --new".into())], &w, &groups, &[("DP-1".into(), 6)]);
        let labels: Vec<_> = it.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["New Window", "Tile", "Fullscreen", "Move to DP-1", "Move to Workspace", "", "", "Close Window"]);
        assert_eq!(it[0].act, Act::Dispatch("exec_cmd(\"x --new\")".into()));
        assert_eq!(it[1].act, Act::Dispatch("window.float({ action = \"unset\", window = \"address:0xab\" })".into()));
        assert_eq!(it[7].act, Act::Dispatch("window.close({ window = \"address:0xab\" })".into()));
        let y = |i: usize| PAD + ROW * (i as f32 + 0.5);
        assert_eq!(hit(&it, CHIP_X + CHIP * 2.5, y(5)), Some((5, 3)));
        assert_eq!(hit(&it, CHIP_X + CHIP * 2.5, y(6)), None, "past the last number");
        assert_eq!(hit(&it, 40.0, y(4)), None, "the heading");
    }
}
