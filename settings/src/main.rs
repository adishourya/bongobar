//! dials: settings for a Hyprland desktop. Wi-Fi, sound, and a wallpaper for each display.

mod app;
mod bar_page;
mod barconf;
mod audio;
mod field;
mod icons;
mod net;
mod one;
#[cfg(feature = "snap")]
mod snap;
mod sound_page;
mod theme;
mod wall;
mod wall_page;
mod wifi_page;

use app::{App, Page};

const HELP: &str = "dials [network|sound|wallpaper|bongobar]   open the settings, at a page
dials toggle [PAGE]               open them, or close them if they're open
dials restore                     draw the wallpapers chosen last (for login)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str).unwrap_or("");
    let page = args.iter().find_map(|a| Page::named(a));
    match first {
        "restore" | "--restore" => {
            if let Err(e) = wall::Walls::load().and_then(|w| wall::show(&w).map(|()| wall::tell_bar(&w))) {
                eprintln!("dials: {e}");
                std::process::exit(1);
            }
        }
        "--version" => println!("dials {}", env!("CARGO_PKG_VERSION")),
        #[cfg(feature = "snap")]
        "--snap" => snap::run(&args[1..], page.unwrap_or(Page::Network)),
        "toggle" => if !one::tell("close") { window(page.unwrap_or(Page::Network)) },
        _ if first.is_empty() || page.is_some() => if !one::tell(if page.is_some() { first } else { "show" }) { window(page.unwrap_or(Page::Network)) },
        "-h" | "--help" => println!("{HELP}"),
        _ => {
            eprintln!("{HELP}");
            std::process::exit(2);
        }
    }
}

fn window(page: Page) {
    use gpui::{AppContext, WindowBounds, WindowDecorations, WindowOptions, px, size};
    let said = one::listen();
    gpui_platform::application().with_assets(icons::Assets).run(move |cx: &mut gpui::App| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(880.0), px(680.0)), cx)),
            titlebar: None,
            app_id: Some("dials".into()),
            window_decorations: Some(WindowDecorations::Server),
            window_min_size: Some(size(px(640.0), px(420.0))),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let opened = cx.open_window(options, move |window, cx| {
            window.set_window_title("Settings");
            cx.new(|cx| App::new(page, window, cx))
        });
        cx.spawn(async move |cx| {
            let w = match opened.await {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("dials: no window: {e}");
                    return cx.update(|cx| cx.quit());
                }
            };
            while let Ok(what) = said.recv().await {
                let _ = w.update(cx, |app, window, cx| {
                    if what == "close" {
                        return window.remove_window();
                    }
                    if let Some(p) = Page::named(&what) {
                        app.go(p, window, cx);
                    }
                    window.activate_window();
                    // Hyprland leaves a window on another workspace where it is: ask for it there.
                    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
                        std::thread::spawn(|| audio::run("hyprctl", &["dispatch".into(), "hl.dsp.focus({ window = \"class:^dials$\" })".into()]));
                    }
                });
            }
        }).detach();
        cx.activate(true);
    });
}
