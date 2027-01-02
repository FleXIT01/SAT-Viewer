//! Sound tracks, subtitles, teletext and HbbTV of a programme.

use crate::psi::{parse_descriptors, PmtInfo, PmtStream};
use serde::Serialize;

pub const TABLE_ID_AIT: u8 = 0x74;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackType {
    Audio,
    Teletext,
    Subtitle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRole {
    /// Describes the picture for blind people.
    Description,
    /// Speech that is easier to understand.
    ClearSpeech,
}

/// A page announced in the PMT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TextPage {
    pub language: String,
    /// Three digits for teletext, the composition page for DVB subtitles.
    pub page: u16,
    pub subtitle: bool,
    pub hearing_impaired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Track {
    pub pid: u16,
    pub stream_type: u8,
    pub kind: TrackType,
    pub language: Option<String>,
    pub role: Option<AudioRole>,
    /// Whether the browser player can decode it.
    pub playable: bool,
    pub pages: Vec<TextPage>,
}

fn language(data: &[u8]) -> String {
    String::from_utf8_lossy(data).to_lowercase()
}

fn track(stream: &PmtStream<'_>) -> Option<Track> {
    let find = |tag| stream.descriptors.iter().find(|found| found.tag == tag);
    let mut pages = Vec::new();
    let mut playable = true;
    let kind = match stream.stream_type {
        0x03 | 0x04 | 0x0f => TrackType::Audio,
        0x11 | 0x81 | 0x87 => {
            playable = false;
            TrackType::Audio
        }
        0x06 => {
            if let Some(teletext) = find(0x56) {
                for entry in teletext.data.chunks_exact(5) {
                    let kind = entry[3] >> 3;
                    let magazine = match entry[3] & 0x07 {
                        0 => 8,
                        magazine => u16::from(magazine),
                    };
                    let page = u16::from(entry[4] >> 4) * 10 + u16::from(entry[4] & 0x0f);
                    pages.push(TextPage {
                        language: language(&entry[..3]),
                        page: magazine * 100 + page,
                        subtitle: matches!(kind, 2 | 5),
                        hearing_impaired: kind == 5,
                    });
                }
                TrackType::Teletext
            } else if let Some(subtitles) = find(0x59) {
                for entry in subtitles.data.chunks_exact(8) {
                    pages.push(TextPage {
                        language: language(&entry[..3]),
                        page: u16::from_be_bytes([entry[4], entry[5]]),
                        subtitle: true,
                        hearing_impaired: (0x20..=0x25).contains(&entry[3]),
                    });
                }
                TrackType::Subtitle
            } else if find(0x6a).or(find(0x7a)).is_some() {
                // Dolby sound, which browsers do not decode.
                playable = false;
                TrackType::Audio
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let spoken = find(0x0a).filter(|found| found.data.len() >= 4);
    // The supplementary audio descriptor is an extension of its own.
    let classification = find(0x7f)
        .filter(|found| found.data.len() >= 2 && found.data[0] == 0x06)
        .map(|found| found.data[1] >> 2 & 0x1f);
    let role = match (classification, spoken.map(|found| found.data[3])) {
        (Some(1), _) | (None, Some(3)) => Some(AudioRole::Description),
        (Some(2), _) | (None, Some(2)) => Some(AudioRole::ClearSpeech),
        _ => None,
    };
    Some(Track {
        pid: stream.pid,
        stream_type: stream.stream_type,
        kind,
        language: spoken.map(|found| language(&found.data[..3])),
        role,
        playable,
        pages,
    })
}

pub fn tracks(pmt: &PmtInfo<'_>) -> Vec<Track> {
    pmt.streams.iter().filter_map(track).collect()
}

/// PID of the table with the HbbTV applications.
pub fn application_pid(pmt: &PmtInfo<'_>) -> Option<u16> {
    pmt.streams
        .iter()
        .find(|stream| {
            stream.stream_type == 0x05 && stream.descriptors.iter().any(|found| found.tag == 0x6f)
        })
        .map(|stream| stream.pid)
}

/// Address of the HbbTV application that starts with the channel.
pub fn parse_ait(payload: &[u8]) -> Option<String> {
    let length = |data: &[u8], at: usize| {
        Some(usize::from(
            u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]) & 0x0fff,
        ))
    };
    let applications = 2 + length(payload, 0)?;
    let end = applications + 2 + length(payload, applications)?;
    let mut rest = payload.get(applications + 2..end)?;
    while rest.len() >= 9 {
        let starts = rest[6] == 0x01;
        let size = length(rest, 7)?;
        let descriptors = parse_descriptors(rest.get(9..9 + size)?);
        rest = &rest[9 + size..];
        if !starts {
            continue;
        }
        let base = descriptors.iter().find_map(|found| {
            let data = found.data;
            if found.tag != 0x02 || data.len() < 4 || data[..2] != [0x00, 0x03] {
                return None;
            }
            data.get(4..4 + usize::from(data[3]))
        });
        let path = descriptors.iter().find(|found| found.tag == 0x15);
        let Some(base) = base else { continue };
        let address = [base, path.map_or(&[][..], |found| found.data)].concat();
        let address = String::from_utf8(address).ok()?;
        // It comes from the broadcast, so accept nothing but web pages.
        let is_web = address.starts_with("http://") || address.starts_with("https://");
        if is_web && address.chars().all(|sign| sign.is_ascii_graphic()) {
            return Some(address);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::psi::parse_pmt;

    fn stream(kind: u8, pid: u16, descriptors: &str) -> Vec<u8> {
        let descriptors: Vec<u8> = (0..descriptors.len() / 2)
            .map(|index| u8::from_str_radix(&descriptors[index * 2..index * 2 + 2], 16).unwrap())
            .collect();
        let mut out = vec![kind, 0xe0 | (pid >> 8) as u8, pid as u8, 0xf0];
        out.push(descriptors.len() as u8);
        out.extend(descriptors);
        out
    }

    #[test]
    fn reads_tracks_of_a_real_channel() {
        // ORF 1 HD, January 2027.
        let mut payload = vec![0xe7, 0x80, 0xf0, 0];
        for (kind, pid, descriptors) in [
            (0x1b, 0x780, ""),
            (0x06, 0x781, "0a04646575005201026a0100"),
            (0x03, 0x782, "0a04646575005201037f050687646575"),
            (0x03, 0x783, "0a046d756c00520104"),
            (0x03, 0x784, "0a04716b73025201067f05068b646575"),
            (0x06, 0x785, "520105560a64657509006465752f77"),
            (0x05, 0x1c8e, "6f030010e052010b"),
        ] {
            payload.extend(stream(kind, pid, descriptors));
        }
        let pmt = parse_pmt(&payload).unwrap();
        let found = tracks(&pmt);
        let short: Vec<_> = found
            .iter()
            .map(|track| (track.pid, track.playable, track.role))
            .collect();
        assert_eq!(
            short,
            [
                (0x781, false, None),
                (0x782, true, Some(AudioRole::Description)),
                (0x783, true, None),
                (0x784, true, Some(AudioRole::ClearSpeech)),
                (0x785, true, None),
            ]
        );
        let teletext = found.last().unwrap();
        assert_eq!(teletext.kind, TrackType::Teletext);
        assert_eq!(
            (teletext.pages[0].page, teletext.pages[0].subtitle),
            (100, false)
        );
        assert_eq!(
            (teletext.pages[1].page, teletext.pages[1].subtitle),
            (777, true)
        );
        assert_eq!(application_pid(&pmt), Some(0x1c8e));
    }

    #[test]
    fn reads_the_hbbtv_address() {
        let base = b"http://hbbtv.example/";
        let mut transport = vec![0x02, 5 + base.len() as u8, 0, 3, 1, base.len() as u8];
        transport.extend_from_slice(base);
        transport.push(0);
        let mut descriptors = transport;
        descriptors.extend_from_slice(&[0x15, 5]);
        descriptors.extend_from_slice(b"start");
        let application = |control: u8| {
            let mut out = vec![0, 0, 0, 1, 0, 1, control, 0xf0, descriptors.len() as u8];
            out.extend_from_slice(&descriptors);
            out
        };
        let table = |control| {
            let application = application(control);
            let mut out = vec![0xf0, 0, 0xf0, application.len() as u8];
            out.extend(application);
            out
        };
        assert_eq!(parse_ait(&table(1)).unwrap(), "http://hbbtv.example/start");
        assert_eq!(parse_ait(&table(2)), None);
        assert_eq!(parse_ait(&table(1)[..20]), None);
    }
}
