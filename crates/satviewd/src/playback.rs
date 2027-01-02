//! Plays recordings in the browser, also while they are still being written.

use crate::backend::{choose_audio, is_modern_video, new_remuxer, MediaStream, StreamSink};
use crate::timeshift::{Source, Timeshift};
use sat_core::error::{Error, Result};
use sat_core::psi;
use sat_core::remux::{cut_mp4, Mp4File};
use sat_core::ts::{TsSectionReader, TS_PACKET_SIZE, TS_SYNC_BYTE};
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant};

const PACKET: u64 = TS_PACKET_SIZE as u64;
const BLOCK: usize = TS_PACKET_SIZE * 512;
/// Large enough for the programme tables and several clock values.
const HEAD: usize = TS_PACKET_SIZE * 8192;
/// Following a recording starts this far behind its end, so that the picture
/// appears at once.
const BEHIND_LIVE_SECONDS: f64 = 3.0;
const CLOCK_RATE: f64 = 90_000.0;
const CLOCK_RANGE: u64 = 1 << 33;

/// Where playback starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StartAt {
    Second(f64),
    /// Near the end of a recording that is still running.
    Live,
}

#[derive(Debug, Clone, PartialEq)]
struct Program {
    pmt_pid: u16,
    clock_pid: u16,
    video: Option<(u16, u8)>,
    audio: Option<(u16, u8)>,
    /// PID, stream type and language of every stream.
    streams: Vec<(u16, u8, Option<String>)>,
}

fn read_program(data: &[u8]) -> Option<Program> {
    // The PAT names all programmes of the transponder, but the recording only
    // contains the PMT of its own one.
    let pmt_pids: Vec<u16> = TsSectionReader::new([psi::PID_PAT])
        .feed(data)
        .iter()
        .filter_map(|raw| raw.parse())
        .flat_map(|section| psi::parse_pat(section.payload))
        .map(|entry| entry.pid)
        .collect();
    let sections = TsSectionReader::new(pmt_pids).feed(data);
    let (pmt_pid, pmt) = sections
        .iter()
        .filter_map(|raw| raw.parse())
        .filter(|section| section.table_id == psi::TABLE_ID_PMT)
        .find_map(|section| Some((section.pid, psi::parse_pmt(section.payload)?)))?;
    let language = |stream: &psi::PmtStream<'_>| {
        let found = stream.descriptors.iter().find(|found| found.tag == 0x0a)?;
        Some(String::from_utf8_lossy(found.data.get(..3)?).into_owned())
    };
    let streams: Vec<_> = pmt
        .streams
        .iter()
        .map(|stream| (stream.pid, stream.stream_type, language(stream)))
        .collect();
    let find = |types: &[u8]| {
        pmt.streams
            .iter()
            .find(|stream| types.contains(&stream.stream_type))
            .map(|stream| (stream.pid, stream.stream_type))
    };
    Some(Program {
        pmt_pid,
        clock_pid: pmt.pcr_pid,
        video: find(&[0x01, 0x02, 0x1b, 0x24]),
        audio: audio_of(&streams, None),
        streams,
    })
}

fn audio_of(streams: &[(u16, u8, Option<String>)], wanted: Option<u16>) -> Option<(u16, u8)> {
    let tracks = streams
        .iter()
        .map(|(pid, stream_type, language)| (*pid, *stream_type, language.as_deref()));
    choose_audio(tracks, wanted)
}

/// The programme clock (PCR) in a packet, in units of 1/90000 second.
fn clock(packet: &[u8], pid: u16) -> Option<u64> {
    let packet_pid = u16::from_be_bytes([packet[1] & 0x1f, packet[2]]);
    if packet[0] != TS_SYNC_BYTE
        || packet_pid != pid
        || packet[3] & 0x20 == 0
        || packet[4] < 7
        || packet[5] & 0x10 == 0
    {
        return None;
    }
    let high = u32::from_be_bytes([packet[6], packet[7], packet[8], packet[9]]);
    Some(u64::from(high) << 1 | u64::from(packet[10] >> 7))
}

