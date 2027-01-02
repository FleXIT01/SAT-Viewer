use serde::{Deserialize, Serialize};

pub type FrequencyHz = u64;
pub type SymbolRate = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum DeliverySystem {
    DvbS,
    #[default]
    DvbS2,
}

impl DeliverySystem {
    pub fn si_byte(self) -> u8 {
        match self {
            DeliverySystem::DvbS => 1,
            DeliverySystem::DvbS2 => 2,
        }
    }

    pub fn from_si_byte(byte: u8) -> Option<Self> {
        match byte {
            1 | 3 | 4 | 5 | 6..=8 => Some(DeliverySystem::DvbS),
            2 | 9 => Some(DeliverySystem::DvbS2),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DeliverySystem::DvbS => "DVB-S",
            DeliverySystem::DvbS2 => "DVB-S2/S2X",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum Modulation {
    Qpsk,
    Psk8,
    Apsk16,
    Apsk32,
    #[default]
    Auto,
}

impl Modulation {
    pub fn si_byte(self) -> u8 {
        match self {
            Modulation::Auto => 0,
            Modulation::Qpsk => 1,
            Modulation::Psk8 => 2,
            Modulation::Apsk16 => 3,
            Modulation::Apsk32 => 4,
        }
    }

    pub fn from_si_byte(byte: u8) -> Self {
        match byte {
            1 => Modulation::Qpsk,
            2 => Modulation::Psk8,
            3 => Modulation::Apsk16,
            4 => Modulation::Apsk32,
            _ => Modulation::Auto,
        }
    }

    pub fn kernel_value(self) -> u32 {
        match self {
            Modulation::Qpsk => 0,
            Modulation::Auto => 6,
            Modulation::Psk8 => 9,
            Modulation::Apsk16 => 10,
            Modulation::Apsk32 => 11,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Modulation::Qpsk => "QPSK",
            Modulation::Psk8 => "8PSK",
            Modulation::Apsk16 => "16APSK",
            Modulation::Apsk32 => "32APSK",
            Modulation::Auto => "AUTO",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum Fec {
    None,
    F1_2,
    F2_3,
    F3_4,
    F4_5,
    F5_6,
    F6_7,
    F7_8,
    F8_9,
    F9_10,
    F3_5,
    F2_5,
    #[default]
    Auto,
}

impl Fec {
    pub fn si_byte(self) -> u8 {
        match self {
            Fec::None => 15,
            Fec::F1_2 => 1,
            Fec::F2_3 => 2,
            Fec::F3_4 => 3,
            Fec::F5_6 => 4,
            Fec::F7_8 => 5,
            Fec::F8_9 => 6,
            Fec::F3_5 => 7,
            Fec::F4_5 => 8,
            Fec::F9_10 => 9,
            Fec::F2_5 => 10,
            Fec::F6_7 => 11,
            Fec::Auto => 0,
        }
    }

    pub fn from_si_byte(byte: u8) -> Self {
        match byte {
            1 => Fec::F1_2,
            2 => Fec::F2_3,
            3 => Fec::F3_4,
            4 => Fec::F5_6,
            5 => Fec::F7_8,
            6 => Fec::F8_9,
            7 => Fec::F3_5,
            8 => Fec::F4_5,
            9 => Fec::F9_10,
            10 => Fec::F2_5,
            11 => Fec::F6_7,
            15 => Fec::None,
            _ => Fec::Auto,
        }
    }

    pub fn kernel_value(self) -> u32 {
        match self {
            Fec::None => 0,
            Fec::F1_2 => 1,
            Fec::F2_3 => 2,
            Fec::F3_4 => 3,
            Fec::F4_5 => 4,
            Fec::F5_6 => 5,
            Fec::F6_7 => 6,
            Fec::F7_8 => 7,
            Fec::F8_9 => 8,
            Fec::F9_10 => 11,
            Fec::F3_5 => 10,
            Fec::F2_5 => 12,
            Fec::Auto => 9,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Fec::None => "none",
            Fec::F1_2 => "1/2",
            Fec::F2_3 => "2/3",
            Fec::F3_4 => "3/4",
            Fec::F4_5 => "4/5",
            Fec::F5_6 => "5/6",
            Fec::F6_7 => "6/7",
            Fec::F7_8 => "7/8",
            Fec::F8_9 => "8/9",
            Fec::F9_10 => "9/10",
            Fec::F3_5 => "3/5",
            Fec::F2_5 => "2/5",
            Fec::Auto => "auto",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum Pilot {
    On,
    Off,
    #[default]
    Auto,
}

impl Pilot {
    pub fn si_byte(self) -> u8 {
        match self {
            Pilot::Off => 0,
            Pilot::On => 1,
            Pilot::Auto => 2,
        }
    }

    pub fn from_si_byte(byte: u8) -> Self {
        match byte {
            0 => Pilot::Off,
            1 => Pilot::On,
            _ => Pilot::Auto,
        }
    }

    pub fn kernel_value(self) -> u32 {
        match self {
            Pilot::On => 0,
            Pilot::Off => 1,
            Pilot::Auto => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum RollOff {
    R35,
    R25,
    R20,
    #[default]
    Auto,
}

impl RollOff {
    pub fn si_byte(self) -> u8 {
        match self {
            RollOff::R35 => 0,
            RollOff::R25 => 1,
            RollOff::R20 => 2,
            RollOff::Auto => 3,
        }
    }

    pub fn from_si_byte(byte: u8) -> Self {
        match byte {
            0 => RollOff::R35,
            1 => RollOff::R25,
            2 => RollOff::R20,
            _ => RollOff::Auto,
        }
    }

    pub fn kernel_value(self) -> u32 {
        match self {
            RollOff::R35 => 0,
            RollOff::R20 => 1,
            RollOff::R25 => 2,
            RollOff::Auto => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum Inversion {
    Off,
    On,
    #[default]
    Auto,
}

impl Inversion {
    pub fn kernel_value(self) -> u32 {
        match self {
            Inversion::Off => 0,
            Inversion::On => 1,
            Inversion::Auto => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum Polarization {
    #[default]
    Horizontal,
    Vertical,
    CircularLeft,
    CircularRight,
}

impl Polarization {
    pub fn from_si_bits(bits: u8) -> Option<Self> {
        match bits {
            0 => Some(Polarization::Horizontal),
            1 => Some(Polarization::Vertical),
            2 => Some(Polarization::CircularLeft),
            3 => Some(Polarization::CircularRight),
            _ => None,
        }
    }

    pub fn si_bits(self) -> u8 {
        match self {
            Polarization::Horizontal => 0,
            Polarization::Vertical => 1,
            Polarization::CircularLeft => 2,
            Polarization::CircularRight => 3,
        }
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Polarization::Vertical | Polarization::CircularRight)
    }

    pub fn name(self) -> &'static str {
        match self {
            Polarization::Horizontal => "H",
            Polarization::Vertical => "V",
            Polarization::CircularLeft => "L",
            Polarization::CircularRight => "R",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum DiseqcCommand {
    #[default]
    None,
    BurstA,
    BurstB,
    Switch(u8),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transponder {
    pub frequency_hz: FrequencyHz,
    pub symbol_rate: SymbolRate,
    pub polarization: Polarization,
    pub fec: Fec,
    pub modulation: Modulation,
    pub system: DeliverySystem,
    pub roll_off: RollOff,
    pub pilot: Pilot,
    pub inversion: Inversion,
    #[serde(default)]
    pub stream_id: Option<u8>,
    #[serde(default)]
    pub pls_code: Option<u32>,
    #[serde(default)]
    pub orbital_position_tenths: Option<u16>,
    #[serde(default)]
    pub diseqc: DiseqcCommand,
}

impl Transponder {
    pub fn new(
        frequency_hz: FrequencyHz,
        polarization: Polarization,
        symbol_rate: SymbolRate,
    ) -> Self {
        Transponder {
            frequency_hz,
            symbol_rate,
            polarization,
            fec: Fec::Auto,
            modulation: Modulation::Auto,
            system: DeliverySystem::DvbS2,
            roll_off: RollOff::Auto,
            pilot: Pilot::Auto,
            inversion: Inversion::Auto,
            stream_id: None,
            pls_code: None,
            orbital_position_tenths: None,
            diseqc: DiseqcCommand::None,
        }
    }

    pub fn with_orbital_position(mut self, tenths: u16) -> Self {
        self.orbital_position_tenths = Some(tenths);
        self
    }

    pub fn with_diseqc(mut self, diseqc: DiseqcCommand) -> Self {
        self.diseqc = diseqc;
        self
    }

    pub fn if_frequency_hz(&self, local_oscillator_hz: FrequencyHz) -> FrequencyHz {
        self.frequency_hz.abs_diff(local_oscillator_hz)
    }

    pub fn high_band(&self, threshold_hz: FrequencyHz) -> bool {
        self.frequency_hz >= threshold_hz
    }

    pub fn key(&self) -> String {
        format!(
            "{}-{}-{}-{}",
            self.frequency_hz,
            self.polarization.name(),
            self.symbol_rate,
            self.stream_id.map(|id| id as u32).unwrap_or(0)
        )
    }

    /// Whether both describe the same carrier with slightly different frequencies.
    pub fn is_near(&self, other: &Transponder) -> bool {
        self.polarization == other.polarization
            && self.symbol_rate == other.symbol_rate
            && self.stream_id == other.stream_id
            && self.orbital_position_tenths == other.orbital_position_tenths
            && self.frequency_hz.abs_diff(other.frequency_hz) <= 2_000_000
    }

    /// The TBS5580 cannot lock some carriers at their nominal frequency, for
    /// example 11302.75 MHz with ORF 1 HD, but slightly above it.
    pub fn shifted(&self) -> Transponder {
        Transponder {
            frequency_hz: self.frequency_hz + 1_250_000,
            ..self.clone()
        }
    }

    pub fn describe(&self) -> String {
        format!(
            "{} {} {} {}/{} {}",
            self.frequency_hz / 1_000_000,
            self.polarization.name(),
            self.symbol_rate / 1000,
            self.fec.name(),
            self.modulation.name(),
            self.system.name()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementaryStream {
    pub pid: u16,
    pub stream_type: u8,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub kind: StreamKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamKind {
    Video,
    Audio,
    Teletext,
    Subtitle,
    Data,
    Unknown,
}

impl StreamKind {
    pub fn from_stream_type(stream_type: u8) -> Self {
        match stream_type {
            0x01 | 0x02 | 0x10 | 0x1B | 0x24 | 0x42 | 0xD1 | 0xEA => StreamKind::Video,
            0x03 | 0x04 | 0x0F | 0x11 | 0x1C | 0x81 | 0x87 | 0xD2 => StreamKind::Audio,
            0x06 => StreamKind::Data,
            0x05 | 0x86 => StreamKind::Subtitle,
            _ => StreamKind::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub provider: String,
    pub service_id: u16,
    pub transport_stream_id: u16,
    #[serde(default)]
    pub original_network_id: u16,
    pub pmt_pid: u16,
    #[serde(default)]
    pub pcr_pid: Option<u16>,
    pub service_type: u8,
    #[serde(default)]
    pub scrambled: bool,
    #[serde(default)]
    pub ca_system_ids: Vec<u16>,
    #[serde(default)]
    pub lcn: Option<u16>,
    pub transponder: Transponder,
    #[serde(default)]
    pub streams: Vec<ElementaryStream>,
    #[serde(default)]
    pub last_seen_unix: u64,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub hidden: bool,
    /// Name given by the user. A scan keeps it.
    #[serde(default)]
    pub custom_name: Option<String>,
    /// Place in the order chosen by the user.
    #[serde(default)]
    pub position: Option<u32>,
}

impl Service {
    pub fn is_tv(&self) -> bool {
        matches!(self.service_type, 0x01 | 0x16 | 0x19 | 0x1F)
    }

    pub fn is_radio(&self) -> bool {
        self.service_type == 0x02
    }

    pub fn video_pid(&self) -> Option<u16> {
        self.streams
            .iter()
            .find(|s| s.kind == StreamKind::Video)
            .map(|s| s.pid)
    }

    pub fn audio_pids(&self) -> Vec<u16> {
        self.streams
            .iter()
            .filter(|s| s.kind == StreamKind::Audio)
            .map(|s| s.pid)
            .collect()
    }

    pub fn has_teletext(&self) -> bool {
        self.streams.iter().any(|s| s.kind == StreamKind::Teletext)
    }

    pub fn requires_cam(&self) -> bool {
        self.scrambled || !self.ca_system_ids.is_empty()
    }

    pub fn sort_key(&self) -> (u16, String) {
        (self.lcn.unwrap_or(u16::MAX), self.name.to_lowercase())
    }

    pub fn display_name(&self) -> String {
        if let Some(name) = &self.custom_name {
            name.clone()
        } else if self.name.is_empty() {
            format!("Service {}", self.service_id)
        } else {
            self.name.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Satellite {
    pub name: String,
    pub orbital_position_tenths: u16,
    #[serde(default = "default_local_oscillator")]
    pub local_oscillator_hz: FrequencyHz,
    #[serde(default = "default_band_threshold")]
    pub band_threshold_hz: FrequencyHz,
}

fn default_local_oscillator() -> FrequencyHz {
    9_750_000_000
}

fn default_band_threshold() -> FrequencyHz {
    11_700_000_000
}

impl Satellite {
    pub fn new(name: &str, orbital_position_tenths: u16) -> Self {
        Satellite {
            name: name.to_string(),
            orbital_position_tenths,
            local_oscillator_hz: default_local_oscillator(),
            band_threshold_hz: default_band_threshold(),
        }
    }

    pub fn orbital_label(&self) -> String {
        let position = self.orbital_position_tenths;
        if (1801..3600).contains(&position) {
            let west = 3600 - position;
            format!("{},{}\u{b0} West", west / 10, west % 10)
        } else {
            format!("{},{}\u{b0} Ost", position / 10, position % 10)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LockInfo {
    pub lock: bool,
    pub has_signal: bool,
    pub has_carrier: bool,
    pub has_sync: bool,
    pub signal_strength: Option<f32>,
    pub snr: Option<f32>,
    pub ber: Option<u32>,
    pub uncorrected_blocks: Option<u32>,
}

impl LockInfo {
    pub fn quality_bars(&self) -> u8 {
        match self.snr {
            Some(snr) => (snr * 4.0).clamp(0.0, 100.0) as u8,
            None => {
                if self.lock {
                    100
                } else {
                    0
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fec_si_roundtrip() {
        for fec in [
            Fec::None,
            Fec::F1_2,
            Fec::F2_3,
            Fec::F3_4,
            Fec::F4_5,
            Fec::F5_6,
            Fec::F7_8,
            Fec::F8_9,
            Fec::F3_5,
            Fec::F9_10,
            Fec::F2_5,
            Fec::F6_7,
        ] {
            assert_eq!(Fec::from_si_byte(fec.si_byte()), fec, "{:?}", fec);
        }
        assert_eq!(Fec::from_si_byte(0), Fec::Auto);
    }

    #[test]
    fn modulation_si_roundtrip() {
        for modulation in [
            Modulation::Qpsk,
            Modulation::Psk8,
            Modulation::Apsk16,
            Modulation::Apsk32,
        ] {
            assert_eq!(Modulation::from_si_byte(modulation.si_byte()), modulation);
        }
        assert_eq!(Modulation::from_si_byte(0), Modulation::Auto);
    }

    #[test]
    fn rolloff_si_and_kernel_differ() {
        assert_eq!(RollOff::R25.si_byte(), 1);
        assert_eq!(RollOff::R25.kernel_value(), 2);
        assert_eq!(RollOff::from_si_byte(1), RollOff::R25);
    }

    #[test]
    fn if_frequency_uses_local_oscillator() {
        let mut tp = Transponder::new(11_303_000_000, Polarization::Horizontal, 22_000_000);
        assert_eq!(tp.if_frequency_hz(9_750_000_000), 1_553_000_000);
        assert!(!tp.high_band(11_700_000_000));
        tp.frequency_hz = 12_692_000_000;
        assert_eq!(tp.if_frequency_hz(10_600_000_000), 2_092_000_000);
        assert!(tp.high_band(11_700_000_000));
    }

    #[test]
    fn orbital_label_formats_astra() {
        let astra = Satellite::new("Astra 19.2E", 192);
        assert_eq!(astra.orbital_label(), "19,2\u{b0} Ost");
        let hispasat = Satellite::new("Hispasat 30W", 3300);
        assert_eq!(hispasat.orbital_label(), "30,0\u{b0} West");
    }

    #[test]
    fn service_sort_and_kind() {
        let mut service = Service {
            id: 1,
            name: "ORF 1".into(),
            provider: "ORF".into(),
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
            streams: vec![ElementaryStream {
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
        };
        assert!(service.is_tv());
        assert!(service.requires_cam());
        assert_eq!(service.video_pid(), Some(0x0065));
        assert_eq!(service.sort_key(), (2, "orf 1".to_string()));
        service.lcn = None;
        assert_eq!(service.sort_key().0, u16::MAX);
    }
}
