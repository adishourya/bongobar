//! The notification server (org.freedesktop.Notifications) and the list it keeps. zbus runs the
//! D-Bus side on its own executor thread; the list sits behind a mutex the bar reads when it
//! draws, and every change pings the main loop so it redraws.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;

/// How long a toast stays up when the sender leaves it to us
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// The notification centre keeps this many, dropping the oldest
pub const HISTORY: usize = 50;

pub const PATH: &str = "/org/freedesktop/Notifications";
pub const IFACE: &str = "org.freedesktop.Notifications";

#[derive(Clone, Debug, PartialEq)]
pub struct Notif {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub icon: String,
    /// 0 low, 1 normal, 2 critical
    pub urgency: u8,
    /// Pairs of (key, label)
    pub actions: Vec<(String, String)>,
    /// A progress value 0..=100 (volume and brightness OSDs send one)
    pub value: Option<i32>,
    /// x-dunst-stack-tag / synchronous: a new one with the same tag replaces the old in place
    pub tag: Option<String>,
    /// Transient ones (OSDs) never go into the history
    pub transient: bool,
    /// When the toast goes; None stays until dismissed
    pub expires: Option<Instant>,
    /// Still showing as a toast
    pub toast: bool,
    pub at: Instant,
}

#[derive(Default)]
pub struct Store {
    pub list: Vec<Notif>,
    next_id: u32,
    pub dnd: bool,
    /// For toasts whose sender leaves the time to us (the config's notifications.timeout)
    pub default_timeout: Option<Duration>,
}

/// Why a notification closed, as the spec numbers them
#[derive(Clone, Copy)]
pub enum Closed {
    Expired = 1,
    Dismissed = 2,
    ByCall = 3,
}

impl Store {
    /// Adds or replaces; returns the id the sender is told.
    pub fn notify(&mut self, mut n: Notif, replaces: u32) -> u32 {
        let existing = if replaces != 0 && self.list.iter().any(|o| o.id == replaces) {
            Some(replaces)
        } else {
            n.tag.as_ref().and_then(|t| self.list.iter().find(|o| o.tag.as_ref() == Some(t)).map(|o| o.id))
        };
        if self.dnd && n.urgency < 2 {
            n.toast = false;
        }
        match existing {
            Some(id) => {
                n.id = id;
                // a replaced notification moves to the top
                self.list.retain(|o| o.id != id);
            }
            None => {
                self.next_id = self.next_id.wrapping_add(1).max(1);
                n.id = self.next_id;
            }
        }
        let id = n.id;
        self.list.push(n);
        let kept = self.list.iter().filter(|o| !o.transient).count();
        if kept > HISTORY
            && let Some(i) = self.list.iter().position(|o| !o.transient && !o.toast) {
                self.list.remove(i);
            }
        id
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.list.len();
        self.list.retain(|n| n.id != id);
        self.list.len() != before
    }

    /// Toasts whose time is up stop being toasts (they stay in the history); transient ones go
    /// entirely. Returns the ids that expired, for the NotificationClosed signal.
    pub fn expire(&mut self, now: Instant) -> Vec<u32> {
        let mut expired = Vec::new();
        for n in &mut self.list {
            if n.toast && n.expires.is_some_and(|e| now >= e) {
                n.toast = false;
                expired.push(n.id);
            }
        }
        self.list.retain(|n| n.toast || !n.transient);
        expired
    }

    /// Drops everything in the history; returns the ids, for the NotificationClosed signal.
    pub fn clear(&mut self) -> Vec<u32> {
        let ids = self.list.iter().filter(|n| !n.transient).map(|n| n.id).collect();
        self.list.retain(|n| n.transient);
        ids
    }

    /// Newest first
    pub fn toasts(&self) -> Vec<Notif> {
        self.list.iter().rev().filter(|n| n.toast).cloned().collect()
    }

    /// Newest first, without the transient ones
    pub fn history(&self) -> Vec<Notif> {
        self.list.iter().rev().filter(|n| !n.transient).cloned().collect()
    }

    pub fn count(&self) -> usize {
        self.list.iter().filter(|n| !n.transient).count()
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.list.iter().filter(|n| n.toast).filter_map(|n| n.expires).min()
    }
}

pub type Shared = Arc<Mutex<Store>>;

/// What the server tells the main loop
pub enum Msg {
    Changed,
}

struct Server {
    store: Shared,
    tx: Sender<Msg>,
}

fn hint_str(h: &HashMap<String, OwnedValue>, k: &str) -> Option<String> {
    h.get(k).and_then(|v| String::try_from(v.try_clone().ok()?).ok())
}

fn hint_i32(h: &HashMap<String, OwnedValue>, k: &str) -> Option<i32> {
    let v = h.get(k)?;
    i32::try_from(v).ok().or_else(|| u32::try_from(v).ok().map(|u| u as i32)).or_else(|| u8::try_from(v).ok().map(i32::from))
}

