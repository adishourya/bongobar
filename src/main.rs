//! bongobar: a Wayland bar drawn on the CPU (no GL), so it idles in a few megabytes. Made for
//! Hyprland; on other compositors (labwc, sway, …) workspaces come over ext-workspace-v1.
//! One calloop loop runs everything; each data source marks what changed and the loop redraws.

#![allow(clippy::too_many_arguments)] // drawing calls take a position, a size and a colour

mod art;
mod bar;
mod caffeine;
mod clock;
mod critters;
mod draw;
mod extws;
mod fetch;
mod float;
mod frame;
mod appname;
mod hypr;
mod ipc;
mod keys;
mod laptopkb;
mod menu;
mod notifs;
mod panel;
mod popup;
mod rail;
mod sound;
mod sys;
mod tabby;
mod theme;
mod wallpaper;
mod wsanim;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            channel::{self, Event as ChanEvent},
            generic::Generic,
            timer::{TimeoutAction, Timer},
            EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
            Connection, QueueHandle, WEnum,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    shm::{Shm, ShmHandler},
};

use panel::{Globals, NoEvents, Panel, Spec};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const KEY_ESC: u32 = 1;
/// How often the bar redraws while a workspace slot animates
const WS_FRAME: std::time::Duration = std::time::Duration::from_millis(16);
/// A frame callback not back after this long (seconds) is taken as lost
const FRAME_LOST: f64 = 0.1;
const SYS_EVERY: std::time::Duration = std::time::Duration::from_secs(10);
/// How often the laptop keyboard switch looks for external keyboards
const LAPTOP_KB_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

pub struct App {
    registry: RegistryState,
    seat: SeatState,
    output: OutputState,
    g: Globals,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,

    text: draw::Text,
    theme: theme::Theme,
    /// The same in light mode
    light_theme: theme::Theme,
    /// How bright the wallpapers are, by display
    wallpapers: std::collections::HashMap<String, f32>,
    /// The config file's text as last read, so repeated events for one save are ignored
    config_text: Option<String>,
    clock_timer: Option<RegistrationToken>,
    art: art::Art,
    critters: critters::Critters,
    /// What the tabbies show from the keyboard
    mood: tabby::Mood,
    /// Wakes when the tabbies' frame changes next by itself
    mood_timer: Option<RegistrationToken>,
    /// A tabby is moving smoothly: the next surface drawn asks the compositor for a frame
    /// callback, which ticks the tabbies again (so they move at the display's rate)
    want_frame: bool,
    /// A frame callback is on its way, asked for then (seconds); one that never comes (its
    /// surface was replaced, say) counts as lost after FRAME_LOST
    frame_pending: Option<f64>,

    /// One bar on each display
    bars: Vec<BarSurf>,
    /// What every bar shows; each sets its own monitor's workspace in it while drawing
    model: bar::Model,
    ws_dirty: bool,
    /// The focused window's class
    app_class: String,
    hypr_buf: Vec<u8>,
    /// Running under Hyprland: workspaces and the pointer come from its sockets
    hyprland: bool,
    /// The laptop keyboard switch
    laptop_kb: laptopkb::LaptopKb,
    caffeine_tx: Option<std::sync::mpsc::Sender<caffeine::Cmd>>,
    /// Elsewhere, workspaces over the standard protocol
    ext_ws: Option<extws::ExtWs>,

    notifs: notifs::Shared,
    dbus: Option<zbus::blocking::Connection>,
    /// The store changed: lay the surfaces out again
    notif_dirty: bool,
    expiry: Option<RegistrationToken>,
    toasts: Option<Popup>,
    centre: Option<Popup>,
    centre_scroll: f32,

    floaters: Vec<Floater>,
    /// The critter list changed (or an output did): match the floating surfaces to it
    floaters_dirty: bool,
    /// The frames may need making, dropping or redrawing
    frame_check: bool,
    /// Time zero for the animations' clock
    epoch: std::time::Instant,
    /// Redraws the bars while a workspace slot moves
    ws_timer: Option<RegistrationToken>,

    exit: bool,
    /// Switch sounds are on (sound.rs); kept in sounds.json
    sound_on: bool,
    /// The pack picked from the menu (kept in sounds.json); else [sounds] pack
    sound_pick: Option<String>,
    menu: Option<Menu>,
    sound_tx: Option<channel::Sender<sound::Msg>>,
}

/// The bar on one display, and what goes with it there
struct BarSurf {
    output: wl_output::WlOutput,
    /// Its display's connector name (HDMI-A-1), as Hyprland names monitors
    name: String,
    panel: Panel,
    dirty: bool,
    hits: bar::Hits,
    hover: Option<bar::Hit>,
    /// The focused program's menu is open under it
    app_menu: bool,
    /// The workspaces on its frame: what is where, and what the pointer is on
    /// (on its left side, on its right)
    rail_hits: [bar::Hits; 2],
    rail_hover: Option<bar::Hit>,
    /// In light mode
    light: bool,
    /// The workspace shown on its display
    ws_active: i32,
    /// Its workspace slots on their way between looks
    ws_anim: wsanim::Anim,
    /// How see-through it and its frame are, on the way between glass and solid
    glass: wsanim::Fade,
    /// The frame along its display's other edges (bar.frame), one surface per edge
    frames: Vec<FrameSurf>,
    /// What the frames were made for: the bar's edge, the band's width, the corners' radius
    frame_made: Option<(theme::Edge, u32, u32)>,
    /// Its docked tabbies being petted, and the frame they show
    pet: tabby::Pet,
    tabby: Option<tabby::Pose>,
    /// Only its docked tabbies changed: redraw just them
    tabby_dirty: bool,
    /// The bar under each docked tabby, as last drawn: (x, y, width on screen, the pixels)
    under: Vec<(i32, i32, u32, tiny_skia::Pixmap)>,
}

impl BarSurf {
    /// The workspaces on its frame need drawing again
    fn rail_dirty(&mut self) {
        self.frames.iter_mut().for_each(|f| f.dirty = true);
    }
}

/// The side of the workspaces an edge of the frame carries, with them on the frame
fn rail_side(t: &theme::Theme, edge: theme::Edge) -> Option<rail::Side> {
    match edge {
        theme::Edge::Left if rail::shown(t) => Some(rail::Side::Left),
        theme::Edge::Right if rail::shown(t) => Some(rail::Side::Right),
        _ => None,
    }
}

/// A notification surface and what is drawn on it
struct Popup {
    panel: Panel,
    /// The display it was put on
    on: String,
    cards: Vec<popup::Card>,
    hits: popup::Hits,
    hover: Option<popup::PopHit>,
    dirty: bool,
}

impl Popup {
    fn new(panel: Panel, on: String) -> Self {
        Popup { panel, on, cards: Vec::new(), hits: popup::Hits::default(), hover: None, dirty: true }
    }
}

/// What a menu was opened from
#[derive(PartialEq)]
enum MenuFrom {
    /// A floating tabby's speaker, by the tabby's id: the sound packs
    Floater(String),
    Caffeine,
    /// The program's name in a bar: this window's menu
    App(hypr::Window),
}

struct Menu {
    panel: Panel,
    /// The display it is on
    on: String,
    from: MenuFrom,
    items: Vec<menu::Item>,
    /// Which corners are round: not the ones against the bar and the frame
    round: [bool; 4],
    hover: Option<(usize, i32)>,
    /// The pointer has been over it (leaving then closes it)
    entered: bool,
    dirty: bool,
}

/// One edge of the frame
struct FrameSurf {
    panel: Panel,
    edge: theme::Edge,
    corners: bool,
    dirty: bool,
}

/// A floating critter's surface; x, y and size are logical and mirror its saved Companion
struct Floater {
    id: String,
    /// The display its surface was made on (a surface can't move to another)
    output: String,
    x: f64,
    y: f64,
    size: f64,
    panel: Panel,
    hover: Option<float::FHit>,
    drag: Option<Drag>,
    dirty: bool,
    /// Being petted, and the frame it shows
    pet: tabby::Pet,
    shown: Option<tabby::Pose>,
}

enum Drag {
    /// Moving: where in the surface it was grabbed
    Move { gx: f64, gy: f64 },
    /// Resizing: size minus the pointer's x when grabbed
    Resize { off: f64 },
}

#[derive(Clone, Copy, PartialEq)]
enum Surf {
    Bar(usize),
    Toasts,
    Centre,
    Floater(usize),
    Menu,
    /// A bar's, one of its edges
    Frame(usize, usize),
}

impl App {
    fn which(&self, s: &wl_surface::WlSurface) -> Option<Surf> {
        for (i, b) in self.bars.iter().enumerate() {
            if b.panel.surface() == s {
                return Some(Surf::Bar(i));
            }
            if let Some(j) = b.frames.iter().position(|f| f.panel.surface() == s) {
                return Some(Surf::Frame(i, j));
            }
        }
        if self.toasts.as_ref().is_some_and(|p| p.panel.surface() == s) {
            Some(Surf::Toasts)
        } else if self.centre.as_ref().is_some_and(|p| p.panel.surface() == s) {
            Some(Surf::Centre)
        } else if self.menu.as_ref().is_some_and(|m| m.panel.surface() == s) {
            Some(Surf::Menu)
        } else {
            self.floaters.iter().position(|f| f.panel.surface() == s).map(Surf::Floater)
        }
    }

    fn popup_mut(&mut self, which: Surf) -> Option<&mut Popup> {
        match which {
            Surf::Toasts => self.toasts.as_mut(),
            Surf::Centre => self.centre.as_mut(),
            Surf::Bar(_) | Surf::Floater(_) | Surf::Menu | Surf::Frame(..) => None,
        }
    }

    /// Lays out the toasts and the centre from the store, creating or dropping their surfaces,
    /// and sets the timer for the next toast to expire.
    fn sync_notifs(&mut self) {
        let (toasts, history, count, dnd, next) = {
            let Ok(st) = self.notifs.lock() else { return };
            (st.toasts(), st.history(), st.count(), st.dnd, st.next_expiry())
        };
        if count != self.model.notif_count || dnd != self.model.dnd {
            self.model.notif_count = count;
            self.model.dnd = dnd;
            self.bars_dirty();
        }

        if let Some(t) = self.expiry.take() {
            self.handle.remove(t);
        }
        if let Some(at) = next {
            self.expiry = self
                .handle
                .insert_source(Timer::from_deadline(at), |_, _, app| {
                    app.expiry = None;
                    let expired = app.notifs.lock().map(|mut s| s.expire(std::time::Instant::now())).unwrap_or_default();
                    if let Some(c) = &app.dbus {
                        for id in expired {
                            notifs::emit_closed(c, id, notifs::Closed::Expired);
                        }
                    }
                    app.notif_dirty = true;
                    TimeoutAction::Drop
                })
                .ok();
        }

        let scale120 = self.scale120();
        let s = scale120 as f32 / 120.0;
        // Toasts
        // none while the panel is open: it lists them all, and they would sit on its header
        let shown: Vec<_> = if self.centre.is_some() { Vec::new() } else { toasts.into_iter().take(self.theme.toasts_max).collect() };
        if shown.is_empty() {
            self.toasts = None;
        } else {
            let toast_w = self.theme.toast_w;
            let w = toast_w - 2.0 * popup::TOAST_PAD;
            let cards: Vec<_> = shown.iter().map(|n| popup::card(&mut self.text, s, n, w, 3)).collect();
            let flare = popup::flare(&self.theme);
            let (sw, h) = ((toast_w + flare) as u32, (popup::toasts_height(&cards) + flare).ceil() as u32);
            let (on, output) = self.popup_display(self.toasts.is_some());
            let p = self.toasts.get_or_insert_with(|| {
                Popup::new(Panel::new_on(
                    &self.g,
                    &self.qh,
                    Spec {
                        namespace: "bongobar-toasts",
                        layer: Layer::Overlay,
                        anchor: toast_anchor(&self.theme),
                        size: (sw, h),
                        exclusive: 0,
                        margin: (0, 0, 0, 0),
                        keyboard: KeyboardInteractivity::None,
                    },
                    output.as_ref(),
                ), on)
            });
            if !p.panel.configured && p.cards.is_empty() {
                p.panel.scale120 = scale120;
            }
            p.panel.resize(sw, h);
            p.cards = cards;
            p.dirty = true;
        }

        // Centre
        if let Some(p) = self.centre.as_mut() {
            let w = self.theme.centre_w - 2.0 * 14.0;
            p.panel.resize((self.theme.centre_w + popup::flare(&self.theme)) as u32, 0);
            p.cards = history.iter().map(|n| popup::card(&mut self.text, s, n, w, 6)).collect();
            p.dirty = true;
        }
    }

    /// Every bar needs drawing again
    fn bars_dirty(&mut self) {
        self.bars.iter_mut().for_each(|b| b.dirty = true);
    }

    /// The scale new surfaces start at until the compositor says theirs: the first bar's
    fn scale120(&self) -> u32 {
        self.bars.first().map_or(120, |b| b.panel.scale120)
    }