fn read_at(file: &mut File, offset: u64, length: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    file.seek(SeekFrom::Start(offset))?;
    file.take(length as u64).read_to_end(&mut data)?;
    Ok(data)
}

struct Recording<'a> {
    file: Source<'a>,
    program: Program,
    first_clock: Option<u64>,
}

impl<'a> Recording<'a> {
    fn open(path: &Path) -> Result<Option<Self>> {
        Self::read(Source::File(File::open(path)?))
    }

    /// Returns `None` if there is not enough data yet.
    fn read(mut file: Source<'a>) -> Result<Option<Self>> {
        let first = file.range()?.0;
        let head = file.read_at(first, HEAD)?;
        Ok(read_program(&head).map(|program| Recording {
            first_clock: {
                let find = || {
                    head.chunks_exact(TS_PACKET_SIZE)
                        .find_map(|packet| clock(packet, program.clock_pid))
                };
                match &file {
                    Source::Parts { timeshift, .. } => timeshift.first_clock(find),
                    Source::File(_) => find(),
                }
            },
            file,
            program,
        }))
    }

    fn seconds(&self, clock: u64) -> f64 {
        let first = self.first_clock.unwrap_or(clock);
        let elapsed = (clock + CLOCK_RANGE - first) % CLOCK_RANGE;
        // A value just before the first one is no jump of a day.
        if elapsed > CLOCK_RANGE / 2 {
            return 0.0;
        }
        elapsed as f64 / CLOCK_RATE
    }

    /// First readable packet and the one after the last.
    fn packets(&self) -> Result<(u64, u64)> {
        let (first, last) = self.file.range()?;
        Ok((first.div_ceil(PACKET), last / PACKET))
    }

    fn duration(&mut self) -> Result<f64> {
        let (first, packets) = self.packets()?;
        for count in [2048, 16384] {
            let start = packets.saturating_sub(count).max(first);
            let tail = self
                .file
                .read_at(start * PACKET, count as usize * TS_PACKET_SIZE)?;
            let last = tail
                .chunks_exact(TS_PACKET_SIZE)
                .rev()
                .find_map(|packet| clock(packet, self.program.clock_pid));
            if let Some(last) = last {
                return Ok(self.seconds(last));
            }
        }
        Ok(0.0)
    }

    /// The time of the first clock value after a packet.
    fn time_at(&mut self, packet: u64) -> Result<Option<f64>> {
        for block in 0..16 {
            let data = self
                .file
                .read_at(packet * PACKET + block * BLOCK as u64, BLOCK)?;
            let found = data
                .chunks_exact(TS_PACKET_SIZE)
                .find_map(|packet| clock(packet, self.program.clock_pid));
            if let Some(found) = found {
                return Ok(Some(self.seconds(found)));
            }
            if data.len() < BLOCK {
                break;
            }
        }
        Ok(None)
    }

    /// The last packet before a time.
    fn packet_before(&mut self, seconds: f64) -> Result<u64> {
        let (mut low, mut high) = self.packets()?;
        while high - low > 256 {
            let middle = low + (high - low) / 2;
            match self.time_at(middle)? {
                Some(time) if time <= seconds => low = middle,
                _ => high = middle,
            }
        }
        Ok(low)
    }
}

/// Length of a recording in seconds.
pub fn duration(path: &Path) -> Option<f64> {
    if path.extension().is_some_and(|extension| extension == "mp4") {
        return Some(read_mp4(path)?.duration);
    }
    Recording::open(path).ok()??.duration().ok()
}

pub struct Mp4Info {
    pub duration: f64,
    pub interlaced: bool,
}

