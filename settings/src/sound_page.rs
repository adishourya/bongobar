//! Sound: where it goes, where it comes from, and each program's own.

use crate::app::{App, Cx};
use crate::audio::{Change, Device};
use crate::icons;
use gpui::{AnyElement, ClickEvent, IntoElement, div, prelude::*, px};

impl App {
    fn change(&mut self, c: Change, cx: &mut Cx) {
        let _ = self.audio_tx.send(c);
        cx.notify();
    }

    fn device_row(&self, d: &Device, output: bool, cx: &mut Cx) -> AnyElement {
        let t = &self.theme;
        let (id, muted, default) = (d.id, d.muted, d.default);
        let mark = div().size(px(18.0)).flex_none().rounded_full().border_2().border_color(if default { t.accent } else { t.ink(0.28) }).flex().items_center().justify_center()
            .children(default.then(|| div().size(px(8.0)).rounded_full().bg(t.accent)));
        let sound = match (output, muted) { (true, false) => icons::SOUND, (true, true) => icons::MUTED, (false, false) => icons::MIC, (false, true) => icons::MIC_OFF };
        let over = t.ink(0.03);
        let ports = d.ports.iter().map(|(i, name, on)| {
            let i = *i;
            self.pill(("port", ((id as usize) << 16) + i as usize), name.clone(), *on).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.change(Change::Port(id, i), cx)))
        }).collect::<Vec<_>>();
        div().w_full().p(px(14.0)).flex().flex_col().gap(px(8.0))
            .child(div().flex().items_center().gap(px(12.0))
                .child(div().id(("device", id as usize)).flex_1().min_w_0().flex().items_center().gap(px(12.0)).cursor_pointer().rounded(px(8.0)).hover(move |d| d.bg(over))
                    .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.change(Change::Default(id), cx)))
                    .child(mark).child(self.words(d.title.clone(), d.detail.clone()))))
            .child(div().flex().items_center().gap(px(8.0)).pl(px(22.0))
                .child(self.round(("mute", id as usize), sound, !muted).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.change(Change::Mute(id, !muted), cx))))
                .child(self.slider(id, d.volume, muted, cx)))
            .children((!ports.is_empty()).then(|| self.pills().pl(px(30.0)).children(ports)))
            .into_any_element()
    }

    pub fn sound_page(&mut self, cx: &mut Cx) -> Vec<AnyElement> {
        if !self.audio_ready {
            return vec![self.card("", vec![self.note("Asking PipeWire…")]).into_any_element()];
        }
        let a = self.audio.clone();
        let mut out = vec![];
        for (title, all, output, none) in [("Play sound through", &a.outputs, true, "Nothing to play through."), ("Record from", &a.inputs, false, "No microphone.")] {
            let mut rows: Vec<_> = all.iter().map(|d| self.device_row(d, output, cx)).collect();
            if rows.is_empty() {
                rows.push(self.note(none));
            }
            out.push(self.card(title, rows).into_any_element());
        }
        let programs: Vec<_> = a.streams.iter().map(|s| {
            let (id, muted) = (s.id, s.muted);
            let mut to = self.pills().pl(px(38.0));
            if a.outputs.len() > 1 {
                to = to.child(self.pill(("follow", id as usize), "Same as above", s.output.is_none()).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.change(Change::Move(id, None), cx))));
                for d in &a.outputs {
                    let serial = d.serial;
                    to = to.child(self.pill(("to", ((id as usize) << 32) + d.id as usize), d.title.clone(), s.output == Some(serial))
                        .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.change(Change::Move(id, Some(serial)), cx))));
                }
            }
            div().w_full().p(px(14.0)).flex().flex_col().gap(px(8.0))
                .child(div().flex().items_center().gap(px(8.0))
                    .child(self.round(("mute", id as usize), if muted { icons::MUTED } else { icons::SOUND }, !muted).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.change(Change::Mute(id, !muted), cx))))
                    .child(div().w(px(150.0)).flex_none().child(self.words(s.app.clone(), if s.what == s.app { String::new() } else { s.what.clone() })))
                    .child(self.slider(id, s.volume, muted, cx)))
                .children((a.outputs.len() > 1).then_some(to))
                .into_any_element()
        }).collect();
        if !programs.is_empty() {
            out.push(self.card("Programs", programs).into_any_element());
        }
        let cards: Vec<_> = a.cards.iter().filter(|c| !c.profiles.is_empty()).map(|c| {
            let id = c.id;
            div().w_full().p(px(14.0)).flex().flex_col().gap(px(9.0)).child(c.name.clone())
                .child(self.pills().children(c.profiles.iter().map(|(i, name, on)| {
                    let i = *i;
                    self.pill(("profile", ((id as usize) << 16) + i as usize), name.clone(), *on).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| t.change(Change::Profile(id, i), cx)))
                }))).into_any_element()
        }).collect();
        if !cards.is_empty() {
            out.push(self.card("How each device is used", cards).into_any_element());
        }
        out
    }
}
