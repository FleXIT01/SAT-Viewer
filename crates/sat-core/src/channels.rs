use crate::error::{Error, Result};
use crate::model::{Satellite, Service};
use crate::scan::ScanOutcome;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const DATABASE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelDatabase {
    pub version: u32,
    #[serde(default)]
    pub updated_unix: u64,
    #[serde(default)]
    pub satellites: Vec<Satellite>,
    #[serde(default)]
    pub services: Vec<Service>,
}

impl Default for ChannelDatabase {
    fn default() -> Self {
        ChannelDatabase {
            version: DATABASE_VERSION,
            updated_unix: 0,
            satellites: Vec::new(),
            services: Vec::new(),
        }
    }
}

/// Network tables and start lists differ slightly in the frequency they name.
fn is_same_service(a: &Service, b: &Service) -> bool {
    a.service_id == b.service_id
        && (a.transponder.key() == b.transponder.key()
            || (a.transport_stream_id == b.transport_stream_id
                && a.transponder.polarization == b.transponder.polarization
                && a.transponder.stream_id == b.transponder.stream_id
                && a.transponder
                    .frequency_hz
                    .abs_diff(b.transponder.frequency_hz)
                    <= 2_000_000))
}

pub fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    save_text(path, &serde_json::to_string_pretty(value)?)
}

