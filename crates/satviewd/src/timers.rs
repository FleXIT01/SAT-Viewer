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
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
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

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.timers.len();
        self.timers.retain(|timer| timer.id != id);
        before != self.timers.len()
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Timer> {
        self.timers.iter_mut().find(|timer| timer.id == id)
    }

    pub fn due(&self, now_unix: u64) -> Vec<Timer> {
        self.timers
            .iter()
            .filter(|timer| timer.status == TimerStatus::Planned && timer.start_unix <= now_unix)
            .cloned()
            .collect()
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
        let due = store.due(1_000);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].name, "A");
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
