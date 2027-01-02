use crate::psi::RawSection;
use std::collections::{HashMap, HashSet};

pub const TS_PACKET_SIZE: usize = 188;
pub const TS_SYNC_BYTE: u8 = 0x47;

#[derive(Debug)]
struct SectionBuffer {
    data: Vec<u8>,
}

impl SectionBuffer {
    fn new() -> Self {
        SectionBuffer {
            data: Vec::with_capacity(4096),
        }
    }

    fn push(&mut self, payload: &[u8]) {
        if payload.is_empty() {
            return;
        }
        if self.data.is_empty() && payload[0] == 0xFF {
            return;
        }
        self.data.extend_from_slice(payload);
    }

    fn take_complete(&mut self) -> Option<Vec<u8>> {
        if self.data.first() == Some(&0xFF) {
            self.data.clear();
            return None;
        }
        if self.data.len() < 3 {
            return None;
        }
        let section_length = ((self.data[1] as usize & 0x0F) << 8) | self.data[2] as usize;
        let total = 3 + section_length;
        if self.data.len() < total {
            return None;
        }
        Some(self.data.drain(..total).collect())
    }

    fn reset(&mut self) {
        self.data.clear();
    }
}

#[derive(Debug)]
pub struct TsSectionReader {
    pids: HashSet<u16>,
    buffers: HashMap<u16, SectionBuffer>,
    continuity: HashMap<u16, u8>,
    packets_seen: u64,
    packets_dropped: u64,
}

impl TsSectionReader {
    pub fn new(pids: impl IntoIterator<Item = u16>) -> Self {
        let pids: HashSet<u16> = pids.into_iter().collect();
        let buffers = pids
            .iter()
            .map(|pid| (*pid, SectionBuffer::new()))
            .collect();
        TsSectionReader {
            pids,
            buffers,
            continuity: HashMap::new(),
            packets_seen: 0,
            packets_dropped: 0,
        }
    }

    pub fn watch_pid(&mut self, pid: u16) {
        if self.pids.insert(pid) {
            self.buffers.insert(pid, SectionBuffer::new());
        }
    }

    pub fn forget_pid(&mut self, pid: u16) {
        self.pids.remove(&pid);
        self.buffers.remove(&pid);
        self.continuity.remove(&pid);
    }

    pub fn watched_pids(&self) -> Vec<u16> {
        let mut pids: Vec<u16> = self.pids.iter().copied().collect();
        pids.sort_unstable();
        pids
    }

    pub fn packets_seen(&self) -> u64 {
        self.packets_seen
    }

