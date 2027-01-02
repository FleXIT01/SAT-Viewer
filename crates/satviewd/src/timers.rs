use sat_core::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimerStatus {
    #[default]
    Planned,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Once,
    Daily,
    /// Monday to Friday
    Weekdays,
    Weekly,
}

impl Repeat {
    pub fn from_name(name: &str) -> Option<Self> {
        serde_json::from_value(name.into()).ok()
    }
}

/// Records every event of a channel whose title starts with the given one, or
/// every event of any channel whose title contains it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Series {
    pub id: u32,
    /// 0 for any channel.
    pub service_id: u32,
    pub title: String,
    #[serde(default)]
    pub before_seconds: u64,
    #[serde(default)]
    pub after_seconds: u64,
    /// Leave out events whose description was already recorded.
    #[serde(default)]
    pub skip_repeats: bool,
}

impl Series {
    pub fn includes(&self, title: &str) -> bool {
        if self.service_id == 0 {
            return title
                .to_lowercase()
                .contains(&self.title.trim().to_lowercase());
        }
        belongs_to_series(title, &self.title)
    }
}

/// An event of the programme guide for `TimerStore::plan_series`.
#[derive(Debug, Clone)]
pub struct Broadcast {
    pub service_id: u32,
    pub start_unix: u64,
    pub duration_seconds: u64,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub id: u32,
    pub service_id: u32,
    #[serde(default)]
    pub name: String,
    pub start_unix: u64,
    #[serde(default)]
    pub duration_seconds: u64,
    #[serde(default)]
    pub status: TimerStatus,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub repeat: Repeat,
    /// The series that planned this timer.
    #[serde(default)]
    pub series: Option<u32>,
    /// Description of the event, to recognise repeats.
    #[serde(default)]
    pub episode: String,
    /// Number of interrupted recordings so far.
    #[serde(default)]
    pub interruptions: u32,
}

impl Timer {
    /// Seconds left to record, 0 for an open end, `None` once the timer is over.
    pub fn remaining(&self, now_unix: u64) -> Option<u64> {
        if self.duration_seconds == 0 {
            return Some(0);
        }
        self.start_unix
            .saturating_add(self.duration_seconds)
            .checked_sub(now_unix)
            .filter(|seconds| *seconds > 0)
    }

