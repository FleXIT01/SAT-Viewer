use std::collections::HashMap;

pub const TS_PACKET_SIZE: usize = 188;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PesPacket {
    pub pid: u16,
    pub stream_id: u8,
    pub pts: Option<u64>,
    pub dts: Option<u64>,
    pub payload: Vec<u8>,
    /// Transport packets were lost within or next to this packet.
    pub damaged: bool,
}

fn read_timestamp(data: &[u8]) -> Option<u64> {
    if data.len() < 5 {
        return None;
    }
    let bytes = [data[0], data[1], data[2], data[3], data[4]];
    let value = ((bytes[0] as u64 >> 1) & 0x07) << 30
        | (bytes[1] as u64) << 22
        | ((bytes[2] as u64) >> 1) << 15
        | (bytes[3] as u64) << 7
        | (bytes[4] as u64) >> 1;
    Some(value)
}

pub fn parse_pes(pid: u16, data: &[u8]) -> Option<PesPacket> {
    if data.len() < 9 || data[0] != 0x00 || data[1] != 0x00 || data[2] != 0x01 {
        return None;
    }
    let stream_id = data[3];
    let header_length = 9 + data[8] as usize;
    if data.len() < header_length {
        return None;
    }
    let packet_length = u16::from_be_bytes([data[4], data[5]]) as usize;
    let pts_dts_flags = (data[7] >> 6) & 0x03;
    let pts = match pts_dts_flags {
        0x02 | 0x03 => read_timestamp(&data[9..]),
        _ => None,
    };
    let dts = match pts_dts_flags {
        0x03 => read_timestamp(&data[14..]),
        _ => pts,
    };
    let end = if packet_length > 0 {
        (6 + packet_length).min(data.len())
    } else {
        data.len()
    };
    if end < header_length {
        return None;
    }
    Some(PesPacket {
        pid,
        stream_id,
        pts,
        dts,
        payload: data[header_length..end].to_vec(),
        damaged: false,
    })
}

#[derive(Debug)]
pub struct PesAssembler {
    pid: u16,
    buffer: Vec<u8>,
    continuity: Option<u8>,
    damaged: bool,
}

impl PesAssembler {
    pub fn new(pid: u16) -> Self {
        PesAssembler {
            pid,
            buffer: Vec::with_capacity(64 * 1024),
            continuity: None,
            damaged: false,
        }
    }

    pub fn pid(&self) -> u16 {
        self.pid
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
        self.continuity = None;
        self.damaged = false;
    }

    pub fn push_packet(&mut self, packet: &[u8]) -> Option<PesPacket> {
        if packet.len() < TS_PACKET_SIZE || packet[0] != 0x47 {
            return None;
        }
        let pid = (((packet[1] as u16) & 0x1F) << 8) | packet[2] as u16;
        if pid != self.pid {
            return None;
        }
        if packet[1] & 0x80 != 0 {
            return None;
        }
        let pusi = packet[1] & 0x40 != 0;
        let adaptation = (packet[3] >> 4) & 0x03;
        let continuity = packet[3] & 0x0F;
        if adaptation == 0 || adaptation == 2 {
            return None;
        }
        let mut offset = 4;
        let mut announced = false;
        if adaptation == 3 {
            offset = 5 + packet[4] as usize;
            announced = packet[4] > 0 && packet[5] & 0x80 != 0;
            if offset > TS_PACKET_SIZE {
                return None;
            }
        }
        let payload = &packet[offset..];
        if payload.is_empty() {
            return None;
        }
        if self.continuity == Some(continuity) {
            return None;
        }
        if let Some(previous) = self.continuity {
            self.damaged |= !announced && continuity != (previous + 1) & 0x0F;
        }
        let mut completed = None;
        if pusi {
            if !self.buffer.is_empty() {
                completed = self.finish();
            }
            self.buffer.clear();
            self.buffer.extend_from_slice(payload);
        } else {
            self.buffer.extend_from_slice(payload);
        }
        self.continuity = Some(continuity);
        if self.buffer.len() > 2 * 1024 * 1024 {
            self.buffer.clear();
        }
        completed
    }

    pub fn flush(&mut self) -> Option<PesPacket> {
        if self.buffer.is_empty() {
            return None;
        }
        let packet = self.finish();
        self.buffer.clear();
        packet
    }

    fn finish(&mut self) -> Option<PesPacket> {
        let damaged = std::mem::take(&mut self.damaged);
        parse_pes(self.pid, &self.buffer).map(|packet| PesPacket { damaged, ..packet })
    }
}

#[derive(Debug)]
pub struct PidDemuxer {
    assemblers: HashMap<u16, PesAssembler>,
}

