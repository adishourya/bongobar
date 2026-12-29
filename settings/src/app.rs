//! The window: its pages in a sidebar, what they're made of, and what the backends tell it.

use crate::bar_page::{self, Bar};
use crate::barconf::Conf;
use crate::field::TextField;
use crate::icons::{self, icon};
use crate::net::{self, Net};
use crate::theme::Theme;
use crate::wall::{Display, Walls};
use crate::wifi_page::Form;
use crate::{audio, wall};
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, ElementId, Entity, FocusHandle, FontWeight, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollHandle, SharedString,
    Stateful, Task, Window, canvas, div, prelude::*, px, relative,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

pub type Cx<'a> = Context<'a, App>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page { Network, Sound, Wallpaper, Bar }

pub const PAGES: [(Page, &str, &str, &str); 4] = [
    (Page::Network, "network", "Network", icons::WIFI),
    (Page::Sound, "sound", "Sound", icons::SOUND),
    (Page::Wallpaper, "wallpaper", "Wallpaper", icons::PICTURE),
    (Page::Bar, "bongobar", "Bongobar", icons::BAR),
];

impl Page {
    pub fn named(s: &str) -> Option<Page> {
        PAGES.iter().find(|p| p.1 == s).map(|p| p.0)
    }
}

pub struct App {
    pub theme: Theme,
    pub page: Page,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    /// Something to say at the bottom: the words, and whether it's bad news.
    toast: Option<(SharedString, bool)>,
    toast_task: Option<Task<()>>,

    pub net: Net,
    pub net_tx: mpsc::Sender<net::Change>,
    watched: Arc<AtomicBool>,
    pub form: Option<Form>,
    /// The network whose details are open, and the one asked for.
    pub open: Option<Vec<u8>>,
    pub asked: Option<String>,

    pub audio: audio::Audio,
    pub audio_ready: bool,
    pub audio_tx: mpsc::Sender<audio::Change>,
    /// A volume being dragged: whose, and how loud.
    pub drag: Option<(u32, f32)>,
    tracks: HashMap<u32, Bounds<Pixels>>,

    pub walls: Walls,
    /// The settings couldn't be read, so they're not written over.
    pub walls_broken: bool,
    pub displays: Vec<Display>,
    /// The display being given a picture; none for all of them.
    pub target: Option<String>,
    pub folder: PathBuf,
    pub pictures: Vec<PathBuf>,
    pub thumbs: HashMap<PathBuf, Option<PathBuf>>,
    /// Pictures whose small copy is being made.
    pub thumbing: HashSet<PathBuf>,
    pub paint_tx: mpsc::Sender<Walls>,

    pub bar: Bar,
}

