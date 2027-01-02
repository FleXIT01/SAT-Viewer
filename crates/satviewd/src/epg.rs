//! Programme guide collected from all received transponders.

use sat_core::error::Result;
use sat_core::model::Service;
use sat_core::psi::EitInfo;
use sat_core::scan::EpgEntry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Ended events stay this long, so that the guide can show the past hours.
const KEEP_ENDED_SECONDS: i64 = 3 * 3600;
/// A transponder is read again after this time.
pub const REFRESH_SECONDS: u64 = 4 * 3600;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct EpgStore {
    /// Events by "transport stream-service", sorted by start time.
    #[serde(default)]
    services: BTreeMap<String, Vec<EpgEntry>>,
    /// Time of the last collection by transponder key.
    #[serde(default)]
    collected: BTreeMap<String, u64>,
}

fn key(transport_stream_id: u16, service_id: u16) -> String {
    format!("{transport_stream_id}-{service_id}")
}

fn end(event: &EpgEntry) -> i64 {
    event.start_unix + i64::from(event.duration_seconds)
}

impl EpgStore {
    /// The guide can be received again, so a damaged file is not an error.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    /// Adds the events of a section. Newer data replaces what it overlaps.
    pub fn merge(&mut self, eit: &EitInfo<'_>) {
        let entries = eit.events.iter().filter_map(EpgEntry::from_eit);
        let events = self
            .services
            .entry(key(eit.transport_stream_id, eit.service_id))
            .or_default();
        for entry in entries.filter(|entry| entry.duration_seconds > 0) {
            if events.contains(&entry) {
                continue;
            }
            events.retain(|known| {
                known.event_id != entry.event_id
                    && (end(known) <= entry.start_unix || known.start_unix >= end(&entry))
            });
            let index = events.partition_point(|known| known.start_unix < entry.start_unix);
            events.insert(index, entry);
        }
    }

    pub fn finish_collection(&mut self, transponder: &str, now: u64) {
        self.collected.insert(transponder.to_string(), now);
        for events in self.services.values_mut() {
            events.retain(|event| end(event) > now as i64 - KEEP_ENDED_SECONDS);
        }
        self.services.retain(|_, events| !events.is_empty());
    }

    pub fn is_stale(&self, transponder: &str, max_age: u64, now: u64) -> bool {
        self.collected
            .get(transponder)
            .map_or(true, |time| time + max_age <= now)
    }

    /// Makes the next collection read every transponder again.
    pub fn expire(&mut self) {
        self.collected.clear();
    }

    /// Coming events that contain all words. Matches in the title come first.
    pub fn search<'a>(
        &'a self,
        services: &[&Service],
        query: &str,
        now: i64,
        limit: usize,
    ) -> Vec<(u32, &'a EpgEntry)> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        for service in services {
            for event in self.events(service, now, i64::MAX) {
                let title = event.name.to_lowercase();
                let in_title = words.iter().all(|word| title.contains(word));
                if in_title || {
                    let text = event.text.to_lowercase();
                    words
                        .iter()
                        .all(|word| title.contains(word) || text.contains(word))
                } {
                    found.push((!in_title, event.start_unix, service.id, event));
                }
            }
        }
        found.sort_by_key(|entry| (entry.0, entry.1));
        found.truncate(limit);
        found
            .into_iter()
            .map(|(_, _, service, event)| (service, event))
            .collect()
    }

    /// Events of a service that overlap the given period.
    pub fn events(&self, service: &Service, from: i64, until: i64) -> Vec<&EpgEntry> {
        self.services
            .get(&key(service.transport_stream_id, service.service_id))
            .into_iter()
            .flatten()
            .filter(|event| event.start_unix < until && end(event) > from)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_core::psi::{Descriptor, EitEvent};

    const MIDNIGHT: i64 = 1_704_067_200;

    fn merge(store: &mut EpgStore, event_id: u16, hour: u8, hours: u8, name: &str) {
        let mut data = vec![b'd', b'e', b'u', name.len() as u8];
        data.extend_from_slice(name.as_bytes());
        data.push(0);
        store.merge(&EitInfo {
            service_id: 7,
            transport_stream_id: 1,
            original_network_id: 1,
            events: vec![EitEvent {
                service_id: 7,
                event_id,
                start_time_bcd: [0xEB, 0x96, hour, 0, 0],
                duration_bcd: [hours, 0, 0],
                running_status: 0,
                descriptors: vec![Descriptor {
                    tag: 0x4D,
                    data: &data,
                }],
            }],
        });
    }

    fn names(store: &EpgStore) -> Vec<&str> {
        store.services["1-7"]
            .iter()
            .map(|event| event.name.as_str())
            .collect()
    }

    #[test]
    fn changed_programme_replaces_overlapping_events() {
        let mut store = EpgStore::default();
        merge(&mut store, 2, 0x03, 2, "Film");
        merge(&mut store, 1, 0x01, 1, "News");
        merge(&mut store, 1, 0x01, 1, "News");
        assert_eq!(names(&store), ["News", "Film"]);
        merge(&mut store, 9, 0x04, 2, "Sport");
        assert_eq!(names(&store), ["News", "Sport"]);
        merge(&mut store, 9, 0x07, 2, "Sport");
        assert_eq!(store.services["1-7"][1].start_unix, MIDNIGHT + 7 * 3600);
    }

    #[test]
    fn old_events_disappear_and_collections_expire() {
        let mut store = EpgStore::default();
        merge(&mut store, 1, 0x01, 1, "News");
        merge(&mut store, 2, 0x03, 2, "Film");
        let now = (MIDNIGHT + 6 * 3600) as u64;
        assert!(store.is_stale("a", 60, now));
        store.finish_collection("a", now);
        assert_eq!(names(&store), ["Film"]);
        assert!(!store.is_stale("a", 60, now + 59));
        assert!(store.is_stale("a", 60, now + 60));
    }
}
