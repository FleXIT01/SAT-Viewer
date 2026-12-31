use sat_core::error::{Error, Result};
use sat_core::model::{DeliverySystem, LockInfo, Modulation, Polarization, Transponder};
use sat_core::tuner::{AdapterInfo, Tuner, TunerCapabilities};

#[cfg(windows)]
mod devices;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuningSpace {
    DvbS,
    DvbS2,
}

impl TuningSpace {
    pub fn from_model(system: DeliverySystem) -> Self {
        match system {
            DeliverySystem::DvbS => TuningSpace::DvbS,
            DeliverySystem::DvbS2 => TuningSpace::DvbS2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            TuningSpace::DvbS => "DVB-S",
            TuningSpace::DvbS2 => "DVB-S2",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BdaTuneRequest {
    pub carrier_frequency_hz: u64,
    pub symbol_rate: u32,
    pub polarization: Polarization,
    pub modulation: Modulation,
    pub tuning_space: TuningSpace,
    pub lnb_low_band_hz: u64,
    pub lnb_high_band_hz: u64,
    pub lnb_switch_hz: u64,
    pub diseqc_port: Option<u8>,
    pub network_provider: String,
    pub tune_request_clsid: String,
}

pub const BDA_DVBS_TUNE_REQUEST_CLSID: &str = "{15D6504A-5494-499C-886C-973C9E53B9F1}";
pub const BDA_DVBS_NETWORK_PROVIDER: &str = "{FA4B375A-45B4-4D45-8440-263957B11623}";
pub const DVBS_NETWORK_PROVIDER: &str = BDA_DVBS_NETWORK_PROVIDER;

impl BdaTuneRequest {
    pub fn from_transponder(transponder: &Transponder) -> Self {
        BdaTuneRequest {
            carrier_frequency_hz: transponder.frequency_hz,
            symbol_rate: transponder.symbol_rate,
            polarization: transponder.polarization,
            modulation: transponder.modulation,
            tuning_space: TuningSpace::from_model(transponder.system),
            lnb_low_band_hz: 9_750_000_000,
            lnb_high_band_hz: 10_600_000_000,
            lnb_switch_hz: 11_700_000_000,
            diseqc_port: match transponder.diseqc {
                sat_core::model::DiseqcCommand::Switch(port) => Some(port),
                sat_core::model::DiseqcCommand::BurstA => Some(0),
                sat_core::model::DiseqcCommand::BurstB => Some(1),
                sat_core::model::DiseqcCommand::None => None,
            },
            network_provider: BDA_DVBS_NETWORK_PROVIDER.to_string(),
            tune_request_clsid: BDA_DVBS_TUNE_REQUEST_CLSID.to_string(),
        }
    }

    pub fn tuning_space_label(&self) -> &'static str {
        self.tuning_space.name()
    }

    pub fn high_band(&self) -> bool {
        self.carrier_frequency_hz >= self.lnb_switch_hz
    }

    pub fn local_oscillator_hz(&self) -> u64 {
        if self.high_band() {
            self.lnb_high_band_hz
        } else {
            self.lnb_low_band_hz
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BdaStatus {
    NotAvailable,
    RequiresComImplementation,
}

#[derive(Debug, Clone)]
pub struct BdaTuner {
    device_name: String,
}

impl BdaTuner {
    pub fn open(_device_path: &str) -> Result<Self> {
        Err(Error::Unsupported(
            "Das BDA-Backend (DirectShow-Tunerfilter) ist noch nicht implementiert. \
             Siehe docs/ARCHITEKTUR.md, Abschnitt Windows-Backend."
                .to_string(),
        ))
    }

    pub fn probe_status() -> BdaStatus {
        BdaStatus::RequiresComImplementation
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }
}

impl Tuner for BdaTuner {
    fn capabilities(&self) -> Result<TunerCapabilities> {
        Err(Error::Unsupported(
            "BDA-Geräteabfrage noch nicht implementiert".to_string(),
        ))
    }

    fn tune(&mut self, _transponder: &Transponder) -> Result<LockInfo> {
        Err(Error::Unsupported(
            "BDA-Tuning noch nicht implementiert".to_string(),
        ))
    }

    fn read_status(&mut self) -> Result<LockInfo> {
        Err(Error::Unsupported(
            "BDA-Statusabfrage noch nicht implementiert".to_string(),
        ))
    }
}

pub fn enumerate_adapters() -> Vec<AdapterInfo> {
    try_enumerate_adapters().unwrap_or_default()
}

pub fn try_enumerate_adapters() -> Result<Vec<AdapterInfo>> {
    #[cfg(windows)]
    return devices::enumerate();
    #[cfg(not(windows))]
    Ok(Vec::new())
}

pub fn platform_name() -> &'static str {
    "windows"
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_core::model::{DiseqcCommand, Fec};

    fn transponder() -> Transponder {
        let mut transponder =
            Transponder::new(12_692_000_000, Polarization::Horizontal, 22_000_000);
        transponder.fec = Fec::F5_6;
        transponder.modulation = Modulation::Psk8;
        transponder
    }

    #[test]
    fn tune_request_mirrors_transponder() {
        let request = BdaTuneRequest::from_transponder(&transponder());
        assert_eq!(request.carrier_frequency_hz, 12_692_000_000);
        assert_eq!(request.symbol_rate, 22_000_000);
        assert_eq!(request.tuning_space, TuningSpace::DvbS2);
        assert_eq!(request.tuning_space_label(), "DVB-S2");
        assert!(request.high_band());
        assert_eq!(request.local_oscillator_hz(), 10_600_000_000);
        assert_eq!(request.network_provider, BDA_DVBS_NETWORK_PROVIDER);
    }

    #[test]
    fn low_band_uses_low_oscillator() {
        let mut transponder = transponder();
        transponder.frequency_hz = 11_303_000_000;
        let request = BdaTuneRequest::from_transponder(&transponder);
        assert!(!request.high_band());
        assert_eq!(request.local_oscillator_hz(), 9_750_000_000);
    }

    #[test]
    fn diseqc_port_is_carried_over() {
        let mut transponder = transponder();
        transponder.diseqc = DiseqcCommand::Switch(3);
        let request = BdaTuneRequest::from_transponder(&transponder);
        assert_eq!(request.diseqc_port, Some(3));
    }

    #[test]
    fn unsupported_backend_reports_clearly() {
        let error = BdaTuner::open("anything").unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)));
        #[cfg(not(windows))]
        assert!(enumerate_adapters().is_empty());
        assert_eq!(
            BdaTuner::probe_status(),
            BdaStatus::RequiresComImplementation
        );
    }
}
