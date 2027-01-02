use crate::ca::CaDevice;
use crate::demux::Demux;
use crate::dvr::DvrStream;
use crate::frontend::{Frontend, FrontendInfo, Lnb};
use sat_core::error::{Error, Result};
use sat_core::model::{DeliverySystem, LockInfo, Transponder};
use sat_core::psi::RawSection;
use sat_core::ts::TsSectionReader;
use sat_core::tuner::{AdapterInfo, SectionSource, TransportStream, Tuner, TunerCapabilities};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const DEFAULT_ROOT: &str = "/dev/dvb";

fn count_entries(directory: &Path, prefix: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return 0;
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(prefix))
        .count()
}

pub fn enumerate_adapters(root: &Path) -> Vec<AdapterInfo> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut adapters: Vec<AdapterInfo> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let index = name.strip_prefix("adapter")?.parse::<u32>().ok()?;
            let path = entry.path();
            Some(AdapterInfo {
                index,
                name: format!("LinuxDVB-Adapter {index}"),
                frontend_count: count_entries(&path, "frontend"),
                demux_count: count_entries(&path, "demux"),
                dvr_count: count_entries(&path, "dvr"),
                ca_slot_count: count_entries(&path, "ca"),
            })
        })
        .collect();
    adapters.sort_by_key(|adapter| adapter.index);
    adapters
}

pub fn adapter_path(root: &Path, adapter: u32, device: &str, index: u32) -> PathBuf {
    root.join(format!("adapter{adapter}"))
        .join(format!("{device}{index}"))
}

/// After closing, the kernel still powers the receiver down in the background.
/// A tuner opened during that time stays asleep and never finds a signal.
const PAUSE_AFTER_CLOSING: Duration = Duration::from_millis(400);

static LAST_CLOSED: Mutex<Option<Instant>> = Mutex::new(None);

fn remaining_pause(closed: Option<Instant>, now: Instant) -> Duration {
    closed.map_or(Duration::ZERO, |closed| {
        PAUSE_AFTER_CLOSING.saturating_sub(now.saturating_duration_since(closed))
    })
}

pub struct LinuxTuner {
    frontend: Frontend,
    lnb: Lnb,
}

impl LinuxTuner {
    pub fn open(path: &Path, lnb: Lnb) -> Result<Self> {
        let closed = *LAST_CLOSED.lock().unwrap();
        std::thread::sleep(remaining_pause(closed, Instant::now()));
        Ok(LinuxTuner {
            frontend: Frontend::open(path)?,
            lnb,
        })
    }

    pub fn info(&self) -> Result<FrontendInfo> {
        self.frontend.info()
    }

    pub fn frontend(&self) -> &Frontend {
        &self.frontend
    }
}

impl Drop for LinuxTuner {
    fn drop(&mut self) {
        *LAST_CLOSED.lock().unwrap() = Some(Instant::now());
    }
}

impl Tuner for LinuxTuner {
    fn capabilities(&self) -> Result<TunerCapabilities> {
        let info = self.frontend.info()?;
        Ok(TunerCapabilities {
            name: info.name,
            delivery_systems: info.delivery_systems,
            frequency_min_hz: info.frequency_min_hz,
            frequency_max_hz: info.frequency_max_hz,
            symbol_rate_min: info.symbol_rate_min,
            symbol_rate_max: info.symbol_rate_max,
            can_scan_blind: true,
        })
    }

    fn tune(&mut self, transponder: &Transponder) -> Result<LockInfo> {
        self.frontend.tune(transponder, &self.lnb)
    }

    fn read_status(&mut self) -> Result<LockInfo> {
        self.frontend.lock_info()
    }
}

pub struct LinuxSectionSource {
    demux: Demux,
    reader: TsSectionReader,
    queue: VecDeque<RawSection>,
    buffer: Vec<u8>,
    watched: HashSet<u16>,
}

impl LinuxSectionSource {
    pub fn open(path: &Path) -> Result<Self> {
        let demux = Demux::open(path)?;
        demux.set_buffer_size(256 * 1024)?;
        Ok(LinuxSectionSource {
            demux,
            reader: TsSectionReader::new(Vec::<u16>::new()),
            queue: VecDeque::new(),
            buffer: vec![0u8; 64 * 1024],
            watched: HashSet::new(),
        })
    }

    pub fn demux(&self) -> &Demux {
        &self.demux
    }
}

impl SectionSource for LinuxSectionSource {
    fn next_section(&mut self, timeout: Duration) -> Result<Option<RawSection>> {
        if let Some(section) = self.queue.pop_front() {
            return Ok(Some(section));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            if !self.demux.wait_readable(remaining.as_millis() as u64)? {
                return Ok(None);
            }
            let read = self
                .demux
                .read_chunk(&mut self.buffer)
                .map_err(|err| Error::Tuner(format!("Lesefehler am Demux: {err}")))?;
            if read == 0 {
                continue;
            }
            let sections = self.reader.feed(&self.buffer[..read]);
            self.queue.extend(sections);
            if let Some(section) = self.queue.pop_front() {
                return Ok(Some(section));
            }
        }
    }

