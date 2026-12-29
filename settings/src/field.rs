//! A one-line text field.

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, ShapedLine, SharedString, TextRun, UTF16Selection, Window, canvas, div, fill, point,
    prelude::*, px, size,
};
use std::ops::Range;

pub struct TextField {
    pub focus: FocusHandle,
    text: String,
    /// Byte offsets: the caret, and where a selection began.
    caret: usize,
    anchor: usize,
    marked: Option<Range<usize>>,
    pub placeholder: SharedString,
    /// Its text's, caret's and placeholder's colours.
    pub colors: (Hsla, Hsla, Hsla),
    /// A password: dots instead of its text.
    pub secret: bool,
    line: Option<(ShapedLine, Pixels)>,
}

/// The text changed.
pub struct Edited;

impl EventEmitter<Edited> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What stands for a character of a password.
const DOT: &str = "•";

/// An offset into the text as one into its dots, and back.
fn to_dots(text: &str, at: usize) -> usize {
    text[..at].chars().count() * DOT.len()
}

fn from_dots(text: &str, at: usize) -> usize {
    text.char_indices().nth(at / DOT.len()).map_or(text.len(), |(i, _)| i)
}

/// The start of the word before `at`, or the end of the one after it.
fn word(text: &str, at: usize, back: bool) -> usize {
    let is = |c: char| c.is_alphanumeric() || c == '_';
    if back {
        let head = text[..at].trim_end_matches(|c| !is(c));
        head.trim_end_matches(is).len()
    } else {
        let tail = text[at..].trim_start_matches(|c| !is(c));
        text.len() - tail.trim_start_matches(is).len()
    }
}

fn step(text: &str, at: usize, back: bool) -> usize {
    if back { text[..at].char_indices().next_back().map_or(0, |(i, _)| i) } else { text[at..].chars().next().map_or(at, |c| at + c.len_utf8()) }
}

fn from_utf16(text: &str, n: usize) -> usize {
    let mut units = 0;
    text.char_indices().find(|(_, c)| { let here = units >= n; units += c.len_utf16(); here }).map_or(text.len(), |(i, _)| i)
}

fn to_utf16(text: &str, at: usize) -> usize {
    text[..at].encode_utf16().count()
}