    /// The bar on an output
    fn bar_on(&self, o: &wl_output::WlOutput) -> Option<usize> {
        self.bars.iter().position(|b| &b.output == o)
    }

    /// The displays with their connector names and logical sizes
    fn displays(&self) -> Vec<(String, wl_output::WlOutput, (f64, f64))> {
        self.output
            .outputs()
            .filter_map(|o| {
                let info = self.output.info(&o)?;
                let (w, h) = info.logical_size?;
                Some((info.name?, o, (w as f64, h as f64)))
            })
            .collect()
    }

    /// The focused display's connector name: Hyprland says; elsewhere, the first display
    fn focused_display(&self) -> Option<String> {
        let all = self.displays();
        self.hyprland
            .then(hypr::focused_monitor)
            .flatten()
            .filter(|n| all.iter().any(|d| &d.0 == n))
            .or_else(|| all.into_iter().next().map(|d| d.0))
    }

    /// The display a popup goes on, the focused one; not asked for when it's there `already`
    fn popup_display(&self, already: bool) -> (String, Option<wl_output::WlOutput>) {
        let name = if already { None } else { self.focused_display() }.unwrap_or_default();
        let output = self.bars.iter().find(|b| b.name == name).map(|b| b.output.clone());
        (name, output)
    }

    /// The colours on a display, and how see-through its bar is now
    fn look_on(&self, name: &str) -> (bool, f32) {
        self.bars.iter().find(|b| b.name == name).map_or((false, 0.0), |b| (b.light, b.glass.at(self.secs(), self.theme.ws.animate)))
    }

    /// Whether a display's bar is light: as the config says, or as its wallpaper is
    fn light_on(&self, output: &wl_output::WlOutput) -> bool {
        match self.theme.mode {
            theme::Mode::Dark => false,
            theme::Mode::Light => true,
            theme::Mode::Auto => {
                let about = self.output.info(output).and_then(|i| i.description).unwrap_or_default();
                wallpaper::light(&self.wallpapers, &about)
            }
        }
    }

    /// Looks again at which bars are light
    fn relight(&mut self) {
        for i in 0..self.bars.len() {
            self.bars[i].light = self.light_on(&self.bars[i].output);
        }
        self.retarget_ws();
        self.bars.iter_mut().for_each(BarSurf::rail_dirty);
        self.bars_dirty();
        self.popups_dirty();
        self.floaters.iter_mut().for_each(|f| f.dirty = true);
    }

    fn popups_dirty(&mut self) {
        self.toasts.iter_mut().chain(&mut self.centre).for_each(|p| p.dirty = true);
        self.menu.iter_mut().for_each(|m| m.dirty = true);
    }

    /// Puts a bar on a display that has none
    fn make_bar(&mut self, output: wl_output::WlOutput) {
        if self.bar_on(&output).is_some() {
            return;
        }
        let name = self.output.info(&output).and_then(|i| i.name).unwrap_or_default();
        let panel = Panel::new_on(&self.g, &self.qh, bar_spec(&self.theme), Some(&output));
        let ws_active = self.model.ws.active_on(&name);
        let light = self.light_on(&output);
        self.bars.push(BarSurf {
            light,
            output,
            name,
            panel,
            dirty: true,
            hits: bar::Hits::default(),
            hover: None,
            app_menu: false,
            rail_hits: Default::default(),
            rail_hover: None,
            ws_active,
            ws_anim: wsanim::Anim::new(self.theme.ws.animate),
            glass: Default::default(),
            frames: Vec::new(),
            frame_made: None,
            pet: tabby::Pet::default(),
            tabby: None,
            tabby_dirty: false,
            under: Vec::new(),
        });
        self.frame_check = true;
        self.retarget_ws();
        self.tick_mood();
    }

    /// Creates, moves, resizes and drops floating surfaces to match the critter list. Each
    /// critter floats on its own display; critters never placed go to that display's
    /// bottom-right corner, each left of the one before.
    fn reconcile_floaters(&mut self) {
        let wanted: Vec<critters::Companion> = self.critters.floating().cloned().collect();
        self.floaters.retain(|f| wanted.iter().any(|c| c.id == f.id));
        let displays = self.displays();
        if displays.is_empty() {
            return;
        }
        // asked of Hyprland only when a critter needs somewhere to go
        let mut focused: Option<Option<String>> = None;
        let mut changed = false;
        for mut c in wanted {
            if self.floaters.iter().any(|f| f.id == c.id && f.drag.is_some()) {
                continue;
            }
            // one saved before critters kept their display: the display its position fits on
            if c.output.is_none() {
                let fit = critters::fitting_output(c.x, c.y, displays.iter().map(|(n, _, s)| (n.as_str(), *s))).map(str::to_string);
                let Some(name) = fit.or_else(|| focused.get_or_insert_with(|| self.focused_display()).clone()) else { continue };
                c.output = Some(name.clone());
                if let Some(saved) = self.critters.get_mut(&c.id) {
                    saved.output = Some(name);
                }
                changed = true;
            }
            // its display unplugged: on another meanwhile (where it already is, else the focused
            // one), its own still saved
            let own = c.output.clone().unwrap_or_default();
            let current = self.floaters.iter().find(|f| f.id == c.id).map(|f| f.output.clone());
            let shown_on = match displays.iter().find(|d| d.0 == own).or_else(|| displays.iter().find(|d| Some(&d.0) == current.as_ref())) {
                Some(d) => d,
                None => {
                    let f = focused.get_or_insert_with(|| self.focused_display()).clone();
                    match displays.iter().find(|d| Some(&d.0) == f.as_ref()) {
                        Some(d) => d,
                        None => &displays[0],
                    }
                }
            };
            let (name, out, (ow, oh)) = (shown_on.0.clone(), shown_on.1.clone(), shown_on.2);
            let h = (c.size * tabby::ASPECT as f64).round();
            if c.x < 0.0 || c.y < 0.0 {
                // the bottom-right corner, left of any critter already there
                c.y = (oh - h - 40.0).max(0.0);
                c.x = (ow - 40.0 - c.size).max(0.0);
                let others: Vec<(f64, f64, f64)> = self
                    .critters
                    .floating()
                    .filter(|o| o.id != c.id && o.x >= 0.0 && o.output.as_deref() == Some(name.as_str()))
                    .map(|o| (o.x, o.y, o.size))
                    .collect();
                while let Some(&(ox, _, _)) = others.iter().find(|(ox, oy, os)| c.x < ox + os && *ox < c.x + c.size && c.y < oy + os * tabby::ASPECT as f64 && *oy < c.y + h) {
                    if ox - 8.0 - c.size < 0.0 {
                        break;
                    }
                    c.x = ox - 8.0 - c.size;
                }
                if let Some(saved) = self.critters.get_mut(&c.id) {
                    (saved.x, saved.y) = (c.x, c.y);
                }
                changed = true;
            }
            // kept on screen (a smaller display than the one it was put on, say), not saved
            c.x = c.x.min((ow - c.size).max(0.0));
            c.y = c.y.min((oh - h).max(0.0));
            if let Some(i) = self.floaters.iter().position(|f| f.id == c.id) {
                let f = &mut self.floaters[i];
                if f.output == name {
                    if (f.x, f.y) != (c.x, c.y) {
                        (f.x, f.y) = (c.x, c.y);
                        f.panel.move_to(c.x as i32, c.y as i32);
                    }
                    if f.size != c.size {
                        f.size = c.size;
                        f.panel.resize(c.size as u32, h as u32);
                    }
                    continue;
                }
                // on another display now: made again there
                self.floaters.remove(i);
            }
            let mut panel = Panel::new_on(
                &self.g,
                &self.qh,
                Spec {
                    namespace: "bongobar-critter",
                    layer: Layer::Overlay,
                    anchor: Anchor::TOP | Anchor::LEFT,
                    size: (c.size as u32, h as u32),
                    // -1: placed from the output's corner, ignoring the bar's reserved strip
                    exclusive: -1,
                    margin: (c.y as i32, 0, 0, c.x as i32),
                    keyboard: KeyboardInteractivity::None,
                },
                Some(&out),
            );
            panel.scale120 = self.bar_on(&out).map_or_else(|| self.scale120(), |i| self.bars[i].panel.scale120);
            self.floaters.push(Floater { id: c.id, output: name, x: c.x, y: c.y, size: c.size, panel, hover: None, drag: None, dirty: true, pet: tabby::Pet::default(), shown: None });
        }
        if changed {
            self.critters.save();
        }
        // new tabbies start on the right frame, and the timer runs while there are any
        self.tick_mood();
    }

    /// The display named, if connected; else an error naming the ones there are
    fn display_named(&self, name: &str) -> Result<String, String> {
        let all = self.displays();
        if all.iter().any(|d| d.0 == name) {
            Ok(name.to_string())
        } else {
            Err(format!("error: no display {name} (there are {})", all.iter().map(|d| d.0.as_str()).collect::<Vec<_>>().join(", ")))
        }
    }

    fn open_centre(&mut self, open: bool) {
        if open == self.centre.is_some() {
            return;
        }
        let scale120 = self.scale120();
        let centre_w = (self.theme.centre_w + popup::flare(&self.theme)) as u32;
        let (on, output) = self.popup_display(!open);
        self.centre = open.then(|| {
            let mut p = Popup::new(Panel::new_on(
                &self.g,
                &self.qh,
                Spec {
                    namespace: "bongobar-centre",
                    layer: Layer::Top,
                    anchor: centre_anchor(&self.theme),
                    size: (centre_w, 0),
                    exclusive: 0,
                    margin: (0, 0, 0, 0),
                    keyboard: KeyboardInteractivity::Exclusive,
                },
                output.as_ref(),
            ), on);
            p.panel.scale120 = scale120;
            p
        });
        self.centre_scroll = 0.0;
        // the toasts would sit on top of the centre's header; they are all in the list anyway
        self.notif_dirty = true;
    }

    /// Removes a notification the user dismissed (running its default action if `act`)
    fn dismiss(&mut self, id: u32, act: bool) {
        let n = self.notifs.lock().ok().and_then(|mut s| {
            let n = s.list.iter().find(|n| n.id == id).cloned();
            s.remove(id);
            n
        });
        if let (Some(n), Some(c)) = (n, &self.dbus) {
            if act && n.actions.iter().any(|(k, _)| k == "default") {
                notifs::emit_action(c, id, "default");
            }
            notifs::emit_closed(c, id, notifs::Closed::Dismissed);
        }
        self.notif_dirty = true;
    }

    fn clear_notifs(&mut self) {
        let ids = self.notifs.lock().map(|mut s| s.clear()).unwrap_or_default();
        if let Some(c) = &self.dbus {
            for id in ids {
                notifs::emit_closed(c, id, notifs::Closed::Dismissed);
            }
        }
        self.notif_dirty = true;
    }

    fn toggle_dnd(&mut self) {
        if let Ok(mut s) = self.notifs.lock() {
            s.dnd = !s.dnd;
        }
        self.notif_dirty = true;
    }

