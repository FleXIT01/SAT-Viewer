use crate::error::{Error, Result};

pub const T_CIM: u8 = 0x00;
pub const T_SB: u8 = 0x01;
pub const T_RCV: u8 = 0x02;
pub const T_CREATE_TC: u8 = 0x03;
pub const T_CTC_REPLY: u8 = 0x04;
pub const T_DELETE_TC: u8 = 0x05;
pub const T_DTC_REPLY: u8 = 0x06;
pub const T_REQUEST_TC: u8 = 0x07;
pub const T_NEW_TC: u8 = 0x08;
pub const T_TC_ERROR: u8 = 0x09;
pub const T_DATA_LAST: u8 = 0xA0;
pub const T_DATA_MORE: u8 = 0xA1;

pub const SESSION_RESOURCE_MANAGER: u8 = 0x00;

pub type ApduTag = [u8; 3];

pub const APDU_CA_INFO_ENQ: ApduTag = [0x9F, 0x80, 0x30];
pub const APDU_CA_INFO: ApduTag = [0x9F, 0x80, 0x31];
pub const APDU_CA_APP_INFO_ENQ: ApduTag = [0x9F, 0x80, 0x20];
pub const APDU_CA_APP_INFO: ApduTag = [0x9F, 0x80, 0x21];
pub const APDU_CA_PMT: ApduTag = [0x9F, 0x80, 0x32];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tpdu {
    pub tag: u8,
    pub value: Vec<u8>,
}

