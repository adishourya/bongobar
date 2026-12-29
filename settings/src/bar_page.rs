//! Bongobar: what's on the bar and how it looks (its config.toml), and what it's doing (its IPC).

use crate::app::{App, Cx};
use crate::barconf::{self, Conf, SIDES};
use crate::field::TextField;
use crate::icons;
use crate::theme::{self, Theme};
use gpui::{AnyElement, ClickEvent, Div, ElementId, Entity, IntoElement, Window, div, prelude::*, px};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

const ITEMS: [(&str, &str, &str); 10] = [
    ("workspaces", "Workspaces", ""),
    ("window", "Focused window", "Its program's name, with a menu"),
    ("clock", "Clock", ""),
    ("critters", "Tabby", "Types along, with your words per minute"),
    ("laptop_keyboard", "Laptop keyboard switch", "Shown while another keyboard is connected"),
    ("caffeine", "Caffeine", "Keeps the laptop from going to sleep"),
    ("wifi", "Wi-Fi", "Click: the Network page"),
    ("battery", "Battery", ""),
    ("notifications", "Notifications", ""),
    ("settings", "Settings", "Opens this window"),
];

const ACCENTS: [&str; 9] = ["#c7c7c7", "#88c0d0", "#81a1c1", "#a3be8c", "#ebcb8b", "#d08770", "#bf616a", "#d78890", "#b48ead"];

/// What the running bar says of itself.
#[derive(Clone, Default, PartialEq)]
pub struct State {
    pub running: bool,
    /// Caffeine: on, by hand, automatic, and each process behind it.
    awake: bool,
    by_hand: bool,
    auto: bool,
    holders: Vec<String>,
    /// Sound packs: folder, name, and whether it's the one heard.
    packs: Vec<(String, String, bool)>,
}

pub enum News {
    Now(State),
    Trouble(String),
}

pub struct Bar {
    pub conf: Result<Conf, String>,
    pub state: State,
    pub tx: mpsc::Sender<Vec<String>>,
    pub watched: Arc<AtomicBool>,
    pub program: Entity<TextField>,
}

fn ipc(args: &[&str]) -> Result<String, String> {
    let o = Command::new("bongobar").arg("ipc").args(args).stdin(Stdio::null()).output().map_err(|e| format!("bongobar: {e}"))?;
    let said = String::from_utf8_lossy(&o.stdout).trim().to_string();
    match said.strip_prefix("error: ") {
        Some(e) => Err(e.to_string()),
        None if o.status.success() => Ok(said),
        None => Err(if said.is_empty() { String::from_utf8_lossy(&o.stderr).trim().to_string() } else { said }),
    }
}

fn state(awake: Result<String, String>, packs: Result<String, String>) -> State {
    let mut s = State { running: awake.is_ok() || packs.is_ok(), auto: true, ..Default::default() };
    for (i, line) in awake.unwrap_or_default().lines().enumerate() {
        match (line, line.split_once('\t')) {
            (l, _) if i == 0 => s.awake = l == "on",
            ("by hand", _) => s.by_hand = true,
            ("automatic is off", _) => s.auto = false,
            (_, Some((pid, name))) => s.holders.push(format!("{name} {pid}")),
            _ => {}
        }
    }
    s.packs = packs.unwrap_or_default().lines().filter_map(|l| {
        let mut parts = l.split('\t');
        Some((parts.next()?.to_string(), parts.next()?.to_string(), parts.next().is_some()))
    }).collect();
    s
}

