//! Sound, through PipeWire: `pw-dump --monitor` says what there is as it changes, and `wpctl`
//! and `pw-metadata` change it.

use serde_json::Value;
use std::collections::BTreeMap;
use std::io::BufReader;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Audio {
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    /// Programs playing something.
    pub streams: Vec<Stream>,
    pub cards: Vec<Card>,
}

/// Something to play to, or to record from.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: u32,
    pub serial: u64,
    pub node: String,
    pub title: String,
    pub detail: String,
    /// As `wpctl` counts it: the cube root of the samples' factor.
    pub volume: f32,
    pub muted: bool,
    pub default: bool,
    /// Its sockets, when there's a choice (speakers or headphones): index, name, in use.
    pub ports: Vec<(u32, String, bool)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub id: u32,
    pub app: String,
    pub what: String,
    pub volume: f32,
    pub muted: bool,
    /// The output it was sent to, when it doesn't follow the default.
    pub output: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: u32,
    pub name: String,
    /// Index, name, in use.
    pub profiles: Vec<(u32, String, bool)>,
}

type Objects = BTreeMap<u64, Value>;

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

/// The loudest channel, and whether it's muted.
fn volume(props: &Value) -> (f32, bool) {
    let loudest = props["channelVolumes"].as_array().into_iter().flatten().filter_map(Value::as_f64).fold(0.0, f64::max);
    (loudest.cbrt() as f32, props["mute"].as_bool().unwrap_or(false))
}

/// The part of the parameters that has the volume: some nodes list more than one.
fn node_volume(info: &Value) -> (f32, bool) {
    let all = info["params"]["Props"].as_array();
    all.into_iter().flatten().find(|p| p["channelVolumes"].is_array()).map_or((0.0, false), volume)
}

fn merge(objects: &mut Objects, news: Value) {
    for o in news.as_array().into_iter().flatten() {
        let Some(id) = o["id"].as_u64() else { continue };
        // One that's gone comes with nothing in it.
        if o["type"].is_null() || (o["info"].is_null() && o["metadata"].is_null()) {
            objects.remove(&id);
        } else {
            objects.insert(id, o.clone());
        }
    }
}