impl Tpdu {
    pub fn new(tag: u8, value: Vec<u8>) -> Self {
        Tpdu { tag, value }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + self.value.len());
        out.push(self.tag);
        out.push(self.value.len() as u8);
        out.extend_from_slice(&self.value);
        out
    }

    pub fn encode_into(&self, out: &mut Vec<u8>) {
        out.push(self.tag);
        out.push(self.value.len() as u8);
        out.extend_from_slice(&self.value);
    }

    pub fn decode(data: &[u8]) -> Result<(Tpdu, usize)> {
        if data.len() < 2 {
            return Err(Error::Protocol("TPDU zu kurz".into()));
        }
        let tag = data[0];
        let length = data[1] as usize;
        if data.len() < 2 + length {
            return Err(Error::Protocol("TPDU-Länge überschreitet Puffer".into()));
        }
        Ok((
            Tpdu {
                tag,
                value: data[2..2 + length].to_vec(),
            },
            2 + length,
        ))
    }

    pub fn decode_all(data: &[u8]) -> Result<Vec<Tpdu>> {
        let mut out = Vec::new();
        let mut offset = 0;
        while offset < data.len() {
            if data[offset] == 0xFF {
                break;
            }
            let (tpdu, consumed) = Tpdu::decode(&data[offset..])?;
            out.push(tpdu);
            offset += consumed;
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceStatus {
    None,
    LowerLayer,
    Application,
    ApplicationPlus,
    ApplicationPlusUserData,
}

impl ResourceStatus {
    pub fn from_bits(bits: u8) -> Self {
        match bits & 0x07 {
            0 => ResourceStatus::None,
            1 => ResourceStatus::LowerLayer,
            2 => ResourceStatus::Application,
            3 => ResourceStatus::ApplicationPlus,
            4 => ResourceStatus::ApplicationPlusUserData,
            _ => ResourceStatus::None,
        }
    }

    pub fn bits(self) -> u8 {
        match self {
            ResourceStatus::None => 0,
            ResourceStatus::LowerLayer => 1,
            ResourceStatus::Application => 2,
            ResourceStatus::ApplicationPlus => 3,
            ResourceStatus::ApplicationPlusUserData => 4,
        }
    }
}

pub fn encode_sessions(entries: &[(u8, &Tpdu)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (session_id, tpdu) in entries {
        out.push(*session_id);
        tpdu.encode_into(&mut out);
    }
    out
}

pub fn decode_sessions(data: &[u8]) -> Result<Vec<(u8, Tpdu)>> {
    let mut out = Vec::new();
    let mut offset = 0;
    while offset < data.len() {
        let session_id = data[offset];
        let (tpdu, consumed) = Tpdu::decode(&data[offset + 1..])?;
        out.push((session_id, tpdu));
        offset += 1 + consumed;
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Apdu {
    pub tag: ApduTag,
    pub body: Vec<u8>,
}

impl Apdu {
    pub fn new(tag: ApduTag, body: Vec<u8>) -> Self {
        Apdu { tag, body }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(3 + 2 + self.body.len());
        out.extend_from_slice(&self.tag);
        if self.body.len() < 0x80 {
            out.push(self.body.len() as u8);
        } else if self.body.len() <= 0xFF {
            out.push(0x81);
            out.push(self.body.len() as u8);
        } else {
            out.push(0x82);
            out.push((self.body.len() >> 8) as u8);
            out.push((self.body.len() & 0xFF) as u8);
        }
        out.extend_from_slice(&self.body);
        out
    }

    pub fn decode(data: &[u8]) -> Result<Apdu> {
        if data.len() < 4 {
            return Err(Error::Protocol("APDU zu kurz".into()));
        }
        let tag = [data[0], data[1], data[2]];
        let mut offset = 3;
        let mut length = data[offset] as usize;
        offset += 1;
        if length == 0x81 {
            if data.len() < offset + 1 {
                return Err(Error::Protocol("APDU-Länge unvollständig".into()));
            }
            length = data[offset] as usize;
            offset += 1;
        } else if length == 0x82 {
            if data.len() < offset + 2 {
                return Err(Error::Protocol("APDU-Länge unvollständig".into()));
            }
            length = ((data[offset] as usize) << 8) | data[offset + 1] as usize;
            offset += 2;
        }
        if data.len() < offset + length {
            return Err(Error::Protocol("APDU kürzer als angekündigt".into()));
        }
        Ok(Apdu {
            tag,
            body: data[offset..offset + length].to_vec(),
        })
    }

    pub fn ca_info_enq() -> Self {
        Apdu::new(APDU_CA_INFO_ENQ, Vec::new())
    }

    pub fn ca_app_info_enq() -> Self {
        Apdu::new(APDU_CA_APP_INFO_ENQ, Vec::new())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaPmtCommand {
    More,
    First,
    Last,
    Only,
    Update,
    Add,
}

impl CaPmtCommand {
    pub fn as_byte(self) -> u8 {
        match self {
            CaPmtCommand::More => 0x01,
            CaPmtCommand::First => 0x02,
            CaPmtCommand::Last => 0x03,
            CaPmtCommand::Only => 0x04,
            CaPmtCommand::Update => 0x05,
            CaPmtCommand::Add => 0x06,
        }
    }

    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0x01 => Some(CaPmtCommand::More),
            0x02 => Some(CaPmtCommand::First),
            0x03 => Some(CaPmtCommand::Last),
            0x04 => Some(CaPmtCommand::Only),
            0x05 => Some(CaPmtCommand::Update),
            0x06 => Some(CaPmtCommand::Add),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaPmtStream {
    pub stream_type: u8,
    pub pid: u16,
    pub descriptors: Vec<(u8, Vec<u8>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaPmt {
    pub command: CaPmtCommand,
    pub program_number: u16,
    pub version: u8,
    pub program_descriptors: Vec<(u8, Vec<u8>)>,
    pub streams: Vec<CaPmtStream>,
}

impl CaPmt {
    pub fn encode(&self) -> Apdu {
        Apdu::new(APDU_CA_PMT, self.encode_body())
    }

    pub fn encode_body(&self) -> Vec<u8> {
        let mut program_info = Vec::new();
        for (tag, data) in &self.program_descriptors {
            program_info.push(*tag);
            program_info.push(data.len() as u8);
            program_info.extend_from_slice(data);
        }
        let mut out = Vec::new();
        out.push(self.command.as_byte());
        out.extend_from_slice(&self.program_number.to_be_bytes());
        out.push(0xF8 | (self.version & 0x07));
        out.push(0xF0 | ((program_info.len() >> 8) as u8 & 0x0F));
        out.push((program_info.len() & 0xFF) as u8);
        out.extend_from_slice(&program_info);
        for stream in &self.streams {
            let mut es_info = Vec::new();
            for (tag, data) in &stream.descriptors {
                es_info.push(*tag);
                es_info.push(data.len() as u8);
                es_info.extend_from_slice(data);
            }
            out.push(stream.stream_type);
            out.push(0xE0 | ((stream.pid >> 8) as u8 & 0x1F));
            out.push((stream.pid & 0xFF) as u8);
            out.push(0xF0 | ((es_info.len() >> 8) as u8 & 0x0F));
            out.push((es_info.len() & 0xFF) as u8);
            out.extend_from_slice(&es_info);
        }
        out
    }

    pub fn decode(body: &[u8]) -> Result<CaPmt> {
        if body.len() < 6 {
            return Err(Error::Protocol("CA_PMT zu kurz".into()));
        }
        let command = CaPmtCommand::from_byte(body[0]).ok_or_else(|| {
            Error::Protocol(format!("Unbekanntes CA_PMT-Kommando {:#04X}", body[0]))
        })?;
        let program_number = u16::from_be_bytes([body[1], body[2]]);
        let version = body[3] & 0x07;
        let program_info_length = (((body[4] as usize) & 0x0F) << 8) | body[5] as usize;
        let mut offset = 6;
        if body.len() < offset + program_info_length {
            return Err(Error::Protocol("CA_PMT-Programminfo unvollständig".into()));
        }
        let program_descriptors =
            parse_descriptor_loop(&body[offset..offset + program_info_length]);
        offset += program_info_length;
        let mut streams = Vec::new();
        while body.len() >= offset + 5 {
            let stream_type = body[offset];
            let pid = (((body[offset + 1] as u16) & 0x1F) << 8) | body[offset + 2] as u16;
            let es_info_length =
                (((body[offset + 3] as usize) & 0x0F) << 8) | body[offset + 4] as usize;
            let start = offset + 5;
            let end = start + es_info_length;
            if body.len() < end {
                return Err(Error::Protocol("CA_PMT-Streaminfo unvollständig".into()));
            }
            streams.push(CaPmtStream {
                stream_type,
                pid,
                descriptors: parse_descriptor_loop(&body[start..end]),
            });
            offset = end;
        }
        Ok(CaPmt {
            command,
            program_number,
            version,
            program_descriptors,
            streams,
        })
    }
}

fn parse_descriptor_loop(data: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut out = Vec::new();
    let mut offset = 0;
    while data.len() >= offset + 2 {
        let tag = data[offset];
        let length = data[offset + 1] as usize;
        if data.len() < offset + 2 + length {
            break;
        }
        out.push((tag, data[offset + 2..offset + 2 + length].to_vec()));
        offset += 2 + length;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tpdu_roundtrip() {
        let tpdu = Tpdu::new(T_CREATE_TC, vec![0x01, 0x02, 0x03]);
        let encoded = tpdu.encode();
        assert_eq!(encoded, vec![0x03, 0x03, 0x01, 0x02, 0x03]);
        let (decoded, consumed) = Tpdu::decode(&encoded).unwrap();
        assert_eq!(decoded, tpdu);
        assert_eq!(consumed, encoded.len());
    }

    #[test]
    fn tpdu_decode_all_handles_multiple() {
        let mut data = Tpdu::new(T_SB, vec![0x00]).encode();
        data.extend_from_slice(&Tpdu::new(T_RCV, vec![]).encode());
        let decoded = Tpdu::decode_all(&data).unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].tag, T_SB);
        assert_eq!(decoded[1].tag, T_RCV);
    }

    #[test]
    fn tpdu_truncated_is_error() {
        assert!(Tpdu::decode(&[0x03, 0x05, 0x00]).is_err());
        assert!(Tpdu::decode(&[0x03]).is_err());
    }

    #[test]
    fn session_layer_roundtrip() {
        let apdu = Apdu::ca_info_enq();
        let tpdu = Tpdu::new(T_DATA_LAST, apdu.encode());
        let encoded = encode_sessions(&[(SESSION_RESOURCE_MANAGER, &tpdu)]);
        assert_eq!(encoded[0], 0x00);
        let decoded = decode_sessions(&encoded).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].0, SESSION_RESOURCE_MANAGER);
        assert_eq!(decoded[0].1.value, vec![0x9F, 0x80, 0x30, 0x00]);
    }

    #[test]
    fn apdu_long_form_length_is_encoded() {
        let body = vec![0x42; 0x120];
        let apdu = Apdu::new(APDU_CA_INFO, body.clone());
        let encoded = apdu.encode();
        assert_eq!(&encoded[3..6], &[0x82, 0x01, 0x20]);
        let decoded = Apdu::decode(&encoded).unwrap();
        assert_eq!(decoded.body, body);
        assert_eq!(decoded.tag, APDU_CA_INFO);
    }

    #[test]
    fn ca_pmt_encodes_program_and_streams() {
        let pmt = CaPmt {
            command: CaPmtCommand::Only,
            program_number: 0x132F,
            version: 3,
            program_descriptors: vec![(0x09, vec![0x0D, 0x95, 0xE0, 0x64])],
            streams: vec![
                CaPmtStream {
                    stream_type: 0x1B,
                    pid: 0x0101,
                    descriptors: vec![],
                },
                CaPmtStream {
                    stream_type: 0x04,
                    pid: 0x0102,
                    descriptors: vec![(0x0A, vec![b'd', b'e', b'u'])],
                },
            ],
        };
        let apdu = pmt.encode();
        assert_eq!(apdu.tag, APDU_CA_PMT);
        let decoded = Apdu::decode(&apdu.encode()).unwrap();
        let roundtrip = CaPmt::decode(&decoded.body).unwrap();
        assert_eq!(roundtrip, pmt);
    }

    #[test]
    fn ca_pmt_rejects_unknown_command() {
        let mut body = vec![0x77, 0x00, 0x01, 0xF0, 0xF0, 0x00];
        let err = CaPmt::decode(&body).unwrap_err();
        assert!(matches!(err, Error::Protocol(_)));
        body[0] = 0x04;
        assert!(CaPmt::decode(&body).is_ok());
    }

    #[test]
    fn resource_status_bits() {
        assert_eq!(ResourceStatus::from_bits(0x02), ResourceStatus::Application);
        assert_eq!(ResourceStatus::ApplicationPlus.bits(), 3);
        assert_eq!(ResourceStatus::from_bits(0xFF), ResourceStatus::None);
    }
}
