//! Switch sounds: a Mechvibes sound pack played on every key press, the way a mechanical keyboard
//! sounds (silent, tactile, clicky, thocky... whichever pack). Packs live in
//! ~/.local/share/bongobar/sounds/<pack>/ (a config.json and its audio, as Mechvibes has them);
//! none come with bongobar.
//!
//! The keyboard readers (keys.rs) hand each press's key code straight to [`key`], which passes it
//! to the player thread only while sound is on; the bar itself still never learns which key. The
//! player mixes the clips and speaks PulseAudio's native protocol to the sound server
//! (pipewire-pulse), in pure Rust. Its stream opens on the first press and closes after
//! [`IDLE`] without one, so a quiet keyboard costs no audio client and no CPU. The decoded pack
//! is held only while sound is on.

use std::collections::HashMap;
use std::ffi::CString;
use std::io::{BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use pulseaudio::protocol;
use smithay_client_toolkit::reexports::calloop::channel::Sender as LoopSender;

/// The stream closes after this long without a key
const IDLE: Duration = Duration::from_secs(30);
/// Wait this long before trying the sound server again after it failed
const RETRY: Duration = Duration::from_secs(10);
/// The tag of a playback latency query, to know its reply
const LATENCY_TAG: u32 = 100;
/// Clips sounding at once; the oldest stops first
const MAX_VOICES: usize = 24;

/// What the player tells the main loop
pub enum Msg {
    /// The pack is loaded and playing (its name and decoded size in bytes)
    Loaded(String, usize),
    Failed(String),
    /// Packs downloaded (their folders), and those that failed (with why)
    Fetched(Vec<String>, Vec<String>),
}

enum Cmd {
    /// An evdev code, and whether it went down
    Key(u16, bool),
    Volume(u32),
    /// The server wants this many more bytes on the stream of this generation
    Request(u32, u32),
    /// That stream's connection ended
    Gone(u32),
    /// How far behind that stream plays, in µs: the sound card's delay and what is queued
    Latency(u32, u64, u64),
    Quit,
}

static SINK: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);

/// A key went down or came up (an evdev code). Called from the keyboard reader threads.
pub fn key(code: u16, down: bool) {
    if let Ok(s) = SINK.lock()
        && let Some(tx) = s.as_ref()
    {
        let _ = tx.send(Cmd::Key(code, down));
    }
}

/// Loads the pack in `dir` and starts playing it (stopping any other). The result comes back as
/// a [`Msg`].
pub fn start(dir: PathBuf, volume: u32, release: bool, latency: u32, out: LoopSender<Msg>) {
    stop();
    let (tx, rx) = mpsc::channel();
    let me = tx.clone();
    if let Ok(mut s) = SINK.lock() {
        *s = Some(tx);
    }
    let _ = thread::Builder::new().name("bongobar-sound".into()).stack_size(256 * 1024).spawn(move || {
        let pack = Pack::load(&dir);
        // the decoded files are gone: hand their memory back
        trim();
        let pack = match pack {
            Ok(p) => p,
            Err(e) => {
                let _ = out.send(Msg::Failed(e));
                return;
            }
        };
        let _ = out.send(Msg::Loaded(pack.name.clone(), pack.bytes()));
        run(pack, volume, release, latency, rx, me);
        trim();
    });
}

/// Gives freed heap back to the system. glibc keeps what a thread freed in that thread's arena
/// otherwise, so a decoded pack would stay resident after it is dropped.
fn trim() {
    // SAFETY: malloc_trim only releases free memory; it has no preconditions
    unsafe {
        libc::malloc_trim(0);
    }
}

pub fn stop() {
    if let Ok(mut s) = SINK.lock()
        && let Some(tx) = s.take()
    {
        let _ = tx.send(Cmd::Quit);
    }
}

pub fn set_volume(volume: u32) {
    if let Ok(s) = SINK.lock()
        && let Some(tx) = s.as_ref()
    {
        let _ = tx.send(Cmd::Volume(volume));
    }
}

// ---- where packs live, and whether sound was on ----

pub fn sounds_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"))
        .join("bongobar/sounds")
}

/// The packs installed: directory names under [`sounds_dir`] that hold a config.json, sorted
pub fn packs() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(sounds_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("config.json").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    out.sort();
    out
}

/// The pack's directory: the one named, or the first installed when `name` is empty
pub fn find(name: &str) -> Result<PathBuf, String> {
    let dir = sounds_dir();
    if name.is_empty() {
        return packs().first().map(|p| dir.join(p)).ok_or_else(|| {
            format!("No sound pack in {}: put a Mechvibes pack (a folder with config.json) there", dir.display())
        });
    }
    let p = dir.join(name);
    if p.join("config.json").is_file() { Ok(p) } else { Err(format!("No sound pack \"{name}\" in {}", dir.display())) }
}

fn state_path() -> PathBuf {
    crate::critters::state_dir().join("bongobar/sounds.json")
}

