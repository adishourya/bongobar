//! Local time without a date/time crate: libc's localtime_r reads /etc/localtime (and TZ).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub struct Now {
    pub hour: i32,
    pub minute: i32,
    pub weekday: i32,
    pub day: i32,
    pub month: i32,
}

pub fn now() -> Now {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    Now { hour: tm.tm_hour, minute: tm.tm_min, weekday: tm.tm_wday, day: tm.tm_mday, month: tm.tm_mon }
}

/// "14:05"
pub fn hhmm(n: &Now) -> String {
    format!("{:02}:{:02}", n.hour, n.minute)
}

/// "Tue 9 Dec", for the hover line
pub fn date(n: &Now) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {} {}", DAYS[n.weekday as usize % 7], n.day, MONTHS[n.month as usize % 12])
}

/// Time until the next minute starts, plus a little so the redraw lands after the change.
pub fn until_next_minute() -> Duration {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let into = since.as_millis() % 60_000;
    Duration::from_millis((60_000 - into) as u64 + 50)
}
