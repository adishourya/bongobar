//! Fetching sound packs: the ones `[sounds] download` lists and that aren't installed yet are
//! downloaded into ~/.local/share/bongobar/sounds/ on a thread of their own, with curl (and unzip
//! for a zip). "all" or a name is one of Mechvibes' bundled keyboard packs, read from its MIT
//! repository at a fixed commit, so a change of format upstream can't break them; anything
//! starting with https:// is a zip of a pack.
//!
//! A download goes into a hidden folder first and is renamed into place once complete, so a pack
//! is never seen half there. A pack from a zip keeps its URL in `.source`, to know it's there.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use smithay_client_toolkit::reexports::calloop::channel::Sender as LoopSender;

use crate::sound::{self, Msg};

const REPO: &str =
    "https://raw.githubusercontent.com/hainguyents13/mechvibes/7074575c7af03f9ea644e8fee3cdbd564b453a0f/soundpacks/keyboard";

/// Mechvibes' bundled keyboard packs, as their folders are named
pub const BUNDLED: [&str; 11] = [
    "cherrymx-black-abs",
    "cherrymx-black-pbt",
    "cherrymx-blue-abs",
    "cherrymx-blue-pbt",
    "cherrymx-brown-abs",
    "cherrymx-brown-pbt",
    "cherrymx-red-abs",
    "eg-crystal-purple",
    "eg-oreo",
    "eg-oreo-classic",
    "topre-purple-hybrid-pbt",
];

#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    Bundled(&'static str),
    Url(String),
}

/// What a download list asks for; an entry that is neither a bundled name nor a URL is an error
pub fn wanted(list: &[String]) -> Result<Vec<Want>, String> {
    let mut out = Vec::new();
    let mut add = |w: Want| {
        if !out.contains(&w) {
            out.push(w);
        }
    };
    for item in list {
        let item = item.trim();
        if item == "all" {
            BUNDLED.iter().for_each(|b| add(Want::Bundled(b)));
        } else if let Some(b) = BUNDLED.iter().find(|b| **b == item) {
            add(Want::Bundled(b));
        } else if item.starts_with("https://") {
            add(Want::Url(item.to_owned()));
        } else {
            return Err(format!("[sounds] download: \"{item}\" is not \"all\", an https:// zip, or one of: {}", BUNDLED.join(", ")));
        }
    }
    Ok(out)
}

fn installed(dir: &Path, w: &Want) -> bool {
    match w {
        Want::Bundled(b) => dir.join(b).join("config.json").is_file(),
        Want::Url(u) => std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| std::fs::read_to_string(e.path().join(".source")).is_ok_and(|s| s.trim() == u)),
    }
}

/// Those not installed yet
pub fn missing(wants: Vec<Want>) -> Vec<Want> {
    let dir = sound::sounds_dir();
    wants.into_iter().filter(|w| !installed(&dir, w)).collect()
}

static BUSY: AtomicBool = AtomicBool::new(false);

/// Downloads them, one after another, and reports [`Msg::Fetched`]. Does nothing while an earlier
/// batch is still going.
pub fn start(wants: Vec<Want>, out: LoopSender<Msg>) {
    if wants.is_empty() || BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = thread::Builder::new().name("bongobar-fetch".into()).stack_size(256 * 1024).spawn(move || {
        let dir = sound::sounds_dir();
        let (mut got, mut failed) = (Vec::new(), Vec::new());
        for w in wants {
            let what = match &w {
                Want::Bundled(b) => b.to_string(),
                Want::Url(u) => u.clone(),
            };
            match fetch(&dir, &w) {
                Ok(name) => got.push(name),
                Err(e) => failed.push(format!("{what}: {e}")),
            }
        }
        BUSY.store(false, Ordering::SeqCst);
        let _ = out.send(Msg::Fetched(got, failed));
    });
    if spawned.is_err() {
        BUSY.store(false, Ordering::SeqCst);
    }
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let o = cmd.output().map_err(|e| format!("{name}: {e}"))?;
    if o.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    Err(format!("{name}: {}", err.lines().next().unwrap_or("failed").trim()))
}

