pub mod aac;
pub mod avc;
pub mod boxes;
mod mp2;
pub mod pes;

use aac::{esds_payload, parse_adts};
use avc::{
    build_avcc, codec_string, is_keyframe, nal_unit_type, parse_sps, split_annex_b, to_avcc_sample,
    SpsInfo,
};
use boxes::*;
use pes::{PesPacket, PidDemuxer};

pub const VIDEO_TIMESCALE: u32 = 90_000;
const FRAGMENT_TARGET: u64 = 90_000 * 2;
const DEFAULT_FRAME_DURATION: u32 = 3_600;
const MAX_BUFFERED_FRAMES: usize = 150;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoDescription {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub interlaced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDescription {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StreamDescription {
    pub video: Option<VideoDescription>,
    pub audio: Option<AudioDescription>,
}

impl StreamDescription {
    pub fn is_empty(&self) -> bool {
        self.video.is_none() && self.audio.is_none()
    }

    pub fn video_mime(&self) -> Option<String> {
        self.video
            .as_ref()
            .map(|video| format!("video/mp4; codecs=\"{}\"", video.codec))
    }

    pub fn audio_mime(&self) -> Option<String> {
        self.audio
            .as_ref()
            .map(|audio| format!("audio/mp4; codecs=\"{}\"", audio.codec))
    }

    pub fn to_json(&self) -> String {
        let video = match &self.video {
            Some(video) => format!(
                "{{\"mime\":\"{}\",\"width\":{},\"height\":{},\"interlaced\":{}}}",
                self.video_mime().unwrap_or_default(),
                video.width,
                video.height,
                video.interlaced
            ),
            None => "null".to_string(),
        };
        let audio = match &self.audio {
            Some(audio) => format!(
                "{{\"mime\":\"{}\",\"sample_rate\":{},\"channels\":{}}}",
                self.audio_mime().unwrap_or_default(),
                audio.sample_rate,
                audio.channels
            ),
            None => "null".to_string(),
        };
        format!("{{\"video\":{video},\"audio\":{audio}}}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
}

impl TrackKind {
    pub fn tag(self) -> u8 {
        match self {
            TrackKind::Video => 0,
            TrackKind::Audio => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Init { track: TrackKind, data: Vec<u8> },
    Segment { track: TrackKind, data: Vec<u8> },
}

#[derive(Debug, Clone)]
struct Sample {
    dts: u64,
    cts_offset: i32,
    duration: u32,
    keyframe: bool,
    data: Vec<u8>,
}

pub struct Remuxer {
    demuxer: PidDemuxer,
    video_pid: Option<u16>,
    audio_pid: Option<u16>,
    mp2: Option<mp2::Mp2Audio>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    sps_info: Option<SpsInfo>,
    asc: Option<[u8; 2]>,
    audio_rate: u32,
    audio_channels: u8,
    video_samples: Vec<Sample>,
    audio_samples: Vec<Sample>,
    origin: Option<u64>,
    first_video_pts: Option<u64>,
    clock: Option<u64>,
    video_damaged: bool,
    description: StreamDescription,
    video_init_written: bool,
    audio_init_written: bool,
    video_sequence: u32,
    audio_sequence: u32,
    dropped: u64,
}

impl Remuxer {
    pub fn new(video_pid: Option<u16>, audio_pid: Option<u16>) -> Self {
        let pids: Vec<u16> = video_pid.into_iter().chain(audio_pid).collect();
        Remuxer {
            demuxer: PidDemuxer::new(pids),
            video_pid,
            audio_pid,
            mp2: None,
            sps: None,
            pps: None,
            sps_info: None,
            asc: None,
            audio_rate: 48_000,
            audio_channels: 2,
            video_samples: Vec::new(),
            audio_samples: Vec::new(),
            origin: None,
            first_video_pts: None,
            clock: None,
            video_damaged: false,
            description: StreamDescription::default(),
            video_init_written: false,
            audio_init_written: false,
            video_sequence: 0,
            audio_sequence: 0,
            dropped: 0,
        }
    }

    pub fn enable_mpeg_audio(&mut self) -> crate::error::Result<()> {
        self.mp2 = Some(mp2::Mp2Audio::new()?);
        Ok(())
    }

    pub fn description(&self) -> &StreamDescription {
        &self.description
    }

    pub fn video_init_written(&self) -> bool {
        self.video_init_written
    }

    pub fn audio_init_written(&self) -> bool {
        self.audio_init_written
    }

    pub fn init_complete(&self) -> bool {
        (self.video_pid.is_none() || self.video_init_written)
            && (self.audio_pid.is_none() || self.audio_init_written)
    }

    pub fn dropped_samples(&self) -> u64 {
        self.dropped
    }

    pub fn push_ts(&mut self, data: &[u8], out: &mut Vec<Output>) {
        for packet in self.demuxer.feed(data) {
            self.handle(packet);
        }
        self.emit(out);
    }

    pub fn flush(&mut self, out: &mut Vec<Output>) {
        for packet in self.demuxer.flush() {
            self.handle(packet);
        }
        self.write_inits(out);
        self.flush_video(out);
        self.flush_audio(out);
    }

    fn handle(&mut self, packet: PesPacket) {
        if Some(packet.pid) == self.video_pid {
            self.on_video(packet);
        } else if Some(packet.pid) == self.audio_pid {
            self.on_audio(packet);
        }
    }

    /// Continues the 33-bit clock, which restarts every 26.5 hours.
    fn unwrap_time(&mut self, time: u64) -> u64 {
        const RANGE: u64 = 1 << 33;
        let last = self.clock.unwrap_or(RANGE + time);
        let ahead = time.wrapping_sub(last) % RANGE;
        let unwrapped = if ahead < RANGE / 2 {
            last + ahead
        } else {
            (last + ahead).saturating_sub(RANGE)
        };
        self.clock = Some(unwrapped);
        unwrapped
    }

    fn on_video(&mut self, packet: PesPacket) {
        if packet.damaged {
            // Later pictures build on this one. Hold the last good picture
            // until the next complete one instead of showing blocks.
            self.video_damaged = true;
            self.dropped += 1;
            return;
        }
        let Some(pts) = packet.pts else {
            return;
        };
        let dts = self.unwrap_time(packet.dts.unwrap_or(pts));
        let pts = self.unwrap_time(pts);
        let nal_units = split_annex_b(&packet.payload);
        if nal_units.is_empty() {
            return;
        }
        for nal in &nal_units {
            match nal_unit_type(nal) {
                7 => self.sps = Some(nal.to_vec()),
                8 => self.pps = Some(nal.to_vec()),
                _ => {}
            }
        }
        if self.sps_info.is_none() {
            if let Some(sps) = &self.sps {
                self.sps_info = parse_sps(sps);
            }
        }
        if let Some(info) = &self.sps_info {
            self.description.video = Some(VideoDescription {
                codec: codec_string(info),
                width: info.width,
                height: info.height,
                interlaced: info.interlaced,
            });
        }
        let keyframe = is_keyframe(&nal_units);
        if self.origin.is_none() {
            if !keyframe {
                self.dropped += 1;
                return;
            }
            self.origin = Some(dts);
            self.first_video_pts = Some(pts);
        }
        if self.video_damaged {
            if !keyframe {
                self.dropped += 1;
                return;
            }
            self.video_damaged = false;
            self.first_video_pts = Some(pts);
        }
        let base = self.origin.unwrap();
        // A DVB open GOP can start with B pictures that still depend on the
        // preceding GOP. They are decoded after the I picture but shown before it.
        if dts < base || self.first_video_pts.is_some_and(|first| pts < first) {
            self.dropped += 1;
            return;
        }
        let cts_offset = pts as i64 - dts as i64;
        self.video_samples.push(Sample {
            dts: dts - base,
            cts_offset: cts_offset as i32,
            duration: 0,
            keyframe,
            data: to_avcc_sample(&nal_units),
        });
    }

    fn on_audio(&mut self, packet: PesPacket) {
        if packet.damaged {
            if let Some(mp2) = &mut self.mp2 {
                mp2.discard_input();
            }
            return;
        }
        let Some(pts) = packet.pts else {
            return;
        };
        let pts = self.unwrap_time(pts);
        let converted;
        let (pts, data) = if let Some(mp2) = &mut self.mp2 {
            let Some((start, encoded)) = mp2.convert(pts, &packet.payload) else {
                return;
            };
            converted = encoded;
            (start, converted.as_slice())
        } else {
            (pts, packet.payload.as_slice())
        };
        let frames = parse_adts(data);
        if frames.is_empty() {
            return;
        }
        let first = &frames[0];
        self.audio_rate = first.sample_rate;
        self.audio_channels = first.channel_configuration.max(1);
        self.asc = Some(first.audio_specific_config());
        self.description.audio = Some(AudioDescription {
            codec: first.codec_string(),
            sample_rate: first.sample_rate,
            channels: self.audio_channels,
        });
        if self.origin.is_none() {
            if self.video_pid.is_some() {
                return;
            }
            self.origin = Some(pts);
        }
        let base = self.origin.unwrap();
        let rate = self.audio_rate as u64;
        for (index, frame) in frames.iter().enumerate() {
            let offset = index as u64 * frame.samples as u64 * 90_000 / rate;
            let frame_pts = pts + offset;
            if frame_pts < base {
                continue;
            }
            let dts = (frame_pts - base) * rate / 90_000;
            self.audio_samples.push(Sample {
                dts,
                cts_offset: 0,
                duration: frame.samples,
                keyframe: true,
                data: frame.raw.to_vec(),
            });
        }
    }

    fn emit(&mut self, out: &mut Vec<Output>) {
        self.write_inits(out);
        let video_span = span(&self.video_samples);
        let audio_span = span(&self.audio_samples);
        if video_span >= FRAGMENT_TARGET
            || audio_span >= 2 * u64::from(self.audio_rate)
            || self.video_samples.len() > MAX_BUFFERED_FRAMES
        {
            self.flush_video(out);
            self.flush_audio(out);
        }
    }

    fn flush_video(&mut self, out: &mut Vec<Output>) {
        if self.video_samples.is_empty() || !self.video_init_written {
            return;
        }
        let split = match self
            .video_samples
            .iter()
            .rposition(|sample| sample.keyframe)
        {
            Some(index) if index > 0 => index,
            Some(_) if self.video_samples.len() > MAX_BUFFERED_FRAMES => self.video_samples.len(),
            _ => return,
        };
        let remaining = self.video_samples.split_off(split);
        let mut samples = std::mem::replace(&mut self.video_samples, remaining);
        let next_dts = self.video_samples.first().map(|sample| sample.dts);
        assign_durations(&mut samples, next_dts);
        self.video_sequence += 1;
        let sequence = self.video_sequence;
        let data = build_fragment(sequence, &samples, true);
        out.push(Output::Segment {
            track: TrackKind::Video,
            data,
        });
    }

    fn flush_audio(&mut self, out: &mut Vec<Output>) {
        if self.audio_samples.len() < 2 || !self.audio_init_written {
            return;
        }
        let samples = std::mem::take(&mut self.audio_samples);
        self.audio_sequence += 1;
        let sequence = self.audio_sequence;
        let data = build_fragment(sequence, &samples, false);
        out.push(Output::Segment {
            track: TrackKind::Audio,
            data,
        });
    }

    fn write_inits(&mut self, out: &mut Vec<Output>) {
        if !self.video_init_written {
            if let (Some(video), Some(info), Some(sps), Some(pps)) = (
                self.description.video.clone(),
                self.sps_info,
                self.sps.clone(),
                self.pps.clone(),
            ) {
                let avcc = build_avcc(&sps, &pps, &info);
                let mut moov = Vec::new();
                push_mvhd(&mut moov, 2);
                push_video_trak(&mut moov, 1, &video, &avcc);
                push_mvex(&mut moov, 1);
                let mut init = ftyp();
                push_box(&mut init, b"moov", &moov);
                self.video_init_written = true;
                out.push(Output::Init {
                    track: TrackKind::Video,
                    data: init,
                });
            }
        }
        if !self.audio_init_written {
            if let (Some(audio), Some(asc)) = (self.description.audio.clone(), self.asc) {
                let mut moov = Vec::new();
                push_mvhd(&mut moov, 2);
                push_audio_trak(
                    &mut moov,
                    1,
                    &audio,
                    asc,
                    self.audio_rate,
                    self.audio_channels,
                );
                push_mvex(&mut moov, 1);
                let mut init = ftyp();
                push_box(&mut init, b"moov", &moov);
                self.audio_init_written = true;
                out.push(Output::Init {
                    track: TrackKind::Audio,
                    data: init,
                });
            }
        }
    }
}

fn span(samples: &[Sample]) -> u64 {
    match (samples.first(), samples.last()) {
        (Some(first), Some(last)) => last.dts.saturating_sub(first.dts),
        _ => 0,
    }
}

fn build_fragment(sequence: u32, samples: &[Sample], video: bool) -> Vec<u8> {
    let mut trun_payload = Vec::new();
    push_u32(&mut trun_payload, samples.len() as u32);
    let offset_field_in_trun = trun_payload.len();
    push_u32(&mut trun_payload, 0);
    for sample in samples {
        push_u32(&mut trun_payload, sample.duration);
        push_u32(&mut trun_payload, sample.data.len() as u32);
        push_u32(
            &mut trun_payload,
            if video { sample_flags(sample) } else { 0 },
        );
        push_u32(&mut trun_payload, sample.cts_offset as u32);
    }

    let mut traf_payload = Vec::new();
    let mut tfhd_payload = Vec::new();
    push_u32(&mut tfhd_payload, 1);
    push_full_box(&mut traf_payload, b"tfhd", 0, 0x020000, &tfhd_payload);
    let mut tfdt_payload = Vec::new();
    push_u64(&mut tfdt_payload, samples[0].dts);
    push_full_box(&mut traf_payload, b"tfdt", 1, 0, &tfdt_payload);
    let trun_payload_offset_in_traf = traf_payload.len() + 12;
    push_full_box(&mut traf_payload, b"trun", 0, 0x000F01, &trun_payload);

    let mut moof_payload = Vec::new();
    let mut mfhd_payload = Vec::new();
    push_u32(&mut mfhd_payload, sequence);
    push_full_box(&mut moof_payload, b"mfhd", 0, 0, &mfhd_payload);
    let traf_payload_offset_in_moof = moof_payload.len() + 8;
    push_box(&mut moof_payload, b"traf", &traf_payload);

    let mut moof = Vec::new();
    push_box(&mut moof, b"moof", &moof_payload);

    let field_offset =
        8 + traf_payload_offset_in_moof + trun_payload_offset_in_traf + offset_field_in_trun;
    let data_offset = (moof.len() + 8) as u32;
    moof[field_offset..field_offset + 4].copy_from_slice(&data_offset.to_be_bytes());

    let mut payload = Vec::with_capacity(samples.iter().map(|sample| sample.data.len()).sum());
    for sample in samples {
        payload.extend_from_slice(&sample.data);
    }
    let mut out = moof;
    push_box(&mut out, b"mdat", &payload);
    out
}

fn push_mvhd(moov: &mut Vec<u8>, next_track_id: u32) {
    push_full_box(moov, b"mvhd", 0, 0, &{
        let mut payload = Vec::new();
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 1000);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0x0001_0000);
        push_u16(&mut payload, 0x0100);
        push_u16(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0);
        payload.extend_from_slice(&MATRIX);
        for _ in 0..6 {
            push_u32(&mut payload, 0);
        }
        push_u32(&mut payload, next_track_id);
        payload
    });
}

fn push_mvex(moov: &mut Vec<u8>, track_count: u32) {
    let mut mvex = Vec::new();
    for track_id in 1..=track_count {
        let mut payload = Vec::new();
        push_u32(&mut payload, track_id);
        push_u32(&mut payload, 1);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_u32(&mut payload, 0);
        push_full_box(&mut mvex, b"trex", 0, 0, &payload);
    }
    push_box(moov, b"mvex", &mvex);
}

fn sample_flags(sample: &Sample) -> u32 {
    if sample.keyframe {
        0x0200_0000
    } else {
        0x0101_0000
    }
}

fn assign_durations(samples: &mut [Sample], next_dts: Option<u64>) {
    for index in 0..samples.len() {
        let duration = match samples.get(index + 1) {
            Some(next) if next.dts > samples[index].dts => (next.dts - samples[index].dts) as u32,
            Some(_) => DEFAULT_FRAME_DURATION,
            None => match next_dts {
                Some(next) if next > samples[index].dts => (next - samples[index].dts) as u32,
                _ => samples
                    .get(index.wrapping_sub(1))
                    .map(|previous| previous.duration)
                    .filter(|duration| *duration > 0)
                    .unwrap_or(DEFAULT_FRAME_DURATION),
            },
        };
        samples[index].duration = duration;
    }
}

fn video_sample_entry(width: u32, height: u32, avcc: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&[0u8; 6]);
    push_u16(&mut payload, 1);
    push_u16(&mut payload, 0);
    push_u16(&mut payload, 0);
    push_u32(&mut payload, 0);
    push_u32(&mut payload, 0);
    push_u32(&mut payload, 0);
    push_u16(&mut payload, width.min(u16::MAX as u32) as u16);
    push_u16(&mut payload, height.min(u16::MAX as u32) as u16);
    push_u32(&mut payload, 0x0048_0000);
    push_u32(&mut payload, 0x0048_0000);
    push_u32(&mut payload, 0);
    push_u16(&mut payload, 1);
    let mut compressorname = [0u8; 32];
    compressorname[0] = 4;
    compressorname[1..5].copy_from_slice(b"H264");
    payload.extend_from_slice(&compressorname);
    push_u16(&mut payload, 0x0018);
    payload.extend_from_slice(&(-1i16).to_be_bytes());
    push_box(&mut payload, b"avcC", avcc);
    make_box(b"avc1", &payload)
}

fn audio_sample_entry(audio: &AudioDescription, asc: [u8; 2], sample_rate: u32) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&[0u8; 6]);
    push_u16(&mut payload, 1);
    payload.extend_from_slice(&[0u8; 8]);
    push_u16(&mut payload, audio.channels as u16);
    push_u16(&mut payload, 16);
    push_u16(&mut payload, 0);
    push_u16(&mut payload, 0);
    push_u32(&mut payload, sample_rate << 16);
    push_full_box(&mut payload, b"esds", 0, 0, &esds_payload(1, asc, 128_000));
    make_box(b"mp4a", &payload)
}

struct TrakSpec<'a> {
    track_id: u32,
    handler: &'a [u8; 4],
    handler_name: &'a str,
    timescale: u32,
    width: u32,
    height: u32,
    volume: u16,
    sample_entry: &'a [u8],
    is_video: bool,
}

