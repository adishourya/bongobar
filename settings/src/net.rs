//! Networks, through NetworkManager's D-Bus API. Passwords go over the bus, never on a command
//! line, and NetworkManager keeps them.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy, fdo::ObjectManagerProxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
/// The certificate authorities the system trusts: one file on NixOS, Debian and Arch.
const SYSTEM_CA: &str = "/etc/ssl/certs/ca-certificates.crt";

type Group = HashMap<String, OwnedValue>;
type Settings = HashMap<String, Group>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security { Open, Owe, Wep, Psk, Sae, Eap }

impl Security {
    fn of(flags: u32, wpa: u32, rsn: u32) -> Security {
        let k = wpa | rsn;
        // NetworkManager uses WPA3 by itself where a network has both.
        if k & 0x100 != 0 { Security::Psk }
        else if k & 0x400 != 0 { Security::Sae }
        else if k & 0x2200 != 0 { Security::Eap }
        else if k & 0x1800 != 0 { Security::Owe }
        else if flags & 1 != 0 { Security::Wep }
        else { Security::Open }
    }
    pub fn title(self) -> &'static str {
        match self {
            Security::Open => "Open",
            Security::Owe => "Open, encrypted",
            Security::Wep => "WEP",
            Security::Psk | Security::Sae => "Password",
            Security::Eap => "Username and password",
        }
    }
    pub fn locked(self) -> bool {
        !matches!(self, Security::Open | Security::Owe)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method { Peap, Ttls, Pwd, Tls }
pub const METHODS: [(Method, &str, &str); 4] = [(Method::Peap, "peap", "PEAP"), (Method::Ttls, "ttls", "TTLS"), (Method::Pwd, "pwd", "PWD"), (Method::Tls, "tls", "Certificate")];
pub const INNER: [(&str, &str); 3] = [("mschapv2", "MSCHAPv2"), ("pap", "PAP"), ("gtc", "GTC")];

/// Who may vouch for the network being the real one.
#[derive(Clone, Debug, PartialEq)]
pub enum Trust {
    System,
    File(String),
    /// What the saved network has already.
    Keep,
    Nobody,
}

/// How to sign in to a university's or a company's network.
#[derive(Clone, Debug, PartialEq)]
pub struct Enterprise {
    pub method: Method,
    pub inner: String,
    pub identity: String,
    pub anonymous: String,
    /// Empty: the one that's saved.
    pub password: String,
    pub trust: Trust,
    pub domain: String,
    /// A .p12, for `Method::Tls`.
    pub certificate: String,
}

impl Default for Enterprise {
    fn default() -> Self {
        Enterprise {
            method: Method::Peap, inner: "mschapv2".into(), identity: String::new(), anonymous: String::new(), password: String::new(),
            trust: Trust::System, domain: String::new(), certificate: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Login { None(Security), Password(Security, String), Enterprise(Enterprise) }

#[derive(Clone, Debug, PartialEq)]
pub struct Join {
    pub ssid: Vec<u8>,
    pub ap: Option<OwnedObjectPath>,
    pub saved: Option<OwnedObjectPath>,
    /// None: as it's saved.
    pub login: Option<Login>,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub path: OwnedObjectPath,
    pub ssid: Vec<u8>,
    pub auto: bool,
    pub used: u64,
    pub security: Security,
    pub enterprise: Option<Enterprise>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wifi {
    pub ssid: Vec<u8>,
    pub name: String,
    pub strength: u8,
    pub security: Security,
    /// 2.4, 5 or 6 GHz.
    pub band: &'static str,
    pub ap: OwnedObjectPath,
    pub active: bool,
    pub saved: Option<Saved>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wired { pub name: String, pub state: String, pub ip: String, pub on: bool }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub ready: bool,
    pub wifi_on: bool,
    /// The machine has a Wi-Fi card.
    pub has_wifi: bool,
    /// A name, while it's being joined.
    pub joining: Option<String>,
    pub ip: String,
    pub wifi: Vec<Wifi>,
    /// Saved, and not in range.
    pub away: Vec<Saved>,
    pub wired: Vec<Wired>,
}

pub enum News {
    Now(Net),
    Joined(String),
    /// `login`: another password may help.
    Failed { join: Join, why: String, login: bool },
    Trouble(String),
}

pub enum Change {
    Wifi(bool),
    Scan,
    Join(Join),
    Leave,
    Forget(OwnedObjectPath),
    Auto(OwnedObjectPath, bool),
}

pub fn name(ssid: &[u8]) -> String {
    String::from_utf8_lossy(ssid).into_owned()
}

fn own<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    v.into().try_to_owned().expect("no file descriptors in it")
}

fn get<T: TryFrom<OwnedValue>>(g: &Group, key: &str) -> Option<T> {
    g.get(key)?.try_clone().ok()?.try_into().ok()
}

fn copy(g: &Group) -> Group {
    g.iter().filter_map(|(k, v)| Some((k.clone(), v.try_clone().ok()?))).collect()
}

fn words(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, text, _) => text.unwrap_or_else(|| name.to_string()),
        e => e.to_string(),
    }
}

fn proxy<'a>(bus: &Connection, path: &'a str, interface: &'a str) -> Result<Proxy<'a>, String> {
    Proxy::new(bus, NM, path, interface).map_err(words)
}

/// A certificate's path as NetworkManager takes it.
fn file_uri(path: &str) -> OwnedValue {
    let mut b = format!("file://{path}").into_bytes();
    b.push(0);
    own(b)
}

/// The settings for signing in, over what's there already.
fn with_login(s: &mut Settings, login: &Login) {
    let secure = "802-11-wireless-security".to_string();
    let old = s.remove("802-1x").unwrap_or_default();
    s.remove(&secure);
    let mgmt = |k: &str| Group::from([("key-mgmt".to_string(), own(k))]);
    match login {
        Login::None(Security::Owe) => drop(s.insert(secure, mgmt("owe"))),
        Login::None(_) => {}
        Login::Password(kind, p) => {
            let mut g = mgmt(match kind { Security::Sae => "sae", Security::Wep => "none", _ => "wpa-psk" });
            g.insert(if *kind == Security::Wep { "wep-key0" } else { "psk" }.into(), own(p.as_str()));
            s.insert(secure, g);
        }
        Login::Enterprise(e) => {
            s.insert(secure, mgmt("wpa-eap"));
            let mut g = Group::new();
            let method = METHODS.iter().find(|m| m.0 == e.method).expect("listed").1;
            g.insert("eap".into(), own(vec![method.to_string()]));
            g.insert("identity".into(), own(e.identity.as_str()));
            let mut private = false;
            if !e.anonymous.is_empty() && matches!(e.method, Method::Peap | Method::Ttls) {
                g.insert("anonymous-identity".into(), own(e.anonymous.as_str()));
            }
            if matches!(e.method, Method::Peap | Method::Ttls) {
                g.insert("phase2-auth".into(), own(e.inner.as_str()));
            }
            if e.method == Method::Tls {
                let p12 = if e.certificate.is_empty() { None } else { private = true; Some(file_uri(&e.certificate)) };
                for k in ["client-cert", "private-key"] {
                    if let Some(v) = p12.as_ref().or(old.get(k)) {
                        g.insert(k.into(), v.try_clone().expect("bytes"));
                    }
                }
            }
            let secret = if e.method == Method::Tls { "private-key-password" } else { "password" };
            if !e.password.is_empty() {
                g.insert(secret.into(), own(e.password.as_str()));
            } else if let Some(v) = old.get(secret) {
                g.insert(secret.into(), v.try_clone().expect("text"));
            }
            // PWD proves the network by the password itself.
            if e.method != Method::Pwd {
                match &e.trust {
                    Trust::System => drop(g.insert("ca-cert".into(), file_uri(SYSTEM_CA))),
                    Trust::File(f) => {
                        private = true;
                        g.insert("ca-cert".into(), file_uri(f));
                    }
                    Trust::Keep => for k in ["ca-cert", "ca-path", "system-ca-certs"] {
                        if let Some(v) = old.get(k) {
                            g.insert(k.into(), v.try_clone().expect("a value"));
                        }
                    },
                    Trust::Nobody => {}
                }
                if e.trust != Trust::Nobody && !e.domain.is_empty() {
                    g.insert("domain-suffix-match".into(), own(e.domain.as_str()));
                }
            }
            s.insert("802-1x".into(), g);
            // wpa_supplicant can't look into a home folder. NetworkManager reads the files for
            // it, as the user, when the network is that user's alone (since 1.56).
            if private {
                let user = std::env::var("USER").unwrap_or_default();
                s.entry("connection".into()).or_default().insert("permissions".into(), own(vec![format!("user:{user}:")]));
            }
        }
    }
}

fn new_settings(j: &Join, login: &Login) -> Settings {
    let mut wifi = Group::from([("ssid".to_string(), own(j.ssid.clone())), ("mode".to_string(), own("infrastructure"))]);
    if j.hidden {
        wifi.insert("hidden".into(), own(true));
    }
    let mut s = Settings::from([
        ("connection".to_string(), Group::from([("id".to_string(), own(name(&j.ssid))), ("type".to_string(), own("802-11-wireless"))])),
        ("802-11-wireless".to_string(), wifi),
    ]);
    with_login(&mut s, login);
    s
}

fn enterprise(g: &Group) -> Enterprise {
    let text = |k: &str| get::<String>(g, k).unwrap_or_default();
    let eap = get::<Vec<String>>(g, "eap").unwrap_or_default();
    let ca = get::<Vec<u8>>(g, "ca-cert").unwrap_or_default();
    let trust = if ca == format!("file://{SYSTEM_CA}\0").into_bytes() { Trust::System }
        else if !ca.is_empty() || g.contains_key("ca-path") || get(g, "system-ca-certs") == Some(true) { Trust::Keep }
        else { Trust::Nobody };
    let inner = [text("phase2-auth"), text("phase2-autheap")].into_iter().find(|t| !t.is_empty()).unwrap_or("mschapv2".into());
    Enterprise {
        method: METHODS.iter().find(|m| eap.iter().any(|e| e == m.1)).map_or(Method::Peap, |m| m.0),
        inner, identity: text("identity"), anonymous: text("anonymous-identity"), password: String::new(), trust, domain: text("domain-suffix-match"), certificate: String::new(),
    }
}

fn saved(path: OwnedObjectPath, s: &Settings) -> Option<Saved> {
    let c = s.get("connection")?;
    if get::<String>(c, "type")? != "802-11-wireless" {
        return None;
    }
    let w = s.get("802-11-wireless")?;
    // A hotspot of this machine's own is none to join.
    if get::<String>(w, "mode").is_some_and(|m| m != "infrastructure") {
        return None;
    }
    let security = match s.get("802-11-wireless-security").and_then(|g| get::<String>(g, "key-mgmt")).as_deref() {
        None => Security::Open,
        Some("owe") => Security::Owe,
        Some("sae") => Security::Sae,
        Some("none" | "ieee8021x") => Security::Wep,
        Some(k) if k.starts_with("wpa-eap") => Security::Eap,
        Some(_) => Security::Psk,
    };
    Some(Saved {
        path, ssid: get(w, "ssid")?, auto: get(c, "autoconnect").unwrap_or(true), used: get(c, "timestamp").unwrap_or(0), security,
        enterprise: s.get("802-1x").filter(|_| security == Security::Eap).map(enterprise),
    })
}

fn settings_of(bus: &Connection, path: &str) -> Result<Settings, String> {
    proxy(bus, path, "org.freedesktop.NetworkManager.Settings.Connection")?.call("GetSettings", &()).map_err(words)
}

/// The settings with their passwords: an update without them could lose them.
fn whole_settings(bus: &Connection, path: &str) -> Result<Settings, String> {
    let mut s = settings_of(bus, path)?;
    let p = proxy(bus, path, "org.freedesktop.NetworkManager.Settings.Connection")?;
    for part in ["802-11-wireless-security", "802-1x"] {
        if s.contains_key(part) {
            let secrets: Settings = match p.call("GetSecrets", &(part,)) {
                Ok(s) => s,
                // It has none.
                Err(zbus::Error::MethodError(name, ..)) if name.ends_with(".NoSecrets") => continue,
                Err(e) => return Err(words(e)),
            };
            for (k, g) in secrets {
                s.entry(k).or_default().extend(g);
            }
        }
    }
    Ok(s)
}

fn update(bus: &Connection, path: &str, s: &Settings) -> Result<(), String> {
    proxy(bus, path, "org.freedesktop.NetworkManager.Settings.Connection")?.call("Update", &(s,)).map_err(words)
}

fn state_words(n: u32) -> &'static str {
    match n {
        0..=10 => "Not in use",
        20 => "Unplugged",
        30 => "Disconnected",
        40..=90 => "Connecting",
        100 => "Connected",
        110 => "Disconnecting",
        _ => "Failed",
    }
}

fn band(mhz: u32) -> &'static str {
    match mhz { 0..=3000 => "2.4 GHz", 3001..=5924 => "5 GHz", _ => "6 GHz" }
}