/// Asks the bar how it is while its page is shown, and tells it what's sent to the returned end.
pub fn start(news: async_channel::Sender<News>, watched: Arc<AtomicBool>) -> mpsc::Sender<Vec<String>> {
    let (tx, rx) = mpsc::channel::<Vec<String>>();
    std::thread::spawn(move || {
        loop {
            // An empty one only asks.
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(args) if !args.is_empty() => {
                    if let Err(e) = ipc(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
                        let _ = news.send_blocking(News::Trouble(e));
                    }
                    // It has its own threads to hear back from.
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
            if watched.load(Ordering::Relaxed) && news.send_blocking(News::Now(state(ipc(&["caffeine", "status"]), ipc(&["sound", "packs"])))).is_err() {
                return;
            }
        }
    });
    tx
}

fn id(what: &str, section: &str, key: &str) -> ElementId {
    ElementId::Name(format!("{what}-{section}-{key}").into())
}

/// A number's section and key, how far a click takes it, its ends, and its unit.
type Number = (&'static str, &'static str, f64, f64, f64, &'static str);

impl App {
    pub fn bar_news(&mut self, n: News, cx: &mut Cx) {
        match n {
            News::Now(s) => self.bar.state = s,
            News::Trouble(e) => self.say(e, true, cx),
        }
        // Whoever else edits the file: an editor, the tabby's menu.
        self.bar_reload();
        cx.notify();
    }

    fn bar_reload(&mut self) {
        self.bar.conf = Conf::load();
        if self.bar.conf.is_ok() {
            self.theme = Theme::load();
        }
    }

    /// Changes the file as it is now, not as it was when last looked at.
    fn bar_edit(&mut self, f: impl FnOnce(&mut Conf), cx: &mut Cx) {
        let done = Conf::load().and_then(|mut c| { f(&mut c); c.save() });
        if let Err(e) = done {
            self.say(format!("Not saved: {e}"), true, cx);
        }
        self.bar_reload();
        cx.notify();
    }

    fn bar_tell(&self, args: &[&str]) {
        let _ = self.bar.tx.send(args.iter().map(|a| a.to_string()).collect());
    }

    pub fn add_program(&mut self, cx: &mut Cx) {
        let name = self.bar.program.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        self.bar.program = self.field("", "Another program's name", cx);
        self.bar_edit(|c| {
            let mut all = c.list("caffeine", "programs");
            if !all.contains(&name) {
                all.push(name);
                c.set_list("caffeine", "programs", &all);
            }
        }, cx);
    }

    fn bar_row(&self, title: &str, about: &str) -> Div {
        div().w_full().px(px(14.0)).py(px(9.0)).min_h(px(46.0)).flex().items_center().gap(px(12.0)).child(self.words(title.to_string(), about.to_string()))
    }

    fn number_row(&self, c: &Conf, title: &str, about: &str, (section, key, step, lo, hi, unit): Number, cx: &mut Cx) -> AnyElement {
        let now = c.number(section, key);
        let turn = |up: bool| move |t: &mut App, _: &ClickEvent, _: &mut Window, cx: &mut Cx| {
            t.bar_edit(|c| {
                let to = (c.number(section, key) + if up { step } else { -step }).clamp(lo, hi);
                c.set_number(section, key, to);
            }, cx)
        };
        let said = if hi <= 1.0 { format!("{:.0}%", now * 100.0) } else { format!("{now}{unit}") };
        self.bar_row(title, about)
            .child(self.round(id("less", section, key), icons::MINUS, now > lo).on_click(cx.listener(turn(false))))
            .child(div().w(px(56.0)).flex_none().flex().justify_center().child(said))
            .child(self.round(id("more", section, key), icons::PLUS, now < hi).on_click(cx.listener(turn(true))))
            .into_any_element()
    }

    fn switch_row(&self, c: &Conf, title: &str, about: &str, section: &'static str, key: &'static str, cx: &mut Cx) -> AnyElement {
        let on = c.flag(section, key);
        self.bar_row(title, about)
            .child(self.switch(id("switch", section, key), on).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.bar_edit(|c| c.set(section, key, !on), cx))))
            .into_any_element()
    }

    fn choice_row(&self, c: &Conf, title: &str, section: &'static str, key: &'static str, of: &[(&str, &'static str)], cx: &mut Cx) -> AnyElement {
        let now = c.text(section, key);
        self.bar_row(title, "").child(self.pills().flex_none().children(of.iter().map(|&(label, value)| {
            self.pill(id(value, section, key), label.to_string(), now == value).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.bar_edit(|c| c.set(section, key, value), cx)))
        }))).into_any_element()
    }

    fn layout_rows(&self, c: &Conf, cx: &mut Cx) -> Vec<AnyElement> {
        let mut all: Vec<_> = ITEMS.iter().map(|i| (c.place(i.0), i)).collect();
        all.sort_by_key(|(p, _)| p.unwrap_or((9, 0)));
        all.into_iter().map(|(place, &(name, title, about))| {
            let last = place.map_or(0, |(s, _)| c.list("layout", SIDES[s]).len().saturating_sub(1));
            let mut row = self.bar_row(title, about);
            if let Some((_, at)) = place {
                row = row.child(div().flex().flex_none()
                    .child(self.round(id("earlier", "layout", name), icons::BACK, at > 0).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.bar_edit(|c| c.shift(name, false), cx))))
                    .child(self.round(id("later", "layout", name), icons::FORWARD, at < last).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.bar_edit(|c| c.shift(name, true), cx)))));
            }
            let at = place.map(|p| p.0);
            row.child(self.pills().flex_none().children([("Left", Some(0)), ("Centre", Some(1)), ("Right", Some(2)), ("Off", None)].map(|(label, side)| {
                self.pill(id(label, "layout", name), label, side == at)
                    .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| if side != at { t.bar_edit(|c| c.put(name, side), cx) }))
            }))).into_any_element()
        }).collect()
    }

    fn accent_row(&self, c: &Conf, cx: &mut Cx) -> AnyElement {
        let now = c.text("colours", "accent").to_lowercase();
        let mut all: Vec<String> = ACCENTS.iter().map(|a| a.to_string()).collect();
        if !all.contains(&now) {
            all.insert(0, now.clone());
        }
        let ring = self.theme.text;
        self.bar_row("Accent colour", "").child(div().flex().flex_none().gap(px(6.0)).children(all.into_iter().filter_map(|a| {
            let colour = theme::colour(&a)?;
            let on = a == now;
            Some(div().id(id(&a, "colours", "accent")).size(px(24.0)).flex_none().p(px(3.0)).rounded_full().border_2().border_color(if on { ring } else { ring.alpha(0.0) }).cursor_pointer()
                .child(div().size_full().rounded_full().bg(colour))
                .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| { let a = a.clone(); t.bar_edit(|c| c.set("colours", "accent", a), cx) })))
        }))).into_any_element()
    }

    fn caffeine_rows(&self, c: &Conf, window: &Window, cx: &mut Cx) -> Vec<AnyElement> {
        let s = &self.bar.state;
        let mut rows = vec![];
        if c.place("caffeine").is_none() {
            rows.push(self.note("Works while its cup is on the bar: put it there above."));
        } else if s.running {
            let (hand, auto) = (s.by_hand, s.auto);
            rows.push(self.bar_row("Stay awake", "With the lid closed too, and the screen on")
                .child(self.switch("awake", hand).on_click(cx.listener(move |t, _: &ClickEvent, _, _| t.bar_tell(&["caffeine", if hand { "off" } else { "on" }])))).into_any_element());
            let about = if s.holders.is_empty() { "No program needs it now".to_string() } else { format!("Awake now for {}", s.holders.join(", ")) };
            rows.push(self.bar_row("Turn on by itself for programs", &about)
                .child(self.switch("auto", auto).on_click(cx.listener(move |t, _: &ClickEvent, _, _| t.bar_tell(&["caffeine", "auto", if auto { "off" } else { "on" }])))).into_any_element());
        }
        let programs = c.list("caffeine", "programs");
        let pills = self.pills().children(programs.into_iter().map(|p| {
            self.pill(id("program", "caffeine", &p), format!("{p}  ×"), false).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                t.bar_edit(|c| {
                    let left: Vec<String> = c.list("caffeine", "programs").into_iter().filter(|q| *q != p).collect();
                    c.set_list("caffeine", "programs", &left);
                }, cx)
            }))
        }));
        rows.push(div().w_full().p(px(14.0)).flex().flex_col().gap(px(10.0))
            .child(self.words("Those programs", "Click one to take it off. Claude counts while it works, the others while they run."))
            .child(pills)
            .child(div().flex().items_center().gap(px(8.0)).child(self.input(&self.bar.program, window, cx))
                .child(self.button("add-program", "Add", false).on_click(cx.listener(|t, _: &ClickEvent, _, cx| t.add_program(cx)))))
            .into_any_element());
        rows
    }

    fn switch_sound_rows(&self, c: &Conf, cx: &mut Cx) -> Vec<AnyElement> {
        let mut rows = vec![];
        let packs = &self.bar.state.packs;
        if packs.is_empty() {
            rows.push(self.note(if self.bar.state.running { "No sound packs yet: [sounds] download in config.toml fetches some." } else { "The bar isn't running." }));
        } else {
            let on = packs.iter().any(|p| p.2);
            rows.push(self.bar_row("A click for every key", "")
                .child(self.switch("sounds", on).on_click(cx.listener(move |t, _: &ClickEvent, _, _| t.bar_tell(&["sound", if on { "off" } else { "on" }])))).into_any_element());
            rows.push(div().w_full().p(px(14.0)).child(self.pills().children(packs.iter().map(|(folder, name, on)| {
                let folder = folder.clone();
                self.pill(id("pack", "sounds", &folder), name.clone(), *on).on_click(cx.listener(move |t, _: &ClickEvent, _, _| t.bar_tell(&["sound", "pack", &folder])))
            }))).into_any_element());
        }
        rows.push(self.number_row(c, "Volume", "", ("sounds", "volume", 5.0, 0.0, 100.0, "%"), cx));
        rows.push(self.switch_row(c, "Sound when a key comes up", "Where the pack has one", "sounds", "release", cx));
        rows
    }

    pub fn bar_page(&mut self, window: &Window, cx: &mut Cx) -> Vec<AnyElement> {
        let open = self.button("open-config", "Open config.toml", false).on_click(cx.listener(|t, _: &ClickEvent, _, cx| {
            if let Err(e) = Command::new("xdg-open").arg(barconf::path()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                t.say(format!("xdg-open: {e}"), true, cx);
            }
        }));
        let file = self.bar_row("Everything else", "Workspace shapes, fonts, each colour: all in this file").child(open).into_any_element();
        let c = match &self.bar.conf {
            Ok(c) => c,
            Err(e) => return vec![self.card("config.toml has a mistake", vec![self.note(e.clone()), file]).into_any_element()],
        };
        let mut look = vec![
            self.choice_row(c, "Colours", "bar", "mode", &[("Dark", "dark"), ("Light", "light"), ("By wallpaper", "auto")], cx),
            self.choice_row(c, "Edge of the screen", "bar", "position", &[("Top", "top"), ("Bottom", "bottom")], cx),
            self.number_row(c, "Height", "", ("bar", "height", 2.0, 16.0, 200.0, " px"), cx),
            self.number_row(c, "Text size", "", ("bar", "text_size", 1.0, 6.0, 64.0, " px"), cx),
            self.number_row(c, "Space between items", "", ("layout", "gap", 1.0, 0.0, 60.0, " px"), cx),
            self.accent_row(c, cx),
            self.switch_row(c, "Frame", "A band along the other edges of the screen", "bar", "frame", cx),
        ];
        if c.flag("bar", "frame") {
            look.push(self.number_row(c, "Frame width", "", ("bar", "frame_width", 1.0, 1.0, 200.0, " px"), cx));
            look.push(self.number_row(c, "Frame corners", "", ("bar", "frame_radius", 2.0, 0.0, 200.0, " px"), cx));
        }
        look.push(self.switch_row(c, "Glass", "See-through on a workspace with no windows", "bar", "glass", cx));
        if c.flag("bar", "glass") {
            look.push(self.number_row(c, "Colour left in the glass", "", ("bar", "glass_opacity", 0.05, 0.0, 1.0, ""), cx));
        }
        let cards = [
            ("What's on the bar", self.layout_rows(c, cx)),
            ("Look", look),
            ("Caffeine", self.caffeine_rows(c, window, cx)),
            ("Clock", vec![
                self.choice_row(c, "Shows", "clock", "format", &[("14:05", "%H:%M"), ("14:05:09", "%H:%M:%S"), ("2:05 PM", "%-I:%M %p")], cx),
                self.number_row(c, "Size", "", ("clock", "size", 1.0, 6.0, 96.0, " px"), cx),
                self.switch_row(c, "Date with the pointer on it", "", "clock", "date_on_hover", cx),
            ]),
            ("Battery", vec![
                self.switch_row(c, "Percentage", "", "battery", "show_percent", cx),
                self.number_row(c, "Low at", "", ("battery", "low_at", 5.0, 0.0, 100.0, "%"), cx),
            ]),
            ("Notifications", vec![
                self.choice_row(c, "Side of the screen", "notifications", "position", &[("Left", "left"), ("Right", "right")], cx),
                self.number_row(c, "Stay for", "Unless the program says", ("notifications", "timeout", 1.0, 1.0, 60.0, " s"), cx),
                self.number_row(c, "At once", "", ("notifications", "max_toasts", 1.0, 1.0, 10.0, ""), cx),
                self.number_row(c, "Curve into the bar", "", ("notifications", "flare", 4.0, 0.0, 120.0, " px"), cx),
            ]),
            ("Tabby", vec![
                self.switch_row(c, "Words per minute", "", "critters", "show_wpm", cx),
                self.switch_row(c, "Smooth movement", "", "critters", "smooth", cx),
                self.number_row(c, "Slams the keys from", "", ("critters", "slam_wpm", 5.0, 5.0, 200.0, " wpm"), cx),
                self.number_row(c, "Falls asleep after", "", ("critters", "nap_after", 5.0, 5.0, 600.0, " s"), cx),
            ]),
            ("Switch sounds", self.switch_sound_rows(c, cx)),
            ("", vec![file]),
        ];
        cards.into_iter().map(|(title, rows)| self.card(title, rows).into_any_element()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hears_the_bar() {
        let s = state(Ok("on\nby hand\n1427\tclaude\nautomatic is off".into()), Ok("a\tPack A\nb\tPack B\t(playing)".into()));
        assert!(s.running && s.awake && s.by_hand && !s.auto);
        assert_eq!(s.holders, ["claude 1427"]);
        assert_eq!(s.packs, [("a".into(), "Pack A".into(), false), ("b".into(), "Pack B".into(), true)]);
        assert!(!state(Err("no".into()), Err("no".into())).running);
        assert!(state(Ok("off".into()), Ok("no packs in /x".into())).packs.is_empty());
    }

    /// The bar rejects the whole file for a key it doesn't know.
    #[test]
    fn changes_only_what_the_bar_knows() {
        let page = include_str!("bar_page.rs").split("#[cfg(test)]").next().unwrap();
        let usual: toml::Table = include_str!("../../config.example.toml").parse().unwrap();
        let sections: Vec<&String> = usual.iter().filter(|(_, v)| v.is_table()).map(|(k, _)| k).collect();
        let mut seen = 0;
        for s in sections {
            for rest in page.split(&format!("\"{s}\", \"")).skip(1) {
                let key = rest.split('"').next().unwrap();
                // An item's title, or a word to the bar's IPC.
                if key.starts_with(char::is_uppercase) || matches!((s.as_str(), key), ("caffeine", "status" | "auto")) { continue }
                assert!(usual[s].get(key).is_some(), "[{s}] {key}");
                seen += 1;
            }
        }
        assert!(seen > 20);
    }
}
