//! Queue schedules (start/stop time, days of week) and after-finish actions.
//! Everything here is pure or injectable so tests never touch the real clock or power state.
use crate::{Error, Result};
use serde::Deserialize;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    const ALL: [Weekday; 7] =
        [Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri, Weekday::Sat, Weekday::Sun];
    fn index(self) -> usize {
        self as usize
    }
    fn prev(self) -> Weekday {
        Self::ALL[(self.index() + 6) % 7]
    }
    fn parse(s: &str) -> Option<Weekday> {
        let s = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().zip(["mon", "tue", "wed", "thu", "fri", "sat", "sun"]).find_map(|(d, short)| {
            let long = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"][d.index()];
            (s == short || s == long).then_some(d)
        })
    }
}

/// A wall-clock moment: day of week and minutes since local midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub weekday: Weekday,
    pub minutes: u16,
}

pub trait Clock: Send + Sync {
    fn now(&self) -> LocalTime;
}

/// The machine's local time.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> LocalTime {
        use chrono::{Datelike, Timelike};
        let n = chrono::Local::now();
        LocalTime {
            weekday: Weekday::ALL[n.weekday().num_days_from_monday() as usize],
            minutes: (n.hour() * 60 + n.minute()) as u16,
        }
    }
}

/// A settable clock for deterministic tests.
pub struct FakeClock(Mutex<LocalTime>);