fn curl(url: &str, to: &Path) -> Result<(), String> {
    // https only, also when redirected; give up on a stalled server
    run(Command::new("curl").args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-time", "300", "-o"]).arg(to).arg(url))
}

/// A folder to fill, removed again unless it's renamed into place
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn part(dir: &Path, tag: &str) -> Result<Part, String> {
    let p = dir.join(format!(".{tag}.part"));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(Part(p))
}

/// The audio files a pack's config.json names
fn audio_files(cfg: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |f: Option<&str>| {
        if let Some(f) = f.filter(|f| !f.is_empty())
            && !out.iter().any(|o| o == f)
        {
            out.push(f.to_owned());
        }
    };
    add(cfg.get("audio_file").and_then(|f| f.as_str()));
    add(cfg.get("sound").and_then(|f| f.as_str()));
    for key in ["definitions", "defs"] {
        for d in cfg.get(key).and_then(|d| d.as_object()).into_iter().flat_map(|o| o.values()) {
            add(d.get("audio_file").and_then(|f| f.as_str()));
        }
    }
    if let Some(d) = cfg.get("defines").and_then(|d| d.as_object()) {
        d.values().for_each(|v| add(v.as_str()));
    }
    out
}

/// Fetches one pack; returns the folder it went into
fn fetch(dir: &Path, w: &Want) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    match w {
        Want::Bundled(b) => {
            let tmp = part(dir, b)?;
            let base = format!("{REPO}/{b}");
            curl(&format!("{base}/config.json"), &tmp.0.join("config.json"))?;
            let text = std::fs::read_to_string(tmp.0.join("config.json")).map_err(|e| e.to_string())?;
            let cfg: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("config.json: {e}"))?;
            for f in audio_files(&cfg) {
                // a plain file name in the pack's own folder
                if f.contains(['/', '\\']) || f.starts_with('.') {
                    return Err(format!("unexpected file name {f}"));
                }
                curl(&format!("{base}/{f}"), &tmp.0.join(&f))?;
            }
            sound::Pack::load(&tmp.0)?;
            let to = dir.join(b);
            let _ = std::fs::remove_dir_all(&to);
            std::fs::rename(&tmp.0, &to).map_err(|e| e.to_string())?;
            Ok(b.to_string())
        }
        Want::Url(url) => {
            let tag = format!("zip-{:016x}", fnv(url));
            let tmp = part(dir, &tag)?;
            let zip = tmp.0.join("pack.zip");
            curl(url, &zip)?;
            install_zip(dir, &tmp, &zip, url)
        }
    }
}

/// Unpacks a downloaded zip in `tmp` and moves the pack in it into `dir`, remembering `url`
fn install_zip(dir: &Path, tmp: &Part, zip: &Path, url: &str) -> Result<String, String> {
    {
        {
            let x = tmp.0.join("x");
            // unzip drops "../" and leading "/" from the names inside
            run(Command::new("unzip").args(["-q", "-o"]).arg(zip).arg("-d").arg(&x))?;
            let root = find_config(&x, 4).ok_or("no config.json in the zip")?;
            sound::Pack::load(&root)?;
            std::fs::write(root.join(".source"), format!("{url}\n")).map_err(|e| e.to_string())?;
            let text = std::fs::read_to_string(root.join("config.json")).unwrap_or_default();
            let cfg: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            let stem = url.rsplit('/').next().unwrap_or("pack").trim_end_matches(".zip").to_owned();
            let want = cfg.get("id").and_then(|i| i.as_str()).map(str::to_owned).or_else(|| {
                root.file_name().filter(|_| root != x).map(|n| n.to_string_lossy().into_owned())
            });
            let base = folder_name(&want.unwrap_or(stem));
            let mut name = base.clone();
            let mut n = 2;
            while dir.join(&name).exists() {
                name = format!("{base}-{n}");
                n += 1;
            }
            std::fs::rename(&root, dir.join(&name)).map_err(|e| e.to_string())?;
            Ok(name)
        }
    }
}