/// What was left: whether sound was on, and the pack picked from the menu
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct State {
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
}

pub fn load_state() -> State {
    std::fs::read_to_string(state_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_state(st: &State) {
    let p = state_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(t) = serde_json::to_string(st) {
        let _ = std::fs::write(p, t + "\n");
    }
}

// ---- packs ----

/// A decoded pack: mono 16-bit clips at one rate, and which clip each key plays going down and
/// coming up (by evdev code)
pub struct Pack {
    pub name: String,
    pub rate: u32,
    clips: Vec<Vec<i16>>,
    press: HashMap<u16, usize>,
    release: HashMap<u16, usize>,
    /// The letter keys the pack defines, standing in for keys it leaves out
    common: Vec<u16>,
}

fn is_letter(evdev: u16) -> bool {
    matches!(evdev, 16..=25 | 30..=38 | 44..=50)
}

/// One key's sound in the pack: a file and its press (and maybe release) segments, in ms. An end
/// of None runs to the end of the file.
struct Def {
    key: u16,
    file: String,
    segs: Vec<(f64, Option<f64>)>,
}

/// The defines of a classic (v1) pack: libuiohook codes to [start, length] in `sound`, or to a
/// file each
fn defs_v1(v: &serde_json::Value) -> Result<Vec<Def>, String> {
    let defines = v.get("defines").and_then(|d| d.as_object()).ok_or("the pack's config.json has no \"defines\"")?;
    let sound = v.get("sound").and_then(|s| s.as_str());
    let mut out = Vec::new();
    for (k, d) in defines {
        let Some(key) = k.parse::<u16>().ok().and_then(evdev_from_v1) else { continue };
        match d {
            serde_json::Value::Array(a) if a.len() >= 2 => {
                let (Some(start), Some(len)) = (a[0].as_f64(), a[1].as_f64()) else { continue };
                let file = sound.ok_or("the pack's config.json has no \"sound\" file")?;
                out.push(Def { key, file: file.into(), segs: vec![(start, Some(start + len))] });
            }
            serde_json::Value::String(f) if !f.is_empty() => out.push(Def { key, file: f.clone(), segs: vec![(0.0, None)] }),
            _ => {}
        }
    }
    Ok(out)
}

/// The definitions of a v2 (MechvibesDX) pack: key names to [[start, end] press, [start, end]
/// release] in `audio_file`, or in a file of the key's own
fn defs_v2(v: &serde_json::Value) -> Result<Vec<Def>, String> {
    let defs = v
        .get("definitions")
        .or_else(|| v.get("defs"))
        .and_then(|d| d.as_object())
        .ok_or("the pack's config.json has no \"definitions\"")?;
    let main = v.get("audio_file").and_then(|s| s.as_str()).filter(|s| !s.is_empty());
    let mut out = Vec::new();
    for (name, d) in defs {
        let Some(key) = evdev_from_name(name) else { continue };
        let file = match d.get("audio_file").and_then(|f| f.as_str()).filter(|f| !f.is_empty()).or(main) {
            Some(f) => f.to_owned(),
            None => return Err(format!("the pack gives no audio file for {name}")),
        };
        let segs: Vec<(f64, Option<f64>)> = match d.get("timing").and_then(|t| t.as_array()) {
            Some(t) => t
                .iter()
                .filter_map(|p| {
                    let p = p.as_array()?;
                    Some((p.first()?.as_f64()?, Some(p.get(1)?.as_f64()?)))
                })
                .collect(),
            // a key of its own file, untimed, plays all of it
            None if d.get("audio_file").is_some() => vec![(0.0, None)],
            None => continue,
        };
        // more than press and release plays nothing, as in Mechvibes
        if (1..=2).contains(&segs.len()) {
            out.push(Def { key, file, segs });
        }
    }
    Ok(out)
}

/// A file name a pack may use: inside its folder
fn safe_file(f: &str) -> bool {
    !f.is_empty() && !f.starts_with('/') && !f.split(['/', '\\']).any(|c| c == "..")
}

impl Pack {
    pub fn load(dir: &Path) -> Result<Pack, String> {
        let cfg = dir.join("config.json");
        let text = std::fs::read_to_string(&cfg).map_err(|e| format!("{}: {e}", cfg.display()))?;
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", cfg.display()))?;
        let name = pack_name(&v, dir);
        let mut defs = if v.get("defines").is_some() { defs_v1(&v)? } else { defs_v2(&v)? };
        defs.sort_by_key(|d| d.key);
        if let Some(d) = defs.iter().find(|d| !safe_file(&d.file)) {
            return Err(format!("the pack names a file outside its folder: {}", d.file));
        }

        // each file decoded once, at the first file's rate; the clips are cut from them
        let mut files: HashMap<&str, Vec<i16>> = HashMap::new();
        let mut rate = 0;
        for d in &defs {
            if files.contains_key(d.file.as_str()) {
                continue;
            }
            let (r, s) = decode(&dir.join(&d.file))?;
            if rate == 0 {
                rate = r;
            }
            files.insert(&d.file, if r == rate { s } else { resample(&s, r, rate) });
        }

        let mut clips: Vec<Vec<i16>> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        let (mut press, mut release) = (HashMap::new(), HashMap::new());
        for d in &defs {
            let all = &files[d.file.as_str()];
            let at = |ms: f64| ((ms.max(0.0) * rate as f64 / 1000.0) as usize).min(all.len());
            for (i, &(start, end)) in d.segs.iter().enumerate() {
                let id = format!("{}@{start}-{end:?}", d.file);
                let c = match seen.get(&id) {
                    Some(&c) => c,
                    None => {
                        let (a, b) = (at(start), end.map_or(all.len(), at));
                        if b <= a {
                            continue;
                        }
                        seen.insert(id, clips.len());
                        clips.push(all[a..b].to_vec());
                        clips.len() - 1
                    }
                };
                if i == 0 { press.insert(d.key, c) } else { release.insert(d.key, c) };
            }
        }
        if press.is_empty() {
            return Err(format!("the pack \"{name}\" has no keyboard sounds"));
        }
        let mut common: Vec<u16> = press.keys().copied().filter(|&k| is_letter(k)).collect();
        if common.is_empty() {
            common = press.keys().copied().collect();
        }
        common.sort();
        Ok(Pack { name, rate, clips, press, release, common })
    }

    /// The clip a key plays going down or coming up: its own, or else a letter's chosen by the
    /// code, so each key keeps one sound. None when the pack has no release sounds.
    pub fn clip_for(&self, evdev: u16, down: bool) -> Option<usize> {
        let map = if down { &self.press } else { &self.release };
        if map.is_empty() {
            return None;
        }
        map.get(&evdev).or_else(|| map.get(&self.common[evdev as usize % self.common.len()])).copied()
    }

    pub fn has_release(&self) -> bool {
        !self.release.is_empty()
    }

    /// Memory the clips take
    pub fn bytes(&self) -> usize {
        self.clips.iter().map(|c| c.len() * 2).sum()
    }
}

/// The name a pack shows: its config's `name`, else its folder's
fn pack_name(v: &serde_json::Value, dir: &Path) -> String {
    v.get("name")
        .and_then(|n| n.as_str())
        .filter(|n| !n.trim().is_empty())
        .map(|n| n.trim().to_owned())
        .unwrap_or_else(|| dir.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

/// The installed packs with the names they show, sorted by name: (folder, name)
pub fn pack_names() -> Vec<(String, String)> {
    let dir = sounds_dir();
    let mut out: Vec<(String, String)> = packs()
        .into_iter()
        .map(|p| {
            let v = std::fs::read_to_string(dir.join(&p).join("config.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .unwrap_or_default();
            let name = pack_name(&v, &dir.join(&p));
            (p, name)
        })
        .collect();
    out.sort_by_key(|p| p.1.to_lowercase());
    out
}

/// Classic packs name keys by libuiohook's codes: XT scan codes, which are evdev's for the main
/// block, and 0x0Exx / 0xE0xx for the extended keys.
const V1_EXTENDED: [(u16, u16); 19] = [
    (3612, 96),   // keypad Enter
    (3613, 97),   // right Ctrl
    (3637, 98),   // keypad /
    (3639, 99),   // Print Screen
    (3640, 100),  // right Alt
    (3655, 102),  // Home
    (57416, 103), // Up
    (3657, 104),  // Page Up
    (57419, 105), // Left
    (57421, 106), // Right
    (3663, 107),  // End
    (57424, 108), // Down
    (3665, 109),  // Page Down
    (3666, 110),  // Insert
    (3667, 111),  // Delete
    (3653, 119),  // Pause
    (3675, 125),  // left Super
    (3676, 126),  // right Super
    (3677, 127),  // Menu
];

fn evdev_from_v1(code: u16) -> Option<u16> {
    match code {
        1..=88 => Some(code),
        _ => V1_EXTENDED.iter().find(|&&(c, _)| c == code).map(|&(_, e)| e),
    }
}

/// v2 packs name keys as the web's KeyboardEvent.code does
pub fn evdev_from_name(name: &str) -> Option<u16> {
    const ROW: [(&str, u16); 4] = [("QWERTYUIOP", 16), ("ASDFGHJKL", 30), ("ZXCVBNM", 44), ("1234567890", 2)];
    if let Some(l) = name.strip_prefix("Key").filter(|l| l.len() == 1) {
        return ROW[..3].iter().find_map(|(r, first)| r.find(l).map(|i| first + i as u16));
    }
    if let Some(d) = name.strip_prefix("Digit").filter(|d| d.len() == 1) {
        return ROW[3].0.find(d).map(|i| 2 + i as u16);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return match n {
            1..=10 => Some(58 + n),
            11 | 12 => Some(76 + n),
            _ => None,
        };
    }
    Some(match name {
        "Escape" => 1,
        "Minus" => 12,
        "Equal" => 13,
        "Backspace" => 14,
        "Tab" => 15,
        "BracketLeft" => 26,
        "BracketRight" => 27,
        "Enter" => 28,
        "ControlLeft" => 29,
        "Semicolon" => 39,
        "Quote" => 40,
        "Backquote" => 41,
        "ShiftLeft" => 42,
        "Backslash" => 43,
        "Comma" => 51,
        "Period" => 52,
        "Slash" => 53,
        "ShiftRight" => 54,
        "NumpadMultiply" => 55,
        "AltLeft" => 56,
        "Space" => 57,
        "CapsLock" => 58,
        "NumLock" => 69,
        "ScrollLock" => 70,
        "Numpad7" => 71,
        "Numpad8" => 72,
        "Numpad9" => 73,
        "NumpadSubtract" => 74,
        "Numpad4" => 75,
        "Numpad5" => 76,
        "Numpad6" => 77,
        "NumpadAdd" => 78,
        "Numpad1" => 79,
        "Numpad2" => 80,
        "Numpad3" => 81,
        "Numpad0" => 82,
        "NumpadDecimal" => 83,
        "IntlBackslash" => 86,
        "NumpadEnter" => 96,
        "ControlRight" => 97,
        "NumpadDivide" => 98,
        "PrintScreen" => 99,
        "AltRight" => 100,
        "Home" => 102,
        "ArrowUp" => 103,
        "PageUp" => 104,
        "ArrowLeft" => 105,
        "ArrowRight" => 106,
        "End" => 107,
        "ArrowDown" => 108,
        "PageDown" => 109,
        "Insert" => 110,
        "Delete" => 111,
        "Pause" => 119,
        "MetaLeft" => 125,
        "MetaRight" => 126,
        "ContextMenu" => 127,
        _ => return None,
    })
}

/// An audio file as mono 16-bit samples, and its rate
fn decode(path: &Path) -> Result<(u32, Vec<i16>), String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let what = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| what(&e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| what(&e))?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| what(&"no audio in it"))?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| what(&"no audio in it"))?;
    let mut decoder =
        symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(|e| what(&e))?;
    let id = track.id;
    let (mut rate, mut out, mut buf) = (0, Vec::new(), Vec::<i16>::new());
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(Error::ResetRequired) => break,
            Err(Error::IoError(_)) => break,
            Err(e) => return Err(what(&e)),
        };
        if packet.track_id != id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(a) => a,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(what(&e)),
        };
        rate = audio.spec().rate();
        let ch = audio.spec().channels().count().max(1);
        buf.resize(audio.samples_interleaved(), 0);
        audio.copy_to_slice_interleaved(&mut buf[..]);
        // mono: the channels' average
        out.extend(buf.chunks(ch).map(|f| (f.iter().map(|&s| s as i32).sum::<i32>() / ch as i32) as i16));
    }
    if rate == 0 || out.is_empty() {
        return Err(what(&"no audio in it"));
    }
    Ok((rate, out))
}