    pub fn packets_dropped(&self) -> u64 {
        self.packets_dropped
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<RawSection> {
        let mut out = Vec::new();
        for chunk in data.chunks_exact(TS_PACKET_SIZE) {
            self.feed_packet(chunk, &mut out);
        }
        out
    }

    fn feed_packet(&mut self, packet: &[u8], out: &mut Vec<RawSection>) {
        if packet[0] != TS_SYNC_BYTE {
            self.packets_dropped += 1;
            return;
        }
        self.packets_seen += 1;
        let transport_error = packet[1] & 0x80 != 0;
        let payload_unit_start = packet[1] & 0x40 != 0;
        let pid = (((packet[1] as u16) & 0x1F) << 8) | packet[2] as u16;
        if transport_error || !self.pids.contains(&pid) {
            return;
        }
        let adaptation_field_control = (packet[3] >> 4) & 0x03;
        let continuity_counter = packet[3] & 0x0F;
        if adaptation_field_control == 0 || adaptation_field_control == 2 {
            return;
        }
        let mut offset = 4;
        if adaptation_field_control == 3 {
            let adaptation_length = packet[4] as usize;
            offset = 5 + adaptation_length;
            if offset > TS_PACKET_SIZE {
                self.packets_dropped += 1;
                return;
            }
        }
        let payload = &packet[offset..];
        if payload.is_empty() {
            return;
        }
        if let Some(previous) = self.continuity.get(&pid).copied() {
            if previous == continuity_counter && !payload_unit_start {
                return;
            }
            let expected = (previous + 1) & 0x0F;
            if continuity_counter != expected && !payload_unit_start {
                if let Some(buffer) = self.buffers.get_mut(&pid) {
                    buffer.reset();
                }
            }
        }
        self.continuity.insert(pid, continuity_counter);
        let Some(buffer) = self.buffers.get_mut(&pid) else {
            return;
        };
        if payload_unit_start {
            let pointer = payload[0] as usize;
            if 1 + pointer > payload.len() {
                buffer.reset();
                return;
            }
            if pointer > 0 && !buffer.data.is_empty() {
                buffer.push(&payload[1..1 + pointer]);
                while let Some(section) = buffer.take_complete() {
                    out.push(RawSection::new(pid, section));
                }
            }
            buffer.reset();
            buffer.push(&payload[1 + pointer..]);
        } else {
            buffer.push(payload);
        }
        while let Some(section) = buffer.take_complete() {
            out.push(RawSection::new(pid, section));
        }
    }
}

/// Finds lost, damaged and encrypted packets in a received stream.
#[derive(Debug, Default)]
pub struct StreamCheck {
    counters: HashMap<u16, u8>,
    rest: Vec<u8>,
    /// Number of seconds with lost or damaged packets.
    pub disturbed_seconds: u64,
    pub scrambled_seconds: u64,
    last_disturbed: Option<u64>,
    last_scrambled: Option<u64>,
}

impl StreamCheck {
    /// `second` tells when the data arrived.
    pub fn feed(&mut self, data: &[u8], second: u64) {
        self.rest.extend_from_slice(data);
        let buffer = std::mem::take(&mut self.rest);
        let mut position = 0;
        while position + TS_PACKET_SIZE <= buffer.len() {
            if buffer[position] != TS_SYNC_BYTE {
                position += 1;
                continue;
            }
            self.packet(&buffer[position..position + TS_PACKET_SIZE], second);
            position += TS_PACKET_SIZE;
        }
        self.rest = buffer[position..].to_vec();
    }

    fn packet(&mut self, packet: &[u8], second: u64) {
        let pid = u16::from_be_bytes([packet[1] & 0x1f, packet[2]]);
        if pid == 0x1fff {
            return;
        }
        if packet[3] & 0xc0 != 0 && self.last_scrambled != Some(second) {
            self.last_scrambled = Some(second);
            self.scrambled_seconds += 1;
        }
        let (has_field, has_payload) = (packet[3] & 0x20 != 0, packet[3] & 0x10 != 0);
        let announced = has_field && packet[4] > 0 && packet[5] & 0x80 != 0;
        let mut damaged = packet[1] & 0x80 != 0;
        if has_payload {
            let counter = packet[3] & 0x0f;
            if let Some(last) = self.counters.insert(pid, counter) {
                // A packet may be sent twice.
                damaged |= !announced && counter != last && counter != (last + 1) & 0x0f;
            }
        }
        if damaged && self.last_disturbed != Some(second) {
            self.last_disturbed = Some(second);
            self.disturbed_seconds += 1;
        }
    }
}

pub fn sync_offset(data: &[u8]) -> Option<usize> {
    if data.len() < TS_PACKET_SIZE {
        return None;
    }
    (0..TS_PACKET_SIZE).find(|offset| {
        data[*offset] == TS_SYNC_BYTE
            && data
                .get(offset + TS_PACKET_SIZE)
                .map(|next| *next == TS_SYNC_BYTE)
                .unwrap_or(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(pid: u16, pusi: bool, cc: u8, payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![TS_SYNC_BYTE];
        packet.push(if pusi { 0x40 } else { 0x00 } | ((pid >> 8) as u8 & 0x1F));
        packet.push((pid & 0xFF) as u8);
        packet.push(0x10 | (cc & 0x0F));
        packet.extend_from_slice(payload);
        packet.resize(TS_PACKET_SIZE, 0xFF);
        packet
    }

    fn sample_section() -> Vec<u8> {
        let payload = [0x00, 0x01, 0xE0, 0x64];
        crate::psi::build_section(crate::psi::TABLE_ID_PAT, 1, 0, 0, 0, &payload).unwrap()
    }

    #[test]
    fn single_packet_section_is_reassembled() {
        let section = sample_section();
        let mut payload = vec![0x00];
        payload.extend_from_slice(&section);
        let mut reader = TsSectionReader::new([0u16]);
        let sections = reader.feed(&packet(0, true, 0, &payload));
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].data, section);
    }

    #[test]
    fn section_split_across_packets_is_reassembled() {
        let payload = vec![b'y'; 200];
        let section = crate::psi::build_section(0x42, 1, 0, 0, 0, &payload).unwrap();
        assert!(section.len() > TS_PACKET_SIZE - 5);

        let mut reader = TsSectionReader::new([0x11u16]);
        let mut stream = vec![TS_SYNC_BYTE, 0x40, 0x11, 0x10, 0x00];
        stream.extend_from_slice(&section[..TS_PACKET_SIZE - 5]);
        stream.extend_from_slice(&packet(0x11, false, 1, &section[TS_PACKET_SIZE - 5..]));
        let sections = reader.feed(&stream);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].data, section);
    }