/// The shallowest folder (within `depth` levels) holding a config.json
fn find_config(dir: &Path, depth: u32) -> Option<PathBuf> {
    if dir.join("config.json").is_file() {
        return Some(dir.to_owned());
    }
    if depth == 0 {
        return None;
    }
    let mut subs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    subs.sort();
    subs.iter().find_map(|s| find_config(s, depth - 1))
}

/// A safe folder name: letters, digits, '-', '_' and '.', not starting with '.'
fn folder_name(s: &str) -> String {
    let n: String =
        s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect();
    let n = n.trim_start_matches(['.', '-']).to_owned();
    if n.is_empty() { "pack".into() } else { n }
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_lists() {
        let all = wanted(&["all".into()]).unwrap();
        assert_eq!(all.len(), BUNDLED.len());
        let some = wanted(&["eg-oreo".into(), "https://example.org/p.zip".into(), "eg-oreo".into()]).unwrap();
        assert_eq!(some, vec![Want::Bundled("eg-oreo"), Want::Url("https://example.org/p.zip".into())]);
        assert!(wanted(&["http://example.org/p.zip".into()]).is_err());
        assert!(wanted(&["cherry".into()]).unwrap_err().contains("cherrymx-blue-pbt"));
    }

    /// A zip with a pack one folder down installs under the pack's id, keeping its URL
    #[test]
    fn zip_packs_install() {
        let root = std::env::temp_dir().join(format!("bongobar-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (src, dir) = (root.join("src/My Pack"), root.join("sounds"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let s: Vec<i16> = (0..1000).map(|i| i as i16).collect();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + 2000u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for v in [16u32.to_le_bytes(), 0x0001_0001u32.to_le_bytes(), 1000u32.to_le_bytes(), 2000u32.to_le_bytes(), 0x0010_0002u32.to_le_bytes()] {
            wav.extend_from_slice(&v);
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&2000u32.to_le_bytes());
        s.iter().for_each(|v| wav.extend_from_slice(&v.to_le_bytes()));
        std::fs::write(src.join("a.wav"), wav).unwrap();
        std::fs::write(src.join("config.json"), r#"{"id":"mv-abc","name":"Mine","audio_file":"a.wav","definitions":{"KeyA":{"timing":[[0,100]]}}}"#).unwrap();
        let zip = root.join("p.zip");
        let ok = Command::new("zip").arg("-qr").arg(&zip).arg("My Pack").current_dir(root.join("src")).status();
        if !ok.is_ok_and(|s| s.success()) || Command::new("unzip").arg("-v").output().is_err() {
            eprintln!("no zip/unzip here; skipped (nix-shell -p zip unzip)");
            let _ = std::fs::remove_dir_all(root);
            return;
        }
        let url = "https://example.org/mine.zip";
        let tmp = part(&dir, "t").unwrap();
        std::fs::copy(&zip, tmp.0.join("pack.zip")).unwrap();
        assert_eq!(install_zip(&dir, &tmp, &tmp.0.join("pack.zip"), url).unwrap(), "mv-abc");
        drop(tmp);
        assert!(installed(&dir, &Want::Url(url.into())));
        assert!(dir.join("mv-abc/a.wav").is_file());
        // nothing half-done left behind
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn names_and_files() {
        assert_eq!(folder_name("mv-0123abc"), "mv-0123abc");
        assert_eq!(folder_name("../My Pack!"), "My-Pack-");
        assert_eq!(folder_name("..."), "pack");
        let cfg: serde_json::Value = serde_json::from_str(
            r#"{"audio_file":"a.ogg","definitions":{"KeyA":{"audio_file":"b.ogg"},"KeyB":{"audio_file":"a.ogg"},"KeyC":{}}}"#,
        )
        .unwrap();
        assert_eq!(audio_files(&cfg), vec!["a.ogg", "b.ogg"]);
        let v1: serde_json::Value = serde_json::from_str(r#"{"defines":{"1":"x.wav","2":null}}"#).unwrap();
        assert_eq!(audio_files(&v1), vec!["x.wav"]);
    }
}
