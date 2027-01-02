//! EN 50221 host side: transport connection, sessions and the CA_PMT that tells
//! a module which program to descramble. Descrambling itself happens in the module.

use crate::error::{Error, Result};
use crate::psi::{self, Descriptor, Section};
use std::collections::{BTreeMap, VecDeque};

pub const CONNECTION_ID: u8 = 1;

const T_SB: u8 = 0x80;
const T_RCV: u8 = 0x81;
const T_CREATE_TC: u8 = 0x82;
const T_CTC_REPLY: u8 = 0x83;
const T_DELETE_TC: u8 = 0x84;
const T_TC_ERROR: u8 = 0x88;
const T_DATA_LAST: u8 = 0xA0;
const T_DATA_MORE: u8 = 0xA1;

const S_SESSION_NUMBER: u8 = 0x90;
const S_OPEN_REQUEST: u8 = 0x91;
const S_OPEN_RESPONSE: u8 = 0x92;
const S_CLOSE_REQUEST: u8 = 0x95;
const S_CLOSE_RESPONSE: u8 = 0x96;

const RESOURCE_MANAGER: u32 = 0x0001_0041;
const APPLICATION_INFORMATION: u32 = 0x0002_0041;
const CONDITIONAL_ACCESS: u32 = 0x0003_0041;
const DATE_TIME: u32 = 0x0024_0041;
const RESOURCES: [u32; 4] = [
    RESOURCE_MANAGER,
    APPLICATION_INFORMATION,
    CONDITIONAL_ACCESS,
    DATE_TIME,
];

const PROFILE_ENQUIRY: u32 = 0x9F_8010;
const PROFILE: u32 = 0x9F_8011;
const PROFILE_CHANGE: u32 = 0x9F_8012;
const APPLICATION_INFO_ENQUIRY: u32 = 0x9F_8020;
const CA_INFO_ENQUIRY: u32 = 0x9F_8030;
const CA_INFO: u32 = 0x9F_8031;
const CA_PMT: u32 = 0x9F_8032;
const DATE_TIME_ENQUIRY: u32 = 0x9F_8440;
const DATE_TIME_REPLY: u32 = 0x9F_8441;

// Place of a programme in the list that the module descrambles at the same time.
const LIST_MORE: u8 = 0x00;
const LIST_FIRST: u8 = 0x01;
const LIST_LAST: u8 = 0x02;
const LIST_ONLY: u8 = 0x03;
const OK_DESCRAMBLING: u8 = 0x01;
const MAX_MESSAGE: usize = 64 * 1024;

fn encode_length(out: &mut Vec<u8>, length: usize) {
    if length < 0x80 {
        out.push(length as u8);
    } else if length <= 0xFF {
        out.extend_from_slice(&[0x81, length as u8]);
    } else {
        out.extend_from_slice(&[0x82, (length >> 8) as u8, length as u8]);
    }
}

/// Splits a length-prefixed body off `data` and returns it with the remainder.
fn split_body(data: &[u8]) -> Result<(&[u8], &[u8])> {
    let truncated = || Error::Protocol("CI-Nachricht ist unvollständig".into());
    let (&first, mut rest) = data.split_first().ok_or_else(truncated)?;
    let mut length = first as usize;
    if first & 0x80 != 0 {
        let count = (first & 0x7F) as usize;
        if count > 2 || rest.len() < count {
            return Err(truncated());
        }
        length = rest[..count]
            .iter()
            .fold(0, |value, byte| (value << 8) | *byte as usize);
        rest = &rest[count..];
    }
    if rest.len() < length {
        return Err(truncated());
    }
    Ok(rest.split_at(length))
}

fn tpdu(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    encode_length(&mut out, data.len() + 1);
    out.push(CONNECTION_ID);
    out.extend_from_slice(data);
    out
}

fn apdu(session: u16, tag: u32, body: &[u8]) -> Vec<u8> {
    let mut out = vec![S_SESSION_NUMBER, 2];
    out.extend_from_slice(&session.to_be_bytes());
    out.extend_from_slice(&tag.to_be_bytes()[1..]);
    encode_length(&mut out, body.len());
    out.extend_from_slice(body);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaPmtStream {
    stream_type: u8,
    pid: u16,
    ca_descriptors: Vec<Vec<u8>>,
}

/// The parts of a PMT that a module needs: PIDs and CA descriptors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaPmt {
    pub program_number: u16,
    pub version: u8,
    ca_descriptors: Vec<Vec<u8>>,
    streams: Vec<CaPmtStream>,
}