/// One entry for a name and kind of security, with its strongest access point; what's in use
/// first, then what's saved.
fn tidy(mut all: Vec<Wifi>) -> Vec<Wifi> {
    all.sort_by_key(|w| (std::cmp::Reverse(w.active), std::cmp::Reverse(w.strength)));
    let mut out: Vec<Wifi> = vec![];
    for w in all {
        if !w.ssid.is_empty() && w.ssid.iter().any(|b| *b != 0) && !out.iter().any(|o| o.ssid == w.ssid && o.security.locked() == w.security.locked()) {
            out.push(w);
        }
    }
    out.sort_by_key(|w| (std::cmp::Reverse(w.active), w.saved.is_none(), std::cmp::Reverse(w.strength / 10), w.name.to_lowercase()));
    out
}

struct Look { net: Net, device: Option<OwnedObjectPath>, active: Option<OwnedObjectPath> }

fn look(bus: &Connection) -> Result<Look, String> {
    let all = ObjectManagerProxy::new(bus, NM, "/org/freedesktop").map_err(words)?.get_managed_objects().map_err(|e| words(e.into()))?;
    let part = |path: &OwnedObjectPath, i: &str| all.get(path).and_then(|o| o.iter().find(|(k, _)| k.as_str() == format!("{NM}{i}"))).map(|(_, g)| g);
    let ip = |d: &Group| -> String {
        get::<OwnedObjectPath>(d, "Ip4Config").and_then(|p| part(&p, ".IP4Config").and_then(|c| get::<Vec<HashMap<String, OwnedValue>>>(c, "AddressData")))
            .and_then(|a| get::<String>(a.first()?, "address")).unwrap_or_default()
    };
    let root = OwnedObjectPath::try_from(ROOT).expect("a path");
    let main = part(&root, "").ok_or("NetworkManager isn't running")?;
    let mut net = Net { ready: true, wifi_on: get(main, "WirelessEnabled").unwrap_or(false), ..Default::default() };
    let settings = proxy(bus, "/org/freedesktop/NetworkManager/Settings", "org.freedesktop.NetworkManager.Settings")?;
    let paths: Vec<OwnedObjectPath> = settings.call("ListConnections", &()).map_err(words)?;
    let mut known: Vec<Saved> = paths.into_iter().filter_map(|p| { let s = settings_of(bus, p.as_str()).ok()?; saved(p, &s) }).collect();
    known.sort_by_key(|s| std::cmp::Reverse(s.used));
    let (mut device, mut active, mut seen) = (None, None, vec![]);
    let mut devices: Vec<_> = all.keys().collect();
    devices.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    for path in devices {
        let Some(d) = part(path, ".Device") else { continue };
        let state: u32 = get(d, "State").unwrap_or(0);
        if let Some(w) = part(path, ".Device.Wireless").filter(|_| device.is_none()) {
            (device, net.has_wifi) = (Some(path.clone()), true);
            let current = get::<OwnedObjectPath>(d, "ActiveConnection").filter(|p| p.as_str() != "/");
            let using = current.as_ref().and_then(|p| part(p, ".Connection.Active")).and_then(|c| get::<OwnedObjectPath>(c, "Connection"));
            let at = get::<OwnedObjectPath>(w, "ActiveAccessPoint").filter(|_| state == 100);
            if state == 100 {
                net.ip = ip(d);
            } else if (40..100).contains(&state) {
                net.joining = using.as_ref().and_then(|u| known.iter().find(|k| k.path == *u)).map(|k| name(&k.ssid));
            }
            active = current;
            for ap in get::<Vec<OwnedObjectPath>>(w, "AccessPoints").unwrap_or_default() {
                let Some(a) = part(&ap, ".AccessPoint") else { continue };
                let ssid: Vec<u8> = get(a, "Ssid").unwrap_or_default();
                let n = |k: &str| get::<u32>(a, k).unwrap_or(0);
                let security = Security::of(n("Flags"), n("WpaFlags"), n("RsnFlags"));
                let is = at.as_ref() == Some(&ap);
                let fits = |s: &&Saved| s.ssid == ssid && s.security.locked() == security.locked() && (s.security == Security::Eap) == (security == Security::Eap);
                let mine = known.iter().find(|s| is && using.as_ref() == Some(&s.path)).or_else(|| known.iter().find(fits)).cloned();
                seen.push(Wifi { name: name(&ssid), ssid, strength: get(a, "Strength").unwrap_or(0), security, band: band(n("Frequency")), ap, active: is, saved: mine });
            }
        } else if get::<u32>(d, "DeviceType") == Some(1) && part(path, ".Device.Wired").is_some() {
            net.wired.push(Wired { name: get(d, "Interface").unwrap_or_default(), state: state_words(state).into(), ip: ip(d), on: state == 100 });
        }
    }
    net.wifi = tidy(seen);
    known.retain(|s| !net.wifi.iter().any(|w| w.ssid == s.ssid));
    net.away = known;
    Ok(Look { net, device, active })
}

