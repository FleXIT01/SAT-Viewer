use crate::abi::*;
use crate::ioctl;
use sat_core::error::{Error, Result};
use sat_core::model::{DeliverySystem, DiseqcCommand, LockInfo, Modulation, Transponder};
use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SEC_MINI_A: u32 = 0;
pub const SEC_MINI_B: u32 = 1;

/// One cable for several receivers. Each gets its own frequency, and the LNB
/// moves the wanted carrier there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unicable {
    /// Counted from 0.
    pub slot: u8,
    pub frequency_hz: u64,
    /// EN 50607 instead of EN 50494
    pub jess: bool,
}

impl Unicable {
    /// The DiSEqC message and the frequency where the carrier appears.
    fn request(&self, transponder: &Transponder, lnb: &Lnb) -> (Vec<u8>, u64) {
        let wanted = lnb.intermediate_frequency_hz(transponder.frequency_hz) / 1_000;
        let own = self.frequency_hz / 1_000;
        let horizontal = u8::from(!transponder.polarization.is_vertical());
        let high = u8::from(lnb.high_band(transponder.frequency_hz));
        let position = match transponder.diseqc {
            DiseqcCommand::BurstB => 1,
            DiseqcCommand::Switch(port) => port,
            _ => 0,
        };
        if self.jess {
            let steps = (wanted + 500) / 1_000 - 100;
            let message = vec![
                0x70,
                self.slot << 3 | (steps >> 8) as u8 & 7,
                steps as u8,
                (position & 0x3f) << 2 | horizontal << 1 | high,
            ];
            return (message, (own + wanted - (steps + 100) * 1_000) * 1_000);
        }
        // The LNB mixes with a multiple of 4 MHz.
        let steps = (wanted + own + 2_000) / 4_000 - 350;
        let message = vec![
            0xe0,
            0x10,
            0x5a,
            self.slot << 5
                | (position & 1) << 4
                | horizontal << 3
                | high << 2
                | (steps >> 8) as u8 & 3,
            steps as u8,
        ];
        (message, ((steps + 350) * 4_000 - wanted) * 1_000)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lnb {
    pub low_local_oscillator_hz: u64,
    pub high_local_oscillator_hz: u64,
    pub band_threshold_hz: u64,
    pub unicable: Option<Unicable>,
}

impl Default for Lnb {
    fn default() -> Self {
        Lnb {
            low_local_oscillator_hz: 9_750_000_000,
            high_local_oscillator_hz: 10_600_000_000,
            band_threshold_hz: 11_700_000_000,
            unicable: None,
        }
    }
}

impl Lnb {
    pub fn universal() -> Self {
        Self::default()
    }

    pub fn high_band(&self, frequency_hz: u64) -> bool {
        frequency_hz >= self.band_threshold_hz
    }

    pub fn local_oscillator_hz(&self, frequency_hz: u64) -> u64 {
        if self.high_band(frequency_hz) {
            self.high_local_oscillator_hz
        } else {
            self.low_local_oscillator_hz
        }
    }

    pub fn intermediate_frequency_hz(&self, frequency_hz: u64) -> u64 {
        let lo = self.local_oscillator_hz(frequency_hz);
        frequency_hz.abs_diff(lo)
    }
}

/// Selects the dish on a DiSEqC switch, together with band and polarization.
fn switch_message(port: u8, transponder: &Transponder, lnb: &Lnb) -> [u8; 4] {
    let horizontal = u8::from(!transponder.polarization.is_vertical());
    let high = u8::from(lnb.high_band(transponder.frequency_hz));
    let bits = (port & 3) << 2 | horizontal << 1 | high;
    [0xe0, 0x10, 0x38, 0xf0 | bits]
}

pub fn build_tune_properties(transponder: &Transponder, lnb: &Lnb) -> Vec<DtvProperty> {
    let mut properties = Vec::with_capacity(12);
    properties.push(DtvProperty::new(DTV_CLEAR, 0));
    let delivery_system = match transponder.system {
        DeliverySystem::DvbS => SYS_DVBS,
        DeliverySystem::DvbS2 => SYS_DVBS2,
    };
    properties.push(DtvProperty::new(DTV_DELIVERY_SYSTEM, delivery_system));
    properties.push(DtvProperty::new(
        DTV_FREQUENCY,
        // Linux reports and accepts DVB-S/S2 frontend frequencies in kHz.
        (lnb.intermediate_frequency_hz(transponder.frequency_hz) / 1_000) as u32,
    ));
    properties.push(DtvProperty::new(DTV_SYMBOL_RATE, transponder.symbol_rate));
    properties.push(DtvProperty::new(
        DTV_INNER_FEC,
        transponder.fec.kernel_value(),
    ));
    properties.push(DtvProperty::new(
        DTV_INVERSION,
        transponder.inversion.kernel_value(),
    ));
    let modulation = match transponder.modulation {
        Modulation::Auto => {
            if transponder.system == DeliverySystem::DvbS {
                Modulation::Qpsk
            } else {
                Modulation::Auto
            }
        }
        explicit => explicit,
    };
    properties.push(DtvProperty::new(DTV_MODULATION, modulation.kernel_value()));
    properties.push(DtvProperty::new(
        DTV_VOLTAGE,
        if transponder.polarization.is_vertical() {
            SEC_VOLTAGE_13
        } else {
            SEC_VOLTAGE_18
        },
    ));
    properties.push(DtvProperty::new(
        DTV_TONE,
        if lnb.high_band(transponder.frequency_hz) {
            SEC_TONE_ON
        } else {
            SEC_TONE_OFF
        },
    ));
    if transponder.system == DeliverySystem::DvbS2 {
        properties.push(DtvProperty::new(
            DTV_PILOT,
            transponder.pilot.kernel_value(),
        ));
        properties.push(DtvProperty::new(
            DTV_ROLLOFF,
            transponder.roll_off.kernel_value(),
        ));
        if let Some(stream_id) = transponder.stream_id {
            properties.push(DtvProperty::new(DTV_STREAM_ID, stream_id as u32));
        }
    }
    properties.push(DtvProperty::new(DTV_TUNE, 0));
    properties
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrontendInfo {
    pub name: String,
    pub frequency_min_hz: u64,
    pub frequency_max_hz: u64,
    pub symbol_rate_min: u32,
    pub symbol_rate_max: u32,
    pub caps: u32,
    pub delivery_systems: Vec<DeliverySystem>,
}

pub struct Frontend {
    file: File,
    path: PathBuf,
}

impl Frontend {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_write(path, true)
    }

    pub fn open_read_only(path: &Path) -> Result<Self> {
        Self::open_with_write(path, false)
    }

    fn open_with_write(path: &Path, write: bool) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(write)
            .open(path)
            .map_err(|err| {
                Error::Tuner(format!(
                    "Frontend {} lässt sich nicht öffnen: {err}",
                    path.display()
                ))
            })?;
        Ok(Frontend {
            file,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn fd(&self) -> i32 {
        self.file.as_raw_fd()
    }

    pub fn raw_info(&self) -> Result<DvbFrontendInfo> {
        let mut info = DvbFrontendInfo::default();
        ioctl::read_into(
            self.fd(),
            ioctl::ior::<DvbFrontendInfo>(b'o', 61),
            &mut info,
        )
        .map_err(|err| Error::Tuner(format!("FE_GET_INFO fehlgeschlagen: {err}")))?;
        Ok(info)
    }

    pub fn info(&self) -> Result<FrontendInfo> {
        let raw = self.raw_info()?;
        let delivery_systems = self.delivery_systems().unwrap_or_default();
        // FE_GET_INFO uses kHz for the legacy FE_QPSK frontend type.
        let frequency_scale = if raw.frontend_type == 0 { 1_000 } else { 1 };
        Ok(FrontendInfo {
            name: raw.name_lossy(),
            frequency_min_hz: u64::from(raw.frequency_min) * frequency_scale,
            frequency_max_hz: u64::from(raw.frequency_max) * frequency_scale,
            symbol_rate_min: raw.symbol_rate_min,
            symbol_rate_max: raw.symbol_rate_max,
            caps: raw.caps,
            delivery_systems,
        })
    }

    pub fn delivery_systems(&self) -> Result<Vec<DeliverySystem>> {
        let mut property = DtvProperty::new(DTV_ENUM_DELSYS, 0);
        self.get_property(&mut property)?;
        let mut systems = Vec::new();
        for value in property.buffer() {
            let system = match u32::from(*value) {
                SYS_DVBS => DeliverySystem::DvbS,
                SYS_DVBS2 => DeliverySystem::DvbS2,
                _ => continue,
            };
            if !systems.contains(&system) {
                systems.push(system);
            }
        }
        Ok(systems)
    }

    pub fn set_properties(&self, properties: &mut [DtvProperty]) -> Result<()> {
        let wrapper = DtvProperties {
            num: properties.len() as u32,
            props: properties.as_mut_ptr(),
        };
        ioctl::write_from(self.fd(), ioctl::iow::<DtvProperties>(b'o', 82), &wrapper)
            .map_err(|err| Error::Tuner(format!("FE_SET_PROPERTY fehlgeschlagen: {err}")))?;
        for property in properties.iter() {
            if property.result() < 0 {
                return Err(Error::Tuner(format!(
                    "Eigenschaft {} wurde vom Treiber abgelehnt ({})",
                    property.cmd(),
                    property.result()
                )));
            }
        }
        Ok(())
    }

    pub fn status_bits(&self) -> Result<u32> {
        let mut bits: u32 = 0;
        match ioctl::read_into(self.fd(), ioctl::ior::<u32>(b'o', 69), &mut bits) {
            Ok(()) => Ok(bits),
            // The demodulator is asleep or still starting, so there is no lock yet.
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(0),
            Err(err) => Err(Error::Tuner(format!(
                "FE_READ_STATUS fehlgeschlagen: {err}"
            ))),
        }
    }

    pub fn read_stat(&self, cmd: u32) -> Result<Option<(u8, u64)>> {
        let mut property = DtvProperty::for_stats(cmd);
        self.get_property(&mut property)?;
        Ok(property.first_stat())
    }

    fn get_property(&self, property: &mut DtvProperty) -> Result<()> {
        let mut properties = DtvProperties {
            num: 1,
            props: property,
        };
        ioctl::read_into(
            self.fd(),
            ioctl::ior::<DtvProperties>(b'o', 83),
            &mut properties,
        )
        .map_err(|err| Error::Tuner(format!("FE_GET_PROPERTY fehlgeschlagen: {err}")))
    }

    pub fn lock_info(&self) -> Result<LockInfo> {
        let bits = self.status_bits()?;
        let signal_strength = self
            .read_stat(DTV_STAT_SIGNAL_STRENGTH)
            .ok()
            .flatten()
            .and_then(|(scale, value)| relative_percent(scale, value));
        let snr = self
            .read_stat(DTV_STAT_CNR)
            .ok()
            .flatten()
            .and_then(|(scale, value)| cnr_db(scale, value));
        let uncorrected_blocks = self
            .read_stat(DTV_STAT_ERROR_BLOCK_COUNT)
            .ok()
            .flatten()
            .map(|(_, value)| value as u32);
        Ok(LockInfo {
            lock: bits & FE_HAS_LOCK != 0,
            has_signal: bits & FE_HAS_SIGNAL != 0,
            has_carrier: bits & FE_HAS_CARRIER != 0,
            has_sync: bits & FE_HAS_SYNC != 0,
            signal_strength,
            snr,
            ber: None,
            uncorrected_blocks,
        })
    }

    pub fn send_diseqc_burst(&self, burst_b: bool) -> Result<()> {
        let argument = if burst_b { SEC_MINI_B } else { SEC_MINI_A };
        let result = unsafe {
            libc::ioctl(
                self.fd(),
                ioctl::io(b'o', 65) as libc::c_ulong,
                argument as libc::c_ulong,
            )
        };
        if result < 0 {
            return Err(Error::Tuner(format!(
                "DiSEqC-Burst fehlgeschlagen: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    pub fn send_diseqc_message(&self, message: &[u8]) -> Result<()> {
        if message.len() > 6 {
            return Err(Error::Tuner("DiSEqC-Nachricht länger als 6 Bytes".into()));
        }
        let mut command = DvbDiseqcMasterCmd::default();
        command.msg[..message.len()].copy_from_slice(message);
        command.msg_len = message.len() as u8;
        ioctl::write_from(
            self.fd(),
            ioctl::iow::<DvbDiseqcMasterCmd>(b'o', 63),
            &command,
        )
        .map_err(|err| Error::Tuner(format!("DiSEqC-Nachricht fehlgeschlagen: {err}")))
    }

    fn set_voltage(&self, voltage: u32) -> Result<()> {
        let request = ioctl::io(b'o', 67) as libc::c_ulong;
        if unsafe { libc::ioctl(self.fd(), request, voltage as libc::c_ulong) } < 0 {
            let error = std::io::Error::last_os_error();
            return Err(Error::Tuner(format!("LNB-Spannung: {error}")));
        }
        Ok(())
    }

    fn set_tone(&self, tone: u32) -> Result<()> {
        let request = ioctl::io(b'o', 66) as libc::c_ulong;
        if unsafe { libc::ioctl(self.fd(), request, tone as libc::c_ulong) } < 0 {
            let error = std::io::Error::last_os_error();
            return Err(Error::Tuner(format!("LNB-Umschaltton: {error}")));
        }
        Ok(())
    }

    /// Asks the LNB for the carrier. The high voltage blocks the cable for
    /// other receivers, so it stays on only for the message.
    fn tune_unicable(
        &self,
        transponder: &Transponder,
        lnb: &Lnb,
        unicable: &Unicable,
    ) -> Result<LockInfo> {
        let (message, frequency_hz) = unicable.request(transponder, lnb);
        self.set_tone(SEC_TONE_OFF)?;
        self.set_voltage(SEC_VOLTAGE_18)?;
        std::thread::sleep(Duration::from_millis(15));
        let sent = self.send_diseqc_message(&message);
        std::thread::sleep(Duration::from_millis(60));
        self.set_voltage(SEC_VOLTAGE_13)?;
        sent?;
        let mut properties = build_tune_properties(transponder, lnb);
        for property in &mut properties {
            let value = match property.cmd() {
                DTV_FREQUENCY => (frequency_hz / 1_000) as u32,
                DTV_VOLTAGE => SEC_VOLTAGE_13,
                DTV_TONE => SEC_TONE_OFF,
                // The mixer of the LNB may turn the spectrum around.
                DTV_INVERSION => sat_core::model::Inversion::Auto.kernel_value(),
                _ => continue,
            };
            *property = DtvProperty::new(property.cmd(), value);
        }
        self.set_properties(&mut properties)?;
        self.lock_info()
    }

    pub fn tune(&self, transponder: &Transponder, lnb: &Lnb) -> Result<LockInfo> {
        if let Some(unicable) = &lnb.unicable {
            return self.tune_unicable(transponder, lnb, unicable);
        }
        if transponder.diseqc != DiseqcCommand::None {
            let vertical = transponder.polarization.is_vertical();
            self.set_tone(SEC_TONE_OFF)?;
            self.set_voltage(if vertical {
                SEC_VOLTAGE_13
            } else {
                SEC_VOLTAGE_18
            })?;
            std::thread::sleep(Duration::from_millis(15));
            match transponder.diseqc {
                DiseqcCommand::Switch(port) => {
                    self.send_diseqc_message(&switch_message(port, transponder, lnb))?
                }
                burst => self.send_diseqc_burst(burst == DiseqcCommand::BurstB)?,
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let mut properties = build_tune_properties(transponder, lnb);
        self.set_properties(&mut properties)?;
        self.lock_info()
    }
}

pub fn relative_percent(scale: u8, value: u64) -> Option<f32> {
    match scale {
        FE_SCALE_RELATIVE => Some((value as f32 / 655.35).clamp(0.0, 100.0)),
        _ => None,
    }
}

pub fn cnr_db(scale: u8, value: u64) -> Option<f32> {
    match scale {
        FE_SCALE_DECIBEL => Some((value as i64 as f64 / 1000.0) as f32),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_core::model::{Fec, Inversion, Pilot, Polarization, RollOff};

    fn transponder() -> Transponder {
        let mut transponder =
            Transponder::new(12_692_000_000, Polarization::Horizontal, 22_000_000);
        transponder.fec = Fec::F5_6;
        transponder.modulation = Modulation::Psk8;
        transponder.pilot = Pilot::On;
        transponder.roll_off = RollOff::R25;
        transponder.inversion = Inversion::Auto;
        transponder
    }

    fn command_of(properties: &[DtvProperty], cmd: u32) -> Option<u32> {
        properties
            .iter()
            .find(|property| property.cmd() == cmd)
            .map(|property| property.as_u32())
    }

    #[test]
    fn universal_lnb_converts_to_intermediate_frequency() {
        let lnb = Lnb::universal();
        assert_eq!(lnb.intermediate_frequency_hz(11_303_000_000), 1_553_000_000);
        assert_eq!(lnb.intermediate_frequency_hz(12_692_000_000), 2_092_000_000);
        assert!(lnb.high_band(12_692_000_000));
        assert!(!lnb.high_band(11_303_000_000));
    }

    #[test]
    fn tune_properties_start_with_clear_and_end_with_tune() {
        let properties = build_tune_properties(&transponder(), &Lnb::universal());
        assert_eq!(properties.first().unwrap().cmd(), DTV_CLEAR);
        assert_eq!(properties.last().unwrap().cmd(), DTV_TUNE);
        assert_eq!(
            command_of(&properties, DTV_DELIVERY_SYSTEM),
            Some(SYS_DVBS2)
        );
        assert_eq!(command_of(&properties, DTV_FREQUENCY), Some(2_092_000));
        assert_eq!(command_of(&properties, DTV_SYMBOL_RATE), Some(22_000_000));
        assert_eq!(command_of(&properties, DTV_INNER_FEC), Some(5));
        assert_eq!(command_of(&properties, DTV_VOLTAGE), Some(SEC_VOLTAGE_18));
        assert_eq!(command_of(&properties, DTV_TONE), Some(SEC_TONE_ON));
        assert_eq!(command_of(&properties, DTV_PILOT), Some(0));
        assert_eq!(command_of(&properties, DTV_ROLLOFF), Some(2));
        assert_eq!(command_of(&properties, DTV_MODULATION), Some(9));
    }

    #[test]
    fn switches_and_single_cable_lnbs_get_the_right_message() {
        let mut transponder = transponder();
        let lnb = Lnb::universal();
        assert_eq!(switch_message(0, &transponder, &lnb)[3], 0xf3);
        assert_eq!(switch_message(1, &transponder, &lnb)[3], 0xf7);
        let mut unicable = Unicable {
            slot: 2,
            frequency_hz: 1_210_000_000,
            jess: false,
        };
        // 2092 + 1210 MHz is no multiple of 4 MHz, so the carrier is beside it.
        let (message, frequency) = unicable.request(&transponder, &lnb);
        assert_eq!(message, [0xe0, 0x10, 0x5a, 0b0100_1101, 0xdc]);
        assert_eq!(frequency, 1_212_000_000);
        transponder.polarization = Polarization::Vertical;
        transponder.frequency_hz = 11_303_500_000;
        transponder.diseqc = DiseqcCommand::Switch(1);
        unicable.jess = true;
        let (message, frequency) = unicable.request(&transponder, &lnb);
        // 1553.5 MHz is requested as 1554 MHz.
        assert_eq!(message, [0x70, 2 << 3 | 5, 0xae, 1 << 2]);
        assert_eq!(frequency, 1_209_500_000);
    }

    #[test]
    fn vertical_polarization_switches_to_13_volt() {
        let mut transponder = transponder();
        transponder.polarization = Polarization::Vertical;
        let properties = build_tune_properties(&transponder, &Lnb::universal());
        assert_eq!(command_of(&properties, DTV_VOLTAGE), Some(SEC_VOLTAGE_13));
    }

    #[test]
    fn dvb_s_tuning_omits_s2_only_properties() {
        let mut transponder = transponder();
        transponder.system = DeliverySystem::DvbS;
        transponder.modulation = Modulation::Auto;
        let properties = build_tune_properties(&transponder, &Lnb::universal());
        assert_eq!(command_of(&properties, DTV_DELIVERY_SYSTEM), Some(SYS_DVBS));
        assert_eq!(command_of(&properties, DTV_MODULATION), Some(0));
        assert!(command_of(&properties, DTV_PILOT).is_none());
        assert!(command_of(&properties, DTV_ROLLOFF).is_none());
    }

    #[test]
    fn multistream_id_is_requested_for_s2() {
        let mut transponder = transponder();
        transponder.stream_id = Some(2);
        let properties = build_tune_properties(&transponder, &Lnb::universal());
        assert_eq!(command_of(&properties, DTV_STREAM_ID), Some(2));
    }

    #[test]
    fn stat_scaling_is_converted() {
        let strength = relative_percent(FE_SCALE_RELATIVE, 32_767).unwrap();
        assert!((strength - 50.0).abs() < 0.01, "{strength}");
        assert_eq!(relative_percent(FE_SCALE_DECIBEL, 1), None);
        let cnr = cnr_db(FE_SCALE_DECIBEL, 12_345).unwrap();
        assert!((cnr - 12.345).abs() < 0.001, "{cnr}");
        assert_eq!(cnr_db(FE_SCALE_RELATIVE, 12_345), None);
    }
}
