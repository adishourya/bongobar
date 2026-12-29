//! A Unix socket for commands from key binds: `bongobar ipc panel`. One line in, one line out.
//! The socket also keeps a second bongobar from starting.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

pub const HELP: &str = "commands: panel [open|close], dnd, clear, sound [on|off|toggle|packs|pack <folder>], critters [dock|float|toggle|list], critter add [display], critter move <id> <display>, laptop-keyboard [on|off|toggle], caffeine [on|off|toggle|status|auto [on|off]], wallpaper";

pub fn path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("bongobar.sock")
}

/// Binds the socket; None if another bongobar answers on it.
pub fn listen() -> Option<UnixListener> {
    let p = path();
    if UnixStream::connect(&p).is_ok() {
        return None;
    }
    let _ = std::fs::remove_file(&p);
    let l = UnixListener::bind(&p).ok()?;
    l.set_nonblocking(true).ok()?;
    Some(l)
}

/// Reads one command from a client; the reply goes back through `answer`.
pub fn read_command(stream: &UnixStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(200))).ok()?;
    let mut line = String::new();
    BufReader::new(stream).take(4096).read_line(&mut line).ok()?;
    Some(line.trim().to_string())
}

pub fn answer(mut stream: &UnixStream, reply: &str) {
    let _ = writeln!(stream, "{reply}");
}

/// The client side: sends the arguments as one line and prints the reply. Exit code 1 if no
/// bongobar is running.
pub fn client(args: &[String]) -> i32 {
    let Ok(mut s) = UnixStream::connect(path()) else {
        eprintln!("bongobar is not running");
        return 1;
    };
    if writeln!(s, "{}", args.join(" ")).is_err() {
        return 1;
    }
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    let reply = reply.trim();
    if !reply.is_empty() && reply != "ok" {
        println!("{reply}");
    }
    i32::from(reply.starts_with("error"))
}
