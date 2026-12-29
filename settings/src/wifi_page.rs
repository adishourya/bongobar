//! Networks: what's in range, and signing in to them, a university's included.

use crate::app::{App, Cx};
use crate::field::TextField;
use crate::icons::{self, icon};
use crate::net::{self, Change, Enterprise, INNER, Join, Login, METHODS, Method, News, Saved, Security, Trust, Wifi};
use gpui::{AnyElement, ClickEvent, ElementId, Entity, IntoElement, PathPromptOptions, Window, div, prelude::*, px};
use zbus::zvariant::OwnedObjectPath;

/// Signing in to a network.
pub struct Form {
    title: String,
    ssid: Vec<u8>,
    ap: Option<OwnedObjectPath>,
    saved: Option<OwnedObjectPath>,
    security: Security,
    /// Its name is typed in.
    hidden: Option<Entity<TextField>>,
    login: Enterprise,
    /// What the saved network trusts, to go back to.
    kept: bool,
    identity: Entity<TextField>,
    password: Entity<TextField>,
    anonymous: Entity<TextField>,
    domain: Entity<TextField>,
    error: Option<String>,
    busy: bool,
}

fn key(what: &str, ssid: &[u8], security: Security) -> ElementId {
    ElementId::Name(format!("{what}-{}-{}", security.locked(), net::name(ssid)).into())
}

impl App {
    pub fn field(&self, text: &str, placeholder: &'static str, cx: &mut Cx) -> Entity<TextField> {
        let colors = (self.theme.text, self.theme.accent, self.theme.faint);
        cx.new(|cx| TextField::new(text, placeholder, colors, cx))
    }