impl TextField {
    pub fn new(text: &str, placeholder: impl Into<SharedString>, colors: (Hsla, Hsla, Hsla), cx: &mut Context<Self>) -> TextField {
        TextField { focus: cx.focus_handle().tab_stop(true), text: text.into(), caret: text.len(), anchor: text.len(), marked: None, placeholder: placeholder.into(), colors, secret: false, line: None }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where an offset is in what's drawn.
    fn shown_at(&self, at: usize) -> usize {
        if self.secret { to_dots(&self.text, at) } else { at }
    }

    fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    fn replace(&mut self, r: Range<usize>, with: &str, cx: &mut Context<Self>) {
        // One line: what a paste has of others joins it.
        let with = with.replace(['\r', '\n'], " ");
        self.text.replace_range(r.clone(), &with);
        self.caret = r.start + with.len();
        self.anchor = self.caret;
        cx.emit(Edited);
        cx.notify();
    }

    fn go(&mut self, to: usize, selecting: bool, cx: &mut Context<Self>) {
        self.caret = to;
        if !selecting {
            self.anchor = to;
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (k, m) = (e.keystroke.key.as_str(), &e.keystroke.modifiers);
        let sel = self.selection();
        let by = |back| if m.control { word(&self.text, self.caret, back) } else { step(&self.text, self.caret, back) };
        match k {
            "left" if !sel.is_empty() && !m.shift => self.go(sel.start, false, cx),
            "right" if !sel.is_empty() && !m.shift => self.go(sel.end, false, cx),
            "left" => self.go(by(true), m.shift, cx),
            "right" => self.go(by(false), m.shift, cx),
            "home" => self.go(0, m.shift, cx),
            "end" => self.go(self.text.len(), m.shift, cx),
            "backspace" | "delete" => {
                let r = if sel.is_empty() { let to = by(k == "backspace"); to.min(self.caret)..to.max(self.caret) } else { sel };
                self.replace(r, "", cx);
            }
            "a" if m.control => {
                (self.anchor, self.caret) = (0, self.text.len());
                cx.notify();
            }
            "c" | "x" if m.control => {
                if !sel.is_empty() && !self.secret {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.text[sel.clone()].to_string()));
                    if k == "x" {
                        self.replace(sel, "", cx);
                    }
                }
            }
            "v" if m.control => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.replace(sel, &t, cx);
                }
            }
            "u" if m.control => self.replace(0..self.caret, "", cx),
            "w" if m.control => self.replace(word(&self.text, self.caret, true)..self.caret, "", cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let (a, b) = (from_utf16(&self.text, r.start), from_utf16(&self.text, r.end));
        *actual = Some(to_utf16(&self.text, a)..to_utf16(&self.text, b));
        Some(self.text[a..b].into())
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let r = self.selection();
        Some(UTF16Selection { range: to_utf16(&self.text, r.start)..to_utf16(&self.text, r.end), reversed: self.caret < self.anchor })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| to_utf16(&self.text, r.start)..to_utf16(&self.text, r.end))
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }
    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let r = r.map(|r| from_utf16(&self.text, r.start)..from_utf16(&self.text, r.end)).or(self.marked.take()).unwrap_or(self.selection());
        self.marked = None;
        self.replace(r, text, cx);
    }
    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let r = r.map(|r| from_utf16(&self.text, r.start)..from_utf16(&self.text, r.end)).or(self.marked.take()).unwrap_or(self.selection());
        let at = r.start;
        self.replace(r, text, cx);
        self.marked = (!text.is_empty()).then_some(at..self.caret);
    }
    fn bounds_for_range(&mut self, r: Range<usize>, b: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let (line, scroll) = self.line.as_ref()?;
        let x = line.x_for_index(self.shown_at(from_utf16(&self.text, r.start)).min(line.len())) - *scroll;
        Some(Bounds { origin: b.origin + point(x, px(0.0)), size: size(px(1.0), b.size.height) })
    }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (this, focus) = (cx.entity(), self.focus.clone());
        let (color, caret_color, faint) = self.colors;
        let height = window.line_height();
        let line = canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                let style = window.text_style();
                let (text, placeholder, caret, sel) = {
                    let t = this.read(cx);
                    let (text, sel) = (if t.secret { DOT.repeat(t.text.chars().count()) } else { t.text.clone() }, t.selection());
                    (SharedString::from(text), t.placeholder.clone(), t.shown_at(t.caret), t.shown_at(sel.start)..t.shown_at(sel.end))
                };
                let empty = text.is_empty();
                let shown = if empty { placeholder } else { text };
                let run = TextRun { len: shown.len(), font: style.font(), color: if empty { faint } else { color }, background_color: None, underline: None, strikethrough: None };
                let line = window.text_system().shape_line(shown, style.font_size.to_pixels(window.rem_size()), &[run], None);
                let x = if empty { px(0.0) } else { line.x_for_index(caret) };
                // A long text scrolls to keep the caret in sight.
                let scroll = (x - b.size.width + px(2.0)).max(px(0.0));
                let focused = focus.is_focused(window);
                window.with_content_mask(Some(gpui::ContentMask { bounds: b }), |window| {
                    let at = |x: Pixels| b.origin.x + x - scroll;
                    if !sel.is_empty() && focused {
                        let (l, r) = (at(line.x_for_index(sel.start)), at(line.x_for_index(sel.end)));
                        window.paint_quad(fill(Bounds::from_corners(point(l, b.top()), point(r, b.bottom())), caret_color.alpha(0.3)));
                    }
                    let _ = line.paint(point(at(px(if empty { 2.5 } else { 0.0 })), b.origin.y), b.size.height, gpui::TextAlign::Left, None, window, cx);
                    if focused {
                        window.paint_quad(fill(Bounds::new(point(at(x), b.top() + px(1.0)), size(px(1.5), b.size.height - px(2.0))), caret_color));
                    }
                });
                window.handle_input(&focus, ElementInputHandler::new(b, this.clone()), cx);
                this.update(cx, |t, _| t.line = Some((line, scroll)));
                window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble() && e.button == MouseButton::Left && b.contains(&e.position) {
                        window.focus(&focus, cx);
                        this.update(cx, |t, cx| {
                            let to = t.line.as_ref().map_or(0, |(l, s)| l.closest_index_for_x(e.position.x - b.origin.x + *s));
                            let to = if t.secret { from_dots(&t.text, to) } else { to.min(t.text.len()) };
                            t.go(to, e.modifiers.shift, cx);
                        });
                    }
                });
            },
        );
        div().w_full().h(height).cursor(CursorStyle::IBeam).track_focus(&self.focus).on_key_down(cx.listener(Self::key)).child(line.size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_by_character_and_word() {
        let t = "git commit --amend é";
        assert_eq!(word(t, 0, false), 3);
        assert_eq!(word(t, 3, false), 10);
        assert_eq!(word(t, 18, true), 13);
        assert_eq!(word(t, 13, true), 4);
        assert_eq!(step(t, t.len(), true), t.len() - 2);
    }

    #[test]
    fn dots_stand_for_characters() {
        let t = "aé🦊b";
        for (at, dots) in [(0, 0), (1, 3), (3, 6), (7, 9), (8, 12)] {
            assert_eq!((to_dots(t, at), from_dots(t, dots)), (dots, at));
        }
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let t = "a🦊é";
        for (bytes, units) in [(0, 0), (1, 1), (5, 3), (7, 4)] {
            assert_eq!((from_utf16(t, units), to_utf16(t, bytes)), (bytes, units));
        }
    }
}
