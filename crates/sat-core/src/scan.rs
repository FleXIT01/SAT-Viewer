use crate::charset;
use crate::error::{Error, Result};
use crate::model::{
    DeliverySystem, ElementaryStream, Fec, Modulation, Pilot, Polarization, RollOff, Service,
    StreamKind, Transponder,
};
use crate::psi::{self, RawSection};
use crate::tuner::{lock_with_retries, SectionSource, Tuner};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub section_timeout: Duration,
    pub total_timeout: Duration,
    pub collect_lcn: bool,
    pub collect_nit: bool,
    pub lock_poll: Duration,
    pub lock_attempts: u32,
}

impl Default for ScanOptions {
    fn default() -> Self {
        ScanOptions {
            section_timeout: Duration::from_millis(500),
            total_timeout: Duration::from_secs(12),
            collect_lcn: true,
            collect_nit: true,
            lock_poll: Duration::from_millis(250),
            lock_attempts: 2,
        }
    }
}

const QUIET_TIME: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SectionAction {
    pub request_pmts: Vec<u16>,
    pub discovered_transponders: Vec<Transponder>,
}

#[derive(Debug, Clone, PartialEq)]
struct ProgramState {
    pmt_pid: u16,
    pcr_pid: Option<u16>,
    ca_system_ids: Vec<u16>,
    streams: Vec<ElementaryStream>,
    pmt_seen: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct SdtInfo {
    name: String,
    provider: String,
    service_type: u8,
    free_ca_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpgEntry {
    pub service_id: u16,
    pub event_id: u16,
    pub start_unix: i64,
    pub duration_seconds: u32,
    pub name: String,
    pub text: String,
}

impl EpgEntry {
    pub fn from_eit(event: &psi::EitEvent<'_>) -> Option<Self> {
        let short = event.short_event()?;
        let (start, duration) = psi::bcd_time_to_unix(event.start_time_bcd, event.duration_bcd)?;
        let mut text = charset::decode(short.text);
        let extended: String = event
            .extended_texts()
            .into_iter()
            .map(charset::decode)
            .collect();
        if !extended.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&extended);
        }
        Some(EpgEntry {
            service_id: event.service_id,
            event_id: event.event_id,
            start_unix: start,
            duration_seconds: duration,
            name: charset::decode(short.event_name),
            text,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanOutcome {
    pub transponder: Transponder,
    pub transport_stream_id: u16,
    pub original_network_id: u16,
    pub network_name: Option<String>,
    pub services: Vec<Service>,
    pub discovered_transponders: Vec<Transponder>,
    pub epg: Vec<EpgEntry>,
}

#[derive(Debug)]
pub struct ScanCollector {
    transponder: Transponder,
    transport_stream_id: u16,
    original_network_id: u16,
    network_name: Option<String>,
    programs: BTreeMap<u16, ProgramState>,
    sdt: BTreeMap<u16, SdtInfo>,
    lcn: BTreeMap<u16, u16>,
    discovered_transponders: Vec<Transponder>,
    nit_version: Option<(u16, u8)>,
    nit_sections: HashSet<u8>,
    nit_last_section: u8,
    epg: Vec<EpgEntry>,
    collect_lcn: bool,
}

impl ScanCollector {
    pub fn new(transponder: Transponder) -> Self {
        ScanCollector {
            transponder,
            transport_stream_id: 0,
            original_network_id: 0,
            network_name: None,
            programs: BTreeMap::new(),
            sdt: BTreeMap::new(),
            lcn: BTreeMap::new(),
            discovered_transponders: Vec::new(),
            nit_version: None,
            nit_sections: HashSet::new(),
            nit_last_section: 0,
            epg: Vec::new(),
            collect_lcn: true,
        }
    }

    pub fn with_lcn(mut self, collect: bool) -> Self {
        self.collect_lcn = collect;
        self
    }

    pub fn transponder(&self) -> &Transponder {
        &self.transponder
    }

    pub fn pending_pmts(&self) -> Vec<u16> {
        self.programs
            .values()
            .filter(|program| !program.pmt_seen)
            .map(|program| program.pmt_pid)
            .collect()
    }

    pub fn is_complete(&self) -> bool {
        !self.programs.is_empty()
            && self
                .programs
                .iter()
                .all(|(id, program)| program.pmt_seen && self.sdt.contains_key(id))
    }

    /// Changes whenever the collector learns something about the transponder.
    fn progress(&self) -> (usize, usize, usize, usize) {
        let pmts = self.programs.values().filter(|program| program.pmt_seen);
        (
            self.programs.len(),
            pmts.count(),
            self.sdt.len(),
            self.nit_sections.len(),
        )
    }

    fn has_services(&self) -> bool {
        !self.programs.is_empty() && !self.sdt.is_empty()
    }

    fn nit_complete(&self) -> bool {
        !self.discovered_transponders.is_empty()
            && self.nit_sections.len() == usize::from(self.nit_last_section) + 1
    }

    pub fn on_section(&mut self, raw: &RawSection) -> SectionAction {
        let mut action = SectionAction::default();
        let Some(section) = raw.parse() else {
            return action;
        };
        if !section.current_next {
            return action;
        }
        match section.table_id {
            psi::TABLE_ID_PAT => {
                self.transport_stream_id = section.table_id_extension;
                for entry in psi::parse_pat(section.payload) {
                    let state = self
                        .programs
                        .entry(entry.program_number)
                        .or_insert(ProgramState {
                            pmt_pid: entry.pid,
                            pcr_pid: None,
                            ca_system_ids: Vec::new(),
                            streams: Vec::new(),
                            pmt_seen: false,
                        });
                    if state.pmt_pid != entry.pid {
                        state.pmt_pid = entry.pid;
                        state.pmt_seen = false;
                    }
                }
                action.request_pmts = self.pending_pmts();
            }
            psi::TABLE_ID_PMT => {
                let program_number = section.table_id_extension;
                if let Some(pmt) = psi::parse_pmt(section.payload) {
                    let ca_ids = pmt.ca_system_ids();
                    let streams: Vec<ElementaryStream> = pmt
                        .streams
                        .iter()
                        .map(|stream| {
                            let kind = if stream.stream_type == 0x06
                                && stream.descriptors.iter().any(|d| d.tag == 0x56)
                            {
                                StreamKind::Teletext
                            } else {
                                StreamKind::from_stream_type(stream.stream_type)
                            };
                            ElementaryStream {
                                pid: stream.pid,
                                stream_type: stream.stream_type,
                                language: stream
                                    .descriptors
                                    .iter()
                                    .find(|d| d.tag == 0x0A)
                                    .and_then(|d| charset::decode_or_empty(d.data)),
                                description: None,
                                kind,
                            }
                        })
                        .collect();
                    let state = self.programs.entry(program_number).or_insert(ProgramState {
                        pmt_pid: 0,
                        pcr_pid: None,
                        ca_system_ids: Vec::new(),
                        streams: Vec::new(),
                        pmt_seen: false,
                    });
                    state.pcr_pid = Some(pmt.pcr_pid);
                    state.ca_system_ids = ca_ids;
                    state.streams = streams;
                    state.pmt_seen = true;
                }
            }
            psi::TABLE_ID_SDT_ACTUAL => {
                if let Some(id) = section.payload.get(..2) {
                    self.original_network_id = u16::from_be_bytes([id[0], id[1]]);
                }
                for entry in psi::parse_sdt(section.payload) {
                    let Some(descriptor) = entry.service_descriptor() else {
                        continue;
                    };
                    self.sdt.insert(
                        entry.service_id,
                        SdtInfo {
                            name: charset::decode(descriptor.service_name),
                            provider: charset::decode(descriptor.provider_name),
                            service_type: descriptor.service_type,
                            free_ca_mode: entry.free_ca_mode,
                        },
                    );
                }
            }
            psi::TABLE_ID_BAT if self.collect_lcn => {
                if let Some(bat) = psi::parse_bat(section.payload) {
                    for transport in bat.transports {
                        for descriptor in transport
                            .descriptors
                            .iter()
                            .filter(|d| d.tag == psi::DESCRIPTOR_LOGICAL_CHANNEL)
                        {
                            for channel in psi::parse_logical_channel_descriptor(descriptor.data) {
                                self.lcn
                                    .insert(channel.service_id, channel.logical_channel_number);
                            }
                        }
                    }
                }
            }
            psi::TABLE_ID_NIT_ACTUAL => {
                if let Some(nit) = psi::parse_nit(section.payload) {
                    let version = (section.table_id_extension, section.version);
                    if self.nit_version != Some(version) {
                        self.nit_version = Some(version);
                        self.nit_sections.clear();
                        self.discovered_transponders.clear();
                    }
                    if section.section_number > section.last_section_number
                        || !self.nit_sections.insert(section.section_number)
                    {
                        return action;
                    }
                    self.nit_last_section = section.last_section_number;
                    self.network_name = nit
                        .network_descriptors
                        .iter()
                        .find(|d| d.tag == psi::DESCRIPTOR_SERVICE)
                        .and_then(|d| psi::parse_service_descriptor(d.data))
                        .map(|d| charset::decode(d.provider_name));
                    for transport in &nit.transports {
                        for system in transport.satellite_delivery_systems() {
                            let mut transponder = Transponder::new(
                                system.frequency_hz,
                                Polarization::from_si_bits(system.polarization)
                                    .unwrap_or(Polarization::Horizontal),
                                system.symbol_rate,
                            );
                            transponder.system = if system.modulation_system == 0 {
                                DeliverySystem::DvbS
                            } else {
                                DeliverySystem::DvbS2
                            };
                            transponder.diseqc = self.transponder.diseqc;
                            transponder.fec = Fec::from_si_byte(system.fec_inner);
                            transponder.modulation =
                                Modulation::from_si_byte(system.modulation_type);
                            transponder.roll_off = RollOff::from_si_byte(system.roll_off);
                            transponder.pilot = match system.modulation_type {
                                1 => Pilot::Off,
                                _ => Pilot::Auto,
                            };
                            transponder.orbital_position_tenths =
                                Some(system.orbital_position_tenths);
                            if self
                                .discovered_transponders
                                .iter()
                                .all(|existing| existing.key() != transponder.key())
                            {
                                self.discovered_transponders.push(transponder);
                            }
                        }
                    }
                    action.discovered_transponders = self.discovered_transponders.clone();
                }
            }
            psi::TABLE_ID_EIT_PF_ACTUAL => {
                if let Some(eit) = psi::parse_eit(&section) {
                    self.epg
                        .extend(eit.events.iter().filter_map(EpgEntry::from_eit));
                }
            }
            _ => {}
        }
        action
    }

    pub fn finish(self, now_unix: u64) -> ScanOutcome {
        let mut services = Vec::new();
        for (program_number, state) in &self.programs {
            let sdt = self.sdt.get(program_number);
            let ca_system_ids = state.ca_system_ids.clone();
            let scrambled =
                !ca_system_ids.is_empty() || sdt.map(|s| s.free_ca_mode).unwrap_or(false);
            let service = Service {
                id: derive_service_id(&self.transponder, *program_number),
                name: sdt.map(|s| s.name.clone()).unwrap_or_default(),
                provider: sdt.map(|s| s.provider.clone()).unwrap_or_default(),
                service_id: *program_number,
                transport_stream_id: self.transport_stream_id,
                original_network_id: self.original_network_id,
                pmt_pid: state.pmt_pid,
                pcr_pid: state.pcr_pid,
                service_type: sdt.map(|s| s.service_type).unwrap_or(0x01),
                scrambled,
                ca_system_ids,
                lcn: if self.collect_lcn {
                    self.lcn.get(program_number).copied()
                } else {
                    None
                },
                transponder: self.transponder.clone(),
                streams: state.streams.clone(),
                last_seen_unix: now_unix,
                favorite: false,
                hidden: false,
                custom_name: None,
                position: None,
            };
            services.push(service);
        }
        services.sort_by_key(|service| (service.lcn.unwrap_or(u16::MAX), service.service_id));
        ScanOutcome {
            transponder: self.transponder,
            transport_stream_id: self.transport_stream_id,
            original_network_id: self.original_network_id,
            network_name: self.network_name,
            services,
            discovered_transponders: self.discovered_transponders,
            epg: self.epg,
        }
    }
}

pub fn derive_service_id(transponder: &Transponder, service_id: u16) -> u32 {
    let key = format!("{}:{}", transponder.key(), service_id);
    let mut hash: u32 = 0x811C_9DC5;
    for byte in key.as_bytes() {
        hash ^= *byte as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

pub fn scan_transponder<T: Tuner, S: SectionSource>(
    tuner: &mut T,
    source: &mut S,
    transponder: &Transponder,
    options: &ScanOptions,
) -> Result<ScanOutcome> {
    let lock = lock_with_retries(tuner, transponder, options.lock_attempts, options.lock_poll)?;
    if !lock.lock {
        return Err(Error::Tuner(format!(
            "Kein Lock auf {} (Signal: {})",
            transponder.describe(),
            lock.has_signal
        )));
    }
    source.watch_pid(psi::PID_PAT)?;
    source.watch_pid(psi::PID_SDT)?;
    source.watch_pid(psi::PID_EIT)?;
    if options.collect_nit {
        source.watch_pid(psi::PID_NIT)?;
    }
    let mut collector = ScanCollector::new(transponder.clone()).with_lcn(options.collect_lcn);
    let mut requested: HashSet<u16> = HashSet::new();
    let deadline = Instant::now() + options.total_timeout;
    let mut progress = (collector.progress(), Instant::now());
    while Instant::now() < deadline {
        // Some transponders never describe all of their services. The tables
        // repeat every two seconds, only the network table takes up to ten.
        let waits_for_nit = options.collect_nit && !collector.nit_complete();
        if progress.1.elapsed() > QUIET_TIME && collector.has_services() && !waits_for_nit {
            break;
        }
        if collector.is_complete() && (!options.collect_nit || collector.nit_complete()) {
            break;
        }
        let Some(raw) = source.next_section(options.section_timeout)? else {
            continue;
        };
        let action = collector.on_section(&raw);
        if collector.progress() != progress.0 {
            progress = (collector.progress(), Instant::now());
        }
        for pid in action.request_pmts {
            if requested.insert(pid) {
                source.watch_pid(pid)?;
            }
        }
    }
    Ok(collector.finish(now()))
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::psi::build_section;

    fn transponder() -> Transponder {
        Transponder::new(12_692_000_000, Polarization::Horizontal, 22_000_000)
    }

    fn pat(entries: &[(u16, u16)]) -> RawSection {
        let mut payload = Vec::new();
        payload.extend_from_slice(&[0x00, 0x00, 0xE0, 0x10]);
        for (program, pid) in entries {
            payload.extend_from_slice(&program.to_be_bytes());
            payload.push(0xE0 | ((pid >> 8) as u8 & 0x1F));
            payload.push((pid & 0xFF) as u8);
        }
        RawSection::new(
            0,
            build_section(psi::TABLE_ID_PAT, 1, 0, 0, 0, &payload).unwrap(),
        )
    }

    fn sdt(entries: &[(u16, u8, &[u8], &[u8])]) -> RawSection {
        let mut payload = vec![0x00, 0x01, 0xFF];
        for (service_id, service_type, provider, name) in entries {
            let mut inner = vec![*service_type, provider.len() as u8];
            inner.extend_from_slice(provider);
            inner.push(name.len() as u8);
            inner.extend_from_slice(name);
            let descriptor_length = inner.len() + 2;
            payload.extend_from_slice(&service_id.to_be_bytes());
            payload.push(0xFC);
            payload.push(((descriptor_length >> 8) as u8) & 0x0F);
            payload.push((descriptor_length & 0xFF) as u8);
            payload.push(psi::DESCRIPTOR_SERVICE);
            payload.push(inner.len() as u8);
            payload.extend_from_slice(&inner);
        }
        RawSection::new(
            psi::PID_SDT,
            build_section(psi::TABLE_ID_SDT_ACTUAL, 1, 0, 0, 0, &payload).unwrap(),
        )
    }

    fn pmt(program: u16, pcr_pid: u16, ca: Option<u16>, streams: &[(u8, u16)]) -> RawSection {
        let mut payload = Vec::new();
        payload.push(0xE0 | ((pcr_pid >> 8) as u8 & 0x1F));
        payload.push((pcr_pid & 0xFF) as u8);
        match ca {
            Some(ca_id) => {
                payload.push(0xF0);
                payload.push(0x06);
                payload.extend_from_slice(&[0x09, 0x04]);
                payload.extend_from_slice(&ca_id.to_be_bytes());
                payload.push(0xE0);
                payload.push(0x64);
            }
            None => {
                payload.push(0xF0);
                payload.push(0x00);
            }
        }
        for (stream_type, pid) in streams {
            payload.push(*stream_type);
            payload.push(0xE0 | ((pid >> 8) as u8 & 0x1F));
            payload.push((pid & 0xFF) as u8);
            payload.push(0xF0);
            payload.push(0x00);
        }
        RawSection::new(
            program,
            build_section(psi::TABLE_ID_PMT, program, 0, 0, 0, &payload).unwrap(),
        )
    }

    fn bat_with_lcn(entries: &[(u16, u16)]) -> RawSection {
        let mut lcn = vec![psi::DESCRIPTOR_LOGICAL_CHANNEL];
        let mut lcn_payload = Vec::new();
        for (service_id, number) in entries {
            lcn_payload.extend_from_slice(&service_id.to_be_bytes());
            lcn_payload.push(0x80 | ((number >> 8) as u8 & 0x03));
            lcn_payload.push((number & 0xFF) as u8);
        }
        lcn.push(lcn_payload.len() as u8);
        lcn.extend_from_slice(&lcn_payload);
        let mut payload = vec![0xF0, 0x00];
        let ts_len = 6 + lcn.len();
        payload.extend_from_slice(&[0xF0, ts_len as u8]);
        payload.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]);
        payload.extend_from_slice(&[0xF0, lcn.len() as u8]);
        payload.extend_from_slice(&lcn);
        RawSection::new(
            psi::TABLE_ID_BAT as u16,
            build_section(psi::TABLE_ID_BAT, 1, 0, 0, 0, &payload).unwrap(),
        )
    }

    #[test]
    fn network_scan_collects_all_sections_and_maps_dvbs2() {
        let mut collector = ScanCollector::new(transponder());
        let nit = |section: u8, system: u8| {
            let payload = [
                0xf0, 0, 0xf0, 19, 0, 1, 0, 1, 0xf0, 13, 0x43, 11, 0x01, 0x26, 0x92, 0, 0x01, 0x92,
                system, 0x02, 0x20, 0, 3,
            ];
            RawSection::new(
                psi::PID_NIT,
                psi::build_section(psi::TABLE_ID_NIT_ACTUAL, 1, 0, section, 1, &payload).unwrap(),
            )
        };
        collector.on_section(&nit(0, 0x86));
        assert!(!collector.nit_complete());
        collector.on_section(&nit(0, 0x86));
        assert!(!collector.nit_complete());
        collector.on_section(&nit(1, 0xa1));
        assert!(collector.nit_complete());
        let found = collector.finish(0).discovered_transponders;
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].system, DeliverySystem::DvbS2);
        assert_eq!(found[1].system, DeliverySystem::DvbS);
    }

    #[test]
    fn collector_builds_services_from_si() {
        let mut collector = ScanCollector::new(transponder());
        let action = collector.on_section(&pat(&[(0x132F, 0x0064), (0x1330, 0x006E)]));
        assert_eq!(action.request_pmts, vec![0x0064, 0x006E]);
        let _ = collector.on_section(&sdt(&[
            (0x132F, 0x19, b"ORF", &[0xC8, b'O', b'S', b'1']),
            (0x1330, 0x02, b"ORF", b"FM4"),
        ]));
        let _ = collector.on_section(&pmt(
            0x132F,
            0x0100,
            Some(0x0D95),
            &[(0x1B, 0x0101), (0x04, 0x0102)],
        ));
        let _ = collector.on_section(&pmt(0x1330, 0x0200, None, &[(0x04, 0x0201)]));
        assert!(collector.is_complete());
        let outcome = collector.finish(1_700_000_000);
        assert_eq!(outcome.services.len(), 2);
        let orf1 = outcome
            .services
            .iter()
            .find(|service| service.service_id == 0x132F)
            .unwrap();
        assert_eq!(orf1.name, "ÖS1");
        assert_eq!(orf1.provider, "ORF");
        assert!(orf1.scrambled);
        assert_eq!(orf1.ca_system_ids, vec![0x0D95]);
        assert!(orf1.requires_cam());
        assert_eq!(orf1.video_pid(), Some(0x0101));
        assert_eq!(orf1.audio_pids(), vec![0x0102]);
        let radio = outcome
            .services
            .iter()
            .find(|service| service.service_id == 0x1330)
            .unwrap();
        assert!(radio.is_radio());
        assert!(!radio.scrambled);
        assert_eq!(radio.lcn, None);
    }

    #[test]
    fn scan_keeps_listening_when_channel_names_arrive_after_the_pmt() {
        let mut collector = ScanCollector::new(transponder());
        collector.on_section(&pat(&[(1, 100)]));
        collector.on_section(&pmt(1, 256, None, &[(0x1B, 256)]));
        assert!(!collector.is_complete());
        collector.on_section(&sdt(&[(1, 1, b"Test", b"SAT-Viewer")]));
        assert!(collector.is_complete());
        assert_eq!(collector.finish(0).services[0].name, "SAT-Viewer");
    }

    #[test]
    fn lcn_from_bat_orders_services() {
        let mut collector = ScanCollector::new(transponder());
        let _ = collector.on_section(&pat(&[(0x132F, 0x0064), (0x1330, 0x006E)]));
        let _ = collector.on_section(&sdt(&[
            (0x132F, 0x19, b"ORF", b"ORF1"),
            (0x1330, 0x19, b"ORF", b"ORF2"),
        ]));
        let _ = collector.on_section(&pmt(0x132F, 0x0100, None, &[(0x1B, 0x0101)]));
        let _ = collector.on_section(&pmt(0x1330, 0x0200, None, &[(0x1B, 0x0201)]));
        let _ = collector.on_section(&bat_with_lcn(&[(0x132F, 2), (0x1330, 1)]));
        let outcome = collector.finish(0);
        assert_eq!(outcome.services[0].name, "ORF2");
        assert_eq!(outcome.services[1].name, "ORF1");
        assert_eq!(outcome.services[0].lcn, Some(1));
    }

    #[test]
    fn service_ids_are_stable_and_unique() {
        let tp = transponder();
        let first = derive_service_id(&tp, 0x132F);
        let second = derive_service_id(&tp, 0x132F);
        let other = derive_service_id(&tp, 0x1330);
        assert_eq!(first, second);
        assert_ne!(first, other);
        let mut moved = tp.clone();
        moved.frequency_hz = 11_303_000_000;
        assert_ne!(derive_service_id(&moved, 0x132F), first);
    }

    #[test]
    fn invalid_section_is_ignored() {
        let mut collector = ScanCollector::new(transponder());
        let action = collector.on_section(&RawSection::new(0, vec![0x00, 0x01, 0x02]));
        assert_eq!(action, SectionAction::default());
        assert!(collector.pending_pmts().is_empty());
        assert!(!collector.is_complete());
    }
}
