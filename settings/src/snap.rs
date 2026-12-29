//! `dials --snap OUT.png [PAGE] [--form]`: draws the window offscreen.

use crate::app::{App, Page};
use gpui::{AnyWindowHandle, AppContext, HeadlessAppContext, px, size};
use std::time::{Duration, Instant};

pub fn run(args: &[String], page: Page) {
    let out = args.first().expect("a file to write");
    let form = args.iter().any(|a| a == "--form");
    let mut cx = HeadlessAppContext::with_platform(gpui_platform::current_text_system(), std::sync::Arc::new(crate::icons::Assets), gpui_platform::current_headless_renderer);
    let window = cx.open_window(size(px(880.0), px(if page == Page::Bar { 2700.0 } else if form { 1100.0 } else { 900.0 })), |window, cx| cx.new(|cx| App::new(page, window, cx))).expect("a window");
    let any: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(any, 1.5);
    cx.allow_parking();
    let root = cx.update(|cx| window.entity(cx)).expect("its view");
    if form {
        cx.update_window(any, |_, window, cx| root.update(cx, |t, cx| t.show_form(window, cx))).unwrap();
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        cx.advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
        cx.update_window(any, |_, window, cx| { window.refresh(); window.draw(cx).clear(cx) }).unwrap();
        std::thread::sleep(Duration::from_millis(30));
    }
    let image = cx.capture_screenshot(any).expect("a picture");
    let (w, h) = (image.size().width.0 as u32, image.size().height.0 as u32);
    let mut rgba = image.as_bytes().to_vec();
    rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(out).expect("the file")), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header().and_then(|mut w| w.write_image_data(&rgba)).expect("a PNG");
}