fn push_trak(moov: &mut Vec<u8>, spec: &TrakSpec<'_>) {
    let TrakSpec {
        track_id,
        handler,
        handler_name,
        timescale,
        width,
        height,
        volume,
        sample_entry,
        is_video,
    } = *spec;
    let mut tkhd_payload = Vec::new();
    push_u32(&mut tkhd_payload, 0);
    push_u32(&mut tkhd_payload, 0);
    push_u32(&mut tkhd_payload, track_id);
    push_u32(&mut tkhd_payload, 0);
    push_u32(&mut tkhd_payload, 0);
    push_u32(&mut tkhd_payload, 0);
    push_u32(&mut tkhd_payload, 0);
    tkhd_payload.extend_from_slice(&0i16.to_be_bytes());
    tkhd_payload.extend_from_slice(&0i16.to_be_bytes());
    tkhd_payload.extend_from_slice(&(volume as i16).to_be_bytes());
    push_u16(&mut tkhd_payload, 0);
    tkhd_payload.extend_from_slice(&MATRIX);
    push_u32(&mut tkhd_payload, width << 16);
    push_u32(&mut tkhd_payload, height << 16);
    push_full_box(moov, b"tkhd", 0, 0x000007, &tkhd_payload);

    let mut mdia_payload = Vec::new();
    let mut mdhd_payload = Vec::new();
    push_u32(&mut mdhd_payload, 0);
    push_u32(&mut mdhd_payload, 0);
    push_u32(&mut mdhd_payload, timescale);
    push_u32(&mut mdhd_payload, 0);
    push_u16(&mut mdhd_payload, 0x55C4);
    push_u16(&mut mdhd_payload, 0);
    push_full_box(&mut mdia_payload, b"mdhd", 0, 0, &mdhd_payload);

    let mut hdlr_payload = Vec::new();
    push_u32(&mut hdlr_payload, 0);
    hdlr_payload.extend_from_slice(handler);
    for _ in 0..3 {
        push_u32(&mut hdlr_payload, 0);
    }
    hdlr_payload.extend_from_slice(handler_name.as_bytes());
    hdlr_payload.push(0);
    push_full_box(&mut mdia_payload, b"hdlr", 0, 0, &hdlr_payload);

    let mut minf_payload = Vec::new();
    if is_video {
        let mut vmhd_payload = Vec::new();
        push_u16(&mut vmhd_payload, 0);
        for _ in 0..3 {
            push_u16(&mut vmhd_payload, 0);
        }
        push_full_box(&mut minf_payload, b"vmhd", 0, 1, &vmhd_payload);
    } else {
        let mut smhd_payload = Vec::new();
        push_u16(&mut smhd_payload, 0);
        push_u16(&mut smhd_payload, 0);
        push_full_box(&mut minf_payload, b"smhd", 0, 0, &smhd_payload);
    }

    let mut dref_payload = Vec::new();
    push_u32(&mut dref_payload, 1);
    push_full_box(&mut dref_payload, b"url ", 0, 1, &[]);
    let mut dinf_payload = Vec::new();
    push_full_box(&mut dinf_payload, b"dref", 0, 0, &dref_payload);
    push_box(&mut minf_payload, b"dinf", &dinf_payload);

    let mut stbl_payload = Vec::new();
    let mut stsd_payload = Vec::new();
    push_u32(&mut stsd_payload, 1);
    stsd_payload.extend_from_slice(sample_entry);
    push_full_box(&mut stbl_payload, b"stsd", 0, 0, &stsd_payload);
    for kind in [b"stts", b"stsc"] {
        let mut payload = Vec::new();
        push_u32(&mut payload, 0);
        push_full_box(&mut stbl_payload, kind, 0, 0, &payload);
    }
    let mut stsz_payload = Vec::new();
    push_u32(&mut stsz_payload, 0);
    push_u32(&mut stsz_payload, 0);
    push_full_box(&mut stbl_payload, b"stsz", 0, 0, &stsz_payload);
    let mut stco_payload = Vec::new();
    push_u32(&mut stco_payload, 0);
    push_full_box(&mut stbl_payload, b"stco", 0, 0, &stco_payload);
    push_box(&mut minf_payload, b"stbl", &stbl_payload);

    push_box(&mut mdia_payload, b"minf", &minf_payload);
    push_box(moov, b"mdia", &mdia_payload);
}