impl App {
    pub fn new(page: Page, window: &mut Window, cx: &mut Cx) -> App {
        let (net_news, net_heard) = async_channel::unbounded();
        let watched = Arc::new(AtomicBool::new(page == Page::Network));
        let net_tx = net::start(net_news, watched.clone());
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(n) = net_heard.recv().await {
                if this.update_in(cx, |t, w, cx| t.net_news(n, w, cx)).is_err() { break }
            }
        }).detach();

        let (audio_news, audio_heard) = async_channel::unbounded();
        let audio_tx = audio::start(audio_news);
        cx.spawn(async move |this, cx| {
            while let Ok(n) = audio_heard.recv().await {
                let done = this.update(cx, |t, cx| {
                    match n {
                        audio::News::Now(a) => (t.audio, t.audio_ready) = (a, true),
                        audio::News::Trouble(e) => t.say(e, true, cx),
                    }
                    cx.notify();
                });
                if done.is_err() { break }
            }
        }).detach();

        // The displays, asked for now and then: one may be plugged in. And swaybg's thread.
        let (seen_tx, seen) = async_channel::unbounded();
        let (paint_tx, paint) = mpsc::channel::<Walls>();
        let trouble = seen_tx.clone();
        std::thread::spawn(move || {
            while !seen_tx.is_closed() {
                let _ = seen_tx.send_blocking(wall::displays());
                std::thread::sleep(Duration::from_secs(3));
            }
        });
        std::thread::spawn(move || {
            while let Ok(first) = paint.recv() {
                // Only the last of a few quick clicks.
                let last = paint.try_iter().last().unwrap_or(first);
                match wall::show(&last) {
                    Ok(()) => wall::tell_bar(&last),
                    Err(e) => drop(trouble.send_blocking(Err(e))),
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let mut said = None;
            while let Ok(d) = seen.recv().await {
                let done = this.update(cx, |t, cx| match d {
                    Ok(d) if d != t.displays => {
                        t.displays = d;
                        t.wants_thumbs(cx);
                        cx.notify();
                    }
                    Ok(_) => {}
                    Err(e) => if said.as_ref() != Some(&e) {
                        t.say(e.clone(), true, cx);
                        said = Some(e);
                    }
                });
                if done.is_err() { break }
            }
        }).detach();

        let (bar_news, bar_heard) = async_channel::unbounded();
        let bar_watched = Arc::new(AtomicBool::new(page == Page::Bar));
        let bar_tx = bar_page::start(bar_news, bar_watched.clone());
        let _ = bar_tx.send(vec![]);
        cx.spawn(async move |this, cx| {
            while let Ok(n) = bar_heard.recv().await {
                if this.update(cx, |t, cx| t.bar_news(n, cx)).is_err() { break }
            }
        }).detach();

        let (walls, trouble) = match Walls::load() { Ok(w) => (w, None), Err(e) => (Walls { folders: vec![wall::home("~/Pictures")], ..Default::default() }, Some(e)) };
        // Wallpapers drawn before the bar had a light mode, or by something else.
        let now = walls.clone();
        std::thread::spawn(move || wall::tell_bar(&now));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let folder = walls.folders.first().cloned().unwrap_or_default();
        let theme = Theme::load();
        let program = cx.new(|cx| TextField::new("", "Another program's name", (theme.text, theme.accent, theme.faint), cx));
        let mut app = App {
            bar: Bar { conf: Conf::load(), state: Default::default(), tx: bar_tx, watched: bar_watched, program },
            theme, page, focus, scroll: ScrollHandle::new(), toast: None, toast_task: None,
            net: Net::default(), net_tx, watched, form: None, open: None, asked: None,
            audio: Default::default(), audio_ready: false, audio_tx, drag: None, tracks: HashMap::new(),
            walls, walls_broken: trouble.is_some(), displays: vec![], target: None, folder, pictures: vec![], thumbs: HashMap::new(), thumbing: HashSet::new(), paint_tx,
        };
        if let Some(e) = trouble {
            app.say(format!("{e}. Wallpapers won't be remembered until it's fixed."), true, cx);
        }
        app.look_in_folder(cx);
        app
    }

    pub fn go(&mut self, page: Page, window: &mut Window, cx: &mut Cx) {
        self.page = page;
        self.watched.store(page == Page::Network, Ordering::Relaxed);
        self.bar.watched.store(page == Page::Bar, Ordering::Relaxed);
        let _ = self.bar.tx.send(vec![]);
        self.close_form(window, cx);
        window.focus(&self.focus.clone(), cx);
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    pub fn say(&mut self, text: impl Into<SharedString>, bad: bool, cx: &mut Cx) {
        self.toast = Some((text.into(), bad));
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(if bad { 8 } else { 3 })).await;
            let _ = this.update(cx, |t, cx| { t.toast = None; cx.notify() });
        }));
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        let (k, m) = (e.keystroke.key.as_str(), &e.keystroke.modifiers);
        let adding = self.page == Page::Bar && self.bar.program.read(cx).focus.is_focused(window);
        let typing = adding || self.form.is_some();
        match k {
            "escape" if adding => window.focus(&self.focus.clone(), cx),
            "enter" if adding => {
                self.add_program(cx);
                window.focus(&self.bar.program.read(cx).focus.clone(), cx);
            }
            "escape" if self.form.is_some() => self.close_form(window, cx),
            "escape" => window.remove_window(),
            "w" | "q" if m.control && !typing => window.remove_window(),
            "enter" if self.form.is_some() => self.submit(window, cx),
            "tab" if m.control || !typing => {
                let at = PAGES.iter().position(|p| p.0 == self.page).unwrap_or(0);
                self.go(PAGES[(at + if m.shift { PAGES.len() - 1 } else { 1 }) % PAGES.len()].0, window, cx);
            }
            "tab" if m.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            "1" | "2" | "3" | "4" if !typing => self.go(PAGES[k.parse::<usize>().unwrap_or(1) - 1].0, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---- Parts ----

    pub fn card(&self, title: &str, rows: Vec<AnyElement>) -> Div {
        let t = &self.theme;
        let mut card = div().w_full().rounded(px(12.0)).bg(t.card).flex().flex_col().overflow_hidden();
        for (i, r) in rows.into_iter().enumerate() {
            card = card.when(i > 0, |c| c.child(div().mx(px(14.0)).h(px(1.0)).flex_none().bg(t.ink(0.07)))).child(r);
        }
        div().w_full().flex_none().flex().flex_col().gap(px(8.0))
            .children((!title.is_empty()).then(|| self.heading(title))).child(card)
    }

    pub fn heading(&self, title: &str) -> Div {
        div().px(px(2.0)).text_size(px(12.0)).text_color(self.theme.dim).child(title.to_string())
    }

    /// A row's first line, and what's under it.
    pub fn words(&self, title: impl Into<SharedString>, about: impl Into<SharedString>) -> Div {
        let about = about.into();
        div().flex_1().min_w_0().flex().flex_col().gap(px(1.0)).child(div().truncate().child(title.into()))
            .children((!about.is_empty()).then(|| div().truncate().text_size(px(11.0)).text_color(self.theme.faint).child(about)))
    }

    pub fn note(&self, text: impl Into<SharedString>) -> AnyElement {
        div().p(px(14.0)).text_color(self.theme.faint).child(text.into()).into_any_element()
    }

    pub fn button(&self, name: impl Into<ElementId>, label: impl Into<SharedString>, strong: bool) -> Stateful<Div> {
        let t = &self.theme;
        let (bg, fg, over) = if strong { (t.accent, t.on_accent, t.accent.alpha(0.85)) } else { (t.raised, t.text, t.ink(0.16)) };
        div().id(name).h(px(28.0)).px(px(13.0)).flex_none().flex().items_center().rounded_full().bg(bg).text_color(fg).text_size(px(12.0)).cursor_pointer().hover(move |d| d.bg(over)).child(label.into())
    }

    pub fn round(&self, name: impl Into<ElementId>, i: &'static str, on: bool) -> Stateful<Div> {
        let t = &self.theme;
        let over = t.ink(0.09);
        div().id(name).size(px(30.0)).flex_none().rounded_full().flex().items_center().justify_center().cursor_pointer().hover(move |d| d.bg(over)).child(icon(i, 18.0, if on { t.text } else { t.faint }))
    }

    pub fn switch(&self, name: impl Into<ElementId>, on: bool) -> Stateful<Div> {
        let t = &self.theme;
        div().id(name).relative().w(px(38.0)).h(px(22.0)).flex_none().rounded_full().cursor_pointer().bg(if on { t.accent } else { t.ink(0.16) })
            .child(div().absolute().top(px(3.0)).left(px(if on { 19.0 } else { 3.0 })).size(px(16.0)).rounded_full().bg(if on { t.on_accent } else { t.dim }))
    }

    /// One of a few things to choose from.
    pub fn pill(&self, name: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
        let t = &self.theme;
        let over = if on { t.accent } else { t.ink(0.14) };
        div().id(name).h(px(26.0)).px(px(11.0)).max_w_full().flex_none().flex().items_center().rounded_full().text_size(px(12.0)).cursor_pointer()
            .bg(if on { t.accent } else { t.raised }).text_color(if on { t.on_accent } else { t.dim }).hover(move |d| d.bg(over)).child(div().truncate().child(label.into()))
    }

    pub fn pills(&self) -> Div {
        div().flex().flex_wrap().gap(px(6.0))
    }

    pub fn input(&self, field: &Entity<TextField>, window: &Window, cx: &Cx) -> Div {
        let t = &self.theme;
        let on = field.read(cx).focus.is_focused(window);
        div().flex_1().min_w_0().h(px(32.0)).px(px(11.0)).flex().items_center().rounded(px(8.0)).bg(t.back).border_1().border_color(if on { t.accent } else { t.ink(0.14) }).child(field.clone())
    }

    /// How loud something is, to drag along.
    pub fn slider(&self, id: u32, now: f32, muted: bool, cx: &mut Cx) -> AnyElement {
        let t = &self.theme;
        let now = self.drag.filter(|d| d.0 == id).map_or(now, |d| d.1);
        let part = now.clamp(0.0, 1.0);
        let app = cx.entity().downgrade();
        let fill = if muted { t.faint } else { t.accent };
        div().flex_1().min_w(px(80.0)).flex().items_center().gap(px(12.0))
            .child(div().id(("volume", id as usize)).relative().flex_1().h(px(26.0)).cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(move |t, e: &MouseDownEvent, _, cx| t.drag_to(id, e.position.x, cx)))
                .child(canvas(move |b, _, cx| drop(app.update(cx, |t, _| t.tracks.insert(id, b))), |_, _, _, _| {}).absolute().inset_0())
                .child(div().absolute().left_0().right_0().top(px(10.0)).h(px(6.0)).rounded_full().bg(t.ink(0.13)))
                .child(div().absolute().left_0().w(relative(part)).top(px(10.0)).h(px(6.0)).rounded_full().bg(fill))
                .child(div().absolute().left(relative(part)).ml(px(-7.0)).top(px(6.0)).size(px(14.0)).rounded_full().bg(if muted { t.dim } else { t.text })))
            .child(div().w(px(40.0)).flex_none().flex().justify_end().text_size(px(12.0)).text_color(t.dim).child(format!("{:.0}%", now * 100.0)))
            .into_any_element()
    }

    fn drag_to(&mut self, id: u32, x: Pixels, cx: &mut Cx) {
        let Some(b) = self.tracks.get(&id) else { return };
        let to = (f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.0)).clamp(0.0, 1.0);
        let to = (to * 100.0).round() / 100.0;
        if self.drag != Some((id, to)) {
            self.drag = Some((id, to));
            let _ = self.audio_tx.send(audio::Change::Volume(id, to));
            cx.notify();
        }
    }

    fn drop_drag(&mut self, cx: &mut Cx) {
        // Until PipeWire has said it back, what was let go of stays put.
        if let Some((id, v)) = self.drag.take() {
            let a = &mut self.audio;
            a.outputs.iter_mut().chain(&mut a.inputs).filter(|d| d.id == id).for_each(|d| d.volume = v);
            a.streams.iter_mut().filter(|s| s.id == id).for_each(|s| s.volume = v);
            cx.notify();
        }
    }

    fn sidebar(&self, cx: &mut Cx) -> Div {
        let t = &self.theme;
        let mut side = div().w(px(184.0)).flex_none().h_full().p(px(12.0)).flex().flex_col().gap(px(4.0)).border_r_1().border_color(t.ink(0.07));
        for (page, name, title, i) in PAGES {
            let on = page == self.page;
            let over = t.ink(0.06);
            side = side.child(div().id(name).h(px(38.0)).px(px(11.0)).gap(px(11.0)).flex().items_center().rounded(px(10.0)).cursor_pointer()
                .text_color(if on { t.text } else { t.dim }).when(on, |d| d.bg(t.raised)).when(!on, |d| d.hover(move |d| d.bg(over)))
                .on_click(cx.listener(move |t, _: &ClickEvent, w, cx| t.go(page, w, cx)))
                .child(icon(i, 18.0, if on { t.accent } else { t.dim })).child(title));
        }
        side
    }
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let t = self.theme.clone();
        let page = match self.page {
            Page::Network => self.network_page(window, cx),
            Page::Sound => self.sound_page(cx),
            Page::Wallpaper => self.wallpaper_page(window, cx),
            Page::Bar => self.bar_page(window, cx),
        };
        let app = cx.entity();
        div().size_full().relative().flex().bg(t.back).font_family(t.font.clone()).font_weight(FontWeight(400.0)).text_size(px(13.0)).line_height(px(18.0)).text_color(t.text)
            .track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .child(self.sidebar(cx))
            .child(div().id("page").flex_1().min_w_0().h_full().overflow_y_scroll().track_scroll(&self.scroll)
                .child(div().w_full().p(px(20.0)).pb(px(60.0)).flex().flex_col().gap(px(20.0)).children(page)))
            .children(self.toast.clone().map(|(text, bad)| div().absolute().bottom(px(18.0)).left(px(200.0)).right(px(16.0)).flex().justify_center()
                .child(div().px(px(16.0)).py(px(9.0)).rounded(px(12.0)).bg(t.raised).border_1().border_color(if bad { t.danger } else { t.ink(0.14) }).shadow_lg().child(text))))
            // A drag goes on wherever the pointer does.
            .child(canvas(|_, _, _| {}, move |_, _, window, _| {
                let a = app.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() && let Some((id, _)) = a.read(cx).drag {
                        a.update(cx, |t, cx| if e.pressed_button == Some(MouseButton::Left) { t.drag_to(id, e.position.x, cx) } else { t.drop_drag(cx) });
                    }
                });
                let a = app.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && a.read(cx).drag.is_some() {
                        a.update(cx, |t, cx| t.drop_drag(cx));
                    }
                });
            }).absolute().size_0())
    }
}