fn hint_bool(h: &HashMap<String, OwnedValue>, k: &str) -> bool {
    h.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<String> {
        ["body", "actions", "persistence", "x-dunst-stack-tag", "synchronous"].map(String::from).to_vec()
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let urgency = hint_i32(&hints, "urgency").unwrap_or(1).clamp(0, 2) as u8;
        let tag = hint_str(&hints, "x-dunst-stack-tag")
            .or_else(|| hint_str(&hints, "x-canonical-private-synchronous"))
            .or_else(|| hint_str(&hints, "synchronous"));
        let value = hint_i32(&hints, "value").map(|v| v.clamp(0, 100));
        let icon = if app_icon.is_empty() { hint_str(&hints, "image-path").unwrap_or_default() } else { app_icon };
        let now = Instant::now();
        let default_timeout = self.store.lock().ok().and_then(|s| s.default_timeout).unwrap_or(DEFAULT_TIMEOUT);
        let expires = match expire_timeout {
            0 => None,
            t if t > 0 => Some(now + Duration::from_millis(t as u64)),
            _ if urgency == 2 => None,
            _ => Some(now + default_timeout),
        };
        let n = Notif {
            id: 0,
            app: app_name,
            summary,
            body: clean_body(&body),
            icon,
            urgency,
            actions: actions.as_chunks::<2>().0.iter().map(|p| (p[0].clone(), p[1].clone())).collect(),
            value,
            // a tag (or a value) is an OSD: it replaces in place and stays out of the history
            transient: hint_bool(&hints, "transient") || tag.is_some(),
            tag,
            expires,
            toast: true,
            at: now,
        };
        let id = self.store.lock().map(|mut s| s.notify(n, replaces_id)).unwrap_or(0);
        let _ = self.tx.send(Msg::Changed);
        id
    }

    async fn close_notification(&self, id: u32, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let removed = self.store.lock().map(|mut s| s.remove(id)).unwrap_or(false);
        if removed {
            let _ = Self::notification_closed(&emitter, id, Closed::ByCall as u32).await;
            let _ = self.tx.send(Msg::Changed);
        }
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        ("bongobar".into(), "bongobar".into(), env!("CARGO_PKG_VERSION").into(), "1.2".into())
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;
}

/// Bodies may carry a little markup; the bar shows plain text.
pub fn clean_body(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'")
}

/// Claims the notification name on the session bus. If another daemon holds it (Caelestia,
/// while it still runs), notifications stay off and the bar works without them.
pub fn serve(store: Shared, tx: Sender<Msg>) -> Option<zbus::blocking::Connection> {
    let server = Server { store, tx };
    let conn = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.serve_at(PATH, server))
        .and_then(|b| b.build())
        .map_err(|e| eprintln!("bongobar: no session bus ({e}); notifications are off"))
        .ok()?;
    match conn.request_name_with_flags(IFACE, zbus::fdo::RequestNameFlags::DoNotQueue.into()) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner) => Some(conn),
        _ => {
            eprintln!("bongobar: another notification daemon is running; notifications are off");
            None
        }
    }
}

pub fn emit_closed(conn: &zbus::blocking::Connection, id: u32, why: Closed) {
    let _ = conn.emit_signal(None::<&str>, PATH, IFACE, "NotificationClosed", &(id, why as u32));
}

pub fn emit_action(conn: &zbus::blocking::Connection, id: u32, key: &str) {
    let _ = conn.emit_signal(None::<&str>, PATH, IFACE, "ActionInvoked", &(id, key));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(summary: &str, tag: Option<&str>) -> Notif {
        Notif {
            id: 0,
            app: "t".into(),
            summary: summary.into(),
            body: String::new(),
            icon: String::new(),
            urgency: 1,
            actions: vec![],
            value: None,
            transient: tag.is_some(),
            tag: tag.map(String::from),
            expires: Some(Instant::now()),
            toast: true,
            at: Instant::now(),
        }
    }

    #[test]
    fn tag_replaces_in_place() {
        let mut s = Store::default();
        let a = s.notify(n("vol 10", Some("vol")), 0);
        let b = s.notify(n("hello", None), 0);
        let c = s.notify(n("vol 20", Some("vol")), 0);
        assert_eq!(a, c);
        assert_ne!(a, b);
        assert_eq!(s.list.len(), 2);
        assert_eq!(s.toasts()[0].summary, "vol 20");
        assert_eq!(s.count(), 1); // the OSD stays out of the history
    }

    #[test]
    fn replaces_id_and_expiry() {
        let mut s = Store::default();
        let a = s.notify(n("one", None), 0);
        let b = s.notify(n("two", None), a);
        assert_eq!(a, b);
        assert_eq!(s.list.len(), 1);
        let expired = s.expire(Instant::now() + Duration::from_secs(1));
        assert_eq!(expired, vec![a]); // kept in the history, just no longer a toast
        assert!(s.toasts().is_empty());
        assert_eq!(s.history().len(), 1);
    }

    #[test]
    fn markup_is_stripped() {
        assert_eq!(clean_body("<b>Hi</b> &amp; bye"), "Hi & bye");
    }
}