/// Linear resampling, for a pack whose files differ in rate
fn resample(s: &[i16], from: u32, to: u32) -> Vec<i16> {
    let n = (s.len() as u64 * to as u64 / from as u64) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * from as f64 / to as f64;
            let (j, f) = (x as usize, x.fract());
            let a = s[j.min(s.len() - 1)] as f64;
            let b = s[(j + 1).min(s.len() - 1)] as f64;
            (a + (b - a) * f) as i16
        })
        .collect()
}

// ---- mixing ----

struct Mixer {
    /// (clip, next sample)
    voices: Vec<(usize, usize)>,
    volume: i32,
}

impl Mixer {
    fn new(volume: u32) -> Self {
        Mixer { voices: Vec::new(), volume: volume.min(100) as i32 }
    }

    fn play(&mut self, clip: usize) {
        if self.voices.len() >= MAX_VOICES {
            self.voices.remove(0);
        }
        self.voices.push((clip, 0));
    }

    /// Fills `out` with the voices summed, at the volume; those that finish are dropped
    fn fill(&mut self, pack: &Pack, out: &mut [i16]) {
        let mut acc = vec![0i32; out.len()];
        self.voices.retain_mut(|(c, pos)| {
            let clip = &pack.clips[*c];
            let n = (clip.len() - *pos).min(out.len());
            for (a, &s) in acc.iter_mut().zip(&clip[*pos..*pos + n]) {
                *a += s as i32;
            }
            *pos += n;
            *pos < clip.len()
        });
        for (o, a) in out.iter_mut().zip(acc) {
            *o = (a * self.volume / 100).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        }
    }
}