    #[test]
    fn multiple_sections_in_one_packet_are_split() {
        let payload = [0x00, 0x01, 0xE0, 0x64];
        let first =
            crate::psi::build_section(crate::psi::TABLE_ID_PAT, 1, 0, 0, 1, &payload).unwrap();
        let second =
            crate::psi::build_section(crate::psi::TABLE_ID_PAT, 1, 0, 1, 1, &payload).unwrap();
        let mut combined = vec![0x00];
        combined.extend_from_slice(&first);
        combined.extend_from_slice(&second);
        let mut reader = TsSectionReader::new([0u16]);
        let sections = reader.feed(&packet(0, true, 0, &combined));
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].data, first);
        assert_eq!(sections[1].data, second);
    }

    #[test]
    fn unrelated_pid_is_ignored() {
        let section = sample_section();
        let mut payload = vec![0x00];
        payload.extend_from_slice(&section);
        let mut reader = TsSectionReader::new([0u16]);
        let sections = reader.feed(&packet(0x1234, true, 0, &payload));
        assert!(sections.is_empty());
        assert_eq!(reader.packets_seen(), 1);
    }

    #[test]
    fn duplicate_packet_is_skipped() {
        let mut payload = vec![0x00];
        let section = crate::psi::build_section(0x42, 1, 0, 0, 0, &[0xff; 220]).unwrap();
        payload.extend_from_slice(&section[..183]);
        let mut reader = TsSectionReader::new([0u16]);
        let first = packet(0, true, 5, &payload);
        let sections_first = reader.feed(&first);
        assert!(sections_first.is_empty());
        let sections_again = reader.feed(&first);
        assert!(sections_again.is_empty());
        let completed = reader.feed(&packet(0, false, 6, &section[183..]));
        assert_eq!(completed[0].data, section);
    }

    #[test]
    fn sync_offset_finds_start() {
        let mut data = vec![0xAA, 0xBB, 0xCC];
        data.extend_from_slice(&packet(0, true, 0, &[]));
        assert_eq!(sync_offset(&data), Some(3));
    }

    #[test]
    fn stream_check_counts_seconds_with_gaps() {
        let packet = |counter: u8, flags: u8| {
            let mut packet = vec![TS_SYNC_BYTE, 0x01, 0x00, 0x10 | flags | (counter & 0x0f)];
            packet.resize(TS_PACKET_SIZE, 0);
            packet
        };
        let mut check = StreamCheck::default();
        let good: Vec<u8> = (0..40).flat_map(|counter| packet(counter, 0)).collect();
        // Reads need not end at a packet.
        check.feed(&good[..1000], 0);
        check.feed(&good[1000..], 0);
        check.feed(&packet(39, 0), 1);
        assert_eq!((check.disturbed_seconds, check.scrambled_seconds), (0, 0));
        check.feed(&packet(45, 0), 2);
        check.feed(&packet(49, 0), 2);
        check.feed(&packet(50, 0xc0), 3);
        assert_eq!((check.disturbed_seconds, check.scrambled_seconds), (1, 1));
    }
}