    fn open_form(&mut self, title: String, ssid: Vec<u8>, ap: Option<OwnedObjectPath>, saved: Option<&Saved>, security: Security, window: &mut Window, cx: &mut Cx) {
        let login = saved.and_then(|s| s.enterprise.clone()).unwrap_or_default();
        let has = if saved.is_some() { "Leave empty to keep the saved one" } else { "" };
        let hidden = ssid.is_empty().then(|| self.field("", "Exactly as it's written", cx));
        let form = Form {
            title, ssid, ap, saved: saved.map(|s| s.path.clone()), security, kept: login.trust == Trust::Keep,
            identity: self.field(&login.identity, "s1234567@university.nl", cx),
            password: self.field("", has, cx),
            anonymous: self.field(&login.anonymous, "Optional: anonymous@university.nl", cx),
            domain: self.field(&login.domain, "The sign-in server's name: university.nl", cx),
            hidden, login, error: None, busy: false,
        };
        form.password.update(cx, |f, _| f.secret = true);
        let first = match (&form.hidden, security) {
            (Some(h), _) => h,
            (None, Security::Eap) if form.login.identity.is_empty() => &form.identity,
            _ => &form.password,
        };
        window.focus(&first.read(cx).focus.clone(), cx);
        self.form = Some(form);
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    pub fn close_form(&mut self, window: &mut Window, cx: &mut Cx) {
        if self.form.take().is_some() {
            window.focus(&self.focus.clone(), cx);
            cx.notify();
        }
    }

    fn form_for(&mut self, w: &Wifi, window: &mut Window, cx: &mut Cx) {
        self.open_form(w.name.clone(), w.ssid.clone(), Some(w.ap.clone()), w.saved.as_ref(), w.security, window, cx);
    }

    fn join(&mut self, w: &Wifi, window: &mut Window, cx: &mut Cx) {
        if w.saved.is_none() && w.security.locked() {
            return self.form_for(w, window, cx);
        }
        self.asked = Some(w.name.clone());
        let login = w.saved.is_none().then_some(Login::None(w.security));
        let _ = self.net_tx.send(Change::Join(Join { ssid: w.ssid.clone(), ap: Some(w.ap.clone()), saved: w.saved.as_ref().map(|s| s.path.clone()), login, hidden: false }));
        cx.notify();
    }

    pub fn submit(&mut self, _: &mut Window, cx: &mut Cx) {
        let Some(f) = self.form.as_mut().filter(|f| !f.busy) else { return };
        let text = |e: &Entity<TextField>| e.read(cx).text().to_string();
        let password = text(&f.password);
        let ssid = f.hidden.as_ref().map_or_else(|| f.ssid.clone(), |h| text(h).into_bytes());
        let new = f.saved.is_none();
        let wrong = if ssid.is_empty() {
            Some("Type the network's name.")
        } else {
            match f.security {
                Security::Psk if (new || !password.is_empty()) && !(8..=64).contains(&password.len()) => Some("A Wi-Fi password has at least 8 characters."),
                Security::Sae | Security::Wep if new && password.is_empty() => Some("Type the password."),
                Security::Eap if text(&f.identity).trim().is_empty() => Some("Type your username."),
                Security::Eap if new && password.is_empty() && f.login.method != Method::Tls => Some("Type the password."),
                Security::Eap if new && f.login.method == Method::Tls && f.login.certificate.is_empty() => Some("Choose your certificate, a .p12 file."),
                _ => None,
            }
        };
        f.error = wrong.map(String::from);
        if wrong.is_none() {
            let login = match f.security {
                Security::Eap => Some(Login::Enterprise(Enterprise { identity: text(&f.identity).trim().into(), anonymous: text(&f.anonymous).trim().into(), domain: text(&f.domain).trim().into(), password, ..f.login.clone() })),
                s if s.locked() => (new || !password.is_empty()).then_some(Login::Password(s, password)),
                s => Some(Login::None(s)),
            };
            f.busy = true;
            self.asked = Some(net::name(&ssid));
            let join = Join { hidden: f.hidden.is_some(), ap: f.ap.clone(), saved: f.saved.clone(), ssid, login };
            let _ = self.net_tx.send(Change::Join(join));
        }
        cx.notify();
    }

    pub fn net_news(&mut self, n: News, window: &mut Window, cx: &mut Cx) {
        match n {
            News::Now(n) => self.net = n,
            News::Joined(name) => {
                self.asked = None;
                if self.form.as_ref().is_some_and(|f| f.busy) {
                    self.close_form(window, cx);
                }
                self.say(format!("Connected to {name}"), false, cx);
            }
            News::Failed { join, why, login } => {
                self.asked = None;
                if let Some(f) = self.form.as_mut().filter(|f| f.busy) {
                    (f.busy, f.error) = (false, Some(why));
                } else if let Some(w) = self.net.wifi.iter().find(|w| w.ssid == join.ssid).cloned().filter(|w| login && w.security.locked() && self.form.is_none()) {
                    // The saved password no longer does: a new one is asked for.
                    self.form_for(&w, window, cx);
                    if let Some(f) = &mut self.form {
                        f.error = Some(why);
                    }
                } else {
                    self.say(format!("{}: {why}", net::name(&join.ssid)), true, cx);
                }
            }
            News::Trouble(e) => self.say(e, true, cx),
        }
        cx.notify();
    }

    fn choose_file(&mut self, certificate: bool, window: &mut Window, cx: &mut Cx) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose the certificate".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let got = asked.await;
            let _ = this.update(cx, |t, cx| match got {
                Ok(Ok(Some(paths))) => if let (Some(f), Some(p)) = (t.form.as_mut(), paths.first()) {
                    let p = p.display().to_string();
                    if certificate { f.login.certificate = p } else { f.login.trust = Trust::File(p) }
                    cx.notify();
                },
                Ok(Err(e)) => t.say(format!("No file dialog: {e}"), true, cx),
                _ => {}
            });
        }).detach();
    }

    fn form_view(&self, f: &Form, window: &Window, cx: &mut Cx) -> AnyElement {
        let t = &self.theme;
        let row = |label: &str, d: AnyElement| div().w_full().flex().items_center().gap(px(12.0)).child(div().w(px(112.0)).flex_none().text_color(t.dim).child(label.to_string())).child(div().flex_1().min_w_0().child(d)).into_any_element();
        let hint = |text: &str, bad: bool| div().pl(px(124.0)).text_size(px(11.0)).line_height(px(15.0)).text_color(if bad { t.danger } else { t.faint }).child(text.to_string()).into_any_element();
        let mut rows = vec![];
        if let Some(h) = &f.hidden {
            rows.push(row("Network name", self.input(h, window, cx).into_any_element()));
            let kinds = [(Security::Psk, "Password"), (Security::Sae, "WPA3 only"), (Security::Eap, "Username and password"), (Security::Open, "Open")];
            rows.push(row("Security", self.pills().children(kinds.map(|(s, title)| self.pill(title, title, f.security == s).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                t.form.iter_mut().for_each(|f| (f.security, f.error) = (s, None));
                cx.notify();
            })))).into_any_element()));
        }
        let shown = !f.password.read(cx).secret;
        let password = div().flex().items_center().gap(px(6.0)).child(self.input(&f.password, window, cx)).child(self.round("show-password", icons::EYE, shown).on_click(cx.listener(|t, _: &ClickEvent, _, cx| {
            if let Some(f) = &t.form {
                f.password.update(cx, |f, cx| { f.secret = !f.secret; cx.notify() });
            }
        }))).into_any_element();
        if f.security == Security::Eap {
            let e = &f.login;
            rows.push(row("Method", self.pills().children(METHODS.map(|(m, name, title)| self.pill(name, title, e.method == m).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                t.form.iter_mut().for_each(|f| f.login.method = m);
                cx.notify();
            })))).into_any_element()));
            if matches!(e.method, Method::Peap | Method::Ttls) {
                rows.push(row("Inner method", self.pills().children(INNER.map(|(v, title)| self.pill(v, title, e.inner == v).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                    t.form.iter_mut().for_each(|f| f.login.inner = v.into());
                    cx.notify();
                })))).into_any_element()));
            }
            rows.push(row("Username", self.input(&f.identity, window, cx).into_any_element()));
            if e.method == Method::Tls {
                let file = if e.certificate.is_empty() { "Choose a .p12 file…".into() } else { e.certificate.rsplit('/').next().unwrap_or("").to_string() };
                rows.push(row("Certificate", self.pills().child(self.button("own-certificate", file, false).on_click(cx.listener(|t, _: &ClickEvent, w, cx| t.choose_file(true, w, cx)))).into_any_element()));
            }
            rows.push(row(if e.method == Method::Tls { "Its password" } else { "Password" }, password));
            if matches!(e.method, Method::Peap | Method::Ttls) {
                rows.push(row("Outer name", self.input(&f.anonymous, window, cx).into_any_element()));
            }
            if e.method != Method::Pwd {
                let file = match &e.trust { Trust::File(p) => p.rsplit('/').next().unwrap_or("").to_string(), _ => "A file…".into() };
                let mut trust = self.pills();
                let set = |name: &'static str, to: Trust, cx: &mut Cx| self.pill(name, name, e.trust == to).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                    t.form.iter_mut().for_each(|f| f.login.trust = to.clone());
                    cx.notify();
                }));
                if f.kept {
                    trust = trust.child(set("The saved one", Trust::Keep, cx));
                }
                trust = trust.child(set("System certificates", Trust::System, cx))
                    .child(self.pill("ca-file", file, matches!(e.trust, Trust::File(_))).on_click(cx.listener(|t, _: &ClickEvent, w, cx| t.choose_file(false, w, cx))))
                    .child(set("Don't check", Trust::Nobody, cx));
                rows.push(row("Trust", trust.into_any_element()));
                if e.trust == Trust::Nobody {
                    rows.push(hint("Anyone can set up a network with this name and collect your password. Your university's IT pages say which certificate and domain to use.", true));
                } else {
                    rows.push(row("Domain", self.input(&f.domain, window, cx).into_any_element()));
                    if e.trust == Trust::System && f.domain.read(cx).text().trim().is_empty() {
                        rows.push(hint("Without a domain, any server with a public certificate passes. Your university's IT pages name it.", false));
                    }
                }
            }
        } else if f.security.locked() {
            rows.push(row("Password", password));
        }
        rows.extend(f.error.as_ref().map(|e| hint(e, true)));
        rows.push(div().flex().justify_end().gap(px(8.0))
            .child(self.button("cancel", "Cancel", false).on_click(cx.listener(|t, _: &ClickEvent, w, cx| t.close_form(w, cx))))
            .child(self.button("connect", if f.busy { "Connecting…" } else { "Connect" }, true).when(f.busy, |d| d.opacity(0.6)).on_click(cx.listener(|t, _: &ClickEvent, w, cx| t.submit(w, cx)))).into_any_element());
        div().w_full().rounded(px(12.0)).bg(t.card).border_1().border_color(t.ink(0.12)).p(px(16.0)).flex().flex_col().gap(px(11.0))
            .child(div().text_size(px(15.0)).child(f.title.clone())).children(rows).into_any_element()
    }

    /// What can be done with a network that's saved.
    fn details(&self, s: &Saved, w: Option<&Wifi>, cx: &mut Cx) -> AnyElement {
        let (path, auto) = (s.path.clone(), s.auto);
        let gone = s.path.clone();
        let mut d = div().w_full().px(px(14.0)).pb(px(14.0)).pl(px(46.0)).flex().items_center().gap(px(8.0));
        if let Some(w) = w {
            if w.active {
                d = d.child(self.button("leave", "Disconnect", false).on_click(cx.listener(|t, _: &ClickEvent, _, _| drop(t.net_tx.send(Change::Leave)))));
            } else {
                let w = w.clone();
                d = d.child(self.button("join", "Connect", true).on_click(cx.listener(move |t, _: &ClickEvent, win, cx| t.join(&w, win, cx))));
            }
            if w.security.locked() {
                let w = w.clone();
                d = d.child(self.button("edit", "Edit sign-in", false).on_click(cx.listener(move |t, _: &ClickEvent, win, cx| t.form_for(&w, win, cx))));
            }
        }
        d.child(self.button("forget", "Forget", false).text_color(self.theme.danger).on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
            t.open = None;
            let _ = t.net_tx.send(Change::Forget(gone.clone()));
            cx.notify();
        })))
        .child(div().flex_1()).child(div().text_size(px(12.0)).text_color(self.theme.dim).child("Join by itself"))
        .child(self.switch("auto", auto).on_click(cx.listener(move |t, _: &ClickEvent, _, _| drop(t.net_tx.send(Change::Auto(path.clone(), !auto)))))).into_any_element()
    }

    fn wifi_row(&self, w: &Wifi, cx: &mut Cx) -> AnyElement {
        let t = &self.theme;
        let joining = !w.active && (self.asked.as_ref() == Some(&w.name) || self.net.joining.as_ref() == Some(&w.name));
        let open = self.open.as_ref() == Some(&w.ssid) && w.saved.is_some();
        let about = if joining { "Connecting…".into() }
            else if w.active { if self.net.ip.is_empty() { "Connected".into() } else { format!("Connected · {} · {}", self.net.ip, w.band) } }
            else { format!("{}{} · {}", if w.saved.is_some() { "Saved · " } else { "" }, w.security.title(), w.band) };
        let (one, over) = (w.clone(), t.ink(0.04));
        let top = div().id(key("wifi", &w.ssid, w.security)).w_full().h(px(54.0)).px(px(14.0)).flex().items_center().gap(px(14.0)).cursor_pointer().hover(move |d| d.bg(over))
            .on_click(cx.listener(move |t, _: &ClickEvent, win, cx| {
                // One that's saved opens; a new one is joined.
                if one.saved.is_some() {
                    t.open = if t.open.as_ref() == Some(&one.ssid) { None } else { Some(one.ssid.clone()) };
                    cx.notify();
                } else {
                    t.join(&one, win, cx);
                }
            }))
            .child(icon(icons::WIFI, 18.0, if w.active { t.accent } else { t.text.alpha(0.25 + 0.75 * w.strength as f32 / 100.0) }))
            .child(self.words(w.name.clone(), about))
            .children(w.security.locked().then(|| icon(icons::LOCK, 14.0, t.faint)))
            .child(div().w(px(36.0)).flex().justify_end().text_size(px(11.0)).text_color(t.faint).child(format!("{}%", w.strength)))
            .children(w.active.then(|| icon(icons::CHECK, 16.0, t.accent)));
        div().w_full().flex().flex_col().child(top).children(w.saved.as_ref().filter(|_| open).map(|s| self.details(s, Some(w), cx))).into_any_element()
    }

    pub fn network_page(&mut self, window: &mut Window, cx: &mut Cx) -> Vec<AnyElement> {
        let n = self.net.clone();
        let t = self.theme.clone();
        if !n.ready {
            return vec![self.card("", vec![self.note("Asking NetworkManager…")]).into_any_element()];
        }
        let mut out = vec![];
        let on = n.wifi_on;
        let line = if !n.has_wifi { "No Wi-Fi card".to_string() } else if !on { "Off".into() } else { n.wifi.iter().find(|w| w.active).map_or("Not connected".into(), |w| format!("Connected to {}", w.name)) };
        let mut top = vec![div().w_full().h(px(58.0)).px(px(14.0)).flex().items_center().gap(px(14.0)).child(icon(icons::WIFI, 20.0, if on { t.accent } else { t.faint })).child(self.words("Wi-Fi", line))
            .children(on.then(|| self.round("scan", icons::REFRESH, false).on_click(cx.listener(|t, _: &ClickEvent, _, cx| { let _ = t.net_tx.send(Change::Scan); t.say("Looking for networks…", false, cx) }))))
            .child(self.switch("wifi", on).on_click(cx.listener(move |t, _: &ClickEvent, _, _| drop(t.net_tx.send(Change::Wifi(!on)))))).into_any_element()];
        for w in &n.wired {
            top.push(div().w_full().h(px(54.0)).px(px(14.0)).flex().items_center().gap(px(14.0)).child(icon(icons::CABLE, 20.0, if w.on { t.accent } else { t.faint }))
                .child(self.words("Cable", if w.ip.is_empty() { format!("{} · {}", w.state, w.name) } else { format!("{} · {} · {}", w.state, w.ip, w.name) })).into_any_element());
        }
        out.push(self.card("", top).into_any_element());
        if let Some(f) = &self.form {
            out.push(self.form_view(f, window, cx));
        }
        if on {
            // The sign-in page of a hotel or a train opens by itself on any plain address.
            if n.wifi.iter().any(|w| w.active && !w.security.locked()) {
                out.push(self.card("", vec![div().w_full().p(px(14.0)).flex().items_center().gap(px(12.0)).child(self.words("No internet yet?", "Open networks often want you to sign in on a web page first."))
                    .child(self.button("portal", "Open sign-in page", false).on_click(|_, _, cx| cx.open_url("http://neverssl.com"))).into_any_element()]).into_any_element());
            }
            let mut rows: Vec<_> = n.wifi.iter().map(|w| self.wifi_row(w, cx)).collect();
            if rows.is_empty() {
                rows.push(self.note("Looking for networks…"));
            }
            let over = t.ink(0.04);
            rows.push(div().id("hidden").w_full().h(px(46.0)).px(px(14.0)).flex().items_center().gap(px(14.0)).text_color(t.dim).cursor_pointer().hover(move |d| d.bg(over))
                .on_click(cx.listener(|t, _: &ClickEvent, w, cx| t.open_form("Hidden network".into(), vec![], None, None, Security::Psk, w, cx)))
                .child(icon(icons::PLUS, 18.0, t.faint)).child("Hidden network…").into_any_element());
            out.push(self.card("Networks", rows).into_any_element());
        }
        if !n.away.is_empty() {
            let rows = n.away.iter().map(|s| {
                let open = self.open.as_ref() == Some(&s.ssid);
                let (ssid, over) = (s.ssid.clone(), t.ink(0.04));
                div().w_full().flex().flex_col().child(div().id(ElementId::Name(format!("away-{}", s.path.as_str()).into())).w_full().h(px(46.0)).px(px(14.0)).flex().items_center().gap(px(14.0)).cursor_pointer().hover(move |d| d.bg(over))
                    .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| { t.open = if t.open.as_ref() == Some(&ssid) { None } else { Some(ssid.clone()) }; cx.notify() }))
                    .child(icon(icons::WIFI, 18.0, t.ink(0.2))).child(self.words(net::name(&s.ssid), "")).child(div().text_size(px(11.0)).text_color(t.faint).child(s.security.title())))
                    .children(open.then(|| self.away_details(s, cx))).into_any_element()
            }).collect();
            out.push(self.card("Saved, out of range", rows).into_any_element());
        }
        out
    }

    fn away_details(&self, s: &Saved, cx: &mut Cx) -> AnyElement {
        let one = s.clone();
        let edit = s.security.locked().then(|| self.button("edit-away", "Edit sign-in", false).on_click(cx.listener(move |t, _: &ClickEvent, w, cx| {
            t.open_form(net::name(&one.ssid), one.ssid.clone(), None, Some(&one), one.security, w, cx);
        })));
        div().w_full().flex().flex_col().children(edit.map(|b| div().pl(px(46.0)).pb(px(8.0)).flex().child(b))).child(self.details(s, None, cx)).into_any_element()
    }

    /// For pictures of the window: a sign-in as it looks for a university.
    #[cfg(feature = "snap")]
    pub fn show_form(&mut self, window: &mut Window, cx: &mut Cx) {
        self.open_form("eduroam".into(), b"eduroam".to_vec(), None, None, Security::Eap, window, cx);
    }
}