    pub fn fail(&mut self, note: &str) {
        self.status = TimerStatus::Failed;
        self.note = Some(note.to_string());
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TimerStore {
    #[serde(default)]
    pub next_id: u32,
    #[serde(default)]
    pub timers: Vec<Timer>,
    #[serde(default)]
    pub series: Vec<Series>,
}

const DAY: u64 = 86_400;
/// Finished timers stay in the list for this time.
const KEEP_FINISHED: u64 = 60 * DAY;
/// A search for a common word must not fill the whole disk.
const MAX_PLANNED: usize = 50;
/// Broadcasters move events by a few minutes.
const SAME_EVENT: u64 = 30 * 60;

/// Seconds that local time in Central Europe is ahead of UTC.
fn local_offset(unix: u64) -> u64 {
    // Days since 1 March of year 0, see "chrono-Compatible Low-Level Date Algorithms".
    let days = unix / DAY + 719_468;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    // 31 March and 31 October count as day 30 and 244. Summer time changes on
    // the last Sunday of these months at 01:00 UTC.
    let today = unix / DAY;
    let last_sunday = |day: u64| {
        let date = today + day - day_of_year;
        // 1 January 1970 was a Thursday.
        date - (date + 4) % 7
    };
    let change = |day| last_sunday(day) * DAY + 3_600;
    // The year starts in March here, so January and February come after October.
    let summer = unix >= change(30) && unix < change(244);
    if summer {
        7_200
    } else {
        3_600
    }
}

/// Next start at the same local time.
fn next_start(start: u64, repeat: Repeat) -> Option<u64> {
    let days = match repeat {
        Repeat::Once => return None,
        Repeat::Daily => 1,
        Repeat::Weekly => 7,
        Repeat::Weekdays => match ((start + local_offset(start)) / DAY + 4) % 7 {
            5 => 3,
            6 => 2,
            _ => 1,
        },
    };
    let next = start + days * DAY;
    Some(next + local_offset(start) - local_offset(next))
}

fn same_title(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Also finds "Tatort: Im Nebel" for the series "Tatort".
fn belongs_to_series(title: &str, series: &str) -> bool {
    let (title, series) = (title.trim().to_lowercase(), series.trim().to_lowercase());
    title
        .strip_prefix(&series)
        .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
}

impl TimerStore {
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|err| Error::InvalidConfig(format!("{}: {err}", path.display()))),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(TimerStore::default()),
            Err(err) => Err(Error::Io(err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        sat_core::channels::save_json(path, self)
    }

    pub fn add(
        &mut self,
        service_id: u32,
        name: &str,
        start_unix: u64,
        duration_seconds: u64,
    ) -> &Timer {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        self.timers.push(Timer {
            id,
            service_id,
            name: name.to_string(),
            start_unix,
            duration_seconds,
            status: TimerStatus::Planned,
            file: None,
            note: None,
            repeat: Repeat::Once,
            series: None,
            episode: String::new(),
            interruptions: 0,
        });
        self.timers.last_mut().expect("gerade eingefügt")
    }

    pub fn add_series(&mut self, mut series: Series) -> u32 {
        let same = |known: &&mut Series| {
            known.service_id == series.service_id && same_title(&known.title, &series.title)
        };
        if let Some(known) = self.series.iter_mut().find(same) {
            series.id = known.id;
            *known = series;
            return known.id;
        }
        series.id = self.next_id.max(1);
        self.next_id = series.id + 1;
        self.series.push(series);
        self.series.last().map_or(0, |series| series.id)
    }

    /// Removes a series and the recordings it has planned.
    pub fn remove_series(&mut self, id: u32) -> bool {
        let before = self.series.len();
        self.series.retain(|series| series.id != id);
        self.timers.retain(|timer| {
            timer.series != Some(id)
                || !matches!(timer.status, TimerStatus::Planned | TimerStatus::Cancelled)
        });
        before != self.series.len()
    }

    /// Plans the events of a series. Returns whether any timer changed.
    pub fn plan_series(&mut self, id: u32, events: &[Broadcast], now_unix: u64) -> bool {
        let Some(series) = self.series.iter().find(|series| series.id == id).cloned() else {
            return false;
        };
        let mut changed = false;
        for event in events {
            if !series.includes(&event.title)
                || event.start_unix + event.duration_seconds <= now_unix
            {
                continue;
            }
            let start = event.start_unix.saturating_sub(series.before_seconds);
            let duration = event.start_unix - start + event.duration_seconds + series.after_seconds;
            let mut own = self
                .timers
                .iter_mut()
                .filter(|timer| timer.series == Some(id));
            // Regional versions of a channel broadcast the same at the same time.
            let same_event = |timer: &Timer| {
                timer.start_unix.abs_diff(start) < SAME_EVENT
                    && (timer.service_id == event.service_id
                        || same_title(&timer.name, &event.title))
            };
            let known = own.find(|timer| {
                same_event(timer)
                    || (series.skip_repeats
                        && !event.text.is_empty()
                        && timer.episode == event.text
                        && timer.status != TimerStatus::Failed)
            });
            if let Some(timer) = known {
                let moved = timer.start_unix != start || timer.duration_seconds != duration;
                if timer.status == TimerStatus::Planned
                    && moved
                    && timer.service_id == event.service_id
                    && same_event(timer)
                {
                    timer.start_unix = start;
                    timer.duration_seconds = duration;
                    changed = true;
                }
                continue;
            }
            let planned = self
                .timers
                .iter()
                .filter(|timer| timer.series == Some(id) && timer.status == TimerStatus::Planned);
            if planned.count() >= MAX_PLANNED {
                break;
            }
            let timer_id = self.add(event.service_id, &event.title, start, duration).id;
            if let Some(timer) = self.get_mut(timer_id) {
                timer.series = Some(id);
                timer.episode = event.text.clone();
            }
            changed = true;
        }
        changed
    }

    /// Plans the next date of finished repeating timers and forgets old entries.
    pub fn renew(&mut self, now_unix: u64) -> bool {
        let finished =
            |timer: &Timer| matches!(timer.status, TimerStatus::Done | TimerStatus::Failed);
        let mut next = Vec::new();
        for timer in &mut self.timers {
            if !finished(timer) || timer.repeat == Repeat::Once {
                continue;
            }
            let mut copy = Timer {
                status: TimerStatus::Planned,
                file: None,
                note: None,
                interruptions: 0,
                ..timer.clone()
            };
            while copy.remaining(now_unix).is_none() || copy.start_unix <= timer.start_unix {
                let Some(start) = next_start(copy.start_unix, copy.repeat) else {
                    break;
                };
                copy.start_unix = start;
            }
            timer.repeat = Repeat::Once;
            next.push(copy);
        }
        let before = self.timers.len();
        self.timers.retain(|timer| {
            let end = timer.start_unix.saturating_add(timer.duration_seconds);
            match timer.status {
                TimerStatus::Cancelled => end > now_unix,
                TimerStatus::Done | TimerStatus::Failed => {
                    end.saturating_add(KEEP_FINISHED) > now_unix
                }
                _ => true,
            }
        });
        let changed = !next.is_empty() || before != self.timers.len();
        for mut timer in next {
            timer.id = self.next_id.max(1);
            self.next_id = timer.id + 1;
            self.timers.push(timer);
        }
        changed
    }

    /// Names of the unfinished timers that overlap the given one and need another
    /// frequency. There is one tuner.
    pub fn conflicts(&self, id: u32, fit: &dyn Fn(u32, u32) -> bool) -> Vec<String> {
        let end = |timer: &Timer| match timer.duration_seconds {
            0 => u64::MAX,
            seconds => timer.start_unix.saturating_add(seconds),
        };
        let Some(new) = self.timers.iter().find(|timer| timer.id == id) else {
            return Vec::new();
        };
        self.timers
            .iter()
            .filter(|timer| {
                timer.id != id
                    && !fit(timer.service_id, new.service_id)
                    && matches!(timer.status, TimerStatus::Planned | TimerStatus::Running)
                    && timer.start_unix < end(new)
                    && new.start_unix < end(timer)
            })
            .map(|timer| timer.name.clone())
            .collect()
    }

    pub fn remove(&mut self, id: u32) -> bool {
        // A series would plan a removed event again, so remember the choice.
        if let Some(timer) = self.get_mut(id).filter(|timer| timer.series.is_some()) {
            let open = matches!(timer.status, TimerStatus::Planned | TimerStatus::Running);
            if open {
                timer.status = TimerStatus::Cancelled;
                return true;
            }
        }
        let before = self.timers.len();
        self.timers.retain(|timer| timer.id != id);
        before != self.timers.len()
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Timer> {
        self.timers.iter_mut().find(|timer| timer.id == id)
    }

    /// The timers to record now.
    pub fn due(&self, now_unix: u64) -> impl Iterator<Item = &Timer> {
        self.sorted().into_iter().filter(move |timer| {
            timer.status == TimerStatus::Planned
                && timer.start_unix <= now_unix
                && timer.remaining(now_unix).is_some()
        })
    }

    /// Marks planned timers whose end has passed. Returns whether any changed.
    pub fn expire(&mut self, now_unix: u64) -> bool {
        let mut changed = false;
        for timer in &mut self.timers {
            if timer.status == TimerStatus::Planned && timer.remaining(now_unix).is_none() {
                timer.fail("Verpasst, der Tuner war belegt oder der Daemon lief nicht");
                changed = true;
            }
        }
        changed
    }

    /// Plans recordings again that a previous run of the daemon left unfinished.
    pub fn resume_interrupted(&mut self) {
        for timer in &mut self.timers {
            if timer.status == TimerStatus::Running {
                timer.status = TimerStatus::Planned;
            }
        }
    }

    pub fn sorted(&self) -> Vec<&Timer> {
        let mut timers: Vec<&Timer> = self.timers.iter().collect();
        timers.sort_by_key(|timer| (timer.start_unix, timer.id));
        timers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_and_remove_keep_ids_monotonic() {
        let mut store = TimerStore::default();
        let first = store.add(7, "ORF 1", 1_000, 600).id;
        let second = store.add(8, "ORF 2", 2_000, 900).id;
        assert_eq!(first, 1);
        assert_eq!(second, 2);
        assert_eq!(store.timers.len(), 2);
        assert!(store.remove(first));
        assert!(!store.remove(first));
        let third = store.add(9, "ORF 3", 3_000, 0).id;
        assert_eq!(third, 3);
    }

    #[test]
    fn due_only_returns_planned_timers_in_the_past() {
        let mut store = TimerStore::default();
        store.add(1, "A", 100, 60);
        store.add(1, "B", 5_000, 60);
        let running = store.add(1, "C", 50, 60).id;
        store.get_mut(running).unwrap().status = TimerStatus::Running;
        assert!(store.due(99).next().is_none());
        assert_eq!(store.due(159).next().unwrap().name, "A");
        assert!(store.due(160).next().is_none());
    }

    #[test]
    fn late_timers_record_the_rest_or_are_marked_as_missed() {
        let mut store = TimerStore::default();
        store.add(1, "A", 100, 60);
        store.add(1, "offen", 200, 0);
        assert_eq!(store.timers[0].remaining(130), Some(30));
        assert_eq!(store.timers[1].remaining(9_000), Some(0));
        assert!(!store.expire(159));
        assert!(store.expire(160));
        assert_eq!(store.timers[0].status, TimerStatus::Failed);
        assert_eq!(store.timers[1].status, TimerStatus::Planned);
    }

    #[test]
    fn overlapping_timers_are_reported() {
        let mut store = TimerStore::default();
        store.add(1, "A", 100, 60);
        store.add(1, "B", 160, 60);
        let id = store.add(1, "C", 150, 10).id;
        assert_eq!(store.conflicts(id, &|_, _| false), ["A"]);
        assert!(store.conflicts(id, &|_, _| true).is_empty());
        store.timers[0].status = TimerStatus::Done;
        assert!(store.conflicts(id, &|_, _| false).is_empty());
    }

    #[test]
    fn interrupted_recordings_are_planned_again() {
        let mut store = TimerStore::default();
        let id = store.add(1, "A", 100, 60).id;
        store.get_mut(id).unwrap().status = TimerStatus::Running;
        store.resume_interrupted();
        assert_eq!(store.due(120).next().unwrap().id, id);
    }

    #[test]
    fn roundtrip_through_disk() {
        let directory =
            std::env::temp_dir().join(format!("satviewer-timers-{}", std::process::id()));
        let path = directory.join("timers.json");
        let mut store = TimerStore::default();
        store.add(4, "ServusTV", 1_700_000_000, 3_600);
        store.save(&path).unwrap();
        let loaded = TimerStore::load(&path).unwrap();
        assert_eq!(loaded.timers.len(), 1);
        assert_eq!(loaded.timers[0].status, TimerStatus::Planned);
        assert_eq!(loaded.next_id, 2);
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn missing_file_is_an_empty_store() {
        let path = std::env::temp_dir().join("satviewer-timers-missing.json");
        assert!(TimerStore::load(&path).unwrap().timers.is_empty());
    }

    #[test]
    fn sorted_orders_by_start_time() {
        let mut store = TimerStore::default();
        store.add(1, "spät", 9_000, 0);
        store.add(1, "früh", 1_000, 0);
        let names: Vec<String> = store
            .sorted()
            .iter()
            .map(|timer| timer.name.clone())
            .collect();
        assert_eq!(names, vec!["früh", "spät"]);
    }

    fn broadcast(start_unix: u64, title: &str, text: &str) -> Broadcast {
        Broadcast {
            service_id: 1,
            start_unix,
            duration_seconds: 3_600,
            title: title.into(),
            text: text.into(),
        }
    }

    fn tatort(skip_repeats: bool) -> Series {
        Series {
            id: 0,
            service_id: 7,
            title: "Tatort".into(),
            before_seconds: 300,
            after_seconds: 600,
            skip_repeats,
        }
    }

    #[test]
    fn local_time_follows_the_european_summer_time() {
        // 2027: 28 March and 31 October, both at 01:00 UTC.
        for (unix, offset) in [
            (1_798_761_600, 3_600), // 1 January 2027
            (1_806_195_599, 3_600),
            (1_806_195_600, 7_200),
            (1_824_944_399, 7_200),
            (1_824_944_400, 3_600),
            (1_835_395_200, 3_600), // 29 February 2028
        ] {
            assert_eq!(local_offset(unix), offset, "{unix}");
        }
    }

    #[test]
    fn repeating_timers_keep_their_local_time() {
        // Saturday, 27 March 2027, 20:15 in Vienna. Summer time starts that night.
        let saturday = 1_806_174_900;
        assert_eq!(
            next_start(saturday, Repeat::Daily),
            Some(saturday + DAY - 3_600)
        );
        assert_eq!(
            next_start(saturday, Repeat::Weekdays),
            Some(saturday + 2 * DAY - 3_600)
        );
        assert_eq!(
            next_start(saturday, Repeat::Weekly),
            Some(saturday + 7 * DAY - 3_600)
        );
        assert_eq!(next_start(saturday, Repeat::Once), None);
        // Friday to Monday
        assert_eq!(
            next_start(saturday - 8 * DAY, Repeat::Weekdays),
            Some(saturday - 5 * DAY)
        );
    }

    #[test]
    fn finished_repeating_timer_plans_the_next_one() {
        let mut store = TimerStore::default();
        let start = 1_798_900_000;
        let id = store.add(1, "ZIB", start, 1_200).id;
        store.get_mut(id).unwrap().repeat = Repeat::Daily;
        assert!(!store.renew(start + 100));
        store.get_mut(id).unwrap().status = TimerStatus::Done;
        assert!(store.renew(start + 1_300));
        assert!(!store.renew(start + 1_300));
        assert_eq!(store.timers.len(), 2);
        assert_eq!(store.timers[1].start_unix, start + DAY);
        assert_eq!(store.timers[1].repeat, Repeat::Daily);
        // The computer was off for a week.
        store.expire(start + 7 * DAY + 5_000);
        store.renew(start + 7 * DAY + 5_000);
        assert_eq!(store.timers[2].start_unix, start + 8 * DAY);
    }

    #[test]
    fn series_plans_each_event_once() {
        let mut store = TimerStore::default();
        let id = store.add_series(tatort(false));
        assert_eq!(store.add_series(tatort(false)), id);
        let events = [
            broadcast(10_000, "tatort ", "Folge 1"),
            broadcast(50_000, "Tatort: Im Nebel", "Folge 1"),
            broadcast(20_000, "Tatortreiniger", ""),
            broadcast(1_000, "Tatort", "vorbei"),
        ];
        assert!(store.plan_series(id, &events, 9_000));
        assert!(!store.plan_series(id, &events, 9_000));
        assert_eq!(store.timers.len(), 2);
        assert_eq!(store.timers[0].start_unix, 9_700);
        assert_eq!(store.timers[0].duration_seconds, 4_500);
        // Moved by ten minutes
        assert!(store.plan_series(id, &[broadcast(50_600, "Tatort", "Folge 1")], 9_000));
        assert_eq!(store.timers[1].start_unix, 50_300);
        // A cancelled event stays cancelled.
        let first = store.timers[0].id;
        assert!(store.remove(first));
        assert!(!store.plan_series(id, &events[..1], 9_000));
        assert!(store.due(10_000).next().is_none());
        assert!(store.remove_series(id));
        assert!(store.timers.is_empty());
    }

    #[test]
    fn series_can_skip_repeats() {
        let mut store = TimerStore::default();
        let id = store.add_series(tatort(true));
        let events = [
            broadcast(10_000, "Tatort", "Folge 1"),
            broadcast(50_000, "Tatort", "Folge 1"),
            broadcast(90_000, "Tatort", "Folge 2"),
            broadcast(130_000, "Tatort", ""),
            broadcast(170_000, "Tatort", ""),
        ];
        store.plan_series(id, &events, 0);
        let starts: Vec<u64> = store.timers.iter().map(|timer| timer.start_unix).collect();
        assert_eq!(starts, [9_700, 89_700, 129_700, 169_700]);
    }

    #[test]
    fn search_orders_find_events_on_any_channel() {
        let mut store = TimerStore::default();
        let id = store.add_series(Series {
            service_id: 0,
            title: "formel 1".into(),
            ..tatort(false)
        });
        let on = |service_id, event| Broadcast {
            service_id,
            ..event
        };
        let events = [
            on(4, broadcast(10_000, "Motorsport: Formel 1, Rennen", "")),
            on(5, broadcast(10_000, "Motorsport: Formel 1, Rennen", "")),
            on(6, broadcast(10_100, "Formel 1 Countdown", "")),
            on(6, broadcast(90_000, "Nachrichten", "")),
        ];
        assert!(store.plan_series(id, &events, 0));
        assert!(!store.plan_series(id, &events, 0));
        let channels: Vec<u32> = store.timers.iter().map(|timer| timer.service_id).collect();
        assert_eq!(channels, [4, 6]);
        let many: Vec<Broadcast> = (1..100)
            .map(|day| broadcast(day * DAY, "Formel 1", ""))
            .collect();
        store.plan_series(id, &many, 0);
        assert_eq!(store.timers.len(), MAX_PLANNED);
    }

    #[test]
    fn old_timer_files_still_load() {
        let text = r#"{"next_id":2,"timers":[{"id":1,"service_id":4,"start_unix":5}]}"#;
        let store: TimerStore = serde_json::from_str(text).unwrap();
        assert_eq!(store.timers[0].repeat, Repeat::Once);
        assert_eq!(Repeat::from_name("weekly"), Some(Repeat::Weekly));
        assert_eq!(Repeat::from_name("x"), None);
    }
}