    /// One command from the IPC socket; returns the reply
    fn command(&mut self, line: &str) -> String {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["panel"] => self.open_centre(self.centre.is_none()),
            ["panel", "open"] => self.open_centre(true),
            ["panel", "close"] => self.open_centre(false),
            ["dnd"] => self.toggle_dnd(),
            ["clear"] => self.clear_notifs(),
            ["sound", "pack", p] => {
                return self.pick_pack(Some(p.to_string())).map_or_else(|e| format!("error: {e}"), |_| "on".into());
            }
            ["sound", "packs"] => {
                let playing = self.sound_on.then(|| sound::find(self.sound_pack()).ok()).flatten();
                let lines: Vec<String> = sound::pack_names()
                    .into_iter()
                    .map(|(p, name)| {
                        let mark = if playing.as_ref().is_some_and(|d| d.ends_with(&p)) { "\t(playing)" } else { "" };
                        format!("{p}\t{name}{mark}")
                    })
                    .collect();
                return if lines.is_empty() { format!("no packs in {}", sound::sounds_dir().display()) } else { lines.join("\n") };
            }
            ["sound", what @ ..] if what.len() <= 1 => {
                let on = match what.first().copied() {
                    None | Some("toggle") => !self.sound_on,
                    Some("on") => true,
                    Some("off") => false,
                    Some(_) => return format!("error: {}", ipc::HELP),
                };
                return self.set_sound(on).map_or_else(|e| format!("error: {e}"), |_| if self.sound_on { "on" } else { "off" }.into());
            }
            ["critters"] | ["critters", "toggle"] => self.critters.toggle_all(),
            ["critters", "dock"] => self.critters.list.iter_mut().for_each(|c| c.docked = true),
            ["critters", "float"] => self.critters.list.iter_mut().for_each(|c| c.docked = false),
            ["laptop-keyboard"] | ["laptop-keyboard", "toggle"] => return self.set_laptop_kb(None).map_or_else(|e| format!("error: {e}"), |_| "ok".into()),
            ["laptop-keyboard", "on"] => return self.set_laptop_kb(Some(false)).map_or_else(|e| format!("error: {e}"), |_| "ok".into()),
            ["laptop-keyboard", "off"] => return self.set_laptop_kb(Some(true)).map_or_else(|e| format!("error: {e}"), |_| "ok".into()),
            ["caffeine", "status"] => return self.model.caffeine.report(),
            ["caffeine", what @ ..] if self.theme.has(theme::Module::Caffeine) => {
                let on = |w: Option<&&str>| match w.copied() {
                    None | Some("toggle") => Some(None),
                    Some("on") => Some(Some(true)),
                    Some("off") => Some(Some(false)),
                    Some(_) => None,
                };
                let cmd = match what {
                    ["auto", rest @ ..] if rest.len() <= 1 => on(rest.first()).map(caffeine::Cmd::Auto),
                    rest if rest.len() <= 1 => on(rest.first()).map(caffeine::Cmd::Manual),
                    _ => None,
                };
                match cmd {
                    Some(c) => self.caffeine(c),
                    None => return format!("error: {}", ipc::HELP),
                }
            }
            ["caffeine", ..] => return "error: caffeine isn't in the bar ([layout] in config.toml)".into(),
            ["wallpaper"] => {
                self.wallpapers = wallpaper::load();
                self.relight();
            }
            ["critters", "list"] => {
                let lines: Vec<String> = self
                    .critters
                    .list
                    .iter()
                    .map(|c| format!("{} {} {}", c.id, if c.docked { "docked" } else { "floating" }, c.output.as_deref().unwrap_or("-")))
                    .collect();
                return lines.join("\n");
            }
            ["critter", "add", on @ ..] if on.len() <= 1 => {
                let output = match on.first() {
                    Some(name) => match self.display_named(name) {
                        Ok(n) => Some(n),
                        Err(e) => return e,
                    },
                    None => self.focused_display(),
                };
                self.critters.add(-1.0, -1.0, critters::DEFAULT_SIZE, output);
            }
            ["critter", "move", id, name] => {
                let name = match self.display_named(name) {
                    Ok(n) => n,
                    Err(e) => return e,
                };
                let size = self.displays().into_iter().find(|d| d.0 == name).map(|d| d.2);
                let Some(c) = self.critters.get_mut(id) else { return format!("error: no critter {id} (critters list)") };
                critters::rehome(c, &name, size);
            }
            _ => return format!("error: {}", ipc::HELP),
        }
        if words.first().is_some_and(|w| w.starts_with("critter")) {
            self.critters.save();
            self.sync_critters();
        }
        "ok".into()
    }

    /// Battery and network, on the slow timer
    fn tick_sys(&mut self) {
        let battery = sys::battery();
        let net = sys::net();
        if battery != self.model.battery || net != self.model.net {
            if !matches!(net, sys::Net::Wifi(_)) {
                self.model.ssid = None;
            }
            self.model.battery = battery;
            self.model.net = net;
            self.bars_dirty();
        }
    }

    /// The laptop keyboard switch: looks at the keyboards again and shows the result
    fn tick_laptop_kb(&mut self) {
        self.laptop_kb.refresh();
        self.sync_laptop_kb();
    }

    fn sync_laptop_kb(&mut self) {
        let shown = self.laptop_kb.shown();
        if shown != self.model.laptop_kb {
            self.model.laptop_kb = shown;
            self.bars_dirty();
        }
    }

    /// Turns the laptop keyboard off or on (None: the other way); notifies when it can't
    fn set_laptop_kb(&mut self, off: Option<bool>) -> Result<(), String> {
        let r = match off {
            Some(off) => self.laptop_kb.set_off(off),
            None => self.laptop_kb.toggle(),
        };
        self.sync_laptop_kb();
        r
    }

    fn caffeine(&self, c: caffeine::Cmd) {
        if let Some(tx) = &self.caffeine_tx {
            let _ = tx.send(c);
        }
    }

    /// Tells caffeine what the config says of it
    fn caffeine_config(&self) {
        self.caffeine(caffeine::Cmd::Config(self.theme.has(theme::Module::Caffeine), self.theme.caffeine.clone()));
    }

    fn caffeine_news(&mut self, st: caffeine::Status) {
        if let Some(e) = st.error.clone().filter(|_| st.error != self.model.caffeine.error) {
            eprintln!("bongobar: caffeine: {e}");
            self.toast("The laptop may still go to sleep", e, "bongobar-caffeine");
        }
        self.model.caffeine = st;
        self.bars_dirty();
    }

    /// Caffeine's switches and the processes behind it, under its cup in bar `i`; or away with it
    fn open_caffeine_menu(&mut self, i: usize) {
        if self.menu.as_ref().is_some_and(|m| m.from == MenuFrom::Caffeine) {
            self.menu = None;
            return;
        }
        let b = &self.bars[i];
        let Some((x0, x1)) = b.hits.span(bar::Hit::Caffeine) else { return };
        let items = menu::caffeine_items(&self.model.caffeine);
        let size = menu::size(&mut self.text, b.panel.scale(), self.theme.text_size, &items);
        let x = caffeine_menu_x(&self.theme, (x0, x1), size.0 as f32, b.panel.w as f32);
        let (anchor, _) = app_menu_place(&self.theme, x);
        let round = if self.theme.bottom() { [true, true, false, false] } else { [false, false, true, true] };
        let h = self.theme.height as i32;
        let (out, scale) = (b.output.clone(), b.panel.scale120);
        self.show_menu(MenuFrom::Caffeine, items, size, anchor, (h, 0, h, x as i32), round, Some(&out), scale);
    }

    /// Copies what the bar shows of the critters into the model
    fn sync_critters(&mut self) {
        self.floaters_dirty = true;
        let docked = self.critters.docked().count();
        let floating_on: Vec<String> = self.critters.floating().map(|c| c.output.clone().unwrap_or_default()).collect();
        if docked != self.model.docked || floating_on != self.model.floating_on || self.critters.wpm != self.model.wpm {
            self.model.docked = docked;
            self.model.floating_on = floating_on;
            self.model.wpm = self.critters.wpm;
            self.bars_dirty();
        }
        self.tick_mood();
    }

    /// The frame callback asked for while a tabby moves came: its next step, at the display's rate
    pub fn frame_done(&mut self) {
        self.frame_pending = None;
        self.tick_mood();
    }

    /// Puts each tabby on the frame it shows now (redrawing the ones that changed), and sets the
    /// timer for when that changes next by itself
    fn tick_mood(&mut self) {
        let now = self.secs();
        let mood = &self.mood;
        let smooth = self.theme.smooth;
        let pose = |pet: &tabby::Pet| if smooth { tabby::shown_pose(mood, pet, now) } else { tabby::Pose::still(tabby::shown(mood, pet, now)) };
        // the next change, while there is a tabby to show it
        let mut next = f64::INFINITY;
        // whether any tabby on show is moving smoothly, whether that changed a picture, and
        // whether something besides breathing moves (a paw, a petting)
        let (mut moving, mut changed, mut lively) = (false, false, false);
        for f in &mut self.floaters {
            let p = pose(&f.pet);
            if f.shown != Some(p) {
                f.shown = Some(p);
                f.dirty = true;
                changed = true;
            }
            moving |= f.pet.moving(now);
            lively |= f.pet.moving(now);
            next = next.min(f.pet.next_change(now).unwrap_or(f64::INFINITY));
        }
        let docked = self.model.docked > 0;
        for b in &mut self.bars {
            let p = docked.then(|| pose(&b.pet));
            if b.tabby != p {
                // tabbies coming or going change the bar's layout; else only they need drawing
                if b.tabby.is_some() != p.is_some() {
                    b.dirty = true;
                } else {
                    b.tabby_dirty = true;
                }
                b.tabby = p;
                changed = true;
            }
            if docked {
                moving |= b.pet.moving(now);
                lively |= b.pet.moving(now);
                next = next.min(b.pet.next_change(now).unwrap_or(f64::INFINITY));
            }
        }
        if docked || !self.floaters.is_empty() {
            moving |= mood.moving(now);
            lively |= mood.moving(now) && !mood.asleep(now);
            next = next.min(mood.next_change(now));
        } else {
            moving = false;
        }
        let moving = smooth && moving;
        self.want_frame = false;
        if moving {
            // only breathing: at its own, lower rate
            let fps = if lively || self.theme.sleep_fps == 0 { self.theme.max_fps } else { self.theme.sleep_fps };
            match fps {
                // at a set rate, by the timer
                fps if fps > 0 => next = next.min(now + 1.0 / fps as f64),
                // at the display's rate: the drawing asks for a frame callback; with nothing to
                // draw this time (a paw held down), look again shortly
                _ if changed => {
                    let lost = self.frame_pending.is_none_or(|t| now - t > FRAME_LOST);
                    self.want_frame = lost;
                    // and if the one on its way never comes, start again from the timer
                    if !lost {
                        next = next.min(self.frame_pending.unwrap_or(now) + FRAME_LOST);
                    }
                }
                _ => next = next.min(now + 0.006),
            }
        }
        // the pacman workspace icon chomps along with the paws, tabby or not
        let paw = match mood.frame(now) {
            (tabby::Row::Type, 1 | 3) => art::Paw::Left,
            (tabby::Row::Type, 2 | 4) => art::Paw::Right,
            _ => art::Paw::Rest,
        };
        if let Some(up) = mood.paw_up(now) {
            next = next.min(up);
        }
        if paw != self.model.paw {
            self.model.paw = paw;
            self.bars_dirty();
        }
        if let Some(t) = self.mood_timer.take() {
            self.handle.remove(t);
        }
        if next.is_finite() {
            // a millisecond late, so the frame has changed when it wakes
            let at = self.epoch + std::time::Duration::from_secs_f64(next.max(0.0) + 0.001);
            self.mood_timer = self
                .handle
                .insert_source(Timer::from_deadline(at), |_, _, app| {
                    app.mood_timer = None;
                    app.tick_mood();
                    TimeoutAction::Drop
                })
                .ok();
        }
    }

    fn tick_clock(&mut self) {
        let (t, d) = (clock::format(self.theme.clock_format.as_str()), clock::format(&self.theme.date_format));
        if t != self.model.time || d != self.model.date {
            self.model.time = t;
            self.model.date = d;
            self.bars_dirty();
        }
    }

    /// Reads the config file again after it changed; a broken one is reported as a notification
    /// and the last good settings stay.
    fn reload_config(&mut self) {
        // gone or empty: an editor is halfway through saving it, and what it writes comes next
        let Some(text) = theme::saved(&theme::config_path()) else { return };
        if self.config_text.as_ref() == Some(&text) {
            return;
        }
        self.config_text = Some(text.clone());
        match theme::Theme::parse(&text) {
            Ok(t) => {
                theme::keep(&theme::kept_path(), &text);
                self.apply_theme(t);
                self.caffeine_config();
            }
            Err(e) => self.config_error(&e),
        }
    }

    fn config_error(&mut self, e: &str) {
        eprintln!("bongobar: {}: {e}", theme::config_path().display());
        // toml's message: "… at line 2, column 1", the line drawn, then what is wrong
        let body = {
            let first = e.lines().next().unwrap_or(e).replace("TOML parse error ", "");
            let last = e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
            if last == e.lines().next().unwrap_or("") { first } else { format!("{last} ({first})") }
        };
        self.toast("Config not applied", body, "bongobar-config");
    }

    /// A short notification from bongobar itself; a newer one with the same tag replaces it
    fn toast(&mut self, summary: &str, body: String, tag: &str) {
        let n = notifs::Notif {
            id: 0,
            app: "bongobar".into(),
            summary: summary.into(),
            body,
            icon: String::new(),
            urgency: 1,
            actions: vec![],
            value: None,
            tag: Some(tag.into()),
            transient: true,
            expires: Some(std::time::Instant::now() + std::time::Duration::from_secs(8)),
            toast: true,
            at: std::time::Instant::now(),
        };
        if let Ok(mut st) = self.notifs.lock() {
            st.notify(n, 0);
        }
        self.notif_dirty = true;
    }

    /// Turns the switch sounds on or off. Loading happens on the sound thread; a pack that fails
    /// comes back as sound::Msg::Failed.
    fn set_sound(&mut self, on: bool) -> Result<(), String> {
        let was = self.sound_on;
        let res = if on {
            sound::find(self.sound_pack()).map(|dir| {
                if let Some(tx) = &self.sound_tx {
                    sound::start(dir, self.theme.sound_volume, self.theme.sound_release, self.theme.sound_latency, tx.clone());
                }
            })
        } else {
            sound::stop();
            Ok(())
        };
        self.sound_on = on && res.is_ok();
        if self.sound_on != was {
            self.floaters.iter_mut().for_each(|f| f.dirty = true);
        }
        self.save_sound();
        res
    }

    fn save_sound(&self) {
        sound::save_state(&sound::State { on: self.sound_on, pack: self.sound_pick.clone() });
    }

    /// The pack to play: the one picked from the menu while it's installed, else the config's
    fn sound_pack(&self) -> &str {
        match &self.sound_pick {
            Some(p) if sound::sounds_dir().join(p).join("config.json").is_file() => p,
            _ => &self.theme.sound_pack,
        }
    }

    /// Plays a pack (a folder name), or turns sound off for None; remembered across restarts
    fn pick_pack(&mut self, pack: Option<String>) -> Result<(), String> {
        let Some(p) = pack else { return self.set_sound(false) };
        if !sound::sounds_dir().join(&p).join("config.json").is_file() {
            return Err(format!("no sound pack \"{p}\" (ipc sound packs)"));
        }
        self.sound_pick = Some(p);
        self.set_sound(true)
    }

    /// Starts downloading the packs [sounds] download lists that aren't installed
    fn fetch_packs(&mut self) {
        match fetch::wanted(&self.theme.sound_download) {
            Ok(w) => {
                let w = fetch::missing(w);
                if let (false, Some(tx)) = (w.is_empty(), &self.sound_tx) {
                    eprintln!("bongobar: downloading {} sound pack(s)", w.len());
                    fetch::start(w, tx.clone());
                }
            }
            Err(e) => self.toast("Sound packs not downloaded", e, "bongobar-fetch"),
        }
    }

    fn open_pack_menu(&mut self, i: usize) {
        let f = &self.floaters[i];
        if self.menu.as_ref().is_some_and(|m| m.from == MenuFrom::Floater(f.id.clone())) {
            self.menu = None;
            return;
        }
        let items = menu::items(sound::pack_names());
        let s = f.panel.scale();
        let (w, h) = menu::size(&mut self.text, s, self.theme.text_size, &items);
        let (bx, by, br) = float::button(f.size as f32, float::FHit::Sound).unwrap_or((0.0, 0.0, 0.0));
        let x = (f.x + (bx + br) as f64 - w as f64).max(0.0).round() as i32;
        let y = (f.y + (by + br) as f64 + 4.0).round() as i32;
        let out = self.displays().into_iter().find(|d| d.0 == f.output).map(|d| d.1);
        let (from, scale) = (MenuFrom::Floater(f.id.clone()), f.panel.scale120);
        self.show_menu(from, items, (w, h), Anchor::TOP | Anchor::LEFT, (y, 0, 0, x), [true; 4], out.as_ref(), scale);
    }

    /// The focused program's menu, under its name in bar `i`; or away with it
    fn open_app_menu(&mut self, i: usize) {
        if self.close_app_menu() {
            return;
        }
        let win = hypr::active_window();
        let Some((x0, x1)) = self.bars[i].hits.span(bar::Hit::Window).filter(|_| !win.address.is_empty()) else { return };
        let b = &self.bars[i];
        let ws = &self.model.ws;
        // the displays other than the window's own
        let home = ws.homes.iter().find(|(id, _)| *id == win.workspace()).map_or(&b.name, |(_, m)| m);
        let others: Vec<(String, i32)> = ws.per_monitor.iter().filter(|(n, _)| n != home).cloned().collect();
        let items = menu::app_items(&appname::of(&win.class).actions, &win, &ws.groups(ws.last(self.theme.ws.shown)), &others);
        let size = menu::size(&mut self.text, b.panel.scale(), self.theme.text_size, &items);
        let x0 = app_menu_start(&self.theme, (x0, x1), size.0 as f32);
        let (anchor, round) = app_menu_place(&self.theme, x0);
        let (x, h) = (app_menu_x(&self.theme, x0), self.theme.height as i32);
        let (out, scale) = (b.output.clone(), b.panel.scale120);
        self.show_menu(MenuFrom::App(win), items, size, anchor, (h, 0, h, x), round, Some(&out), scale);
        self.bars[i].dirty = true;
        self.bars[i].app_menu = true;
    }

    /// Whether the program's menu was open
    fn close_app_menu(&mut self) -> bool {
        let open = self.menu.as_ref().is_some_and(|m| matches!(m.from, MenuFrom::App(_)));
        if open {
            self.menu = None;
        }
        open
    }

    #[allow(clippy::too_many_arguments)]
    fn show_menu(
        &mut self,
        from: MenuFrom,
        items: Vec<menu::Item>,
        size: (u32, u32),
        anchor: Anchor,
        margin: (i32, i32, i32, i32),
        round: [bool; 4],
        output: Option<&wl_output::WlOutput>,
        scale120: u32,
    ) {
        let spec = Spec { namespace: "bongobar-menu", layer: Layer::Overlay, anchor, size, exclusive: -1, margin, keyboard: KeyboardInteractivity::None };
        let mut panel = Panel::new_on(&self.g, &self.qh, spec, output);
        panel.scale120 = scale120;
        let on = output.and_then(|o| self.bars.iter().find(|b| b.output == *o)).map(|b| b.name.clone()).unwrap_or_default();
        self.menu = Some(Menu { panel, on, from, items, round, hover: None, entered: false, dirty: true });
    }

    /// The item playing: a pack, or Off
    fn menu_current(&self, items: &[menu::Item]) -> Option<usize> {
        if !self.sound_on {
            return Some(0);
        }
        let playing = sound::find(self.sound_pack()).ok()?;
        let folder = playing.file_name()?.to_str()?;
        items.iter().position(|it| matches!(&it.act, menu::Act::Pack(Some(p)) if p == folder))
    }

    fn menu_pointer(&mut self, ev: &PointerEvent) {
        let Some(m) = self.menu.as_mut() else { return };
        match ev.kind {
            PointerEventKind::Leave { .. } => {
                if m.entered {
                    self.menu = None;
                }
                return;
            }
            PointerEventKind::Enter { .. } => m.entered = true,
            _ => {}
        }
        let hover = menu::hit(&m.items, ev.position.0 as f32, ev.position.1 as f32);
        if hover != m.hover {
            m.hover = hover;
            m.dirty = true;
        }
        if let PointerEventKind::Press { button: BTN_LEFT, .. } = ev.kind
            && let Some((i, n)) = hover
        {
            let Some(mut m) = self.menu.take() else { return };
            let call = match (m.items.swap_remove(i).act, &m.from) {
                (menu::Act::Pack(pack), _) => {
                    if let Err(e) = self.pick_pack(pack) {
                        self.toast("Switch sounds off", e, "bongobar-sound");
                    }
                    return;
                }
                (menu::Act::Caffeine(manual), _) => {
                    self.caffeine(if manual { caffeine::Cmd::Manual(None) } else { caffeine::Cmd::Auto(None) });
                    return;
                }
                (menu::Act::Dispatch(call), _) => call,
                (menu::Act::Workspaces(_), MenuFrom::App(w)) => menu::move_to(&w.address, n),
                _ => return,
            };
            if let Err(e) = hypr::dispatch(&call) {
                eprintln!("bongobar: {call}: {e}");
                self.toast("That didn't work", e, "bongobar-menu");
            }
        }
    }

    fn sound_msg(&mut self, m: sound::Msg) {
        match m {
            sound::Msg::Loaded(name, bytes) => eprintln!("bongobar: switch sounds: {name} ({:.1} MB)", bytes as f64 / 1e6),
            sound::Msg::Failed(e) => {
                eprintln!("bongobar: switch sounds: {e}");
                let _ = self.set_sound(false);
                self.toast("Switch sounds off", e, "bongobar-sound");
            }
            sound::Msg::Fetched(got, failed) => {
                for f in &failed {
                    eprintln!("bongobar: sound pack download: {f}");
                }
                if !got.is_empty() {
                    eprintln!("bongobar: downloaded sound packs: {}", got.join(", "));
                    self.toast("Sound packs downloaded", format!("{} (right-click the speaker to pick)", got.join(", ")), "bongobar-fetch");
                }
                if !failed.is_empty() {
                    self.toast("Sound packs not downloaded", failed.join("; "), "bongobar-fetch-failed");
                }
            }
        }
    }

    /// Switches to new settings, redoing only what they touch.
    fn apply_theme(&mut self, t: theme::Theme) {
        if t == self.theme {
            return;
        }
        self.light_theme = t.lit();
        let old = std::mem::replace(&mut self.theme, t);
        // a pack set in the config wins over the menu's
        if self.theme.sound_pack != old.sound_pack {
            self.sound_pick = None;
            self.save_sound();
        }
        if self.sound_on
            && (self.theme.sound_pack != old.sound_pack
                || self.theme.sound_release != old.sound_release
                || self.theme.sound_latency != old.sound_latency)
        {
            if let Err(e) = self.set_sound(true) {
                self.toast("Switch sounds off", e, "bongobar-sound");
            }
        } else if self.theme.sound_volume != old.sound_volume {
            sound::set_volume(self.theme.sound_volume);
        }
        if self.theme.sound_download != old.sound_download {
            self.fetch_packs();
        }
        let t = &self.theme;
        if t.font != old.font {
            match theme::font_path(&t.font).map(|p| draw::Text::load(&p)) {
                Some(Ok(text)) => self.text = text,
                _ => eprintln!("bongobar: font {:?} not found; keeping the old one", t.font),
            }
        }
        if (t.height, t.edge) != (old.height, old.edge) {
            for b in &mut self.bars {
                b.panel.reshape(bar_anchor(t), (0, t.height), t.height as i32);
                b.hover = None;
            }
        }
        if t.icon_font != old.icon_font {
            self.art.icon_font = icon_font(t);
        }
        self.art.forget_icons();
        let moved = (t.notifs_left, t.bottom()) != (old.notifs_left, old.bottom());
        if let Ok(mut st) = self.notifs.lock() {
            st.default_timeout = Some(t.toast_timeout);
        }
        if t.clock_has_seconds() != old.clock_has_seconds() {
            self.start_clock();
        }
        if moved {
            // made again on the new side
            self.toasts = None;
            if self.centre.take().is_some() {
                self.open_centre(true);
            }
        }
        self.tick_clock();
        self.bars_dirty();
        self.notif_dirty = true;
        self.floaters.iter_mut().for_each(|f| f.dirty = true);
        (self.mood.slam_wpm, self.mood.nap_after) = (self.theme.slam_wpm, self.theme.nap_after);
        self.tick_mood();
        self.frame_check = true;
        let animate = self.theme.ws.animate;
        for b in &mut self.bars {
            b.frames.iter_mut().for_each(|f| f.dirty = true);
            // new looks: the slots take them at once
            b.ws_anim = wsanim::Anim::new(animate);
        }
        self.relight();
    }

    /// (Re)starts the clock timer: every minute, or every second when the format shows seconds.
    fn start_clock(&mut self) {
        if let Some(t) = self.clock_timer.take() {
            self.handle.remove(t);
        }
        let secs = self.theme.clock_has_seconds();
        self.clock_timer = self
            .handle
            .insert_source(Timer::from_duration(clock::until_next(secs)), move |_, _, app| {
                app.tick_clock();
                TimeoutAction::ToDuration(clock::until_next(secs))
            })
            .ok();
    }

    pub fn scale_changed(&mut self, surface: &wl_surface::WlSurface, scale120: u32, _qh: &QueueHandle<Self>) {
        match self.which(surface) {
            Some(Surf::Bar(i)) if self.bars[i].panel.scale120 != scale120 => {
                self.bars[i].panel.scale120 = scale120;
                self.bars[i].dirty = true;
                // the popups lay text out at the first bar's scale
                self.notif_dirty = true;
            }
            Some(w @ (Surf::Toasts | Surf::Centre)) => {
                if let Some(p) = self.popup_mut(w)
                    && p.panel.scale120 != scale120 {
                        p.panel.scale120 = scale120;
                        p.dirty = true;
                    }
            }
            Some(Surf::Floater(i)) => {
                let f = &mut self.floaters[i];
                if f.panel.scale120 != scale120 {
                    f.panel.scale120 = scale120;
                    f.dirty = true;
                }
            }
            Some(Surf::Frame(i, j)) => {
                let f = &mut self.bars[i].frames[j];
                if f.panel.scale120 != scale120 {
                    f.panel.scale120 = scale120;
                    f.dirty = true;
                }
            }
            _ => {}
        }
    }

    pub fn set_workspaces(&mut self, ws: hypr::Workspaces) {
        if ws != self.model.ws {
            self.model.ws = ws;
            for b in &mut self.bars {
                b.ws_active = self.model.ws.active_on(&b.name);
            }
            self.retarget_ws();
            self.strips_dirty();
        }
    }

    /// The workspaces need drawing again, wherever they are
    fn strips_dirty(&mut self) {
        // glass changes with the workspace, on the bar and the frame both
        let (rail, glass) = (rail::shown(&self.theme), self.theme.glass > 0.0);
        if rail || glass {
            self.bars.iter_mut().for_each(BarSurf::rail_dirty);
        }
        if !rail || glass {
            self.bars_dirty();
        }
        if glass {
            self.popups_dirty();
        }
    }

    /// The focused window's class: the bars show its program's name
    fn set_app(&mut self, class: String) {
        self.model.app = Some(appname::of(&class).name);
        self.app_class = class;
        self.close_app_menu();
        if self.theme.has(theme::Module::Window) {
            self.bars_dirty();
        }
    }

    fn ws_busy(&self, now: f64) -> bool {
        self.bars.iter().any(|b| b.ws_anim.busy(now) || b.glass.busy(now, self.theme.ws.animate))
    }

    /// Sends each bar's slots towards their states' looks (each bar with its own display's
    /// workspace active); while any moves, a timer redraws the bars
    fn retarget_ws(&mut self) {
        let now = self.secs();
        let last = self.model.ws.last(self.theme.ws.shown);
        let mut ws = self.model.ws.clone();
        for b in &mut self.bars {
            ws.active = b.ws_active;
            // elsewhere it isn't known which workspaces have windows
            let clear = self.hyprland && ws.is_empty(b.ws_active);
            b.glass.set(if clear { self.theme.glass } else { 0.0 }, now, self.theme.ws.animate);
            for id in 1..=last {
                let t = if b.light { &self.light_theme } else { &self.theme };
                let target = t.ws.target(wsanim::state(&ws, id), id);
                b.ws_anim.set(id, target, now);
            }
        }
        if self.ws_timer.is_none() && self.ws_busy(now) {
            self.ws_timer = self
                .handle
                .insert_source(Timer::from_duration(WS_FRAME), |_, _, app| {
                    app.strips_dirty();
                    if app.ws_busy(app.secs()) {
                        TimeoutAction::ToDuration(WS_FRAME)
                    } else {
                        // this last pass draws them settled
                        app.ws_timer = None;
                        TimeoutAction::Drop
                    }
                })
                .ok();
        }
    }

    fn focus_workspace(&self, id: i32) {
        if self.hyprland {
            hypr::focus_workspace(&id.to_string());
        } else if let Some(ws) = &self.ext_ws {
            ws.focus(id);
        }
    }

    /// The next (1) or previous (-1) workspace
    fn step_workspace(&self, step: i32) {
        if self.hyprland {
            hypr::focus_workspace(if step > 0 { "\"e+1\"" } else { "\"e-1\"" });
        } else if let Some(ws) = &self.ext_ws {
            ws.step(step);
        }
    }

    /// Redraws whatever changed. Called after every batch of events.
    fn render(&mut self) {
        if self.ws_dirty {
            self.ws_dirty = false;
            if let Some(ws) = self.hyprland.then(hypr::workspaces).flatten() {
                self.set_workspaces(ws);
            }
        }
        if self.notif_dirty {
            self.notif_dirty = false;
            self.sync_notifs();
        }
        if self.floaters_dirty {
            self.floaters_dirty = false;
            self.reconcile_floaters();
        }
        if self.frame_check {
            self.frame_check = false;
            self.reconcile_frame();
        }
        // the program's menu went: its name in the bar is no longer lit
        if !self.menu.as_ref().is_some_and(|m| matches!(m.from, MenuFrom::App(_))) {
            for b in self.bars.iter_mut().filter(|b| b.app_menu) {
                b.app_menu = false;
                b.dirty = true;
            }
        }
        self.draw_frames();
        let mut drew = false;
        let asked = self.secs();
        let sound_on = self.sound_on;
        for f in self.floaters.iter_mut().filter(|f| f.dirty && f.panel.configured) {
            let light = self.bars.iter().any(|b| b.name == f.output && b.light);
            let t = if light { &self.light_theme } else { &self.theme };
            drew = true;
            f.dirty = false;
            let (s, w, h) = (f.panel.scale(), f.panel.w as f32, f.panel.h as f32);
            let pm = f.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: t, art: &mut self.art, dry: false };
            let pose = f.shown.unwrap_or(tabby::Pose::still((tabby::Row::Sleep, 0)));
            float::draw(&mut ctx, pose, w, h, f.hover, sound_on);
            if std::mem::take(&mut self.want_frame) {
                self.frame_pending = Some(asked);
                f.panel.surface().frame(&self.qh, panel::FrameCb);
            }
            f.panel.present(&self.g.shm);
        }
        if drew {
            // a resize rasterises every size it passes through; keep only the ones on screen
            let mut keep: Vec<u32> = self.floaters.iter().map(|f| (f.panel.w as f32 * f.panel.scale()).round() as u32).collect();
            keep.extend(self.bars.iter().map(|b| (bar::tabby_size(&self.theme) * b.panel.scale()).round() as u32));
            self.art.forget_sizes_except(&keep);
        }
        let (light, glass) = self.toasts.as_ref().map_or((false, 0.0), |p| self.look_on(&p.on));
        if let Some(p) = self.toasts.as_mut().filter(|p| p.dirty && p.panel.configured) {
            let t = if light { &self.light_theme } else { &self.theme };
            p.dirty = false;
            let (s, w, h) = (p.panel.scale(), p.panel.w as f32, p.panel.h as f32);
            let pm = p.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: t, art: &mut self.art, dry: false };
            p.hits = popup::draw_toasts(&mut ctx, w, h, &p.cards, p.hover, glass);
            p.panel.set_input(&self.g, popup::toast_body(&self.theme, w, h).map(|v| v as i32).into());
            p.panel.present(&self.g.shm);
        }
        let (light, glass) = self.centre.as_ref().map_or((false, 0.0), |p| self.look_on(&p.on));
        if let Some(p) = self.centre.as_mut().filter(|p| p.dirty && p.panel.configured) {
            let t = if light { &self.light_theme } else { &self.theme };
            p.dirty = false;
            let (s, w, h) = (p.panel.scale(), p.panel.w as f32, p.panel.h as f32);
            self.centre_scroll = self.centre_scroll.clamp(0.0, popup::centre_max_scroll(&p.cards, h));
            let dnd = self.model.dnd;
            let pm = p.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: t, art: &mut self.art, dry: false };
            p.hits = popup::draw_centre(&mut ctx, w, h, &p.cards, dnd, self.centre_scroll, p.hover, glass);
            // clicks on the flares' hollow go to the window under it
            p.panel.set_input(&self.g, popup::centre_body(&self.theme, w, h).map(|v| v as i32).into());
            p.panel.present(&self.g.shm);
        }
        let (now, last) = (self.secs(), self.model.ws.last(self.theme.ws.shown));
        let focused = self.model.ws.active;
        for i in 0..self.bars.len() {
            let b = &mut self.bars[i];
            if !b.panel.configured {
                continue;
            }
            if !b.dirty && b.tabby_dirty {
                // the tabbies alone: put back the bar under each, draw it over, damage just that
                b.tabby_dirty = false;
                let pose = b.tabby.unwrap_or(tabby::Pose::still((tabby::Row::Sleep, 0)));
                let pm = b.panel.canvas();
                let mut rect: Option<(i32, i32, i32, i32)> = None;
                for (x, y, w, under) in &b.under {
                    tabby::put(pm, under, *x, *y);
                    self.art.tabby(*w).draw_pose(pm, pose, *x, *y);
                    let (x1, y1) = (x + under.width() as i32, y + under.height() as i32);
                    rect = Some(match rect {
                        None => (*x, *y, x1, y1),
                        Some((a, b2, c, d)) => (a.min(*x), b2.min(*y), c.max(x1), d.max(y1)),
                    });
                }
                if b.tabby.is_some() && std::mem::take(&mut self.want_frame) {
                    self.frame_pending = Some(now);
                    b.panel.surface().frame(&self.qh, panel::FrameCb);
                }
                b.panel.present_part(&self.g.shm, rect.map(|(x0, y0, x1, y1)| (x0, y0, x1 - x0, y1 - y0)));
                continue;
            }
            if !b.dirty {
                continue;
            }
            b.dirty = false;
            b.tabby_dirty = false;
            // its own display's workspace, for this bar only
            self.model.ws.active = b.ws_active;
            self.model.glass = b.glass.at(now, self.theme.ws.animate);
            self.model.here.clone_from(&b.name);
            self.model.app_menu = b.app_menu;
            // the tabbies are drawn after, over a kept copy of the bar under them
            self.model.tabby = None;
            self.art.docked_at.clear();
            self.model.ws_slots = (1..=last).filter_map(|id| b.ws_anim.slot(id, now)).collect();
            if self.model.ws_slots.len() != last as usize {
                self.model.ws_slots.clear(); // drawn still from the theme
            }
            let s = b.panel.scale();
            let len = b.panel.w as f32;
            let pm = b.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: if b.light { &self.light_theme } else { &self.theme }, art: &mut self.art, dry: false };
            b.hits = bar::draw(&mut ctx, len, &self.model, b.hover);
            b.under.clear();
            if let Some(pose) = b.tabby {
                for (x, y, w) in std::mem::take(&mut self.art.docked_at) {
                    let (tw, th) = self.art.tabby(w).size();
                    let r = tiny_skia::IntRect::from_xywh(x, y, tw, th).and_then(|r| pm_rect(b.panel.pixmap.as_ref()?, r));
                    if let Some(under) = r {
                        b.under.push((x, y, w, under));
                    }
                    if let Some(pm) = b.panel.pixmap.as_mut() {
                        self.art.tabby(w).draw_pose(pm, pose, x, y);
                    }
                }
            }
            if b.tabby.is_some() && std::mem::take(&mut self.want_frame) {
                self.frame_pending = Some(now);
                b.panel.surface().frame(&self.qh, panel::FrameCb);
            }
            b.panel.present(&self.g.shm);
            self.model.ws.active = focused;
        }
        if self.menu.as_ref().is_some_and(|m| m.dirty && m.panel.configured) {
            let (current, workspace) = match self.menu.as_ref().map(|m| (&m.from, &m.items)) {
                Some((MenuFrom::App(w), _)) => (None, w.workspace()),
                Some((MenuFrom::Caffeine, _)) => (None, 0),
                Some((_, items)) => (self.menu_current(items), 0),
                None => (None, 0),
            };
            let (light, glass) = self.look_on(&self.menu.as_ref().unwrap().on);
            let t = if light { &self.light_theme } else { &self.theme };
            let m = self.menu.as_mut().unwrap();
            // a tabby's menu floats by itself: solid
            let glass = if matches!(m.from, MenuFrom::Floater(_)) { 0.0 } else { glass };
            m.dirty = false;
            let (s, w, h) = (m.panel.scale(), m.panel.w as f32, m.panel.h as f32);
            let pm = m.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: t, art: &mut self.art, dry: false };
            menu::draw(&mut ctx, w, h, &m.items, m.round, menu::Marks { current, workspace, hover: m.hover }, glass);
            m.panel.present(&self.g.shm);
        }
    }

}

