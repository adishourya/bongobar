//! bongobar: a Wayland bar drawn on the CPU (no GL), so it idles in a few megabytes. Made for
//! Hyprland; on other compositors (labwc, sway, …) workspaces come over ext-workspace-v1.
//! One calloop loop runs everything; each data source marks what changed and the loop redraws.

#![allow(clippy::too_many_arguments)] // drawing calls take a position, a size and a colour

mod art;
mod bar;
mod clock;
mod critters;
mod draw;
mod extws;
mod float;
mod frame;
mod hypr;
mod ipc;
mod keyboard;
mod keys;
mod laptopkb;
mod notifs;
mod panel;
mod popup;
mod roamer;
mod sys;
mod theme;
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
    /// The config file's text as last read, so repeated events for one save are ignored
    config_text: Option<String>,
    clock_timer: Option<RegistrationToken>,
    art: art::Art,
    critters: critters::Critters,
    paw_timer: bool,

    /// One bar on each display
    bars: Vec<BarSurf>,
    /// What every bar shows; each sets its own monitor's workspace in it while drawing
    model: bar::Model,
    ws_dirty: bool,
    hypr_buf: Vec<u8>,
    /// Running under Hyprland: workspaces and the pointer come from its sockets
    hyprland: bool,
    /// The laptop keyboard switch
    laptop_kb: laptopkb::LaptopKb,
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
    /// The roaming cat, while it's out
    cat: Option<CatSurf>,
    /// Hidden with `bongobar ipc cat hide`, until shown again
    cat_hidden: bool,
    /// The cat's surface may need making, dropping or changing
    cat_check: bool,
    /// The frames may need making, dropping or redrawing
    frame_check: bool,
    /// The display the roaming cat lives on, by connector name (else the first)
    cat_on: Option<String>,
    /// Time zero for the cat's clock
    epoch: std::time::Instant,
    /// The cat is asleep in the bar (saved, so a restart leaves it there)
    cat_docked: bool,
    /// Where it comes out when let out of the bar (its canvas's top-left)
    cat_out_at: Option<(f32, f32)>,
    /// Its breathing in the bar
    dock_timer: Option<RegistrationToken>,
    dock_tick: usize,
    /// Redraws the bars while a workspace slot moves
    ws_timer: Option<RegistrationToken>,

    exit: bool,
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
    /// The hover details of a bar on the left or right, beside it
    tooltip: Option<Tooltip>,
    /// The workspace shown on its display
    ws_active: i32,
    /// Its workspace slots on their way between looks
    ws_anim: wsanim::Anim,
    /// The frame along its display's other edges (bar.frame), one surface per edge
    frames: Vec<FrameSurf>,
    /// What the frames were made for: the bar's edge, the band's width, the corners' radius
    frame_made: Option<(theme::Edge, u32, u32)>,
}

/// A notification surface and what is drawn on it
struct Popup {
    panel: Panel,
    cards: Vec<popup::Card>,
    hits: popup::Hits,
    hover: Option<popup::PopHit>,
    dirty: bool,
}

impl Popup {
    fn new(panel: Panel) -> Self {
        Popup { panel, cards: Vec::new(), hits: popup::Hits::default(), hover: None, dirty: true }
    }
}

struct Tooltip {
    panel: Panel,
    text: String,
    dirty: bool,
}

struct CatSurf {
    /// The display its surface is on
    output: wl_output::WlOutput,
    roamer: roamer::Roamer,
    panel: Panel,
    /// Its frames at the surface's size, made on first draw
    sprites: Option<roamer::Sprites>,
    timer: Option<RegistrationToken>,
    /// Its clock at the last tick
    last: f64,
    /// Where its surface is, logical
    at: (i32, i32),
    /// The frame on screen: act, frame, facing left
    shown: Option<(roamer::Act, usize, bool)>,
    /// What the input region was set for
    region: Option<(roamer::Act, bool, u32)>,
    dirty: bool,
    /// Its output's top-left, in the compositor's global logical space
    origin: (f64, f64),
    /// Rubbing: last motion time, distance rubbed since, last pointer position
    rub: (f64, f64, Option<(f64, f64)>),
    /// Away from Hyprland, the pointer as last seen over the cat (time, output-local position):
    /// other compositors don't say where the pointer is
    seen: Option<(f64, (f32, f32))>,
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
    kind: String,
    x: f64,
    y: f64,
    size: f64,
    panel: Panel,
    hover: Option<float::FHit>,
    drag: Option<Drag>,
    dirty: bool,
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
    Tooltip(usize),
    Cat,
    Toasts,
    Centre,
    Floater(usize),
    /// A bar's, one of its edges
    Frame(usize, usize),
}

impl App {
    fn which(&self, s: &wl_surface::WlSurface) -> Option<Surf> {
        for (i, b) in self.bars.iter().enumerate() {
            if b.panel.surface() == s {
                return Some(Surf::Bar(i));
            }
            if b.tooltip.as_ref().is_some_and(|p| p.panel.surface() == s) {
                return Some(Surf::Tooltip(i));
            }
            if let Some(j) = b.frames.iter().position(|f| f.panel.surface() == s) {
                return Some(Surf::Frame(i, j));
            }
        }
        if self.cat.as_ref().is_some_and(|c| c.panel.surface() == s) {
            Some(Surf::Cat)
        } else if self.toasts.as_ref().is_some_and(|p| p.panel.surface() == s) {
            Some(Surf::Toasts)
        } else if self.centre.as_ref().is_some_and(|p| p.panel.surface() == s) {
            Some(Surf::Centre)
        } else {
            self.floaters.iter().position(|f| f.panel.surface() == s).map(Surf::Floater)
        }
    }