// ---- the sound server ----

/// A playback stream; closing it ends the connection, and with it the reader thread
struct Stream {
    sock: UnixStream,
    channel: u32,
    version: u16,
}

impl Stream {
    /// Asks how far behind the stream plays; the answer comes as [`Cmd::Latency`]
    fn ask_latency(&mut self) {
        let q = protocol::Command::GetPlaybackLatency(protocol::LatencyParams { channel: self.channel, now: std::time::SystemTime::now() });
        let _ = protocol::write_command_message(&mut self.sock, LATENCY_TAG, &q, self.version);
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.sock.shutdown(Shutdown::Both);
    }
}

fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Connects, opens a mono stream at `rate` keeping `target_ms` of audio queued at the server (the
/// delay from a key to its sound, on top of the sound card's), and starts a thread passing the
/// server's requests on as [`Cmd::Request`]. Returns the stream and the bytes to send at once.
fn open(rate: u32, target_ms: u32, generation: u32, tx: Sender<Cmd>) -> Result<(Stream, u32), String> {
    let path = pulseaudio::socket_path_from_env().ok_or("no PulseAudio socket")?;
    let sock = UnixStream::connect(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut w = sock.try_clone().map_err(io)?;
    let mut r = BufReader::new(sock.try_clone().map_err(io)?);

    let cookie = pulseaudio::cookie_path_from_env().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let auth = protocol::AuthParams { version: protocol::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie };
    protocol::write_command_message(&mut w, 0, &protocol::Command::Auth(auth), protocol::MAX_VERSION).map_err(io)?;
    let (_, reply) = protocol::read_reply_message::<protocol::AuthReply>(&mut r, protocol::MAX_VERSION).map_err(io)?;
    let version = protocol::MAX_VERSION.min(reply.version);

    let mut props = protocol::Props::new();
    props.set(protocol::Prop::ApplicationName, CString::new("bongobar").unwrap());
    protocol::write_command_message(&mut w, 1, &protocol::Command::SetClientName(props), version).map_err(io)?;
    protocol::read_reply_message::<protocol::SetClientNameReply>(&mut r, version).map_err(io)?;

    let bytes = |ms: u32| (rate * 2 * ms / 1000).max(2) & !1;
    let mut props = protocol::Props::new();
    props.set(protocol::Prop::MediaName, CString::new("Switch sounds").unwrap());
    props.set(protocol::Prop::MediaRole, CString::new("event").unwrap());
    let params = protocol::PlaybackStreamParams {
        sample_spec: protocol::SampleSpec { format: protocol::SampleFormat::S16Le, channels: 1, sample_rate: rate },
        channel_map: protocol::ChannelMap::mono(),
        sink_name: Some(protocol::DEFAULT_SINK.to_owned()),
        buffer_attr: protocol::stream::BufferAttr {
            target_length: bytes(target_ms),
            minimum_request_length: bytes((target_ms / 4).clamp(1, 5)),
            ..Default::default()
        },
        flags: protocol::stream::StreamFlags { adjust_latency: true, ..Default::default() },
        props,
        ..Default::default()
    };
    protocol::write_command_message(&mut w, 2, &protocol::Command::CreatePlaybackStream(params), version).map_err(io)?;
    let (_, info) = protocol::read_reply_message::<protocol::CreatePlaybackStreamReply>(&mut r, version).map_err(io)?;
    let channel = info.channel;

    thread::Builder::new()
        .name("bongobar-pulse".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            loop {
                match protocol::read_command_message(&mut r, version) {
                    Ok((_, protocol::Command::Request(q))) if q.channel == channel => {
                        if tx.send(Cmd::Request(generation, q.length)).is_err() {
                            return;
                        }
                    }
                    Ok((LATENCY_TAG, protocol::Command::Reply)) => {
                        let Ok(l) = protocol::TagStructReader::new(&mut r, version).read::<protocol::PlaybackLatency>() else { continue };
                        let queued = (l.write_offset - l.read_offset).max(0) as u64 * 1_000_000 / (rate as u64 * 2);
                        let _ = tx.send(Cmd::Latency(generation, l.sink_usec, queued));
                    }
                    Ok((_, protocol::Command::Error(e))) => {
                        eprintln!("bongobar: sound server: {e:?}");
                    }
                    Ok(_) => {}
                    Err(_) => {
                        let _ = tx.send(Cmd::Gone(generation));
                        return;
                    }
                }
            }
        })
        .map_err(io)?;
    Ok((Stream { sock: w, channel, version }, info.requested_bytes))
}

fn send(s: &mut Stream, mixer: &mut Mixer, pack: &Pack, bytes: u32, buf: &mut Vec<i16>) -> bool {
    buf.resize(bytes as usize / 2, 0);
    mixer.fill(pack, buf);
    let raw: Vec<u8> = buf.iter().flat_map(|s| s.to_le_bytes()).collect();
    protocol::write_memblock(&mut s.sock, s.channel, &raw, 0).is_ok() && s.sock.flush().is_ok()
}

fn run(pack: Pack, volume: u32, release: bool, latency: u32, rx: Receiver<Cmd>, tx: Sender<Cmd>) {
    let mut mixer = Mixer::new(volume);
    let mut stream: Option<Stream> = None;
    let mut generation = 0u32;
    let mut failed_at: Option<Instant> = None;
    let mut buf = Vec::new();
    let mut requests = 0u32;
    loop {
        let cmd = if stream.is_some() { rx.recv_timeout(IDLE) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        match cmd {
            Ok(Cmd::Key(code, down)) => {
                if !down && !release {
                    continue;
                }
                let Some(clip) = pack.clip_for(code, down) else { continue };
                mixer.play(clip);
                // a release alone doesn't wake the sound server
                if down && stream.is_none() && failed_at.is_none_or(|t| t.elapsed() > RETRY) {
                    generation = generation.wrapping_add(1);
                    requests = 0;
                    match open(pack.rate, latency, generation, tx.clone()) {
                        Ok((mut s, first)) => {
                            failed_at = None;
                            if send(&mut s, &mut mixer, &pack, first, &mut buf) {
                                stream = Some(s);
                            }
                        }
                        Err(e) => {
                            if failed_at.is_none() {
                                eprintln!("bongobar: no sound ({e})");
                            }
                            failed_at = Some(Instant::now());
                        }
                    }
                }
            }
            Ok(Cmd::Request(g, bytes)) if g == generation => {
                if let Some(s) = stream.as_mut() {
                    if !send(s, &mut mixer, &pack, bytes, &mut buf) {
                        stream = None;
                    } else {
                        // once it has settled, see what the delay came to (logged, once a stream)
                        requests += 1;
                        if requests == 200 {
                            s.ask_latency();
                        }
                    }
                }
            }
            Ok(Cmd::Latency(g, sink, queued)) if g == generation => {
                eprintln!(
                    "bongobar: switch sounds: {:.1} ms from key to speaker ({:.1} ms queued, {:.1} ms in the sound card)",
                    (sink + queued) as f64 / 1000.0,
                    queued as f64 / 1000.0,
                    sink as f64 / 1000.0
                );
            }
            Ok(Cmd::Latency(..)) => {}
            Ok(Cmd::Gone(g)) if g == generation => stream = None,
            Ok(Cmd::Request(..) | Cmd::Gone(_)) => {}
            Ok(Cmd::Volume(v)) => mixer.volume = v.min(100) as i32,
            Err(RecvTimeoutError::Timeout) => {
                stream = None;
                mixer.voices.clear();
            }
            Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

// ---- offline, for checking a pack without a sound card ----

/// The evdev key that types `c` (a US layout), if any
fn evdev_for(c: char) -> Option<u16> {
    const ROWS: [(&str, u16); 4] = [("1234567890-=", 2), ("qwertyuiop[]", 16), ("asdfghjkl;'`", 30), ("zxcvbnm,./", 44)];
    let c = c.to_ascii_lowercase();
    match c {
        ' ' => Some(57),
        '\n' => Some(28),
        '\t' => Some(15),
        '\\' => Some(43),
        _ => ROWS.iter().find_map(|(row, first)| row.find(c).map(|i| first + i as u16)),
    }
}

/// Mixes `text` typed at 120 words a minute with the pack in `dir` into a mono 16-bit WAV file
pub fn render_test(dir: &Path, out: &Path, text: &str, volume: u32) -> Result<String, String> {
    let pack = Pack::load(dir)?;
    let gap = pack.rate as usize * 60 / (120 * 5); // 120 words a minute
    let mut mixer = Mixer::new(volume);
    let mut samples: Vec<i16> = Vec::new();
    // each key held half the gap: down, then up
    let mut chunk = vec![0i16; gap / 2];
    for c in text.chars() {
        let code = evdev_for(c);
        for down in [true, false] {
            if let Some(c) = code.and_then(|k| pack.clip_for(k, down)) {
                mixer.play(c);
            }
            mixer.fill(&pack, &mut chunk);
            samples.extend_from_slice(&chunk);
        }
    }
    while !mixer.voices.is_empty() {
        mixer.fill(&pack, &mut chunk);
        samples.extend_from_slice(&chunk);
    }
    write_wav(out, pack.rate, &samples).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(format!(
        "{}: {} clips{}, {} Hz, {:.1} MB decoded; wrote {:.2} s to {}",
        pack.name,
        pack.clips.len(),
        if pack.has_release() { " with key-up sounds" } else { "" },
        pack.rate,
        pack.bytes() as f64 / 1e6,
        samples.len() as f64 / pack.rate as f64,
        out.display()
    ))
}

fn write_wav(path: &Path, rate: u32, s: &[i16]) -> std::io::Result<()> {
    let data = (s.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for v in s {
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bongobar-sound-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A WAV of `n` samples counting up from `from`
    fn ramp(path: &Path, rate: u32, from: i16, n: usize) {
        let s: Vec<i16> = (0..n).map(|i| from + i as i16).collect();
        write_wav(path, rate, &s).unwrap();
    }

    #[test]
    fn single_file_pack_slices_its_clips() {
        let d = tmp("single");
        ramp(&d.join("sound.wav"), 1000, 0, 1000);
        std::fs::write(
            d.join("config.json"),
            r#"{"name":"Test","key_define_type":"single","sound":"sound.wav",
                "defines":{"30":[100,50],"57":[500,200],"28":null,"31":[100,50]}}"#,
        )
        .unwrap();
        let p = Pack::load(&d).unwrap();
        assert_eq!((p.name.as_str(), p.rate, p.clips.len()), ("Test", 1000, 2), "same range shares one clip");
        let a = &p.clips[p.clip_for(30, true).unwrap()];
        assert_eq!((a.len(), a[0]), (50, 100));
        assert_eq!(p.clip_for(30, true), p.clip_for(31, true));
        assert_eq!(p.clips[p.clip_for(57, true).unwrap()][0], 500);
        // Enter is null: it gets a letter's sound
        assert_eq!(p.clip_for(28, true), p.clip_for(30, true));
        // classic packs have no release sounds
        assert_eq!(p.clip_for(30, false), None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn multi_file_pack_and_rates() {
        let d = tmp("multi");
        ramp(&d.join("a.wav"), 1000, 7, 40);
        ramp(&d.join("b.wav"), 2000, 0, 80);
        std::fs::write(d.join("config.json"), r#"{"key_define_type":"multi","defines":{"16":"a.wav","3675":"b.wav"}}"#).unwrap();
        let p = Pack::load(&d).unwrap();
        assert_eq!(p.rate, 1000);
        assert_eq!(p.clips[p.clip_for(16, true).unwrap()][0], 7);
        // left Super, evdev 125, is 3675 to Mechvibes; its 2 kHz file comes out at 1 kHz
        assert_eq!(p.clips[p.clip_for(125, true).unwrap()].len(), 40);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn broken_packs_say_why() {
        let d = tmp("broken");
        std::fs::write(d.join("config.json"), r#"{"defines":{"30":[0,10]}}"#).unwrap();
        assert!(Pack::load(&d).err().unwrap().contains("\"sound\""));
        std::fs::write(d.join("config.json"), r#"{"defines":{}}"#).unwrap();
        assert!(Pack::load(&d).err().unwrap().contains("no keyboard sounds"));
        // a mouse pack has nothing for the keyboard
        std::fs::write(d.join("config.json"), r#"{"name":"m","audio_file":"a.wav","definitions":{"MouseLeft":{"timing":[[0,10]]}}}"#).unwrap();
        assert!(Pack::load(&d).err().unwrap().contains("no keyboard sounds"));
        std::fs::write(d.join("config.json"), r#"{"name":"m","audio_file":"../x.wav","definitions":{"KeyA":{"timing":[[0,10]]}}}"#).unwrap();
        assert!(Pack::load(&d).err().unwrap().contains("outside"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn v2_pack_has_press_and_release() {
        let d = tmp("v2");
        ramp(&d.join("sound.wav"), 1000, 0, 1000);
        ramp(&d.join("own.wav"), 1000, 900, 30);
        std::fs::write(
            d.join("config.json"),
            r#"{"config_version":"2","name":"V2","definition_method":"single","audio_file":"sound.wav",
                "definitions":{"KeyA":{"timing":[[100,150],[150,220]]},"Space":{"timing":[[500,600]]},
                "Enter":{"audio_file":"own.wav"},"KeyQ":{"timing":[[0,1],[1,2],[2,3]]},"MouseLeft":{"timing":[[0,5]]}}}"#,
        )
        .unwrap();
        let p = Pack::load(&d).unwrap();
        let down = &p.clips[p.clip_for(30, true).unwrap()];
        let up = &p.clips[p.clip_for(30, false).unwrap()];
        assert_eq!((down.len(), down[0], up.len(), up[0]), (50, 100, 70, 150));
        assert_eq!(p.clips[p.clip_for(57, true).unwrap()].len(), 100);
        // Space has no release of its own: it borrows a letter's
        assert_eq!(p.clip_for(57, false), p.clip_for(30, false));
        // a key of its own file, untimed, plays all of it
        assert_eq!(p.clips[p.clip_for(28, true).unwrap()], (900..930).collect::<Vec<i16>>());
        // three segments play nothing of their own; Q falls back to A
        assert_eq!(p.clip_for(16, true), p.clip_for(30, true));
        assert!(p.has_release());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn key_names_map_to_evdev() {
        for (name, code) in [
            ("KeyA", 30), ("KeyQ", 16), ("KeyM", 50), ("Digit1", 2), ("Digit0", 11), ("F1", 59), ("F10", 68),
            ("F11", 87), ("F12", 88), ("Space", 57), ("ArrowUp", 103), ("ControlRight", 97), ("NumpadEnter", 96),
            ("MetaLeft", 125), ("Delete", 111),
        ] {
            assert_eq!(evdev_from_name(name), Some(code), "{name}");
        }
        assert_eq!(evdev_from_name("MouseLeft"), None);
        assert_eq!(evdev_from_name("F13"), None);
        assert_eq!(evdev_from_v1(57416), Some(103));
        assert_eq!(evdev_from_v1(3613), Some(97));
        assert_eq!(evdev_from_v1(30), Some(30));
        assert_eq!(evdev_for('a'), Some(30));
        assert_eq!(evdev_for('M'), Some(50));
        assert_eq!(evdev_for(' '), Some(57));
    }

    /// Opens real streams on the sound server, feeds them silence, and prints the delay from a
    /// key to the speaker for a few latency settings:
    /// `cargo test --release live_latency -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore]
    fn live_latency() {
        let rate = 48000;
        let pack = Pack { name: String::new(), rate, clips: vec![vec![0; 10]], press: HashMap::new(), release: HashMap::new(), common: vec![0] };
        for target in [50, 20, 10, 5, 2] {
            let (tx, rx) = mpsc::channel();
            let (mut s, first) = open(rate, target, 1, tx).expect("open a stream");
            let (mut m, mut buf) = (Mixer::new(0), Vec::new());
            assert!(send(&mut s, &mut m, &pack, first, &mut buf));
            let t = Instant::now();
            let (mut requests, mut asked, mut got) = (0, false, Vec::new());
            while t.elapsed() < Duration::from_millis(1500) {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(Cmd::Request(1, b)) => {
                        requests += 1;
                        assert!(send(&mut s, &mut m, &pack, b, &mut buf));
                    }
                    Ok(Cmd::Latency(1, sink, queued)) => {
                        got.push((sink + queued, queued, sink));
                        asked = false;
                    }
                    _ => {}
                }
                // ask now and then, once settled
                if t.elapsed() > Duration::from_millis(500) && !asked {
                    s.ask_latency();
                    asked = true;
                }
            }
            got.sort();
            let (total, queued, sink) = got.get(got.len() / 2).copied().unwrap_or_default();
            eprintln!(
                "latency {target:>2} ms: key to speaker {:5.1} ms ({:4.1} queued + {:4.1} sound card), {:4} requests/s",
                total as f64 / 1000.0,
                queued as f64 / 1000.0,
                sink as f64 / 1000.0,
                requests as f64 / 1.5
            );
        }
    }

    /// Opens a real stream on the sound server and feeds it silence for half a second:
    /// `cargo test --release live_stream -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_stream_sends_silence() {
        let (tx, rx) = mpsc::channel();
        let rate = 48000;
        let (mut s, first) = open(rate, 20, 1, tx).expect("open a stream");
        let pack = Pack { name: String::new(), rate, clips: vec![vec![0; 10]], press: HashMap::new(), release: HashMap::new(), common: vec![0] };
        let mut m = Mixer::new(0);
        let mut buf = Vec::new();
        assert!(send(&mut s, &mut m, &pack, first, &mut buf));
        let (t, mut requests, mut bytes) = (Instant::now(), 0, first);
        while t.elapsed() < Duration::from_millis(500) {
            if let Ok(Cmd::Request(1, b)) = rx.recv_timeout(Duration::from_millis(100)) {
                requests += 1;
                bytes += b;
                assert!(send(&mut s, &mut m, &pack, b, &mut buf));
            }
        }
        eprintln!(
            "first {first} bytes ({:.1} ms), {requests} requests, {:.0} ms of audio sent in {:.0} ms",
            first as f64 / (rate as f64 * 2.0) * 1000.0,
            bytes as f64 / (rate as f64 * 2.0) * 1000.0,
            t.elapsed().as_secs_f64() * 1000.0
        );
        assert!(requests > 5);
        drop(s);
        // the connection's end reaches the reader thread
        assert!(matches!(rx.recv_timeout(Duration::from_secs(1)), Ok(Cmd::Gone(1)) | Ok(Cmd::Request(..))));
    }

    #[test]
    fn mixer_sums_saturates_and_scales() {
        let pack = Pack {
            name: String::new(),
            rate: 1000,
            clips: vec![vec![30000; 4], vec![-100; 2]],
            press: HashMap::new(),
            release: HashMap::new(),
            common: vec![0],
        };
        let mut m = Mixer::new(100);
        m.play(0);
        m.play(0);
        m.play(1);
        let mut out = [0i16; 3];
        m.fill(&pack, &mut out);
        assert_eq!(out, [i16::MAX, i16::MAX, i16::MAX]);
        assert_eq!(m.voices.len(), 2, "the short clip finished");
        m.volume = 50;
        let mut out = [0i16; 3];
        m.fill(&pack, &mut out);
        assert_eq!(out, [30000, 0, 0]);
        assert!(m.voices.is_empty());
    }
}
