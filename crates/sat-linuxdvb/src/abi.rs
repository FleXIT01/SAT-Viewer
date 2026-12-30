pub const DTV_UNDEFINED: u32 = 0;
pub const DTV_TUNE: u32 = 1;
pub const DTV_CLEAR: u32 = 2;
pub const DTV_FREQUENCY: u32 = 3;
pub const DTV_MODULATION: u32 = 4;
pub const DTV_INVERSION: u32 = 6;
pub const DTV_DISEQC_MASTER: u32 = 7;
pub const DTV_SYMBOL_RATE: u32 = 8;
pub const DTV_INNER_FEC: u32 = 9;
pub const DTV_VOLTAGE: u32 = 10;
pub const DTV_TONE: u32 = 11;
pub const DTV_PILOT: u32 = 12;
pub const DTV_ROLLOFF: u32 = 13;
pub const DTV_DELIVERY_SYSTEM: u32 = 17;
pub const DTV_STREAM_ID: u32 = 42;
pub const DTV_ENUM_DELSYS: u32 = 44;
pub const DTV_STAT_SIGNAL_STRENGTH: u32 = 62;
pub const DTV_STAT_CNR: u32 = 63;
pub const DTV_STAT_ERROR_BLOCK_COUNT: u32 = 68;

pub const SYS_DVBS: u32 = 5;
pub const SYS_DVBS2: u32 = 6;

pub const SEC_VOLTAGE_13: u32 = 0;
pub const SEC_VOLTAGE_18: u32 = 1;
pub const SEC_VOLTAGE_OFF: u32 = 2;

pub const SEC_TONE_ON: u32 = 0;
pub const SEC_TONE_OFF: u32 = 1;

pub const FE_HAS_SIGNAL: u32 = 0x01;
pub const FE_HAS_CARRIER: u32 = 0x02;
pub const FE_HAS_VITERBI: u32 = 0x04;
pub const FE_HAS_SYNC: u32 = 0x08;
pub const FE_HAS_LOCK: u32 = 0x10;

pub const FE_SCALE_NOT_AVAILABLE: u8 = 0;
pub const FE_SCALE_DECIBEL: u8 = 1;
pub const FE_SCALE_RELATIVE: u8 = 2;
pub const FE_SCALE_COUNTER: u8 = 3;

pub const DMX_OUT_DECODER: i32 = 0;
pub const DMX_OUT_TAP: i32 = 1;
pub const DMX_OUT_TS_TAP: i32 = 2;
pub const DMX_OUT_TSDEMUX_TAP: i32 = 3;

pub const DMX_IN_FRONTEND: i32 = 0;

pub const DMX_PES_AUDIO0: i32 = 0;
pub const DMX_PES_VIDEO0: i32 = 1;
pub const DMX_PES_TELETEXT0: i32 = 2;
pub const DMX_PES_SUBTITLE0: i32 = 3;
pub const DMX_PES_PCR0: i32 = 4;
pub const DMX_PES_OTHER: i32 = 20;

pub const DMX_CHECK_CRC: u32 = 1;
pub const DMX_ONESHOT: u32 = 2;
pub const DMX_IMMEDIATE_START: u32 = 4;

pub const DMX_FILTER_SIZE: usize = 16;

pub const CA_CI: i32 = 1;
pub const CA_CI_LINK: i32 = 2;
pub const CA_CI_PHYS: i32 = 4;
pub const CA_DESCR: i32 = 8;
pub const CA_SC: i32 = 128;

pub const CA_CI_MODULE_PRESENT: u32 = 1;
pub const CA_CI_MODULE_READY: u32 = 2;

pub const MAX_DTV_STATS: usize = 4;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct DvbFrontendInfo {
    pub name: [u8; 128],
    pub frontend_type: u32,
    pub frequency_min: u32,
    pub frequency_max: u32,
    pub frequency_stepsize: u32,
    pub frequency_tolerance: u32,
    pub symbol_rate_min: u32,
    pub symbol_rate_max: u32,
    pub symbol_rate_tolerance: u32,
    pub notifier_delay: u32,
    pub caps: u32,
}

impl Default for DvbFrontendInfo {
    fn default() -> Self {
        DvbFrontendInfo {
            name: [0; 128],
            frontend_type: 0,
            frequency_min: 0,
            frequency_max: 0,
            frequency_stepsize: 0,
            frequency_tolerance: 0,
            symbol_rate_min: 0,
            symbol_rate_max: 0,
            symbol_rate_tolerance: 0,
            notifier_delay: 0,
            caps: 0,
        }
    }
}