/// The part of `pm` inside `r`, clipped to it
fn pm_rect(pm: &tiny_skia::Pixmap, r: tiny_skia::IntRect) -> Option<tiny_skia::Pixmap> {
    let clip = tiny_skia::IntRect::from_ltrb(r.left().max(0), r.top().max(0), r.right().min(pm.width() as i32), r.bottom().min(pm.height() as i32))?;
    let mut out = tiny_skia::Pixmap::new(r.width(), r.height())?;
    let part = pm.clone_rect(clip)?;
    tabby::put(&mut out, &part, clip.left() - r.left(), clip.top() - r.top());
    Some(out)
}

fn bar_anchor(t: &theme::Theme) -> Anchor {
    Anchor::LEFT | Anchor::RIGHT | if t.bottom() { Anchor::BOTTOM } else { Anchor::TOP }
}

fn bar_spec(t: &theme::Theme) -> Spec {
    Spec {
        namespace: "bongobar",
        layer: Layer::Top,
        anchor: bar_anchor(t),
        size: (0, t.height),
        exclusive: t.height as i32,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::None,
    }
}

/// How the program's menu sits for a name starting at `x0` in the bar: against the bar, and which
/// of its corners are round (none against the bar or the frame)
fn app_menu_place(t: &theme::Theme, x0: f32) -> (Anchor, [bool; 4]) {
    let open = app_menu_x(t, x0) as f32 > t.frame_width as f32 || !t.frame;
    if t.bottom() {
        (Anchor::BOTTOM | Anchor::LEFT, [open, true, false, false])
    } else {
        (Anchor::TOP | Anchor::LEFT, [false, false, true, open])
    }
}

