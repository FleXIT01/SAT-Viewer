pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut nal_units = Vec::new();
    let mut index = 0;
    let mut start = None;
    while index + 3 <= data.len() {
        if data[index] == 0 && data[index + 1] == 0 && data[index + 2] == 1 {
            if let Some(begin) = start {
                let mut end = index;
                while end > begin && data[end - 1] == 0 {
                    end -= 1;
                }
                if end > begin {
                    nal_units.push(&data[begin..end]);
                }
            }
            start = Some(index + 3);
            index += 3;
        } else {
            index += 1;
        }
    }
    if let Some(begin) = start {
        let mut end = data.len();
        while end > begin && data[end - 1] == 0 {
            end -= 1;
        }
        if end > begin {
            nal_units.push(&data[begin..end]);
        }
    }
    nal_units
}

pub fn nal_unit_type(nal: &[u8]) -> u8 {
    nal.first().map(|byte| byte & 0x1F).unwrap_or(0)
}

pub fn is_keyframe(nal_units: &[&[u8]]) -> bool {
    if nal_units.iter().any(|nal| nal_unit_type(nal) == 5) {
        return true;
    }
    // Some DVB broadcasters send non-IDR intra pictures at the start of a GOP.
    let mut slices = nal_units.iter().filter(|nal| nal_unit_type(nal) == 1);
    let mut intra = false;
    for nal in &mut slices {
        let mut bits = BitReader::new(&nal[1..]);
        if bits.read_ue().is_none() || !matches!(bits.read_ue(), Some(2 | 7)) {
            return false;
        }
        intra = true;
    }
    intra
}