fn read(objects: &Objects) -> Audio {
    let mut out = Audio::default();
    let kind = |o: &Value, k: &str| o["type"].as_str().is_some_and(|t| t.ends_with(k));
    let default = objects.values().find(|o| kind(o, ":Metadata") && o["props"]["metadata.name"] == "default");
    let entries = || default.into_iter().flat_map(|m| m["metadata"].as_array().into_iter().flatten());
    let chosen = |key: &str| entries().find(|e| e["key"] == key).map(|e| text(&e["value"]["name"])).unwrap_or_default();
    let (sink, source) = (chosen("default.audio.sink"), chosen("default.audio.source"));
    for (id, o) in objects {
        let (id, info) = (*id as u32, &o["info"]);
        let props = &info["props"];
        let class = props["media.class"].as_str().unwrap_or("");
        if kind(o, ":Device") && class == "Audio/Device" {
            let now = info["params"]["Profile"][0]["index"].as_u64();
            let profiles: Vec<_> = info["params"]["EnumProfile"].as_array().into_iter().flatten()
                .filter(|p| p["available"] != "no" || p["index"].as_u64() == now)
                .filter_map(|p| Some((p["index"].as_u64()? as u32, text(&p["description"]), p["index"].as_u64() == now))).collect();
            let name = [&props["device.description"], &props["device.nick"], &props["device.name"]].into_iter().find_map(Value::as_str).unwrap_or("Sound card");
            out.cards.push(Card { id, name: name.into(), profiles });
        }
        if !kind(o, ":Node") {
            continue;
        }
        let serial = number(&props["object.serial"]).unwrap_or(0);
        let (volume, muted) = node_volume(info);
        match class {
            "Audio/Sink" | "Audio/Source" | "Audio/Duplex" | "Audio/Source/Virtual" => {
                let output = class == "Audio/Sink";
                let card = number(&props["device.id"]).and_then(|d| objects.get(&d)).map_or(&Value::Null, |c| &c["info"]);
                let slot = number(&props["card.profile.device"]);
                let mine = |r: &&Value| slot.is_some() && r["devices"].as_array().into_iter().flatten().any(|d| d.as_u64() == slot);
                let routes = |k: &str| card["params"][k].as_array().into_iter().flatten().collect::<Vec<_>>();
                let now = routes("Route").into_iter().find(|r| slot.is_some() && r["device"].as_u64() == slot).cloned();
                // A sound card's own volume and mute are its route's: the node doesn't hear of them.
                let (volume, muted) = now.as_ref().map(|r| &r["props"]).filter(|p| p["channelVolumes"].is_array()).map_or((volume, muted), self::volume);
                let index = now.as_ref().and_then(|r| r["index"].as_u64());
                let mut ports: Vec<_> = routes("EnumRoute").into_iter().filter(mine)
                    .filter(|r| r["available"] != "no" || r["index"].as_u64() == index)
                    .filter_map(|r| Some((r["index"].as_u64()? as u32, text(&r["description"]), r["index"].as_u64() == index))).collect();
                if ports.len() < 2 {
                    ports.clear();
                }
                let node = text(&props["node.name"]);
                let whole = [&props["node.description"], &props["node.nick"], &props["node.name"]].into_iter().find_map(Value::as_str).unwrap_or("").to_string();
                // A headset is known by its name, a sound card by what's plugged into it.
                let bluetooth = props["device.api"] == "bluez5";
                let port = now.map(|r| text(&r["description"])).filter(|p| !p.is_empty() && !bluetooth);
                let (title, detail) = match port {
                    Some(p) => (p, whole),
                    None => (whole, if bluetooth { "Bluetooth".into() } else { String::new() }),
                };
                let default = node == if output { sink.as_str() } else { source.as_str() };
                let d = Device { id, serial, node, title, detail, volume, muted, default, ports };
                if output { out.outputs.push(d) } else { out.inputs.push(d) }
            }
            "Stream/Output/Audio" => {
                let to = entries().find(|e| e["key"] == "target.object" && e["subject"].as_u64() == Some(id as u64)).map(|e| e["value"].clone());
                let app = [&props["application.name"], &props["node.description"], &props["node.name"]].into_iter().find_map(Value::as_str).unwrap_or("A program");
                out.streams.push(Stream { id, app: app.into(), what: text(&props["media.name"]), volume, muted, output: to.as_ref().and_then(number) });
            }
            _ => {}
        }
    }
    // An output is named in the target by its serial, or by the node's name.
    for (s, o) in out.streams.iter_mut().zip(objects.iter().filter(|(_, o)| o["info"]["props"]["media.class"] == "Stream/Output/Audio")) {
        if s.output.is_none() {
            let name = entries().find(|e| e["key"] == "target.object" && e["subject"].as_u64() == Some(*o.0)).map(|e| text(&e["value"]));
            s.output = name.and_then(|n| out.outputs.iter().find(|d| d.node == n)).map(|d| d.serial);
        }
        if !out.outputs.iter().any(|d| Some(d.serial) == s.output) {
            s.output = None;
        }
    }
    out
}

pub enum Change {
    Default(u32),
    Volume(u32, f32),
    Mute(u32, bool),
    Port(u32, u32),
    Profile(u32, u32),
    /// A program to an output's serial; none to follow the default again.
    Move(u32, Option<u64>),
}

impl Change {
    fn command(&self) -> (&'static str, Vec<String>) {
        let words = |w: &[&dyn ToString]| w.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        match self {
            Change::Default(id) => ("wpctl", words(&[&"set-default", id])),
            Change::Volume(id, v) => ("wpctl", words(&[&"set-volume", id, &format!("{v:.3}")])),
            Change::Mute(id, on) => ("wpctl", words(&[&"set-mute", id, &(*on as u8)])),
            Change::Port(id, i) => ("wpctl", words(&[&"set-route", id, i])),
            Change::Profile(id, i) => ("wpctl", words(&[&"set-profile", id, i])),
            Change::Move(id, Some(to)) => ("pw-metadata", words(&[id, &"target.object", to, &"Spa:Id"])),
            // Its entry gone, it follows the default.
            Change::Move(id, None) => ("pw-metadata", words(&[&"-d", id, &"target.object"])),
        }
    }
}

pub enum News {
    Now(Audio),
    Trouble(String),
}

/// Runs a command to its end; what it complained of, if it failed.
pub fn run(program: &str, args: &[String]) -> Result<(), String> {
    match Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("{program}: {}", String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => Err(format!("{program}: {e}")),
    }
}