/// What went wrong, and whether another password may help.
fn reason(n: u32, enterprise: bool) -> (String, bool) {
    let certificate = "The network didn't accept the sign-in. Check the username, the password, and which certificate and domain are trusted.";
    match n {
        7 if enterprise => ("The username or password was refused.".into(), true),
        7 => ("Wrong password.".into(), true),
        8 | 9 | 10 | 11 if enterprise => (certificate.into(), true),
        8 | 10 => ("The network dropped the connection while signing in. The password may be wrong.".into(), true),
        9 => ("These security settings don't work with this network.".into(), true),
        11 => ("Signing in took too long. The password may be wrong, or the signal is weak.".into(), true),
        5 | 15 | 16 | 17 => ("Signed in, but the network gave no address (DHCP).".into(), false),
        53 => ("The network is out of range.".into(), false),
        n => (format!("Couldn't connect (NetworkManager's reason {n})."), false),
    }
}

fn join(bus: &Connection, j: &Join) -> Result<(), (String, bool)> {
    let plain = |e: String| (e, false);
    let device = look(bus).map_err(plain)?.device.ok_or_else(|| plain("There's no Wi-Fi card.".into()))?;
    let nm = proxy(bus, ROOT, NM).map_err(plain)?;
    // Listening before asking, to miss nothing.
    let dev = proxy(bus, device.as_str(), "org.freedesktop.NetworkManager.Device").map_err(plain)?;
    let mut states = dev.receive_signal("StateChanged").map_err(|e| plain(words(e)))?;
    let ap = j.ap.clone().unwrap_or_else(|| OwnedObjectPath::try_from("/").expect("a path"));
    let mut undo: Box<dyn Fn()> = Box::new(|| {});
    let enterprise;
    match (&j.saved, &j.login) {
        (Some(s), login) => {
            enterprise = matches!(login, Some(Login::Enterprise(_))) || settings_of(bus, s.as_str()).is_ok_and(|s| s.contains_key("802-1x"));
            if let Some(login) = login {
                let old = whole_settings(bus, s.as_str()).map_err(plain)?;
                let mut new: Settings = old.iter().map(|(k, g)| (k.clone(), copy(g))).collect();
                with_login(&mut new, login);
                update(bus, s.as_str(), &new).map_err(|e| (e, true))?;
                let (bus, s) = (bus.clone(), s.clone());
                undo = Box::new(move || drop(update(&bus, s.as_str(), &old)));
            }
            let asked: zbus::Result<OwnedObjectPath> = nm.call("ActivateConnection", &(s, &device, &ap));
            if let Err(e) = asked {
                undo();
                return Err(plain(words(e)));
            }
        }
        (None, login) => {
            let login = login.clone().unwrap_or(Login::None(Security::Open));
            enterprise = matches!(login, Login::Enterprise(_));
            let s = new_settings(j, &login);
            let (made, _): (OwnedObjectPath, OwnedObjectPath) = nm.call("AddAndActivateConnection", &(s, &device, &ap)).map_err(|e| (words(e), true))?;
            let bus = bus.clone();
            undo = Box::new(move || drop(forget(&bus, made.as_str())));
        }
    }
    // It may leave another network first; only what comes after its own start counts.
    let mut begun = false;
    for m in &mut states {
        let Ok((new, _, why)) = m.body().deserialize::<(u32, u32, u32)>() else { continue };
        match new {
            40..=90 => begun = true,
            100 if begun => return Ok(()),
            120 => {
                undo();
                return Err(reason(why, enterprise));
            }
            0..=30 | 110 if begun => {
                undo();
                return Err(plain("Connecting was cancelled.".into()));
            }
            _ => {}
        }
    }
    undo();
    Err(plain("NetworkManager stopped.".into()))
}

