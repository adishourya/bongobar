//! Wallpapers: the displays as they stand, and the pictures to put on them.

use crate::app::{App, Cx};
use crate::wall::{self, MODES, Paper};
use gpui::{AnyElement, ClickEvent, ElementId, Img, IntoElement, ObjectFit, PathPromptOptions, Window, div, img, prelude::*, px, relative};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn named(what: &str, p: &Path) -> ElementId {
    ElementId::Name(format!("{what}{}", p.display()).into())
}

impl App {
    pub fn look_in_folder(&mut self, cx: &mut Cx) {
        self.pictures = wall::pictures(&self.folder);
        self.wants_thumbs(cx);
        cx.notify();
    }

    /// Has the small copies made that aren't yet, a few at a time.
    pub fn wants_thumbs(&mut self, cx: &mut Cx) {
        let used = self.displays.iter().filter_map(|d| self.walls.of(d)).chain(self.walls.all.as_ref()).map(|p| p.image.clone());
        let mut left: Vec<PathBuf> = vec![];
        for p in used.chain(self.pictures.iter().cloned()) {
            if !self.thumbs.contains_key(&p) && self.thumbing.insert(p.clone()) {
                left.push(p);
            }
        }
        if left.is_empty() {
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        let (left, next) = (Arc::new(left), Arc::new(AtomicUsize::new(0)));
        // Each may be unpacking an 8K picture.
        for _ in 0..3 {
            let (left, next, tx) = (left.clone(), next.clone(), tx.clone());
            std::thread::spawn(move || {
                while let Some(p) = left.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if tx.send_blocking((p.clone(), wall::thumbnail(p))).is_err() {
                        return;
                    }
                }
            });
        }
        drop(tx);
        cx.spawn(async move |this, cx| {
            while let Ok((p, small)) = rx.recv().await {
                if this.update(cx, |t, cx| { t.thumbing.remove(&p); t.thumbs.insert(p, small); cx.notify() }).is_err() {
                    return;
                }
            }
        }).detach();
    }

    fn picture(&self, p: &Path) -> Option<Img> {
        self.thumbs.get(p)?.clone().map(|small| img(small).size_full().object_fit(ObjectFit::Cover))
    }

    fn paper(&self) -> Option<Paper> {
        match &self.target {
            Some(d) => self.walls.displays.get(d).or(self.walls.all.as_ref()).cloned(),
            None => self.walls.all.clone(),
        }
    }

    fn hang(&mut self, paper: Paper, cx: &mut Cx) {
        self.walls.set(self.target.as_deref(), paper);
        self.keep_walls(cx);
        let _ = self.paint_tx.send(self.walls.clone());
        self.wants_thumbs(cx);
        cx.notify();
    }

    fn keep_walls(&mut self, cx: &mut Cx) {
        if !self.walls_broken && let Err(e) = self.walls.save() {
            self.say(e, true, cx);
        }
    }