impl FakeClock {
    pub fn new(t: LocalTime) -> Arc<Self> {
        Arc::new(FakeClock(Mutex::new(t)))
    }
    pub fn set(&self, t: LocalTime) {
        *self.0.lock().unwrap() = t;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> LocalTime {
        *self.0.lock().unwrap()
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSchedule {
    start: Option<String>,
    stop: Option<String>,
    days: Option<Vec<String>>,
}

fn parse_hhmm(s: &str) -> Result<u16> {
    let bad = || Error::Invalid(format!("bad time {s:?}, expected HH:MM"));
    let (h, m) = s.split_once(':').ok_or_else(bad)?;
    let (h, m): (u16, u16) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
    if h > 23 || m > 59 || m.to_string().len() > 2 {
        return Err(bad());
    }
    Ok(h * 60 + m)
}

/// A queue's schedule: JSON like `{"start":"22:00","stop":"06:00","days":["mon","fri"]}`.
/// All fields are optional. A window that ends earlier than it starts runs overnight and
/// belongs to the day it starts on.
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    start: Option<u16>,
    stop: Option<u16>,
    days: [bool; 7],
}

impl Schedule {
    pub fn parse(json: &str) -> Result<Schedule> {
        let raw: RawSchedule = serde_json::from_str(json).map_err(|e| Error::Invalid(format!("schedule: {e}")))?;
        let mut days = [true; 7];
        if let Some(list) = raw.days {
            days = [false; 7];
            for d in list {
                let wd = Weekday::parse(&d).ok_or_else(|| Error::Invalid(format!("unknown day {d:?}")))?;
                days[wd.index()] = true;
            }
        }
        Ok(Schedule {
            start: raw.start.as_deref().map(parse_hhmm).transpose()?,
            stop: raw.stop.as_deref().map(parse_hhmm).transpose()?,
            days,
        })
    }

    /// May the queue run at `now`?
    pub fn is_active(&self, now: LocalTime) -> bool {
        let today = self.days[now.weekday.index()];
        let m = now.minutes;
        match (self.start, self.stop) {
            (None, None) => today,
            (Some(a), None) => today && m >= a,
            (None, Some(b)) => today && m < b,
            (Some(a), Some(b)) if a == b => today,
            (Some(a), Some(b)) if a < b => today && m >= a && m < b,
            // overnight: evening part belongs to today, morning part to yesterday's window
            (Some(a), Some(b)) => (today && m >= a) || (self.days[now.weekday.prev().index()] && m < b),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterFinish {
    None,
    Exit,
    Sleep,
    Shutdown,
    Command(String),
}

impl AfterFinish {
    /// Parse a queue's `after_finish` string; anything unrecognised means do nothing.
    pub fn parse(s: &str) -> AfterFinish {
        match s.trim() {
            "exit" => AfterFinish::Exit,
            "sleep" => AfterFinish::Sleep,
            "shutdown" => AfterFinish::Shutdown,
            c if c.starts_with("command:") && c.len() > 8 => AfterFinish::Command(c[8..].to_owned()),
            _ => AfterFinish::None,
        }
    }
}

/// Performs after-finish actions. Inject a recorder in tests.
pub trait PostActions: Send + Sync {
    fn perform(&self, action: &AfterFinish);
}

/// Does nothing; the default until the app installs a real handler.
pub struct NoActions;
impl PostActions for NoActions {
    fn perform(&self, _: &AfterFinish) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        }
    }
}

/// The program and arguments that carry out `action` on `os`. `Exit` and `None` need no
/// process: exiting is the app's own business.
pub fn system_command(os: Os, action: &AfterFinish) -> Option<Vec<String>> {
    let v = |a: &[&str]| Some(a.iter().map(|s| s.to_string()).collect());
    match (os, action) {
        (_, AfterFinish::None | AfterFinish::Exit) => None,
        (Os::Linux, AfterFinish::Shutdown) => v(&["systemctl", "poweroff"]),
        (Os::Linux, AfterFinish::Sleep) => v(&["systemctl", "suspend"]),
        (Os::MacOs, AfterFinish::Sleep) => v(&["pmset", "sleepnow"]),
        (Os::MacOs, AfterFinish::Shutdown) => v(&["osascript", "-e", "tell application \"System Events\" to shut down"]),
        (Os::Windows, AfterFinish::Shutdown) => v(&["shutdown", "/s", "/t", "0"]),
        (Os::Windows, AfterFinish::Sleep) => v(&["rundll32.exe", "powrprof.dll,SetSuspendState", "0,1,0"]),
        (Os::Windows, AfterFinish::Command(c)) => v(&["cmd", "/C", c]),
        (_, AfterFinish::Command(c)) => v(&["sh", "-c", c]),
    }
}

/// The real implementation: runs the OS command, and calls `on_exit` for `Exit`.
pub struct SystemActions {
    on_exit: Box<dyn Fn() + Send + Sync>,
}

impl SystemActions {
    pub fn new(on_exit: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(SystemActions { on_exit: Box::new(on_exit) })
    }
}

impl PostActions for SystemActions {
    fn perform(&self, action: &AfterFinish) {
        if *action == AfterFinish::Exit {
            (self.on_exit)();
            return;
        }
        if let Some(argv) = system_command(Os::current(), action) {
            tracing::info!(?argv, "after-finish action");
            if let Err(e) = std::process::Command::new(&argv[0]).args(&argv[1..]).spawn() {
                tracing::warn!("after-finish action failed: {e}");
            }
        }
    }
}

/// Records actions instead of performing them (for tests).
#[derive(Default)]
pub struct RecordingActions(pub Mutex<Vec<AfterFinish>>);

impl PostActions for RecordingActions {
    fn perform(&self, a: &AfterFinish) {
        self.0.lock().unwrap().push(a.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(day: Weekday, h: u16, m: u16) -> LocalTime {
        LocalTime { weekday: day, minutes: h * 60 + m }
    }

    #[test]
    fn same_day_window() {
        let s = Schedule::parse(r#"{"start":"09:00","stop":"17:30"}"#).unwrap();
        assert!(!s.is_active(t(Weekday::Mon, 8, 59)));
        assert!(s.is_active(t(Weekday::Mon, 9, 0)));
        assert!(s.is_active(t(Weekday::Sun, 17, 29)));
        assert!(!s.is_active(t(Weekday::Mon, 17, 30)));
    }

    #[test]
    fn overnight_window_belongs_to_the_day_it_starts() {
        let s = Schedule::parse(r#"{"start":"22:00","stop":"06:00","days":["fri"]}"#).unwrap();
        assert!(s.is_active(t(Weekday::Fri, 23, 0)));
        assert!(s.is_active(t(Weekday::Sat, 5, 59))); // still Friday's window
        assert!(!s.is_active(t(Weekday::Sat, 6, 0)));
        assert!(!s.is_active(t(Weekday::Sat, 23, 0))); // Saturday is not allowed
        assert!(!s.is_active(t(Weekday::Fri, 5, 0))); // Thursday's window does not exist
        assert!(!s.is_active(t(Weekday::Fri, 12, 0)));
    }

    #[test]
    fn days_only_and_empty_schedules() {
        let s = Schedule::parse(r#"{"days":["Mon","tuesday"]}"#).unwrap();
        assert!(s.is_active(t(Weekday::Tue, 3, 0)));
        assert!(!s.is_active(t(Weekday::Wed, 3, 0)));
        assert!(Schedule::parse("{}").unwrap().is_active(t(Weekday::Sun, 0, 0)));
    }

    #[test]
    fn start_only_and_stop_only() {
        let s = Schedule::parse(r#"{"start":"20:00"}"#).unwrap();
        assert!(!s.is_active(t(Weekday::Mon, 19, 59)) && s.is_active(t(Weekday::Mon, 23, 59)));
        let s = Schedule::parse(r#"{"stop":"07:00"}"#).unwrap();
        assert!(s.is_active(t(Weekday::Mon, 0, 0)) && !s.is_active(t(Weekday::Mon, 7, 0)));
    }

    #[test]
    fn invalid_schedules_are_rejected() {
        for bad in [r#"{"start":"25:00"}"#, r#"{"start":"9"}"#, r#"{"days":["funday"]}"#, "not json"] {
            assert!(Schedule::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn after_finish_parsing() {
        assert_eq!(AfterFinish::parse("none"), AfterFinish::None);
        assert_eq!(AfterFinish::parse(""), AfterFinish::None);
        assert_eq!(AfterFinish::parse("exit"), AfterFinish::Exit);
        assert_eq!(AfterFinish::parse("sleep"), AfterFinish::Sleep);
        assert_eq!(AfterFinish::parse("shutdown"), AfterFinish::Shutdown);
        assert_eq!(AfterFinish::parse("command:notify-send done"), AfterFinish::Command("notify-send done".into()));
        assert_eq!(AfterFinish::parse("bogus"), AfterFinish::None);
    }

    #[test]
    fn system_command_lines_per_os() {
        let v = |a: &[&str]| Some(a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(system_command(Os::Linux, &AfterFinish::Shutdown), v(&["systemctl", "poweroff"]));
        assert_eq!(system_command(Os::Linux, &AfterFinish::Sleep), v(&["systemctl", "suspend"]));
        assert_eq!(system_command(Os::MacOs, &AfterFinish::Sleep), v(&["pmset", "sleepnow"]));
        assert_eq!(
            system_command(Os::MacOs, &AfterFinish::Shutdown),
            v(&["osascript", "-e", "tell application \"System Events\" to shut down"])
        );
        assert_eq!(system_command(Os::Windows, &AfterFinish::Shutdown), v(&["shutdown", "/s", "/t", "0"]));
        assert_eq!(system_command(Os::Windows, &AfterFinish::Sleep), v(&["rundll32.exe", "powrprof.dll,SetSuspendState", "0,1,0"]));
        assert_eq!(system_command(Os::Linux, &AfterFinish::Command("echo hi".into())), v(&["sh", "-c", "echo hi"]));
        assert_eq!(system_command(Os::Windows, &AfterFinish::Command("echo hi".into())), v(&["cmd", "/C", "echo hi"]));
        assert_eq!(system_command(Os::Linux, &AfterFinish::Exit), None);
        assert_eq!(system_command(Os::Linux, &AfterFinish::None), None);
    }

    #[test]
    fn fake_clock_is_settable() {
        let c = FakeClock::new(t(Weekday::Mon, 1, 0));
        assert_eq!(c.now(), t(Weekday::Mon, 1, 0));
        c.set(t(Weekday::Tue, 2, 0));
        assert_eq!(c.now(), t(Weekday::Tue, 2, 0));
    }
}