impl PidDemuxer {
    pub fn new(pids: impl IntoIterator<Item = u16>) -> Self {
        PidDemuxer {
            assemblers: pids
                .into_iter()
                .map(|pid| (pid, PesAssembler::new(pid)))
                .collect(),
        }
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<PesPacket> {
        let mut out = Vec::new();
        for packet in data.chunks_exact(TS_PACKET_SIZE) {
            if packet.len() < TS_PACKET_SIZE || packet[0] != 0x47 {
                continue;
            }
            let pid = (((packet[1] as u16) & 0x1F) << 8) | packet[2] as u16;
            let Some(assembler) = self.assemblers.get_mut(&pid) else {
                continue;
            };
            if let Some(pes) = assembler.push_packet(packet) {
                out.push(pes);
            }
        }
        out
    }

    pub fn flush(&mut self) -> Vec<PesPacket> {
        let mut out = Vec::new();
        for assembler in self.assemblers.values_mut() {
            if let Some(pes) = assembler.flush() {
                out.push(pes);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn ts_chunks(pid: u16, payload: &[u8], cc: &mut u8) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, chunk) in payload.chunks(184).enumerate() {
            out.extend_from_slice(&ts_packet(pid, index == 0, *cc, chunk));
            *cc = (*cc + 1) & 0x0F;
        }
        out
    }

    pub fn ts_packet(pid: u16, pusi: bool, cc: u8, payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![0x47];
        packet.push(if pusi { 0x40 } else { 0x00 } | ((pid >> 8) as u8 & 0x1F));
        packet.push((pid & 0xFF) as u8);
        packet.push(0x10 | (cc & 0x0F));
        packet.extend_from_slice(payload);
        packet.resize(TS_PACKET_SIZE, 0xFF);
        packet
    }

    pub fn pes_packet(stream_id: u8, pts: u64, dts: Option<u64>, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x00, 0x00, 0x01, stream_id];
        let header_len = if dts.is_some() { 10 } else { 5 };
        let packet_length = 3 + header_len + payload.len();
        out.extend_from_slice(&(packet_length as u16).to_be_bytes());
        if dts.is_some() {
            out.push(0x80);
            out.push(0xC0);
            out.push(10);
        } else {
            out.push(0x80);
            out.push(0x80);
            out.push(5);
        }
        let flags = if dts.is_some() { 0x30 } else { 0x20 };
        let stamp = |value: u64, prefix: u8| -> [u8; 5] {
            [
                prefix | (((value >> 30) as u8) & 0x07) << 1 | 0x01,
                (value >> 22) as u8,
                (((value >> 15) as u8) & 0x7F) << 1 | 0x01,
                (value >> 7) as u8,
                (((value as u8) & 0x7F) << 1) | 0x01,
            ]
        };
        let pts_bytes = stamp(pts, flags);
        out.extend_from_slice(&pts_bytes);
        if let Some(dts) = dts {
            let dts_bytes = stamp(dts, 0x10);
            out.extend_from_slice(&dts_bytes);
        }
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn pes_header_timestamps_roundtrip() {
        let payload = vec![0xAA; 16];
        let raw = pes_packet(0xE0, 900_000, Some(810_000), &payload);
        let parsed = parse_pes(0x100, &raw).unwrap();
        assert_eq!(parsed.stream_id, 0xE0);
        assert_eq!(parsed.pts, Some(900_000));
        assert_eq!(parsed.dts, Some(810_000));
        assert_eq!(parsed.payload, payload);
    }

    #[test]
    fn pes_without_dts_uses_pts() {
        let raw = pes_packet(0xC0, 45_000, None, &[1, 2, 3]);
        let parsed = parse_pes(0x101, &raw).unwrap();
        assert_eq!(parsed.pts, Some(45_000));
        assert_eq!(parsed.dts, Some(45_000));
        assert_eq!(parsed.payload, vec![1, 2, 3]);
    }

    #[test]
    fn assembler_emits_previous_pes_on_new_start() {
        let first = pes_packet(0xE0, 90_000, None, &[0x11; 8]);
        let second = pes_packet(0xE0, 93_600, None, &[0x22; 8]);
        let mut assembler = PesAssembler::new(0x100);
        let mut cc = 0u8;
        let mut packets = ts_chunks(0x100, &first, &mut cc);
        packets.extend_from_slice(&ts_chunks(0x100, &second, &mut cc));
        let mut completed = Vec::new();
        for chunk in packets.chunks_exact(TS_PACKET_SIZE) {
            if let Some(pes) = assembler.push_packet(chunk) {
                completed.push(pes);
            }
        }
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].pts, Some(90_000));
        assert_eq!(completed[0].payload, vec![0x11; 8]);
        assert_eq!(assembler.flush().unwrap().pts, Some(93_600));
    }

    #[test]
    fn assembler_ignores_other_pids_and_duplicates() {
        let pes = pes_packet(0xE0, 90_000, None, &[0x11; 8]);
        let mut assembler = PesAssembler::new(0x100);
        assert!(assembler
            .push_packet(&ts_packet(0x200, true, 0, &pes))
            .is_none());
        let mut cc = 3u8;
        let stream = ts_chunks(0x100, &pes, &mut cc);
        let packet = stream[..TS_PACKET_SIZE].to_vec();
        assert!(assembler.push_packet(&packet).is_none());
        assert!(assembler.push_packet(&packet).is_none());
    }

    #[test]
    fn demuxer_splits_by_pid() {
        let video = pes_packet(0xE0, 90_000, None, &[0x01; 4]);
        let audio = pes_packet(0xC0, 90_000, None, &[0x02; 4]);
        let next_video = pes_packet(0xE0, 93_600, None, &[0x03; 4]);
        let mut video_cc = 0u8;
        let mut audio_cc = 0u8;
        let mut data = ts_chunks(0x100, &video, &mut video_cc);
        data.extend_from_slice(&ts_chunks(0x101, &audio, &mut audio_cc));
        data.extend_from_slice(&ts_chunks(0x100, &next_video, &mut video_cc));
        let mut demuxer = PidDemuxer::new([0x100u16, 0x101u16]);
        let packets = demuxer.feed(&data);
        assert!(packets.iter().any(|packet| packet.pid == 0x100));
        let flushed = demuxer.flush();
        assert_eq!(flushed.len(), 2);
        assert!(flushed.iter().any(|packet| packet.pid == 0x101));
    }
}
