pub const MATRIX: [u8; 36] = [
    0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x40, 0x00, 0x00, 0x00,
];

pub fn push_box(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
}

pub fn push_full_box(out: &mut Vec<u8>, kind: &[u8; 4], version: u8, flags: u32, payload: &[u8]) {
    out.extend_from_slice(&((12 + payload.len()) as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.push(version);
    out.extend_from_slice(&flags.to_be_bytes()[1..]);
    out.extend_from_slice(payload);
}

pub fn make_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    push_box(&mut out, kind, payload);
    out
}

pub fn make_full_box(kind: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + payload.len());
    push_full_box(&mut out, kind, version, flags, payload);
    out
}

pub fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

pub fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

pub fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_be_bytes());
}

pub fn ftyp() -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"iso5");
    push_u32(&mut payload, 512);
    payload.extend_from_slice(b"iso5");
    payload.extend_from_slice(b"iso6");
    payload.extend_from_slice(b"mp41");
    make_box(b"ftyp", &payload)
}

#[cfg(test)]
mod boxes_tests {
    use super::*;

    #[test]
    fn box_sizes_are_consistent() {
        let box_ = make_box(b"free", &[1, 2, 3]);
        assert_eq!(box_.len(), 11);
        assert_eq!(u32::from_be_bytes([box_[0], box_[1], box_[2], box_[3]]), 11);
        assert_eq!(&box_[4..8], b"free");
    }

    #[test]
    fn full_box_has_version_and_flags() {
        let box_ = make_full_box(b"tfdt", 1, 0x000012, &[9, 9]);
        assert_eq!(box_[8], 1);
        assert_eq!(&box_[9..12], &[0x00, 0x00, 0x12]);
        assert_eq!(box_.len(), 14);
    }

    #[test]
    fn ftyp_lists_compatible_brands() {
        let ftyp = ftyp();
        assert_eq!(&ftyp[4..8], b"ftyp");
        assert_eq!(&ftyp[8..12], b"iso5");
        assert!(ftyp.windows(4).any(|window| window == b"mp41"));
    }
}