/// Replaces the file in one step, so that an interruption keeps the old one.
pub fn save_text(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let temporary = temporary_path(path);
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeStats {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
}

impl ChannelDatabase {
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => {
                let mut database: ChannelDatabase = serde_json::from_str(&text)?;
                // Older versions stored control codes.
                for service in &mut database.services {
                    service.name = crate::charset::clean(&service.name);
                    service.provider = crate::charset::clean(&service.provider);
                }
                database.remove_duplicates();
                Ok(database)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(Error::Io(err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        save_json(path, self)
    }

    pub fn merge_outcome(&mut self, outcome: &ScanOutcome, now_unix: u64) -> MergeStats {
        let mut stats = MergeStats::default();
        for satellite in outcome
            .discovered_transponders
            .iter()
            .filter_map(|transponder| {
                transponder
                    .orbital_position_tenths
                    .map(|position| (position, transponder))
            })
        {
            if self
                .satellites
                .iter()
                .all(|existing| existing.orbital_position_tenths != satellite.0)
            {
                self.satellites
                    .push(Satellite::new("Unbenannt", satellite.0));
            }
        }
        for service in &outcome.services {
            let existing = self
                .services
                .iter_mut()
                .find(|candidate| is_same_service(candidate, service));
            match existing {
                Some(target) => {
                    let changed = target.name != service.name
                        || target.provider != service.provider
                        || target.pmt_pid != service.pmt_pid
                        || target.scrambled != service.scrambled
                        || target.ca_system_ids != service.ca_system_ids
                        || target.streams.len() != service.streams.len();
                    target.name = service.name.clone();
                    target.provider = service.provider.clone();
                    target.pmt_pid = service.pmt_pid;
                    target.pcr_pid = service.pcr_pid;
                    target.service_type = service.service_type;
                    target.scrambled = service.scrambled;
                    target.ca_system_ids = service.ca_system_ids.clone();
                    target.streams = service.streams.clone();
                    target.last_seen_unix = now_unix;
                    if target.lcn.is_none() {
                        target.lcn = service.lcn;
                    }
                    if service.favorite {
                        target.favorite = true;
                    }
                    target.hidden = target.hidden && service.hidden;
                    if changed {
                        stats.updated += 1;
                    } else {
                        stats.unchanged += 1;
                    }
                }
                None => {
                    let mut inserted = service.clone();
                    inserted.last_seen_unix = now_unix;
                    self.services.push(inserted);
                    stats.added += 1;
                }
            }
        }
        self.updated_unix = now_unix;
        stats
    }

    /// Merges entries that an earlier version stored twice.
    fn remove_duplicates(&mut self) {
        let mut services: Vec<Service> = Vec::with_capacity(self.services.len());
        for service in self.services.drain(..) {
            match services
                .iter_mut()
                .find(|known| is_same_service(known, &service))
            {
                Some(known) => {
                    let favorite = known.favorite || service.favorite;
                    // Network id 0 marks tuning data that did not come from the network.
                    if known.original_network_id == 0 && service.original_network_id != 0 {
                        *known = service;
                    }
                    known.favorite = favorite;
                }
                None => services.push(service),
            }
        }
        self.services = services;
    }

    pub fn visible(&self) -> Vec<&Service> {
        self.sorted()
            .into_iter()
            .filter(|service| !service.hidden)
            .collect()
    }

    pub fn favorites(&self) -> Vec<&Service> {
        self.sorted()
            .into_iter()
            .filter(|service| service.favorite && !service.hidden)
            .collect()
    }

    pub fn set_flags(&mut self, id: u32, favorite: Option<bool>, hidden: Option<bool>) -> bool {
        let Some(service) = self.services.iter_mut().find(|service| service.id == id) else {
            return false;
        };
        if let Some(favorite) = favorite {
            service.favorite = favorite;
        }
        if let Some(hidden) = hidden {
            service.hidden = hidden;
        }
        true
    }

    /// Numbers the given services in this order. The others follow.
    pub fn set_order(&mut self, ids: &[u32]) {
        for service in &mut self.services {
            service.position = ids
                .iter()
                .position(|id| *id == service.id)
                .map(|index| index as u32 + 1);
        }
    }

    /// Takes over what the user set in `current` while a scan was running.
    pub fn keep_user_settings(&mut self, current: &ChannelDatabase) {
        for service in &mut self.services {
            if let Some(known) = current.by_id(service.id) {
                service.favorite = known.favorite;
                service.hidden = known.hidden;
                service.custom_name = known.custom_name.clone();
                service.position = known.position;
            }
        }
    }

    pub fn sorted(&self) -> Vec<&Service> {
        let mut services: Vec<&Service> = self.services.iter().collect();
        services.sort_by_key(|service| {
            (
                service.position.unwrap_or(u32::MAX),
                service.lcn.unwrap_or(u16::MAX),
                service.display_name().to_lowercase(),
            )
        });
        services
    }

    pub fn tv(&self) -> Vec<&Service> {
        self.sorted()
            .into_iter()
            .filter(|service| service.is_tv())
            .collect()
    }

    pub fn radio(&self) -> Vec<&Service> {
        self.sorted()
            .into_iter()
            .filter(|service| service.is_radio())
            .collect()
    }

    pub fn by_id(&self, id: u32) -> Option<&Service> {
        self.services.iter().find(|service| service.id == id)
    }

    pub fn by_lcn(&self, lcn: u16) -> Option<&Service> {
        self.services
            .iter()
            .find(|service| service.lcn == Some(lcn))
    }

    pub fn search(&self, needle: &str) -> Vec<&Service> {
        let needle = needle.to_lowercase();
        self.sorted()
            .into_iter()
            .filter(|service| {
                service.name.to_lowercase().contains(&needle)
                    || service.provider.to_lowercase().contains(&needle)
            })
            .collect()
    }

    pub fn cam_services(&self) -> Vec<&Service> {
        self.services
            .iter()
            .filter(|service| service.requires_cam())
            .collect()
    }

    pub fn remove_service(&mut self, id: u32) -> bool {
        let before = self.services.len();
        self.services.retain(|service| service.id != id);
        before != self.services.len()
    }

    pub fn remove_transponder(&mut self, key: &str) -> usize {
        let before = self.services.len();
        self.services
            .retain(|service| service.transponder.key() != key);
        before - self.services.len()
    }

    pub fn transponders(&self) -> Vec<crate::model::Transponder> {
        let mut transponders: Vec<crate::model::Transponder> = Vec::new();
        for service in &self.services {
            if transponders
                .iter()
                .all(|existing| existing.key() != service.transponder.key())
            {
                transponders.push(service.transponder.clone());
            }
        }
        transponders
    }
}

fn temporary_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Polarization, StreamKind, Transponder};
    use crate::scan::EpgEntry;

    fn service(service_id: u16, name: &str, lcn: Option<u16>) -> Service {
        Service {
            id: crate::scan::derive_service_id(&transponder(), service_id),
            name: name.to_string(),
            provider: "ORF".to_string(),
            service_id,
            transport_stream_id: 1,
            original_network_id: 1,
            pmt_pid: 0x0064,
            pcr_pid: Some(0x0065),
            service_type: 0x19,
            scrambled: false,
            ca_system_ids: Vec::new(),
            lcn,
            transponder: transponder(),
            streams: vec![crate::model::ElementaryStream {
                pid: 0x0065,
                stream_type: 0x1B,
                language: None,
                description: None,
                kind: StreamKind::Video,
            }],
            last_seen_unix: 0,
            favorite: false,
            hidden: false,
            custom_name: None,
            position: None,
        }
    }

    fn transponder() -> Transponder {
        Transponder::new(12_692_000_000, Polarization::Horizontal, 22_000_000)
    }

    fn outcome(services: Vec<Service>) -> ScanOutcome {
        ScanOutcome {
            transponder: transponder(),
            transport_stream_id: 1,
            original_network_id: 1,
            network_name: Some("ORF".to_string()),
            services,
            discovered_transponders: Vec::new(),
            epg: Vec::<EpgEntry>::new(),
        }
    }

    #[test]
    fn merge_adds_then_updates_without_duplicates() {
        let mut database = ChannelDatabase::default();
        let first = database.merge_outcome(&outcome(vec![service(1, "ORF1", Some(2))]), 100);
        assert_eq!(first.added, 1);
        let mut renamed = service(1, "ORF eins", None);
        renamed.scrambled = true;
        let second = database.merge_outcome(&outcome(vec![renamed]), 200);
        assert_eq!(second.updated, 1);
        assert_eq!(database.services.len(), 1);
        assert_eq!(database.services[0].name, "ORF eins");
        assert!(database.services[0].scrambled);
        assert_eq!(database.services[0].lcn, Some(2));
        assert_eq!(database.updated_unix, 200);
    }

    #[test]
    fn merge_reports_unchanged_entries() {
        let mut database = ChannelDatabase::default();
        database.merge_outcome(&outcome(vec![service(1, "ORF1", Some(1))]), 10);
        let stats = database.merge_outcome(&outcome(vec![service(1, "ORF1", Some(1))]), 20);
        assert_eq!(stats.unchanged, 1);
        assert_eq!(stats.updated, 0);
        assert_eq!(stats.added, 0);
    }

    #[test]
    fn sorting_prefers_lcn_then_name() {
        let mut database = ChannelDatabase::default();
        database.merge_outcome(
            &outcome(vec![
                service(3, "Zebra", None),
                service(2, "Alpha", Some(9)),
                service(1, "Beta", Some(1)),
            ]),
            0,
        );
        let names: Vec<String> = database.sorted().iter().map(|s| s.name.clone()).collect();
        assert_eq!(names, vec!["Beta", "Alpha", "Zebra"]);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let directory = std::env::temp_dir().join(format!("satviewer-test-{}", std::process::id()));
        let path = directory.join("channels.json");
        let mut database = ChannelDatabase::default();
        database.merge_outcome(&outcome(vec![service(1, "ORF1", Some(2))]), 42);
        database.save(&path).unwrap();
        let loaded = ChannelDatabase::load(&path).unwrap();
        assert_eq!(loaded.services.len(), 1);
        assert_eq!(loaded.services[0].name, "ORF1");
        assert_eq!(loaded.updated_unix, 42);
        fs::remove_file(&path).ok();
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn missing_database_file_yields_default() {
        let path =
            std::env::temp_dir().join(format!("satviewer-missing-{}.json", std::process::id()));
        let loaded = ChannelDatabase::load(&path).unwrap();
        assert!(loaded.services.is_empty());
    }

    #[test]
    fn search_and_lookup_helpers() {
        let mut database = ChannelDatabase::default();
        database.merge_outcome(
            &outcome(vec![service(1, "ORF1", Some(2)), service(2, "FM4", None)]),
            0,
        );
        assert_eq!(database.search("orf").len(), 2);
        assert_eq!(database.search("orf1").len(), 1);
        assert!(database.by_lcn(2).is_some());
        assert_eq!(database.transponders().len(), 1);
        assert!(database.remove_service(service(1, "ORF1", Some(2)).id));
        assert_eq!(database.services.len(), 1);
    }

    #[test]
    fn slightly_different_frequencies_are_the_same_service() {
        let mut database = ChannelDatabase::default();
        database.merge_outcome(&outcome(vec![service(1, "ORF1", None)]), 1);
        let mut shifted = service(1, "ORF1", None);
        shifted.transponder.frequency_hz += 250_000;
        assert_eq!(
            database
                .merge_outcome(&outcome(vec![shifted.clone()]), 2)
                .added,
            0
        );
        shifted.favorite = true;
        database.services.push(shifted);
        database.remove_duplicates();
        assert_eq!(database.services.len(), 1);
        assert!(database.services[0].favorite);
    }

    #[test]
    fn user_order_and_names_survive_a_scan() {
        let mut current = ChannelDatabase::default();
        let scanned = outcome(vec![
            service(1, "Alpha", None),
            service(2, "Beta", None),
            service(3, "Gamma", None),
        ]);
        current.merge_outcome(&scanned, 1);
        let id = |database: &ChannelDatabase, name: &str| {
            let found = database.services.iter().find(|s| s.name == name);
            found.unwrap().id
        };
        let (beta, gamma) = (id(&current, "Beta"), id(&current, "Gamma"));
        let mut after_scan = current.clone();
        current.set_order(&[gamma, beta]);
        current.services[0].custom_name = Some("Eigener Name".into());
        after_scan.merge_outcome(&scanned, 2);
        after_scan.keep_user_settings(&current);
        let names: Vec<String> = after_scan
            .sorted()
            .iter()
            .map(|service| service.display_name())
            .collect();
        assert_eq!(names, vec!["Gamma", "Beta", "Eigener Name"]);
    }
}
