use crate::error::{Error, Result};
use std::fmt;

pub const PID_PAT: u16 = 0x0000;
pub const PID_CAT: u16 = 0x0001;
pub const PID_NIT: u16 = 0x0010;
pub const PID_SDT: u16 = 0x0011;
pub const PID_EIT: u16 = 0x0012;
pub const PID_NULL: u16 = 0x1FFF;

pub const TABLE_ID_PAT: u8 = 0x00;
pub const TABLE_ID_CAT: u8 = 0x01;
pub const TABLE_ID_PMT: u8 = 0x02;
pub const TABLE_ID_NIT_ACTUAL: u8 = 0x40;
pub const TABLE_ID_SDT_ACTUAL: u8 = 0x42;
pub const TABLE_ID_BAT: u8 = 0x4A;
pub const TABLE_ID_EIT_PF_ACTUAL: u8 = 0x4E;

pub const DESCRIPTOR_CA: u8 = 0x09;
pub const DESCRIPTOR_SATELLITE_DELIVERY_SYSTEM: u8 = 0x43;
pub const DESCRIPTOR_SERVICE: u8 = 0x48;
pub const DESCRIPTOR_SHORT_EVENT: u8 = 0x4D;
pub const DESCRIPTOR_EXTENDED_EVENT: u8 = 0x4E;
pub const DESCRIPTOR_LOGICAL_CHANNEL: u8 = 0x83;