    fn watch_pid(&mut self, pid: u16) -> Result<()> {
        if self.watched.contains(&pid) {
            return Ok(());
        }
        if self.watched.is_empty() {
            self.demux.set_pes_filter(pid, crate::abi::DMX_PES_OTHER)?;
            self.demux.start()?;
        } else {
            self.demux.add_pid(pid)?;
        }
        self.reader.watch_pid(pid);
        self.watched.insert(pid);
        Ok(())
    }
}

pub struct LinuxDvr {
    stream: DvrStream,
}

impl LinuxDvr {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(LinuxDvr {
            stream: DvrStream::open(path)?,
        })
    }
}

impl TransportStream for LinuxDvr {
    fn read_chunk(&mut self, buffer: &mut [u8]) -> Result<usize> {
        self.stream.read_chunk(buffer)
    }
}

pub struct AdapterLayout {
    pub root: PathBuf,
    pub adapter: u32,
}

impl AdapterLayout {
    pub fn new(root: &Path, adapter: u32) -> Self {
        AdapterLayout {
            root: root.to_path_buf(),
            adapter,
        }
    }

    pub fn frontend(&self, index: u32) -> PathBuf {
        adapter_path(&self.root, self.adapter, "frontend", index)
    }

    pub fn demux(&self, index: u32) -> PathBuf {
        adapter_path(&self.root, self.adapter, "demux", index)
    }

    pub fn dvr(&self, index: u32) -> PathBuf {
        adapter_path(&self.root, self.adapter, "dvr", index)
    }

    pub fn ca(&self, index: u32) -> PathBuf {
        adapter_path(&self.root, self.adapter, "ca", index)
    }

    pub fn ci_slots(&self) -> Result<Vec<sat_core::tuner::CaSlot>> {
        let path = self.ca(0);
        if !path.exists() {
            return Ok(Vec::new());
        }
        let device = CaDevice::open(&path)?;
        device.slots()
    }

    pub fn supported_delivery_systems(&self) -> Result<Vec<DeliverySystem>> {
        let tuner = LinuxTuner::open(&self.frontend(0), Lnb::universal())?;
        Ok(tuner.info()?.delivery_systems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuner_waits_after_it_was_closed() {
        let closed = Instant::now();
        let after = |milliseconds| {
            remaining_pause(Some(closed), closed + Duration::from_millis(milliseconds))
        };
        assert_eq!(after(0), PAUSE_AFTER_CLOSING);
        assert_eq!(after(100), PAUSE_AFTER_CLOSING - Duration::from_millis(100));
        assert_eq!(after(5_000), Duration::ZERO);
        assert_eq!(remaining_pause(None, closed), Duration::ZERO);
    }

    fn make_adapter_tree(root: &Path) {
        for adapter in 0..2u32 {
            let directory = root.join(format!("adapter{adapter}"));
            std::fs::create_dir_all(&directory).unwrap();
            for name in ["frontend0", "demux0", "dvr0", "net0"] {
                std::fs::write(directory.join(name), b"").unwrap();
            }
        }
        std::fs::write(root.join("adapter0").join("frontend1"), b"").unwrap();
        std::fs::write(root.join("adapter0").join("ca0"), b"").unwrap();
        std::fs::write(root.join("notanadapter"), b"").unwrap();
    }

    #[test]
    fn enumeration_counts_devices_per_adapter() {
        let root = std::env::temp_dir().join(format!("satviewer-dvb-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        make_adapter_tree(&root);
        let adapters = enumerate_adapters(&root);
        assert_eq!(adapters.len(), 2);
        assert_eq!(adapters[0].index, 0);
        assert_eq!(adapters[0].frontend_count, 2);
        assert_eq!(adapters[0].ca_slot_count, 1);
        assert_eq!(adapters[1].frontend_count, 1);
        assert_eq!(adapters[1].ca_slot_count, 0);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_root_yields_no_adapters() {
        let root = std::env::temp_dir().join("satviewer-dvb-does-not-exist");
        assert!(enumerate_adapters(&root).is_empty());
    }

    #[test]
    fn adapter_paths_follow_linuxdvb_naming() {
        let layout = AdapterLayout::new(Path::new("/dev/dvb"), 1);
        assert_eq!(
            layout.frontend(0),
            PathBuf::from("/dev/dvb/adapter1/frontend0")
        );
        assert_eq!(layout.demux(2), PathBuf::from("/dev/dvb/adapter1/demux2"));
        assert_eq!(layout.dvr(0), PathBuf::from("/dev/dvb/adapter1/dvr0"));
        assert_eq!(layout.ca(0), PathBuf::from("/dev/dvb/adapter1/ca0"));
    }
}