/// Watches the sound, and does what's sent to the returned end.
pub fn start(news: async_channel::Sender<News>) -> mpsc::Sender<Change> {
    let (tx, rx) = mpsc::channel::<Change>();
    let out = news.clone();
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            // A drag sends many volumes: only each one's last matters.
            let mut all = vec![first];
            all.extend(rx.try_iter());
            for (i, c) in all.iter().enumerate() {
                let later = |id: &u32| all[i + 1..].iter().any(|c| matches!(c, Change::Volume(o, _) if o == id));
                if matches!(c, Change::Volume(id, _) if later(id)) {
                    continue;
                }
                let (program, args) = c.command();
                if let Err(e) = run(program, &args) {
                    let _ = out.send_blocking(News::Trouble(e));
                }
            }
        }
    });
    std::thread::spawn(move || {
        loop {
            match watch(&news) {
                _ if news.is_closed() => return,
                Err(e) => { let _ = news.send_blocking(News::Trouble(e)); }
                // PipeWire was restarted.
                Ok(()) => {}
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    tx
}

fn watch(news: &async_channel::Sender<News>) -> Result<(), String> {
    let mut cmd = Command::new("pw-dump");
    cmd.arg("--monitor").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("pw-dump: {e}"))?;
    let out = BufReader::new(child.stdout.take().expect("piped"));
    let (mut objects, mut last) = (Objects::new(), None);
    for part in serde_json::Deserializer::from_reader(out).into_iter::<Value>() {
        let Ok(part) = part else { break };
        merge(&mut objects, part);
        let now = read(&objects);
        if last.as_ref() != Some(&now) {
            last = Some(now.clone());
            if news.send_blocking(News::Now(now)).is_err() {
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn desk() -> Objects {
        let mut o = Objects::new();
        merge(&mut o, json!([
            {"id": 41, "type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"}, "metadata": [
                {"subject": 0, "key": "default.audio.sink", "value": {"name": "speakers"}},
                {"subject": 76, "key": "target.object", "type": "Spa:Id", "value": 93}]},
            {"id": 67, "type": "PipeWire:Interface:Device", "info": {"props": {"media.class": "Audio/Device", "device.description": "Ryzen"}, "params": {
                "Profile": [{"index": 1}],
                "EnumProfile": [{"index": 0, "description": "Off", "available": "yes"}, {"index": 1, "description": "Duplex", "available": "yes"}, {"index": 2, "description": "HDMI 2", "available": "no"}],
                "EnumRoute": [{"index": 2, "description": "Speakers", "available": "unknown", "devices": [3]}, {"index": 3, "description": "Headphones", "available": "yes", "devices": [3]}],
                "Route": [{"index": 2, "device": 3, "description": "Speakers", "props": {"mute": true, "channelVolumes": [0.125]}}]}}},
            {"id": 47, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Audio/Sink", "node.name": "speakers", "node.description": "Ryzen Analog", "device.id": 67, "card.profile.device": 3, "object.serial": 92}, "params": {"Props": [{"mute": false, "channelVolumes": [1.0, 1.0]}]}}},
            {"id": 53, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Audio/Sink", "node.name": "hdmi", "node.description": "HDMI", "object.serial": 93}, "params": {"Props": [{"mute": true, "channelVolumes": [1.0]}]}}},
            {"id": 76, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Stream/Output/Audio", "application.name": "Brave"}, "params": {"Props": [{"channelVolumes": [1.0]}]}}}
        ]));
        o
    }

    #[test]
    fn reads_devices_ports_and_programs() {
        let a = read(&desk());
        assert_eq!((a.outputs[0].title.as_str(), a.outputs[0].default, a.outputs[0].volume), ("Speakers", true, 0.5));
        assert!(a.outputs[0].muted, "the route knows");
        assert_eq!(a.outputs[0].ports, [(2, "Speakers".into(), true), (3, "Headphones".into(), false)]);
        assert!(a.outputs[1].muted && !a.outputs[1].default && a.outputs[1].ports.is_empty());
        assert_eq!((a.streams[0].app.as_str(), a.streams[0].output), ("Brave", Some(93)));
        assert_eq!(a.cards[0].profiles.len(), 2);
    }

    #[test]
    fn what_is_unplugged_goes() {
        let mut o = desk();
        merge(&mut o, json!([{"id": 53, "info": null}]));
        let a = read(&o);
        assert_eq!(a.outputs.len(), 1);
        assert_eq!(a.streams[0].output, None);
    }
}