    fn add_folder(&mut self, window: &mut Window, cx: &mut Cx) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Show pictures from".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let got = asked.await;
            let _ = this.update(cx, |t, cx| match got {
                Ok(Ok(Some(paths))) => if let Some(p) = paths.into_iter().next() {
                    if !t.walls.folders.contains(&p) {
                        t.walls.folders.push(p.clone());
                        t.keep_walls(cx);
                    }
                    t.folder = p;
                    t.look_in_folder(cx);
                },
                Ok(Err(e)) => t.say(format!("No folder dialog: {e}"), true, cx),
                _ => {}
            });
        }).detach();
    }

    /// The displays, to scale and where they are; those that are off after them.
    fn desk(&self, cx: &mut Cx) -> AnyElement {
        let t = &self.theme;
        let on: Vec<_> = self.displays.iter().filter(|d| d.on).collect();
        let edge = |f: fn(f32, f32) -> f32, i: usize, far: bool| on.iter().map(|d| d.place[i] + if far { d.place[i + 2] } else { 0.0 }).reduce(f).unwrap_or(0.0);
        let (x, y) = (edge(f32::min, 0, false), edge(f32::min, 1, false));
        let (w, h) = ((edge(f32::max, 0, true) - x).max(1.0), (edge(f32::max, 1, true) - y).max(1.0));
        let k = (440.0 / w).min(170.0 / h);
        let mut stage = div().relative().flex_none().w(px(w * k)).h(px(h * k));
        let mut off = vec![];
        for d in &self.displays {
            let chosen = self.target.as_ref().is_none_or(|t| *t == d.about);
            let about = d.about.clone();
            let line = if chosen { t.accent } else { t.ink(0.18) };
            let screen = div().id(ElementId::Name(format!("display-{}", d.port).into())).rounded(px(4.0)).border_2().border_color(line).bg(t.back).overflow_hidden().cursor_pointer()
                .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| { t.target = Some(about.clone()); cx.notify() }))
                .children(self.walls.of(d).and_then(|p| self.picture(&p.image)));
            if d.on {
                stage = stage.child(screen.absolute().left(px((d.place[0] - x) * k + 2.0)).top(px((d.place[1] - y) * k + 2.0)).w(px(d.place[2] * k - 4.0)).h(px(d.place[3] * k - 4.0)));
            } else {
                off.push(div().flex().flex_col().items_center().gap(px(6.0)).child(screen.w(px(96.0)).h(px(60.0)).opacity(0.6)).child(div().text_size(px(11.0)).text_color(t.faint).child(format!("{} (off)", d.title))));
            }
        }
        div().w_full().p(px(18.0)).flex().items_center().justify_center().gap(px(28.0)).children((!on.is_empty()).then_some(stage)).children(off).into_any_element()
    }

    pub fn wallpaper_page(&mut self, _: &mut Window, cx: &mut Cx) -> Vec<AnyElement> {
        let t = self.theme.clone();
        let now = self.paper();
        let mut pick = self.pills().child(self.pill("every-display", "All displays", self.target.is_none()).on_click(cx.listener(|t, _: &ClickEvent, _, cx| { t.target = None; cx.notify() })));
        for d in &self.displays {
            let about = d.about.clone();
            pick = pick.child(self.pill(ElementId::Name(format!("pick-{}", d.port).into()), format!("{} · {}", d.title, d.port), self.target.as_ref() == Some(&d.about))
                .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| { t.target = Some(about.clone()); cx.notify() })));
        }
        let mode = now.as_ref().map_or("fill", |p| p.mode.as_str()).to_string();
        let modes = self.pills().children(MODES.map(|(m, title)| self.pill(m, title, m == mode).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
            if let Some(p) = t.paper() {
                t.hang(Paper { mode: m.into(), ..p }, cx);
            }
        }))));
        let row = |title: &str, p| div().w_full().p(px(14.0)).flex().items_center().gap(px(14.0)).child(div().w(px(60.0)).flex_none().text_color(t.dim).child(title.to_string())).child(div().flex_1().min_w_0().child(p)).into_any_element();
        let top = self.card("", vec![self.desk(cx), row("Change", pick), row("Fit", modes)]).into_any_element();

        let mut folders = self.pills();
        for f in &self.walls.folders {
            let to = f.clone();
            let title = f.file_name().map_or_else(|| f.display().to_string(), |n| n.to_string_lossy().into_owned());
            folders = folders.child(self.pill(named("folder", f), title, *f == self.folder).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| { t.folder = to.clone(); t.look_in_folder(cx) })));
        }
        folders = folders.child(self.pill("add-folder", "Add folder…", false).on_click(cx.listener(|t, _: &ClickEvent, w, cx| t.add_folder(w, cx))));
        let grid = div().w_full().grid().grid_cols(3).gap(px(12.0)).children(self.pictures.iter().map(|p| {
            let on = now.as_ref().is_some_and(|n| n.image == *p);
            let (path, mode, over) = (p.clone(), mode.clone(), t.ink(0.3));
            let name = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let gone = matches!(self.thumbs.get(p), Some(None));
            div().min_w_0().flex().flex_col().gap(px(5.0))
                .child(div().id(named("picture", p)).w_full().h(px(118.0)).rounded(px(4.0)).border_2().border_color(if on { t.accent } else { t.card }).bg(t.card).overflow_hidden().cursor_pointer()
                    .when(!on, |d| d.hover(move |d| d.border_color(over)))
                    .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.hang(Paper { image: path.clone(), mode: mode.clone() }, cx)))
                    .children(self.picture(p))
                    .children(gone.then(|| div().p(px(10.0)).text_size(px(11.0)).text_color(t.faint).child("Can't read this one"))))
                .child(div().w(relative(1.0)).truncate().text_size(px(11.0)).text_color(if on { t.text } else { t.faint }).child(name))
        }));
        let mut below = div().w_full().flex().flex_col().gap(px(12.0)).child(folders);
        below = if self.pictures.is_empty() { below.child(self.note("No pictures in this folder.")) } else { below.child(grid) };
        vec![top, below.into_any_element()]
    }
}