/// Where the menu, `w` wide, starts for a name from `x0` to `x1`: with it, or in the bar's centre
/// centred under it
fn app_menu_start(t: &theme::Theme, (x0, x1): (f32, f32), w: f32) -> f32 {
    if t.centre.contains(&theme::Module::Window) { (x0 + x1 - w) / 2.0 } else { x0 }
}

/// Runs an item's command, on its own: it stays when bongobar goes
fn run(command: &str) {
    use std::os::unix::process::CommandExt;
    if command.is_empty() {
        return;
    }
    match std::process::Command::new("sh").args(["-c", command]).stdin(std::process::Stdio::null()).process_group(0).spawn() {
        // waited for, so it leaves no zombie
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("bongobar: {command}: {e}"),
    }
}

/// Where caffeine's menu, `w` wide, starts: centred under its cup, on the screen and off the frame
fn caffeine_menu_x(t: &theme::Theme, (x0, x1): (f32, f32), w: f32, screen: f32) -> f32 {
    let edge = if t.frame { t.frame_width as f32 } else { 0.0 } + 4.0;
    ((x0 + x1 - w) / 2.0).min(screen - edge - w).max(edge).round()
}

/// Its left edge: under the name, but not over the frame
fn app_menu_x(t: &theme::Theme, x0: f32) -> i32 {
    if t.frame { (x0.round() as i32).max(t.frame_width as i32) } else { x0.round() as i32 }
}

