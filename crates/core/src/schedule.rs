//! Tasks that start by themselves at a time of day, while LLMDesk is open.

use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::chat::Choice;
use crate::launch::new_uuid;
use crate::time::days_since_1970;

const DAY: i64 = 24 * 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Days {
    #[default]
    Every,
    /// Monday to Friday.
    Workdays,
    /// Once a week. 0 is Monday.
    Weekly(u8),
}

pub const DAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

impl Days {
    pub fn label(self) -> String {
        match self {
            Self::Every => "Every day".into(),
            Self::Workdays => "Monday to Friday".into(),
            Self::Weekly(day) => format!("Every {}", DAY_NAMES[usize::from(day) % 7]),
        }
    }

    fn includes(self, day: i64) -> bool {
        // The first day of 1970 was a Thursday.
        let weekday = (day + 3).rem_euclid(7);
        match self {
            Self::Every => true,
            Self::Workdays => weekday < 5,
            Self::Weekly(wanted) => weekday == i64::from(wanted),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub prompt: String,
    pub cwd: PathBuf,
    pub choice: Choice,
    pub days: Days,
    /// Minute of the day, on the clock of this computer.
    pub minute: u16,
    pub on: bool,
    /// Times up to here are done with, in minutes as [`local_now`] counts them.
    pub since: i64,
    #[serde(default)]
    pub last: Option<SystemTime>,
    /// The conversation of the last time.
    #[serde(default)]
    pub last_chat: Option<String>,
}

impl Task {
    pub fn new(prompt: String, cwd: PathBuf, choice: Choice, days: Days, minute: u16, now: i64) -> Self {
        let id = new_uuid();
        Self { id, prompt, cwd, choice, days, minute, on: true, since: now, last: None, last_chat: None }
    }

    /// Whether it should start. If LLMDesk was closed at that time, it still does later that day, but
    /// not on another one.
    pub fn is_due(&self, now: i64) -> bool {
        let time = now.div_euclid(DAY) * DAY + i64::from(self.minute);
        self.on && self.days.includes(now.div_euclid(DAY)) && now >= time && self.since < time
    }

    /// When it starts next, after `now`.
    pub fn next(&self, now: i64) -> Option<i64> {
        let today = now.div_euclid(DAY);
        let times = (today..today + 8).filter(|day| self.days.includes(*day));
        times.map(|day| day * DAY + i64::from(self.minute)).find(|time| *time > now).filter(|_| self.on)
    }
}

/// "today at 09:00", "Monday at 18:30".
pub fn when(time: i64, now: i64) -> String {
    let (day, minute) = (time.div_euclid(DAY), time.rem_euclid(DAY));
    let name = match day - now.div_euclid(DAY) {
        0 => "today",
        1 => "tomorrow",
        _ => DAY_NAMES[(day + 3).rem_euclid(7) as usize],
    };
    format!("{name} at {:02}:{:02}", minute / 60, minute % 60)
}

/// Minutes since the beginning of 1970 on the clock of this computer, which is not UTC.
#[cfg(windows)]
pub fn local_now() -> i64 {
    // SAFETY: the call only fills in the structure it is given, for which zeros are valid.
    let now = unsafe {
        let mut now = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&raw mut now);
        now
    };
    let day = days_since_1970(now.wYear.into(), now.wMonth.into(), now.wDay.into());
    day * DAY + i64::from(now.wHour) * 60 + i64::from(now.wMinute)
}

#[cfg(not(windows))]
pub fn local_now() -> i64 {
    SystemTime::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs() as i64 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-14 was a Monday.
    fn at(day: i64, hour: i64, minute: i64) -> i64 {
        days_since_1970(2026, 12, day) * DAY + hour * 60 + minute
    }

    fn task(days: Days, created: i64) -> Task {
        Task::new("x".into(), PathBuf::new(), Choice::default(), days, 9 * 60, created)
    }

    #[test]
    fn starts_once_at_its_time() {
        let mut task = task(Days::Weekly(0), at(13, 12, 0));
        assert!(!task.is_due(at(13, 23, 0)) && !task.is_due(at(14, 8, 59)) && task.is_due(at(14, 9, 0)));
        task.since = at(14, 9, 0);
        assert!(!task.is_due(at(14, 9, 1)));
        assert_eq!(task.next(at(14, 9, 1)), Some(at(21, 9, 0)));
        assert!(task.is_due(at(21, 9, 0)));
        task.on = false;
        assert!(!task.is_due(at(21, 9, 0)) && task.next(at(14, 9, 1)).is_none());
    }

    #[test]
    fn a_missed_time_counts_only_on_the_same_day() {
        let task = task(Days::Weekly(0), at(13, 12, 0));
        assert!(task.is_due(at(14, 17, 0)) && !task.is_due(at(15, 8, 0)));
    }

    #[test]
    fn new_tasks_do_not_start_at_once() {
        assert!(!task(Days::Every, at(14, 10, 0)).is_due(at(14, 10, 1)));
    }

    #[test]
    fn times_read_naturally() {
        let now = at(18, 20, 0);
        let task = task(Days::Workdays, now);
        assert_eq!(when(task.next(now).unwrap(), now), "Monday at 09:00");
        assert_eq!(when(at(18, 21, 5), now), "today at 21:05");
        assert_eq!(when(at(19, 21, 5), now), "tomorrow at 21:05");
    }
}