/// Reads the description of an MP4 file written by `convert`.
pub fn read_mp4(path: &Path) -> Option<Mp4Info> {
    let mut file = File::open(path).ok()?;
    let number = |data: &[u8]| Some(u32::from_be_bytes(data.try_into().ok()?));
    let mut position = 0;
    loop {
        let head = read_at(&mut file, position, 16).ok()?;
        let size = match number(head.get(..4)?)? {
            1 => u64::from_be_bytes(head.get(8..16)?.try_into().ok()?),
            size => u64::from(size),
        };
        if &head[4..8] == b"moov" {
            // The file header and the start of each track are enough.
            let moov = read_at(&mut file, position, size.min(4096) as usize).ok()?;
            let time = moov.windows(4).position(|kind| kind == b"mvhd")? + 16;
            let scale = number(moov.get(time..time + 4)?)?;
            let duration = number(moov.get(time + 4..time + 8)?)?;
            return Some(Mp4Info {
                duration: f64::from(duration) / f64::from(scale.max(1)),
                interlaced: moov.windows(4).any(|kind| kind == b"fiel"),
            });
        }
        if size < 8 {
            return None;
        }
        position += size;
    }
}

/// Cuts a few pictures out of a recording for a preview.
pub fn preview(path: &Path) -> Result<Vec<u8>> {
    let length = duration(path).unwrap_or(0.0);
    // The first minutes often belong to the previous programme.
    let from = StartAt::Second((length * 0.3).min(900.0));
    let mut playback = Playback::open(path, from, &|| false)?;
    let video = playback.recording.program.video;
    if !video.is_some_and(|(_, stream_type)| is_modern_video(stream_type)) {
        return Err(Error::Unsupported(
            "Keine Vorschau für dieses Bildformat".into(),
        ));
    }
    let bytes = playback.recording.file.range()?.1 as f64;
    // Two seconds contain at least one complete picture.
    let wanted = (bytes / length.max(1.0) * 2.5) as usize;
    let mut mp4 = Mp4File::new(new_remuxer(video, None)?, Cursor::new(Vec::new()))?;
    let mut read = 0;
    playback.packets(&|| false, &mut |data| {
        mp4.push_ts(data)?;
        read += data.len();
        Ok(read < wanted.clamp(400_000, 12_000_000))
    })?;
    Ok(mp4.finish()?.into_inner())
}

/// Writes a recording as MP4 without changing the picture. `go_on` gets the
/// progress from 0 to 1. Returns `false` if it stopped the conversion.
pub fn convert(source: &Path, target: &Path, go_on: &mut dyn FnMut(f64) -> bool) -> Result<bool> {
    let unreadable = || Error::Unsupported("Die Aufnahme enthält keinen lesbaren Sender.".into());
    let mut recording = Recording::open(source)?.ok_or_else(unreadable)?;
    let Program { video, audio, .. } = recording.program;
    if video.is_some_and(|(_, stream_type)| !is_modern_video(stream_type)) {
        return Err(Error::Unsupported(
            "MP4 geht nur mit HD-Sendern. Die Aufnahme bleibt im Format TS.".into(),
        ));
    }
    let expected = recording.duration()?;
    let size = recording.file.range()?.1.max(1);
    let output = BufWriter::with_capacity(1 << 20, File::create(target)?);
    let mut mp4 = Mp4File::new(new_remuxer(video, audio)?, output)?;
    recording.file.jump(0)?;
    let mut buffer = vec![0; BLOCK * 8];
    let mut done = 0;
    loop {
        let read = recording.file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        mp4.push_ts(&buffer[..read])?;
        done += read as u64;
        if !go_on(done as f64 / size as f64) {
            return Ok(false);
        }
    }
    let output = mp4.finish()?.into_inner();
    output
        .map_err(|error| Error::Io(error.into_error()))?
        .sync_all()?;
    // The original may be deleted afterwards, so nothing may be missing.
    let written = read_mp4(target).map_or(0.0, |info| info.duration);
    if written + 5.0 + expected * 0.01 < expected {
        return Err(Error::Unsupported(format!(
            "Nur {written:.0} von {expected:.0} Sekunden ließen sich umwandeln."
        )));
    }
    Ok(true)
}

