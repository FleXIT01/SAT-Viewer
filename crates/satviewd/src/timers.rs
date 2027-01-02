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
        });
        self.timers.last_mut().expect("gerade eingefügt")
    }

    /// Names of the unfinished timers that overlap the given one. There is one tuner.
    pub fn conflicts(&self, id: u32) -> Vec<String> {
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
                    && matches!(timer.status, TimerStatus::Planned | TimerStatus::Running)
                    && timer.start_unix < end(new)
                    && new.start_unix < end(timer)
            })
            .map(|timer| timer.name.clone())
            .collect()
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.timers.len();
        self.timers.retain(|timer| timer.id != id);
        before != self.timers.len()
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Timer> {
        self.timers.iter_mut().find(|timer| timer.id == id)
    }

    /// Returns the earliest timer to record now.
    pub fn due(&self, now_unix: u64) -> Option<&Timer> {
        self.sorted().into_iter().find(|timer| {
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
        assert!(store.due(99).is_none());
        assert_eq!(store.due(159).unwrap().name, "A");
        assert!(store.due(160).is_none());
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
        assert_eq!(store.conflicts(id), ["A"]);
        store.timers[0].status = TimerStatus::Done;
        assert!(store.conflicts(id).is_empty());
    }

    #[test]
    fn interrupted_recordings_are_planned_again() {
        let mut store = TimerStore::default();
        let id = store.add(1, "A", 100, 60).id;
        store.get_mut(id).unwrap().status = TimerStatus::Running;
        store.resume_interrupted();
        assert_eq!(store.due(120).unwrap().id, id);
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
}