/// Toasts: in the corner on the notifications' side, at the bar's edge of the screen
fn toast_anchor(t: &theme::Theme) -> Anchor {
    (if t.notifs_left { Anchor::LEFT } else { Anchor::RIGHT }) | if t.bottom() { Anchor::BOTTOM } else { Anchor::TOP }
}

/// The notification panel: full height on the notifications' side
fn centre_anchor(t: &theme::Theme) -> Anchor {
    Anchor::TOP | Anchor::BOTTOM | if t.notifs_left { Anchor::LEFT } else { Anchor::RIGHT }
}

/// The font for text workspace icons, when the config names one
fn icon_font(t: &theme::Theme) -> Option<draw::Text> {
    let name = t.icon_font.as_deref()?;
    theme::font_path(name).and_then(|p| draw::Text::load(&p).ok())
}

/// `bongobar --snapshot out.png [hover]`: draws the bar offscreen with live data and writes a PNG,
/// without connecting to Wayland. For checking the look without touching the desktop. With hover
/// "displays" it makes up a second display holding workspaces 6 to 10; with "glass" the bar is as
/// on a workspace with no windows. The whole screen shows the panel with "notifs", toasts with
/// "battery".
fn snapshot(path: &str, hover: Option<&str>) {
    let theme = theme::Theme::load().unwrap_or_else(|e| {
        eprintln!("bongobar: {e}");
        theme::Theme::default()
    });
    // the last word can be "light", for light mode, and "clear", for glass under the popups
    let words: Vec<String> = std::env::args().skip(4).collect();
    let said = |w: &str| words.iter().any(|x| x == w);
    let theme = if theme.mode == theme::Mode::Light || said("light") { theme.lit() } else { theme };
    let font = theme::font_path(&theme.font).expect("font");
    let mut text = draw::Text::load(&font).expect("font");
    let net = sys::net();
    let model = bar::Model {
        time: clock::format(theme.clock_format.as_str()),
        date: clock::format(&theme.date_format),
        // the live ones under Hyprland, else a sample: on 2, windows on 1, 2 and 4
        ws: hypr::workspaces().filter(|_| hover != Some("displays")).unwrap_or_else(|| hypr::Workspaces {
            occupied: vec![1, 2, 4, 5, 6, 7, 10],
            active: 2,
            per_monitor: Vec::new(),
            homes: (1..=10).map(|i| (i, if i < 6 { "eDP-1" } else { "HDMI-A-1" }.to_string())).collect(),
        }),
        app: Some(appname::of("brave-browser").name),
        app_menu: hover != Some("glass"),
        glass: if hover == Some("glass") || said("clear") { theme.glass } else { 0.0 },
        battery: sys::battery(),
        ssid: if matches!(net, sys::Net::Wifi(_)) { sys::ssid() } else { None },
        net,
        notif_count: 2,
        dnd: false,
        docked: 1,
        floating_on: Vec::new(),
        here: "eDP-1".into(),
        tabby: Some(tabby::Pose::still((tabby::Row::Type, 3))),
        paw: art::Paw::Left,
        wpm: 64,
        ws_slots: Vec::new(),
        laptop_kb: Some(false),
        caffeine: caffeine::Status {
            auto: true,
            holders: if hover == Some("awake") { vec![caffeine::Holder { name: "claude".into(), pid: 1427 }, caffeine::Holder { name: "claude".into(), pid: 1429 }] } else { vec![] },
            ..Default::default()
        },
    };
    let mut art = art::Art::new(icon_font(&theme));
    let s = 4.0_f32 / 3.0;
    let (w, h) = (1920.0_f32, theme.height as f32);
    let mut pm = tiny_skia::Pixmap::new((w * s) as u32, (h * s).ceil() as u32).expect("pixmap");
    let hover = match hover {
        Some("clock") => Some(bar::Hit::Clock),
        Some("wifi") => Some(bar::Hit::Wifi),
        Some("battery") => Some(bar::Hit::Battery),
        Some("notifs") => Some(bar::Hit::Notifs),
        Some("cat") => Some(bar::Hit::Cat),
        Some("caffeine" | "awake") => Some(bar::Hit::Caffeine),
        Some("settings") => Some(bar::Hit::Settings),
        Some("laptopkb") => Some(bar::Hit::LaptopKb),
        Some(ws) => ws.parse().ok().map(bar::Hit::Workspace),
        None => None,
    };
    let mut ctx = bar::Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
    let screen_h = 1200.0_f32;
    let hits = bar::draw(&mut ctx, w, &model, hover);
    pm.save_png(path).expect("png");
    // The whole screen: the bar, the frame with the workspaces, and the program's menu
    let mut screen = {
        use theme::Edge;
        let sh = screen_h;
        let (band, side_h) = (theme.frame_width as f32, sh - h);
        let px = |v: f32| (v * s).round() as i32;
        let new = |w: f32, h: f32| tiny_skia::Pixmap::new((w * s).ceil() as u32, (h * s).ceil() as u32).expect("pixmap");
        let mut screen = new(w, sh);
        draw::clear(&mut screen, draw::Rgba::hex(if said("light") { 0xb8cbd6 } else { 0x4a5a6a }));
        let bottom = theme.bottom();
        let top = if bottom { 0.0 } else { h };
        art::blit(&mut screen, &pm, 0, if bottom { px(sh - h) } else { 0 });
        if theme.frame {
            for (edge, corners) in frame::edges(theme.edge) {
                let across = frame::across(theme.frame_width, theme.frame_radius, corners) as f32;
                let (fw, fh) = if corners { (across, side_h) } else { (w - 2.0 * band, across) };
                let mut f = new(fw, fh);
                frame::draw(&mut f, theme.edge, edge, corners, (fw, fh), band, theme.frame_radius, theme.bg, model.glass);
                if let Some(side) = rail_side(&theme, edge) {
                    let mut ctx = bar::Ctx { pm: &mut f, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
                    rail::draw(&mut ctx, &model, hover, side, (fw, fh));
                }
                let (x, y) = match edge {
                    Edge::Left => (0.0, top),
                    Edge::Right => (w - fw, top),
                    Edge::Top => (band, 0.0),
                    Edge::Bottom => (band, sh - fh),
                };
                art::blit(&mut screen, &f, px(x), px(y));
            }
        }
        if let Some(span) = hits.span(bar::Hit::Window) {
            let win = hypr::Window::default();
            let items = menu::app_items(&appname::of("brave-browser").actions, &win, &model.ws.groups(10), &[("HDMI-A-1".into(), 7)]);
            let (mw, mh) = menu::size(&mut text, s, theme.text_size, &items);
            let (mw, mh) = (mw as f32, mh as f32);
            let x0 = app_menu_start(&theme, span, mw);
            let mut f = new(mw, mh);
            let mut ctx = bar::Ctx { pm: &mut f, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
            menu::draw(&mut ctx, mw, mh, &items, app_menu_place(&theme, x0).1, menu::Marks { workspace: 2, hover: Some((1, 0)), ..Default::default() }, model.glass);
            art::blit(&mut screen, &f, px(app_menu_x(&theme, x0) as f32), px(if bottom { sh - h - mh } else { h }));
        }
        screen
    };

    // The popups, with made-up notifications, next to it
    let now = std::time::Instant::now();
    let mk = |id, app: &str, summary: &str, body: &str, urgency, value| notifs::Notif {
        id,
        app: app.into(),
        summary: summary.into(),
        body: body.into(),
        icon: String::new(),
        urgency,
        actions: vec![],
        value,
        tag: None,
        transient: false,
        expires: None,
        toast: true,
        at: now,
    };
    let list = [
        mk(3, "osd", "Volume", "", 1, Some(45)),
        mk(2, "Firefox", "Download finished", "thesis-draft-v7-final-final.pdf has finished downloading to ~/Downloads", 1, None),
        mk(1, "Battery", "Battery low", "15% left. Plug in soon.", 2, None),
    ];
    let tw = theme.toast_w - 2.0 * popup::TOAST_PAD;
    let cards: Vec<_> = list.iter().map(|n| popup::card(&mut text, s, n, tw, 3)).collect();
    let th = popup::toasts_height(&cards);
    let (fw, fh) = (theme.toast_w + popup::flare(&theme), th + popup::flare(&theme));
    let mut pm = tiny_skia::Pixmap::new((fw * s) as u32, (fh * s).ceil() as u32).expect("pixmap");
    let mut ctx = bar::Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
    popup::draw_toasts(&mut ctx, fw, fh, &cards, Some(popup::PopHit::Close(2)), model.glass);
    pm.save_png(path.replace(".png", "-toasts.png")).expect("png");
    // where a popup sits on the screen, against the bar and the frame
    let band = if theme.frame { theme.frame_width as f32 } else { 0.0 };
    let place = |pm: &tiny_skia::Pixmap| {
        // its far edges to the pixel, as its size was rounded
        let px = |v: f32| (v * s).round() as i32;
        let x = if theme.notifs_left { px(band) } else { px(w - band) - pm.width() as i32 };
        (x, if theme.bottom() { px(screen_h - h) - pm.height() as i32 } else { px(h) })
    };
    if hover == Some(bar::Hit::Battery) {
        let (x, y) = place(&pm);
        art::blit(&mut screen, &pm, x, y);
    }

    let (cw, ch) = (theme.centre_w + popup::flare(&theme), screen_h - h - band);
    let cards: Vec<_> = list.iter().map(|n| popup::card(&mut text, s, n, theme.centre_w - 28.0, 6)).collect();
    let mut pm = tiny_skia::Pixmap::new((cw * s) as u32, (ch * s) as u32).expect("pixmap");
    let mut ctx = bar::Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
    popup::draw_centre(&mut ctx, cw, ch, &cards, true, 0.0, Some(popup::PopHit::Clear), model.glass);
    pm.save_png(path.replace(".png", "-centre.png")).expect("png");
    if hover == Some(bar::Hit::Notifs) {
        let (x, y) = place(&pm);
        art::blit(&mut screen, &pm, x, y);
    }
    screen.save_png(path.replace(".png", "-screen.png")).expect("png");

    // The tabby's three rows, frame by frame, at floating size on the bar's colour, and at the
    // size it has docked in the bar beside them
    let big = (160.0 * s).round() as u32;
    let small = (bar::tabby_size(&theme) * s).round() as u32;
    let (bh, sh) = ((big as f32 * tabby::ASPECT).ceil() as u32, (small as f32 * tabby::ASPECT).ceil() as u32);
    let mut pm = tiny_skia::Pixmap::new(5 * (big + 8) + 5 * (small + 8) + 8, 3 * (bh + 8) + 8).expect("pixmap");
    draw::clear(&mut pm, theme.bg);
    for (r, row) in [tabby::Row::Sleep, tabby::Row::Pet, tabby::Row::Type].into_iter().enumerate() {
        let y = 8 + r as u32 * (bh + 8);
        for i in 0..5 {
            art.tabby(big).draw(&mut pm, (row, i), (8 + i as u32 * (big + 8)) as i32, y as i32);
            let sx = 5 * (big + 8) + 8 + i as u32 * (small + 8);
            art.tabby(small).draw(&mut pm, (row, i), sx as i32, (y + (bh - sh) / 2) as i32);
        }
    }
    pm.save_png(path.replace(".png", "-tabby.png")).expect("png");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--snapshot") => {
            snapshot(args.get(2).map_or("bar.png", String::as_str), args.get(3).map(String::as_str));
            return;
        }
        // the settings window, a program of its own (settings/)
        Some("settings") => {
            use std::os::unix::process::CommandExt;
            let e = std::process::Command::new("dials").args(&args[2..]).exec();
            eprintln!("bongobar: dials: {e} (it's in settings/, see its README.md)");
            std::process::exit(1);
        }
        Some("ipc") => std::process::exit(ipc::client(&args[2..])),
        // every in-between the tabby morphs, for checking by eye (not in --help)
        Some("--tabby-sheet") => {
            let out = args.get(2).map_or("tabby-sheet.png", String::as_str);
            let width = args.get(3).and_then(|w| w.parse().ok()).unwrap_or(200);
            let steps = args.get(4).and_then(|w| w.parse().ok()).unwrap_or(6);
            tabby::contact_sheet(width, steps).expect("sheet").save_png(out).expect("png");
            return;
        }
        // a sound pack typed into a WAV, to check it without a sound card (not in --help)
        Some("--sound-test") => {
            let (Some(pack), Some(out)) = (args.get(2), args.get(3)) else {
                eprintln!("bongobar --sound-test <pack> <out.wav> [text]");
                std::process::exit(2);
            };
            let text = args.get(4).map_or("the quick brown fox jumps over the lazy dog", String::as_str);
            match sound::find(pack).and_then(|d| sound::render_test(&d, std::path::Path::new(out), text, 100)) {
                Ok(m) => println!("{m}"),
                Err(e) => {
                    eprintln!("bongobar: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Some("--default-config") => {
            print!("{}", theme::EXAMPLE);
            return;
        }
        Some("-h" | "--help") => {
            println!("bongobar            run the bar\nbongobar settings [network|sound|wallpaper|bongobar]\n                    open the settings window\nbongobar ipc <cmd>  {}\nbongobar --default-config   print the documented default config\n\nSettings: {}", ipc::HELP, theme::config_path().display());
            return;
        }
        _ => {}
    }
    let Some(listener) = ipc::listen() else {
        eprintln!("bongobar is already running");
        std::process::exit(1);
    };
    let conn = Connection::connect_to_env().expect("not running under Wayland");
    let (globals, queue) = registry_queue_init::<App>(&conn).expect("wayland registry");
    let qh = queue.handle();

    let g = Globals {
        compositor: CompositorState::bind(&globals, &qh).expect("wl_compositor"),
        layer_shell: LayerShell::bind(&globals, &qh).expect("wlr-layer-shell"),
        shm: Shm::bind(&globals, &qh).expect("wl_shm"),
        viewporter: globals.bind(&qh, 1..=1, NoEvents).expect("wp_viewporter"),
        fractional: globals.bind(&qh, 1..=1, NoEvents).ok(),
    };

    // Hyprland's own sockets under Hyprland; elsewhere the standard workspace protocol
    let in_hypr = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("Hyprland"));
    let ext_ws = if in_hypr { None } else { extws::ExtWs::bind(&globals, &qh) };
    let hyprland = in_hypr || (ext_ws.is_none() && hypr::request("j/version").is_ok());

    let (theme, config_err) = theme::start(&theme::config_path(), &theme::kept_path());
    let font = theme::font_path(&theme.font).expect("no font found");
    let text = draw::Text::load(&font).expect("font");

    let mut event_loop: EventLoop<App> = EventLoop::try_new().expect("event loop");
    let handle = event_loop.handle();

    let mut app = App {
        registry: RegistryState::new(&globals),
        seat: SeatState::new(&globals, &qh),
        output: OutputState::new(&globals, &qh),
        g,
        pointer: None,
        keyboard: None,
        qh: qh.clone(),
        handle: handle.clone(),
        text,
        config_text: std::fs::read_to_string(theme::config_path()).ok(),
        clock_timer: None,
        art: art::Art::new(icon_font(&theme)),
        critters: critters::Critters::load(),
        mood: tabby::Mood::new(theme.slam_wpm, theme.nap_after),
        mood_timer: None,
        want_frame: false,
        frame_pending: None,
        light_theme: theme.lit(),
        wallpapers: wallpaper::load(),
        theme,
        // one per display, made as each is announced
        bars: Vec::new(),
        model: bar::Model::default(),
        ws_dirty: true,
        app_class: String::new(),
        hypr_buf: Vec::new(),
        hyprland,
        laptop_kb: laptopkb::LaptopKb::default(),
        caffeine_tx: None,
        ext_ws,
        notifs: notifs::Shared::default(),
        dbus: None,
        notif_dirty: true,
        expiry: None,
        toasts: None,
        centre: None,
        centre_scroll: 0.0,
        floaters: Vec::new(),
        floaters_dirty: true,
        frame_check: true,
        epoch: std::time::Instant::now(),
        ws_timer: None,
        exit: false,
        sound_on: false,
        sound_pick: None,
        menu: None,
        sound_tx: None,
    };
    if let Ok(mut st) = app.notifs.lock() {
        st.default_timeout = Some(app.theme.toast_timeout);
    }
    if let Some(e) = config_err {
        app.config_error(&e);
    }
    app.tick_clock();
    app.tick_sys();
    app.sync_critters();

    WaylandSource::new(conn, queue).insert(handle.clone()).expect("wayland source");

    app.start_clock();

    // The config file: reload whenever it is saved
    if let Some(fd) = theme::watch() {
        handle
            .insert_source(Generic::new(fd, Interest::READ, Mode::Level), |_, fd, app| {
                theme::drain(fd.as_ref());
                theme::rewatch(fd.as_ref());
                app.reload_config();
                Ok(PostAction::Continue)
            })
            .expect("config watch");
    }

    handle
        .insert_source(Timer::from_duration(SYS_EVERY), |_, _, app| {
            app.tick_sys();
            TimeoutAction::ToDuration(SYS_EVERY)
        })
        .expect("sys timer");

    // Keyboards come and go (Bluetooth ones especially) without an event of their own; only
    // looked for when the bar shows the switch
    if app.theme.has(theme::Module::LaptopKeyboard) {
        app.tick_laptop_kb();
    }
    handle
        .insert_source(Timer::from_duration(LAPTOP_KB_EVERY), |_, _, app| {
            if app.theme.has(theme::Module::LaptopKeyboard) || app.model.laptop_kb == Some(true) {
                app.tick_laptop_kb();
            }
            TimeoutAction::ToDuration(LAPTOP_KB_EVERY)
        })
        .expect("laptop keyboard timer");

    match if app.hyprland { hypr::events() } else { Err(std::io::Error::other("not Hyprland")) } {
        Ok(stream) => {
            app.set_app(hypr::active_window().class);
            handle
                .insert_source(Generic::new(stream, Interest::READ, Mode::Level), |_, stream, app| {
                    use std::io::Read;
                    let mut r: &std::os::unix::net::UnixStream = stream.as_ref();
                    let mut chunk = [0u8; 4096];
                    loop {
                        match r.read(&mut chunk) {
                            // Hyprland went away: the session is over
                            Ok(0) => {
                                app.exit = true;
                                return Ok(PostAction::Remove);
                            }
                            Ok(n) => app.hypr_buf.extend_from_slice(&chunk[..n]),
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                            Err(e) => return Err(e),
                        }
                    }
                    for line in hypr::take_lines(&mut app.hypr_buf) {
                        if hypr::affects_workspaces(&line) {
                            app.ws_dirty = true;
                        }
                        // titles change often; the program seldom
                        if let Some(class) = hypr::activated_class(&line)
                            && class != app.app_class
                        {
                            app.set_app(class.to_string());
                        }
                    }
                    Ok(PostAction::Continue)
                })
                .expect("hyprland events");
        }
        Err(e) if app.hyprland => eprintln!("bongobar: no Hyprland event socket ({e}); workspaces will not update"),
        Err(_) if app.ext_ws.is_none() => eprintln!("bongobar: the compositor offers no ext-workspace-v1; workspaces will not show"),
        Err(_) => {}
    }

    // Caffeine: its thread looks for the programs at work, and holds the lock
    let (awake_tx, awake_rx) = channel::channel::<caffeine::Status>();
    handle
        .insert_source(awake_rx, |ev, _, app| {
            if let ChanEvent::Msg(st) = ev {
                app.caffeine_news(st);
            }
        })
        .expect("caffeine channel");
    app.caffeine_tx = Some(caffeine::start(awake_tx));
    app.caffeine_config();

    // Switch sounds: the player reports whether its pack loaded
    let (sound_tx, sound_rx) = channel::channel::<sound::Msg>();
    app.sound_tx = Some(sound_tx);
    handle
        .insert_source(sound_rx, |ev, _, app| {
            if let ChanEvent::Msg(m) = ev {
                app.sound_msg(m);
            }
        })
        .expect("sound channel");
    let st = sound::load_state();
    app.sound_pick = st.pack;
    if st.on
        && let Err(e) = app.set_sound(true)
    {
        app.toast("Switch sounds off", e, "bongobar-sound");
    }
    app.fetch_packs();

    let (key_tx, key_rx) = channel::channel::<keys::Msg>();
    if !keys::start(key_tx) {
        eprintln!("bongobar: no keyboard readable under /dev/input (is the user in the input group?); the tabby will sleep");
    }
    handle
        .insert_source(key_rx, move |ev, _, app| {
            match ev {
                ChanEvent::Msg(keys::Msg::Press) => {
                    // typing puts a menu away
                    app.menu = None;
                    let now = app.secs();
                    app.mood.press(now, app.critters.wpm);
                }
                ChanEvent::Msg(keys::Msg::Wpm(n)) => app.critters.wpm = n,
                ChanEvent::Closed => {}
            }
            app.sync_critters();
        })
        .expect("key channel");

    // Notifications: zbus serves them from its own thread and pings this loop on every change
    let (notif_tx, notif_rx) = channel::channel::<notifs::Msg>();
    app.dbus = notifs::serve(app.notifs.clone(), notif_tx);
    handle
        .insert_source(notif_rx, |ev, _, app| {
            if let ChanEvent::Msg(notifs::Msg::Changed) = ev {
                app.notif_dirty = true;
            }
        })
        .expect("notification channel");

    handle
        .insert_source(Generic::new(listener, Interest::READ, Mode::Level), |_, l, app| {
            while let Ok((stream, _)) = l.accept() {
                if let Some(line) = ipc::read_command(&stream) {
                    let reply = app.command(&line);
                    ipc::answer(&stream, &reply);
                }
            }
            Ok(PostAction::Continue)
        })
        .expect("ipc socket");

    while !app.exit {
        app.render();
        // the compositor going away (the session ending) is the usual way out
        if let Err(e) = event_loop.dispatch(None, &mut app) {
            eprintln!("bongobar: the Wayland connection ended ({e})");
            break;
        }
    }
    let _ = std::fs::remove_file(ipc::path());
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        self.make_bar(o);
        // Hyprland names the new monitor's workspace too
        self.ws_dirty = true;
        self.floaters_dirty = true;
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        // its name may come late
        if let Some(i) = self.bar_on(&o)
            && let Some(name) = self.output.info(&o).and_then(|i| i.name)
            && self.bars[i].name != name
        {
            self.bars[i].name = name;
            self.ws_dirty = true;
        }
        self.floaters_dirty = true;
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        // its bar, tooltip and frame go with it; its critters move to another display meanwhile
        self.bars.retain(|b| b.output != o);
        self.floaters_dirty = true;
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(i) = self.bars.iter().position(|b| &b.panel.layer == layer) {
            // its display went
            self.bars.remove(i);
        } else if let Some(b) = self.bars.iter_mut().find(|b| b.frames.iter().any(|f| &f.panel.layer == layer)) {
            // made again while its bar is there
            b.frames.clear();
            b.frame_made = None;
            self.frame_check = true;
        } else if self.centre.as_ref().is_some_and(|p| &p.panel.layer == layer) {
            self.centre = None;
        } else if self.toasts.as_ref().is_some_and(|p| &p.panel.layer == layer) {
            self.toasts = None;
        } else if self.menu.as_ref().is_some_and(|m| &m.panel.layer == layer) {
            self.menu = None;
        } else {
            self.floaters.retain(|f| &f.panel.layer != layer);
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        for b in &mut self.bars {
            if &b.panel.layer == layer {
                if cfg.new_size.0 > 0 {
                    b.panel.w = cfg.new_size.0;
                }
                if cfg.new_size.1 > 0 {
                    b.panel.h = cfg.new_size.1;
                }
                b.panel.configured = true;
                b.dirty = true;
                return;
            }
            if let Some(f) = b.frames.iter_mut().find(|f| &f.panel.layer == layer) {
                (f.panel.w, f.panel.h) = (cfg.new_size.0.max(1), cfg.new_size.1.max(1));
                f.panel.configured = true;
                f.dirty = true;
                return;
            }
        }
        for p in [self.toasts.as_mut(), self.centre.as_mut()].into_iter().flatten() {
            if &p.panel.layer == layer {
                if cfg.new_size.0 > 0 {
                    p.panel.w = cfg.new_size.0;
                }
                if cfg.new_size.1 > 0 {
                    p.panel.h = cfg.new_size.1;
                }
                p.panel.configured = true;
                p.dirty = true;
            }
        }
        if let Some(m) = self.menu.as_mut().filter(|m| &m.panel.layer == layer) {
            (m.panel.w, m.panel.h) = (cfg.new_size.0.max(1), cfg.new_size.1.max(1));
            m.panel.configured = true;
            m.dirty = true;
            return;
        }
        if let Some(f) = self.floaters.iter_mut().find(|f| &f.panel.layer == layer) {
            if cfg.new_size.0 > 0 {
                f.panel.w = cfg.new_size.0;
            }
            if cfg.new_size.1 > 0 {
                f.panel.h = cfg.new_size.1;
            }
            f.panel.configured = true;
            f.dirty = true;
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat.get_pointer(qh, &seat).ok();
        }
        // Raw keycodes are enough (only Esc matters), so no keymap and no libxkbcommon
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(qh, Kbd));
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take() {
                p.release();
            }
        if cap == Capability::Keyboard
            && let Some(k) = self.keyboard.take() {
                k.release();
            }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for ev in events {
            match self.which(&ev.surface) {
                Some(Surf::Bar(i)) => self.bar_pointer(i, ev),
                Some(w @ (Surf::Toasts | Surf::Centre)) => self.popup_pointer(w, ev),
                Some(Surf::Floater(i)) => self.floater_pointer(i, ev),
                Some(Surf::Menu) => self.menu_pointer(ev),
                Some(Surf::Frame(i, j)) => self.rail_pointer(i, j, ev),
                None => {}
            }
        }
    }
}

impl App {
    fn bar_pointer(&mut self, i: usize, ev: &PointerEvent) {
        let hover = match ev.kind {
            PointerEventKind::Leave { .. } => None,
            _ => self.bars[i].hits.at(ev.position.0 as f32),
        };
        if hover != self.bars[i].hover {
            self.bars[i].hover = hover;
            self.bars[i].dirty = true;
            if hover == Some(bar::Hit::Wifi) && self.model.ssid.is_none() && matches!(self.model.net, sys::Net::Wifi(_)) {
                self.model.ssid = sys::ssid();
            }
        }
        // on to another item: the program's menu goes
        if hover.is_some_and(|h| h != bar::Hit::Window) {
            self.close_app_menu();
        }
        // rubbing the pointer over the docked tabbies pets them
        let now = self.secs();
        if hover == Some(bar::Hit::Cat) && matches!(ev.kind, PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. }) {
            if self.bars[i].pet.motion(now, ev.position) {
                self.tick_mood();
            }
        } else {
            self.bars[i].pet.leave();
        }
        match ev.kind {
            PointerEventKind::Press { button: BTN_LEFT, .. } => match hover {
                Some(bar::Hit::Workspace(id)) => self.focus_workspace(id),
                Some(bar::Hit::Cat) => self.critters_click(i),
                Some(bar::Hit::Window) => self.open_app_menu(i),
                Some(bar::Hit::Notifs) => self.open_centre(self.centre.is_none()),
                Some(bar::Hit::Caffeine) => self.caffeine(caffeine::Cmd::Manual(None)),
                Some(bar::Hit::Wifi) => run(&self.theme.click_wifi),
                Some(bar::Hit::Settings) => run(&self.theme.click_settings),
                Some(bar::Hit::LaptopKb) => {
                    if let Err(e) = self.set_laptop_kb(None) {
                        eprintln!("bongobar: laptop keyboard: {e}");
                    }
                }
                _ => {}
            },
            PointerEventKind::Press { button: BTN_RIGHT, .. } if hover == Some(bar::Hit::Caffeine) => self.open_caffeine_menu(i),
            PointerEventKind::Press { button: BTN_RIGHT | BTN_MIDDLE, .. } if hover == Some(bar::Hit::Notifs) => self.toggle_dnd(),
            _ => self.scroll_workspaces(hover, ev),
        }
    }

    /// Scrolling over the workspaces, in the bar or on the frame, steps through them
    fn scroll_workspaces(&self, hover: Option<bar::Hit>, ev: &PointerEvent) {
        if let PointerEventKind::Axis { vertical, .. } = ev.kind
            && matches!(hover, Some(bar::Hit::Workspace(_) | bar::Hit::Workspaces))
        {
            let d = if vertical.discrete != 0 { vertical.discrete as f64 } else { vertical.absolute };
            if d != 0.0 {
                self.step_workspace(if d > 0.0 { 1 } else { -1 });
            }
        }
    }

    /// The pointer on edge `j` of bar `i`'s frame: only sides with workspaces take it
    fn rail_pointer(&mut self, i: usize, j: usize, ev: &PointerEvent) {
        let b = &mut self.bars[i];
        let side = (b.frames[j].edge == theme::Edge::Right) as usize;
        let hover = match ev.kind {
            PointerEventKind::Leave { .. } => None,
            _ => b.rail_hits[side].at(ev.position.1 as f32),
        };
        if hover != b.rail_hover {
            b.rail_hover = hover;
            b.rail_dirty();
        }
        match (&ev.kind, hover) {
            (PointerEventKind::Press { button: BTN_LEFT, .. }, Some(bar::Hit::Workspace(id))) => self.focus_workspace(id),
            _ => self.scroll_workspaces(hover, ev),
        }
    }

    /// The critters in bar `i` clicked: whatever is docked floats out on its display; else the
    /// ones floating there dock; else the ones on other displays come over; with none at all, a
    /// tabby comes out there
    fn critters_click(&mut self, i: usize) {
        let here = self.bars[i].name.clone();
        let size = self.displays().into_iter().find(|d| d.0 == here).map(|d| d.2);
        let on_here = |c: &critters::Companion| !c.docked && c.output.as_deref() == Some(here.as_str());
        if self.critters.docked().next().is_some() {
            for c in self.critters.list.iter_mut().filter(|c| c.docked) {
                c.docked = false;
                critters::rehome(c, &here, size);
            }
        } else if self.critters.list.iter().any(on_here) {
            for c in self.critters.list.iter_mut().filter(|c| on_here(c)) {
                c.docked = true;
            }
        } else if self.critters.list.is_empty() {
            self.critters.add(-1.0, -1.0, critters::DEFAULT_SIZE, Some(here));
        } else {
            for c in &mut self.critters.list {
                critters::rehome(c, &here, size);
            }
        }
        self.critters.save();
        self.sync_critters();
    }

    fn popup_pointer(&mut self, which: Surf, ev: &PointerEvent) {
        let Some(p) = self.popup_mut(which) else { return };
        let hover = match ev.kind {
            PointerEventKind::Leave { .. } => None,
            _ => p.hits.at(ev.position.0 as f32, ev.position.1 as f32),
        };
        if hover != p.hover {
            p.hover = hover;
            p.dirty = true;
        }
        match ev.kind {
            PointerEventKind::Press { button, .. } => match (hover, button) {
                (Some(popup::PopHit::Card(id)), BTN_LEFT) => self.dismiss(id, true),
                (Some(popup::PopHit::Card(id) | popup::PopHit::Close(id)), _) => self.dismiss(id, false),
                (Some(popup::PopHit::Dnd), _) => self.toggle_dnd(),
                (Some(popup::PopHit::Clear), _) => self.clear_notifs(),
                _ => {}
            },
            PointerEventKind::Axis { vertical, .. } if which == Surf::Centre => {
                let d = if vertical.absolute != 0.0 { vertical.absolute } else { vertical.discrete as f64 * 40.0 };
                self.centre_scroll = (self.centre_scroll + d as f32).max(0.0);
                if let Some(p) = self.centre.as_mut() {
                    p.dirty = true;
                }
            }
            _ => {}
        }
    }
}