fn forget(bus: &Connection, path: &str) -> Result<(), String> {
    proxy(bus, path, "org.freedesktop.NetworkManager.Settings.Connection")?.call("Delete", &()).map_err(words)
}

fn apply(bus: &Connection, c: &Change, now: &Look) -> Result<(), String> {
    let nm = proxy(bus, ROOT, NM)?;
    match c {
        Change::Wifi(on) => nm.set_property("WirelessEnabled", *on).map_err(|e| words(e.into())),
        Change::Scan => {
            // Refused when the last one was a moment ago: no matter.
            if let Some(d) = &now.device {
                let none: HashMap<&str, Value> = HashMap::new();
                let _: zbus::Result<()> = proxy(bus, d.as_str(), "org.freedesktop.NetworkManager.Device.Wireless")?.call("RequestScan", &(none,));
            }
            Ok(())
        }
        Change::Leave => match &now.active {
            Some(a) => nm.call("DeactivateConnection", &(ObjectPath::from(a.as_ref()),)).map_err(words),
            None => Ok(()),
        },
        Change::Forget(p) => forget(bus, p.as_str()),
        Change::Auto(p, on) => {
            let mut s = whole_settings(bus, p.as_str())?;
            s.entry("connection".into()).or_default().insert("autoconnect".into(), own(*on));
            update(bus, p.as_str(), &s)
        }
        Change::Join(_) => Ok(()),
    }
}