impl CaPmt {
    pub fn from_section(section: &Section<'_>) -> Option<Self> {
        if section.table_id != psi::TABLE_ID_PMT || !section.current_next {
            return None;
        }
        let pmt = psi::parse_pmt(section.payload)?;
        let ca_only = |descriptors: &[Descriptor<'_>]| {
            descriptors
                .iter()
                .filter(|descriptor| descriptor.tag == psi::DESCRIPTOR_CA)
                .map(|descriptor| descriptor.data.to_vec())
                .collect()
        };
        Some(CaPmt {
            program_number: section.table_id_extension,
            version: section.version,
            ca_descriptors: ca_only(&pmt.program_descriptors),
            streams: pmt
                .streams
                .iter()
                .map(|stream| CaPmtStream {
                    stream_type: stream.stream_type,
                    pid: stream.pid,
                    ca_descriptors: ca_only(&stream.descriptors),
                })
                .collect(),
        })
    }

    /// Encodes the body with the descriptors the module supports, or `None` if
    /// the module supports none of them.
    fn encode(&self, supported: &[u16]) -> Option<Vec<u8>> {
        let mut matched = false;
        let mut push_info = |out: &mut Vec<u8>, descriptors: &[Vec<u8>]| {
            let mut info = Vec::new();
            for data in descriptors {
                if psi::ca_system_id(data).is_some_and(|id| supported.contains(&id)) {
                    info.extend_from_slice(&[psi::DESCRIPTOR_CA, data.len() as u8]);
                    info.extend_from_slice(data);
                }
            }
            if !info.is_empty() {
                matched = true;
                info.insert(0, OK_DESCRAMBLING);
            }
            out.extend_from_slice(&(info.len() as u16 & 0x0FFF).to_be_bytes());
            out.extend_from_slice(&info);
        };
        let mut out = Vec::new();
        out.extend_from_slice(&self.program_number.to_be_bytes());
        out.push(((self.version & 0x1F) << 1) | 1);
        push_info(&mut out, &self.ca_descriptors);
        for stream in &self.streams {
            out.push(stream.stream_type);
            out.extend_from_slice(&(stream.pid & 0x1FFF).to_be_bytes());
            push_info(&mut out, &stream.ca_descriptors);
        }
        matched.then_some(out)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProgramState {
    /// The module has not reported its CA systems yet.
    #[default]
    Waiting,
    Sent,
    /// None of the program's CA systems is supported by the module.
    Unsupported,
}

/// State machine for one module. The caller moves the TPDUs.
#[derive(Debug, Default)]
pub struct CamSession {
    connecting: bool,
    awaiting_reply: bool,
    data_available: bool,
    incoming: Vec<u8>,
    outgoing: VecDeque<Vec<u8>>,
    sessions: BTreeMap<u16, u32>,
    last_session: u16,
    ca_system_ids: Vec<u16>,
    programs: Vec<CaPmt>,
    program_state: ProgramState,
}

impl CamSession {
    pub fn new() -> Self {
        CamSession {
            connecting: true,
            ..Default::default()
        }
    }

    pub fn ca_system_ids(&self) -> &[u16] {
        &self.ca_system_ids
    }

    pub fn program_state(&self) -> ProgramState {
        self.program_state
    }

    pub fn awaiting_reply(&self) -> bool {
        self.awaiting_reply
    }

    /// Selects all programmes to descramble. The state then describes the last one.
    pub fn set_programs(&mut self, programs: Vec<CaPmt>) {
        self.programs = programs;
        self.queue_programs();
    }

    /// Returns the next message that must be sent now. The module may only be
    /// addressed again after it has answered.
    pub fn next_tpdu(&mut self) -> Option<Vec<u8>> {
        if self.awaiting_reply {
            return None;
        }
        let message = if self.connecting {
            tpdu(T_CREATE_TC, &[])
        } else if self.data_available {
            tpdu(T_RCV, &[])
        } else {
            tpdu(T_DATA_LAST, &self.outgoing.pop_front()?)
        };
        self.awaiting_reply = true;
        Some(message)
    }

    /// Asks an idle module for its status. Modules cannot speak unasked.
    pub fn poll_tpdu(&mut self) -> Vec<u8> {
        self.awaiting_reply = true;
        tpdu(T_DATA_LAST, &[])
    }

    pub fn on_tpdu(&mut self, mut data: &[u8], now_unix: u64) -> Result<()> {
        while let Some((&tag, rest)) = data.split_first() {
            let (value, rest) = split_body(rest)?;
            data = rest;
            let Some((&CONNECTION_ID, value)) = value.split_first() else {
                continue;
            };
            match tag {
                T_CTC_REPLY => {
                    self.connecting = false;
                    self.awaiting_reply = false;
                }
                T_SB => {
                    self.data_available = value.first().is_some_and(|status| status & 0x80 != 0);
                    self.awaiting_reply = false;
                }
                T_DATA_MORE | T_DATA_LAST => {
                    self.incoming.extend_from_slice(value);
                    if self.incoming.len() > MAX_MESSAGE {
                        return Err(Error::Protocol("CI-Nachricht ist zu lang".into()));
                    }
                    if tag == T_DATA_LAST {
                        let message = std::mem::take(&mut self.incoming);
                        self.on_spdu(&message, now_unix)?;
                    }
                }
                T_DELETE_TC | T_TC_ERROR => {
                    return Err(Error::Protocol(
                        "Das CI-Modul hat die Verbindung beendet".into(),
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn on_spdu(&mut self, message: &[u8], now_unix: u64) -> Result<()> {
        let Some((&tag, rest)) = message.split_first() else {
            return Ok(());
        };
        let (value, body) = split_body(rest)?;
        match (tag, value) {
            (S_OPEN_REQUEST, &[a, b, c, d]) => self.open_session(u32::from_be_bytes([a, b, c, d])),
            (S_CLOSE_REQUEST, &[high, low]) => {
                let session = u16::from_be_bytes([high, low]);
                let status = match self.sessions.remove(&session) {
                    Some(CONDITIONAL_ACCESS) => {
                        self.ca_system_ids.clear();
                        self.program_state = ProgramState::Waiting;
                        0
                    }
                    Some(_) => 0,
                    None => 0xF0,
                };
                self.outgoing
                    .push_back(vec![S_CLOSE_RESPONSE, 3, status, high, low]);
            }
            (S_SESSION_NUMBER, &[high, low]) => {
                let session = u16::from_be_bytes([high, low]);
                let mut rest = body;
                while let Some((tag, data)) = rest.split_first_chunk::<3>() {
                    let (body, remaining) = split_body(data)?;
                    let tag = u32::from_be_bytes([0, tag[0], tag[1], tag[2]]);
                    self.on_apdu(session, tag, body, now_unix);
                    rest = remaining;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn open_session(&mut self, resource: u32) {
        let accepted = RESOURCES.contains(&resource);
        let session = if accepted {
            self.last_session += 1;
            self.last_session
        } else {
            0
        };
        // 0xF0: resource does not exist.
        let mut response = vec![S_OPEN_RESPONSE, 7, if accepted { 0 } else { 0xF0 }];
        response.extend_from_slice(&resource.to_be_bytes());
        response.extend_from_slice(&session.to_be_bytes());
        self.outgoing.push_back(response);
        if !accepted {
            return;
        }
        self.sessions.insert(session, resource);
        let enquiry = match resource {
            RESOURCE_MANAGER => PROFILE_ENQUIRY,
            APPLICATION_INFORMATION => APPLICATION_INFO_ENQUIRY,
            CONDITIONAL_ACCESS => CA_INFO_ENQUIRY,
            _ => return,
        };
        self.outgoing.push_back(apdu(session, enquiry, &[]));
    }

    fn on_apdu(&mut self, session: u16, tag: u32, body: &[u8], now_unix: u64) {
        match (self.sessions.get(&session), tag) {
            (Some(&RESOURCE_MANAGER), PROFILE) => {
                self.outgoing.push_back(apdu(session, PROFILE_CHANGE, &[]));
            }
            (Some(&RESOURCE_MANAGER), PROFILE_ENQUIRY) => {
                let resources: Vec<u8> = RESOURCES.iter().flat_map(|id| id.to_be_bytes()).collect();
                self.outgoing.push_back(apdu(session, PROFILE, &resources));
            }
            (Some(&CONDITIONAL_ACCESS), CA_INFO) => {
                self.ca_system_ids = body
                    .chunks_exact(2)
                    .map(|id| u16::from_be_bytes([id[0], id[1]]))
                    .collect();
                self.queue_programs();
            }
            (Some(&DATE_TIME), DATE_TIME_ENQUIRY) => {
                self.outgoing
                    .push_back(apdu(session, DATE_TIME_REPLY, &utc_time(now_unix)));
            }
            _ => {}
        }
    }

    fn queue_programs(&mut self) {
        self.program_state = ProgramState::Waiting;
        let session = self
            .sessions
            .iter()
            .find(|(_, resource)| **resource == CONDITIONAL_ACCESS)
            .map(|(session, _)| *session);
        let (Some(newest), Some(session)) = (self.programs.last(), session) else {
            return;
        };
        if self.ca_system_ids.is_empty() {
            return;
        }
        self.program_state = match newest.encode(&self.ca_system_ids) {
            Some(_) => ProgramState::Sent,
            None => ProgramState::Unsupported,
        };
        let bodies: Vec<Vec<u8>> = self
            .programs
            .iter()
            .filter_map(|program| program.encode(&self.ca_system_ids))
            .collect();
        for (index, body) in bodies.iter().enumerate() {
            let place = match (index, index + 1 == bodies.len()) {
                (0, true) => LIST_ONLY,
                (0, false) => LIST_FIRST,
                (_, true) => LIST_LAST,
                _ => LIST_MORE,
            };
            let message = [&[place], body.as_slice()].concat();
            self.outgoing.push_back(apdu(session, CA_PMT, &message));
        }
    }
}

fn utc_time(unix: u64) -> [u8; 5] {
    let bcd = |value: u64| (((value / 10) << 4) | (value % 10)) as u8;
    let day = (unix / 86_400 + 40_587) as u16;
    let [high, low] = day.to_be_bytes();
    let seconds = unix % 86_400;
    [
        high,
        low,
        bcd(seconds / 3_600),
        bcd(seconds / 60 % 60),
        bcd(seconds % 60),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS_IDLE: [u8; 4] = [0x80, 2, 1, 0];

    fn program() -> CaPmt {
        let payload = [
            0xE1, 0x01, 0xF0, 6, 0x09, 4, 0x0D, 0x95, 0xE0, 0x64, // program level
            0x1B, 0xE1, 0x01, 0xF0, 0, // video
            0x03, 0xE1, 0x02, 0xF0, 12, 0x0A, 4, b'd', b'e', b'u', 0, // language
            0x09, 4, 0x06, 0x48, 0xE0, 0x65, // ES level CA descriptor
        ];
        let data = psi::build_section(psi::TABLE_ID_PMT, 0x132F, 3, 0, 0, &payload).unwrap();
        CaPmt::from_section(&Section::parse(0x64, &data).unwrap()).unwrap()
    }

    fn receive(cam: &mut CamSession, spdu: &[u8]) {
        let mut message = tpdu(T_DATA_LAST, spdu);
        message.extend_from_slice(&STATUS_IDLE);
        cam.on_tpdu(&message, 0).unwrap();
    }

    fn connected() -> CamSession {
        let mut cam = CamSession::new();
        assert_eq!(cam.next_tpdu().unwrap(), [0x82, 1, 1]);
        assert!(cam.next_tpdu().is_none());
        cam.on_tpdu(&[0x83, 1, 1, 0x80, 2, 1, 0], 0).unwrap();
        cam
    }

    fn sent(cam: &mut CamSession) -> Vec<u8> {
        let message = cam.next_tpdu().unwrap();
        cam.on_tpdu(&STATUS_IDLE, 0).unwrap();
        message
    }

    #[test]
    fn module_data_is_fetched_before_anything_is_sent() {
        let mut cam = connected();
        cam.on_tpdu(&[0x80, 2, 1, 0x80], 0).unwrap();
        assert_eq!(cam.next_tpdu().unwrap(), [0x81, 1, 1]);
    }

    #[test]
    fn program_is_sent_once_the_module_reports_its_ca_systems() {
        let mut cam = connected();
        cam.set_programs(vec![program()]);
        assert_eq!(cam.program_state(), ProgramState::Waiting);
        receive(&mut cam, &[0x91, 4, 0, 3, 0, 0x41]);
        assert_eq!(
            sent(&mut cam),
            [0xA0, 10, 1, 0x92, 7, 0, 0, 3, 0, 0x41, 0, 1]
        );
        assert_eq!(
            sent(&mut cam),
            [0xA0, 9, 1, 0x90, 2, 0, 1, 0x9F, 0x80, 0x30, 0]
        );
        receive(&mut cam, &[0x90, 2, 0, 1, 0x9F, 0x80, 0x31, 2, 0x0D, 0x95]);
        assert_eq!(cam.program_state(), ProgramState::Sent);
        assert_eq!(
            &sent(&mut cam)[3..],
            [
                0x90, 2, 0, 1, 0x9F, 0x80, 0x32, 23, // APDU header
                3, 0x13, 0x2F, 7, 0, 7, 1, 9, 4, 0x0D, 0x95, 0xE0, 0x64, // program
                0x1B, 1, 1, 0, 0, // video
                0x03, 1, 2, 0, 0, // audio without the unsupported system
            ]
        );
    }

    #[test]
    fn several_programs_are_sent_as_one_list() {
        let mut cam = connected();
        let numbered = |program_number| CaPmt {
            program_number,
            ..program()
        };
        cam.set_programs(vec![numbered(1), numbered(2), numbered(3)]);
        receive(&mut cam, &[0x91, 4, 0, 3, 0, 0x41]);
        receive(&mut cam, &[0x90, 2, 0, 1, 0x9F, 0x80, 0x31, 2, 0x0D, 0x95]);
        sent(&mut cam);
        sent(&mut cam);
        let places: Vec<Vec<u8>> = (0..3).map(|_| sent(&mut cam)[11..14].to_vec()).collect();
        assert_eq!(places, [[1, 0, 1], [0, 0, 2], [2, 0, 3]]);
    }

    #[test]
    fn unsupported_ca_system_is_reported() {
        let mut cam = connected();
        cam.set_programs(vec![program()]);
        receive(&mut cam, &[0x91, 4, 0, 3, 0, 0x41]);
        receive(&mut cam, &[0x90, 2, 0, 1, 0x9F, 0x80, 0x31, 2, 0x17, 0x02]);
        assert_eq!(cam.program_state(), ProgramState::Unsupported);
    }

    #[test]
    fn unknown_resources_are_refused() {
        let mut cam = connected();
        receive(&mut cam, &[0x91, 4, 0, 0x40, 0, 0x41]);
        assert_eq!(
            sent(&mut cam),
            [0xA0, 10, 1, 0x92, 7, 0xF0, 0, 0x40, 0, 0x41, 0, 0]
        );
        assert!(cam.next_tpdu().is_none());
    }

    #[test]
    fn fragmented_messages_are_joined() {
        let mut cam = connected();
        cam.on_tpdu(&[0xA1, 4, 1, 0x91, 4, 0], 0).unwrap();
        cam.on_tpdu(&[0xA0, 4, 1, 1, 0, 0x41, 0x80, 2, 1, 0], 0)
            .unwrap();
        assert_eq!(sent(&mut cam)[3..6], [0x92, 7, 0]);
    }

    #[test]
    fn malformed_messages_are_errors() {
        let mut cam = connected();
        assert!(cam.on_tpdu(&[0xA0, 9, 1], 0).is_err());
        assert!(cam.on_tpdu(&[0xA0, 0x84, 0, 0, 0, 1], 0).is_err());
        assert!(cam.on_tpdu(&[0x84, 1, 1], 0).is_err());
    }

    #[test]
    fn long_lengths_roundtrip() {
        for length in [0x7F, 0x80, 0x120] {
            let mut data = Vec::new();
            encode_length(&mut data, length);
            data.resize(data.len() + length + 1, 7);
            let (body, rest) = split_body(&data).unwrap();
            assert_eq!((body.len(), rest), (length, &[7u8][..]));
        }
    }

    #[test]
    fn time_uses_mjd_and_bcd() {
        // EN 300 468 annex C: 1993-10-13 12:45:00 is MJD 0xC079.
        assert_eq!(utc_time(750_516_300), [0xC0, 0x79, 0x12, 0x45, 0x00]);
    }
}