impl App {
    fn floater_pointer(&mut self, i: usize, ev: &PointerEvent) {
        let (px, py) = ev.position;
        let f = &mut self.floaters[i];
        match ev.kind {
            PointerEventKind::Motion { .. } => match f.drag {
                // The surface follows the pointer, so the grab point stays under it
                Some(Drag::Move { gx, gy }) => {
                    let (ox, oy) = (f.x, f.y);
                    f.x = (f.x + px - gx).max(0.0).round();
                    f.y = (f.y + py - gy).max(0.0).round();
                    if (f.x, f.y) != (ox, oy) {
                        f.panel.move_to(f.x as i32, f.y as i32);
                    }
                    return;
                }
                Some(Drag::Resize { off }) => {
                    let size = (px + off).clamp(critters::MIN_SIZE, critters::MAX_SIZE).round();
                    if (size - f.size).abs() >= 1.0 {
                        f.size = size;
                        f.panel.resize(size as u32, (size * tabby::ASPECT as f64).round() as u32);
                    }
                    return;
                }
                None => {}
            },
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                if f.drag.take().is_some() {
                    let (id, x, y, size) = (f.id.clone(), f.x, f.y, f.size);
                    if let Some(c) = self.critters.get_mut(&id) {
                        (c.x, c.y, c.size) = (x, y, size);
                    }
                    self.critters.save();
                }
                return;
            }
            _ => {}
        }
        if f.drag.is_some() {
            return;
        }
        let hover = match ev.kind {
            PointerEventKind::Leave { .. } => None,
            _ => float::hit(f.panel.w as f32, f.panel.h as f32, px as f32, py as f32, f.hover.is_some()),
        };
        if hover != f.hover {
            f.hover = hover;
            f.dirty = true;
        }
        // rubbing the pointer over it pets it
        match ev.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                let now = self.secs();
                if self.floaters[i].pet.motion(now, (px, py)) {
                    self.tick_mood();
                }
            }
            PointerEventKind::Leave { .. } => self.floaters[i].pet.leave(),
            _ => {}
        }
        let f = &mut self.floaters[i];
        if let PointerEventKind::Press { button: BTN_RIGHT, .. } = ev.kind
            && hover == Some(float::FHit::Sound)
        {
            self.open_pack_menu(i);
            return;
        }
        let PointerEventKind::Press { button: BTN_LEFT, .. } = ev.kind else { return };
        self.menu = None;
        let (id, size) = (f.id.clone(), f.size);
        match hover {
            Some(float::FHit::Body) => f.drag = Some(Drag::Move { gx: px, gy: py }),
            Some(float::FHit::Resize) => f.drag = Some(Drag::Resize { off: size - px }),
            Some(float::FHit::Sound) => {
                if let Err(e) = self.set_sound(!self.sound_on) {
                    self.toast("Switch sounds off", e, "bongobar-sound");
                }
                return;
            }
            Some(float::FHit::Dock) => {
                if let Some(c) = self.critters.get_mut(&id) {
                    c.docked = true;
                }
            }
            Some(float::FHit::Remove) => self.critters.remove(&id),
            None => return,
        }
        if !matches!(hover, Some(float::FHit::Body | float::FHit::Resize)) {
            self.critters.save();
            self.sync_critters();
        }
    }
}