    fn popup_mut(&mut self, which: Surf) -> Option<&mut Popup> {
        match which {
            Surf::Toasts => self.toasts.as_mut(),
            Surf::Centre => self.centre.as_mut(),
            Surf::Bar(_) | Surf::Tooltip(_) | Surf::Cat | Surf::Floater(_) | Surf::Frame(..) => None,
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
            let h = popup::toasts_height(&cards).ceil() as u32;
            let p = self.toasts.get_or_insert_with(|| {
                Popup::new(Panel::new(
                    &self.g,
                    &self.qh,
                    Spec {
                        namespace: "bongobar-toasts",
                        layer: Layer::Overlay,
                        anchor: toast_anchor(&self.theme),
                        size: (toast_w as u32, h),
                        exclusive: 0,
                        margin: (0, 0, 0, 0),
                        keyboard: KeyboardInteractivity::None,
                    },
                ))
            });
            if !p.panel.configured && p.cards.is_empty() {
                p.panel.scale120 = scale120;
            }
            p.panel.resize(toast_w as u32, h);
            p.cards = cards;
            p.dirty = true;
        }

        // Centre
        if let Some(p) = self.centre.as_mut() {
            let w = self.theme.centre_w - 2.0 * 14.0;
            p.panel.resize(self.theme.centre_w as u32, 0);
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

    /// Puts a bar on a display that has none
    fn make_bar(&mut self, output: wl_output::WlOutput) {
        if self.bar_on(&output).is_some() {
            return;
        }
        let name = self.output.info(&output).and_then(|i| i.name).unwrap_or_default();
        let panel = Panel::new_on(&self.g, &self.qh, bar_spec(&self.theme), Some(&output));
        let ws_active = self.model.ws.active_on(&name);
        self.bars.push(BarSurf {
            output,
            name,
            panel,
            dirty: true,
            hits: bar::Hits::default(),
            hover: None,
            tooltip: None,
            ws_active,
            ws_anim: wsanim::Anim::new(self.theme.ws.animate),
            frames: Vec::new(),
            frame_made: None,
        });
        self.frame_check = true;
        self.retarget_ws();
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
            let h = (c.size * art::ASPECT as f64).round();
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
                while let Some(&(ox, _, _)) = others.iter().find(|(ox, oy, os)| c.x < ox + os && *ox < c.x + c.size && c.y < oy + os * art::ASPECT as f64 && *oy < c.y + h) {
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
                    if f.kind != c.kind {
                        f.kind = c.kind.clone();
                        f.dirty = true;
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
            self.floaters.push(Floater { id: c.id, output: name, kind: c.kind, x: c.x, y: c.y, size: c.size, panel, hover: None, drag: None, dirty: true });
        }
        if changed {
            self.critters.save();
        }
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
        let centre_w = self.theme.centre_w as u32;
        self.centre = open.then(|| {
            let mut p = Popup::new(Panel::new(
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
            ));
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
            ["critters"] | ["critters", "toggle"] => self.critters.toggle_all(),
            ["critters", "dock"] => self.critters.list.iter_mut().for_each(|c| c.docked = true),
            ["critters", "float"] => self.critters.list.iter_mut().for_each(|c| c.docked = false),
            ["cat"] | ["cat", "toggle"] => self.cat_hidden = !self.cat_hidden,
            ["cat", "show"] => self.cat_hidden = false,
            ["cat", "hide"] => self.cat_hidden = true,
            ["cat", "wake"] => {
                let now = self.secs();
                match self.cat.as_mut() {
                    Some(c) => c.roamer.wake(now),
                    None if self.cat_docked => self.undock_cat(None),
                    None => return "error: the cat isn't out (cat show, or [cat] enabled)".into(),
                }
                self.cat_update(now);
                self.cat_schedule(0.0);
            }
            ["cat", "dock"] => self.dock_cat(),
            ["laptop-keyboard"] | ["laptop-keyboard", "toggle"] => return self.set_laptop_kb(None).map_or_else(|e| format!("error: {e}"), |_| "ok".into()),
            ["laptop-keyboard", "on"] => return self.set_laptop_kb(Some(false)).map_or_else(|e| format!("error: {e}"), |_| "ok".into()),
            ["laptop-keyboard", "off"] => return self.set_laptop_kb(Some(true)).map_or_else(|e| format!("error: {e}"), |_| "ok".into()),
            ["critters", "list"] => {
                let lines: Vec<String> = self
                    .critters
                    .list
                    .iter()
                    .map(|c| format!("{} {} {} {}", c.id, c.kind, if c.docked { "docked" } else { "floating" }, c.output.as_deref().unwrap_or("-")))
                    .collect();
                return lines.join("\n");
            }
            ["critter", "add", kind, on @ ..] if on.len() <= 1 => {
                if !art::KINDS.contains(kind) {
                    return format!("error: kinds are {}", art::KINDS.join(", "));
                }
                let output = match on.first() {
                    Some(name) => match self.display_named(name) {
                        Ok(n) => Some(n),
                        Err(e) => return e,
                    },
                    None => self.focused_display(),
                };
                self.critters.add(kind, -1.0, -1.0, critters::DEFAULT_SIZE, output);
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
        if words.first() == Some(&"cat") {
            self.cat_check = true;
            if self.cat_hidden && !self.theme.cat_enabled {
                return "ok (the cat is off in the config: [cat] enabled = false)".into();
            }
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

    /// Copies what the bar shows of the critters into the model
    fn sync_critters(&mut self) {
        self.floaters_dirty = true;
        let moved = self.critters.paw != self.model.paw || self.critters.stroke != self.model.stroke;
        if moved {
            self.floaters.iter_mut().for_each(|f| f.dirty = true);
        }
        let docked: Vec<String> = self.critters.docked().map(|c| c.kind.clone()).collect();
        let floating_on: Vec<String> = self.critters.floating().map(|c| c.output.clone().unwrap_or_default()).collect();
        if docked != self.model.docked || floating_on != self.model.floating_on || moved || self.critters.wpm != self.model.wpm {
            self.model.docked = docked;
            self.model.floating_on = floating_on;
            self.model.paw = self.critters.paw;
            self.model.stroke = self.critters.stroke;
            self.model.wpm = self.critters.wpm;
            self.bars_dirty();
        }
    }

    fn tick_clock(&mut self) {
        let (t, d) = (clock::format(self.theme.time_format()), clock::format(&self.theme.date_format));
        if t != self.model.time || d != self.model.date {
            self.model.time = t;
            self.model.date = d;
            self.bars_dirty();
        }
    }

    /// Reads the config file again after it changed; a broken one is reported as a notification
    /// and the last good settings stay.
    fn reload_config(&mut self) {
        let text = std::fs::read_to_string(theme::config_path()).unwrap_or_default();
        if self.config_text.as_ref() == Some(&text) {
            return;
        }
        self.config_text = Some(text.clone());
        match theme::Theme::parse(&text) {
            Ok(t) => self.apply_theme(t),
            Err(e) => self.config_error(&e),
        }
    }

    fn config_error(&mut self, e: &str) {
        eprintln!("bongobar: {}: {e}", theme::config_path().display());
        let n = notifs::Notif {
            id: 0,
            app: "bongobar".into(),
            summary: "Config not applied".into(),
            // toml's message: "… at line 2, column 1", the line drawn, then what is wrong
            body: {
                let first = e.lines().next().unwrap_or(e).replace("TOML parse error ", "");
                let last = e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
                if last == e.lines().next().unwrap_or("") { first } else { format!("{last} ({first})") }
            },
            icon: String::new(),
            urgency: 1,
            actions: vec![],
            value: None,
            tag: Some("bongobar-config".into()),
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

    /// Switches to new settings, redoing only what they touch.
    fn apply_theme(&mut self, t: theme::Theme) {
        if t == self.theme {
            return;
        }
        let old = std::mem::replace(&mut self.theme, t);
        let t = &self.theme;
        if t.font != old.font {
            match theme::font_path(&t.font).map(|p| draw::Text::load(&p)) {
                Some(Ok(text)) => self.text = text,
                _ => eprintln!("bongobar: font {:?} not found; keeping the old one", t.font),
            }
        }
        if (t.thickness(), t.edge) != (old.thickness(), old.edge) {
            for b in &mut self.bars {
                b.panel.reshape(bar_anchor(t), bar_size(t), t.thickness() as i32);
                b.hover = None;
                b.tooltip = None;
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
        self.cat_check = true;
        self.frame_check = true;
        let animate = self.theme.ws.animate;
        for b in &mut self.bars {
            b.frames.iter_mut().for_each(|f| f.dirty = true);
            // new looks: the slots take them at once
            b.ws_anim = wsanim::Anim::new(animate);
        }
        self.retarget_ws();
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
            Some(Surf::Cat) => {
                if let Some(c) = self.cat.as_mut()
                    && c.panel.scale120 != scale120 {
                        c.panel.scale120 = scale120;
                        c.dirty = true;
                    }
            }
            Some(Surf::Tooltip(i)) => {
                if let Some(p) = self.bars[i].tooltip.as_mut()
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
            self.bars_dirty();
        }
    }

    /// The slots shown, 1 up to the highest in use or always shown; the same on every bar
    fn ws_last(&self) -> i32 {
        let ws = &self.model.ws;
        let shown = ws.per_monitor.iter().map(|(_, id)| *id);
        ws.occupied.iter().copied().chain([ws.active]).chain(shown).max().unwrap_or(1).max(self.theme.ws.shown)
    }

    fn ws_busy(&self, now: f64) -> bool {
        self.bars.iter().any(|b| b.ws_anim.busy(now))
    }

    /// Sends each bar's slots towards their states' looks (each bar with its own display's
    /// workspace active); while any moves, a timer redraws the bars
    fn retarget_ws(&mut self) {
        let now = self.secs();
        let last = self.ws_last();
        let mut ws = self.model.ws.clone();
        for b in &mut self.bars {
            ws.active = b.ws_active;
            for id in 1..=last {
                let target = self.theme.ws.target(wsanim::state(&ws, id), id);
                b.ws_anim.set(id, target, now);
            }
        }
        if self.ws_timer.is_none() && self.ws_busy(now) {
            self.ws_timer = self
                .handle
                .insert_source(Timer::from_duration(WS_FRAME), |_, _, app| {
                    app.bars_dirty();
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
        if self.cat_check {
            self.cat_check = false;
            self.reconcile_cat();
        }
        self.draw_cat();
        if self.frame_check {
            self.frame_check = false;
            self.reconcile_frame();
        }
        self.draw_frames();
        let pose = art::Pose { paw: self.critters.paw, stroke: self.critters.stroke };
        let mut drew = false;
        for f in self.floaters.iter_mut().filter(|f| f.dirty && f.panel.configured) {
            drew = true;
            f.dirty = false;
            let (s, w, h) = (f.panel.scale(), f.panel.w as f32, f.panel.h as f32);
            let pm = f.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: &self.theme, art: &mut self.art, dry: false };
            float::draw(&mut ctx, &f.kind, pose, w, h, f.hover);
            f.panel.present(&self.g.shm);
        }
        if drew {
            // a resize rasterises every size it passes through; keep only the ones on screen
            let mut keep: Vec<u32> = self.floaters.iter().map(|f| (f.panel.w as f32 * f.panel.scale()).round() as u32).collect();
            keep.extend(self.bars.iter().map(|b| (self.theme.critter_w * b.panel.scale()).round() as u32));
            self.art.forget_sizes_except(&keep);
        }
        if let Some(p) = self.toasts.as_mut().filter(|p| p.dirty && p.panel.configured) {
            p.dirty = false;
            let (s, w, h) = (p.panel.scale(), p.panel.w as f32, p.panel.h as f32);
            let pm = p.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: &self.theme, art: &mut self.art, dry: false };
            p.hits = popup::draw_toasts(&mut ctx, w, h, &p.cards, p.hover);
            p.panel.present(&self.g.shm);
        }
        if let Some(p) = self.centre.as_mut().filter(|p| p.dirty && p.panel.configured) {
            p.dirty = false;
            let (s, w, h) = (p.panel.scale(), p.panel.w as f32, p.panel.h as f32);
            self.centre_scroll = self.centre_scroll.clamp(0.0, popup::centre_max_scroll(&p.cards, h));
            let dnd = self.model.dnd;
            let pm = p.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: &self.theme, art: &mut self.art, dry: false };
            p.hits = popup::draw_centre(&mut ctx, w, h, &p.cards, dnd, self.centre_scroll, p.hover);
            p.panel.present(&self.g.shm);
        }
        let (now, last) = (self.secs(), self.ws_last());
        let focused = self.model.ws.active;
        for i in 0..self.bars.len() {
            let b = &mut self.bars[i];
            if !(b.dirty && b.panel.configured) {
                continue;
            }
            b.dirty = false;
            // its own display's workspace, for this bar only
            self.model.ws.active = b.ws_active;
            self.model.here.clone_from(&b.name);
            self.model.ws_slots = (1..=last).filter_map(|id| b.ws_anim.slot(id, now)).collect();
            if self.model.ws_slots.len() != last as usize {
                self.model.ws_slots.clear(); // drawn still from the theme
            }
            let s = b.panel.scale();
            let len = if self.theme.vertical() { b.panel.h } else { b.panel.w } as f32;
            let pm = b.panel.canvas();
            let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: &self.theme, art: &mut self.art, dry: false };
            b.hits = bar::draw(&mut ctx, len, &self.model, b.hover);
            b.panel.present(&self.g.shm);
            self.model.ws.active = focused;
            self.place_tooltip(i);
        }
        for b in &mut self.bars {
            if let Some(p) = b.tooltip.as_mut().filter(|p| p.dirty && p.panel.configured) {
                p.dirty = false;
                let (s, w, h) = (p.panel.scale(), p.panel.w as f32, p.panel.h as f32);
                let pm = p.panel.canvas();
                let mut ctx = bar::Ctx { pm, text: &mut self.text, s, theme: &self.theme, art: &mut self.art, dry: false };
                bar::draw_tooltip(&mut ctx, w, h, &p.text);
                p.panel.present(&self.g.shm);
            }
        }
    }

    /// Shows the hover details of a vertical bar in a tooltip beside the item, or takes it away
    fn place_tooltip(&mut self, i: usize) {
        let t = &self.theme;
        let b = &self.bars[i];
        let want = t.vertical().then(|| {
            let hover = b.hover?;
            let text = bar::detail(t, &self.model, Some(hover))?;
            let (y0, y1) = b.hits.span(hover)?;
            Some((text, (y0 + y1) / 2.0))
        });
        let Some(Some((text, mid))) = want else {
            self.bars[i].tooltip = None;
            return;
        };
        let s = b.panel.scale();
        let tw = (self.text.width(&text, t.text_size * s) / s).ceil() as u32;
        let (w, h) = (tw + 20, 28);
        let top = (mid - h as f32 / 2.0).max(0.0).round() as i32;
        let side = if t.edge == theme::Edge::Left { Anchor::LEFT } else { Anchor::RIGHT };
        match self.bars[i].tooltip.as_mut() {
            Some(p) => {
                p.panel.layer.set_margin(top, 6, 0, 6);
                p.panel.resize(w, h);
                p.panel.surface().commit();
                if p.text != text {
                    p.text = text;
                    p.dirty = true;
                }
            }
            None => {
                let panel = Panel::new_on(
                    &self.g,
                    &self.qh,
                    panel::Spec {
                        namespace: "bongobar-tooltip",
                        layer: Layer::Overlay,
                        anchor: Anchor::TOP | side,
                        size: (w, h),
                        exclusive: 0,
                        margin: (top, 6, 0, 6),
                        keyboard: KeyboardInteractivity::None,
                    },
                    Some(&self.bars[i].output),
                );
                self.bars[i].tooltip = Some(Tooltip { panel, text, dirty: true });
            }
        }
    }
}

fn bar_anchor(t: &theme::Theme) -> Anchor {
    use theme::Edge;
    match t.edge {
        Edge::Top => Anchor::LEFT | Anchor::RIGHT | Anchor::TOP,
        Edge::Bottom => Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM,
        Edge::Left => Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT,
        Edge::Right => Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT,
    }
}

fn bar_spec(t: &theme::Theme) -> Spec {
    Spec {
        namespace: "bongobar",
        layer: Layer::Top,
        anchor: bar_anchor(t),
        size: bar_size(t),
        exclusive: t.thickness() as i32,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::None,
    }
}

/// The bar's requested size: its thickness across, the compositor's choice along
fn bar_size(t: &theme::Theme) -> (u32, u32) {
    if t.vertical() { (t.width, 0) } else { (0, t.height) }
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
/// without connecting to Wayland. For checking the look without touching the desktop.
fn snapshot(path: &str, hover: Option<&str>) {
    let theme = theme::Theme::load().unwrap_or_else(|e| {
        eprintln!("bongobar: {e}");
        theme::Theme::default()
    });
    let font = theme::font_path(&theme.font).expect("font");
    let mut text = draw::Text::load(&font).expect("font");
    let net = sys::net();
    let model = bar::Model {
        time: clock::format(theme.time_format()),
        date: clock::format(&theme.date_format),
        // the live ones under Hyprland, else a sample: on 2, windows on 1, 2 and 4
        ws: hypr::workspaces().unwrap_or(hypr::Workspaces { occupied: vec![1, 2, 4], active: 2, per_monitor: Vec::new() }),
        battery: sys::battery(),
        ssid: if matches!(net, sys::Net::Wifi(_)) { sys::ssid() } else { None },
        net,
        notif_count: 2,
        dnd: false,
        docked: vec!["bongo".into()],
        floating_on: Vec::new(),
        here: String::new(),
        paw: art::Paw::Left,
        stroke: 3,
        wpm: 64,
        cat: Some(1),
        ws_slots: Vec::new(),
        laptop_kb: Some(false),
    };
    let mut art = art::Art::new(icon_font(&theme));
    let s = 1.25_f32;
    let (w, h, len) = if theme.vertical() { (theme.width as f32, 1000.0, 1000.0) } else { (2048.0, theme.height as f32, 2048.0) };
    let mut pm = tiny_skia::Pixmap::new((w * s) as u32, (h * s).ceil() as u32).expect("pixmap");
    let hover = match hover {
        Some("clock") => Some(bar::Hit::Clock),
        Some("wifi") => Some(bar::Hit::Wifi),
        Some("battery") => Some(bar::Hit::Battery),
        Some("notifs") => Some(bar::Hit::Notifs),
        Some("cat") => Some(bar::Hit::Cat),
        Some("pet") => Some(bar::Hit::Pet),
        Some("laptopkb") => Some(bar::Hit::LaptopKb),
        Some(ws) => ws.parse().ok().map(bar::Hit::Workspace),
        None => None,
    };
    let mut ctx = bar::Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
    bar::draw(&mut ctx, len, &model, hover);
    pm.save_png(path).expect("png");
    if theme.vertical()
        && let Some(d) = bar::detail(&theme, &model, hover)
    {
        let tw = (text.width(&d, theme.text_size * s) / s).ceil() + 20.0;
        let mut pm = tiny_skia::Pixmap::new((tw * s) as u32, (28.0 * s) as u32).expect("pixmap");
        let mut ctx = bar::Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
        bar::draw_tooltip(&mut ctx, tw, 28.0, &d);
        pm.save_png(path.replace(".png", "-tooltip.png")).expect("png");
    }

    // One switch, workspace 2 to 4, at five moments of its animation: one bar per row (one per
    // column on a side bar), from the bar's start to past the workspaces
    {
        let (a, b) = (model.ws.clone(), hypr::Workspaces { occupied: model.ws.occupied.clone(), active: 4, per_monitor: Vec::new() });
        let last = a.occupied.iter().copied().chain([a.active, 4]).max().unwrap_or(1).max(theme.ws.shown);
        let mut anim = wsanim::Anim::new(1.0);
        for (ws, at) in [(&a, 0.0), (&b, 10.0)] {
            for id in 1..=last {
                anim.set(id, theme.ws.target(wsanim::state(ws, id), id), at);
            }
        }
        let cut = 520.0_f32.min(len);
        let (cw, ch) = if theme.vertical() { (w, cut) } else { (cut, h) };
        let steps = [0.0, 0.25, 0.5, 0.75, 1.0];
        let (sw, sh) = if theme.vertical() { (cw * 5.0, ch) } else { (cw, ch * 5.0) };
        let mut strip = tiny_skia::Pixmap::new((sw * s).ceil() as u32, (sh * s).ceil() as u32).expect("pixmap");
        for (i, k) in steps.into_iter().enumerate() {
            let m = bar::Model { ws: b.clone(), ws_slots: (1..=last).filter_map(|id| anim.slot(id, 10.0 + k)).collect(), ..bar::Model::default() };
            let mut one = tiny_skia::Pixmap::new((w * s) as u32, (h * s).ceil() as u32).expect("pixmap");
            let mut ctx = bar::Ctx { pm: &mut one, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
            bar::draw(&mut ctx, len, &m, None);
            let (dx, dy) = if theme.vertical() { (i as f32 * cw * s, 0.0) } else { (0.0, i as f32 * ch * s) };
            strip.draw_pixmap(dx as i32, dy as i32, one.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
        strip.save_png(path.replace(".png", "-ws-anim.png")).expect("png");
    }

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
    let mut pm = tiny_skia::Pixmap::new((theme.toast_w * s) as u32, (th * s).ceil() as u32).expect("pixmap");
    let mut ctx = bar::Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
    popup::draw_toasts(&mut ctx, theme.toast_w, th, &cards, Some(popup::PopHit::Close(2)));
    pm.save_png(path.replace(".png", "-toasts.png")).expect("png");

    let (cw, ch) = (theme.centre_w, 600.0);
    let cards: Vec<_> = list.iter().map(|n| popup::card(&mut text, s, n, cw - 28.0, 6)).collect();
    let mut pm = tiny_skia::Pixmap::new((cw * s) as u32, (ch * s) as u32).expect("pixmap");
    let mut ctx = bar::Ctx { pm: &mut pm, text: &mut text, s, theme: &theme, art: &mut art, dry: false };
    popup::draw_centre(&mut ctx, cw, ch, &cards, true, 0.0, Some(popup::PopHit::Clear));
    pm.save_png(path.replace(".png", "-centre.png")).expect("png");

    // Every critter in its three poses, floating size and bar size, on the bar's colour
    let big = (160.0 * s).round() as u32;
    let small = (theme.critter_w * s).round() as u32;
    let row_h = (big as f32 * art::ASPECT).ceil() as u32 + 8;
    let paws = [art::Paw::Rest, art::Paw::Left, art::Paw::Right];
    let mut pm = tiny_skia::Pixmap::new(3 * (big + 8) + 3 * (small + 8) + 8, art::KINDS.len() as u32 * row_h + 8).expect("pixmap");
    draw::clear(&mut pm, theme.bg);
    for (i, kind) in art::KINDS.iter().enumerate() {
        let y = 8 + i as u32 * row_h;
        for (j, paw) in paws.into_iter().enumerate() {
            let pose = art::Pose { paw, stroke: 7 + j as u32 };
            art::draw_critter(&mut pm, &mut art, &theme, kind, pose, (8 + j as u32 * (big + 8)) as i32, y as i32, big);
            let sx = 3 * (big + 8) + 8 + j as u32 * (small + 8);
            art::draw_critter(&mut pm, &mut art, &theme, kind, pose, sx as i32, y as i32, small);
        }
    }
    pm.save_png(path.replace(".png", "-critters.png")).expect("png");

    // The roaming cat: its four acts, frame by frame, each also facing left
    let mut sprites = roamer::Sprites::new((130.0 * s).round() as u32);
    let (cw, ch) = (sprites.width(), (sprites.width() as f32 * roamer::CANVAS.1 / roamer::CANVAS.0).round() as u32);
    let acts = [roamer::Act::Sleep, roamer::Act::Run, roamer::Act::Pet, roamer::Act::Play];
    let mut pm = tiny_skia::Pixmap::new(6 * cw, 4 * ch).expect("pixmap");
    draw::clear(&mut pm, draw::Rgba::hex(0x3b4252));
    for (r, act) in acts.into_iter().enumerate() {
        for i in 0..6 {
            let mut cell = tiny_skia::Pixmap::new(cw, ch).expect("pixmap");
            sprites.draw(&mut cell, act, i.min(4), i == 5, 0, 0);
            pm.draw_pixmap((i as u32 * cw) as i32, (r as u32 * ch) as i32, cell.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
        }
    }
    pm.save_png(path.replace(".png", "-cat.png")).expect("png");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--snapshot") => {
            snapshot(args.get(2).map_or("bar.png", String::as_str), args.get(3).map(String::as_str));
            return;
        }
        Some("ipc") => std::process::exit(ipc::client(&args[2..])),
        Some("--default-config") => {
            print!("{}", theme::EXAMPLE);
            return;
        }
        Some("-h" | "--help") => {
            println!("bongobar            run the bar\nbongobar ipc <cmd>  {}\nbongobar --default-config   print the documented default config\n\nSettings: {}", ipc::HELP, theme::config_path().display());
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

    let (theme, config_err) = match theme::Theme::load() {
        Ok(t) => (t, None),
        Err(e) => (theme::Theme::default(), Some(e)),
    };
    let font = theme::font_path(&theme.font).expect("no font found");
    let text = draw::Text::load(&font).expect("font");

    let mut event_loop: EventLoop<App> = EventLoop::try_new().expect("event loop");
    let handle = event_loop.handle();

    let cat_state = cat_saved();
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
        theme,
        critters: critters::Critters::load(),
        paw_timer: false,
        // one per display, made as each is announced
        bars: Vec::new(),
        model: bar::Model::default(),
        ws_dirty: true,
        hypr_buf: Vec::new(),
        hyprland,
        laptop_kb: laptopkb::LaptopKb::default(),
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
        cat: None,
        cat_hidden: false,
        cat_check: true,
        frame_check: true,
        cat_on: cat_state.display,
        epoch: std::time::Instant::now(),
        cat_docked: cat_state.docked,
        cat_out_at: None,
        dock_timer: None,
        dock_tick: 0,
        ws_timer: None,
        exit: false,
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
                    }
                    Ok(PostAction::Continue)
                })
                .expect("hyprland events");
        }
        Err(e) if app.hyprland => eprintln!("bongobar: no Hyprland event socket ({e}); workspaces will not update"),
        Err(_) if app.ext_ws.is_none() => eprintln!("bongobar: the compositor offers no ext-workspace-v1; workspaces will not show"),
        Err(_) => {}
    }

    let (key_tx, key_rx) = channel::channel::<keys::Msg>();
    if !keys::start(key_tx) {
        eprintln!("bongobar: no keyboard readable under /dev/input (is the user in the input group?); the critters will sit still");
    }
    let timer_handle = handle.clone();
    handle
        .insert_source(key_rx, move |ev, _, app| {
            match ev {
                ChanEvent::Msg(keys::Msg::Press) => {
                    app.critters.press();
                    if !app.paw_timer {
                        app.paw_timer = true;
                        let _ = timer_handle.insert_source(Timer::from_duration(critters::PAW_DOWN), |_, _, app| {
                            let now = std::time::Instant::now();
                            if app.critters.settle(now) || app.critters.paw == art::Paw::Rest {
                                app.paw_timer = false;
                                app.sync_critters();
                                TimeoutAction::Drop
                            } else {
                                TimeoutAction::ToInstant(app.critters.paw_until)
                            }
                        });
                    }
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
        self.cat_check = true;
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
        // the cat waits for its output's size, and keeps to it when it changes
        self.cat_check = true;
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        // its bar, tooltip and frame go with it; its critters move to another display meanwhile
        self.bars.retain(|b| b.output != o);
        self.floaters_dirty = true;
        self.cat_check = true;
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(i) = self.bars.iter().position(|b| &b.panel.layer == layer) {
            // its display went
            self.bars.remove(i);
        } else if let Some(b) = self.bars.iter_mut().find(|b| b.tooltip.as_ref().is_some_and(|p| &p.panel.layer == layer)) {
            b.tooltip = None;
        } else if let Some(b) = self.bars.iter_mut().find(|b| b.frames.iter().any(|f| &f.panel.layer == layer)) {
            // made again while its bar is there
            b.frames.clear();
            b.frame_made = None;
            self.frame_check = true;
        } else if self.cat.as_ref().is_some_and(|c| &c.panel.layer == layer) {
            if let Some(t) = self.cat.take().and_then(|c| c.timer) {
                self.handle.remove(t);
            }
        } else if self.centre.as_ref().is_some_and(|p| &p.panel.layer == layer) {
            self.centre = None;
        } else if self.toasts.as_ref().is_some_and(|p| &p.panel.layer == layer) {
            self.toasts = None;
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
            if let Some(p) = b.tooltip.as_mut().filter(|p| &p.panel.layer == layer) {
                (p.panel.w, p.panel.h) = (cfg.new_size.0.max(1), cfg.new_size.1.max(1));
                p.panel.configured = true;
                p.dirty = true;
                return;
            }
            if let Some(f) = b.frames.iter_mut().find(|f| &f.panel.layer == layer) {
                (f.panel.w, f.panel.h) = (cfg.new_size.0.max(1), cfg.new_size.1.max(1));
                f.panel.configured = true;
                f.dirty = true;
                return;
            }
        }
        if let Some(c) = self.cat.as_mut().filter(|c| &c.panel.layer == layer) {
            if cfg.new_size.0 > 0 {
                c.panel.w = cfg.new_size.0;
            }
            if cfg.new_size.1 > 0 {
                c.panel.h = cfg.new_size.1;
            }
            c.panel.configured = true;
            c.dirty = true;
            return;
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
                Some(Surf::Cat) => self.cat_pointer_event(ev),
                Some(Surf::Tooltip(_) | Surf::Frame(..)) | None => {}
            }
        }
    }
}

impl App {
    fn bar_pointer(&mut self, i: usize, ev: &PointerEvent) {
        let hover = match ev.kind {
            PointerEventKind::Leave { .. } => None,
            _ => self.bars[i].hits.at(if self.theme.vertical() { ev.position.1 } else { ev.position.0 } as f32),
        };
        if hover != self.bars[i].hover {
            self.bars[i].hover = hover;
            self.bars[i].dirty = true;
            if hover == Some(bar::Hit::Wifi) && self.model.ssid.is_none() && matches!(self.model.net, sys::Net::Wifi(_)) {
                self.model.ssid = sys::ssid();
            }
        }
        match ev.kind {
            PointerEventKind::Press { button: BTN_LEFT, .. } => match hover {
                Some(bar::Hit::Workspace(id)) => self.focus_workspace(id),
                Some(bar::Hit::Cat) => self.critters_click(i),
                Some(bar::Hit::Notifs) => self.open_centre(self.centre.is_none()),
                Some(bar::Hit::Pet) => self.undock_cat(Some(i)),
                Some(bar::Hit::LaptopKb) => {
                    if let Err(e) = self.set_laptop_kb(None) {
                        eprintln!("bongobar: laptop keyboard: {e}");
                    }
                }
                _ => {}
            },
            PointerEventKind::Press { button: BTN_RIGHT | BTN_MIDDLE, .. } if hover == Some(bar::Hit::Notifs) => self.toggle_dnd(),
            PointerEventKind::Axis { vertical, .. } => {
                let on_ws = matches!(hover, Some(bar::Hit::Workspace(_) | bar::Hit::Workspaces));
                let d = if vertical.discrete != 0 { vertical.discrete as f64 } else { vertical.absolute };
                if on_ws && d != 0.0 {
                    self.step_workspace(if d > 0.0 { 1 } else { -1 });
                }
            }
            _ => {}
        }
    }

    /// The critters in bar `i` clicked: whatever is docked floats out on its display; else the
    /// ones floating there dock; else the ones on other displays come over; with none at all, a
    /// bongo cat comes out there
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
            self.critters.add("bongo", -1.0, -1.0, critters::DEFAULT_SIZE, Some(here));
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
                        f.panel.resize(size as u32, (size * art::ASPECT as f64).round() as u32);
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
        let PointerEventKind::Press { button: BTN_LEFT, .. } = ev.kind else { return };
        let (id, x, y, size) = (f.id.clone(), f.x, f.y, f.size);
        match hover {
            Some(float::FHit::Body) => f.drag = Some(Drag::Move { gx: px, gy: py }),
            Some(float::FHit::Resize) => f.drag = Some(Drag::Resize { off: size - px }),
            Some(float::FHit::Add) => {
                let kind = self.critters.next_kind();
                let nx = (x - size * 0.8).max(0.0);
                let on = self.critters.list.iter().find(|c| c.id == id).and_then(|c| c.output.clone());
                self.critters.add(kind, nx, y, size, on);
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

// ---- the roaming cat --------------------------------------------------------------------------

/// An output, its global logical top-left, and its logical size
type CatOutput = (wl_output::WlOutput, (f64, f64), (f64, f64));

impl App {
    /// The cat's clock: seconds since start
    fn secs(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// The output the cat lives on (the one it was let out on, else the first): its global
    /// logical top-left and its size
    fn cat_output(&self) -> Option<CatOutput> {
        let named = |o: &wl_output::WlOutput| self.cat_on.is_some() && self.output.info(o).and_then(|i| i.name) == self.cat_on;
        let o = self.output.outputs().find(named).or_else(|| self.output.outputs().next())?;
        let info = self.output.info(&o)?;
        let (x, y) = info.logical_position?;
        let (w, h) = info.logical_size?;
        Some((o, (x as f64, y as f64), (w as f64, h as f64)))
    }

    /// The part of the output the cat keeps to: all of it but the bar's strip
    fn cat_area(&self, (w, h): (f64, f64)) -> (f32, f32, f32, f32) {
        let (w, h, b) = (w as f32, h as f32, self.theme.thickness() as f32);
        match self.theme.edge {
            theme::Edge::Top => (0.0, b, w, h),
            theme::Edge::Bottom => (0.0, 0.0, w, h - b),
            theme::Edge::Left => (b, 0.0, w, h),
            theme::Edge::Right => (0.0, 0.0, w - b, h),
        }
    }

    /// Lets the cat out, takes it away, or brings it in line with the settings
    fn reconcile_cat(&mut self) {
        let docked = self.theme.cat_enabled && self.cat_docked;
        if docked != self.model.cat.is_some() {
            self.model.cat = docked.then_some(0);
            self.bars_dirty();
        }
        match (docked, self.dock_timer.is_some()) {
            (true, false) => {
                // it breathes: the sleeping frames, slowly
                self.dock_timer = self
                    .handle
                    .insert_source(Timer::from_duration(DOCK_BREATH), |_, _, app| {
                        const SEQ: [usize; 8] = [0, 1, 2, 3, 4, 3, 2, 1];
                        app.dock_tick += 1;
                        app.model.cat = Some(SEQ[app.dock_tick % SEQ.len()]);
                        app.bars_dirty();
                        TimeoutAction::ToDuration(DOCK_BREATH)
                    })
                    .ok();
            }
            (false, true) => {
                if let Some(t) = self.dock_timer.take() {
                    self.handle.remove(t);
                }
            }
            _ => {}
        }
        if !self.theme.cat_enabled || self.cat_hidden || self.cat_docked {
            if let Some(t) = self.cat.take().and_then(|c| c.timer) {
                self.handle.remove(t);
            }
            return;
        }
        let Some((out, origin, size)) = self.cat_output() else { return };
        let area = self.cat_area(size);
        let cfg = self.theme.cat;
        // let out on another display than its surface's: made again there
        if self.cat.as_ref().is_some_and(|c| c.output != out)
            && let Some(t) = self.cat.take().and_then(|c| c.timer)
        {
            self.handle.remove(t);
        }
        if let Some(c) = self.cat.as_mut() {
            c.roamer.area = area;
            c.origin = origin;
            if c.roamer.cfg != cfg {
                if c.roamer.cfg.size != cfg.size {
                    c.panel.resize(cfg.size.round() as u32, cfg.height().round() as u32);
                    (c.sprites, c.shown, c.region) = (None, None, None);
                }
                c.roamer.cfg = cfg;
            }
            return;
        }
        let now = self.secs();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7);
        let mut roamer = roamer::Roamer::new(cfg, area, now, seed);
        if let Some(p) = self.cat_out_at.take() {
            // let out of the bar: it comes out where it slept, wide awake
            roamer.place(p);
            roamer.wake(now);
        }
        let at = (roamer.pos.0.round() as i32, roamer.pos.1.round() as i32);
        let mut panel = Panel::new_on(
            &self.g,
            &self.qh,
            Spec {
                namespace: "bongobar-cat",
                // over windows, under fullscreen ones
                layer: Layer::Top,
                anchor: Anchor::TOP | Anchor::LEFT,
                size: (cfg.size.round() as u32, cfg.height().round() as u32),
                exclusive: -1,
                margin: (at.1, 0, 0, at.0),
                keyboard: KeyboardInteractivity::None,
            },
            Some(&out),
        );
        panel.scale120 = self.bar_on(&out).map_or_else(|| self.scale120(), |i| self.bars[i].panel.scale120);
        self.cat = Some(CatSurf { output: out, roamer, panel, sprites: None, timer: None, last: now, at, shown: None, region: None, dirty: true, origin, rub: (0.0, 0.0, None), seen: None });
        self.cat_update(now);
        self.cat_schedule(0.0);
    }

    /// (Re)arms the cat's timer to tick in `secs`; each tick says when the next is due
    fn cat_schedule(&mut self, secs: f64) {
        let Some(c) = self.cat.as_mut() else { return };
        if let Some(t) = c.timer.take() {
            self.handle.remove(t);
        }
        let token = self
            .handle
            .insert_source(Timer::from_duration(std::time::Duration::from_secs_f64(secs)), |_, _, app| match app.cat_tick() {
                Some(d) => TimeoutAction::ToDuration(std::time::Duration::from_secs_f64(d)),
                None => TimeoutAction::Drop,
            })
            .ok();
        if let Some(c) = self.cat.as_mut() {
            c.timer = token;
        }
    }

    /// Where the pointer is, from the cat's output's corner; None when it's on another output
    fn cat_pointer(&self) -> Option<(f32, f32)> {
        let c = self.cat.as_ref()?;
        if !self.hyprland {
            // only what it saw itself, for a little while: it plays while the pointer stays near
            let (t, p) = c.seen?;
            return (self.secs() - t < SEEN_FOR).then_some(p);
        }
        let reply = hypr::request("cursorpos").ok()?;
        let (x, y) = reply.trim().split_once(',')?;
        let (x, y) = (x.trim().parse::<f64>().ok()? - c.origin.0, y.trim().parse::<f64>().ok()? - c.origin.1);
        let (_, _, w, h) = c.roamer.area;
        (x >= 0.0 && y >= 0.0 && x < w as f64 + 400.0 && y < h as f64 + 400.0).then_some((x as f32, y as f32))
    }

    fn cat_tick(&mut self) -> Option<f64> {
        let now = self.secs();
        // Hyprland is asked only while the cat cares where the pointer is
        let pointer = if self.cat.as_ref()?.roamer.needs_pointer(now) { self.cat_pointer() } else { None };
        let c = self.cat.as_mut()?;
        let dt = (now - c.last).clamp(0.0, 0.25);
        c.last = now;
        let next = c.roamer.tick(now, dt, pointer);
        if c.roamer.home {
            // it's at the bar: in it goes. This timer ends here; the surface goes on the next pass.
            c.timer = None;
            self.cat_docked = true;
            self.save_cat(true);
            self.cat_check = true;
            return None;
        }
        self.cat_update(now);
        Some(next)
    }

    /// Moves the surface to the cat and notes a new frame to draw
    fn cat_update(&mut self, now: f64) {
        let Some(c) = self.cat.as_mut() else { return };
        let at = (c.roamer.pos.0.round() as i32, c.roamer.pos.1.round() as i32);
        if at != c.at {
            c.at = at;
            c.panel.move_to(at.0, at.1);
        }
        let shown = (c.roamer.act, c.roamer.frame(now), c.roamer.left);
        if c.shown != Some(shown) {
            c.shown = Some(shown);
            c.dirty = true;
        }
    }

    fn draw_cat(&mut self) {
        let Some(c) = self.cat.as_mut().filter(|c| c.dirty && c.panel.configured) else { return };
        c.dirty = false;
        let pw = c.panel.physical().0;
        if c.sprites.as_ref().is_none_or(|s| s.width() != pw) {
            c.sprites = Some(roamer::Sprites::new(pw));
        }
        let Some(sprites) = c.sprites.as_mut() else { return };
        let (act, frame, left) = c.shown.unwrap_or((roamer::Act::Sleep, 0, false));
        // the pointer goes to the cat only where the cat is; around it, to the windows under it
        if c.region != Some((act, left, pw)) {
            c.region = Some((act, left, pw));
            let (x0, y0, x1, y1) = sprites.body(act, left);
            let (w, h) = (c.panel.w as f32, c.panel.h as f32);
            let r = ((x0 * w) as i32, (y0 * h) as i32, ((x1 - x0) * w).ceil() as i32, ((y1 - y0) * h).ceil() as i32);
            c.panel.set_input(&self.g, r);
        }
        let pm = c.panel.canvas();
        draw::clear(pm, draw::Rgba(0, 0, 0, 0));
        sprites.draw(pm, act, frame, left, 0, 0);
        c.panel.present(&self.g.shm);
    }

    /// Rubbing the pointer over the cat pets it; a click wakes it to play
    fn cat_pointer_event(&mut self, ev: &PointerEvent) {
        let now = self.secs();
        let Some(c) = self.cat.as_mut() else { return };
        let mut kick = false;
        if !matches!(ev.kind, PointerEventKind::Leave { .. }) {
            c.seen = Some((now, (c.at.0 as f32 + ev.position.0 as f32, c.at.1 as f32 + ev.position.1 as f32)));
        }
        match ev.kind {
            // while it runs it moves under the pointer by itself: that isn't rubbing
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } if c.roamer.act != roamer::Act::Run => {
                let p = ev.position;
                let (t, dist, last) = c.rub;
                let dist = if now - t > 0.5 { 0.0 } else { dist } + last.map_or(0.0, |q| (p.0 - q.0).hypot(p.1 - q.1));
                if dist > 90.0 {
                    c.roamer.rubbed(now);
                    c.rub = (now, 0.0, Some(p));
                    kick = true;
                } else {
                    c.rub = (now, dist, Some(p));
                }
            }
            PointerEventKind::Leave { .. } => c.rub = (0.0, 0.0, None),
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                c.roamer.poked(now);
                kick = true;
            }
            PointerEventKind::Press { button: BTN_RIGHT, .. } => {
                self.dock_cat();
                return;
            }
            _ => {}
        }
        if kick {
            self.cat_update(now);
            self.cat_schedule(0.0);
        }
    }
}

/// How long the pointer, last seen over the cat, counts as still there (away from Hyprland)
const SEEN_FOR: f64 = 1.5;

const DOCK_BREATH: std::time::Duration = std::time::Duration::from_millis(700);

fn cat_state_path() -> std::path::PathBuf {
    critters::state_dir().join("bongobar/cat.json")
}

/// The cat as bongobar last left it: asleep in the bar or out, and the display it was let out on
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct CatState {
    docked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display: Option<String>,
}

fn cat_saved() -> CatState {
    std::fs::read_to_string(cat_state_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

impl App {
    fn save_cat(&self, docked: bool) {
        let p = cat_state_path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string(&CatState { docked, display: self.cat_on.clone() }) {
            let _ = std::fs::write(p, s + "\n");
        }
    }
}

impl App {
    /// Where the cat's canvas goes to be at the bar, `along` it (logical), on its output
    fn cat_at_bar(&self, along: f32) -> Option<(f32, f32)> {
        let (_, _, (ow, oh)) = self.cat_output()?;
        let cfg = self.theme.cat;
        let (w, h) = (cfg.size, cfg.height());
        Some(match self.theme.edge {
            theme::Edge::Top => (along - w / 2.0, 0.0),
            theme::Edge::Bottom => (along - w / 2.0, oh as f32 - h),
            theme::Edge::Left => (0.0, along - h / 2.0),
            theme::Edge::Right => (ow as f32 - w, along - h / 2.0),
        })
    }

    /// Sends the cat home: it runs to the bar, beside the critters, and goes to sleep in it
    fn dock_cat(&mut self) {
        if self.cat_docked {
            return;
        }
        // the bar on its own display
        let b = self.cat_output().and_then(|(o, _, _)| self.bar_on(&o)).map(|i| &self.bars[i]);
        let len = b.map_or(0, |b| if self.theme.vertical() { b.panel.h } else { b.panel.w }) as f32;
        let along = b.and_then(|b| b.hits.span(bar::Hit::Cat)).map(|(_, b)| b + 30.0).unwrap_or(len - self.theme.padding - 60.0);
        let spot = self.cat_at_bar(along);
        let now = self.secs();
        match (self.cat.as_mut(), spot) {
            (Some(c), Some(spot)) => {
                c.roamer.go_home(now, spot);
                self.cat_update(now);
                self.cat_schedule(0.0);
            }
            // not out (hidden, say): straight in
            _ => {
                self.cat_docked = true;
                self.save_cat(true);
                self.cat_check = true;
            }
        }
    }

    /// Lets the cat out of a bar (None: the focused display's): it jumps out where it slept, on
    /// that bar's display, and comes for the pointer
    fn undock_cat(&mut self, bar: Option<usize>) {
        if !self.cat_docked {
            return;
        }
        let bar = bar.or_else(|| {
            let f = self.focused_display();
            self.bars.iter().position(|b| Some(&b.name) == f.as_ref())
        });
        let Some(b) = bar.and_then(|i| self.bars.get(i)) else { return };
        self.cat_on = Some(b.name.clone());
        let along = b.hits.span(bar::Hit::Pet).map(|(a, b)| (a + b) / 2.0);
        self.cat_out_at = along.and_then(|a| self.cat_at_bar(a));
        self.cat_docked = false;
        self.cat_hidden = false;
        self.save_cat(false);
        self.cat_check = true;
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
                // clicks go through to whatever is under it
                panel.set_input(&self.g, (0, 0, 0, 0));
                b.frames.push(FrameSurf { panel, edge, corners, dirty: true });
            }
        }
    }

    fn draw_frames(&mut self) {
        let t = &self.theme;
        for b in &mut self.bars {
            for f in b.frames.iter_mut().filter(|f| f.dirty && f.panel.configured) {
                f.dirty = false;
                let (w, h) = (f.panel.w as f32, f.panel.h as f32);
                frame::draw(f.panel.canvas(), f.edge, f.corners, (w, h), t.frame_width as f32, t.frame_radius, t.bg);
                f.panel.present(&self.g.shm);
            }
        }
    }
}