impl DvbFrontendInfo {
    pub fn name_lossy(&self) -> String {
        let end = self
            .name
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(self.name.len());
        String::from_utf8_lossy(&self.name[..end])
            .trim()
            .to_string()
    }
}

pub const DTV_PROPERTY_SIZE: usize = 76;
pub const DTV_PROPERTY_DATA_OFFSET: usize = 16;
pub const DTV_PROPERTY_RESULT_OFFSET: usize = 72;
pub const DTV_STAT_SIZE: usize = 9;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct DtvProperty {
    bytes: [u8; DTV_PROPERTY_SIZE],
}

impl Default for DtvProperty {
    fn default() -> Self {
        DtvProperty {
            bytes: [0; DTV_PROPERTY_SIZE],
        }
    }
}

impl std::fmt::Debug for DtvProperty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DtvProperty {{ cmd: {}, data: {}, result: {} }}",
            self.cmd(),
            self.as_u32(),
            self.result()
        )
    }
}

impl DtvProperty {
    pub fn new(cmd: u32, data: u32) -> Self {
        let mut property = DtvProperty::default();
        property.set_cmd(cmd);
        property.set_u32(data);
        property
    }

    pub fn for_stats(cmd: u32) -> Self {
        let mut property = DtvProperty::new(cmd, 0);
        property.set_stat_len(MAX_DTV_STATS as u8);
        property
    }

    pub fn set_cmd(&mut self, cmd: u32) {
        self.bytes[0..4].copy_from_slice(&cmd.to_ne_bytes());
    }

    pub fn cmd(&self) -> u32 {
        u32::from_ne_bytes([self.bytes[0], self.bytes[1], self.bytes[2], self.bytes[3]])
    }

    pub fn set_u32(&mut self, value: u32) {
        self.bytes[DTV_PROPERTY_DATA_OFFSET..DTV_PROPERTY_DATA_OFFSET + 4]
            .copy_from_slice(&value.to_ne_bytes());
    }

    pub fn as_u32(&self) -> u32 {
        let offset = DTV_PROPERTY_DATA_OFFSET;
        u32::from_ne_bytes([
            self.bytes[offset],
            self.bytes[offset + 1],
            self.bytes[offset + 2],
            self.bytes[offset + 3],
        ])
    }

    pub fn result(&self) -> i32 {
        let offset = DTV_PROPERTY_RESULT_OFFSET;
        i32::from_ne_bytes([
            self.bytes[offset],
            self.bytes[offset + 1],
            self.bytes[offset + 2],
            self.bytes[offset + 3],
        ])
    }

    pub fn set_stat_len(&mut self, len: u8) {
        self.bytes[DTV_PROPERTY_DATA_OFFSET] = len;
    }

    pub fn stat_len(&self) -> u8 {
        self.bytes[DTV_PROPERTY_DATA_OFFSET]
    }

    pub fn set_stat(&mut self, index: usize, scale: u8, value: u64) {
        if index >= MAX_DTV_STATS {
            return;
        }
        let offset = DTV_PROPERTY_DATA_OFFSET + 1 + index * DTV_STAT_SIZE;
        self.bytes[offset] = scale;
        self.bytes[offset + 1..offset + DTV_STAT_SIZE].copy_from_slice(&value.to_ne_bytes());
    }

    pub fn stat(&self, index: usize) -> Option<(u8, u64)> {
        if index >= MAX_DTV_STATS {
            return None;
        }
        let offset = DTV_PROPERTY_DATA_OFFSET + 1 + index * DTV_STAT_SIZE;
        let scale = self.bytes[offset];
        let mut value = [0u8; 8];
        value.copy_from_slice(&self.bytes[offset + 1..offset + DTV_STAT_SIZE]);
        Some((scale, u64::from_ne_bytes(value)))
    }

    pub fn first_stat(&self) -> Option<(u8, u64)> {
        if self.stat_len() == 0 {
            return None;
        }
        self.stat(0)
    }