pub fn to_avcc_sample(nal_units: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal_units.iter().map(|nal| nal.len() + 4).sum::<usize>());
    for nal in nal_units {
        out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

#[derive(Debug)]
pub struct BitReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        BitReader { data, position: 0 }
    }

    pub fn read_bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.position / 8)?;
        let bit = 7 - (self.position % 8);
        self.position += 1;
        Some(((byte >> bit) & 1) as u32)
    }

    pub fn read_bits(&mut self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | self.read_bit()?;
        }
        Some(value)
    }

    pub fn read_ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.read_bit()? == 0 {
            zeros += 1;
            if zeros >= 32 {
                return None;
            }
        }
        if zeros == 0 {
            return Some(0);
        }
        let rest = self.read_bits(zeros)?;
        Some((1u32 << zeros) - 1 + rest)
    }

    pub fn read_se(&mut self) -> Option<i32> {
        let value = self.read_ue()? as i64;
        let signed = if value % 2 == 0 {
            -(value / 2)
        } else {
            (value + 1) / 2
        };
        Some(signed as i32)
    }

    fn skip_scaling_list(&mut self, size: usize) -> Option<()> {
        let mut last = 8i32;
        let mut next = 8i32;
        for _ in 0..size {
            if next != 0 {
                let delta = self.read_se()?;
                next = (last + delta + 256) % 256;
            }
            if next != 0 {
                last = next;
            }
        }
        Some(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsInfo {
    pub profile: u8,
    pub constraints: u8,
    pub level: u8,
    pub width: u32,
    pub height: u32,
    pub chroma_format_idc: u32,
    /// The pictures may consist of two fields taken at different times.
    pub interlaced: bool,
}

pub fn parse_sps(nal: &[u8]) -> Option<SpsInfo> {
    if nal.is_empty() || nal_unit_type(nal) != 7 || nal.len() < 4 {
        return None;
    }
    let profile = nal[1];
    let constraints = nal[2];
    let level = nal[3];
    let mut reader = BitReader::new(&nal[4..]);
    reader.read_ue()?;
    let mut chroma_format_idc = 1;
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = reader.read_ue()?;
        if chroma_format_idc == 3 {
            reader.read_bit()?;
        }
        reader.read_ue()?;
        reader.read_ue()?;
        reader.read_bit()?;
        if reader.read_bit()? == 1 {
            let count = if chroma_format_idc != 3 { 8 } else { 12 };
            for index in 0..count {
                if reader.read_bit()? == 1 {
                    let size = if index < 6 { 16 } else { 64 };
                    reader.skip_scaling_list(size)?;
                }
            }
        }
    }
    reader.read_ue()?;
    let pic_order_cnt_type = reader.read_ue()?;
    if pic_order_cnt_type == 0 {
        reader.read_ue()?;
    } else if pic_order_cnt_type == 1 {
        reader.read_bit()?;
        reader.read_se()?;
        reader.read_se()?;
        let cycle = reader.read_ue()?;
        for _ in 0..cycle {
            reader.read_se()?;
        }
    }
    reader.read_ue()?;
    reader.read_bit()?;
    let width_mbs = reader.read_ue()? + 1;
    let height_units = reader.read_ue()? + 1;
    let frame_mbs_only = reader.read_bit()?;
    if frame_mbs_only == 0 {
        reader.read_bit()?;
    }
    reader.read_bit()?;
    let mut crop_left = 0;
    let mut crop_right = 0;
    let mut crop_top = 0;
    let mut crop_bottom = 0;
    if reader.read_bit()? == 1 {
        crop_left = reader.read_ue()?;
        crop_right = reader.read_ue()?;
        crop_top = reader.read_ue()?;
        crop_bottom = reader.read_ue()?;
    }
    let sub_width = match chroma_format_idc {
        1 => 2,
        2 => 2,
        _ => 1,
    };
    let sub_height = match chroma_format_idc {
        1 => 2,
        2 => 1,
        _ => 1,
    };
    let (crop_unit_x, crop_unit_y) = if chroma_format_idc == 0 {
        (1, 2 - frame_mbs_only)
    } else {
        (sub_width, sub_height * (2 - frame_mbs_only))
    };
    let width = width_mbs * 16 - (crop_left + crop_right) * crop_unit_x;
    let height = (2 - frame_mbs_only) * height_units * 16 - (crop_top + crop_bottom) * crop_unit_y;
    Some(SpsInfo {
        profile,
        constraints,
        level,
        width,
        height,
        chroma_format_idc,
        interlaced: frame_mbs_only == 0,
    })
}

pub fn codec_string(sps: &SpsInfo) -> String {
    format!(
        "avc1.{:02x}{:02x}{:02x}",
        sps.profile, sps.constraints, sps.level
    )
}

pub fn build_avcc(sps: &[u8], pps: &[u8], sps_info: &SpsInfo) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + sps.len() + pps.len());
    out.push(1);
    out.push(sps_info.profile);
    out.push(sps_info.constraints);
    out.push(sps_info.level);
    out.push(0xFF);
    out.push(0xE1);
    out.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    out.extend_from_slice(pps);
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn nal(header: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![header];
        out.extend_from_slice(body);
        out
    }

    fn sample_sps() -> Vec<u8> {
        let mut bits = BitWriter::new();
        bits.write_ue(0);
        bits.write_ue(0);
        bits.write_ue(0);
        bits.write_ue(0);
        bits.write_ue(1);
        bits.write_bit(0);
        bits.write_ue(79);
        bits.write_ue(44);
        bits.write_bit(1);
        bits.write_bit(1);
        bits.write_bit(0);
        bits.write_bit(1);
        let mut data = vec![0x67, 0x4D, 0x40, 0x1F];
        data.extend_from_slice(&bits.finish());
        data
    }

    pub struct BitWriter {
        bytes: Vec<u8>,
        current: u8,
        count: u8,
    }

    impl Default for BitWriter {
        fn default() -> Self {
            BitWriter::new()
        }
    }

    impl BitWriter {
        pub fn new() -> Self {
            BitWriter {
                bytes: Vec::new(),
                current: 0,
                count: 0,
            }
        }

        pub fn write_bit(&mut self, bit: u32) {
            self.current = (self.current << 1) | (bit as u8 & 1);
            self.count += 1;
            if self.count == 8 {
                self.bytes.push(self.current);
                self.current = 0;
                self.count = 0;
            }
        }

        pub fn write_bits(&mut self, value: u32, count: u32) {
            for index in (0..count).rev() {
                self.write_bit((value >> index) & 1);
            }
        }

        pub fn write_ue(&mut self, value: u32) {
            let value = value + 1;
            let bits = 32 - value.leading_zeros();
            for _ in 0..(bits - 1) {
                self.write_bit(0);
            }
            self.write_bits(value, bits);
        }

        pub fn finish(mut self) -> Vec<u8> {
            if self.count > 0 {
                let padding = 8 - self.count;
                self.current <<= padding;
                self.bytes.push(self.current);
            }
            self.bytes
        }
    }

    #[test]
    fn annex_b_splits_nal_units() {
        let mut data = vec![0x00, 0x00, 0x00, 0x01];
        data.extend_from_slice(&nal(0x67, &[0x4D, 0x40, 0x1F]));
        data.extend_from_slice(&[0x00, 0x00, 0x01]);
        data.extend_from_slice(&nal(0x68, &[0xCE, 0x3C, 0x80]));
        data.extend_from_slice(&[0x00, 0x00, 0x01]);
        data.extend_from_slice(&nal(0x65, &[0x88, 0x84]));
        let units = split_annex_b(&data);
        assert_eq!(units.len(), 3);
        assert_eq!(nal_unit_type(units[0]), 7);
        assert_eq!(nal_unit_type(units[1]), 8);
        assert_eq!(nal_unit_type(units[2]), 5);
        assert!(is_keyframe(&units));
    }

    #[test]
    fn avcc_sample_prefixes_lengths() {
        let units: Vec<Vec<u8>> = vec![nal(0x65, &[1, 2, 3]), nal(0x41, &[4, 5])];
        let refs: Vec<&[u8]> = units.iter().map(|unit| unit.as_slice()).collect();
        let sample = to_avcc_sample(&refs);
        assert_eq!(&sample[0..4], &[0, 0, 0, 4]);
        assert_eq!(sample[4], 0x65);
        assert_eq!(&sample[8..12], &[0, 0, 0, 3]);
        assert_eq!(sample[12], 0x41);
    }

    #[test]
    fn non_idr_intra_picture_is_a_start_point() {
        assert!(is_keyframe(&[&[0x41, 0xb8]]));
        assert!(!is_keyframe(&[&[0x41, 0xb8], &[0x41, 0xc0]]));
        assert!(!is_keyframe(&[&[0x67, 0x64], &[0x68, 0x80]]));
    }

    #[test]
    fn avcc_preserves_large_hd_slices() {
        let unit = vec![0x65; 100_000];
        let sample = to_avcc_sample(&[&unit]);
        assert_eq!(&sample[..4], &100_000u32.to_be_bytes());
        assert_eq!(&sample[4..], unit);
    }

    #[test]
    fn sps_parses_profile_and_resolution() {
        let sps = sample_sps();
        let info = parse_sps(&sps).expect("SPS muss lesbar sein");
        assert_eq!(info.profile, 0x4D);
        assert_eq!(info.constraints, 0x40);
        assert_eq!(info.level, 0x1F);
        assert_eq!(info.chroma_format_idc, 1);
        assert_eq!(info.width, 1280);
        assert_eq!(info.height, 720);
    }

    #[test]
    fn codec_string_has_three_bytes() {
        let info = parse_sps(&sample_sps()).unwrap();
        assert_eq!(codec_string(&info), "avc1.4d401f");
    }

    #[test]
    fn avcc_configuration_record_is_built() {
        let sps = sample_sps();
        let pps = nal(0x68, &[0xCE, 0x3C, 0x80]);
        let info = parse_sps(&sps).unwrap();
        let avcc = build_avcc(&sps, &pps, &info);
        assert_eq!(avcc[0], 1);
        assert_eq!(avcc[1], 0x4D);
        assert_eq!(avcc[4], 0xFF);
        assert_eq!(avcc[5], 0xE1);
        assert_eq!(u16::from_be_bytes([avcc[6], avcc[7]]) as usize, sps.len());
    }

    #[test]
    fn non_sps_nal_is_rejected() {
        assert!(parse_sps(&nal(0x65, &[0, 0, 0])).is_none());
    }
}
