use crate::error::Result;
use crate::model::{DeliverySystem, LockInfo, Transponder};
use crate::psi::RawSection;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct TunerCapabilities {
    pub name: String,
    pub delivery_systems: Vec<DeliverySystem>,
    pub frequency_min_hz: u64,
    pub frequency_max_hz: u64,
    pub symbol_rate_min: u32,
    pub symbol_rate_max: u32,
    pub can_scan_blind: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterInfo {
    pub index: u32,
    pub name: String,
    pub frontend_count: usize,
    pub demux_count: usize,
    pub dvr_count: usize,
    pub ca_slot_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaSlot {
    pub num: u8,
    pub slot_type: u32,
    pub module_present: bool,
    pub module_ready: bool,
}

pub trait Tuner {
    fn capabilities(&self) -> Result<TunerCapabilities>;
    fn tune(&mut self, transponder: &Transponder) -> Result<LockInfo>;
    fn read_status(&mut self) -> Result<LockInfo>;
}

pub trait SectionSource {
    fn next_section(&mut self, timeout: Duration) -> Result<Option<RawSection>>;

    fn watch_pid(&mut self, pid: u16) -> Result<()> {
        let _ = pid;
        Ok(())
    }
}

pub trait TransportStream {
    fn read_chunk(&mut self, buffer: &mut [u8]) -> Result<usize>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct TuneAttempt {
    pub transponder: Transponder,
    pub lock: LockInfo,
}

pub fn lock_with_retries<T: Tuner>(
    tuner: &mut T,
    transponder: &Transponder,
    attempts: u32,
    poll: Duration,
) -> Result<LockInfo> {
    let mut last = LockInfo::default();
    for attempt in 0..attempts.max(1) {
        if attempt > 0 {
            std::thread::sleep(poll);
        }
        let initial = tuner.tune(transponder)?;
        if initial.lock {
            return Ok(initial);
        }
        last = initial;
        for _ in 0..10 {
            std::thread::sleep(poll);
            let status = tuner.read_status()?;
            last = status;
            if status.lock {
                return Ok(status);
            }
        }
    }
    Ok(last)
}