pub fn crc32_mpeg(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for byte in data {
        crc ^= (*byte as u32) << 24;
        for _ in 0..8 {
            if crc & 0x8000_0000 != 0 {
                crc = (crc << 1) ^ 0x04C1_1DB7;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

#[derive(Clone, PartialEq, Eq)]
pub struct RawSection {
    pub pid: u16,
    pub data: Vec<u8>,
}

impl fmt::Debug for RawSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RawSection {{ pid: 0x{:04X}, len: {} }}",
            self.pid,
            self.data.len()
        )
    }
}

impl RawSection {
    pub fn new(pid: u16, data: Vec<u8>) -> Self {
        RawSection { pid, data }
    }

    pub fn table_id(&self) -> Option<u8> {
        self.data.first().copied()
    }

    pub fn parse(&self) -> Option<Section<'_>> {
        Section::parse(self.pid, &self.data)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section<'a> {
    pub pid: u16,
    pub table_id: u8,
    pub table_id_extension: u16,
    pub version: u8,
    pub current_next: bool,
    pub section_number: u8,
    pub last_section_number: u8,
    pub payload: &'a [u8],
}

impl<'a> Section<'a> {
    pub fn parse(pid: u16, data: &'a [u8]) -> Option<Section<'a>> {
        if data.len() < 12 {
            return None;
        }
        let table_id = data[0];
        if (0x70..=0x73).contains(&table_id) {
            return None;
        }
        let section_length = ((data[1] as usize & 0x0F) << 8) | data[2] as usize;
        let total = 3 + section_length;
        if section_length < 9 || data.len() < total {
            return None;
        }
        let section = &data[..total];
        if crc32_mpeg(section) != 0 {
            return None;
        }
        Some(Section {
            pid,
            table_id,
            table_id_extension: u16::from_be_bytes([section[3], section[4]]),
            version: (section[5] >> 1) & 0x1F,
            current_next: section[5] & 0x01 != 0,
            section_number: section[6],
            last_section_number: section[7],
            payload: &section[8..total - 4],
        })
    }

    pub fn is_multiple_sections(&self) -> bool {
        self.last_section_number > 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Descriptor<'a> {
    pub tag: u8,
    pub data: &'a [u8],
}

pub fn parse_descriptors(data: &[u8]) -> Vec<Descriptor<'_>> {
    let mut out = Vec::new();
    let mut rest = data;
    while rest.len() >= 2 {
        let tag = rest[0];
        let len = rest[1] as usize;
        if rest.len() < 2 + len {
            break;
        }
        out.push(Descriptor {
            tag,
            data: &rest[2..2 + len],
        });
        rest = &rest[2 + len..];
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct PatEntry {
    pub program_number: u16,
    pub pid: u16,
}

pub fn parse_pat(payload: &[u8]) -> Vec<PatEntry> {
    let mut out = Vec::new();
    let mut rest = payload;
    while rest.len() >= 4 {
        let program_number = u16::from_be_bytes([rest[0], rest[1]]);
        let pid = (((rest[2] as u16) & 0x1F) << 8) | rest[3] as u16;
        if program_number != 0 {
            out.push(PatEntry {
                program_number,
                pid,
            });
        }
        rest = &rest[4..];
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct PmtStream<'a> {
    pub stream_type: u8,
    pub pid: u16,
    pub descriptors: Vec<Descriptor<'a>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PmtInfo<'a> {
    pub pcr_pid: u16,
    pub program_descriptors: Vec<Descriptor<'a>>,
    pub streams: Vec<PmtStream<'a>>,
}

impl<'a> PmtInfo<'a> {
    pub fn ca_system_ids(&self) -> Vec<u16> {
        let mut ids: Vec<u16> = self
            .program_descriptors
            .iter()
            .filter(|d| d.tag == DESCRIPTOR_CA)
            .filter_map(|d| ca_system_id(d.data))
            .collect();
        for stream in &self.streams {
            for descriptor in stream.descriptors.iter().filter(|d| d.tag == DESCRIPTOR_CA) {
                if let Some(id) = ca_system_id(descriptor.data) {
                    ids.push(id);
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

pub fn ca_system_id(data: &[u8]) -> Option<u16> {
    if data.len() < 2 {
        return None;
    }
    Some(u16::from_be_bytes([data[0], data[1]]))
}

pub fn parse_pmt(payload: &[u8]) -> Option<PmtInfo<'_>> {
    if payload.len() < 4 {
        return None;
    }
    let pcr_pid = (((payload[0] as u16) & 0x1F) << 8) | payload[1] as u16;
    let program_info_length = (((payload[2] as usize) & 0x0F) << 8) | payload[3] as usize;
    let mut offset = 4;
    if payload.len() < offset + program_info_length {
        return None;
    }
    let program_descriptors = parse_descriptors(&payload[offset..offset + program_info_length]);
    offset += program_info_length;
    let mut streams = Vec::new();
    while payload.len() >= offset + 5 {
        let stream_type = payload[offset];
        let pid = (((payload[offset + 1] as u16) & 0x1F) << 8) | payload[offset + 2] as u16;
        let es_info_length =
            (((payload[offset + 3] as usize) & 0x0F) << 8) | payload[offset + 4] as usize;
        let desc_start = offset + 5;
        let desc_end = desc_start + es_info_length;
        if payload.len() < desc_end {
            break;
        }
        streams.push(PmtStream {
            stream_type,
            pid,
            descriptors: parse_descriptors(&payload[desc_start..desc_end]),
        });
        offset = desc_end;
    }
    Some(PmtInfo {
        pcr_pid,
        program_descriptors,
        streams,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServiceDescriptor<'a> {
    pub service_type: u8,
    pub provider_name: &'a [u8],
    pub service_name: &'a [u8],
}

pub fn parse_service_descriptor(data: &[u8]) -> Option<ServiceDescriptor<'_>> {
    if data.len() < 2 {
        return None;
    }
    let service_type = data[0];
    let provider_len = data[1] as usize;
    if data.len() < 2 + provider_len + 1 {
        return None;
    }
    let provider_name = &data[2..2 + provider_len];
    let name_len = data[2 + provider_len] as usize;
    let name_start = 3 + provider_len;
    if data.len() < name_start + name_len {
        return None;
    }
    Some(ServiceDescriptor {
        service_type,
        provider_name,
        service_name: &data[name_start..name_start + name_len],
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct SdtEntry<'a> {
    pub service_id: u16,
    pub eit_schedule: bool,
    pub eit_present_following: bool,
    pub running_status: u8,
    pub free_ca_mode: bool,
    pub descriptors: Vec<Descriptor<'a>>,
}

impl<'a> SdtEntry<'a> {
    pub fn service_descriptor(&self) -> Option<ServiceDescriptor<'a>> {
        self.descriptors
            .iter()
            .find(|d| d.tag == DESCRIPTOR_SERVICE)
            .and_then(|d| parse_service_descriptor(d.data))
    }
}

pub fn parse_sdt(payload: &[u8]) -> Vec<SdtEntry<'_>> {
    let mut out = Vec::new();
    if payload.len() < 3 {
        return out;
    }
    let mut offset = 3;
    while payload.len() >= offset + 5 {
        let service_id = u16::from_be_bytes([payload[offset], payload[offset + 1]]);
        let eit_schedule = payload[offset + 2] & 0x02 != 0;
        let eit_present_following = payload[offset + 2] & 0x01 != 0;
        let running_status = (payload[offset + 3] >> 5) & 0x07;
        let free_ca_mode = payload[offset + 3] & 0x10 != 0;
        let loop_length =
            (((payload[offset + 3] as usize) & 0x0F) << 8) | payload[offset + 4] as usize;
        let desc_start = offset + 5;
        let desc_end = desc_start + loop_length;
        if payload.len() < desc_end {
            break;
        }
        out.push(SdtEntry {
            service_id,
            eit_schedule,
            eit_present_following,
            running_status,
            free_ca_mode,
            descriptors: parse_descriptors(&payload[desc_start..desc_end]),
        });
        offset = desc_end;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct SatelliteDeliverySystem<'a> {
    pub frequency_hz: u64,
    pub orbital_position_tenths: u16,
    pub polarization: u8,
    pub roll_off: u8,
    pub modulation_system: u8,
    pub modulation_type: u8,
    pub symbol_rate: u32,
    pub fec_inner: u8,
    pub raw: &'a [u8],
}

fn bcd_to_u32(bytes: &[u8]) -> Option<u32> {
    let mut value: u32 = 0;
    for byte in bytes {
        let high = byte >> 4;
        let low = byte & 0x0F;
        if high > 9 || low > 9 {
            return None;
        }
        value = value
            .checked_mul(100)?
            .checked_add((high as u32) * 10 + low as u32)?;
    }
    Some(value)
}

pub fn parse_satellite_delivery_system(data: &[u8]) -> Option<SatelliteDeliverySystem<'_>> {
    if data.len() < 11 {
        return None;
    }
    let frequency = bcd_to_u32(&data[0..4])?;
    let orbital = bcd_to_u32(&data[4..6])? as u16;
    let polarization = (data[6] >> 5) & 0x03;
    let roll_off = (data[6] >> 3) & 0x03;
    let modulation_system = (data[6] >> 2) & 0x01;
    let modulation_type = data[6] & 0x03;
    let symbol_rate =
        (bcd_to_u32(&data[7..10])?.checked_mul(10)? + (data[10] >> 4) as u32).checked_mul(100)?;
    let fec_inner = data[10] & 0x0F;
    Some(SatelliteDeliverySystem {
        frequency_hz: frequency as u64 * 10_000,
        orbital_position_tenths: orbital,
        polarization,
        roll_off,
        modulation_system,
        modulation_type,
        symbol_rate,
        fec_inner,
        raw: data,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct NitTransport<'a> {
    pub transport_stream_id: u16,
    pub original_network_id: u16,
    pub descriptors: Vec<Descriptor<'a>>,
}

impl<'a> NitTransport<'a> {
    pub fn satellite_delivery_systems(&self) -> Vec<SatelliteDeliverySystem<'a>> {
        self.descriptors
            .iter()
            .filter(|d| d.tag == DESCRIPTOR_SATELLITE_DELIVERY_SYSTEM)
            .filter_map(|d| parse_satellite_delivery_system(d.data))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NitInfo<'a> {
    pub network_descriptors: Vec<Descriptor<'a>>,
    pub transports: Vec<NitTransport<'a>>,
}

pub fn parse_nit(payload: &[u8]) -> Option<NitInfo<'_>> {
    if payload.len() < 2 {
        return None;
    }
    let network_descriptors_length = (((payload[0] as usize) & 0x0F) << 8) | payload[1] as usize;
    let mut offset = 2;
    if payload.len() < offset + network_descriptors_length + 2 {
        return None;
    }
    let network_descriptors =
        parse_descriptors(&payload[offset..offset + network_descriptors_length]);
    offset += network_descriptors_length;
    let transport_stream_loop_length =
        (((payload[offset] as usize) & 0x0F) << 8) | payload[offset + 1] as usize;
    offset += 2;
    let loop_end = (offset + transport_stream_loop_length).min(payload.len());
    let mut transports = Vec::new();
    while loop_end >= offset + 6 {
        let transport_stream_id = u16::from_be_bytes([payload[offset], payload[offset + 1]]);
        let original_network_id = u16::from_be_bytes([payload[offset + 2], payload[offset + 3]]);
        let length = (((payload[offset + 4] as usize) & 0x0F) << 8) | payload[offset + 5] as usize;
        let desc_start = offset + 6;
        let desc_end = desc_start + length;
        if desc_end > loop_end {
            break;
        }
        transports.push(NitTransport {
            transport_stream_id,
            original_network_id,
            descriptors: parse_descriptors(&payload[desc_start..desc_end]),
        });
        offset = desc_end;
    }
    Some(NitInfo {
        network_descriptors,
        transports,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct LogicalChannel {
    pub service_id: u16,
    pub visible: bool,
    pub logical_channel_number: u16,
}

pub fn parse_logical_channel_descriptor(data: &[u8]) -> Vec<LogicalChannel> {
    let mut out = Vec::new();
    let mut offset = 0;
    while data.len() >= offset + 4 {
        let service_id = u16::from_be_bytes([data[offset], data[offset + 1]]);
        let visible = data[offset + 2] & 0x80 != 0;
        let lcn = (((data[offset + 2] as u16) & 0x03) << 8) | data[offset + 3] as u16;
        out.push(LogicalChannel {
            service_id,
            visible,
            logical_channel_number: lcn,
        });
        offset += 4;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShortEvent<'a> {
    pub language: &'a [u8],
    pub event_name: &'a [u8],
    pub text: &'a [u8],
}

pub fn parse_short_event_descriptor(data: &[u8]) -> Option<ShortEvent<'_>> {
    if data.len() < 5 {
        return None;
    }
    let language = &data[0..3];
    let name_len = data[3] as usize;
    if data.len() < 4 + name_len + 1 {
        return None;
    }
    let event_name = &data[4..4 + name_len];
    let text_len = data[4 + name_len] as usize;
    let text_start = 5 + name_len;
    if data.len() < text_start + text_len {
        return None;
    }
    Some(ShortEvent {
        language,
        event_name,
        text: &data[text_start..text_start + text_len],
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct EitEvent<'a> {
    pub service_id: u16,
    pub event_id: u16,
    pub start_time_bcd: [u8; 5],
    pub duration_bcd: [u8; 3],
    pub running_status: u8,
    pub descriptors: Vec<Descriptor<'a>>,
}

impl<'a> EitEvent<'a> {
    pub fn short_event(&self) -> Option<ShortEvent<'a>> {
        self.descriptors
            .iter()
            .find(|d| d.tag == DESCRIPTOR_SHORT_EVENT)
            .and_then(|d| parse_short_event_descriptor(d.data))
    }

    /// Encoded parts of the long description, in order.
    pub fn extended_texts(&self) -> Vec<&'a [u8]> {
        self.descriptors
            .iter()
            .filter(|d| d.tag == DESCRIPTOR_EXTENDED_EVENT)
            .filter_map(|d| {
                let items = *d.data.get(4)? as usize;
                let length = *d.data.get(5 + items)? as usize;
                d.data.get(6 + items..6 + items + length)
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EitInfo<'a> {
    pub service_id: u16,
    pub transport_stream_id: u16,
    pub original_network_id: u16,
    pub events: Vec<EitEvent<'a>>,
}

pub fn parse_eit<'a>(section: &Section<'a>) -> Option<EitInfo<'a>> {
    let payload = section.payload;
    if !(TABLE_ID_EIT_PF_ACTUAL..=0x6F).contains(&section.table_id) || payload.len() < 6 {
        return None;
    }
    let mut events = Vec::new();
    // Two ids, segment_last_section_number and last_table_id come before the events.
    let mut offset = 6;
    while payload.len() >= offset + 12 {
        let event_id = u16::from_be_bytes([payload[offset], payload[offset + 1]]);
        let mut start = [0u8; 5];
        start.copy_from_slice(&payload[offset + 2..offset + 7]);
        let mut duration = [0u8; 3];
        duration.copy_from_slice(&payload[offset + 7..offset + 10]);
        let running_status = (payload[offset + 10] >> 5) & 0x07;
        let length =
            (((payload[offset + 10] as usize) & 0x0F) << 8) | payload[offset + 11] as usize;
        let desc_start = offset + 12;
        let desc_end = desc_start + length;
        if payload.len() < desc_end {
            break;
        }
        events.push(EitEvent {
            service_id: section.table_id_extension,
            event_id,
            start_time_bcd: start,
            duration_bcd: duration,
            running_status,
            descriptors: parse_descriptors(&payload[desc_start..desc_end]),
        });
        offset = desc_end;
    }
    Some(EitInfo {
        service_id: section.table_id_extension,
        transport_stream_id: u16::from_be_bytes([payload[0], payload[1]]),
        original_network_id: u16::from_be_bytes([payload[2], payload[3]]),
        events,
    })
}

pub const MJD_UNIX_EPOCH: u32 = 40_587;

fn bcd_byte(byte: u8) -> Option<u32> {
    let high = (byte >> 4) as u32;
    let low = (byte & 0x0F) as u32;
    if high > 9 || low > 9 {
        return None;
    }
    Some(high * 10 + low)
}

pub fn bcd_time_to_unix(start: [u8; 5], duration: [u8; 3]) -> Option<(i64, u32)> {
    let mjd = u16::from_be_bytes([start[0], start[1]]) as u32;
    if mjd < MJD_UNIX_EPOCH {
        return None;
    }
    let hour = bcd_byte(start[2])?;
    let minute = bcd_byte(start[3])?;
    let second = bcd_byte(start[4])?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = (mjd - MJD_UNIX_EPOCH) as i64;
    let unix = days * 86_400 + (hour * 3600 + minute * 60 + second) as i64;
    let seconds =
        bcd_byte(duration[0])? * 3600 + bcd_byte(duration[1])? * 60 + bcd_byte(duration[2])?;
    Some((unix, seconds))
}

pub fn build_section(
    table_id: u8,
    extension: u16,
    version: u8,
    section_number: u8,
    last_section_number: u8,
    payload: &[u8],
) -> Result<Vec<u8>> {
    let section_length = 5 + payload.len() + 4;
    if section_length > 0xFFF {
        return Err(Error::Protocol("Sektion zu lang".into()));
    }
    let mut out = Vec::with_capacity(3 + section_length);
    out.push(table_id);
    out.push(0xB0 | ((section_length >> 8) as u8 & 0x0F));
    out.push(section_length as u8);
    out.extend_from_slice(&extension.to_be_bytes());
    out.push(0xC0 | ((version & 0x1F) << 1) | 0x01);
    out.push(section_number);
    out.push(last_section_number);
    out.extend_from_slice(payload);
    let crc = crc32_mpeg(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatInfo<'a> {
    pub bouquet_descriptors: Vec<Descriptor<'a>>,
    pub transports: Vec<NitTransport<'a>>,
}

pub fn parse_bat(payload: &[u8]) -> Option<BatInfo<'_>> {
    if payload.len() < 2 {
        return None;
    }
    let bouquet_descriptors_length = (((payload[0] as usize) & 0x0F) << 8) | payload[1] as usize;
    let mut offset = 2;
    if payload.len() < offset + bouquet_descriptors_length + 2 {
        return None;
    }
    let bouquet_descriptors =
        parse_descriptors(&payload[offset..offset + bouquet_descriptors_length]);
    offset += bouquet_descriptors_length;
    let transport_stream_loop_length =
        (((payload[offset] as usize) & 0x0F) << 8) | payload[offset + 1] as usize;
    offset += 2;
    let loop_end = (offset + transport_stream_loop_length).min(payload.len());
    let mut transports = Vec::new();
    while loop_end >= offset + 6 {
        let transport_stream_id = u16::from_be_bytes([payload[offset], payload[offset + 1]]);
        let original_network_id = u16::from_be_bytes([payload[offset + 2], payload[offset + 3]]);
        let length = (((payload[offset + 4] as usize) & 0x0F) << 8) | payload[offset + 5] as usize;
        let desc_start = offset + 6;
        let desc_end = desc_start + length;
        if desc_end > loop_end {
            break;
        }
        transports.push(NitTransport {
            transport_stream_id,
            original_network_id,
            descriptors: parse_descriptors(&payload[desc_start..desc_end]),
        });
        offset = desc_end;
    }
    Some(BatInfo {
        bouquet_descriptors,
        transports,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_mpeg_known_vectors() {
        assert_eq!(crc32_mpeg(b"123456789"), 0x0376_E6E7);
        assert_eq!(crc32_mpeg(&[]), 0xFFFF_FFFF);
    }

    #[test]
    fn section_with_valid_crc_parses() {
        let payload = [0x00, 0x01, 0xE0, 0x64];
        let raw = build_section(TABLE_ID_PAT, 1, 0, 0, 0, &payload).unwrap();
        assert_eq!(crc32_mpeg(&raw), 0);
        let section = Section::parse(PID_PAT, &raw).unwrap();
        assert_eq!(section.table_id, TABLE_ID_PAT);
        assert_eq!(section.table_id_extension, 1);
        assert_eq!(section.payload, &payload[..]);
        assert!(section.current_next);
    }

    #[test]
    fn section_with_broken_crc_is_rejected() {
        let mut raw = build_section(TABLE_ID_PAT, 1, 0, 0, 0, &[0x00, 0x01, 0xE0, 0x64]).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xFF;
        assert!(Section::parse(PID_PAT, &raw).is_none());
    }

    #[test]
    fn parse_pat_skips_network_pid() {
        let payload = [
            0x00, 0x00, 0xE0, 0x10, 0x00, 0x01, 0xE0, 0x64, 0x00, 0x02, 0xE0, 0x6E,
        ];
        let entries = parse_pat(&payload);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].program_number, 1);
        assert_eq!(entries[0].pid, 0x64);
        assert_eq!(entries[1].pid, 0x6E);
    }

    #[test]
    fn parse_pmt_with_ca_descriptor() {
        let mut payload = Vec::new();
        payload.extend_from_slice(&[0xE1, 0x00]);
        payload.extend_from_slice(&[0xF0, 0x06]);
        payload.extend_from_slice(&[0x09, 0x04, 0x0D, 0x95, 0xE0, 0x64]);
        payload.extend_from_slice(&[0x1B, 0xE1, 0x01, 0xF0, 0x00]);
        payload.extend_from_slice(&[
            0x04, 0xE1, 0x02, 0xF0, 0x06, 0x0A, 0x04, 0x64, 0x65, 0x75, 0x00,
        ]);
        let pmt = parse_pmt(&payload).unwrap();
        assert_eq!(pmt.pcr_pid, 0x100);
        assert_eq!(pmt.streams.len(), 2);
        assert_eq!(pmt.streams[0].stream_type, 0x1B);
        assert_eq!(pmt.streams[0].pid, 0x101);
        assert_eq!(pmt.ca_system_ids(), vec![0x0D95]);
        assert_eq!(pmt.streams[1].descriptors[0].tag, 0x0A);
    }

    #[test]
    fn parse_service_descriptor_decodes_lengths() {
        let mut data = vec![0x19, 0x03];
        data.extend_from_slice(b"ORF");
        data.push(0x03);
        data.extend_from_slice(b"ORF");
        let parsed = parse_service_descriptor(&data).unwrap();
        assert_eq!(parsed.service_type, 0x19);
        assert_eq!(parsed.provider_name, b"ORF");
        assert_eq!(parsed.service_name, b"ORF");
    }

    #[test]
    fn parse_sdt_extracts_service_flags() {
        let mut payload = vec![0x00, 0x01, 0xFF];
        let mut desc = vec![0x48, 0x04, 0x01, 0x00, 0x01, b'A'];
        payload.extend_from_slice(&[0x13, 0x2F]);
        payload.push(0xFE);
        payload.push(0x10 | ((desc.len() >> 8) as u8 & 0x0F));
        payload.push(desc.len() as u8);
        payload.append(&mut desc);
        let entries = parse_sdt(&payload);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].service_id, 0x132F);
        assert!(entries[0].eit_schedule);
        assert!(!entries[0].eit_present_following);
        assert!(entries[0].free_ca_mode);
        let service = entries[0].service_descriptor().unwrap();
        assert_eq!(service.service_name, b"A");
    }

    #[test]
    fn satellite_delivery_system_uses_bcd() {
        let data = [
            0x01, 0x26, 0x92, 0x00, 0x01, 0x92, 0x0A, 0x02, 0x20, 0x00, 0x03,
        ];
        let parsed = parse_satellite_delivery_system(&data).unwrap();
        assert_eq!(parsed.frequency_hz, 12_692_000_000);
        assert_eq!(parsed.orbital_position_tenths, 192);
        assert_eq!(parsed.polarization, 0);
        assert_eq!(parsed.roll_off, 1);
        assert_eq!(parsed.modulation_system, 0);
        assert_eq!(parsed.modulation_type, 2);
        assert_eq!(parsed.symbol_rate, 22_000_000);
        assert_eq!(parsed.fec_inner, 3);
    }

    #[test]
    fn nit_yields_transport_entries() {
        let mut ds = vec![0x43, 0x0B];
        ds.extend_from_slice(&[
            0x01, 0x26, 0x92, 0x00, 0x01, 0x92, 0x0A, 0x02, 0x20, 0x00, 0x03,
        ]);
        let mut payload = vec![0xF0, 0x00];
        let ts_len = 6 + ds.len();
        payload.extend_from_slice(&[0xF0, ts_len as u8]);
        payload.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]);
        payload.extend_from_slice(&[0xF0, ds.len() as u8]);
        payload.extend_from_slice(&ds);
        let nit = parse_nit(&payload).unwrap();
        assert_eq!(nit.transports.len(), 1);
        let systems = nit.transports[0].satellite_delivery_systems();
        assert_eq!(systems.len(), 1);
        assert_eq!(systems[0].frequency_hz, 12_692_000_000);
    }

    #[test]
    fn logical_channel_descriptor_parses_lcn() {
        let data = [0x13, 0x2F, 0x80, 0x02, 0x13, 0x30, 0x80, 0x03];
        let entries = parse_logical_channel_descriptor(&data);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].service_id, 0x132F);
        assert_eq!(entries[0].logical_channel_number, 2);
        assert!(entries[0].visible);
    }

    #[test]
    fn eit_short_event_and_time_conversion() {
        let mut payload = vec![0x04, 0x4D, 0x00, 0x01, 0x00, 0x4E];
        let mut desc = vec![0x4D, 0x08, b'd', b'e', b'u', 0x03, b'Z', b'I', b'B', 0x00];
        desc.extend_from_slice(&[0x4E, 0x08, 0x00, b'd', b'e', b'u', 0x00, 0x02, b'O', b'K']);
        let desc_len = desc.len();
        payload.extend_from_slice(&[0x00, 0x2A]);
        payload.extend_from_slice(&[0xEB, 0x96, 0x12, 0x30, 0x00]);
        payload.extend_from_slice(&[0x01, 0x00, 0x00]);
        payload.push(0xF0 | ((desc_len >> 8) as u8 & 0x0F));
        payload.push(desc_len as u8);
        payload.append(&mut desc);
        let data = build_section(0x50, 0x132F, 0, 0, 0, &payload).unwrap();
        let eit = parse_eit(&Section::parse(PID_EIT, &data).unwrap()).unwrap();
        assert_eq!(eit.transport_stream_id, 0x044D);
        assert_eq!(eit.original_network_id, 1);
        assert_eq!(eit.events.len(), 1);
        let event = &eit.events[0];
        assert_eq!(event.extended_texts(), vec![b"OK"]);
        assert_eq!(event.service_id, 0x132F);
        assert_eq!(event.event_id, 0x2A);
        let short = event.short_event().unwrap();
        assert_eq!(short.event_name, b"ZIB");
        let (start, duration) = bcd_time_to_unix(event.start_time_bcd, event.duration_bcd).unwrap();
        assert_eq!(duration, 3600);
        assert_eq!(start, 1_704_112_200);
    }

    #[test]
    fn time_conversion_rejects_invalid_bcd() {
        assert!(bcd_time_to_unix([0xEB, 0xB6, 0x1A, 0x30, 0x00], [0, 0, 0]).is_none());
        assert!(bcd_time_to_unix([0x00, 0x01, 0x12, 0x30, 0x00], [0, 0, 0]).is_none());
    }
}
