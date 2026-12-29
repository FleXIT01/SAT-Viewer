use crate::config::Config;
use sat_core::channels::{ChannelDatabase, MergeStats};
use sat_core::error::{Error, Result};
use sat_core::model::{LockInfo, Service, Transponder};
use sat_core::scan::{scan_transponder, ScanOptions, ScanOutcome};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct LockReport {
    pub lock: bool,
    pub has_signal: bool,
    pub has_carrier: bool,
    pub has_sync: bool,
    pub signal_strength: Option<f32>,
    pub snr: Option<f32>,
    pub uncorrected_blocks: Option<u32>,
}

impl From<LockInfo> for LockReport {
    fn from(info: LockInfo) -> Self {
        LockReport {
            lock: info.lock,
            has_signal: info.has_signal,
            has_carrier: info.has_carrier,
            has_sync: info.has_sync,
            signal_strength: info.signal_strength,
            snr: info.snr,
            uncorrected_blocks: info.uncorrected_blocks,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CamReport {
    pub slot: u8,
    pub module_present: bool,
    pub module_ready: bool,
    pub slot_type: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrontendReport {
    pub index: u32,
    pub name: String,
    pub delivery_systems: Vec<String>,
    pub frequency_min_hz: u64,
    pub frequency_max_hz: u64,
    pub symbol_rate_min: u32,
    pub symbol_rate_max: u32,
    pub lock: Option<LockReport>,
    pub cam: Vec<CamReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdapterReport {
    pub index: u32,
    pub name: String,
    pub frontend_count: usize,
    pub demux_count: usize,
    pub dvr_count: usize,
    pub ca_slot_count: usize,
    pub frontends: Vec<FrontendReport>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ScanReport {
    pub scanned_transponders: usize,
    pub locked_transponders: usize,
    pub discovered_services: usize,
    pub discovered_transponders: usize,
    pub merge: MergeSummary,
    pub errors: Vec<String>,
    pub network_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct MergeSummary {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
}

impl From<MergeStats> for MergeSummary {
    fn from(stats: MergeStats) -> Self {
        MergeSummary {
            added: stats.added,
            updated: stats.updated,
            unchanged: stats.unchanged,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamSummary {
    pub service_id: u32,
    pub bytes: u64,
    pub filtered_pids: Vec<u16>,
}

pub type StreamSink<'a> = dyn FnMut(&[u8]) -> Result<bool> + 'a;

pub const MAX_STREAM_PIDS: usize = 8;

pub fn stream_pids(service: &Service) -> Vec<u16> {
    let mut pids = Vec::new();
    pids.push(0x0000);
    pids.push(service.pmt_pid);
    if let Some(pcr) = service.pcr_pid {
        if !pids.contains(&pcr) {
            pids.push(pcr);
        }
    }
    for stream in &service.streams {
        if !pids.contains(&stream.pid) {
            pids.push(stream.pid);
        }
    }
    pids.truncate(MAX_STREAM_PIDS);
    pids
}

pub fn scan_sources(config: &Config, database: &ChannelDatabase) -> Vec<Transponder> {
    let mut transponders: Vec<Transponder> = database.transponders();
    for transponder in &config.transponders {
        if transponders
            .iter()
            .all(|known| known.key() != transponder.key())
        {
            transponders.push(transponder.clone());
        }
    }
    transponders
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use sat_core::tuner::Tuner;
    use sat_linuxdvb::{
        AdapterLayout, Demux, LinuxDvr, LinuxSectionSource, LinuxTuner, Lnb, DEFAULT_ROOT,
    };
    use std::io::Write;
    use std::path::Path;

    pub fn probe(_config: &Config) -> Result<Vec<AdapterReport>> {
        let root = Path::new(DEFAULT_ROOT);
        let mut reports = Vec::new();
        for adapter in sat_linuxdvb::enumerate_adapters(root) {
            let layout = AdapterLayout::new(root, adapter.index);
            let mut frontends = Vec::new();
            for index in 0..adapter.frontend_count as u32 {
                let path = layout.frontend(index);
                let Ok(tuner) = LinuxTuner::open(&path, Lnb::universal()) else {
                    continue;
                };
                let Ok(info) = tuner.info() else {
                    continue;
                };
                let cam = layout
                    .ci_slots()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|slot| CamReport {
                        slot: slot.num,
                        module_present: slot.module_present,
                        module_ready: slot.module_ready,
                        slot_type: slot.slot_type,
                    })
                    .collect::<Vec<CamReport>>();
                let lock = tuner.frontend().lock_info().ok().map(LockReport::from);
                frontends.push(FrontendReport {
                    index,
                    name: info.name,
                    delivery_systems: info
                        .delivery_systems
                        .iter()
                        .map(|system| system.name().to_string())
                        .collect(),
                    frequency_min_hz: info.frequency_min_hz,
                    frequency_max_hz: info.frequency_max_hz,
                    symbol_rate_min: info.symbol_rate_min,
                    symbol_rate_max: info.symbol_rate_max,
                    lock,
                    cam,
                });
            }
            reports.push(AdapterReport {
                index: adapter.index,
                name: adapter.name,
                frontend_count: adapter.frontend_count,
                demux_count: adapter.demux_count,
                dvr_count: adapter.dvr_count,
                ca_slot_count: adapter.ca_slot_count,
                frontends,
            });
        }
        Ok(reports)
    }

    pub fn measure(config: &Config) -> Result<LockReport> {
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let tuner = LinuxTuner::open(&layout.frontend(config.frontend), lnb(config))?;
        tuner.frontend().lock_info().map(LockReport::from)
    }

    pub fn tune(config: &Config, transponder: &Transponder) -> Result<LockReport> {
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let mut tuner = LinuxTuner::open(&layout.frontend(config.frontend), lnb(config))?;
        tuner.tune(transponder).map(LockReport::from)
    }

    pub fn ci_slots(config: &Config) -> Result<Vec<CamReport>> {
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        Ok(layout
            .ci_slots()?
            .into_iter()
            .map(|slot| CamReport {
                slot: slot.num,
                module_present: slot.module_present,
                module_ready: slot.module_ready,
                slot_type: slot.slot_type,
            })
            .collect())
    }

    pub fn scan(
        config: &Config,
        transponders: &[Transponder],
        options: &ScanOptions,
        database: &mut ChannelDatabase,
    ) -> ScanReport {
        let mut report = ScanReport::default();
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let now = sat_core::scan::now();
        for transponder in transponders {
            report.scanned_transponders += 1;
            let outcome = scan_one(config, &layout, transponder, options);
            match outcome {
                Ok(outcome) => {
                    report.locked_transponders += 1;
                    report.discovered_services += outcome.services.len();
                    report.discovered_transponders += outcome.discovered_transponders.len();
                    if let Some(name) = &outcome.network_name {
                        if !report.network_names.iter().any(|known| known == name) {
                            report.network_names.push(name.clone());
                        }
                    }
                    let stats = database.merge_outcome(&outcome, now);
                    report.merge.added += stats.added;
                    report.merge.updated += stats.updated;
                    report.merge.unchanged += stats.unchanged;
                }
                Err(error) => report
                    .errors
                    .push(format!("{}: {error}", transponder.describe())),
            }
        }
        report
    }

    fn scan_one(
        config: &Config,
        layout: &AdapterLayout,
        transponder: &Transponder,
        options: &ScanOptions,
    ) -> Result<ScanOutcome> {
        let mut tuner = LinuxTuner::open(&layout.frontend(config.frontend), lnb(config))?;
        let mut source = LinuxSectionSource::open(&layout.demux(config.demux_base))?;
        let outcome = scan_transponder(&mut tuner, &mut source, transponder, options)?;
        Ok(outcome)
    }

    pub fn stream_service(
        config: &Config,
        service: &Service,
        sink: &mut StreamSink<'_>,
    ) -> Result<StreamSummary> {
        let layout = AdapterLayout::new(Path::new(DEFAULT_ROOT), config.adapter);
        let mut tuner = LinuxTuner::open(&layout.frontend(config.frontend), lnb(config))?;
        let lock = tuner.tune(&service.transponder)?;
        if !lock.lock {
            return Err(Error::Tuner(format!(
                "Kein Lock auf {} für {}",
                service.transponder.describe(),
                service.display_name()
            )));
        }
        let pids = stream_pids(service);
        let mut devices = Vec::new();
        for (offset, pid) in pids.iter().enumerate() {
            let demux = Demux::open(&layout.demux(config.demux_base + offset as u32))?;
            demux.set_buffer_size(512 * 1024)?;
            demux.set_full_ts_filter(*pid)?;
            demux.start()?;
            devices.push(demux);
        }
        let mut dvr = LinuxDvr::open(&layout.dvr(config.dvr))?;
        let mut buffer = vec![0u8; 188 * 512];
        let mut total = 0u64;
        loop {
            let read = {
                use sat_core::tuner::TransportStream;
                dvr.read_chunk(&mut buffer)?
            };
            if read == 0 {
                continue;
            }
            total += read as u64;
            if !sink(&buffer[..read])? {
                break;
            }
        }
        drop(devices);
        Ok(StreamSummary {
            service_id: service.id,
            bytes: total,
            filtered_pids: pids,
        })
    }

    pub fn record_service(
        config: &Config,
        service: &Service,
        path: &Path,
        max_seconds: u64,
    ) -> Result<StreamSummary> {
        let mut file = std::fs::File::create(path)?;
        let started = std::time::Instant::now();
        let mut summary = StreamSummary {
            service_id: service.id,
            bytes: 0,
            filtered_pids: stream_pids(service),
        };
        stream_service(config, service, &mut |chunk| {
            file.write_all(chunk)?;
            Ok(!(max_seconds > 0 && started.elapsed().as_secs() >= max_seconds))
        })?;
        summary.bytes = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        Ok(summary)
    }

    pub fn lnb(config: &Config) -> Lnb {
        Lnb {
            low_local_oscillator_hz: config.lnb.low_band_hz,
            high_local_oscillator_hz: config.lnb.high_band_hz,
            band_threshold_hz: config.lnb.switch_hz,
        }
    }

    pub fn platform() -> &'static str {
        "linux"
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;

    const MESSAGE: &str = "Dieses Backend ist auf diesem Betriebssystem noch nicht implementiert. \
                           Der Daemon läuft, Senderverwaltung und Weboberfläche funktionieren, \
                           die Tuner-Anbindung fehlt.";

    pub fn probe(_config: &Config) -> Result<Vec<AdapterReport>> {
        Ok(Vec::new())
    }

    pub fn measure(_config: &Config) -> Result<LockReport> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn tune(_config: &Config, _transponder: &Transponder) -> Result<LockReport> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn ci_slots(_config: &Config) -> Result<Vec<CamReport>> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn scan(
        _config: &Config,
        transponders: &[Transponder],
        _options: &ScanOptions,
        _database: &mut ChannelDatabase,
    ) -> ScanReport {
        let mut report = ScanReport::default();
        report.scanned_transponders = transponders.len();
        report.errors.push(MESSAGE.to_string());
        report
    }

    pub fn stream_service(
        _config: &Config,
        _service: &Service,
        _sink: &mut StreamSink<'_>,
    ) -> Result<StreamSummary> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn record_service(
        _config: &Config,
        _service: &Service,
        _path: &std::path::Path,
        _max_seconds: u64,
    ) -> Result<StreamSummary> {
        Err(Error::Unsupported(MESSAGE.to_string()))
    }

    pub fn platform() -> &'static str {
        "unknown"
    }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;
    use sat_core::model::{Polarization, StreamKind};

    fn service() -> Service {
        Service {
            id: 7,
            name: "ORF 1".to_string(),
            provider: "ORF".to_string(),
            service_id: 0x132F,
            transport_stream_id: 1,
            original_network_id: 1,
            pmt_pid: 0x0064,
            pcr_pid: Some(0x0065),
            service_type: 0x19,
            scrambled: true,
            ca_system_ids: vec![0x0D95],
            lcn: Some(2),
            transponder: Transponder::new(12_692_000_000, Polarization::Horizontal, 22_000_000),
            streams: vec![
                sat_core::model::ElementaryStream {
                    pid: 0x0065,
                    stream_type: 0x1B,
                    language: None,
                    description: None,
                    kind: StreamKind::Video,
                },
                sat_core::model::ElementaryStream {
                    pid: 0x0066,
                    stream_type: 0x03,
                    language: Some("deu".to_string()),
                    description: None,
                    kind: StreamKind::Audio,
                },
            ],
            last_seen_unix: 0,
        }
    }

    #[test]
    fn stream_pids_contain_pat_pmt_and_elementary_streams() {
        let pids = stream_pids(&service());
        assert_eq!(pids[0], 0x0000);
        assert_eq!(pids[1], 0x0064);
        assert!(pids.contains(&0x0065));
        assert!(pids.contains(&0x0066));
        assert!(pids.len() <= MAX_STREAM_PIDS);
    }

    #[test]
    fn duplicate_pcr_pid_is_not_repeated() {
        let pids = stream_pids(&service());
        assert_eq!(pids.iter().filter(|pid| **pid == 0x0065).count(), 1);
    }

    #[test]
    fn scan_sources_merge_database_and_config() {
        let config = Config::default();
        let mut database = ChannelDatabase::default();
        let mut db_service = service();
        db_service.transponder =
            Transponder::new(11_000_000_000, Polarization::Vertical, 27_500_000);
        let outcome_services = vec![db_service];
        let mut outcome = ScanOutcome {
            transponder: Transponder::new(11_000_000_000, Polarization::Vertical, 27_500_000),
            transport_stream_id: 1,
            original_network_id: 1,
            network_name: None,
            services: Vec::new(),
            discovered_transponders: Vec::new(),
            epg: Vec::new(),
        };
        outcome.services = outcome_services;
        database.merge_outcome(&outcome, 0);
        let sources = scan_sources(&config, &database);
        assert!(sources.iter().any(|tp| tp.frequency_hz == 11_000_000_000));
        assert!(sources.iter().any(|tp| tp.frequency_hz == 12_692_000_000));
    }
}
