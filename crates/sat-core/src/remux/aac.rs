pub const SAMPLE_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

pub fn frequency_index(sample_rate: u32) -> Option<u8> {
    SAMPLE_RATES
        .iter()
        .position(|rate| *rate == sample_rate)
        .map(|index| index as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdtsFrame<'a> {
    pub object_type: u8,
    pub frequency_index: u8,
    pub sample_rate: u32,
    pub channel_configuration: u8,
    pub samples: u32,
    pub raw: &'a [u8],
}

impl AdtsFrame<'_> {
    pub fn audio_specific_config(&self) -> [u8; 2] {
        let object_type = self.object_type as u16;
        let value = (object_type << 11)
            | ((self.frequency_index as u16) << 7)
            | ((self.channel_configuration as u16) << 3);
        value.to_be_bytes()
    }

    pub fn codec_string(&self) -> String {
        format!("mp4a.40.{}", self.object_type)
    }
}

pub fn parse_adts(data: &[u8]) -> Vec<AdtsFrame<'_>> {
    let mut frames = Vec::new();
    let mut offset = 0;
    while data.len() >= offset + 7 {
        let frame = &data[offset..];
        if frame[0] != 0xFF || (frame[1] & 0xF6) != 0xF0 {
            break;
        }
        let protection_absent = frame[1] & 0x01 != 0;
        let header_length = if protection_absent { 7 } else { 9 };
        let object_type = ((frame[2] >> 6) & 0x03) + 1;
        let frequency_index = (frame[2] >> 2) & 0x0F;
        let channel_configuration = ((frame[2] & 0x01) << 2) | ((frame[3] >> 6) & 0x03);
        let frame_length = (((frame[3] as usize) & 0x03) << 11)
            | ((frame[4] as usize) << 3)
            | ((frame[5] as usize) >> 5);
        if frame_length < header_length || data.len() < offset + frame_length {
            break;
        }
        let raw_blocks = (frame[6] & 0x03) as u32;
        let sample_rate = SAMPLE_RATES
            .get(frequency_index as usize)
            .copied()
            .unwrap_or(48000);
        frames.push(AdtsFrame {
            object_type,
            frequency_index,
            sample_rate,
            channel_configuration,
            samples: 1024 * (raw_blocks + 1),
            raw: &frame[header_length..frame_length],
        });
        offset += frame_length;
    }
    frames
}

pub fn build_adts(
    object_type: u8,
    frequency_index: u8,
    channel_configuration: u8,
    raw: &[u8],
) -> Vec<u8> {
    let frame_length = 7 + raw.len();
    let mut out = Vec::with_capacity(frame_length);
    out.push(0xFF);
    out.push(0xF1);
    out.push(
        ((object_type - 1) << 6) | (frequency_index << 2) | ((channel_configuration >> 2) & 0x01),
    );
    out.push(((channel_configuration & 0x03) << 6) | ((frame_length >> 11) as u8 & 0x03));
    out.push(((frame_length >> 3) & 0xFF) as u8);
    out.push((((frame_length & 0x07) as u8) << 5) | 0x1F);
    out.push(0xFC);
    out.extend_from_slice(raw);
    out
}

pub fn esds_payload(track_id: u16, asc: [u8; 2], bitrate: u32) -> Vec<u8> {
    let mut decoder_specific = vec![0x05, 0x02, asc[0], asc[1]];
    let mut decoder_config = vec![0x04, 13 + decoder_specific.len() as u8];
    decoder_config.push(0x40);
    decoder_config.push(0x15);
    decoder_config.extend_from_slice(&[0x00, 0x00, 0x00]);
    decoder_config.extend_from_slice(&bitrate.to_be_bytes());
    decoder_config.extend_from_slice(&bitrate.to_be_bytes());
    decoder_config.append(&mut decoder_specific);
    let mut es = vec![0x03, 0x00];
    es.extend_from_slice(&track_id.to_be_bytes());
    es.push(0x00);
    es.append(&mut decoder_config);
    es.extend_from_slice(&[0x06, 0x01, 0x02]);
    es[1] = (es.len() - 2) as u8;
    es
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adts_frame_is_parsed() {
        let raw = [0x11u8; 20];
        let frame = build_adts(2, 3, 2, &raw);
        let parsed = parse_adts(&frame);
        assert_eq!(parsed.len(), 1);
        let adts = parsed[0];
        assert_eq!(adts.object_type, 2);
        assert_eq!(adts.frequency_index, 3);
        assert_eq!(adts.sample_rate, 48000);
        assert_eq!(adts.channel_configuration, 2);
        assert_eq!(adts.samples, 1024);
        assert_eq!(adts.raw, &raw[..]);
    }

    #[test]
    fn multiple_frames_are_split() {
        let mut data = build_adts(2, 3, 2, &[0x11; 10]);
        data.extend_from_slice(&build_adts(2, 3, 2, &[0x22; 30]));
        let parsed = parse_adts(&data);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].raw.len(), 30);
    }

    #[test]
    fn truncated_frame_is_ignored() {
        let frame = build_adts(2, 3, 2, &[0x11; 10]);
        assert!(parse_adts(&frame[..12]).is_empty());
        assert!(parse_adts(&[0x00, 0x01, 0x02]).is_empty());
    }

    #[test]
    fn audio_specific_config_matches_spec() {
        let bytes = build_adts(2, 3, 2, &[0x11; 8]);
        let parsed = parse_adts(&bytes);
        let frame = parsed[0];
        assert_eq!(frame.audio_specific_config(), [0x11, 0x90]);
        assert_eq!(frame.codec_string(), "mp4a.40.2");
    }

    #[test]
    fn frequency_index_lookup() {
        assert_eq!(frequency_index(48000), Some(3));
        assert_eq!(frequency_index(44100), Some(4));
        assert_eq!(frequency_index(12345), None);
    }

    #[test]
    fn esds_nests_descriptors() {
        let payload = esds_payload(1, [0x11, 0x90], 128_000);
        assert_eq!(payload[0], 0x03);
        assert_eq!(payload[6] as usize, payload.len() - 7 - 3);
        assert_eq!(payload[1] as usize, payload.len() - 2);
        assert!(payload
            .windows(4)
            .any(|window| window == [0x05, 0x02, 0x11, 0x90]));
    }
}