fn push_video_trak(moov: &mut Vec<u8>, track_id: u32, video: &VideoDescription, avcc: &[u8]) {
    let entry = video_sample_entry(video.width, video.height, avcc);
    let mut trak = Vec::new();
    push_trak(
        &mut trak,
        &TrakSpec {
            track_id,
            handler: b"vide",
            handler_name: "VideoHandler",
            timescale: VIDEO_TIMESCALE,
            width: video.width,
            height: video.height,
            volume: 0,
            sample_entry: &entry,
            is_video: true,
        },
    );
    push_box(moov, b"trak", &trak);
}

fn push_audio_trak(
    moov: &mut Vec<u8>,
    track_id: u32,
    audio: &AudioDescription,
    asc: [u8; 2],
    sample_rate: u32,
    channels: u8,
) {
    let description = AudioDescription {
        channels,
        ..audio.clone()
    };
    let entry = audio_sample_entry(&description, asc, sample_rate);
    let mut trak = Vec::new();
    push_trak(
        &mut trak,
        &TrakSpec {
            track_id,
            handler: b"soun",
            handler_name: "SoundHandler",
            timescale: sample_rate.max(1),
            width: 0,
            height: 0,
            volume: 0x0100,
            sample_entry: &entry,
            is_video: false,
        },
    );
    push_box(moov, b"trak", &trak);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remux::avc::tests::BitWriter;

    fn sps_720p() -> Vec<u8> {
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

    fn pps() -> Vec<u8> {
        vec![0x68, 0xCE, 0x3C, 0x80]
    }

    fn annex_b(nal_units: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for nal in nal_units {
            out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
            out.extend_from_slice(nal);
        }
        out
    }

    fn pes(stream_id: u8, pts: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x00, 0x00, 0x01, stream_id];
        let packet_length = 3 + 5 + payload.len();
        out.extend_from_slice(&(packet_length as u16).to_be_bytes());
        out.push(0x80);
        out.push(0x80);
        out.push(5);
        out.push(0x21 | ((pts >> 30) as u8 & 0x07) << 1);
        out.push((pts >> 22) as u8);
        out.push((((pts >> 15) as u8) & 0x7F) << 1 | 0x01);
        out.push((pts >> 7) as u8);
        out.push((((pts as u8) & 0x7F) << 1) | 0x01);
        out.extend_from_slice(payload);
        out
    }

    fn ts_packet(pid: u16, pusi: bool, cc: u8, payload: &[u8]) -> Vec<u8> {
        let mut packet = vec![0x47];
        packet.push(if pusi { 0x40 } else { 0x00 } | ((pid >> 8) as u8 & 0x1F));
        packet.push((pid & 0xFF) as u8);
        packet.push(0x10 | (cc & 0x0F));
        packet.extend_from_slice(payload);
        packet.resize(188, 0xFF);
        packet
    }

    fn ts_payload(pid: u16, payload: &[u8], cc: &mut u8) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, chunk) in payload.chunks(184).enumerate() {
            out.extend_from_slice(&ts_packet(pid, index == 0, *cc, chunk));
            *cc = (*cc + 1) & 0x0F;
        }
        out
    }

    fn adts_frame(raw: &[u8]) -> Vec<u8> {
        crate::remux::aac::build_adts(2, 3, 2, raw)
    }

    struct BoxInfo {
        kind: [u8; 4],
        start: usize,
        size: usize,
    }

    fn walk(data: &[u8], offset: usize, end: usize) -> Vec<BoxInfo> {
        let mut boxes = Vec::new();
        let mut cursor = offset;
        while cursor + 8 <= end {
            let size = u32::from_be_bytes([
                data[cursor],
                data[cursor + 1],
                data[cursor + 2],
                data[cursor + 3],
            ]) as usize;
            if size < 8 || cursor + size > end {
                break;
            }
            let mut kind = [0u8; 4];
            kind.copy_from_slice(&data[cursor + 4..cursor + 8]);
            boxes.push(BoxInfo {
                kind,
                start: cursor,
                size,
            });
            cursor += size;
        }
        boxes
    }

    fn find_kinds(data: &[u8]) -> Vec<[u8; 4]> {
        walk(data, 0, data.len())
            .into_iter()
            .map(|info| info.kind)
            .collect()
    }

    fn feed_video(remuxer: &mut Remuxer, out: &mut Vec<Output>, frames: usize, start_pts: u64) {
        let sps = sps_720p();
        let pps = pps();
        let mut cc = 0u8;
        for index in 0..frames {
            let pts = start_pts + index as u64 * 3_600;
            let nal_units = vec![
                sps.clone(),
                pps.clone(),
                vec![0x65, index as u8, 0x88, 0x84],
            ];
            let packet = pes(0xE0, pts, &annex_b(&nal_units));
            let stream = ts_payload(0x100, &packet, &mut cc);
            remuxer.push_ts(&stream, out);
        }
    }

    fn init_payload(out: &[Output]) -> (Vec<u8>, Vec<u8>) {
        let mut video = Vec::new();
        let mut audio = Vec::new();
        for output in out {
            if let Output::Init { track, data } = output {
                match track {
                    TrackKind::Video => video = data.clone(),
                    TrackKind::Audio => audio = data.clone(),
                }
            }
        }
        (video, audio)
    }

    fn segments(out: &[Output]) -> Vec<(TrackKind, Vec<u8>)> {
        out.iter()
            .filter_map(|output| match output {
                Output::Segment { track, data } => Some((*track, data.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn description_reports_codecs_and_size() {
        let mut remuxer = Remuxer::new(Some(0x100), Some(0x101));
        let mut out = Vec::new();
        feed_video(&mut remuxer, &mut out, 2, 90_000);
        let video = remuxer.description().video.as_ref().unwrap();
        assert_eq!(video.codec, "avc1.4d401f");
        assert_eq!(video.width, 1280);
        assert_eq!(video.height, 720);
        assert_eq!(
            remuxer.description().video_mime().unwrap(),
            "video/mp4; codecs=\"avc1.4d401f\""
        );
        assert!(remuxer.description().to_json().contains("avc1.4d401f"));
    }

    #[test]
    fn init_segments_carry_one_track_each() {
        let mut remuxer = Remuxer::new(Some(0x100), Some(0x101));
        let mut stream = Vec::new();
        let mut video_cc = 0u8;
        let mut audio_cc = 0u8;
        for index in 0..2u64 {
            let nal_units = vec![sps_720p(), pps(), vec![0x65, index as u8, 0x88, 0x84]];
            let packet = pes(0xE0, 90_000 + index * 3_600, &annex_b(&nal_units));
            stream.extend_from_slice(&ts_payload(0x100, &packet, &mut video_cc));
        }
        let mut audio_payload = Vec::new();
        for _ in 0..4 {
            audio_payload.extend_from_slice(&adts_frame(&[0x11; 40]));
        }
        stream.extend_from_slice(&ts_payload(
            0x101,
            &pes(0xC0, 90_000, &audio_payload),
            &mut audio_cc,
        ));
        stream.extend_from_slice(&ts_payload(
            0x101,
            &pes(0xC0, 180_000, &audio_payload),
            &mut audio_cc,
        ));

        let mut out = Vec::new();
        remuxer.push_ts(&stream, &mut out);

        let inits: Vec<&Output> = out
            .iter()
            .filter(|output| matches!(output, Output::Init { .. }))
            .collect();
        assert_eq!(inits.len(), 2);
        let (video_init, audio_init) = init_payload(&out);
        assert!(!video_init.is_empty(), "Video-Init fehlt");
        assert!(!audio_init.is_empty(), "Audio-Init fehlt");

        let video_kinds = find_kinds(&video_init);
        assert_eq!(video_kinds[0], *b"ftyp");
        assert_eq!(video_kinds[1], *b"moov");
        let top_level = walk(&video_init, 0, video_init.len());
        let moov = top_level
            .iter()
            .find(|info| &info.kind == b"moov")
            .expect("moov fehlt");
        let children = walk(&video_init, moov.start + 8, moov.start + moov.size);
        assert_eq!(
            children.iter().filter(|info| &info.kind == b"trak").count(),
            1
        );
        assert!(video_init.windows(4).any(|window| window == b"avcC"));
        assert!(video_init.windows(4).any(|window| window == b"avc1"));

        let audio_kinds = find_kinds(&audio_init);
        assert_eq!(audio_kinds[0], *b"ftyp");
        assert!(audio_init.windows(4).any(|window| window == b"mp4a"));
        assert!(audio_init.windows(4).any(|window| window == b"esds"));
        assert!(!audio_init.windows(4).any(|window| window == b"avc1"));
    }

    #[test]
    fn fragment_is_emitted_after_two_seconds_of_video() {
        let mut remuxer = Remuxer::new(Some(0x100), Some(0x101));
        let mut out = Vec::new();
        feed_video(&mut remuxer, &mut out, 60, 90_000);
        let segments = segments(&out);
        assert!(!segments.is_empty(), "keine Fragmente erzeugt");
        let (track, data) = &segments[0];
        assert_eq!(*track, TrackKind::Video);
        let kinds = find_kinds(data);
        assert_eq!(kinds[0], *b"moof");
        assert_eq!(kinds[1], *b"mdat");
        assert!(!remuxer.video_samples.is_empty());
    }

    #[test]
    fn fragment_keeps_keyframe_as_next_start() {
        let mut remuxer = Remuxer::new(Some(0x100), Some(0x101));
        let mut out = Vec::new();
        feed_video(&mut remuxer, &mut out, 90, 90_000);
        assert!(remuxer
            .video_samples
            .first()
            .map(|sample| sample.keyframe)
            .unwrap_or(true));
        assert!(remuxer.video_samples.len() < 90);
    }

    #[test]
    fn lost_packets_hide_pictures_until_the_next_keyframe() {
        let mut remuxer = Remuxer::new(Some(0x100), None);
        let mut out = Vec::new();
        let mut cc = 0u8;
        for index in 0..8u64 {
            let kind = if index % 4 == 0 { 0x65 } else { 0x41 };
            let mut slice = vec![kind];
            slice.resize(600, 0xC0 | index as u8);
            let data = pes(
                0xE0,
                90_000 + index * 3_600,
                &annex_b(&[sps_720p(), pps(), slice]),
            );
            let mut stream = ts_payload(0x100, &data, &mut cc);
            if index == 1 {
                stream.drain(188..376);
            }
            remuxer.push_ts(&stream, &mut out);
        }
        remuxer.flush(&mut out);
        // Pictures 1 to 3 are missing. Everything from the keyframe 4 on is there.
        assert_eq!(remuxer.dropped_samples(), 3);
    }

    #[test]
    fn clock_continues_after_its_33_bit_restart() {
        let mut remuxer = Remuxer::new(Some(0x100), None);
        let before = remuxer.unwrap_time((1 << 33) - 100);
        assert_eq!(remuxer.unwrap_time(50), before + 150);
        assert_eq!(remuxer.unwrap_time((1 << 33) - 50), before + 50);
    }

    #[test]
    fn samples_before_first_keyframe_are_dropped() {
        let mut remuxer = Remuxer::new(Some(0x100), Some(0x101));
        let mut out = Vec::new();
        let packet = pes(
            0xE0,
            90_000,
            &annex_b(&[sps_720p(), pps(), vec![0x41, 0x01, 0x02]]),
        );
        let mut cc = 0u8;
        remuxer.push_ts(&ts_payload(0x100, &packet, &mut cc), &mut out);
        remuxer.flush(&mut out);
        assert_eq!(remuxer.dropped_samples(), 1);
        assert!(remuxer.video_samples.is_empty());
        assert!(remuxer.video_init_written());
    }

    #[test]
    fn audio_only_stream_produces_audio_init() {
        let mut remuxer = Remuxer::new(None, Some(0x101));
        let mut out = Vec::new();
        let mut audio_payload = Vec::new();
        for _ in 0..4 {
            audio_payload.extend_from_slice(&adts_frame(&[0x22; 32]));
        }
        let mut cc = 0u8;
        remuxer.push_ts(
            &ts_payload(0x101, &pes(0xC0, 5_000, &audio_payload), &mut cc),
            &mut out,
        );
        remuxer.flush(&mut out);
        assert!(remuxer.description().video.is_none());
        assert!(remuxer.audio_init_written());
        let (video_init, audio_init) = init_payload(&out);
        assert!(video_init.is_empty());
        assert!(!audio_init.is_empty());
        assert_eq!(
            remuxer.description().audio.as_ref().unwrap().codec,
            "mp4a.40.2"
        );
    }

    #[test]
    fn audio_segments_are_tagged_and_emitted() {
        let mut remuxer = Remuxer::new(None, Some(0x101));
        let mut out = Vec::new();
        let mut cc = 0u8;
        let mut audio_payload = Vec::new();
        for _ in 0..4 {
            audio_payload.extend_from_slice(&adts_frame(&[0x33; 32]));
        }
        remuxer.push_ts(
            &ts_payload(0x101, &pes(0xC0, 5_000, &audio_payload), &mut cc),
            &mut out,
        );
        let mut fragment = Vec::new();
        let mut audio_payload2 = Vec::new();
        for _ in 0..40 {
            audio_payload2.extend_from_slice(&adts_frame(&[0x44; 32]));
        }
        remuxer.push_ts(
            &ts_payload(0x101, &pes(0xC0, 100_000, &audio_payload2), &mut cc),
            &mut fragment,
        );
        remuxer.flush(&mut fragment);
        let segments = segments(&fragment);
        assert!(segments.iter().any(|(track, _)| *track == TrackKind::Audio));
        assert_eq!(TrackKind::Audio.tag(), 1);
        assert_eq!(TrackKind::Video.tag(), 0);
    }

    #[test]
    fn trun_data_offset_points_to_mdat_payload() {
        let mut remuxer = Remuxer::new(Some(0x100), Some(0x101));
        let mut out = Vec::new();
        feed_video(&mut remuxer, &mut out, 60, 90_000);
        let segments = segments(&out);
        let (_, data) = segments.first().expect("kein Fragment");
        let moof = walk(data, 0, data.len()).remove(0);
        assert_eq!(&moof.kind, b"moof");
        let trun = data[moof.start..moof.start + moof.size]
            .windows(4)
            .position(|window| window == b"trun")
            .expect("trun fehlt")
            + moof.start;
        let sample_count = u32::from_be_bytes([
            data[trun + 8],
            data[trun + 9],
            data[trun + 10],
            data[trun + 11],
        ]);
        assert!(sample_count > 0, "sample_count war {sample_count}");
        let data_offset = i32::from_be_bytes([
            data[trun + 12],
            data[trun + 13],
            data[trun + 14],
            data[trun + 15],
        ]);
        assert_eq!(data_offset as usize, moof.size + 8);
    }

    #[test]
    fn video_init_is_written_only_once() {
        let mut remuxer = Remuxer::new(Some(0x100), None);
        let mut out = Vec::new();
        feed_video(&mut remuxer, &mut out, 80, 90_000);
        let init_count = out
            .iter()
            .filter(|output| matches!(output, Output::Init { .. }))
            .count();
        assert_eq!(init_count, 1);
    }
}