    pub fn buffer(&self) -> &[u8] {
        const BUFFER_SIZE: usize = 32;
        const LENGTH: usize = DTV_PROPERTY_DATA_OFFSET + BUFFER_SIZE;
        let length = u32::from_ne_bytes(self.bytes[LENGTH..LENGTH + 4].try_into().unwrap());
        let length = (length as usize).min(BUFFER_SIZE);
        &self.bytes[DTV_PROPERTY_DATA_OFFSET..DTV_PROPERTY_DATA_OFFSET + length]
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct DtvProperties {
    pub num: u32,
    pub props: *mut DtvProperty,
}

impl Default for DtvProperties {
    fn default() -> Self {
        DtvProperties {
            num: 0,
            props: std::ptr::null_mut(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DmxFilter {
    pub filter: [u8; DMX_FILTER_SIZE],
    pub mask: [u8; DMX_FILTER_SIZE],
    pub mode: [u8; DMX_FILTER_SIZE],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct DmxSctFilterParams {
    pub pid: u16,
    pub filter: DmxFilter,
    pub timeout: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct DmxPesFilterParams {
    pub pid: u16,
    pub input: i32,
    pub output: i32,
    pub pes_type: i32,
    pub flags: u32,
}

impl Default for DmxPesFilterParams {
    fn default() -> Self {
        DmxPesFilterParams {
            pid: 0x1FFF,
            input: DMX_IN_FRONTEND,
            output: DMX_OUT_TS_TAP,
            pes_type: DMX_PES_OTHER,
            flags: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct DvbDiseqcMasterCmd {
    pub msg: [u8; 6],
    pub msg_len: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CaSlotInfo {
    pub num: i32,
    pub slot_type: i32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CaDescrInfo {
    pub num: u32,
    pub descr_type: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CaCaps {
    pub slot_num: u32,
    pub slot_type: u32,
    pub descr_num: u32,
    pub descr_type: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CaMsg {
    pub index: u32,
    pub msg_type: u32,
    pub length: u32,
    pub msg: [u8; 256],
}

impl Default for CaMsg {
    fn default() -> Self {
        CaMsg {
            index: 0,
            msg_type: 0,
            length: 0,
            msg: [0; 256],
        }
    }
}

impl std::fmt::Debug for CaMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "CaMsg {{ index: {}, type: {}, length: {} }}",
            self.index, self.msg_type, self.length
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn dtv_property_offsets_match_kernel() {
        assert_eq!(DTV_PROPERTY_DATA_OFFSET, 16);
        assert_eq!(DTV_PROPERTY_RESULT_OFFSET, 72);
        assert_eq!(DTV_PROPERTY_DATA_OFFSET + DTV_STAT_SIZE, 25);
        assert_eq!(offset_of!(DmxSctFilterParams, filter), 2);
        assert_eq!(offset_of!(DmxSctFilterParams, timeout), 52);
        assert_eq!(offset_of!(DmxSctFilterParams, flags), 56);
        assert_eq!(offset_of!(DmxPesFilterParams, input), 4);
        assert_eq!(offset_of!(CaMsg, msg), 12);
    }

    #[test]
    fn property_values_roundtrip() {
        let property = DtvProperty::new(DTV_FREQUENCY, 1_553_000);
        assert_eq!(property.cmd(), DTV_FREQUENCY);
        assert_eq!(property.as_u32(), 1_553_000);
        assert_eq!(property.result(), 0);
        assert_eq!(property.bytes().len(), 76);
    }

    #[test]
    fn stats_property_reports_scale() {
        let mut property = DtvProperty::for_stats(DTV_STAT_SIGNAL_STRENGTH);
        assert_eq!(property.stat_len(), MAX_DTV_STATS as u8);
        assert!(property.first_stat().is_some());
        property.set_stat_len(1);
        property.set_stat(0, FE_SCALE_RELATIVE, 32_767);
        let (scale, value) = property.first_stat().unwrap();
        assert_eq!(scale, FE_SCALE_RELATIVE);
        assert_eq!(value, 32_767);
        assert!(property.stat(MAX_DTV_STATS).is_none());
    }

    #[test]
    fn second_stat_slot_is_written() {
        let mut property = DtvProperty::for_stats(DTV_STAT_CNR);
        property.set_stat(1, 0, SYS_DVBS2 as u64);
        assert_eq!(property.stat(1), Some((0, SYS_DVBS2 as u64)));
    }

    #[test]
    fn delivery_systems_use_the_kernel_buffer_layout() {
        let mut property = DtvProperty::new(DTV_ENUM_DELSYS, 0);
        property.bytes[16..19].copy_from_slice(&[SYS_DVBS as u8, SYS_DVBS2 as u8, 0xFF]);
        property.bytes[48..52].copy_from_slice(&2u32.to_ne_bytes());
        assert_eq!(property.buffer(), &[SYS_DVBS as u8, SYS_DVBS2 as u8]);
    }

    #[test]
    fn frontend_name_is_trimmed() {
        let mut info = DvbFrontendInfo::default();
        info.name[..8].copy_from_slice(b"TBS 5580");
        assert_eq!(info.name_lossy(), "TBS 5580");
    }
}