/// Writes the given parts of an MP4 file into a new one. Returns `false` if
/// `go_on` stopped it.
pub fn cut(
    source: &Path,
    target: &Path,
    parts: &[(f64, f64)],
    go_on: &mut dyn FnMut(f64) -> bool,
) -> Result<bool> {
    let output = BufWriter::with_capacity(1 << 20, File::create(target)?);
    let mut input = BufReader::with_capacity(1 << 18, File::open(source)?);
    let Some(output) = cut_mp4(&mut input, output, parts, go_on)? else {
        return Ok(false);
    };
    let file = output
        .into_inner()
        .map_err(|error| Error::Io(error.into_error()))?;
    file.sync_all()?;
    Ok(true)
}

pub struct Playback<'a> {
    recording: Recording<'a>,
    /// Position of the first packet in seconds.
    pub start: f64,
    pub duration: f64,
}

impl<'a> Playback<'a> {
    pub fn open(path: &Path, from: StartAt, is_growing: &dyn Fn() -> bool) -> Result<Self> {
        Self::start(&|| Recording::open(path), from, is_growing)
    }

    pub fn open_timeshift(timeshift: &'a Timeshift, from: StartAt) -> Result<Self> {
        let open = || Recording::read(Source::parts(timeshift));
        Self::start(&open, from, &|| timeshift.is_running())
    }

    fn start(
        open: &dyn Fn() -> Result<Option<Recording<'a>>>,
        from: StartAt,
        is_growing: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(12);
        // A recording that has just begun has no file or no tables yet.
        let mut recording = loop {
            let growing = is_growing();
            match open() {
                Ok(Some(recording)) => break recording,
                Err(error) if !growing => return Err(error),
                _ if growing && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => {
                    return Err(Error::Unsupported(
                        "Die Aufnahme enthält keinen lesbaren Sender.".into(),
                    ))
                }
            }
        };
        let duration = recording.duration()?;
        let wanted = match from {
            StartAt::Second(second) => second.clamp(0.0, duration),
            StartAt::Live => (duration - BEHIND_LIVE_SECONDS).max(0.0),
        };
        let packet = recording.packet_before(wanted)?;
        let start = match packet {
            0 => 0.0,
            packet => recording.time_at(packet)?.unwrap_or(wanted),
        };
        recording.file.jump(packet * PACKET)?;
        Ok(Playback {
            recording,
            start,
            duration,
        })
    }

