//! One layer-shell surface drawn on the CPU: its logical size, its fractional scale, the viewport
//! that maps the physical-size buffer back onto the logical size, and the shm pool behind it.

use smithay_client_toolkit::{
    compositor::CompositorState,
    reexports::client::{protocol::wl_output::WlOutput, protocol::wl_shm, protocol::wl_surface::WlSurface, Connection, Proxy, QueueHandle},
    reexports::protocols::wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
            wp_fractional_scale_v1::{self, WpFractionalScaleV1},
        },
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm},
};
use tiny_skia::Pixmap;

use crate::App;

/// User data for objects that send no events we care about.
pub struct NoEvents;

impl<I: Proxy> smithay_client_toolkit::dispatch2::Dispatch2<I, App> for NoEvents {
    fn event(&self, _: &mut App, _: &I, _: I::Event, _: &Connection, _: &QueueHandle<App>) {}
}

/// User data for a surface's fractional scale object: which surface it belongs to.
pub struct FracData(pub WlSurface);

impl smithay_client_toolkit::dispatch2::Dispatch2<WpFractionalScaleV1, App> for FracData {
    fn event(&self, app: &mut App, _: &WpFractionalScaleV1, ev: wp_fractional_scale_v1::Event, _: &Connection, qh: &QueueHandle<App>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = ev {
            app.scale_changed(&self.0, scale, qh);
        }
    }
}

/// User data for a frame callback asked for while a tabby moves: when it is done, the tabbies
/// take their next step
pub struct FrameCb;

impl smithay_client_toolkit::dispatch2::Dispatch2<smithay_client_toolkit::reexports::client::protocol::wl_callback::WlCallback, App> for FrameCb {
    fn event(
        &self,
        app: &mut App,
        _: &smithay_client_toolkit::reexports::client::protocol::wl_callback::WlCallback,
        _: smithay_client_toolkit::reexports::client::protocol::wl_callback::Event,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        app.frame_done();
    }
}

pub struct Globals {
    pub compositor: CompositorState,
    pub layer_shell: LayerShell,
    pub shm: Shm,
    pub viewporter: WpViewporter,
    pub fractional: Option<WpFractionalScaleManagerV1>,
}

pub struct Spec {
    pub namespace: &'static str,
    pub layer: Layer,
    pub anchor: Anchor,
    pub size: (u32, u32),
    pub exclusive: i32,
    pub margin: (i32, i32, i32, i32),
    pub keyboard: KeyboardInteractivity,
}

pub struct Panel {
    pub layer: LayerSurface,
    viewport: WpViewport,
    _frac: Option<WpFractionalScaleV1>,
    /// Preferred scale in 120ths (120 = 1x)
    pub scale120: u32,
    /// Logical size, as the compositor configured it
    pub w: u32,
    pub h: u32,
    pool: Option<SlotPool>,
    pub configured: bool,
    pub pixmap: Option<Pixmap>,
}

impl Panel {
    pub fn new(g: &Globals, qh: &QueueHandle<App>, spec: Spec) -> Self {
        Self::new_on(g, qh, spec, None)
    }

    /// The same, on a given output (else the compositor picks)
    pub fn new_on(g: &Globals, qh: &QueueHandle<App>, spec: Spec, output: Option<&WlOutput>) -> Self {
        let surface = g.compositor.create_surface(qh);
        let viewport = g.viewporter.get_viewport(&surface, qh, NoEvents);
        let frac = g.fractional.as_ref().map(|f| f.get_fractional_scale(&surface, qh, FracData(surface.clone())));
        let layer = g.layer_shell.create_layer_surface(qh, surface, spec.layer, Some(spec.namespace), output);
        layer.set_anchor(spec.anchor);
        layer.set_size(spec.size.0, spec.size.1);
        layer.set_exclusive_zone(spec.exclusive);
        let (t, r, b, l) = spec.margin;
        layer.set_margin(t, r, b, l);
        layer.set_keyboard_interactivity(spec.keyboard);
        layer.commit();
        Panel { layer, viewport, _frac: frac, scale120: 120, w: spec.size.0, h: spec.size.1, pool: None, configured: false, pixmap: None }
    }

    /// Asks for a new logical size; the drawing waits for the compositor's configure.
    pub fn resize(&mut self, w: u32, h: u32) {
        if (w, h) != (self.w, self.h) {
            self.layer.set_size(w, h);
            self.layer.commit();
            self.configured = false;
        }
    }

    /// Changes where a surface sits and how big it is; drawing waits for the configure.
    pub fn reshape(&mut self, anchor: Anchor, size: (u32, u32), exclusive: i32) {
        self.layer.set_anchor(anchor);
        self.layer.set_size(size.0, size.1);
        self.layer.set_exclusive_zone(exclusive);
        self.layer.commit();
        self.configured = false;
    }

    /// Moves a surface anchored top-left to (x, y) logical, from the output's corner.
    pub fn move_to(&self, x: i32, y: i32) {
        self.layer.set_margin(y, 0, 0, x);
        self.layer.commit();
    }

    /// Takes pointer input only inside (x, y, w, h), logical; elsewhere it goes to what's under.
    /// Applies with the next commit.
    pub fn set_input(&self, g: &Globals, (x, y, w, h): (i32, i32, i32, i32)) {
        if let Ok(region) = smithay_client_toolkit::compositor::Region::new(&g.compositor) {
            region.add(x, y, w, h);
            self.surface().set_input_region(Some(region.wl_region()));
        }
    }

    pub fn surface(&self) -> &WlSurface {
        self.layer.wl_surface()
    }

    pub fn scale(&self) -> f32 {
        self.scale120 as f32 / 120.0
    }

    /// Physical buffer size for the current logical size and scale.
    pub fn physical(&self) -> (u32, u32) {
        let s = self.scale120;
        ((self.w * s).div_ceil(120).max(1), (self.h * s).div_ceil(120).max(1))
    }

    /// A pixmap at physical size to draw into, reused while the size stays the same.
    pub fn canvas(&mut self) -> &mut Pixmap {
        let (pw, ph) = self.physical();
        if self.pixmap.as_ref().is_none_or(|p| p.width() != pw || p.height() != ph) {
            self.pixmap = Pixmap::new(pw, ph);
        }
        self.pixmap.as_mut().expect("pixmap")
    }

    /// Copies the pixmap into a fresh shm buffer and commits it.
    pub fn present(&mut self, shm: &Shm) {
        self.present_part(shm, None);
    }

    /// The same, telling the compositor only `damage` (x, y, w, h, physical) changed
    pub fn present_part(&mut self, shm: &Shm, damage: Option<(i32, i32, i32, i32)>) {
        let Some(pm) = self.pixmap.as_ref() else { return };
        let (pw, ph) = (pm.width() as i32, pm.height() as i32);
        let stride = pw * 4;
        let pool = self.pool.get_or_insert_with(|| SlotPool::new((stride * ph) as usize * 2, shm).expect("shm pool"));
        let Ok((buffer, canvas)) = pool.create_buffer(pw, ph, stride, wl_shm::Format::Argb8888) else {
            return;
        };
        crate::draw::to_shm(pm, canvas);
        let surface = self.layer.wl_surface();
        self.viewport.set_destination(self.w as i32, self.h as i32);
        let (dx, dy, dw, dh) = damage.unwrap_or((0, 0, pw, ph));
        surface.damage_buffer(dx, dy, dw, dh);
        if buffer.attach_to(surface).is_ok() {
            self.layer.commit();
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.viewport.destroy();
        if let Some(f) = self._frac.take() {
            f.destroy();
        }
    }
}
