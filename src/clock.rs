//! Local time without a date/time crate: libc's localtime_r reads /etc/localtime (and TZ), and
//! strftime formats it, so the config takes the same formats as `date +FORMAT`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Now, formatted with `fmt` (strftime)
pub fn format(fmt: &str) -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    strftime(fmt, &tm)
}

fn strftime(fmt: &str, tm: &libc::tm) -> String {
    let Ok(cfmt) = std::ffi::CString::new(fmt) else { return String::new() };
    let mut buf = vec![0u8; 256];
    let n = unsafe { libc::strftime(buf.as_mut_ptr().cast(), buf.len(), cfmt.as_ptr(), tm) };
    buf.truncate(n);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Time until the next minute (or second) starts, plus a little so the redraw lands after it.
pub fn until_next(seconds: bool) -> Duration {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let period = if seconds { 1000 } else { 60_000 };
    let into = since.as_millis() % period;
    Duration::from_millis((period - into) as u64 + 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        (tm.tm_hour, tm.tm_min, tm.tm_mday, tm.tm_mon, tm.tm_wday, tm.tm_year) = (9, 5, 9, 11, 3, 126);
        assert_eq!(strftime("%H:%M", &tm), "09:05");
        assert_eq!(strftime("%a %-d %b", &tm), "Wed 9 Dec");
    }
}
