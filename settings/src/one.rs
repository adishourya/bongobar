//! One window at a time: a second start has the first go to its page, or close.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

fn socket() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    dir.join(format!("dials-{}.sock", display.rsplit('/').next().unwrap_or("")))
}

/// Tells the window that's open; false when there's none.
pub fn tell(what: &str) -> bool {
    UnixStream::connect(socket()).is_ok_and(|mut s| s.write_all(what.as_bytes()).is_ok())
}

/// What later starts say.
pub fn listen() -> async_channel::Receiver<String> {
    let (tx, rx) = async_channel::unbounded();
    // Nobody answers there: what's left is of one that crashed.
    let _ = std::fs::remove_file(socket());
    match UnixListener::bind(socket()) {
        Ok(l) => drop(std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let mut said = String::new();
                let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
                let _ = s.take(64).read_to_string(&mut said);
                if tx.send_blocking(said).is_err() {
                    return;
                }
            }
        })),
        Err(e) => eprintln!("dials: {}: {e}", socket().display()),
    }
    rx
}