    /// Passes on whole packets until the file ends and no longer grows.
    pub fn packets(
        &mut self,
        is_growing: &dyn Fn() -> bool,
        sink: &mut StreamSink<'_>,
    ) -> Result<()> {
        let mut buffer = vec![0; BLOCK];
        let mut filled = 0;
        loop {
            // Ask first, so that nothing written before the end is missed.
            let growing = is_growing();
            let read = self.recording.file.read(&mut buffer[filled..])?;
            filled += read;
            let whole = filled - filled % TS_PACKET_SIZE;
            if whole > 0 {
                if !sink(&buffer[..whole])? {
                    return Ok(());
                }
                buffer.copy_within(whole..filled, 0);
                filled -= whole;
            }
            if read == 0 {
                if !growing {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
    }

    pub fn select_audio(&mut self, pid: Option<u16>) {
        let program = &mut self.recording.program;
        program.audio = audio_of(&program.streams, pid);
    }

    /// Passes on the recording in the format of the browser player.
    pub fn media(
        &mut self,
        is_growing: &dyn Fn() -> bool,
        sink: &mut StreamSink<'_>,
    ) -> Result<()> {
        let Program {
            video,
            audio,
            pmt_pid,
            ..
        } = self.recording.program;
        let mut media = MediaStream::new(video, audio, Some(pmt_pid))?;
        let mut bytes = 0;
        let mut stopped = false;
        self.packets(is_growing, &mut |data| {
            bytes += data.len();
            // Without a second track after 8 MB, play the one that is there.
            stopped = !media.push(data, bytes > 8_000_000, sink)?;
            Ok(!stopped)
        })?;
        if !stopped {
            media.finish(sink)?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    const CLOCK_PID: u16 = 0x100;

    fn packet(pid: u16, counter: u8, payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![
            TS_SYNC_BYTE,
            0x40 | (pid >> 8) as u8,
            pid as u8,
            0x10 | (counter % 16),
        ];
        packet.extend_from_slice(payload);
        packet.resize(TS_PACKET_SIZE, 0xff);
        packet
    }

    fn section(table: u8, id: u16, body: &[u8]) -> Vec<u8> {
        let length = (5 + body.len() + 4) as u16;
        let mut out = vec![0, table, 0xb0 | (length >> 8) as u8, length as u8];
        out.extend_from_slice(&id.to_be_bytes());
        out.extend_from_slice(&[0xc1, 0, 0]);
        out.extend_from_slice(body);
        out.extend_from_slice(&psi::crc32_mpeg(&out[1..]).to_be_bytes());
        out
    }

    fn clock_packet(value: u64) -> Vec<u8> {
        let value = value % CLOCK_RANGE;
        let mut packet = vec![
            TS_SYNC_BYTE,
            (CLOCK_PID >> 8) as u8,
            CLOCK_PID as u8,
            0x20,
            183,
            0x10,
        ];
        packet.extend_from_slice(&((value >> 1) as u32).to_be_bytes());
        packet.extend_from_slice(&[((value & 1) as u8) << 7, 0]);
        packet.resize(TS_PACKET_SIZE, 0xff);
        packet
    }

    /// A recording with one clock value and 99 other packets per 0.1 seconds.
    pub fn sample(seconds: u64, first_clock: u64) -> Vec<u8> {
        let mut data = packet(0, 0, &section(0, 1, &[0, 9, 0xe0, 0x49, 0, 1, 0xe0, 0x50]));
        data.extend(packet(
            0x50,
            0,
            &section(2, 1, &[0xe1, 0x00, 0xf0, 0, 0x1b, 0xe1, 0x00, 0xf0, 0]),
        ));
        for step in 0..seconds * 10 {
            data.extend(clock_packet(first_clock + step * 9000));
            for _ in 0..99 {
                data.extend(packet(0x1fff, 0, &[]));
            }
        }
        data
    }

    fn write_sample(name: &str, data: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("satviewer-{}-{name}.ts", std::process::id()));
        std::fs::write(&path, data).unwrap();
        path
    }

    #[test]
    fn finds_programme_length_and_position() {
        // The clock starts again at zero during this recording.
        let path = write_sample("position", &sample(60, CLOCK_RANGE - 20 * 90_000));
        assert!((duration(&path).unwrap() - 59.9).abs() < 0.01);
        for wanted in [0.0, 10.0, 42.5] {
            let playback = Playback::open(&path, StartAt::Second(wanted), &|| false).unwrap();
            assert!(
                (playback.start - wanted).abs() < 0.5,
                "{wanted}: {}",
                playback.start
            );
            assert_eq!(playback.recording.program.video, Some((0x100, 0x1b)));
        }
        let live = Playback::open(&path, StartAt::Live, &|| false).unwrap();
        assert!((live.start - 56.9).abs() < 0.5);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn follows_a_growing_recording_to_its_end() {
        let data = sample(8, 0);
        let (first, rest) = data.split_at(data.len() / 2 + 77);
        let path = write_sample("growing", first);
        let growing = std::sync::atomic::AtomicBool::new(true);
        let is_growing = || growing.load(std::sync::atomic::Ordering::SeqCst);
        let mut received = Vec::new();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(120));
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .unwrap();
                file.write_all(rest).unwrap();
                growing.store(false, std::sync::atomic::Ordering::SeqCst);
            });
            let mut playback = Playback::open(&path, StartAt::Second(0.0), &is_growing).unwrap();
            playback
                .packets(&is_growing, &mut |chunk| {
                    assert_eq!(chunk.len() % TS_PACKET_SIZE, 0);
                    received.extend_from_slice(chunk);
                    Ok(true)
                })
                .unwrap();
        });
        assert!(received == data);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn files_without_a_programme_are_refused() {
        let path = write_sample("empty", &[0; 4000]);
        assert!(Playback::open(&path, StartAt::Second(0.0), &|| false).is_err());
        assert!(duration(&path).is_none());
        std::fs::remove_file(path).unwrap();
    }
}