/// Watches the networks, and does what's sent to the returned end. It scans while `watched`.
pub fn start(news: async_channel::Sender<News>, watched: Arc<AtomicBool>) -> mpsc::Sender<Change> {
    let (tx, rx) = mpsc::channel::<Change>();
    std::thread::spawn(move || {
        let mut last = None;
        while !news.is_closed() {
            if let Err(e) = work(&news, &rx, &watched) {
                if last.as_ref() != Some(&e) {
                    let _ = news.send_blocking(News::Trouble(e.clone()));
                }
                last = Some(e);
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    });
    tx
}

fn work(news: &async_channel::Sender<News>, rx: &mpsc::Receiver<Change>, watched: &AtomicBool) -> Result<(), String> {
    let bus = Connection::system().map_err(words)?;
    let (mut scanned, mut last): (Option<Instant>, Option<Net>) = (None, None);
    loop {
        let now = look(&bus)?;
        if last.as_ref() != Some(&now.net) {
            last = Some(now.net.clone());
            if news.send_blocking(News::Now(now.net.clone())).is_err() {
                return Ok(());
            }
        }
        if watched.load(Ordering::Relaxed) && now.net.wifi_on && now.net.joining.is_none() && scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
            scanned = Some(Instant::now());
            let _ = apply(&bus, &Change::Scan, &now);
        }
        match rx.recv_timeout(Duration::from_millis(1500)) {
            // Joining takes a while, and the list goes on meanwhile.
            Ok(Change::Join(j)) => {
                let (bus, news) = (bus.clone(), news.clone());
                std::thread::spawn(move || {
                    let _ = news.send_blocking(match join(&bus, &j) {
                        Ok(()) => News::Joined(name(&j.ssid)),
                        Err((why, login)) => News::Failed { join: j, why, login },
                    });
                });
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(c) => {
                if let Err(e) = apply(&bus, &c, &now) {
                    let _ = news.send_blocking(News::Trouble(e));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uni() -> Enterprise {
        Enterprise { identity: "s123@uni.nl".into(), password: "secret".into(), domain: "uni.nl".into(), ..Default::default() }
    }

    fn eduroam() -> Join {
        Join { ssid: b"dials-test".to_vec(), ap: None, saved: None, login: None, hidden: false }
    }

    #[test]
    fn tells_security_from_flags() {
        assert_eq!(Security::of(0, 0, 0), Security::Open);
        assert_eq!(Security::of(1, 0, 0), Security::Wep);
        assert_eq!(Security::of(1, 0, 0x188 | 0x400), Security::Psk);
        assert_eq!(Security::of(1, 0, 0x488), Security::Sae);
        assert_eq!(Security::of(1, 0, 0x288), Security::Eap);
        assert_eq!(Security::of(0, 0, 0x888), Security::Owe);
    }

    #[test]
    fn university_settings_round_trip() {
        let mut e = uni();
        let s = new_settings(&eduroam(), &Login::Enterprise(e.clone()));
        assert_eq!(get::<String>(&s["802-1x"], "password").as_deref(), Some("secret"));
        assert_eq!(get::<String>(&s["802-11-wireless-security"], "key-mgmt").as_deref(), Some("wpa-eap"));
        e.password.clear();
        assert_eq!(enterprise(&s["802-1x"]), e);
        assert!(!s["connection"].contains_key("permissions"));
    }

    #[test]
    fn an_empty_password_keeps_the_saved_one() {
        let mut s = new_settings(&eduroam(), &Login::Enterprise(uni()));
        with_login(&mut s, &Login::Enterprise(Enterprise { password: String::new(), trust: Trust::Keep, method: Method::Ttls, ..uni() }));
        assert_eq!(get::<String>(&s["802-1x"], "password").as_deref(), Some("secret"));
        assert_eq!(enterprise(&s["802-1x"]).trust, Trust::System);
    }

    #[test]
    fn own_certificates_make_it_the_users() {
        let s = new_settings(&eduroam(), &Login::Enterprise(Enterprise { trust: Trust::File("/home/x/ca.pem".into()), ..uni() }));
        assert!(s["connection"].contains_key("permissions"));
        assert_eq!(enterprise(&s["802-1x"]).trust, Trust::Keep);
    }

    /// Asks the real NetworkManager to take each kind of network, in memory only and never
    /// connecting, and deletes it: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn networkmanager_takes_them() {
        let bus = Connection::system().unwrap();
        let p = proxy(&bus, "/org/freedesktop/NetworkManager/Settings", "org.freedesktop.NetworkManager.Settings").unwrap();
        let own_ca = format!("{}/dials-test-{}.pem", std::env::temp_dir().display(), std::process::id());
        std::fs::write(&own_ca, std::fs::read(SYSTEM_CA).unwrap()).unwrap();
        for login in [
            Login::Password(Security::Psk, "password1".into()), Login::Password(Security::Sae, "password1".into()), Login::None(Security::Owe), Login::None(Security::Open),
            Login::Enterprise(uni()), Login::Enterprise(Enterprise { method: Method::Ttls, inner: "pap".into(), trust: Trust::File(own_ca.clone()), ..uni() }),
            Login::Enterprise(Enterprise { method: Method::Pwd, ..uni() }), Login::Enterprise(Enterprise { trust: Trust::Nobody, ..uni() }),
        ] {
            let mut s = new_settings(&eduroam(), &login);
            s.get_mut("connection").unwrap().insert("autoconnect".into(), own(false));
            let none: HashMap<&str, Value> = HashMap::new();
            // 0x2: in memory; 0x20: don't connect by itself.
            let (path, _): (OwnedObjectPath, HashMap<String, OwnedValue>) = p.call("AddConnection2", &(&s, 0x22u32, none)).unwrap_or_else(|e| panic!("{login:?}: {e}"));
            let back = whole_settings(&bus, path.as_str());
            let known = settings_of(&bus, path.as_str()).ok().and_then(|s| saved(path.clone(), &s));
            forget(&bus, path.as_str()).unwrap();
            let back = back.unwrap();
            match &login {
                Login::Enterprise(_) => assert_eq!(get::<String>(&back["802-1x"], "password").as_deref(), Some("secret")),
                Login::Password(..) => assert_eq!(get::<String>(&back["802-11-wireless-security"], "psk").as_deref(), Some("password1")),
                _ => {}
            }
            assert_eq!(known.unwrap().ssid, b"dials-test");
        }
        let _ = std::fs::remove_file(own_ca);
    }
}
