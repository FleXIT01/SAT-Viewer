//! Parameter sets of H.265 pictures.

use super::avc::BitReader;

pub const VPS: u8 = 32;
pub const SPS: u8 = 33;
pub const PPS: u8 = 34;

pub fn nal_unit_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |byte| byte >> 1 & 0x3f)
}

/// Whether decoding can start with this picture.
pub fn is_keyframe(nal_units: &[&[u8]]) -> bool {
    nal_units
        .iter()
        .any(|nal| (16..=21).contains(&nal_unit_type(nal)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpsInfo {
    /// Profile, compatibility, constraints and level as they are transmitted.
    general: [u8; 12],
    sub_layers: u8,
    nested: bool,
    chroma: u32,
    luma_depth: u32,
    chroma_depth: u32,
    pub width: u32,
    pub height: u32,
}

/// Removes the bytes that keep start codes out of the data.
fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &byte in data {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

pub fn parse_sps(nal: &[u8]) -> Option<SpsInfo> {
    if nal_unit_type(nal) != SPS {
        return None;
    }
    let data = unescape(nal.get(2..)?);
    let general: [u8; 12] = data.get(1..13)?.try_into().ok()?;
    let sub_layers = data[0] >> 1 & 7;
    let nested = data[0] & 1 == 1;
    let mut bits = BitReader::new(&data[13..]);
    let mut skip = 0;
    if sub_layers > 0 {
        for index in 0..8 {
            let (profile, level) = (bits.read_bit()?, bits.read_bit()?);
            if index < sub_layers {
                skip += 88 * profile + 8 * level;
            }
        }
    }
    bits.read_bits(skip)?;
    bits.read_ue()?;
    let chroma = bits.read_ue()?;
    if chroma == 3 {
        bits.read_bit()?;
    }
    let (mut width, mut height) = (bits.read_ue()?, bits.read_ue()?);
    if bits.read_bit()? == 1 {
        let (across, down) = match chroma {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let mut next = || bits.read_ue();
        width = width.checked_sub(across * next()?.checked_add(next()?)?)?;
        height = height.checked_sub(down * next()?.checked_add(next()?)?)?;
    }
    Some(SpsInfo {
        general,
        sub_layers,
        nested,
        chroma,
        luma_depth: bits.read_ue()?,
        chroma_depth: bits.read_ue()?,
        width,
        height,
    })
}

pub fn codec_string(info: &SpsInfo) -> String {
    let general = &info.general;
    let space = ["", "A", "B", "C"][usize::from(general[0] >> 6)];
    let compatible = u32::from_be_bytes([general[1], general[2], general[3], general[4]]);
    let tier = if general[0] & 0x20 == 0 { 'L' } else { 'H' };
    let mut codec = format!(
        "hvc1.{space}{}.{:X}.{tier}{}",
        general[0] & 0x1f,
        compatible.reverse_bits(),
        general[11]
    );
    let constraints = &general[5..11];
    let used = constraints.iter().rposition(|byte| *byte != 0);
    for byte in &constraints[..used.map_or(0, |last| last + 1)] {
        codec += &format!(".{byte:X}");
    }
    codec
}

pub fn build_hvcc(vps: &[u8], sps: &[u8], pps: &[u8], info: &SpsInfo) -> Vec<u8> {
    let mut out = vec![1];
    out.extend_from_slice(&info.general);
    out.extend_from_slice(&[0xf0, 0, 0xfc]);
    out.push(0xfc | info.chroma as u8);
    out.push(0xf8 | info.luma_depth as u8);
    out.push(0xf8 | info.chroma_depth as u8);
    out.extend_from_slice(&[0, 0]);
    out.push((info.sub_layers + 1) << 3 | u8::from(info.nested) << 2 | 3);
    out.push(3);
    for (kind, nal) in [(VPS, vps), (SPS, sps), (PPS, pps)] {
        out.extend_from_slice(&[0x80 | kind, 0, 1]);
        out.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::avc::tests::BitWriter;
    use super::*;

    #[test]
    fn parameter_sets_describe_the_picture() {
        let mut bits = BitWriter::new();
        bits.write_ue(0);
        bits.write_ue(1);
        bits.write_ue(3840);
        bits.write_ue(2176);
        bits.write_bit(1);
        for crop in [0, 0, 0, 8] {
            bits.write_ue(crop);
        }
        bits.write_ue(2);
        bits.write_ue(2);
        let mut sps = vec![SPS << 1, 1, 0x01];
        // Main 10, level 5.1, with a byte against a start code
        sps.extend_from_slice(&[0x02, 0x20, 0, 0, 3, 0, 0x90, 0, 0, 3, 0, 0, 3, 0, 153]);
        sps.extend(bits.finish());
        let info = parse_sps(&sps).unwrap();
        assert_eq!((info.width, info.height), (3840, 2160));
        assert_eq!(codec_string(&info), "hvc1.2.4.L153.90");
        let record = build_hvcc(&[64, 1], &sps, &[68, 1], &info);
        assert_eq!(record[16..23], [0xfd, 0xfa, 0xfa, 0, 0, 0x0f, 3]);
        assert!(record.ends_with(&[0x80 | PPS, 0, 1, 0, 2, 68, 1]));
        assert!(parse_sps(&sps[..12]).is_none() && parse_sps(&[0x67, 1, 2]).is_none());
        assert!(is_keyframe(&[&[21 << 1, 1]]) && !is_keyframe(&[&[1 << 1, 1]]));
    }
}