/// User data for the raw keyboard: Esc closes the notification centre.
struct Kbd;

impl smithay_client_toolkit::dispatch2::Dispatch2<wl_keyboard::WlKeyboard, App> for Kbd {
    fn event(&self, app: &mut App, _: &wl_keyboard::WlKeyboard, ev: wl_keyboard::Event, _: &Connection, _: &QueueHandle<App>) {
        if let wl_keyboard::Event::Key { key: KEY_ESC, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } = ev {
            app.open_centre(false);
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.g.shm
    }
}

delegate_registry!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(App);

impl App {
    /// The animations' clock: seconds since start
    fn secs(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }
}

// ---- the frame ----------------------------------------------------------------------------------

impl App {
    /// Makes each bar's frame for the current settings, or drops them
    fn reconcile_frame(&mut self) {
        let t = &self.theme;
        let want = t.frame.then(|| (t.edge, t.frame_width, t.frame_radius.ceil() as u32));
        for b in &mut self.bars {
            if want == b.frame_made {
                continue;
            }
            // dropped first: the new ones must come after the bar, the sides before the far edge
            b.frames.clear();
            b.frame_made = want;
            let Some((bar_edge, width, _)) = want else { continue };
            for (edge, corners) in frame::edges(bar_edge) {
                let across = frame::across(width, t.frame_radius, corners);
                let panel = Panel::new_on(
                    &self.g,
                    &self.qh,
                    Spec {
                        namespace: "bongobar-frame",
                        layer: Layer::Top,
                        anchor: frame::anchor(edge),
                        size: frame::size(edge, across),
                        exclusive: width as i32,
                        margin: (0, 0, 0, 0),
                        keyboard: KeyboardInteractivity::None,
                    },
                    Some(&b.output),
                );
                b.frames.push(FrameSurf { panel, edge, corners, dirty: true });
            }
        }
    }

    fn draw_frames(&mut self) {
        let (now, last) = (self.secs(), self.model.ws.last(self.theme.ws.shown));
        let focused = self.model.ws.active;
        for b in &mut self.bars {
            let t = if b.light { &self.light_theme } else { &self.theme };
            for f in b.frames.iter_mut().filter(|f| f.dirty && f.panel.configured) {
                f.dirty = false;
                let (w, h) = (f.panel.w as f32, f.panel.h as f32);
                let band = t.frame_width as f32;
                frame::draw(f.panel.canvas(), t.edge, f.edge, f.corners, (w, h), band, t.frame_radius, t.bg, b.glass.at(now, t.ws.animate));
                // clicks go through to whatever is under it, but for a side with workspaces
                let mut input = (0, 0, 0, 0);
                if let Some(side) = rail_side(t, f.edge) {
                    self.model.ws.active = b.ws_active;
                    self.model.ws_slots = (1..=last).filter_map(|id| b.ws_anim.slot(id, now)).collect();
                    if self.model.ws_slots.len() != last as usize {
                        self.model.ws_slots.clear(); // drawn still from the theme
                    }
                    let s = f.panel.scale();
                    let mut ctx = bar::Ctx { pm: f.panel.canvas(), text: &mut self.text, s, theme: t, art: &mut self.art, dry: false };
                    rail::draw(&mut ctx, &self.model, b.rail_hover, side, (w, h));
                    let hits = rail::hits(t, &self.model, side, h);
                    if !hits.items.is_empty() {
                        let x = if side == rail::Side::Left { 0.0 } else { w - band };
                        input = (x as i32, 0, band as i32, h as i32);
                    }
                    b.rail_hits[side as usize] = hits;
                    self.model.ws.active = focused;
                }
                f.panel.set_input(&self.g, input);
                f.panel.present(&self.g.shm);
            }
        }
    }
}
